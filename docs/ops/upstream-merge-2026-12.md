# Upstream merge, December 2026 (v0.2.10 → v0.2.11 → v0.2.12 → main)

Policy (product owner, 2026-12-10): keep up with upstream
HeliosSoftware/hfs by merging each release, not by cherry-picking. One
PR-ready branch per stage, each based on the previous one:

| Stage | Upstream ref | Branch |
|---|---|---|
| 1 | `v0.2.10` | `hm/upstream-v0.2.10` |
| 2 | `v0.2.11` | `hm/upstream-v0.2.11` |
| 3 | `v0.2.12` | `hm/upstream-v0.2.12` |
| 4 | `upstream/main` `ea2988ba3` (2026-12-08) | `hm/upstream-main`, finished on `hm/upstream-stage4-finish` |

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

### HTS bootstrap re-import moved to the background (owner decision 2)
The v0.2.11 HTS migration adds `concept_maps.authority_rank` and clears the
`.tgz` bootstrap ledger, so the bundled packages are imported again once.
On the production dump this kept HTS from listening for **7 min 6 s**.
`fix(hts): re-import bundled terminology in the background when the store
has content` (`33b1b4b98`): with terminology already stored, HTS serves at
once and the directory sync + closure rebuild run in a background task
(statement-timeout guard kept; `hts import` CLI unchanged). An empty store
is still filled before listening. Each bundle is one PostgreSQL
transaction, caches are dropped per bundle and once more at the end; a
failed background sync is logged as ERROR and shown in `/health`, which
now carries `bootstrap {state, background, files_done, files_total,
elapsed_seconds}`. Remaining window: a CodeSystem whose closure is rebuilt
after its bundle commits can briefly answer hierarchy queries without it
(not exercised: SNOMED/ICD zips are unchanged and skipped).

Rehearsal: HTS listening after **11 s**; background import 346 s (17/17
files); 35 probe rounds during the import (`$expand` administrative-gender,
`$lookup` observation-category, `$validate-code` against VSAC 1.1) all 200
and identical to the post-import answers. The import reports 3 non-fatal
errors: OpenAPI JSON files inside the us.core and ips packages (not FHIR
resources; a fresh import on production `85f6ebbbf` hits the same).

### Fixes after the merge
- build: auto-merge duplicates (dependency, JWKS retry helper, bulk-submit
  fields, tests), `AuthBase.public_base_url`, the smart_access extractor
  takes the request's FHIR release (#2962), HTS maintenance connection.
