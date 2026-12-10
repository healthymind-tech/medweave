//! Subscription engine configuration.

use std::time::Duration;

/// Configuration for the subscription engine.
#[derive(Debug, Clone)]
pub struct SubscriptionConfig {
    /// Maximum resource events retained by the nonblocking write ingress.
    /// New data events are shed when this queue is full.
    pub event_queue_capacity: usize,

    /// Global budget for queued and active event notifications, including
    /// notifications sleeping between retry attempts.
    pub max_pending_notifications: usize,

    /// Maximum pending notifications for one tenant/subscription, including
    /// its active notification. This is capped at the global budget.
    pub per_subscription_queue_capacity: usize,

    /// Share of [`Self::max_pending_notifications`] one tenant's
    /// subscriptions may hold together, so that one tenant's slow or failing
    /// receivers cannot shed every other tenant's notifications (upstream
    /// #2863). `None` is half the global budget. The effective share is kept
    /// between [`Self::per_subscription_queue_capacity`] and the global budget.
    pub max_pending_notifications_per_tenant: Option<usize>,

    /// Bounds on the WebSocket channel (upstream #2833, #2691, #2838, #2844).
    pub ws: WsLimits,

    /// Maximum channel attempts running simultaneously. Retry sleeps do not
    /// hold an attempt slot. A value of one serializes channel attempts.
    pub dispatch_concurrency: usize,

    /// Maximum activation flows running simultaneously, shared by live writes
    /// and startup rehydration.
    pub handshake_concurrency: usize,

    /// Maximum number of retry attempts for failed deliveries.
    pub max_retries: u32,

    /// Initial delay before the first retry.
    pub retry_initial_delay: Duration,

    /// Maximum delay between retries.
    pub retry_max_delay: Duration,

    /// Backoff multiplier for exponential backoff.
    pub retry_backoff_factor: f64,

    /// Delay before the first activation handshake attempt.
    pub handshake_initial_delay: Duration,

    /// Maximum number of activation handshake attempts.
    pub handshake_max_attempts: u32,

    /// Initial delay before retrying a failed activation handshake.
    pub handshake_retry_initial_delay: Duration,

    /// Maximum delay between activation handshake retries.
    pub handshake_retry_max_delay: Duration,

    /// How often to check for heartbeats that are due.
    pub heartbeat_check_interval: Duration,

    /// Number of consecutive failures before transitioning to `error` status.
    pub error_threshold: u32,

    /// Number of consecutive failures before transitioning to `off` status.
    pub off_threshold: u32,

    /// Supported channel types.
    pub supported_channel_types: Vec<String>,

    /// Lifetime of WebSocket binding tokens in seconds.
    pub ws_token_lifetime_secs: i64,

    /// When `true`, rest-hook delivery to private/loopback/link-local IPs is
    /// permitted. Default `false`: the endpoint is chosen by whoever writes
    /// the Subscription. Set `HFS_SUBSCRIPTION_ALLOW_PRIVATE_ENDPOINTS=true`
    /// to opt in (local development and CI). The messaging channel has its
    /// own copy in [`MessagingSettings::allow_private_endpoints`].
    pub allow_private_endpoints: bool,

    /// SMTP settings for the email channel. `None` disables the email dispatcher.
    pub smtp: Option<SmtpSettings>,

    /// FHIR Messaging channel settings. `None` disables the messaging dispatcher.
    pub messaging: Option<MessagingSettings>,

    /// Whether server-driven status transitions are written back into the
    /// stored `Subscription` resource (issue #357).
    ///
    /// `true` (the default) makes the engine's own decisions durable and
    /// visible: a subscription it activated reads back `active`, and one its
    /// delivery circuit breaker turned `off` stays `off` across a restart
    /// instead of resuming delivery to a dead endpoint.
    ///
    /// Set `HFS_SUBSCRIPTION_PERSIST_STATUS=false` to restore the previous
    /// in-memory-only behaviour. That is the kill switch for the case where
    /// this write-back is itself the incident: it costs at most three writes
    /// per subscription lifetime, but it does write to the primary backend from
    /// the delivery path.
    pub persist_status: bool,

    /// How long a single status write-back may take before it is abandoned.
    ///
    /// A hung backend must not pin the spawned dispatch task that is waiting on
    /// it. On timeout the transition stays in memory and is logged at `error`.
    pub status_write_timeout: Duration,

