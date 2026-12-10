use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use jsonwebtoken::DecodingKey;
use tokio::sync::{Mutex, RwLock};
use tracing::{debug, info, warn};

use super::fetcher::JwksFetcher;
use crate::config::redact_url;
use crate::error::AuthError;

/// Default cache TTL when no Cache-Control header is present.
const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(3600);

/// The background task never asks a failing identity provider again sooner
/// than this, whatever `min_refresh_interval` is set to.
const BACKGROUND_RETRY_FLOOR: Duration = Duration::from_secs(1);

/// The longest wait between background retries of a failing provider.
const BACKGROUND_RETRY_CEILING: Duration = DEFAULT_CACHE_TTL;

/// Caches JWKS keys with Cache-Control awareness and background refresh.
///
/// An unknown `kid` triggers at most one fetch per `min_refresh_interval`,
/// whatever the outcome: the interval counts from the attempt, not from the
/// last success, and lookups that arrive while a fetch is in flight wait for
/// it instead of starting their own. The `kid` comes from an unverified
/// bearer, so otherwise every such request would cost the identity provider
/// one fetch.
pub struct JwksCache {
    keys: Arc<RwLock<HashMap<String, DecodingKey>>>,
    jwks_url: String,
    fetcher: JwksFetcher,
    expires_at: Arc<RwLock<Instant>>,
    /// When a fetch was last started, by a lookup or by the background task.
    last_attempt: Arc<RwLock<Instant>>,
    /// Held for the duration of a lookup-triggered fetch.
    refresh_gate: Mutex<()>,
    /// Bumped when a lookup-triggered fetch ends, however it ends (success,
    /// failure, or the request that ran it being dropped). A lookup that saw
    /// it change while waiting on `refresh_gate` rides on that fetch.
    fetches_ended: AtomicU64,
    min_refresh_interval: Duration,
    max_ttl: Duration,
    /// The background refresher, aborted when the cache is dropped (a
    /// per-endpoint verifier that is no longer used must not keep polling
    /// its IdP forever).
    background: std::sync::Mutex<Option<tokio::task::AbortHandle>>,
}

impl Drop for JwksCache {
    fn drop(&mut self) {
        if let Some(handle) = self
            .background
            .get_mut()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            handle.abort();
        }
    }
}

impl JwksCache {
    /// Create a new JWKS cache.
    ///
    /// Does not fetch keys — call `initial_fetch()` before use.
    pub fn new(jwks_url: &str, min_refresh_interval_secs: u64) -> Self {
        Self {
            keys: Arc::new(RwLock::new(HashMap::new())),
            jwks_url: jwks_url.to_string(),
            fetcher: JwksFetcher::new(),
            expires_at: Arc::new(RwLock::new(Instant::now())),
            last_attempt: Arc::new(RwLock::new(
                Instant::now() - Duration::from_secs(min_refresh_interval_secs + 1),
            )),
            refresh_gate: Mutex::new(()),
            fetches_ended: AtomicU64::new(0),
            min_refresh_interval: Duration::from_secs(min_refresh_interval_secs),
            max_ttl: DEFAULT_CACHE_TTL,
            background: std::sync::Mutex::new(None),
        }
    }

    /// Fetches through `client` instead of the default one (an outbound
    /// policy enforcing client for administrator-entered JWKS URLs).
    pub fn with_http_client(mut self, client: reqwest::Client) -> Self {
        self.fetcher = JwksFetcher::with_client(client);
        self
    }

    /// The JWKS URL this cache fetches.
    pub fn jwks_url(&self) -> &str {
        &self.jwks_url
    }

    /// Whether a key set has been fetched at least once and holds keys.
    pub async fn has_keys(&self) -> bool {
        !self.keys.read().await.is_empty()
    }

    /// Caps how long a fetched key set is trusted before it is refetched,
    /// whatever the IdP's `Cache-Control` says (or when it says nothing, as
    /// Keycloak does). This bounds how long a key the IdP has retired — or
    /// revoked after a compromise — keeps validating tokens here.
    pub fn with_max_ttl(mut self, max_ttl_secs: u64) -> Self {
        self.max_ttl = Duration::from_secs(max_ttl_secs.max(1));
        self
    }

    /// Perform the initial JWKS fetch. Must be called before serving requests.
    ///
    /// Also spawns a background task to refresh keys before expiry.
    pub async fn initial_fetch(&self) -> Result<(), AuthError> {
        // Redacted: a JWKS URL may carry userinfo or a query credential (#2149).
        info!(url = %redact_url(&self.jwks_url), "Performing initial JWKS fetch");
        self.gated_refresh().await?;
        self.spawn_background_refresh();
        Ok(())
    }

