//! Which resource types of a tenant need a search-index rebuild, and why.
//!
//! A tenant's search index goes stale when one of its stored
//! `SearchParameter`s is added, changed or removed — by a package install,
//! upgrade or uninstall, or by a plain REST write. Resources stored before
//! the change keep the index entries of the old definitions until `$reindex`
//! rebuilds them; resources written after it are indexed under the new ones.
//!
//! # The model
//!
//! Rather than hooking every write path that can touch a `SearchParameter`
//! (REST create/update/patch/delete, transactions, bulk ingest, the package
//! manager…), the tracker compares two *signature sets*:
//!
//! - **current** — the tenant's effective stored `SearchParameter`s, read
//!   from its search registry (`source = Stored`, `status = active`; built-in
//!   and spec parameters never count, so the startup seeding is invisible);
//! - **indexed** — per resource type, the stored parameters that applied to
//!   it when the last successful rebuild covering that type *started*. A
//!   whole-tenant rebuild records one set for every type; a type-scoped
//!   rebuild overrides it for its own types. A tenant never rebuilt has the
//!   empty set (only built-ins).
//!
//! A signature is a short hash over what extraction depends on (code, type,
//! expression, bases, targets, components), keyed by canonical URL, so an
//! edit that changes nothing indexable (a description) is not a change.
//!
//! A type is **pending** when its two sets differ *and* it has stored
//! resources. A type whose sets differ but which holds no resources is
//! trivially fresh — nothing was indexed under the old definitions — and is
//! recorded as such the moment that is seen, so resources written to it
//! later (indexed under the new definitions) never make it pending.
//!
//! Recording the set captured at a rebuild's *start* is what keeps a newer
//! change pending: a rebuild that started before a `SearchParameter` changed
//! records the old signature, which still differs from the current one.
//!
//! # When it is evaluated
//!
//! On every [`ReindexFreshness::pending`] (the `$reindex-status` read) and,
//! debounced, shortly after any tenant `SearchParameter` write (the registry's
//! invalidation hook) — so the first time a change was seen, reported as
//! `since`, is close to when it happened, and empty types are marked fresh
//! before data arrives in them.
//!
//! # Persistence
//!
//! One JSON document per tenant in a [`ReindexFreshnessStore`]
//! (`hfs_reindex_freshness` on SQLite and PostgreSQL), so the state survives
//! restarts; other backends keep it in memory.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::core::package_registry::{PackageStore, TARGET_HFS};
use crate::core::reindex_freshness::{
    INDEX_REVISION_URL_PREFIX, INDEX_REVISIONS, INDEX_REVISIONS_KEY, IndexRevision,
    MemoryFreshnessStore, ReindexFreshnessStore, recorded_revisions,
};
use crate::error::StorageResult;
use crate::tenant::{TenantContext, TenantId, TenantPermissions};

use super::registry::{SearchParameterDefinition, SearchParameterSource};
use super::reindex::{ReindexCoverage, ReindexSource};
use super::tenant_registries::TenantSearchRegistries;

/// How long resource counts are reused before they are read again.
const COUNT_TTL: Duration = Duration::from_secs(20);
/// How long after a `SearchParameter` write the tenant is evaluated, so a
/// package install's many writes coalesce into one evaluation (and the write
/// has committed).
const OBSERVE_DELAY: Duration = Duration::from_millis(1500);
/// Base types that make a parameter apply to every resource type.
const WILDCARD_BASES: [&str; 2] = ["Resource", "DomainResource"];

/// What one stored `SearchParameter` contributes to extraction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpSig {
    /// The parameter code.
    #[serde(rename = "c")]
    pub code: String,
    /// Hash of everything extraction depends on.
    #[serde(rename = "h")]
    pub hash: String,
    /// Base resource types.
    #[serde(rename = "b")]
    pub base: Vec<String>,
}

impl SpSig {
    fn of(def: &SearchParameterDefinition) -> Self {
        let mut base = def.base.clone();
        base.sort();
        base.dedup();
        let mut targets = def.target.clone().unwrap_or_default();
        targets.sort();
        let components = def
            .component
            .iter()
            .flatten()
            .map(|c| format!("{}={}", c.definition, c.expression))
            .collect::<Vec<_>>()
            .join(";");
        let canonical = format!(
            "{}\u{1f}{:?}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
            def.code,
            def.param_type,
            def.expression,
            base.join(","),
            targets.join(","),
            components
        );
        let digest = Sha256::digest(canonical.as_bytes());
        let hash = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        Self {
            code: def.code.clone(),
            hash,
            base,
        }
    }