    /// Maximum status write-backs in flight at once.
    ///
    /// A subscriber outage can trip every subscription in a tenant at nearly the
    /// same instant; without a bound those transitions would each check out a
    /// backend connection and could starve ordinary reads.
    pub status_write_concurrency: usize,

    /// Number of most recent notification events remembered per subscription
    /// so `$events` can replay them (event number, timestamp and focus
    /// reference only, never the resource body). The history is in memory, like
    /// the event counter, and is empty after a restart. `0` disables it.
    pub event_history_size: usize,

    /// Where rest-hook (and message) notifications may be delivered: the
    /// endpoint comes from a client-written Subscription, so the server
    /// refuses internal addresses unless allow-listed — on the URL, after DNS
    /// resolution and on every redirect. `None` delivers anywhere (library
    /// default; the server sets `HFS_OUTBOUND_ALLOW`'s policy unless
    /// `HFS_SUBSCRIPTION_ALLOW_PRIVATE_ENDPOINTS=true`).
    pub outbound_policy: Option<helios_endpoints::OutboundPolicy>,
}

/// FHIR Messaging channel configuration.
#[derive(Debug, Clone)]
pub struct MessagingSettings {
    /// Endpoint URL placed in `MessageHeader.source.endpoint`. Typically the
    /// HFS base URL (`HFS_BASE_URL`).
    pub source_endpoint: String,

    /// When `true`, dispatch to endpoints that are, or resolve to,
    /// private/loopback/link-local IPs is permitted.
    /// Default `false` (SSRF guard on). Set
    /// `HFS_SUBSCRIPTION_ALLOW_PRIVATE_ENDPOINTS=true` to opt in.
    pub allow_private_endpoints: bool,

    /// Receivers (`host` or `host:port`) that may be sent the server's
    /// outbound credential (`HFS_SUBSCRIPTION_MESSAGING_BEARER_TOKEN`, else
    /// `HFS_OUTBOUND_BEARER_TOKEN`) when the
    /// Subscription supplies no `Authorization` header of its own. Empty by
    /// default: the endpoint is chosen by whoever writes the Subscription, so
    /// no receiver gets the credential until the operator names it here
    /// (`HFS_SUBSCRIPTION_MESSAGING_CREDENTIAL_HOSTS`).
    pub credential_hosts: Vec<String>,
}

impl Default for SubscriptionConfig {
    fn default() -> Self {
        Self {
            event_queue_capacity: 1024,
            max_pending_notifications: 1024,
            per_subscription_queue_capacity: 32,
            max_pending_notifications_per_tenant: None,
            ws: WsLimits::default(),
            dispatch_concurrency: 64,
            handshake_concurrency: 8,
            max_retries: 10,
            retry_initial_delay: Duration::from_secs(1),
            retry_max_delay: Duration::from_secs(60),
            retry_backoff_factor: 2.0,
            handshake_initial_delay: Duration::ZERO,
            handshake_max_attempts: 1,
            handshake_retry_initial_delay: Duration::from_secs(1),
            handshake_retry_max_delay: Duration::from_secs(60),
            heartbeat_check_interval: Duration::from_secs(30),
            error_threshold: 3,
            off_threshold: 10,
            supported_channel_types: vec!["rest-hook".to_string()],
            ws_token_lifetime_secs: 30,
            allow_private_endpoints: false,
            smtp: None,
            messaging: None,
            persist_status: true,
            status_write_timeout: Duration::from_secs(5),
            status_write_concurrency: 4,
            event_history_size: 100,
            outbound_policy: None,
        }
    }
}