    /// Start the cache without requiring the IdP to be reachable right now.
    ///
    /// Tries the initial fetch and, whatever its outcome, spawns the
    /// background refresher. When the IdP is down at startup the server still
    /// comes up: every token is refused (`401`/`503`) until a refresh — on the
    /// first unknown `kid`, or the background retry — reaches the JWKS. Use
    /// [`initial_fetch`](Self::initial_fetch) to fail fast instead.
    pub async fn start(&self) {
        info!(url = %redact_url(&self.jwks_url), "Performing initial JWKS fetch");
        if let Err(err) = self.gated_refresh().await {
            warn!(
                url = %redact_url(&self.jwks_url),
                error = %err,
                "Initial JWKS fetch failed; starting anyway and retrying in the background"
            );
        }
        self.spawn_background_refresh();
    }

    /// Get the decoding key for a given key ID.
    ///
    /// If the `kid` is not found, triggers a rate-limited refresh and retries.
    pub async fn get_key(&self, kid: &str) -> Result<DecodingKey, AuthError> {
        // Try cached keys first
        {
            let keys = self.keys.read().await;
            if let Some(key) = keys.get(kid) {
                return Ok(key.clone());
            }
        }

        // Unknown kid — try refreshing (rate-limited)
        debug!(kid, "Key not found in cache, attempting refresh");
        self.try_refresh().await?;

        // Retry after refresh
        let keys = self.keys.read().await;
        keys.get(kid).cloned().ok_or_else(|| AuthError::UnknownKid {
            kid: kid.to_string(),
        })
    }

    /// Attempt a refresh: join a fetch in flight, else respect the interval.
    ///
    /// The gate is taken before the interval check. `last_attempt` is armed
    /// when a fetch starts, so checking it first would turn away the lookups
    /// that arrive mid-fetch, including legitimate tokens naming a key the
    /// identity provider just rotated in; waiting instead lets them read the
    /// keys that fetch brings back. Comparing `fetches_ended` rather than the
    /// clock also coalesces concurrent lookups when the interval is zero.
    async fn try_refresh(&self) -> Result<(), AuthError> {
        let seen = self.fetches_ended.load(Ordering::Acquire);
        let _flight = self.refresh_gate.lock().await;
        if self.fetches_ended.load(Ordering::Acquire) != seen {
            debug!("JWKS fetch finished while waiting, reading its keys");
            return Ok(());
        }
        if self.attempted_within_interval().await {
            debug!("JWKS refresh rate-limited, skipping");
            return Ok(());
        }
        let _ended = FetchEnded(&self.fetches_ended);
        self.refresh().await
    }

    /// The initial fetch, as one flight of the single-flight gate (fork).
    ///
    /// [`start`](Self::start) fetches in the background while the server is
    /// already answering, and the fetch arms the refresh interval when it
    /// begins. A lookup arriving during it would otherwise find the interval
    /// armed, skip its own fetch and refuse a valid token as an unknown
    /// `kid`; holding the gate and counting the flight lets it wait for the
    /// keys instead, as it waits for any other fetch in flight.
    ///
    /// The initial fetch is skipped when a lookup's fetch already brought keys
    /// (it took the gate first, or finished before this ran): the verifier is
    /// shared by every endpoint naming the issuer, and the identity provider
    /// is asked once.
    async fn gated_refresh(&self) -> Result<(), AuthError> {
        let seen = self.fetches_ended.load(Ordering::Acquire);
        let _flight = self.refresh_gate.lock().await;
        if self.fetches_ended.load(Ordering::Acquire) != seen || self.has_keys().await {
            debug!("JWKS keys already fetched, skipping the initial fetch");
            return Ok(());
        }
        let _ended = FetchEnded(&self.fetches_ended);
        self.refresh().await
    }

    async fn attempted_within_interval(&self) -> bool {
        let last = self.last_attempt.read().await;
        Instant::now().duration_since(*last) < self.min_refresh_interval
    }

    /// Fetch keys from the JWKS endpoint and update the cache. The attempt
    /// arms the refresh interval before its outcome is known, so a failing
    /// identity provider is asked again no sooner than a healthy one.
    async fn refresh(&self) -> Result<(), AuthError> {
        {
            let mut last = self.last_attempt.write().await;
            *last = Instant::now();
        }
        let response = self.fetcher.fetch(&self.jwks_url).await?;

        let ttl = response
            .max_age
            .unwrap_or(DEFAULT_CACHE_TTL)
            .min(self.max_ttl);

        {
            let mut keys = self.keys.write().await;
            *keys = response.keys;
        }
        {
            let mut expires = self.expires_at.write().await;
            *expires = Instant::now() + ttl;
        }

        info!(ttl_secs = ttl.as_secs(), "JWKS cache refreshed");
        Ok(())
    }

