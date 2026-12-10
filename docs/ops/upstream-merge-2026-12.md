# Upstream merge, December 2026 (v0.2.10 → v0.2.11 → v0.2.12 → main)

Policy (product owner, 2026-12-10): keep up with upstream
HeliosSoftware/hfs by merging each release, not by cherry-picking. One
PR-ready branch per stage, each based on the previous one:

| Stage | Upstream ref | Branch |
|---|---|---|
| 1 | `v0.2.10` | `hm/upstream-v0.2.10` |
| 2 | `v0.2.11` | `hm/upstream-v0.2.11` |
| 3 | `v0.2.12` | `hm/upstream-v0.2.12` |
| 4 | `upstream/main` `ea2988ba3` (2026-12-08) | `hm/upstream-main` |

Method as in [upstream-rebase.md](upstream-rebase.md) §6: `git merge --no-ff`
with the conflict resolutions in the merge commit, fix-ups as separate
commits, never a rebase or force-push.

General rules applied in every stage:

- Our direction wins for the console UI / design system, the built-in IdP,
  admin-auth, multi-endpoint R4/R4B/R5, the IG package manager, reindex jobs,
  validation scan, sync, CQL visualisation and the hm-* migrations.
  Upstream's security, correctness and performance logic is fitted into those
  structures.