- runtime: the #2731 date-walk index probe pins `current_schema()`; HL7 v2
  table import seeds unattributed like its batches (otherwise every batch
  was refused as a weaker import by #2781).
- console: Back/Forward to an error page restores in place; only a boosted
  swap (link or history restore) finishes a navigation — a live-refresh
  fragment settling mid-navigation had taken the flag (stale sidebar).
- validator schema packs R4/R4B/R5 regenerated (v0.2.11 converter);
  `env_names` regenerated (`HFS_AUDIT_OVERFLOW`, `HFS_AUDIT_WRITE_RETRIES`,
  `HFS_BULK_SUBMIT_ALLOW_PRIVATE_NETWORKS` are not read by the fork).

### Tests adapted (none ignored)
`constraint_scaling` (fork engine decides some constraints natively, outside
the time budget); `sof_operation_audit`, `sql_library_terminology_scopes`
(server-wide SQL-on-FHIR needs a token that reads every type in the fork);
`bulk_import` token test (trusted-provider list); `router_http` editor
budget tests (`ds-` classes; the fork validator reports the 4,000 empty
`contact` objects like the HL7 validator); `typed_model_agreement`
(collection entries get `fullUrl`); `unparsable_env_setting` (`yes` is a
valid fork boolean → `enabled`); `postgres_http_tests` mid-import
stale-closure assertion removed (#2794 not adopted; finalize rebuild still
asserted); `import_authority`: the owner-renames-its-map step expects the
fork's declared-id move (see "ConceptMap id claiming" below).

### Behaviour changes clients may notice
- Validation: unloadable resource → error (422 under `enforce`, #3221);
  out-of-range integer / bad integer64 / leap second are errors; inline
  resource without `resourceType` is an error; constraints past the 10 s
  budget (`HFS_VALIDATION_CONSTRAINT_BUDGET_MS`) reported as one error.
- Startup refuses an unparsable or blank numeric setting (#2849).
- HTS: weaker import of an owner-ranked artifact refused (409); expansion
  threshold/`limit` capped at `HTS_MAX_EXPANSION_SIZE_CEILING` (100000);
  hierarchical expansions over the limit → 422 even with `count`;
  `$closure` >1000 concepts → 422; regex filter >1024 bytes → 400;
  cross-site browser writes to standalone HTS → 403.
- Subscriptions: `$purge` stops delivery of erased subscriptions at once;
  >16 unused WebSocket binding tokens per subscription → 429; >64 channel
  headers → 400; routing/framing headers not forwarded.
- FHIRPath `#id` resolves only within the record's own contained resources.
- Console: Back/Forward restore in place (no reload, nothing in
  localStorage); cross-site form posts refused; very large documents open in
  the JSON view.

### Environment
New, optional: `HTS_MAX_EXPANSION_SIZE_CEILING` (100000),
`HFS_VALIDATION_CONSTRAINT_BUDGET_MS` (10000), `SOF_SERVER_SOURCE_MAX_BYTES`
(standalone sof-server only). Not read: `HFS_BULK_SUBMIT_ALLOW_PRIVATE_NETWORKS`
(#2903 covered by `HFS_OUTBOUND_ALLOW`). Production compose: no change.

### Migrations
HFS PostgreSQL 56 → 57 (#2664; the fork's `hm-0060` is the same idempotent
step). HTS: `concept_maps.authority_rank` (+ one-time native-rank backfill
and the background package re-import above).

### Production-data rehearsal
Final binary (`33b1b4b98`): HFS schema 56→57 (from 55 on the dump: 55→57),
18 hm migrations, 0 invalid indexes, HTS listening after 11 s, HFS 2 s
later, smoke 44/44 OK, 0 ERROR lines.

### Bench (base = production `85f6ebbbf`)
| rps | SQLite base | SQLite stage 2 | Δ | PG base | PG stage 2 | Δ (medians) | Δ (paired) |
|---|---|---|---|---|---|---|---|
| create, 1 VU | 425.7 | 436.9 | +2.7% | 122.2 | 122.2 | 0.0% | −2.0% |
| create, 8 VUs | 422.4 | 423.8 | +0.3% | 992.3 | 984.6 | −0.8% | −1.1% |
| read, 8 VUs | 9536 | 9423 | −1.2% | 4252 | 4220 | −0.7% | −1.0% |

SQLite 3, PostgreSQL 6 alternating rounds (`HFS_TERMINOLOGY=off` on PG).

### ConceptMap id claiming (owner decision 2026-12-11)
Upstream's `claims_id` is adopted in the fork's identity model: when maps
under different URLs declare the same id, the public id (`fhir_id`) goes to
the strongest source (authority rank first, an unranked row counting as
`AUTHORITY_UNKNOWN`; equal ranks keep the version precedence). An
unattributed import that reuses an owned map's id no longer takes over
`GET ConceptMap/{id}`; it keeps its content under its versioned id, and an
owning package that arrives second takes the id it declares. Upstream's
tests (`concept_map_owner_claims_its_id_contract`, the id-only hijack check)
are restored for SQLite and PostgreSQL; one difference kept: the same
(url, version) re-imported by its owner under a new id moves to that id
(the fork's declared-id model), where upstream keeps the stored id.

---

## Stage 3 — v0.2.12

Base: `hm/upstream-v0.2.11`. Upstream: 5 commits — SQL-on-FHIR
materialized views of stored ViewDefinitions on PostgreSQL (#3272, #3389).
9 conflicts: version strings (workspace and every path dependency now
0.2.12; `Cargo.lock`), README (fork text) and the PostgreSQL module
exports (both). Merge `e355c8a77`; stage 2's later commits merged in.

### Decision: materialized views off by default
Upstream defaults `HFS_SOF_MATERIALIZED_VIEWS` to `true`: every stored
ViewDefinition gets a stored copy kept current by triggers on `resources`
inside the writing transaction (bulk loads defer to a rebuild). MedWeave
defaults it to **`false`** (`ServerConfig::default` and the CLI/env
default; `for_testing()` keeps it on so upstream's suites still exercise
the feature). With it off, startup removes any triggers, catalog and tables
an earlier run left, and every view is compiled per query as before.
Related settings (only read when on): `HFS_SOF_MATERIALIZED_VIEWS_INTERVAL_SECS`
(5), `HFS_SOF_MATERIALIZED_VIEWS_WAIT_SECS` (15). Turning it on is a
separate, benchmarked change.

### Verification
- Production-features check clean; GitHub CI and UI workflows (below).
- Rehearsal on the production dump: HTS listening after 11 s (background
  package import running, `/health` reports it), HFS 2 s later, schema 57,
  18 hm migrations, 0 invalid indexes, smoke 44/44 OK, 0 ERROR lines. The
  only triggers on `resources` are the fork's 8 (change feed, search-index
  follow, SearchParameter epoch) — no materialized-view trigger.
- Bench stage 3 vs stage 2 (alternating; SQLite 3, PostgreSQL 6 rounds,
  `HFS_TERMINOLOGY=off` on PG):

| rps | SQLite s2 | SQLite s3 | Δ | PG s2 | PG s3 | Δ (medians) | Δ (paired) |
|---|---|---|---|---|---|---|---|
| create, 1 VU | 435.3 | 479.6 | +10.2% | 122.6 | 121.4 | −1.0% | −1.0% |
| create, 8 VUs | 429.5 | 434.0 | +1.0% | 987.9 | 988.1 | 0.0% | +0.1% |
| read, 8 VUs | 9405 | 10214 | +8.6% | 4225 | 4245 | +0.5% | +0.3% |

The write path with materialized views off equals stage 2 (the SQLite gains
are run-to-run noise on the shared box, not a code change).

### Behaviour changes, environment, migrations
None for clients with the default. No schema change (the catalog and
tables are created only when the feature is on). No compose change.

---

## Stage 4 — upstream main `ea2988ba3` (2026-12-08)

Base: `hm/upstream-v0.2.12`. Upstream: 181 commits since v0.2.12 (170
first-parent, 147 of them `fix(`), almost all security hardening. **127
conflicted paths**. Merge `13406e6fa`; build fixes `d7282fe26`; upstream
suites adapted `a7a67bb7a` / `13b29dab9`; stage 3's `sof_views` schema pin
merged in (`092c8ee2a`). Finished on `hm/upstream-stage4-finish`: the
pending ports below, upstream #3762, main's PRs #66–#68 merged in
(`9ff74e902`, below), the owner decisions of 2026-12-19 and this section.

### Conflicts by area and decisions

**Bulk submit** — upstream's egress module (#2903 and the fixes built on
it: #3295/#3605 DNS check before a proxied request, #3344/#3309 token
destination binding, #3306 redirects inside the tenant's providers, #3316
memory cap for encrypted files, #3308 minimum stream rate, #3391 JWE off
the runtime) **replaces** the fork's outbound-policy variant for
`$bulk-submit`, being the more complete of the two. The console's own
outbound calls (endpoint terminology servers, OIDC discovery, package
registries) keep `HFS_OUTBOUND_ALLOW`.

**REST** — #3433 Subscription activation handshake, #3366 panicked handler
→ 500 OperationOutcome, the large-Bundle gate (`HFS_LARGE_BUNDLE_CONCURRENCY`),
#3324 `HFS_AUTH_REQUIRE_TENANT_CLAIM` (default off), #3342 Host allow-list
(`HFS_ALLOWED_HOSTS`), #3287 request-size check, #3349/#3280/#3600 patient
scope and PATCH disclosure checks. The fork's scope/compartment layers,
per-endpoint auth and strict env reader are kept; upstream logic that
landed in them half-merged was finished on `hm/upstream-stage4-finish`
(next section).

**HTS** — fork identity model, caches and background bootstrap kept.
Adopted: the upstream limits (#3266, #3267, #3277, #3284, #3300, #3317,
#3332, #3374), #3395 element-name check, #3430 package-owned PUT → 409,
Host allow-list, #3353 opaque 500s, version-aware hierarchy keys. The
upstream identity/transaction rework is **not** adopted (every later HTS
merge will conflict there); the hts-ui framing layer is dropped in favour of
the fork CSP.

**Validator / FHIRPath** — fork engine; #3336 bounded AST cache, #3329
error classes, #3269 chain depth, #3402/#3602 slicing, #3339/#3270
FHIRPath budgets, #3348 terminology redirects only within the origin.

**Persistence / subscriptions / audit / UI** — no schema-ladder change
(PostgreSQL stays at 57); #3399 PostgreSQL `channel_binding`; #3385
supervised audit writer; #3378 bounded audit events; WebSocket queued-bytes
budget and credential deadlines; per-tenant Subscription cap; UI framing
refusal (#3355) and terminology access gating; stage 2's in-place history
restore kept. Materialized views stay off by default (stage 3).

**Not adopted** — upstream's subscription dispatch scheduler with per-tenant
shares (#3341/#3345; the fork cluster engine stays) and the lazy
stored-profile loader (#3294/#3315; the fork registers profiles on write).

### Pending ports finished (`hm/upstream-stage4-finish`)
The merge had kept five upstream security fixes compiled but inactive
(`allow(dead_code)`, a test compiled out) or reverted to the fork form "to
port later". Each is now wired into the fork's structures, with tests:

- **#3367 terminology response cap.** Upstream capped its own reqwest
  client; the fork's remote terminology calls all go through one
  `ReqwestTransport` (`HFS_TERMINOLOGY=remote`, an endpoint's own
  terminology server), so the cap is applied there and covers search
  expansion, validation, SQL-on-FHIR and the console alike: a 2xx body over
  `HFS_TERMINOLOGY_MAX_RESPONSE_BYTES` (64 MiB; `0` = no limit) fails with
  the new `TxError::ResponseTooLarge` (a declared `Content-Length` before any
  byte is read, a streamed body as soon as it passes the limit; a search
  answers `422`), and at most 64 KiB of an error body is read. The search
  client now reads an error OperationOutcome from those 64 KiB, as upstream
  does (the fork had cut every error body to 512 characters before parsing,
  so a long OperationOutcome lost its text). The embedded service is
  in-process and not capped. Upstream's four transport tests re-enabled.
- **#3290 audit of a handler's 403.** A request the scope layer granted
  and its handler then refused (a conditional write without `search`, a
  target outside the launch patient's compartment) leaves an outcome-8
  AuditEvent after the grant, with the handler's reason (≤512 characters).
  Wired in `run_authorized`, so the default and the per-endpoint auth layer
  both record it. `tests/handler_denial_audit.rs` (upstream) passes.
- **#3320 `_include` information leak.** Include directives whose type the
  token may not read are removed before the backend search and the
  "omitted types" outcome is built from the request alone; an untyped
  `_include` is narrowed to the readable targets of its parameter. Before,
  the outcome appeared only when such a resource had been found and dropped
  (telling the token it exists) and those resources used up the include
  cap. Type-level and compartment search; the per-resource filter (with the
  fork's patient shared types) stays and no longer reports.
- **#3466 dropped terminology parameter.** The fork already fails closed by
  default (`HFS_SEARCH_TERMINOLOGY_FAIL=closed`). Under the opt-in `open`
  policy a parameter whose expansion failed is still dropped, but the
  searchset now names it in a `search.mode = outcome` warning (code
  `incomplete`) — direct, chained and `_has` terminals — and a request with
  `Prefer: handling=strict` fails as under `closed`.
- **Console login hardening** (upstream #3338, #3351, #3371, #3264, and the
  REST half of #3375):
  - the HFS_AUTH web login (`/ui/login` without the console sign-in) sets and
    reads its cookies as `__Host-hfs_session` / `__Host-hfs_login` when they
    are `Secure`; the REST session bearer reads the same name. The UI's
    cross-site guard (merged from #3375) already looked for the `__Host-`
    name while the fork's login still set `hfs_session`, so on HTTPS the
    `/ui` cross-origin read refusal never fired; it does now;
  - the REST layer lets the session cookie stand in for a bearer only on a
    request from this origin, on every method (it used to refuse only
    cross-site requests and foreign writes): a refused request is `401`,
    logged and audited as a cross-origin refusal. Under
    `HFS_AUTH_MODE=write-protect` an anonymous read still passes (the
    cookie is simply not used);
  - a callback that fails on the server's side (session store, token
    endpoint out of reach) is `502` with a fixed sentence, its text logged
    only; the token exchange no longer copies a non-OAuth error body (an
    IdP or proxy error page can name internal hosts) into the error. The
    fork's console OIDC sign-in gets the same split: `OidcOutcome::Unavailable`
    (session store, OIDC client configuration, token endpoint unreachable,
    session creation) → `502`, the request's own failures stay `400` with
    their reason;
  - a session whose verified token carries a tenant claim the API refuses is
    bound to no tenant (notice `auth-tenant-claim-refused`), and a
    tenant-bound token is refused the tenant and bulk-import admin pages.

  The `__Host-` prefix for the console's own cookies (`hfs_console`,
  `hfs_csrf`) was left for the owner and is adopted (owner decisions below).

- **#3291 failed-authentication flood** (found by the stage-4 suites, not
  in the original list): every failed authentication wrote a warn line and
  an AuditEvent, so an unauthenticated client could cause one audit write
  per request. The first 10 failures per peer (IPv6 by /64) per 60 s are
  logged and audited in full, later ones are counted and summarised in one
  line and one AuditEvent when the window closes; at most 4096 peers are
  tracked. A cross-origin session-cookie refusal draws on the same budget
  (upstream #3365). Admin-credential failures keep their own lockout.
- **#3355 framing of the web consoles** (found by the web UI suites).
  HFS: the console's own Content-Security-Policy still ended in
  `frame-ancestors 'none'`, and the merged framing layer leaves a directive
  a handler set alone, so `HFS_UI_FRAME_ANCESTORS` had no effect — every
  `/ui` response refused framing whatever it listed. The console policy no
  longer decides framing; the framing layer adds the configured
  `frame-ancestors` (nobody by default) and `X-Frame-Options`. HTS: the
  merge had dropped the HTS half, so the standalone `hts` console sent no
  framing policy and **could be framed** (clickjacking). Ported:
  `HTS_UI_FRAME_ANCESTORS` (nobody by default). Not adopted: upstream's
  extra `script-src 'self'` header on HTS pages, which would refuse the
  fork's inline first-paint theme stamp (HFS pins it by hash). Under `hfs`
  the terminology pages follow `HFS_UI_FRAME_ANCESTORS`.
- **zh-Hant:** eight strings the merge and these ports added to en/de/es
  (sign-in failures, withheld figures, diff budgets, a SQL Library notice).


### Also ported from after `ea2988ba3`: #3762 numbers beyond 15 digits
A decimal written with 16–17 significant digits (`63.502931800000006`, a
typical computed lab value) was not found by an `eq` search on itself, and
`ne` matched it: the indexer kept ~15 digits (`Decimal::try_from(f64)`) and
the `eq` range `[v − ½·10⁻ᵖ, v + ½·10⁻ᵖ)` collapsed to nothing when the
precision is finer than the `f64` spacing. Now the number goes through its
text in both directions (the index holds the same `f64` as the resource),
the upper bound becomes the next `f64` when it would collapse, and the
canonical-unit range (`kg`→`g`, the offset `Cel`→`K`) is built by one
shared function that keeps it non-empty. Covers number and quantity search
on SQLite, PostgreSQL (and the Elasticsearch / MongoDB paths, which use the
same predicate). **Values already indexed keep their rounded value until
reindexed**: after the upgrade, run a reindex of the types with decimal
search values (Observation, RiskAssessment, …) from the Jobs page.

### Tests adapted
The stage-4 merge brought in upstream suites that had never been run
against the fork (no PR, so no CI): 39 tests of the rest+hfs selection
failed on the merged branch. Besides the ports above:
- `search_in_expansion_failure` (#3481) runs under
  `HFS_SEARCH_TERMINOLOGY_FAIL=open` (upstream's lenient default); the fork's
  status table is kept (`410`/`501` from the terminology server → `503`, a
  `too-costly` OperationOutcome on a `400` → `400`), and the strict error now
  names the parameter as written (`search parameter 'subject.gender:in' could
  not be resolved: …`).
- `sof_operation_audit`, `export_job_confinement`: server-wide
  SQL-on-FHIR needs `system/*.r` / `user/*.r` in the fork, so the narrow
  tokens became wildcard ones; refusals are the scope layer's.
- `compartment_search_audit` (#3318): the fork's audit classifier already
  records a compartment search as a query; its subtype is `search-type` and an
  instance history follows the Query pattern (no resource entity).
- `read_only_system_role_refusals`: a system read role may read reindex
  status in the fork (console viewer), so that call is `404`, not `403`.
- `handler_denial_audit`: a refused batch entry is outcome `4` in the fork.
- Web UI suites (`helios-ui`, `helios-hts-ui`, never run on stage 4
  before): `auth_posture_figures_http` (#3323) and the diff-budget tests of
  `router_http` select the fork's design-system markup (`ds-` classes, KPI
  row, `61,400` not `61.4k`); `frame_headers_*` (#3355) check one
  `frame-ancestors` policy next to the console's own script policy;
  `sql_tables_terminology_scope_http` (#3369) likewise (`ds-badge` chips);
  the ui-chrome `script_policy` test exempts the hashed theme stamp and
  checks the console still pins it; `login_callback_failure_http` finds the fixed sentence on the fork's
  sign-in error page; hts-ui `detail_lookup_paging` (#3374) leaves the
  fork's targeted `?_id=` probe out of its paging log and expects the fork's
  `404` not-found page.
- Two stale fork copies of bulk-submit tests (#3309 path prefixes and
  manifest origin), a terminology fixture without `resourceType` (#3481),
  a unit-test flake on the shared HTTP pool, and `hfs/tests/shutdown_signal`
  (its `Host: x` probe is answered `421` by the #3342 allow-list).
- `history_scopes` ×2 and
  `system_level_operation_scopes::system_history_needs_an_all_resource_search_grant`
  (upstream #3428) were ignored pending a decision; #3428 is adopted (owner
  decisions below) and they run again.

From the merge itself:
Bulk-submit suites (jwe, jwe_inflate, jwks, oauth) take the upstream
versions (the implementation is upstream egress now); duplicated tests from
the merge removed (`auth/config.rs`, `chain_access.rs`); upstream suites
building `AuthMiddlewareState` / `AuditMiddlewareState` / bundles get the
fork fields; the per-tenant dispatch share assertions removed (#3341/#3345
not adopted); `stored_profile_lifecycle.rs` removed (#3294/#3315 not
adopted). On `hm/upstream-stage4-finish`: the #3367 transport tests run
again, `terminology_integration` asserts the #3466 outcome instead of the
fork's silent drop, the web-login unit tests use the `__Host-` names.

### Main's PRs #66–#68 merged in (`9ff74e902`)
`main` moved while stage 4 was finished: #66 (validator HL7 conformance,
XML element order), #67 (remote terminology validation, `auto` default)
and #68 (HTS tx-suite conformance, ~10k lines in `crates/hts`). `main`
(`e3f2796a4`) is merged into `hm/upstream-stage4-finish` with a merge
commit, as the earlier stages were brought together, so no upstream merge
commit is rewritten. 14 files conflicted, 13 of them in `crates/hts`. Both
sides' behaviour is kept; where they truly overlapped one version remains:

- **Abandoned SQLite requests vs main's in-place reads.** Stage 4 runs a
  request's SQLite work through `request_blocking` (upstream #3310: a
  request abandoned at its timeout interrupts its statements and fills no
  shared cache). #68 moved reads to `blocking`, which runs them in place
  (`block_in_place`) on the server runtime to save the blocking-pool round
  trip. A read run in place cannot be cancelled — the request's future
  cannot be dropped while it blocks — so every read stage 4 had scoped keeps
  `request_blocking` (security over the saved hop); reads stage 4 left on
  plain `spawn_blocking` take #68's `blocking`. Each pooled connection gets
  both #68's prepared-statement cache size and the request-scope progress
  handler.
- **`$expand` negative cache (#2787).** Both sides had keyed it by every
  version pin and the date and kept the miss's message (stage 4 in
  `d9ebdc52a`, #68 rebuilt from the same fix). One copy of the key remains;
  both sides' tests run.
- **`too-costly` wording.** #68 words a size refusal as tx.fhir.org does
  (the `url|version` label, the code count of a whole code system); stage 4
  keeps every other `too-costly` reason (the #3300 compose term budget, the
  hierarchy depth bound, an abandoned request). Combined: #68's wording for
  size refusals only (`HtsError::is_expansion_size_refusal`, which now also
  counts a stored expansion's cap).
- **ECL chains on PostgreSQL.** Both walked chains in a loop; #68's shared
  `ecl::or_operands` / `and_operands` (also used by SQLite) stay, stage 4's
  copies in `pg_evaluator` are removed, its unit tests kept.
- **PostgreSQL `regex` filter.** Stage 4 streams the rows and matches the
  `display` target (upstream); #68 matches a LOINC Part's display and orders
  code matches. Both, in the streamed form.
- Smaller: the compose term budget and #68's `refuse_incomplete` both run;
  `$translate` checks the scalar limit (#3284) once before #68's per-coding
  split; the hierarchical expansion's system lookup is version-aware (stage
  4) with #68's cached statement; `rest` installs both #68's default-version
  extension and the #3366 panic catcher; the validator's #66
  QuestionnaireResponse code maps #3329's `EvaluationError` to its `String`
  error.

- **Invariant evaluation errors (#3329 vs #66).** Stage 4 reports an
  evaluation error the resource's data can cause at the invariant's own
  severity (main had reported every one as a warning). On the HL7 validator
  cases that turned R4/R4B `tim-9` into a new error on a valid CarePlan:
  the published expression applies `in` to the repeating `Timing.when`.
  R4/R4B `tim-9` is now evaluated as R5 publishes it (each `when` judged),
  next to the existing `que-7` / `que-12` corrections, so the stricter
  classification stays and the case is clean again.

- **`display` regex filters** (found by the PostgreSQL HTS suite). #68
  checks every filter property before evaluating it and refused `display
  regex` outside SNOMED CT (where it rewrites it to a description filter),
  so upstream's PostgreSQL display regex (#3317) answered "not understood
  or supported". `display regex` is now a known filter on both backends,
  matched against the concept's display as a whole; SQLite gained the
  same target (it had treated `display` as a property name).
- **The compose term budget vs #68's longest-ECL test.** Two maximal ECL
  chains in one include are over upstream's compose budget of hierarchy
  terms (#3300); the test now checks that refusal and runs the two-filter
  case with half-length chains.
- **Schema packs** (found by the validator suite, from the stage-4 merge
  itself): it took upstream's converter fix for discriminators through
  repeating elements (#3402) but kept the fork's packs, so the vital-signs
  slice patterns stayed object-shaped and the editor seeded an
  object-valued `coding` when adding the VSCat slice (invalid JSON). The
  R4/R4B/R5 packs are regenerated with the merged converter (only the 11
  vital-signs profiles change: their VSCat / BP component patterns become
  arrays), as stages 2 and 3 did. The fork's general pattern matcher
  keeps reaching into repeating elements, which its binding-slice and
  profile-value discriminators rely on.

The PR #68 tx-suite result survives the merge (Verification below).

### Owner decisions (2026-12-19)
1. **`HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS` stays fail-closed**
   (upstream #3327): unset, every email Subscription is refused. Made
   visible:
   - a write (create, update, patch, Bundle entry) of an email Subscription
     that would deliver (`requested`/`active`) to a domain not listed is
     refused with `422` before it is stored, the message naming the setting
     ("… is refused: HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS is not
     set, so this server sends email notifications to no domain", or "… is
     not one this server may send to (…)"). One written `off`, `error` or
     `entered-in-error` is not judged, so a refused Subscription can still
     be switched off;
   - a stored one the engine refuses (written before the upgrade, a domain
     taken off the list) is logged at `error` level with the remedy, and a
     stored `requested`/`active` status is written back as `error`, so a
     client reading it sees that nothing is delivered. After listing the
     domain the Subscription is re-requested (written with status
     `requested`);
   - the startup warning that the setting names no domain was already there;
   - go-live checklist: the variable must be set if email notifications are
     used.
2. **Upstream #3428 adopted**: type history (`GET [type]/_history`) needs
   `search` on the type, system history (`GET /_history`) `search` on every
   type (`system/*.s`), as SMART App Launch 2.2 assigns them; instance
   history and vread keep `read`. Direct requests now agree with Bundle
   entries, which already followed #3428. The granular-scope layer refuses
   type history when the type's *search* grant is constrained. The console's
   own roles carry `*.rs` and are unaffected.
3. **`__Host-` console cookies, where they work.** When the console's
   cookies are `Secure` (`HFS_ADMIN_COOKIE_SECURE=true`, or `auto` on an
   HTTPS request or with an `https://` `HFS_BASE_URL`) they are
   `__Host-hfs_console` / `__Host-hfs_csrf`; otherwise (plain HTTP: local
   development, an internal HTTP deployment) the old names, since a browser
   drops a `__Host-` cookie that is not `Secure`. Same scheme as upstream's
   web login (`__Host-hfs_session` only when `Secure`). A request is signed
   in by `__Host-hfs_console` whenever it carries one (only this host can
   have set it, over HTTPS), by `hfs_console` only when it would itself get
   plain cookies — on HTTPS the plain name is not read, since a sibling host
   could plant it. A `Secure` sign-in clears the plain-named cookies;
   sign-out clears both. The console's self-calls forward the session under
   the name it came with; `csrf.js` reads `__Host-hfs_csrf` first. The
   pending-OIDC cookie `hfs_console_login` keeps its name (`Path=/ui`, which
   `__Host-` does not allow; it lives ten minutes).

### Upgrade notes (stage 4)
For the operator of a running MedWeave, before starting the new images:

- **Host allow-list** (`HFS_ALLOWED_HOSTS`, `HTS_ALLOWED_HOSTS`, upstream
  #3342). A request whose `Host` is not allowed is answered `421
  Misdirected Request`. Unset, the check applies only to a server bound to
  a loopback address (allowing loopback names and the `HFS_BASE_URL` host);
  on any other bind (the containers bind `0.0.0.0`) nothing is checked. A
  server bound to loopback behind a proxy that passes the public `Host`
  (for example `fhir.hospital.example`) answers `421` to every request until
  that name is listed: set `HFS_ALLOWED_HOSTS=fhir.hospital.example` (comma
  separated, every public name and any internal name callers use) on `hfs`,
  and `HTS_ALLOWED_HOSTS` likewise on a standalone `hts`. Check after the
  upgrade: `curl -H 'Host: <public name>' http://<bind>:<port>/metadata`
  must not be `421`.
  The production compose (`docker/production`) needs nothing: both
  containers bind `0.0.0.0`, so unset checks nothing (each logs one `WARN`
  at start). An operator who sets the lists there must include the compose
  service names, because the guard covers `/metrics` and `/health` too and
  the port is not part of the match: `HFS_ALLOWED_HOSTS=<public names>,hfs`
  (Prometheus scrapes `hfs:8080`) and `HTS_ALLOWED_HOSTS=<public names>,hts`
  (`hfs` calls `HFS_TERMINOLOGY_SERVER=http://hts:8090`; Prometheus scrapes
  it). Leaving `hts` out does not stop `hfs` from starting: `/metrics`
  answers `421`, `code:in` / `:not-in` searches fail (`transient`), and
  with the default `HFS_VALIDATION_TERMINOLOGY_FAIL=open` every terminology
  check is skipped with a warning, so a resource with an unknown LOINC code
  is stored (`201`) instead of refused (`422`); seen in the synthetic
  rehearsal below. The production compose and Kubernetes config now set
  `HFS_VALIDATION_TERMINOLOGY_FAIL=closed`: there such a write is refused
  (`503`, OperationOutcome code `exception` naming the `421`) instead, and so
  is every other write with a coded value HTS has to check, until `hts` is
  listed. Check both: `curl -H 'Host: hts:8090'
  http://<hts>/metadata` and `curl -H 'Host: hfs:8080' http://<hfs>/metrics`
  are not `421`.
- **Email Subscriptions**: if any are used, set
  `HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS` (the recipient domains,
  comma separated; `*` admits any, which lets anyone who may write a
  Subscription have the server mail any address) **before** starting the
  new `hfs`. Otherwise existing email Subscriptions are refused at startup
  (an `error` line naming the setting), stored as `error`, and must be
  re-requested (written with status `requested`) after the setting is
  fixed. New ones are refused with `422`. (Before `f3dc07a29` the startup
  refusal was a `WARN` and the stored status stayed `active`; found by the
  rehearsal below.)
- **History needs `search`** (#3428): a client that syncs through
  `GET [type]/_history` or `GET /_history` with a token holding only `.r`
  (`*.r`) now gets `403`; widen its grant to `.rs` (`*.rs`) at the IdP or
  in the built-in IdP's client. Instance history and vread are unchanged.
- **One-time console sign-out** (console mode only: `HFS_MANAGER=on` or
  `HFS_CONSOLE_AUTH_MODE` set): on HTTPS the console cookie is now
  `__Host-hfs_console`; the old `hfs_console` cookie is not read, so every
  console user signs in once more after the upgrade (no error; the sign-in
  page, then the old cookies are cleared). Plain-HTTP consoles keep their
  sessions. The administrator sign-in the production compose uses
  (`ADMIN_PASSWORD`: `hfs_admin` at `/ui/admin/login`, `hts_admin` at
  `/ui/hts/login`) keeps its cookie names; its sessions survive the
  upgrade (rehearsal below, over HTTP and HTTPS). Behind a TLS-terminating proxy set
  `HFS_ADMIN_COOKIE_SECURE=true` (the go-live checklist already requires
  it), so every request agrees that the cookies are `Secure`. The HFS_AUTH
  web login (`__Host-hfs_session`) signs its users out once too.
- **Framing**: the HTS console now refuses framing like the HFS console; a
  deployment that embeds `/ui/hts` in another page lists that page's origin
  in `HTS_UI_FRAME_ANCESTORS` (and `HFS_UI_FRAME_ANCESTORS` for `/ui`).
- **Reindex** the types with number and quantity search values (#3762),
  once per tenant, after the upgrade. The release adds no index revision,
  so nothing is reported pending and the console offers no button: start
  it through the API, for example
  `curl -X POST -H 'Content-Type: application/fhir+json' -H 'X-Tenant-ID: <tenant>'
  'http://<hfs>/$reindex' -d '{"resourceType":"Parameters","parameter":[{"name":"type","valueCode":"Observation"},{"name":"type","valueCode":"RiskAssessment"},{"name":"type","valueCode":"Condition"},{"name":"type","valueCode":"Encounter"}]}'`
  (`202` with a `jobId`; poll `GET /$reindex-status/<jobId>`). Add any
  other type whose stored resources carry number or quantity search
  values (`SELECT DISTINCT resource_type FROM search_index WHERE
  value_number IS NOT NULL OR value_quantity_value IS NOT NULL`; the
  rehearsal also found ChargeItem, Invoice, MolecularSequence and
  Substance). Until then only `eq` on a value with 16–17 significant
  digits misses rows written before the upgrade, as it did before; rows
  written after are indexed the new way at once. Rehearsal: 380k resources
  in 93 s.
- The rest of "Behaviour changes" and "Environment" below; no HFS schema
  change.

### The 16 HTS failures
HTS suites of the merge that had never run against the fork (the same 16
failed on `092c8ee2a`). Fixed in code where the merge had lost or broken
the behaviour, adapted where the test read upstream internals the fork
replaced; no check removed.
- `embedded::embedded_tx_is_byte_identical_to_standalone`,
  `admin_api::browser_sign_in_session_and_sign_out` (#3342, test): the
  standalone router binds loopback, so the Host allow-list answered `421`
  to the proxied `fhir.example.org` / `tx.example`; the tests now list that
  name in `allowed_hosts`, as a deployment behind such a proxy must
  (`HTS_ALLOWED_HOSTS`).
- `ecl_compose_budget` ×5 (#3300, code): the budget refusal was raised, but
  the fork's `$expand` reworded every `too-costly` as "expansion has too
  many codes to produce (>10000)". Only refusals for size are reworded now
  (`HtsError::is_expansion_size_refusal`); the budget, the hierarchy depth
  bound and an abandoned request keep their own reason. The budget also
  applies on PostgreSQL (upstream wired SQLite only).
- `element_name_writes` ×3 (#3395, test): the refusal works (`400`, key
  named); the fork puts an error's message in `details.text`, never in
  `diagnostics`, so the tests read it there.
- `bounded_cache_insert_stores_nothing_for_an_abandoned_request`,
  `an_abandoned_request_fills_no_shared_cache` (#3310, code): the fork's
  shared `bounded_cache_insert` (moved to `backends/mod.rs`) had lost the
  dropped-request check, so a request abandoned at the timeout could still
  fill the shared caches with answers read through interrupted statements.
  Restored there, on the system-id cache and the fork's in-memory concept
  indexes, and the fork's implicit-expansion fills (where upstream uses
  `with_immediate_txn`) are not started for a dropped request.
- `value_set_ops::a_version_or_date_miss_does_not_hide_the_stored_value_set`,
  `a_cached_expand_miss_reads_like_a_fresh_one` (#2787, code; lost in the
  stage-2 merge): the `$expand` negative cache was keyed on the url (and
  `valueSetVersion`) only, so a miss for a `date` the ValueSet does not
  reach — or under a `default-valueset-version` pin — made the stored
  ValueSet answer `404` to every caller until the next write; and a cached
  miss came back as the bare url. The key now carries every version pin and
  the date, is checked after the `tx-resource` shortcut, and the entry
  holds the miss's message. The `$lookup` negative cache stores its message
  too (a cached unknown CodeSystem is no longer reported as an unknown
  code; `code_system_ops::a_cached_lookup_miss_reads_like_a_fresh_one`
  restored). Not ported from #2787: the `CacheEpoch` guard against a
  request that read the store before a write inserting after it.
- `batch_validate::server_faults_do_not_put_their_message_in_a_validation_slot`
  (#3353, test): a slot is the error's own OperationOutcome in the fork
  (no `err_to_outcome`), so a NotSupported slot reads `post-coordination`,
  not upstream's `Display` text; the server-fault half is unchanged. The
  slot and batch-entry paths now log a withheld server fault, as upstream's.
- `snomed_rf2::import_snomed_rf2_ranks_association_concept_maps_as_owner`
  (#3330, test): the fork stores one ConceptMap row per (url, version), so
  the version-less "replacement" was stored beside the importer's map, not
  over it; the replacement now names the importer's version and is refused
  (`409`), and the owned row is checked whole (id, rank, content).

Found while running the HTS suites on PostgreSQL
(`HTS_TEST_BACKEND=postgres`): an ECL chain of a few hundred `OR`/`AND`
terms (under the 1024-term limit of one expression) **overflowed the stack
and aborted the process** on PostgreSQL — the async evaluator recursed once
per term. Chains are now walked in a loop (`ecl::pg_evaluator`). Present
since the PostgreSQL evaluator was written (production included).

### Behaviour changes clients may notice
- Audit: failed authentications beyond 10 per peer per minute are summarised,
  not recorded one by one.
- Search: under `HFS_SEARCH_TERMINOLOGY_FAIL=open` the searchset carries an
  `incomplete` outcome entry for a dropped parameter, and `Prefer:
  handling=strict` fails instead of dropping. An `_include` of a type the
  token may not read is named in the "omitted types" outcome whether or not
  such a resource exists. `eq`/`ne` on 16–17-digit decimals now match as
  written (after a reindex for stored data).
- Terminology: a remote terminology response over 64 MiB fails the call
  (search: `422`).
- Auth: a request carrying the HFS_AUTH web-login cookie from another origin
  (a sibling subdomain included) is `401` on every method; after the
  upgrade the web-login cookie is `__Host-hfs_session` on HTTPS, so web-login
  users sign in once more (the console's own sign-in is unchanged). A
  callback failing on the server side is `502` without detail.
- Audit: a handler's 403 after a scope grant leaves an extra outcome-8 event.
- Auth (#3428): type history needs `search` on the type and system history
  `search` on every type; a `.r`-only token gets `403` there.
- Console: on HTTPS the console cookies are `__Host-hfs_console` /
  `__Host-hfs_csrf`; console users sign in once more after the upgrade.
- Subscriptions: an email Subscription to a domain not in
  `HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS` is refused with `422` at
  write; a stored one is marked `error`. At startup the engine also
  rehydrates the Subscriptions of tenants that hold data but were never
  provisioned through the admin API (the default
  `HFS_TENANT_REQUIRE_PROVISIONED=false` admits them); before, those
  stopped delivering at the first restart while reading back `active`.
- HTS console: refuses framing by default (`X-Frame-Options: DENY`,
  `frame-ancestors 'none'`); a deployment that embeds it sets
  `HTS_UI_FRAME_ANCESTORS`.
- HTS `$expand`: a compose whose filters carry more than 1024 hierarchy
  terms in total is `422 too-costly` on both backends, with its own reason;
  a `too-costly` that is not about size (that budget, the hierarchy depth
  bound) is no longer worded as "too many codes to produce". A miss for a
  version or date no longer makes the stored ValueSet answer `404`.
- From the upstream merge itself: panicked handler → `500` OperationOutcome
  (#3366); requests to a host not in `HFS_ALLOWED_HOSTS` → `421` when that is
  set (unset: no check on a non-loopback bind); reads of a deleted resource
  under a `patient/` scope → `403` (#3349); a JSON Patch `copy`/`move` needs
  read (#3600); a written `active` Subscription is activated through the
  handshake (#3433); the HFS web UI refuses framing (#3355); HTS 500s
  carry no internal text (#3353); per-tenant Subscription cap (1000); an
  email Subscription is refused unless its domain is listed in
  `HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS` (#3327).

### Environment
Opt-in (unset keeps today's behaviour): `HFS_ALLOWED_HOSTS` (unset: loopback
names and the `HFS_BASE_URL` host on a loopback bind, no check on any other
bind — the containers bind `0.0.0.0`), `HTS_ALLOWED_HOSTS` for a standalone
`hts` (the same rule: unset, checked only on a loopback bind, which then
answers `421` to a proxied public `Host` until that name is listed; the
image and the deploy workflow bind `0.0.0.0`), `HFS_AUTH_REQUIRE_TENANT_CLAIM`
(false), `HFS_TRUSTED_PROXIES`, `HFS_PG_CHANNEL_BINDING`.

New limits with a default (each can be raised):
`HFS_TERMINOLOGY_MAX_RESPONSE_BYTES` (64 MiB), `HFS_UI_FRAME_ANCESTORS`
(unset: no framing of `/ui`), `HTS_UI_FRAME_ANCESTORS` (standalone `hts`;
unset: no framing of `/ui/hts`), `HFS_LARGE_BUNDLE_CONCURRENCY` (2 on SQLite),
`HFS_SUBSCRIPTION_MAX_SUBSCRIPTIONS_PER_TENANT` (1000),
`HFS_SUBSCRIPTION_WS_MAX_QUEUED_BYTES` (256 MiB),
`HFS_SUBSCRIPTION_WS_MAX_UNBOUND_CONNECTIONS` (256), the bulk-export /
bulk-submit / `$nl-search` budgets (`HFS_EXPORT_*`, `HFS_BULK_SUBMIT_*`,
`HFS_NL_SEARCH_GLOBAL_DAILY_LIMIT`).

**Needs a setting if used:** `HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS`
— unset, *every email Subscription is refused* (upstream #3327; owner
decision 2026-12-19 keeps it). A deployment with email channels must list
its domains (or `*`) before the upgrade (Upgrade notes above).

Parsed and validated but without effect (the fork's cluster engine,
#3341/#3345 not adopted): `HFS_SUBSCRIPTION_DISPATCH_CONCURRENCY_PER_TENANT`,
`HFS_SUBSCRIPTION_EVENT_QUEUE_CAPACITY_PER_TENANT`.

### Migrations
HFS PostgreSQL: none (schema 57, 18 hm migrations). HTS: one-time native
ConceptMap authority-rank backfill (ledger marker
`#migration:native-concept-map-authority-rank-3158`). After the upgrade:
the #3762 reindex above.

### Verification after merging main (2026-12-19)
Local, on `hm/upstream-stage4-finish` with main and the owner decisions
(toolchain 1.100.0, the CI selections; host load 9–30 from other work):

- `cargo fmt` (every touched crate); clippy `-D warnings` with the CI
  allow-list: production features (hfs + hts), hts with `postgres,R4,R4B,R5`,
  rest, persistence with every backend, and the touched service crates
  (admin-auth, subscriptions, ui, auth) with all targets: clean. (An
  R4-only build of the validator's `hl7_test_cases` test has one
  `unused_mut` from main's #66; no CI job builds that combination.)
- rest + hfs (189 targets): 3,514 passed, 0 failed, 3 ignored (upstream's
  own; the three #3428 tests run again).
- services + web UI with endpoints, sync and terminology (103 targets):
  2,881 passed, 0 failed.
- validator (`fhirpath,xml`): 391 passed, 0 failed, 7 ignored, after the
  pack regeneration and the tim-9 fix above (before: 3 failures, all from
  the stage-4 merge); the core-invariant corpus sweeps also pass with
  `R4B,R5`.
- persistence, SQLite (38 targets): 2,935 passed, 0 failed, 6 ignored.
- persistence, PostgreSQL 16 (the PG suites plus endpoints `pg_console`
  and sync `postgres_sync`, against the shared test server): 3,505 passed,
  45 failed, 9 ignored at load ~25–30, every failure a connection or
  container start-up timeout. 43 pass when run again alone; the other 2
  failed again only because that server's shared `postgres` database kept
  state from earlier runs (a fixed-name database a crashed run left,
  completed exports from other runs counted by a server-wide query) and
  pass on a fresh throwaway server.
- hts, SQLite (`--lib --bins --tests`): 1,647 passed, 0 failed, 2 ignored.
- hts, PostgreSQL (`--features postgres`, 4 test threads): 2,684 passed,
  2 failed — the `display` regex and longest-ECL interactions above, both
  fixed; their targets then 112 passed, 0 failed.
  `HTS_TEST_BACKEND=postgres` (`ecl_compose_budget`, `value_set_ops`,
  `code_system_ops`, `element_name_writes`, `admin_api`): 169 passed,
  0 failed. (A first run lost 65 tests when the shared test server ran
  out of `/dev/shm` and restarted in recovery; nothing in the code.)
- HL7 terminology test suite (hts built from this tree, port 4208, a fresh
  copy of the comparison database): 93 of 2,022 failed, as on main;
  against `prc-final` 1,926 → 1,926 passing of 2,019 common, **0 broken**,
  0 fixed. Run again after the `display` regex change: the same.
- HL7 validator cases (`hfs` from this tree, strict / default; both bad /
  miss / over-report, no packages): R4 309/52/29 and 271/90/10 (main
  308/53/29 and 270/91/10: one miss fixed, `ips-nz-document`); R5
  162/61/45 and 120/103/11 (unchanged). No new over-report. Before the
  tim-9 fix R4 had one (`care-plan`).
- Flaky: `pool_timeout_is_transient` (SQLite) timed the pool's first open;
  fixed (`3c9ea33ad`). Found by CI on this branch:
  `an_aborted_synchronous_sync_still_records_its_failure` (and its batch
  twin, both from main) read the backend status as soon as the failure
  was counted, while the spawned task writes the status just after; they
  now wait for both. The R4B build of the subscriptions tests did not
  compile (upstream #3433 tests calling the fork's R5/R6-only
  `non_r4_test_version`); they now run on R5/R6. No other test failed
  twice except as stated.

### Verification (before main was merged in)
Local, on `hm/upstream-stage4-finish` (toolchain 1.100.0, the CI
selections of `.github/scripts/hm-test-args.py`):

- `cargo fmt`; clippy with the production feature set and with every
  persistence backend (`-D warnings`, the CI allow-list): clean.
- rest + hfs (docker-free selection, 188 targets): 3,498 passed, 0 failed,
  6 ignored (the 3 #3428 tests above and 3 ignored upstream); the same
  after the HTS fixes below.
- persistence, SQLite (37 targets): 2,935 passed, 0 failed, 6 ignored;
  the #3762 tests included.
- persistence, PostgreSQL 16 (`postgres_tests` and the other PG suites
  against a throwaway server): 3,439 passed, 1 failed (below), 9
  ignored. On the first run 48 tests failed with connection or testcontainer start-up timeouts
  (host load 25–36); 47 of them passed when run again.
  `postgres_2075_broad_prepared_count_skips_negative_source_probes` still
  times out: its fixture inserts 262,145 index rows under the pool's 30 s
  `statement_timeout`, and one such insert alone took 16 s on that host.
  Nothing on this branch touches the schema, indexes or triggers of
  `search_index`. **To confirm in CI** (the hm-ci PostgreSQL job). Run
  again alone (2026-12-19, load ~25) it no longer timed out but failed its
  plan assertion: the planner chose a parallel plan (Gather, 2 workers), so
  the candidate scan reports 3 loops where the test expects 1. The
  persistence suites were not run again after the HTS fixes
  (`helios-persistence` does not depend on `helios-hts`).
- services + web UI (CI job `services+ui`: auth, admin-auth, audit,
  subscriptions, ui, ui-chrome, hts-ui, terminology): 2,748 passed, 0 failed (97 targets);
  after the HTS fixes, with the optional endpoints and sync crates the CI
  job adds: 2,874 passed, 0 failed (103 targets).
  Before the fixes above, 21 tests of this job failed (#3355 framing,
  zh-Hant parity, and suites written against upstream markup).
- hts: the 16 failures of the stage-4 merge are resolved (see "The 16 HTS
  failures" below). hts-sqlite (`--lib --bins --tests`, 56 targets): 1,520 passed, 0 failed,
  1 ignored.
  hts-postgres (`--features postgres`, against a throwaway PostgreSQL 16):
  2,439 passed, 0 failed, 2 ignored, with `postgres_integration_tests`
  run at the CI runner's 4 test threads. At this host's 48 threads 20 of
  its 90 tests fail with `deadlock detected` while the backend starts, on
  every run (before these fixes too): the suite opens every backend on one
  shared database, and the fork's startup id repair
  (`fhir_ids::repair`, rows without `fhir_id` or sharing one) updates rows
  that other tests' imports are writing, in another lock order. Two `hts`
  instances starting while a third imports into the same database could
  hit the same deadlock at startup. **Open, not from stage 4.** The HTTP
  suites changed here also pass with the PostgreSQL backend
  (`HTS_TEST_BACKEND=postgres`: `ecl_compose_budget`, `value_set_ops`,
  `code_system_ops`, `element_name_writes`, `admin_api`, 168 tests).
- Not run here: the clippy `--all-features` job, the Playwright UI suites
  (the console CSP change keeps the theme-stamp hash; `no-cdn.spec.ts`
  reads it from the joined header), MongoDB/Elasticsearch suites (no
  change to those backends beyond the shared #3762 range code, which their
  unit tests cover).

### Rehearsal (synthetic data, 2026-12-20)
An upgrade rehearsal of `main` (`e3f2796a4`) to this branch (`b8e176aeb`)
with synthetic data, on the build host: the production compose
(`docker/production`: PostgreSQL 16, `hts`, `hfs`, nginx) as its own
project, images built from release binaries with the production features
of `hm-ci.yml`, `HFS_TERMINOLOGY_SERVER=http://hts:8090`,
`HFS_VALIDATION_TERMINOLOGY=remote`, plus Subscriptions (rest-hook to a
local receiver, email to a local SMTP catcher), the audit configuration
from [audit.md](audit.md) (the production compose leaves audit off), TLS
at nginx, and PostgreSQL data on NVMe. **A rehearsal with a copy of the
real production data is still to be done**: this one shows that the
procedure works and finds what synthetic data can find, not how long the
real database takes or how real clients behave.

**Data.** Synthea (Apache-2.0, seed 42, 896 patients) loaded through
transaction Bundles under `enforce` validation: 797 patient Bundles stored
(99 refused `422` for Synthea's made-up LOINC codes and a SNOMED code under
LOINC), 721 in tenant `default` and 76 in `clinic-b` (`X-Tenant-ID`, not
provisioned through the admin API), 858,829 resources, HFS database 8.7 GB.
Also the curated HL7 R4 examples (904 → `201`, 178 → `422`), XML resources,
decimal fixtures of 15–17 significant digits, three Subscriptions (rest-hook
in both tenants, email). Terminology: the bundled seed plus LOINC 2.83,
SNOMED CT International 2025-06 and NDC (FDA, public domain) from files
already on the host; nothing licensed was downloaded. HTS database 11 GB.

**Baseline on main**: counts per type and tenant, 56 searches (chained,
`_include`/`_revinclude`, `:in`, dates, numbers and quantities including
16–17-digit decimals, tokens, `_type`, paging, tenant isolation), XML
reads, `$validate` of 47 resources (HL7 examples, Synthea, deliberately
broken ones), 20 HTS `$lookup` / `$validate-code` / `$expand` calls,
`$export` in both tenants, rest-hook and email delivery, administrator
sign-in to `/ui` and `/ui/hts` over HTTP and HTTPS, AuditEvent recording.

**Procedure and timings** ([upgrade.md](upgrade.md), the upgrade notes
above):

| Step | Time |
|---|---|
| `pg-backup.sh` (hfs 617 MB, hts 505 MB) | 4 min |
| `hts` replaced → listening | 7 s (ConceptMap backfill: 11 SNOMED association maps ranked; the 17 seed files skipped by content hash) |
| `hfs` replaced → listening | 7 s (no migration: schema 57, 18 hm) |
| #3762 reindex, `POST /$reindex` with `type` (8 types, both tenants at once) | 93 s (333k + 47k resources) |
| LOINC / SNOMED / NDC re-import with the new importer | 276 s / 905 s / 936 s |

While `hts` was replaced, `hfs` kept answering; while the three re-imports
ran, a write of a LOINC-coded Observation plus a `$validate-code` every
2 s (1,010 writes) never failed. No `ERROR` or panic in either log after
the upgrade (one `501`: the baseline's system-level `_type` search, which
main answers `501` too).

**Results after the upgrade.** Counts equal (the only differences are the
rehearsal's own writes and AuditEvents). Searches equal except the
intended #3762 change: `eq` on 16–17-digit values (`1.2345678901234567`,
`12345.678901234567`) finds the resource only after the reindex (before:
nothing, as on main; written after the upgrade: found at once). Two values
that are the same binary double (`…567` and `…568`) both match each other,
a double's limit, not a regression. `$validate` outcomes identical for all
47 resources; HTS answers identical except the order of one LOINC answer
list (below). `$export` in both tenants, audit (read, search, create,
`$export` recorded with the client address), rest-hook and email delivery
continue. Administrator sessions from before the upgrade stay signed in
(`hfs_admin`, `hts_admin`, HTTP and HTTPS); a new sign-in works; `/ui` and
`/ui/hts` send `frame-ancestors 'none'` and `X-Frame-Options: DENY`.

**Upgrade notes applied.**
- Host allow-list: unset in the compose, nothing is checked (one `WARN`
  each). Set to the public name only, `/metrics` answers `421` and `hfs`
  gets `421` from `hts`: `code:in` searches fail and, with the default
  fail-open terminology posture, an Observation with an unknown LOINC code
  was stored (`201`). With `fhir.reh.test,hfs` and `fhir.reh.test,hts`
  everything works. The note now names the internal names and the
  symptom.
- Email allow-list unset: a new email Subscription is refused `422` naming
  the setting. The stored one was only logged at `WARN` and kept reading
  `active` (fixed, `f3dc07a29`, below). With `reh.test` listed, new email
  Subscriptions deliver.
- #3428 history scopes: not exercised (the production compose has no
  `HFS_AUTH_*`).
- `__Host-` cookies: the production compose uses the administrator
  sign-in, not console mode, so nobody is signed out; console mode was
  checked separately with host binaries (plain-HTTP sessions survive,
  HTTPS sessions sign in once more, sign-out clears both pairs). The note
  now says which mode it applies to.
- #3762: the note said "from the Jobs page"; there is no such control and
  nothing is reported pending (no index revision). It now gives the API
  call and the types.

**Found and fixed on this branch** (`f3dc07a29`, tests in
`crates/subscriptions/tests/rehydrate_integration.rs`):
- A stored email Subscription refused by the recipient allow-list was
  logged at `WARN` at startup and kept reading back `active` while
  delivering nothing (the owner decision says `error` level and status
  `error`). Rehydration now refuses it like a live write.
- Subscriptions of a tenant that holds data but was never provisioned
  through the admin API (the default `HFS_TENANT_REQUIRE_PROVISIONED=false`
  admits it) were not rehydrated: `clinic-b`'s rest-hook stopped at the
  first restart while reading back `active`. Present on main as well.
  Rehydration now adds the tenants found holding data (one grouped query,
  0.14 s here).

**Found, not changed** (present on main too):
- The order of an expansion of a ValueSet that lists its codes (LOINC
  answer lists): computed, the listed order (LOINC's sequence); read back
  from the PostgreSQL expansion cache (`value_set_expansions`, e.g. after a
  restart), code order. 2,890 of the 4,944 LOINC answer lists differ. A
  form that shows answers in the `$expand` order can show them reordered
  after a restart.
- An R4 backport topic (`Basic` with `code` from
  `http://hl7.org/fhir/fhir-types`) is refused `422` under `enforce`
  validation; the rehearsal used an R4B `SubscriptionTopic` instead.
- The `hfs` image sets `HTS_BOOTSTRAP_DIR` / `HTS_DATABASE_URL`, which
  `hfs` reports as deprecated at every start.
- `terminology-updates.md` runs `/app/hts import`; the images built from
  the repository Dockerfile have the binary at `/app/server`.
- NDC is held twice: the seed's `ndctext-current.zip` is versioned by its
  import date (`20261220`, 539k codes) and so outranks the fuller FDA
  import (`20261117`, 1.74M codes); an unversioned `$lookup` of a package
  code only the latter has answers `404`.

**Rollback.** No HFS schema change, so the main images run on the
upgraded databases: both start (8–9 s), main ignores the new settings with
a `WARN` each ("set but no Helios component reads it"), every baseline
check matches except that `eq` on 16–17-digit values finds nothing again
and the answer-list order flips back; Subscriptions, email, audit and a
session signed in on the new build keep working. An email Subscription
the new build stored as `error` stays `error` on main until re-requested.
Restoring the pre-upgrade dumps into a fresh PostgreSQL with
`pg-restore.sh --owner` took 169 s (hfs, 858,832 live resources, as
before) and 140 s (hts), so a full restore of this size is about 5 min plus
the image swap; anything written after the backup is lost unless replayed
from WAL.

**Bench** (k6, 8 virtual users × 45 s per scenario, straight to `hfs`,
same database for both builds, run main → #69 → main; host has 48 cores,
load average 6–13 from other users' work during the runs; read the
differences within ±15 % as noise):

| Scenario | main p50 / p95 ms | main req/s | #69 p50 / p95 ms | #69 req/s |
|---|---|---|---|---|
| read `Patient/{id}` | 1.6 / 2.7 | 4,213 | 1.8 / 2.8 | 3,932 |
| `Encounter?patient&date=ge` | 20.4 / 32.2 | 358 | 20.5 / 32.2 | 358 |
| `MedicationRequest?patient&_include` | 11.1 / 13.8 | 697 | 11.3 / 13.9 | 684 |
| `Condition?patient&code:in` (SNOMED is-a, via `hts`) | 13.4 / 21.7 | 550 | 12.9 / 21.3 | 571 |
| `Observation?subject&code` | 1,218 / 1,551 | 6 | 1,093 / 1,401 | 7 |
| create Observation (validated) | 9.0 / 13.0 | 836 | 8.9 / 13.0 | 841 |

No errors in any run. The two builds are level within noise; the read
difference (7 %) is inside it. Not a release bench: one host shared with
other work, one 45 s run per scenario and build.

`Observation?subject&code` is slow on both builds because a discarded
first write bench had given the bench patient 40k Observations (the
writes were then moved to another patient; both builds ran on the same
data): a search on that patient takes 1.2–1.5 s even for a code it has no
Observation of, against 0.2 s before. That is a property of main as well,
worth a look before a ward with high-frequency vitals goes live; not
changed here.

### Production-data rehearsal and bench
**Not run yet.** The production-data rehearsal (2026-12-10 dumps, as
in stages 1–3) and the release bench against stage 3 are still to do: the
build host was shared at load 20–36 throughout, which would make a bench
meaningless and a rehearsal start-up time unrepresentative. On
2026-12-19, after main was merged in, the host stayed at load 9–14 from
other users' work (a VM, model training) even with no test running, so
the release bench against main was again not run. A rehearsal with
synthetic data ran on 2026-12-20 (above); the production-data rehearsal
is still to do. Expected from
the code: no HFS schema change (57, 18 hm migrations), one HTS ledger
backfill (#3158), and the #3762 reindex of number/quantity types as an
optional follow-up.