    /// The pseudo-parameter of a built-in index revision: it applies to every
    /// resource type and never changes, so a type is pending for it exactly
    /// while its rows predate the revision.
    fn of_revision(revision: &IndexRevision) -> (String, Self) {
        (
            format!("{INDEX_REVISION_URL_PREFIX}{}", revision.id),
            Self {
                code: revision.code.to_string(),
                hash: revision.id.to_string(),
                base: vec!["Resource".to_string()],
            },
        )
    }

    fn applies_to(&self, resource_type: &str) -> bool {
        self.base
            .iter()
            .any(|b| b == resource_type || WILDCARD_BASES.contains(&b.as_str()))
    }
}

/// Stored `SearchParameter` signatures by canonical URL.
pub type IndexSignatures = BTreeMap<String, SpSig>;

fn applying(sigs: &IndexSignatures, resource_type: &str) -> IndexSignatures {
    sigs.iter()
        .filter(|(_, sig)| sig.applies_to(resource_type))
        .map(|(url, sig)| (url.clone(), sig.clone()))
        .collect()
}

/// One rebuild's record: when it started and the signatures it ran under.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Mark {
    #[serde(default)]
    at: Option<DateTime<Utc>>,
    #[serde(default)]
    sps: IndexSignatures,
}

/// A tenant's persisted record.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    v: u32,
    /// The last whole-tenant rebuild (every type).
    #[serde(default)]
    base: Mark,
    /// Per-type rebuilds newer than `base` (only the parameters applying to
    /// the type).
    #[serde(default)]
    types: BTreeMap<String, Mark>,
    /// When each pending change (`url|hash`, `url|-` for a removal) was first
    /// seen.
    #[serde(default)]
    seen: BTreeMap<String, DateTime<Utc>>,
    /// The package (`name#version`) last seen owning a parameter URL, kept
    /// while the URL is current or indexed, so a removal can be attributed.
    #[serde(default)]
    known: BTreeMap<String, String>,
}

impl Record {
    fn indexed_for(&self, resource_type: &str) -> IndexSignatures {
        match self.types.get(resource_type) {
            Some(mark) => applying(&mark.sps, resource_type),
            None => applying(&self.base.sps, resource_type),
        }
    }

    fn indexed_at(&self, resource_type: &str) -> Option<DateTime<Utc>> {
        self.types
            .get(resource_type)
            .and_then(|m| m.at)
            .or(self.base.at)
    }
}

/// How a stored parameter changed since the index was built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpChangeKind {
    /// New since the rebuild.
    Added,
    /// Its definition changed.
    Changed,
    /// Gone since the rebuild.
    Removed,
    /// Not a `SearchParameter`: the server's own row extraction changed
    /// ([`INDEX_REVISIONS`]), so rows written before the upgrade are stale.
    Upgrade,
}

impl SpChangeKind {
    /// The lowercase code.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Changed => "changed",
            Self::Removed => "removed",
            Self::Upgrade => "upgrade",
        }
    }
}

/// One stored parameter that makes types pending.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PendingChange {
    /// Canonical URL.
    pub url: String,
    /// Parameter code.
    pub code: String,
    /// What happened to it.
    pub kind: SpChangeKind,
    /// The installed package that owns (or owned) it, `name#version`.
    pub package: Option<String>,
    /// The pending types it affects.
    pub types: Vec<String>,
    /// When the change was first seen.
    pub since: DateTime<Utc>,
}

/// One pending resource type.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PendingType {
    /// The resource type.
    pub resource_type: String,
    /// Stored resources of the type (approximate: read at most
    /// [`COUNT_TTL`] ago).
    pub resources: u64,
    /// When its index was last rebuilt, if ever.
    pub indexed_at: Option<DateTime<Utc>>,
}

/// What a tenant's search index is missing.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PendingIndex {
    /// Pending types, by name.
    pub types: Vec<PendingType>,
    /// Their resources, summed.
    pub resources: u64,
    /// The earliest change still pending.
    pub since: Option<DateTime<Utc>>,
    /// The changes, by package then code.
    pub changes: Vec<PendingChange>,
}

impl PendingIndex {
    /// Nothing to rebuild.
    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }

    /// The pending type names.
    pub fn type_names(&self) -> Vec<String> {
        self.types.iter().map(|t| t.resource_type.clone()).collect()
    }
}

