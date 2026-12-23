# Console Users and Roles

The web console (`/ui`) gives every account one **system role** and any
number of **server assignments**. A user sees only the FHIR endpoints
assigned to them; an auditor reads every endpoint; a system administrator
manages everything. This page covers the role model, its configuration and
the upgrade from the single global role. Sign-in modes, sessions and CSRF
are in `docs/ops/console-sign-in.md` in the repository.

## Prerequisites

- An HFS build with the FHIR server manager (`HFS_MANAGER=on`) and console
  sign-in (`HFS_CONSOLE_AUTH_MODE=local` or `oidc`).
- A system administrator account, or the break-glass administrator
  (`HFS_ADMIN_PASSWORD`, sign-in at `/ui/login?local=1`).

## The two role axes

| System role | What it reaches |
|-------------|-----------------|
| **user** | Only the endpoints assigned to it, with the assigned server role. |
| **auditor** | Read-only (`viewer`) on every endpoint; an assignment can raise it on one endpoint. |
| **system-admin** | Everything: users, assignments, console settings, creating, duplicating and deleting endpoints. |

| Server role | On the assigned endpoint |
|-------------|--------------------------|
| **viewer** | Browse pages and data; secrets are never shown. |
| **editor** | Also write FHIR data through the console. |
| **admin** | Also manage that endpoint's configuration, packages and scans. |

The effective role on an endpoint is full access for a system-admin, else
the higher of the assignment and the auditor's implied `viewer`, else none.
A server admin never manages users, assignments or other endpoints.

An endpoint the account holds no role on answers `404`, as if it did not
exist: in lists, search, the sidebar, direct URLs, htmx fragments, the admin
API and the FHIR API called with the console session.

## Configuration

| Variable | Default | Description |
|----------|---------|-------------|
| `HFS_CONSOLE_OIDC_DEFAULT_ROLE` | `user` | System role of an OIDC user whose token matches no mapped value: `user`, `auditor` or `none` (refused). `system-admin` is ignored. |
| `HFS_CONSOLE_OIDC_ADMIN_VALUES` | *(unset)* | Claim values that grant `system-admin`. |
| `HFS_CONSOLE_OIDC_VIEWER_VALUES` | *(unset)* | Claim values that grant `auditor`. |
| `HFS_CONSOLE_OIDC_EDITOR_VALUES` | *(unset)* | Deprecated; grants `auditor`. |
| `HFS_CONSOLE_ANONYMOUS_ROLE` | `auditor` | Role of visitors in mode `none`: `user`, `auditor` or `none`. |
| `HFS_CONSOLE_RECHECK_MS` | `10000` | How long another instance may keep using a changed role or a disabled account. |

Assign servers at **Settings → Users → Server assignments**. Each endpoint
has an immutable **code** (lowercase letters, digits and `-`, the name by
default) that later identity-provider group mappings will refer to.

## Upgrade from the global role

| Before | After |
|--------|-------|
| `admin` | `system-admin` |
| `viewer` | `auditor` |
| `editor` | `auditor` (downgraded; existing bindings kept) |
| OIDC default role missing | `user` (was: refused) |

There is no longer a role that writes to every endpoint, so global editors
become read-only. Re-grant writes with per-server `editor` assignments; the
migration logs each downgraded account. A binding that used to lower a role
has no effect any more.

## Troubleshooting

| Symptom | Cause | Fix |
|---------|-------|-----|
| An OIDC user signs in and sees no endpoint. | The default role is `user` and nothing is assigned. | Add a server assignment, or map a claim value to `auditor`. |
| A former editor cannot save data. | Global editors became auditors. | Assign `editor` on the endpoints they work on. |
| An endpoint shows the badge "FHIR API open". | Its FHIR authentication is off. | Turn on FHIR authentication; console roles do not protect the FHIR API. |

## Limits and what is not verified

- Identity-provider directories, Keycloak group mapping and back-channel
  logout are later phases and are not covered here.
- The commands on this page were checked through the automated test suite,
  not against a deployed server; a live deployment is **not verified**.