impl SubscriptionConfig {
    /// Resolve invalid direct-API capacities before constructing channels or
    /// semaphores. This remains synchronous and needs no Tokio runtime.
    pub(crate) fn normalize_dispatch_limits(mut self) -> Self {
        let defaults = Self::default();
        for (name, capacity, fallback) in [
            (
                "event_queue_capacity",
                &mut self.event_queue_capacity,
                defaults.event_queue_capacity,
            ),
            (
                "max_pending_notifications",
                &mut self.max_pending_notifications,
                defaults.max_pending_notifications,
            ),
            (
                "per_subscription_queue_capacity",
                &mut self.per_subscription_queue_capacity,
                defaults.per_subscription_queue_capacity,
            ),
            (
                "dispatch_concurrency",
                &mut self.dispatch_concurrency,
                defaults.dispatch_concurrency,
            ),
            (
                "handshake_concurrency",
                &mut self.handshake_concurrency,
                defaults.handshake_concurrency,
            ),
        ] {
            if *capacity == 0 || *capacity > tokio::sync::Semaphore::MAX_PERMITS {
                tracing::warn!(
                    setting = name,
                    configured = *capacity,
                    effective = fallback,
                    "Invalid subscription dispatch limit; using default"
                );
                *capacity = fallback;
            }
        }
        if self.per_subscription_queue_capacity > self.max_pending_notifications {
            tracing::warn!(
                configured = self.per_subscription_queue_capacity,
                effective = self.max_pending_notifications,
                "Subscription queue capacity exceeds global notification budget; clamping"
            );
            self.per_subscription_queue_capacity = self.max_pending_notifications;
        }
        let share = match self.max_pending_notifications_per_tenant {
            Some(share) if share == 0 || share > tokio::sync::Semaphore::MAX_PERMITS => {
                tracing::warn!(
                    setting = "max_pending_notifications_per_tenant",
                    configured = share,
                    "Invalid subscription dispatch limit; using half the global budget"
                );
                self.max_pending_notifications / 2
            }
            Some(share) => share,
            None => self.max_pending_notifications / 2,
        };
        self.max_pending_notifications_per_tenant = Some(share.clamp(
            self.per_subscription_queue_capacity,
            self.max_pending_notifications,
        ));
        self.ws = self.ws.normalized();
        self
    }

    /// The effective per-tenant share of the notification budget (after
    /// [`Self::normalize_dispatch_limits`]).
    pub fn tenant_notification_share(&self) -> usize {
        self.max_pending_notifications_per_tenant
            .unwrap_or(self.max_pending_notifications / 2)
            .clamp(
                self.per_subscription_queue_capacity
                    .min(self.max_pending_notifications),
                self.max_pending_notifications,
            )
    }
}

/// Bounds on the WebSocket subscription channel.
///
/// An upgraded socket is outside the HTTP request timeout and the body
/// limits, so each of these is what keeps one peer from holding server memory
/// or a handler task indefinitely:
///
/// - the largest message the route reads (the protocol reads one
///   `bind-with-token <token>` line and ignores everything after it; an
///   oversized message is closed with 1009),
/// - a bounded queue of notifications per bound client — a client that stops
///   reading is dropped once it is full, and its backlog is not delivered,
/// - caps on clients per subscription and connections per tenant,
/// - deadlines for the bind message and for each frame sent,
/// - a server ping and an idle timeout, so a half-open connection is noticed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WsLimits {
    /// Largest message or frame read from a client (`HFS_SUBSCRIPTION_WS_MAX_MESSAGE_BYTES`).
    pub max_message_bytes: usize,
    /// Notifications a bound client may have waiting (`HFS_SUBSCRIPTION_WS_QUEUE_CAPACITY`).
    pub queue_capacity: usize,
    /// Clients one subscription may have bound at once
    /// (`HFS_SUBSCRIPTION_WS_MAX_CLIENTS_PER_SUBSCRIPTION`).
    pub max_clients_per_subscription: usize,
    /// Bound clients one tenant may have at once, over all its subscriptions
    /// (`HFS_SUBSCRIPTION_WS_MAX_CONNECTIONS_PER_TENANT`).
    pub max_connections_per_tenant: usize,
    /// How long a connection may take to send its bind message
    /// (`HFS_SUBSCRIPTION_WS_BIND_TIMEOUT_SECS`).
    pub bind_timeout: Duration,
    /// How long a bound client may take to accept one frame
    /// (`HFS_SUBSCRIPTION_WS_SEND_TIMEOUT_SECS`).
    pub send_timeout: Duration,
    /// How often the server pings a bound client; zero disables
    /// (`HFS_SUBSCRIPTION_WS_PING_INTERVAL_SECS`).
    pub ping_interval: Duration,
    /// A bound client from which nothing (a pong included) is heard for this
    /// long is closed; zero disables (`HFS_SUBSCRIPTION_WS_IDLE_TIMEOUT_SECS`).
    pub idle_timeout: Duration,
}