/// What a rebuild that ends cleanly records (captured when it starts).
pub(crate) struct FreshnessMark {
    pub(crate) freshness: Arc<ReindexFreshness>,
    pub(crate) snapshot: IndexSignatures,
    pub(crate) started_at: DateTime<Utc>,
}

impl FreshnessMark {
    pub(crate) async fn apply(self, tenant: &TenantContext, coverage: ReindexCoverage<'_>) {
        let types = match coverage {
            ReindexCoverage::Tenant => None,
            ReindexCoverage::Types(types) => Some(types),
        };
        if let Err(e) = self
            .freshness
            .mark_indexed(
                tenant.tenant_id().as_str(),
                types,
                self.snapshot,
                self.started_at,
            )
            .await
        {
            tracing::warn!(
                tenant = %tenant.tenant_id(),
                error = %e,
                "recording search index freshness failed"
            );
        }
    }
}

type CountCache = HashMap<String, HashMap<String, (Instant, u64)>>;
type TypeListCache = HashMap<String, (Instant, Vec<String>)>;

/// The per-tenant freshness tracker. One per [`ReindexOperation`](super::ReindexOperation).
pub struct ReindexFreshness {
    store: RwLock<Arc<dyn ReindexFreshnessStore>>,
    registries: Arc<TenantSearchRegistries>,
    source: Arc<dyn ReindexSource>,
    packages: RwLock<Option<Arc<dyn PackageStore>>>,
    /// One evaluation or record update per tenant at a time.
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    counts: Mutex<CountCache>,
    type_lists: Mutex<TypeListCache>,
    /// Tenants with an evaluation scheduled by a write.
    observing: Mutex<HashSet<String>>,
    /// Each tenant's last evaluation, for readers that must not wait on
    /// storage (the dashboard).
    last: Mutex<HashMap<String, PendingIndex>>,
    /// Whether writes schedule an evaluation (a persistent store is set).
    observe: std::sync::atomic::AtomicBool,
    /// Keeps the registry listener alive (the registries hold it weakly).
    _listener: Arc<dyn Fn(&str) + Send + Sync>,
}