- Where the fork had already hand-ported an upstream PR (PRs #33–#35, #61),
  the result keeps one implementation. Usually that is the fork's copy, which
  is the *later* upstream form plus fork behaviour; every line upstream added
  in the release was checked to be present or replaced.
- Upstream's schema ladder is taken verbatim (its numbers belong to upstream);
  fork changes stay on the named `hm_schema_migrations` track.

---

## Stage 1 — v0.2.10

Base: `origin/main` `85f6ebbbf`. Upstream: 196 commits, 58 PRs since v0.2.9.
**85 conflicted paths** (≈250 hunks): 74 content, 9 add/add (hand-ported
upstream suites), 2 modify/delete.

### Conflicts by area and decisions

**Bulk submit** (`rest/bulk_submit_*`, `handlers/bulk_submit.rs`,
`rest/config.rs`, `persistence/core/bulk_submit_*`, the PG/Mongo bulk-submit
stores, the two SKILL.md copies) — fork side throughout. The fork had already
ported every v0.2.10 bulk-submit change (#2621, #2632, #2651, #2687, #2700,
#2753, #2761) plus later upstream ones (#2726 JWE fetch budget, #2841 claim
cap, #3004 provider→tenant map). Kept: the fork's `http_guard` /
`OutboundPolicy` egress instead of upstream's `redirect_policy()`, per-tenant
file tokens, `allow_subscriptions`, the strict on/off env reader.

**REST authorization and scopes** (`chain_access.rs`, compartment / search /
batch / history / reindex handlers, `middleware/auth.rs`,
`patient_compartment.rs`, `rate_limit.rs`, `fhir_routes.rs`, the add/add
scope suites, `helios-auth` JWKS cache / bearer provider / scope tests) —
fork side. These are the fork's ports of #2501/#2666, #2617, #2619, #2625,
#2627, #2629, #2639, #2641, #2645, #2647, #2649, #2689, #2695, extended by
later upstream fixes (#2673, #2676, #2827, #3070). Two duplicated blocks the
auto-merge produced were removed (`no_heuristic_caching()` in
`fhir_routes.rs`, the instance-read URL rewrite in `batch.rs`); two rows the
auto-merge added to the "allowed" list of the auth middleware test
(`_history` DELETE under `patient/`) were dropped because the fork refuses
those. `lib.rs`: upstream's `HFS_SUBSCRIPTION_MESSAGING_CREDENTIAL_HOSTS`
parsing kept; its lenient `subscription_private_endpoints_allowed()` now
uses the fork's strict switch reader.

**Persistence**
- PostgreSQL schema: **`SCHEMA_VERSION` 55 → 56** (upstream #2602, quantity
  ranges: `value_quantity_high` / `value_quantity_canonical_high`, batched
  backfill, four partial indexes built `CONCURRENTLY`, rebuild of
  `idx_search_quantity_recent`). Taken verbatim, including its temporary
  `BEFORE INSERT` trigger on `search_index` that fills `high` for writers
  older than #2602 during a rolling update. The trigger has a `WHEN` clause
  that current writers never satisfy; it is created only when v56 upgrades an
  existing database. Upstream keeps it through `main` (its v57 is something
  else). The fork's doc comment on the ladder and the `fresh` parameter
  coexist.
- `postgres/backend.rs`, `tls.rs`: fork side (its TLS port #2746 is the later
  form; `tls::error_chain` is shared, upstream's local copy dropped).
- S3: fork side (#2904: an invalid bucket/argument is a 500 whose detail is
  logged, upstream v0.2.10 still answered 400).
- `tenant_registries.rs`: both — upstream's per-tenant cache cap
  (`HFS_SEARCH_PARAM_CACHE_MAX_TENANTS`, default 1024, oldest out first) is
  fitted around the fork's per-release bases; eviction also forgets the
  tenant's release stamp.
- SQLite search: both — the fork's declared reference targets and upstream's
  `_filter` registry are threaded side by side through every search / count /
  reference-values path.
- `search/mod.rs`: fork's `infer_target_type` export kept.

**Subscriptions** — `ws_manager.rs` and `handlers/ws.rs`: fork side (the fork
ported #2691/#2833/#2838/#2844 with configurable `WsLimits`; upstream's fixed
constants dropped). `rest_hook.rs`: fork's outbound-policy guard kept.
`engine/mod.rs`: fork's outbound policy plus upstream's messaging
`with_credential_hosts` (#2685). `engine/dispatch.rs` and
`tests/dispatch_backpressure.rs` stay deleted (the fork never adopted
upstream's dispatch scheduler #2018; the upstream change to it in v0.2.10 is
the egress guard, which the fork covers with the outbound policy).

**Console UI** — `hts-ui` browse templates, their test and `app.css`: fork
design system (upstream's #2609 restyles the legacy markup the fork replaced).
`ui/conformance.rs`, `ui/bulk_export.rs`, `ui/manager/pages.rs`: upstream's
#2692 is adopted on top of the fork's console session — a self-call carries
the browser's credential, else the console-session bearer; only conformance
reads (`/metadata`, SearchParameter, CompartmentDefinition) may fall back to
`HFS_OUTBOUND_BEARER_TOKEN`. Data calls (exports, imports, the manager's
audit reads) with no caller credential go out with none.

**Build / docs** — workspace version 0.2.10; every path dependency now names
0.2.10 (fork-only crates included). `serde_json` stays at the fork's
`=1.0.157` (#3595 port); `octofhir-ucum` 0.5 → **0.9.3** (upstream #2733,
correct UCUM canonical factors). README, crate READMEs and book pages: fork
text. Upstream's new `.github/dependabot.yml` is **not** taken (it would open
Dependabot PRs on this repository); `docker-lint.yml` comes in (PRs touching
the Dockerfile only).

### Behaviour changes clients may notice
- Console data self-calls no longer borrow `HFS_OUTBOUND_BEARER_TOKEN` when
  the caller brought no credential (#2692). Production signs in to the
  console, so pages keep working; an anonymous console visitor under
  `HFS_AUTH_MODE` now gets the API's 401 instead of data read with the
  server's identity.
- FHIR Messaging deliveries carry the outbound bearer only to hosts listed in
  `HFS_SUBSCRIPTION_MESSAGING_CREDENTIAL_HOSTS` (#2685). Production has no
  messaging subscriptions.
- Quantity search: `Range` values become searchable after `$reindex`; `gt` /
  `ge` / `eb` / `ap` compare the interval's upper bound (#2602). Point
  quantities match exactly as before.
- UCUM canonical factors from octofhir-ucum 0.9.3 (affects UCUM-normalised
  quantity search on unusual units).

### Environment
New, all optional with safe defaults (added to `crates/hfs/src/env_names.rs`):
`HFS_SEARCH_PARAM_CACHE_MAX_TENANTS` (1024),
`HFS_SUBSCRIPTION_MESSAGING_CREDENTIAL_HOSTS` (empty),
`HFS_SUBSCRIPTION_MESSAGING_BEARER_TOKEN` (unset). No production compose
change required.

### Migrations
HFS PostgreSQL 55 → 56 (above), plus fork migration
`hm-0041-drop-quantity-high-indexes`. HTS: no schema change.

### Dependencies
lettre 0.11.24 → 0.11.26 (RUSTSEC-2026-0665..0669, published during this
stage; `cargo audit` in hm-ci).

### Tests adapted
- `postgres_integration_fresh_schema_records_fork_migrations_by_name`: pins
  the ladder at 56.
- Subscription suites whose mock receivers listen on loopback
  (`cluster_engine`, `subscriptions_cluster_pg`, `rest_hook_integration`)
  set `allow_private_endpoints: true`, as upstream's own suites do: a
  rest-hook channel without an outbound policy now refuses private and
  loopback endpoints.
- `ws_manager`: upstream's duplicate "stops draining" test dropped (the
  fork's `a_client_that_does_not_drain_is_dropped_at_its_queue_capacity`
  covers it). `ui/tests/endpoint_switch_http.rs`: the mount no longer takes
  an outbound-auth provider (#2692).
- No test ignored.

### Performance fixes found by the bench
#2602 made every quantity-bearing write slower (Observation create −14% on
SQLite, −13% on PostgreSQL; Patient creates and Observations without a
value unchanged). Two fork-side fixes keep upstream's search semantics:

1. `perf(fhirpath)`: octofhir-ucum 0.9.3 re-parses the unit on each call and
   #2602 converts every bound of every quantity row several times;
   `canonicalize_quantity` now remembers each unit's affine canonical form
   per thread (≤1024 units, emptied when full).
2. `perf(persistence): keep point quantities out of the v56 high indexes`
   (`50cc4ebd1`): every point quantity entered `idx_search_quantity_high`
   and `idx_search_quantity_canonical_high`. Upper-bound terms are now
   rendered so a point is answered on the value column (existing
   `idx_search_quantity`) and only a proper Range on `high` through
   upstream's small `*_range` indexes; the two indexes are not created on
   SQLite and are dropped on PostgreSQL by fork migration
   `hm-0041-drop-quantity-high-indexes` (ladder v56 itself untouched;
   revisit if upstream later relies on them). 36 count searches over every
   prefix on points, Ranges, open Ranges and mg/g match upstream v0.2.10
   exactly; one deliberate difference: a legacy row whose `high` was never
   written matches as a point (upstream skipped it on upper-bound
   comparisons). SQLite and PostgreSQL plans use the quantity indexes (no
   full scan).

Known v0.2.10 search change (not from the fork): UCUM 0.9.3 boundary — a
`0.07 g` value now matches `70 mg` (ge70 mg 5→6, lt70 mg 4→3, eb70 mg 4→3 in
the check data).

### Bench (release builds, k6, base = production `85f6ebbbf`)
`scripts/bench.sh` (hfs pinned to 8 cores, k6 in docker on 8 others), fresh
database per run, alternating order. The PostgreSQL leg runs with
`HFS_TERMINOLOGY=off` (production uses the remote HTS): with the embedded
terminology server on, its ValueSet bootstrap writes into the same database
during the run and dominated the difference between builds.

| rps | SQLite base | SQLite stage 1 | Δ | PG base | PG stage 1 | Δ (medians) | Δ (median of paired rounds) |
|---|---|---|---|---|---|---|---|
| create, 1 VU | 434.3 | 430.7 | −0.8% | 135.5 | 136.9 | +1.0% | −1.9% |
| create, 8 VUs | 438.5 | 430.1 | −1.9% | 1178.7 | 1184.7 | +0.5% | +1.8% |
| read, 8 VUs | 9739 | 9757 | +0.2% | 6178 | 5980 | −3.2% | +0.2% |

SQLite: 3 alternating rounds each; PostgreSQL: 12 alternating rounds each.
The box is shared (load average 12–27 during the runs) and single
PostgreSQL rounds swing by up to ±35%, so the PostgreSQL read figure is
within noise: the PostgreSQL read path (storage/backend code) is
byte-identical to production in this stage. Before the two fixes stage 1
measured SQLite create −14% and PostgreSQL create −13%. Idle RSS of the
stage-1 binary is ~100 MB higher on SQLite runs (≈155 → 265 MB) — to be
watched in stage 2.

### Production-data rehearsal (2026-12-10 dumps)
PostgreSQL 16.15 throwaway container, dumps restored as non-superuser
owners `hfs` / `hts` (only restore error: the `pg_stat_statements`
extension comment), production compose environment with test secrets
(`HFS_SECRET_KEYS` is a fresh test key, so sealed secrets in the dump do not
open; the same holds for the baseline run). Baseline = production binary
`85f6ebbbf` on the same restore.

| | baseline 85f6ebbbf | stage 1 |
|---|---|---|
| schema_version | 55 | **56** |
| hm_schema_migrations | 17 | 17 (none re-run) |
| invalid indexes | 0 | 0 |
| trigger `trg_search_index_quantity_high` | — | present (upgrade path) |
| startup | HTS 2 s, HFS 2 s | HTS 50 s (migrates the HFS DB 55→56 via its audit store, incl. v56 backfill of 11.5k resources; disk was busy), HFS 1 s |
| smoke (44 checks) | 44 OK | 44 OK |
| ERROR lines hfs / hts | 0 / 0 | 0 / 0 |

Smoke = `/metadata`, HTS `/metadata`, console sign-in (break-glass), 26
console pages (overview, endpoint home, resources, IG packages, config,
validation scan, search parameters, subscriptions, CQL, capability
statement, audit, settings/auth, users, account, about, IdP, sync,
terminology code systems / value sets, a second endpoint), Patient search /
read, Observation sorted and `value-quantity` search, `_summary=count`,
create / update / PATCH / history / delete / 410, anonymous write refused
(403, write-protect), HTS `$expand` and two `$lookup`s, `code:in` through
HTS, `$reindex-status`. The first write after the migration took ~0.6 s
(cold cache after the 2.2 GB template copy); repeated: 23–32 ms.

---

## Stage 2 — v0.2.11

Base: `hm/upstream-v0.2.10`. Upstream: 411 commits. **147 conflicted
paths** (~500 hunks; 14 add/add, 2 modify/delete). Merge `cdc5a8e77`, then
stage 1's later fixes merged in (`e00aaf815`).

### Conflicts by area and decisions

**Schema** — upstream ladder v56 → **v57** (#2664 `bulk_manifests.attempts`)
taken. The fork had shipped the same column as `hm-0060-bulk-manifest-attempts`;
that name stays registered (production has it recorded) and runs the same
idempotent function, so there is one code path. Stage 1's `hm-0041` kept.

**Persistence** — upstream #2731 (unfiltered date-sorted search walks the
date index) is chained before the fork's broad-conjunction walk (filtered
searches); they never apply to the same query. #2962 makes the value
extractor version-aware (`instant` typing differs between releases); in the
fork the version is the tenant's endpoint release (R4/R4B/R5 side by side),
not the backend default — new `TenantSearchRegistries::release_for`.
`serves_search_param` (#2508, `/metadata` lists only parameters search
serves) added next to the fork's `distinct_meta_values`.

**Bulk submit / auth** — upstream #2903 (`HFS_BULK_SUBMIT_ALLOW_PRIVATE_NETWORKS`,
its egress resolver) is **not** adopted: every `$bulk-submit` fetch and
OAuth call already goes through the fork's outbound policy
(`HFS_OUTBOUND_ALLOW`), which refuses loopback/private/link-local/metadata
addresses by literal, DNS resolution and redirect. Upstream's tenant-first
fetcher trait and `new_with` constructors taken (the fork's `*_for` variants
removed). #2849 strict reader for non-CLI settings adopted, keeping the
fork's boolean spellings (yes/no/on/off).

**REST** — fork scope/compartment layers kept (they already held the
v0.2.11 ports or later forms); `AuthMiddlewareState.public_base_url`
(session-cookie foreign-write check against `HFS_BASE_URL`); WebSocket
binding-token cap (16 unused per subscription → 429, single-instance mode);
validation constraint time budget.

**Subscriptions** — fork cluster engine kept, upstream dispatch scheduler
still not adopted. Ported: #2814 (a `$purge` of a tenant/type/instance drops
the derived subscriptions/topics at once — before, until restart; a tenant
deregistration alone keeps them), 13ce7d2e3 (a rewrite that cannot be
registered retires the old registration). Auto-merged: skipped routing/
framing headers, 64-header cap (400), pinned SMTP envelope sender.

**HTS** — fork identity model, pool tuning, caches and tx-ecosystem
behaviour kept. Adopted: authority checks on CodeSystem/ValueSet/ConceptMap
writes (#2781/#2905; a weaker import of an owner-ranked artifact is refused,
409), ConceptMap `authority_rank`, native-rank backfill (#2899),
`HTS_MAX_EXPANSION_SIZE_CEILING` (100000) capping `X-TOO-COSTLY-THRESHOLD`
and `limit` (#2778), tree expansions held to the limit (#2779), `$closure`
≤1000 concepts (#2859), regex filters ≤1024 bytes (#2880, the 30 s default
statement timeout itself not adopted: admin/IG imports run over HTTP),
cross-site write refusal on standalone HTS (#2947). Not adopted (follow-up):
byte-budgeted handler caches (#2790), SQLite expansion cache redesign
(#2792/#2794).

**FHIRPath / validator / SoF** — fork validator engine (its own linear
navigation fix) with upstream's parsed-expression cache cap, constraint
time budget, `ResourceNotLoaded` (#3221), 32-bit integer / integer64 /
leap-second checks, inline-resource `resourceType` checks; FHIRPath
`resolution_root` (#2969: `#id` resolves only within the record's own
contained resources); terminology error text limited to OperationOutcome
text (#2960); SoF source hardening (#3140 final form,
`SOF_SERVER_SOURCE_MAX_BYTES`).

**Console UI** — fork design system and navigation. Adopted: #2943 path
segment checks on self-calls, cross-site form-post refusal, unverified
session tokens get no tenant reads, editor size budget (5,000 nodes /
20,000 render items → JSON view), Import page token URL must be a trusted
Data Provider origin (`HFS_BULK_SUBMIT_TRUSTED_PROVIDERS`; production does
not configure the Import page's client assertion). #2930 htmx history
cache **off** (no PHI in localStorage) with Back/Forward restored **in
place**: on a history miss the shell fetches the page with
`HX-History-Restore-Request` and swaps `#main` through the same pipeline as
an in-place navigation (title, metas, body classes, page type, sidebar),
`refreshOnHistoryMiss:false`, leftover `htmx-history-cache` entries are
deleted at startup; the nav-state guard asserts no document navigation and
an empty htmx history key.

### Owner decisions (2026-12-11)
1. #3221 unloadable resource → error (422 under `enforce`): accepted.
2. HTS re-imports bundled `.tgz` packages once when `authority_rank` is
   added: accepted only as background work — see rehearsal.
3. Unparsable numeric settings stop startup: accepted; every numeric
   `HFS_*`/`HTS_*` value in the production compose is a plain integer and
   parses.
4. History cache off, but no reload on Back/Forward (above).