impl Default for WsLimits {
    fn default() -> Self {
        Self {
            max_message_bytes: 4 * 1024,
            queue_capacity: 256,
            max_clients_per_subscription: 16,
            max_connections_per_tenant: 256,
            bind_timeout: Duration::from_secs(10),
            send_timeout: Duration::from_secs(30),
            ping_interval: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(90),
        }
    }
}

impl WsLimits {
    /// The environment variables [`Self::from_lookup`] reads.
    pub const ENV_VARS: [&'static str; 8] = [
        "HFS_SUBSCRIPTION_WS_MAX_MESSAGE_BYTES",
        "HFS_SUBSCRIPTION_WS_QUEUE_CAPACITY",
        "HFS_SUBSCRIPTION_WS_MAX_CLIENTS_PER_SUBSCRIPTION",
        "HFS_SUBSCRIPTION_WS_MAX_CONNECTIONS_PER_TENANT",
        "HFS_SUBSCRIPTION_WS_BIND_TIMEOUT_SECS",
        "HFS_SUBSCRIPTION_WS_SEND_TIMEOUT_SECS",
        "HFS_SUBSCRIPTION_WS_PING_INTERVAL_SECS",
        "HFS_SUBSCRIPTION_WS_IDLE_TIMEOUT_SECS",
    ];

    /// Reads the `HFS_SUBSCRIPTION_WS_*` variables through `lookup`. An unset
    /// variable keeps its default; a set one that is not a valid value is an
    /// error naming the variable and its value, so a misspelt limit cannot
    /// silently run on the default. All errors are collected.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let d = Self::default();
        let mut errors = Vec::new();
        let mut read = |name: &str, default: u64, min: u64, max: u64, what: &str| -> u64 {
            let Some(raw) = lookup(name) else {
                return default;
            };
            match raw.trim().parse::<u64>() {
                Ok(v) if (min..=max).contains(&v) => v,
                _ => {
                    errors.push(format!("{name}={raw:?} is not {what}"));
                    default
                }
            }
        };
        let cap = tokio::sync::Semaphore::MAX_PERMITS as u64;
        let limits = Self {
            max_message_bytes: read(
                Self::ENV_VARS[0],
                d.max_message_bytes as u64,
                256,
                16 * 1024 * 1024,
                "a byte count from 256 to 16777216",
            ) as usize,
            queue_capacity: read(
                Self::ENV_VARS[1],
                d.queue_capacity as u64,
                1,
                cap,
                "a positive integer",
            ) as usize,
            max_clients_per_subscription: read(
                Self::ENV_VARS[2],
                d.max_clients_per_subscription as u64,
                1,
                cap,
                "a positive integer",
            ) as usize,
            max_connections_per_tenant: read(
                Self::ENV_VARS[3],
                d.max_connections_per_tenant as u64,
                1,
                cap,
                "a positive integer",
            ) as usize,
            bind_timeout: Duration::from_secs(read(
                Self::ENV_VARS[4],
                d.bind_timeout.as_secs(),
                1,
                3600,
                "a number of seconds from 1 to 3600",
            )),
            send_timeout: Duration::from_secs(read(
                Self::ENV_VARS[5],
                d.send_timeout.as_secs(),
                1,
                3600,
                "a number of seconds from 1 to 3600",
            )),
            ping_interval: Duration::from_secs(read(
                Self::ENV_VARS[6],
                d.ping_interval.as_secs(),
                0,
                86_400,
                "a number of seconds from 0 (off) to 86400",
            )),
            idle_timeout: Duration::from_secs(read(
                Self::ENV_VARS[7],
                d.idle_timeout.as_secs(),
                0,
                86_400,
                "a number of seconds from 0 (off) to 86400",
            )),
        };
        if errors.is_empty()
            && !limits.ping_interval.is_zero()
            && !limits.idle_timeout.is_zero()
            && limits.idle_timeout <= limits.ping_interval
        {
            errors.push(format!(
                "HFS_SUBSCRIPTION_WS_IDLE_TIMEOUT_SECS ({}) must be longer than \
                 HFS_SUBSCRIPTION_WS_PING_INTERVAL_SECS ({}), or a client answering every \
                 ping would still be closed as idle",
                limits.idle_timeout.as_secs(),
                limits.ping_interval.as_secs()
            ));
        }
        if errors.is_empty() {
            Ok(limits)
        } else {
            Err(errors.join("; "))
        }
    }

    /// Zero capacities (direct API use) become the defaults.
    fn normalized(self) -> Self {
        let d = Self::default();
        let nz = |v: usize, f: usize| if v == 0 { f } else { v };
        Self {
            max_message_bytes: nz(self.max_message_bytes, d.max_message_bytes),
            queue_capacity: nz(self.queue_capacity, d.queue_capacity),
            max_clients_per_subscription: nz(
                self.max_clients_per_subscription,
                d.max_clients_per_subscription,
            ),
            max_connections_per_tenant: nz(
                self.max_connections_per_tenant,
                d.max_connections_per_tenant,
            ),
            bind_timeout: if self.bind_timeout.is_zero() {
                d.bind_timeout
            } else {
                self.bind_timeout
            },
            send_timeout: if self.send_timeout.is_zero() {
                d.send_timeout
            } else {
                self.send_timeout
            },
            ..self
        }
    }
}