impl ReindexFreshness {
    /// A tracker over `registries` (the current parameters) and `source`
    /// (resource counts), recording into memory until
    /// [`set_store`](Self::set_store).
    pub fn new(
        registries: Arc<TenantSearchRegistries>,
        source: Arc<dyn ReindexSource>,
    ) -> Arc<Self> {
        let tracker = Arc::new_cyclic(|weak: &Weak<Self>| {
            let weak = weak.clone();
            let listener: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |tenant: &str| {
                if let Some(me) = weak.upgrade() {
                    me.note_change(tenant);
                }
            });
            Self {
                store: RwLock::new(Arc::new(MemoryFreshnessStore::new())),
                registries: registries.clone(),
                source,
                packages: RwLock::new(None),
                locks: Mutex::new(HashMap::new()),
                counts: Mutex::new(HashMap::new()),
                type_lists: Mutex::new(HashMap::new()),
                observing: Mutex::new(HashSet::new()),
                last: Mutex::new(HashMap::new()),
                observe: std::sync::atomic::AtomicBool::new(false),
                _listener: listener,
            }
        });
        registries.add_invalidate_listener(Arc::downgrade(&tracker._listener));
        tracker
    }

    /// Persists records in `store` and starts evaluating tenants after their
    /// `SearchParameter` writes.
    pub fn set_store(&self, store: Arc<dyn ReindexFreshnessStore>) {
        *self.store.write() = store;
        self.observe
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Attributes changes to the installed packages that own the parameters.
    pub fn set_package_store(&self, packages: Arc<dyn PackageStore>) {
        *self.packages.write() = Some(packages);
    }

    /// The tenant's current stored-parameter signatures; `None` when its
    /// stored parameters could not be read (never mistaken for "none").
    pub fn snapshot(&self, tenant_id: &str) -> Option<IndexSignatures> {
        let registry = self.registries.for_tenant_checked(tenant_id)?;
        let registry = registry.read();
        let mut sigs = IndexSignatures::new();
        for url in registry.all_urls() {
            if let Some(def) = registry.get_by_url(&url)
                && def.source == SearchParameterSource::Stored
                && def.status.is_usable()
            {
                sigs.insert(url, SpSig::of(&def));
            }
        }
        sigs.extend(INDEX_REVISIONS.iter().map(SpSig::of_revision));
        Some(sigs)
    }

    fn tenant_lock(&self, tenant_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks
            .lock()
            .entry(tenant_id.to_string())
            .or_default()
            .clone()
    }

    async fn load(&self, tenant_id: &str) -> StorageResult<Record> {
        let store = self.store.read().clone();
        if let Some(record) = store
            .load_freshness(tenant_id)
            .await?
            .and_then(|doc| serde_json::from_value(doc).ok())
        {
            return Ok(record);
        }
        // Never recorded: the tenant's rows are indexed under the revisions
        // the database records for its stored data (every one when it keeps
        // no such record).
        let recorded =
            recorded_revisions(store.load_freshness(INDEX_REVISIONS_KEY).await?.as_ref());
        let mut record = Record::default();
        record.base.sps.extend(
            INDEX_REVISIONS
                .iter()
                .filter(|r| {
                    recorded
                        .as_ref()
                        .is_none_or(|ids| ids.iter().any(|id| id == r.id))
                })
                .map(SpSig::of_revision),
        );
        Ok(record)
    }

    async fn save(&self, tenant_id: &str, record: &mut Record) -> StorageResult<()> {
        record.v = 1;
        let store = self.store.read().clone();
        let doc = serde_json::to_value(&*record).unwrap_or_default();
        store.save_freshness(tenant_id, &doc).await
    }

    fn forget_counts(&self, tenant_id: &str) {
        self.counts.lock().remove(tenant_id);
        self.type_lists.lock().remove(tenant_id);
    }

    async fn count(&self, tenant: &TenantContext, resource_type: &str) -> StorageResult<u64> {
        let tenant_id = tenant.tenant_id().as_str();
        if let Some((at, n)) = self
            .counts
            .lock()
            .get(tenant_id)
            .and_then(|m| m.get(resource_type))
            && at.elapsed() < COUNT_TTL
        {
            return Ok(*n);
        }
        let n = self.source.count_resources(tenant, resource_type).await?;
        self.counts
            .lock()
            .entry(tenant_id.to_string())
            .or_default()
            .insert(resource_type.to_string(), (Instant::now(), n));
        Ok(n)
    }

    async fn stored_types(&self, tenant: &TenantContext) -> StorageResult<Vec<String>> {
        let tenant_id = tenant.tenant_id().as_str();
        if let Some((at, types)) = self.type_lists.lock().get(tenant_id)
            && at.elapsed() < COUNT_TTL
        {
            return Ok(types.clone());
        }
        let types = self.source.list_resource_types(tenant).await?;
        self.type_lists
            .lock()
            .insert(tenant_id.to_string(), (Instant::now(), types.clone()));
        Ok(types)
    }

    /// `url → name#version` for the tenant's package-owned parameters.
    async fn owners(&self, tenant_id: &str) -> HashMap<String, String> {
        let Some(packages) = self.packages.read().clone() else {
            return HashMap::new();
        };
        let rows = match packages.package_resources(tenant_id, None).await {
            Ok(rows) => rows,
            Err(e) => {
                tracing::debug!(error = %e, "reading package ownership for reindex freshness");
                return HashMap::new();
            }
        };
        let mut owners = HashMap::new();
        for row in rows {
            let r = &row.resource;
            if r.target != TARGET_HFS || r.resource_type != "SearchParameter" {
                continue;
            }
            if let Some(url) = &r.url {
                let key = format!("{}#{}", row.package_name, row.package_version);
                // An owner that wrote it beats one that found it pre-existing.
                if !r.preexisting || !owners.contains_key(url) {
                    owners.insert(url.clone(), key);
                }
            }
        }
        owners
    }

    /// What the tenant's index is missing, recording on the way the types
    /// found trivially fresh (no resources) and when each change was first
    /// seen.
    pub async fn pending(&self, tenant: &TenantContext) -> StorageResult<PendingIndex> {
        let tenant_id = tenant.tenant_id().as_str().to_string();
        let lock = self.tenant_lock(&tenant_id);
        let _guard = lock.lock().await;

        let current = self.snapshot(&tenant_id).ok_or_else(|| {
            crate::error::StorageError::Backend(crate::error::BackendError::Unavailable {
                backend_name: "search registry".to_string(),
                message: "the tenant's stored SearchParameters could not be read".to_string(),
            })
        })?;
        let mut record = self.load(&tenant_id).await?;
        let mut dirty = false;
        let now = Utc::now();

        // Every type a current or indexed parameter names.
        let mut candidates = BTreeSet::new();
        let mut wildcard = false;
        let indexed_sigs = record
            .base
            .sps
            .values()
            .chain(record.types.values().flat_map(|m| m.sps.values()));
        for sig in current.values().chain(indexed_sigs) {
            for base in &sig.base {
                if WILDCARD_BASES.contains(&base.as_str()) {
                    wildcard = true;
                } else {
                    candidates.insert(base.clone());
                }
            }
        }
        candidates.extend(record.types.keys().cloned());
        if wildcard {
            candidates.extend(self.stored_types(tenant).await?);
        }

        let mut types = Vec::new();
        // url → (kind, code, types)
        let mut changes: BTreeMap<String, (SpChangeKind, String, Vec<String>)> = BTreeMap::new();
        for resource_type in candidates {
            let now_sigs = applying(&current, &resource_type);
            let then_sigs = record.indexed_for(&resource_type);
            if now_sigs == then_sigs {
                continue;
            }
            let resources = self.count(tenant, &resource_type).await?;
            if resources == 0 {
                record.types.insert(
                    resource_type,
                    Mark {
                        at: Some(now),
                        sps: now_sigs,
                    },
                );
                dirty = true;
                continue;
            }
            let urls: BTreeSet<&String> = now_sigs.keys().chain(then_sigs.keys()).collect();
            for url in urls {
                let change = match (now_sigs.get(url), then_sigs.get(url)) {
                    (Some(now), None) => (SpChangeKind::Added, now.code.clone()),
                    (None, Some(then)) => (SpChangeKind::Removed, then.code.clone()),
                    (Some(now), Some(then)) if now.hash != then.hash => {
                        (SpChangeKind::Changed, now.code.clone())
                    }
                    _ => continue,
                };
                let change = if url.starts_with(INDEX_REVISION_URL_PREFIX) {
                    (SpChangeKind::Upgrade, change.1)
                } else {
                    change
                };
                changes
                    .entry(url.clone())
                    .or_insert_with(|| (change.0, change.1, Vec::new()))
                    .2
                    .push(resource_type.clone());
            }
            types.push(PendingType {
                indexed_at: record.indexed_at(&resource_type),
                resource_type,
                resources,
            });
        }

        // First-seen times of the live changes; drop the rest.
        let key = |url: &str, kind: SpChangeKind| match kind {
            SpChangeKind::Removed => format!("{url}|-"),
            _ => format!("{url}|{}", current.get(url).map_or("", |s| s.hash.as_str())),
        };
        let live: BTreeSet<String> = changes.iter().map(|(u, (k, _, _))| key(u, *k)).collect();
        for k in &live {
            if !record.seen.contains_key(k) {
                record.seen.insert(k.clone(), now);
                dirty = true;
            }
        }
        let before = record.seen.len();
        record.seen.retain(|k, _| live.contains(k));
        dirty |= record.seen.len() != before;

        // Package attribution, remembered for removals.
        if !changes.is_empty() {
            let owners = self.owners(&tenant_id).await;
            for (url, owner) in owners {
                if current.contains_key(&url) && record.known.get(&url) != Some(&owner) {
                    record.known.insert(url, owner);
                    dirty = true;
                }
            }
        }
        let referenced: BTreeSet<&String> = current
            .keys()
            .chain(record.base.sps.keys())
            .chain(record.types.values().flat_map(|m| m.sps.keys()))
            .collect();
        let before = record.known.len();
        let keep: BTreeSet<String> = referenced.into_iter().cloned().collect();
        record.known.retain(|url, _| keep.contains(url));
        dirty |= record.known.len() != before;

        let mut changes: Vec<PendingChange> = changes
            .into_iter()
            .map(|(url, (kind, code, types))| {
                let since = record.seen.get(&key(&url, kind)).copied().unwrap_or(now);
                PendingChange {
                    package: record.known.get(&url).cloned(),
                    url,
                    code,
                    kind,
                    types,
                    since,
                }
            })
            .collect();
        changes.sort_by(|a, b| {
            (a.package.is_none(), &a.package, a.kind, &a.code).cmp(&(
                b.package.is_none(),
                &b.package,
                b.kind,
                &b.code,
            ))
        });

        if dirty && let Err(e) = self.save(&tenant_id, &mut record).await {
            tracing::warn!(tenant = %tenant_id, error = %e, "saving search index freshness failed");
        }

        let pending = PendingIndex {
            resources: types.iter().map(|t| t.resources).sum(),
            since: changes.iter().map(|c| c.since).min(),
            types,
            changes,
        };
        self.last.lock().insert(tenant_id, pending.clone());
        Ok(pending)
    }

    /// The tenant's last evaluation, without touching storage; `None` when
    /// it was never evaluated (or a rebuild record changed since).
    pub fn cached_pending(&self, tenant_id: &str) -> Option<PendingIndex> {
        self.last.lock().get(tenant_id).cloned()
    }

    /// Records that a rebuild which started at `started_at` under `snapshot`
    /// rebuilt `types` (`None`: every type) in full. A record newer than the
    /// rebuild's start is kept.
    pub async fn mark_indexed(
        &self,
        tenant_id: &str,
        types: Option<&[String]>,
        snapshot: IndexSignatures,
        started_at: DateTime<Utc>,
    ) -> StorageResult<()> {
        let lock = self.tenant_lock(tenant_id);
        let _guard = lock.lock().await;
        let mut record = self.load(tenant_id).await?;
        match types {
            None => {
                if record.base.at.is_none_or(|at| at <= started_at) {
                    record.base = Mark {
                        at: Some(started_at),
                        sps: snapshot,
                    };
                }
                record
                    .types
                    .retain(|_, mark| mark.at.is_some_and(|at| at > started_at));
            }
            Some(types) => {
                for resource_type in types {
                    if record
                        .indexed_at(resource_type)
                        .is_none_or(|at| at <= started_at)
                    {
                        record.types.insert(
                            resource_type.clone(),
                            Mark {
                                at: Some(started_at),
                                sps: applying(&snapshot, resource_type),
                            },
                        );
                    }
                }
            }
        }
        self.save(tenant_id, &mut record).await?;
        self.forget_counts(tenant_id);
        self.last.lock().remove(tenant_id);
        Ok(())
    }

    /// A tenant wrote a `SearchParameter`: evaluate it shortly (debounced).
    fn note_change(self: &Arc<Self>, tenant_id: &str) {
        if !self.observe.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        self.last.lock().remove(tenant_id);
        self.evaluate_soon(tenant_id);
    }

    /// Evaluates the tenant in the background shortly (debounced), so a
    /// later [`cached_pending`](Self::cached_pending) has an answer.
    pub fn evaluate_soon(self: &Arc<Self>, tenant_id: &str) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if !self.observing.lock().insert(tenant_id.to_string()) {
            return;
        }
        let weak = Arc::downgrade(self);
        let tenant_id = tenant_id.to_string();
        runtime.spawn(async move {
            tokio::time::sleep(OBSERVE_DELAY).await;
            let Some(me) = weak.upgrade() else {
                return;
            };
            me.observing.lock().remove(&tenant_id);
            let tenant = TenantContext::new(
                TenantId::new(tenant_id.clone()),
                TenantPermissions::full_access(),
            );
            if let Err(e) = me.pending(&tenant).await {
                tracing::debug!(tenant = %tenant_id, error = %e, "evaluating search index freshness");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::registry::SearchParameterDefinition;
    use helios_fhir::search::types::SearchParamType;

    fn def(url: &str, code: &str, expr: &str, base: &[&str]) -> SearchParameterDefinition {
        SearchParameterDefinition::new(url, code, SearchParamType::Token, expr)
            .with_base(base.to_vec())
    }

    #[test]
    fn signature_ignores_base_order_and_tracks_the_expression() {
        let a = SpSig::of(&def("u", "c", "Patient.x", &["Patient", "Group"]));
        let b = SpSig::of(&def("u", "c", "Patient.x", &["Group", "Patient"]));
        let c = SpSig::of(&def("u", "c", "Patient.y", &["Patient", "Group"]));
        assert_eq!(a, b);
        assert_ne!(a.hash, c.hash);
        assert!(a.applies_to("Group"));
        assert!(!a.applies_to("Observation"));
        assert!(SpSig::of(&def("u", "c", "x", &["Resource"])).applies_to("Observation"));
    }

    #[test]
    fn indexed_for_prefers_the_type_mark() {
        let sig = SpSig::of(&def("u", "c", "Patient.x", &["Patient"]));
        let mut record = Record::default();
        record.base.sps.insert("u".into(), sig.clone());
        assert_eq!(record.indexed_for("Patient").len(), 1);
        assert!(record.indexed_for("Observation").is_empty());
        record.types.insert("Patient".into(), Mark::default());
        assert!(record.indexed_for("Patient").is_empty());
    }
}
