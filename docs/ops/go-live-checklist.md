# Go-live checklist (replacing HAPI FHIR)

Tick every line, with the evidence (command output, ticket, screenshot) linked
in the go-live ticket. "Owner" is a role; fill in names per site.

## A. Decisions and sign-off

- [ ] Scope agreed: which integrations move from HAPI to HFS on day 1, which later (Owner: project lead)
- [ ] Data migration plan from HAPI agreed (export `$export` / per-type paging → HFS transaction Bundles or `$bulk-submit`), incl. id preservation and reference rewriting (project lead + integration)
- [ ] Rollback plan to HAPI agreed and rehearsed: HAPI kept read-only for ≥ 30 days, writes dual-routed or replayable (integration)
- [ ] Downtime window and communication plan approved (IT ops)

## B. Security (blocking)

- [ ] **Authentication for FHIR REST**: SMART on FHIR / OIDC enabled (`HFS_AUTH_*`, Phase 3 item 2) — or a written risk acceptance that the service is reachable only from named hospital network segments (security officer)
- [ ] Admin passwords (`ADMIN_PASSWORD`, DB passwords, Grafana) generated, stored in the password vault, `.env` mode 600
- [ ] TLS at the edge with the hospital certificate; HTTP→HTTPS redirect; `HFS_ADMIN_COOKIE_SECURE=true`
- [ ] `/metrics` not reachable from outside (`curl https://<host>/fhir/metrics` → 404). **The evaluation stack proxies it today** (`hfs-eval/nginx/nginx.conf`)
- [ ] `TRUSTED_PROXIES` lists exactly the edge proxies
- [ ] Rate limiting active at nginx (`limit_req` in `docker/production/nginx.conf`)
- [ ] AuditEvent recording enabled and retention decided (Phase 3 item 3; `HFS_AUDIT_*`)
- [ ] PostgreSQL not published on any host port; per-server DB roles (`hfs`, `hts`)
- [ ] Host allow-list: if `hfs` or `hts` binds a loopback address behind the proxy, `HFS_ALLOWED_HOSTS` / `HTS_ALLOWED_HOSTS` list every public name (`curl -H 'Host: <public name>' http://<bind>:<port>/metadata` is not `421`). Where they are set they also list the internal names callers use: `hfs` (Prometheus) and `hts` (`HFS_TERMINOLOGY_SERVER=http://hts:8090`, Prometheus) in the production compose. Without `hts` in `HTS_ALLOWED_HOSTS`, HTS answers `hfs` with `421`; with `HFS_VALIDATION_TERMINOLOGY_FAIL=closed` (section G) **every write with a coded value then fails** (`503`), with `open` terminology validation is silently skipped. Check: `curl -H 'Host: hts:8090' http://<hts>/metadata` is not `421`, and the `hfs` startup log has no `terminology server … refuses this server's requests with 421` warning ([upgrade notes](upstream-merge-2026-12.md#upgrade-notes-stage-4))
- [ ] Email notifications: if any Subscription uses the email channel, `HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS` lists the recipient domains (unset refuses every email Subscription: writes get `422`, stored ones are marked `error`); not `*` unless every Subscription writer may have the server mail any address

## C. Platform

- [ ] Host sized per [deployment.md §1](deployment.md#1-sizing); PostgreSQL data on SSD/NVMe (**production is on an HDD today**)
- [ ] Images pinned by tag, built from a tagged commit of `hm/main`; tag recorded
- [ ] Images include the `otel` feature if tracing is wanted
- [ ] `docker compose config` clean; containers restart on reboot (`restart: unless-stopped`, docker enabled at boot)
- [ ] NTP synchronised on the host
- [ ] Log rotation (compose `x-logging`) and log shipping to the hospital SIEM

## D. Database

- [ ] HFS schema on the fork migration track: `SELECT version FROM schema_version` = 46 and `hm_schema_migrations` contains `hm-0001-search-parameter-epochs` ([database-migrations.md](database-migrations.md))
- [ ] Server parameters as in [postgresql.md §1](postgresql.md#1-server-parameters), adjusted to the host
- [ ] Pool budget computed: Σ pools + 20 < `max_connections` ([postgresql.md §2](postgresql.md#2-connection-pools-and-timeouts)); `HFS_PG_MAX_CONNECTIONS` set explicitly in the HTS container
- [ ] `pg_stat_statements` and slow-query log active
- [ ] After the HAPI data load: `VACUUM (ANALYZE)`; search benchmark (`scripts/ops/search-bench.py`) p95 within targets on the real data
- [ ] No invalid indexes (`SELECT indexrelid::regclass FROM pg_index WHERE NOT indisvalid` empty)

## E. Backup and recovery (blocking)

- [ ] Nightly `pg-backup.sh` cron installed, dumps copied off-host, `hfs_backup_*` metrics visible
- [ ] WAL archiving on, archive on a separate disk/mount, `pg_stat_archiver.failed_count` = 0
- [ ] Weekly `pg-basebackup.sh` + daily `wal-prune.sh` installed
- [ ] **Restore drill done on the production host class within the last 30 days**: logical restore and PITR to a chosen timestamp, timings recorded against the RTO ([backup-restore.md](backup-restore.md))
- [ ] RPO/RTO accepted by the business owner (default: RPO ≤ 5 min with PITR, RTO ≤ 1 h at ≤ 10M resources)

## F. Monitoring and on-call

- [ ] Prometheus scraping hfs, hts, postgres-exporter, node-exporter (`up` = 1 for all)
- [ ] Alert rules loaded (`/alerts` shows the groups in `docker/monitoring/alerts.yml`), routed to the on-call channel, one test alert received
- [ ] Grafana dashboard "Helios FHIR" imported; baseline recorded for a week before go-live
- [ ] On-call runbook = [monitoring.md §4](monitoring.md#4-runbook); escalation contacts listed

## G. Content

- [ ] Terminologies loaded and verified: SNOMED CT (version), LOINC (version), ICD-10-CM/PCS (FY), zh-Hant supplements, CVX ([terminology-updates.md](terminology-updates.md))
- [ ] Built-in code systems present (nothing to import: HTS writes them on every writable start, [terminology-updates.md §1.1](terminology-updates.md#11-built-in-code-systems)): `GET /CodeSystem?url=urn:iso:std:iso:4217&_elements=url,version,content` on HTS shows `content` `complete` (likewise `urn:iso:std:iso:3166` and `https://www.iana.org/time-zones`). Without ISO 4217, `HFS_VALIDATION_TERMINOLOGY_FAIL=closed` rejects every resource with a `Money` amount (Claim, Invoice, ExplanationOfBenefit …). Verified on staging under `enforce`: an Invoice with `totalNet.currency` `TWD` gets `201`, one with `XXX-bogus` gets `422`
- [ ] LOINC re-imported with the HTS build that goes live (required after any upgrade from a build before the LOINC importer rework): `hts import ./Loinc_<ver>.zip --format loinc`, then `$lookup` of a term shows its `LONG_COMMON_NAME`/`SHORTNAME` designations with `use` `http://loinc.org#…`. A database loaded by an older build gives other displays, designations and expansion order ([work-with-hts skill](../../.claude/skills/work-with-hts/SKILL.md#bulk-import-cli))
- [ ] SNOMED CT editions re-imported with the same build if ECL description/member/history filters or alternate identifiers are used (older loads have no `snomed_components` rows: those constraints match nothing); NDC re-imported if NDC is loaded (older loads lack the `ndc_*` tables: no 11-digit forms, filters or inactive codes)
- [ ] Release calendar owners assigned ([terminology-release-calendar.md](terminology-release-calendar.md))
- [ ] IGs installed at the versions the senders use ([ig-update-sop.md](ig-update-sop.md)); examples validate
- [ ] XML senders: a sample of each sender's real messages passes `$validate`. Child elements out of the FHIR order are errors (as the HL7 validator reports them), so under `enforce` such writes get `422`. If a sender cannot be fixed before go-live, set `HFS_VALIDATION_XML_ELEMENT_ORDER=warning` (accepted and logged as a warning; server-wide) and track the fix; do not use `off`, which hides the issue
- [ ] `HFS_VALIDATION_MODE` decided per integration (off / log / enforce) and documented
- [ ] `HFS_VALIDATION_TERMINOLOGY=remote` (the production compose file and Kubernetes config set it): LOINC, SNOMED CT and UCUM codes are only checked against HTS in remote mode; `embedded` checks the FHIR core value sets only. The default, `auto`, is remote whenever a terminology service is configured
- [ ] `HFS_VALIDATION_TERMINOLOGY_FAIL=closed` (the production compose file and Kubernetes config set it; the built-in default is `open`, which stores codes nobody checked whenever HTS is unavailable). Consequence agreed with the integration owners: while HTS is down or refuses `hfs`, `enforce` refuses every write with a coded value HTS has to check with `503` + `Retry-After` (OperationOutcome code `exception`, naming the terminology server and the cause); integrations must queue and retry `503`, not treat it as invalid data (`422`). Writes without such codes are unaffected. Verified on staging by stopping HTS: a POST of an Observation with a LOINC code gets `503`, after restarting HTS it gets `201`
- [ ] HTS monitored as a write dependency: `HtsDown` alert routed to on-call, `hfs` `/health` `components.terminology` and `hfs_terminology_up` on the dashboard; on-call knows the [terminology outage runbook](monitoring.md#terminology-outage)
- [ ] Custom SearchParameters the hospital needs installed and reindexed

## H. Functional acceptance

- [ ] Each integration's message set replayed against HFS in staging with identical results to HAPI (reads, searches, `_include`/`_revinclude`, paging, conditional create/update)
- [ ] `Patient/$everything`, `$export` on hospital data volume within agreed time
- [ ] `$validate` results reviewed for the TW Core profiles in use
- [ ] Web consoles (`/ui`, `/ui/hts`) behind admin sign-in
- [ ] Console roles reviewed after the `hm-0070` upgrade (manual step): every account listed in the `hm-0070-console-system-roles` note (`SELECT note FROM hm_schema_migrations WHERE name = 'hm-0070-console-system-roles'`, and the migration's `WARN` lines) checked by the security owner. "REVIEW former admins" are now `system-admin` on every endpoint although a binding used to limit them on one: change each to `user` with the assignments it should have, or record why it stays. "REVIEW OIDC subjects" may be escalated the same way if the role mapping makes them admins. Former global editors are read-only auditors until given per-endpoint `editor` assignments
- [ ] Console OIDC: unmatched identity-provider users are refused unless `HFS_CONSOLE_OIDC_DEFAULT_ROLE=user` is a deliberate choice; no stored `defaultRole` relies on a legacy `admin` value
- [ ] Every endpoint that holds patient data has FHIR auth `full` (console roles hide endpoints in the console only; `off`/`write-protect` endpoints are readable by anyone who reaches the server, and `/{endpoint}/metadata` reveals that an endpoint exists); the startup log lists no "FHIR authentication is off/write-protect" endpoint that should be private
- [ ] Admin, console and sync AuditEvents written before the upgrade removed from the default tenant ([console-sign-in.md, The administration trail](console-sign-in.md#the-administration-trail)); new ones are in `_hfs.admin-audit`, read at `/ui/admin-log`
- [ ] Load test at 2× expected peak: p95 and 5xx ratio within targets, `postgres_pool_waiting_callers` stays 0

## I. Cut-over day

- [ ] Final HAPI export + HFS load (or delta), counts reconciled per resource type
- [ ] Fresh `pg-backup.sh` after the load (first production restore point)
- [ ] Integrations switched one by one, each verified (first message round-trip)
- [ ] Watch Grafana for 2 hours; hypercare for 2 weeks with daily review of error ratio, slow queries, backups

## J. Process

- [ ] [Upgrade procedure](upgrade.md) rehearsed once on staging
- [ ] [Upstream merge plan](upstream-rebase.md) scheduled (fork is 4 upstream releases behind)
- [ ] Change management: every image, IG and terminology change goes through a ticket with backup + verification evidence