/// SMTP transport encryption mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpEncryption {
    /// Plain SMTP with no transport encryption.
    None,
    /// STARTTLS — begin in plaintext and upgrade before AUTH.
    StartTls,
    /// Implicit TLS from connect (SMTPS, typically port 465).
    Tls,
}

/// SMTP client configuration for the email channel.
///
/// `Debug` redacts the password.
#[derive(Clone)]
pub struct SmtpSettings {
    /// SMTP relay host.
    pub host: String,
    /// SMTP relay port.
    pub port: u16,
    /// Optional SMTP auth username.
    pub username: Option<String>,
    /// Optional SMTP auth password.
    pub password: Option<String>,
    /// Transport encryption mode.
    pub encryption: SmtpEncryption,
    /// Default `From:` mailbox (RFC 5322). Required when email is enabled;
    /// subscription headers may override on a per-message basis.
    pub from_address: String,
    /// Optional default subject template. If absent, a built-in template is used.
    pub default_subject: Option<String>,
    /// Per-send timeout in seconds.
    pub timeout_secs: u64,
}

impl std::fmt::Debug for SmtpSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            host,
            port,
            username,
            password,
            encryption,
            from_address,
            default_subject,
            timeout_secs,
        } = self;
        f.debug_struct("SmtpSettings")
            .field("host", host)
            .field("port", port)
            .field("username", username)
            .field("password", &password.as_ref().map(|_| "[redacted]"))
            .field("encryption", encryption)
            .field("from_address", from_address)
            .field("default_subject", default_subject)
            .field("timeout_secs", timeout_secs)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smtp_settings_debug_redacts_password() {
        let settings = SmtpSettings {
            host: "smtp.example.com".into(),
            port: 587,
            username: Some("mailer".into()),
            password: Some("SMTPSECRET".into()),
            encryption: SmtpEncryption::StartTls,
            from_address: "hfs@example.com".into(),
            default_subject: None,
            timeout_secs: 30,
        };
        let debug = format!("{settings:?}");
        assert!(!debug.contains("SMTPSECRET"), "{debug}");
        assert!(debug.contains("smtp.example.com"), "{debug}");
        assert!(debug.contains("[redacted]"), "{debug}");
    }

    #[test]
    fn invalid_dispatch_limits_use_defaults_without_a_runtime() {
        let default = SubscriptionConfig::default();
        for invalid in [0, tokio::sync::Semaphore::MAX_PERMITS + 1, usize::MAX] {
            let config = SubscriptionConfig {
                event_queue_capacity: invalid,
                max_pending_notifications: invalid,
                per_subscription_queue_capacity: invalid,
                dispatch_concurrency: invalid,
                handshake_concurrency: invalid,
                ..SubscriptionConfig::default()
            }
            .normalize_dispatch_limits();
            assert_eq!(config.event_queue_capacity, default.event_queue_capacity);
            assert_eq!(
                config.max_pending_notifications,
                default.max_pending_notifications
            );
            assert_eq!(
                config.per_subscription_queue_capacity,
                default.per_subscription_queue_capacity
            );
            assert_eq!(config.dispatch_concurrency, default.dispatch_concurrency);
            assert_eq!(config.handshake_concurrency, default.handshake_concurrency);
        }
    }

    #[test]
    fn ws_limits_default_when_unset_and_read_when_valid() {
        assert_eq!(
            WsLimits::from_lookup(|_| None).unwrap(),
            WsLimits::default()
        );
        let limits = WsLimits::from_lookup(|name| {
            Some(
                match name {
                    "HFS_SUBSCRIPTION_WS_MAX_MESSAGE_BYTES" => "8192",
                    "HFS_SUBSCRIPTION_WS_QUEUE_CAPACITY" => "4",
                    "HFS_SUBSCRIPTION_WS_PING_INTERVAL_SECS" => "0",
                    "HFS_SUBSCRIPTION_WS_IDLE_TIMEOUT_SECS" => "0",
                    _ => return None,
                }
                .to_string(),
            )
        })
        .unwrap();
        assert_eq!(limits.max_message_bytes, 8192);
        assert_eq!(limits.queue_capacity, 4);
        assert!(limits.ping_interval.is_zero() && limits.idle_timeout.is_zero());
    }

    #[test]
    fn ws_limits_refuse_invalid_values_naming_the_variable() {
        for (name, value) in [
            ("HFS_SUBSCRIPTION_WS_MAX_MESSAGE_BYTES", "4k"),
            ("HFS_SUBSCRIPTION_WS_MAX_MESSAGE_BYTES", "10"),
            ("HFS_SUBSCRIPTION_WS_QUEUE_CAPACITY", "0"),
            ("HFS_SUBSCRIPTION_WS_MAX_CLIENTS_PER_SUBSCRIPTION", "-1"),
            ("HFS_SUBSCRIPTION_WS_MAX_CONNECTIONS_PER_TENANT", ""),
            ("HFS_SUBSCRIPTION_WS_BIND_TIMEOUT_SECS", "0"),
            ("HFS_SUBSCRIPTION_WS_SEND_TIMEOUT_SECS", "30s"),
            ("HFS_SUBSCRIPTION_WS_PING_INTERVAL_SECS", "abc"),
            ("HFS_SUBSCRIPTION_WS_IDLE_TIMEOUT_SECS", "1.5"),
        ] {
            let err =
                WsLimits::from_lookup(|n| (n == name).then(|| value.to_string())).unwrap_err();
            assert!(err.starts_with(&format!("{name}=")), "{name}: {err}");
        }
        let err = WsLimits::from_lookup(|n| match n {
            "HFS_SUBSCRIPTION_WS_PING_INTERVAL_SECS" => Some("60".into()),
            "HFS_SUBSCRIPTION_WS_IDLE_TIMEOUT_SECS" => Some("30".into()),
            _ => None,
        })
        .unwrap_err();
        assert!(err.contains("must be longer than"), "{err}");
    }

    #[test]
    fn tenant_share_defaults_to_half_and_is_clamped() {
        let config = SubscriptionConfig::default().normalize_dispatch_limits();
        assert_eq!(config.tenant_notification_share(), 512);
        let config = SubscriptionConfig {
            max_pending_notifications: 100,
            per_subscription_queue_capacity: 40,
            max_pending_notifications_per_tenant: Some(5),
            ..SubscriptionConfig::default()
        }
        .normalize_dispatch_limits();
        assert_eq!(config.tenant_notification_share(), 40);
        let config = SubscriptionConfig {
            max_pending_notifications: 100,
            max_pending_notifications_per_tenant: Some(1000),
            ..SubscriptionConfig::default()
        }
        .normalize_dispatch_limits();
        assert_eq!(config.tenant_notification_share(), 100);
    }

    #[test]
    fn subscriber_capacity_is_clamped_to_the_global_budget() {
        let config = SubscriptionConfig {
            max_pending_notifications: 3,
            per_subscription_queue_capacity: 9,
            event_queue_capacity: 2,
            dispatch_concurrency: 1,
            handshake_concurrency: 1,
            ..SubscriptionConfig::default()
        }
        .normalize_dispatch_limits();
        assert_eq!(config.per_subscription_queue_capacity, 3);
        assert_eq!(config.max_pending_notifications, 3);
        assert_eq!(config.event_queue_capacity, 2);
        assert_eq!(config.dispatch_concurrency, 1);
        assert_eq!(config.handshake_concurrency, 1);
    }
}
