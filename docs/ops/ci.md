# CI on the HealthyMind fork

The upstream Helios workflows were written for Helios Software's self-hosted
runners (`runs-on: [self-hosted, Linux]`, a remote Docker host behind the
`DOCKER_HOST` secret, a macOS agent, a deploy agent). This repository has **no
self-hosted runners**, so those jobs queue until GitHub cancels them after
24 hours. The fork's gating CI is therefore its own workflow on GitHub-hosted
runners: **`.github/workflows/hm-ci.yml` ("HealthyMind CI")**.

## HealthyMind CI (`hm-ci.yml`)

Triggers: pull requests to `main`, pushes to `main` and `hm/main`, manual
dispatch. One run per ref (a new push cancels the running one).

| Job | What it runs |
|---|---|
| `rustfmt` | `cargo fmt --all -- --check` |
| `cargo audit` | RustSec advisories for every crate in `Cargo.lock`; see [Dependency audit](#dependency-audit) |
| `clippy (production features)` | `cargo clippy --locked --all-targets -p helios-hfs -p helios-hts --features $PROD_FEATURES -- $CLIPPY_ARGS` |
| `clippy (all features)` | `cargo clippy --locked --all-targets --all-features -- $CLIPPY_ARGS` (what upstream's ci.yml lint runs) |
| `test (<shard>)` ×10 | `cargo test --locked <packages> [--features …] <targets>` per crate group with the cargo-llvm-cov instrumentation (`source <(cargo llvm-cov show-env --export-prefix)`), then `cargo llvm-cov report --lcov` |
| `coverage summary` | merges the shards' lcov files, writes a per-crate line-coverage table to the job summary, uploads `coverage-report` (merged `lcov.info` + `coverage.md`) |

`PROD_FEATURES` is the production image's feature list (kept in sync by hand
with `hfs-eval/deploy/remote-build.sh`). `CLIPPY_ARGS` is upstream's allow-list.

Test shards (all build R4 with the crate's default features plus the named
backend features, i.e. the deployed configuration; other FHIR versions and
backends are compiled by the all-features clippy):

| Shard | Packages | Notes |
|---|---|---|
| core | helios-fhir, -fhir-macro, -fhirpath-support, -serde, -serde-support, -cds-hooks, -observability | |
| fhirpath+sof | helios-fhirpath, helios-sof | |
| persistence-sqlite | helios-persistence | targets that start no container (`hm-test-args.py --docker-free`) |
| persistence-postgres | helios-persistence `postgres` | `--lib` + the PostgreSQL integration targets against the `postgres:16` service (`HFS_TEST_PG_HOST`); on branches with `crates/endpoints` also `helios-endpoints` / `helios-sync` with `postgres` and their `pg_console` / `postgres_sync` tests |
| rest+hfs | helios-rest, helios-hfs | targets that start no container |
| rest-postgres | helios-rest `postgres` | the Docker-backed targets except MongoDB / Elasticsearch / MinIO / S3; testcontainers on the runner's Docker |
| hts-sqlite / hts-postgres | helios-hts (`postgres`) | the PostgreSQL run uses `HTS_TEST_PG_URL` (service container) |
| fhir-validator | helios-fhir-validator `fhirpath,xml` | |
| services+ui | helios-auth, -admin-auth, -audit, -subscriptions, -ui, -ui-chrome, -hts-ui | admin-auth / subscriptions with `postgres`; the email suite starts mailpit with testcontainers; also `helios-endpoints` / `helios-sync` on branches that have `crates/endpoints` / `crates/sync` (matrix `optional`: `dir:package[:feature[:test]]`, each part used only when present) |

Not run here: MongoDB, Elasticsearch, MinIO/S3 container suites (production
uses none of them), the Playwright browser suites, release builds, Inferno and
the other external smoke workflows. The Windows nightly (below) still runs the
whole Docker-free workspace selection with `--all-features`.

Runner sizing: `ubuntu-latest` has 4 vCPU, 16 GB RAM and ~14 GB free disk.
Every heavy job first runs `.github/scripts/hm-free-disk.sh` (removes .NET,
Android, GHC, CodeQL, … — about 30 GB more), builds without debuginfo
(`CARGO_PROFILE_DEV_DEBUG=0`) and caches dependencies with
`Swatinem/rust-cache` (one cache per job).

Toolchain: pinned to **1.100.0** with `RUSTUP_TOOLCHAIN` (rust-toolchain.toml
says `stable`; the variable wins). To bump: change `RUSTUP_TOOLCHAIN` and the
four `toolchain:` inputs in `hm-ci.yml`, fix any new clippy lints in the same PR.
A newer local `stable` (or an older one: 1.99's clippy reports ~80 `collapsible_if` /
doc-list findings in untouched code) can disagree with CI; reproduce with `cargo +1.100.0 clippy …`.

### Reproduce a shard locally

```bash
# selection for a shard (needs cargo on PATH)
python3 .github/scripts/hm-test-args.py helios-persistence --docker-free
.github/scripts/hm-select-multi.sh helios-rest helios-hfs
# PostgreSQL shards: any PostgreSQL 16 with superuser postgres/postgres
HFS_TEST_PG_HOST=127.0.0.1 HFS_TEST_PG_PORT=5432 \
  cargo test --locked -p helios-persistence --features helios-persistence/postgres --test postgres_tests
HTS_TEST_PG_URL=postgres://postgres:postgres@127.0.0.1:5432/postgres \
  cargo test --locked -p helios-hts --features helios-hts/postgres
# coverage for one shard
cargo llvm-cov --locked -p helios-auth --lcov --output-path lcov.info
python3 .github/scripts/hm-coverage-summary.py merged.info coverage.md lcov.info
```

### Dependency audit

The `cargo audit` job (cargo-audit 0.23.0) checks `Cargo.lock` — every crate of
every feature and target, not only the production build — against the RustSec
advisory database fetched at run time:

- a **vulnerability** or an **unsound** advisory fails the job;
- **unmaintained** and **yanked** notices are printed but do not fail it;
- the reviewed exceptions live in `.cargo/audit.toml` under
  `[advisories] ignore`, one id per line with a trailing `# reason`, and a
  comment block above it saying which crate/version it is, how it reaches the
  tree, why it is not exploitable here (or why no fix exists), the review date
  and when to remove it. `.github/scripts/hm-audit-ignores.py` fails the job
  when an entry has no reason, or when an ignored advisory no longer matches
  anything in `Cargo.lock` (delete stale entries).

A new advisory can turn the job red without a code change. Fix it by upgrading
(`cargo update -p <crate> --precise <patched>`, keeping `--locked` builds
working), or, when no fix is reachable, add a reviewed entry to
`.cargo/audit.toml` in the same PR. The same configuration applies locally:

```bash
cargo install --locked cargo-audit@0.23.0
cargo audit                       # reads .cargo/audit.toml
```

## UI design checks (`hm-ui.yml`)

"HealthyMind UI" runs on GitHub-hosted runners for pull requests to `main` /
`hm/main` (and pushes to `hm/main`) that touch the consoles, `locales/`,
`scripts/ui-lint/` or `DESIGN.md`, and on `workflow_dispatch`. It replaces
the self-hosted `ui-tests.yml` gate for this fork (that file stays disabled,
see below). The rules it enforces are in `DESIGN.md`.

| Job | What | Fails on |
|---|---|---|
| design lint | `scripts/ui-lint/ds_lint.py`: raw colours, raw px spacing, `!important`, new page-layer selectors in the stylesheets; hand-written `<table>` / card / tab markup and inline styles in templates | findings not in `scripts/ui-lint/baseline.json` (anything in `ds.css` / the ds macros) |
| build hfs | `cargo build --locked -p helios-hfs --features subscriptions` (debug, cached), uploaded as `hfs-ui-binary` | build errors |
| browser checks | in `mcr.microsoft.com/playwright:v1.49.1-noble`: boots that binary on SQLite with `crates/ui/e2e/boot.mjs`, then (1) `tests/design-gallery.spec.ts` — `/ui/_design` structure and visual regression, (2) `design-system.spec.ts` + `a11y.spec.ts` (must pass; `scripts/ui-lint/pw_ratchet.py` names failures against the empty `crates/ui/e2e/ratchet-baseline.json`), (3) with the `full_suite` input, the whole Playwright suite (informational, `continue-on-error`) | (1) any failure, including a screenshot diff; (2) any failing test |

The lint ratchet prints a notice when baselined entries are fixed; then shrink
the baseline (commands below) in the same PR. Do not grow a baseline to make
a PR pass without review; the Playwright baseline stays empty.

### Run the checks locally

```bash
# lint (Python 3, stdlib only)
python3 scripts/ui-lint/ds_lint.py            # check
python3 scripts/ui-lint/ds_lint.py --summary  # counts per rule
python3 scripts/ui-lint/ds_lint.py --update   # rewrite baseline.json after fixing violations

# browser checks: build hfs, then use the CI image so screenshots match
cargo build -p helios-hfs --features subscriptions
docker run --rm -it --shm-size=2g -v "$PWD:/work" -w /work/crates/ui/e2e \
  mcr.microsoft.com/playwright:v1.49.1-noble bash -c '
    npm ci
    (HFS_E2E_PORT=8080 node boot.mjs > /tmp/hfs.log 2>&1 &)
    until node -e "fetch(\"http://127.0.0.1:8080/ui\").then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"; do sleep 1; done
    export HFS_E2E_BASE_URL=http://127.0.0.1:8080
    npx playwright test tests/design-gallery.spec.ts --project=chromium
    PLAYWRIGHT_JSON_OUTPUT_NAME=/work/ratchet-report.json npx playwright test \
      tests/design-system.spec.ts tests/a11y.spec.ts --project=chromium --retries=1 --reporter=json,list'
python3 scripts/ui-lint/pw_ratchet.py ratchet-report.json            # check
python3 scripts/ui-lint/pw_ratchet.py ratchet-report.json --update   # rewrite ratchet-baseline.json
```

The binary must run in the container (glibc of Ubuntu 24.04 or older).

### Update the gallery's visual baselines

The baselines live in `crates/ui/e2e/tests/design-gallery.spec.ts-snapshots/`
and must be rendered in the CI image, never on a workstation:

```bash
gh workflow run hm-ui.yml -R healthymind-tech/medweave --ref <branch> -f update_snapshots=true
gh run download -R healthymind-tech/medweave <run-id> -n gallery-snapshots \
  -D crates/ui/e2e/tests/design-gallery.spec.ts-snapshots
git add crates/ui/e2e/tests/design-gallery.spec.ts-snapshots && git commit
```

(Or add `--update-snapshots` to the gallery command in the container above.)
A run that meets a missing baseline writes it and fails; its
`gallery-snapshots` artifact holds the new file, so the first run of a new
gallery section also yields its baseline. `workflow_dispatch` needs the
workflow on the default branch; until `hm-ui.yml` is on `main`, a push to
`hm/main` or `hm/design-system` runs it.

## Upstream workflows disabled in this repository

Disabled with `gh workflow disable` (a repository Actions setting; the files
are unchanged, so upstream merges do not conflict). All of these run only on
self-hosted runners and are triggered automatically (pull request, push,
schedule or comments), so they would sit queued on every PR or show as
cancelled every day.

| Workflow file | Name | Automatic triggers | Disabled |
|---|---|---|---|
| ci.yml | HFS Continuous Integration | push, pull_request, schedule | before the fork (already `disabled_manually`) |
| ci-extended.yml | HFS Extended CI (Beta/Nightly/MSRV) | schedule | 2026-11-20 |
| claude-code-review.yml | Claude Code Review | pull_request (also needs a `CLAUDE_CODE_OAUTH_TOKEN` secret) | 2026-11-20 |
| claude.yml | Claude Code | issue / review comments | 2026-11-20 |
| hts-ig-conformance.yml | HTS Terminology IG Conformance | schedule | 2026-11-20 |
| hts.yml | HTS Terminology Server CI | schedule | 2026-11-20 |
| inferno-us-core.yml | Inferno US Core Test Suite | schedule | 2026-11-20 |
| inferno-us-quality-core.yml | Inferno US Quality Core Test Suite | schedule | 2026-11-20 |
| keycloak-smoke.yml | Keycloak smoke (UI self-call) | schedule | 2026-11-20 |
| release-build.yml | Release build | pull_request (self-hosted build legs) | 2026-11-20 |
| ui-tests-matrix.yml | UI Tests (backend matrix) | push, schedule | 2026-11-20 |
| ui-tests.yml | UI Tests | pull_request | 2026-11-20 (replaced by `hm-ui.yml`) |
| validator-conformance.yml | Validator Conformance | pull_request, schedule | 2026-11-20 |

Re-enable one (e.g. after registering a self-hosted runner with the labels
`self-hosted, Linux` and Docker):

```bash
gh workflow enable -R healthymind-tech/medweave ui-tests.yml
gh workflow list -R healthymind-tech/medweave --all     # shows active / disabled_manually
```

Left enabled on purpose:

- **build-image.yml** — the team's CD image build (ubuntu-24.04).
- **windows-nightly.yml** — its `Test Rust (Windows, no Docker)` (~60 min
  build + ~20 min tests) and `Test Python` jobs run on `windows-latest`; its
  `Linting (clippy, Windows target)` job is self-hosted and stays queued.
  Because of that queued job a run never finishes on its own (GitHub cancels
  it after 24 h), and the workflow's concurrency group (one run per ref, no
  cancel-in-progress outside PRs) holds the next run of the same ref as
  `pending` until then. After a run's Windows jobs have finished, cancel it
  (`gh run cancel -R healthymind-tech/medweave <run-id>`) before dispatching the
  next one on that ref: `gh workflow run windows-nightly.yml --ref <branch>`.
- **fhir-bench-tests.yml** — benchmark script tests and shellcheck/actionlint,
  on `ubuntu-latest`.
- **hm-ci.yml** — this fork's CI.
- The `workflow_dispatch`-only / `workflow_call` workflows (audit-events,
  bulk-export-smoke, bulk-submit-smoke, cluster-smoke, deploy-server,
  fhir-benchmark, hts-benchmark, inferno-bulk-data, inferno-subscription,
  subscriptions-channels, subscriptions-smoke, validator-differential): they
  never start on their own, so they do not affect PRs. A manual dispatch would
  queue forever for lack of a self-hosted runner.