    /// Spawn a background task that refreshes keys before they expire.
    fn spawn_background_refresh(&self) {
        let keys = Arc::clone(&self.keys);
        let expires_at = Arc::clone(&self.expires_at);
        let last_attempt = Arc::clone(&self.last_attempt);
        let url = self.jwks_url.clone();
        let fetcher = self.fetcher.clone();
        let floor = self.min_refresh_interval.max(BACKGROUND_RETRY_FLOOR);
        let max_ttl = self.max_ttl;

        let mut slot = self.background.lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_some() {
            return;
        }
        let task = tokio::spawn(async move {
            loop {
                // Sleep until shortly before expiry, never less than the
                // floor: a provider answering max-age=0 would otherwise be
                // polled in a tight loop.
                let sleep_duration = {
                    let expires = expires_at.read().await;
                    let now = Instant::now();
                    if *expires > now {
                        (*expires - now).mul_f64(0.75).max(floor)
                    } else {
                        floor
                    }
                };

                tokio::time::sleep(sleep_duration).await;

                debug!(url = %redact_url(&url), "Background JWKS refresh triggered");
                // A failing provider is retried with backoff from the floor,
                // not on the shrinking time to expiry; the keys from the last
                // good fetch are served meanwhile.
                let mut failures: u32 = 0;
                loop {
                    {
                        let mut l = last_attempt.write().await;
                        *l = Instant::now();
                    }
                    match fetcher.fetch(&url).await {
                        Ok(response) => {
                            let ttl = response.max_age.unwrap_or(DEFAULT_CACHE_TTL).min(max_ttl);
                            {
                                let mut k = keys.write().await;
                                *k = response.keys;
                            }
                            {
                                let mut e = expires_at.write().await;
                                *e = Instant::now() + ttl;
                            }
                            info!(ttl_secs = ttl.as_secs(), "Background JWKS refresh complete");
                            break;
                        }
                        Err(e) => {
                            failures += 1;
                            let delay = background_retry_delay(floor, failures);
                            warn!(
                                error = %e,
                                failures,
                                retry_in_secs = delay.as_secs(),
                                "Background JWKS refresh failed, will retry"
                            );
                            tokio::time::sleep(delay).await;
                        }
                    }
                }
            }
        });
        *slot = Some(task.abort_handle());
    }
}

/// Bumps a fetch counter when a gated fetch ends, however it ends (success,
/// failure, or the future being dropped).
struct FetchEnded<'a>(&'a AtomicU64);

impl Drop for FetchEnded<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Release);
    }
}

/// How long the background task waits before asking a failing identity
/// provider again: `floor` doubled per consecutive failure, capped at
/// [`BACKGROUND_RETRY_CEILING`], with a quarter of jitter either way so
/// replicas restarted together do not retry in step.
fn background_retry_delay(floor: Duration, failures: u32) -> Duration {
    use rand::Rng;
    let doubled = floor
        .saturating_mul(1u32 << failures.saturating_sub(1).min(16))
        .min(BACKGROUND_RETRY_CEILING);
    doubled
        .mul_f64(rand::thread_rng().gen_range(0.75..=1.25))
        .min(BACKGROUND_RETRY_CEILING)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_back_off_from_the_floor_to_the_ceiling() {
        let floor = Duration::from_secs(1);
        for (failures, expected_secs) in [(1, 1), (2, 2), (3, 4), (6, 32)] {
            let delay = background_retry_delay(floor, failures);
            let expected = Duration::from_secs(expected_secs);
            assert!(
                delay >= expected.mul_f64(0.75) && delay <= expected.mul_f64(1.25),
                "{failures} failures: {delay:?}"
            );
        }
        assert!(background_retry_delay(floor, 40) <= BACKGROUND_RETRY_CEILING);
        assert!(background_retry_delay(Duration::from_secs(10), 1) >= Duration::from_millis(7500));
    }
}

/// How long the background task waits before asking a failing identity
/// provider again: `floor` doubled per consecutive failure, capped at
/// [`BACKGROUND_RETRY_CEILING`], with a quarter of jitter either way so
/// replicas restarted together do not retry in step.
fn background_retry_delay(floor: Duration, failures: u32) -> Duration {
    use rand::Rng;
    let doubled = floor
        .saturating_mul(1u32 << failures.saturating_sub(1).min(16))
        .min(BACKGROUND_RETRY_CEILING);
    doubled
        .mul_f64(rand::thread_rng().gen_range(0.75..=1.25))
        .min(BACKGROUND_RETRY_CEILING)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_back_off_from_the_floor_to_the_ceiling() {
        let floor = Duration::from_secs(1);
        for (failures, expected_secs) in [(1, 1), (2, 2), (3, 4), (6, 32)] {
            let delay = background_retry_delay(floor, failures);
            let expected = Duration::from_secs(expected_secs);
            assert!(
                delay >= expected.mul_f64(0.75) && delay <= expected.mul_f64(1.25),
                "{failures} failures: {delay:?}"
            );
        }
        assert!(background_retry_delay(floor, 40) <= BACKGROUND_RETRY_CEILING);
        assert!(background_retry_delay(Duration::from_secs(10), 1) >= Duration::from_millis(7500));
    }
}
