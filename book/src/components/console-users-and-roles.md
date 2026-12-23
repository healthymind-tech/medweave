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

Hiding works in the console only. The FHIR API answers by each endpoint's
FHIR authentication mode: with `off` anyone who reaches the server reads
and writes the endpoint's data, with `write-protect` anyone reads it, and
even with `full` an anonymous `GET /{endpoint}/metadata` shows that an
endpoint exists. An endpoint that must stay private needs FHIR
authentication `full`. Only a system-admin may set an endpoint's
authentication to `off` or `write-protect`.

Console sign-ins, accounts, assignments, endpoint changes and sync jobs are
recorded in the administration log (`/ui/admin-log`, auditors and
system-admins), kept apart from every endpoint's data.

## Configuration

| Variable | Default | Description |
|----------|---------|-------------|
| `HFS_CONSOLE_OIDC_DEFAULT_ROLE` | *(unset: refused)* | System role of an OIDC user whose token matches no mapped value: `user`, `auditor` or `none` (refused). Unset, `system-admin`, `admin` or an invalid value also refuse, with a startup warning. |
| `HFS_CONSOLE_OIDC_ADMIN_VALUES` | *(unset)* | Claim values that grant `system-admin`. |
| `HFS_CONSOLE_OIDC_VIEWER_VALUES` | *(unset)* | Claim values that grant `auditor`. |
| `HFS_CONSOLE_OIDC_EDITOR_VALUES` | *(unset)* | Deprecated; grants `auditor`. |
| `HFS_CONSOLE_ANONYMOUS_ROLE` | `auditor` | Role of visitors in mode `none`: `user`, `auditor` or `none`. |
| `HFS_CONSOLE_RECHECK_MS` | `10000` | How long another instance may keep using a changed role or a disabled account. |
| `HFS_CONSOLE_STORE_OUTAGE_GRACE_SECONDS` | `60` | How long a cached session survives a session or account store outage; then it is refused until the store answers. |

Assign servers at **Settings → Users → Server assignments**. Each endpoint
has an immutable **code** (lowercase letters, digits and `-`, the name by
default) that later identity-provider group mappings will refer to. A code
is never reused, even after its endpoint is deleted: an endpoint created
again under the same name without a code gets `{name}-2`.

## Upgrade from the global role

| Before | After |
|--------|-------|
| `admin` | `system-admin` |
| `viewer` | `auditor` |
| `editor` | `auditor` (downgraded; existing bindings kept) |
| OIDC default role missing, or legacy `admin` | refused |
| `admin` limited by a binding on one endpoint | `system-admin` everywhere (listed for review) |

There is no longer a role that writes to every endpoint, so global editors
become read-only. Re-grant writes with per-server `editor` assignments; the
migration logs each downgraded account. A binding that used to lower a role
has no effect any more: a former administrator bound as `viewer` somewhere
keeps `system-admin`. The migration logs each such account and lists it in
its note (`hm_schema_migrations`); review every one and give it the `user`
role with the right assignments where needed.

Administration events used to be stored in the default endpoint's tenant.
Older ones stay there until removed; `docs/ops/console-sign-in.md` has the
cleanup.

## Troubleshooting

| Symptom | Cause | Fix |
|---------|-------|-----|
| An OIDC user signs in and sees no endpoint. | The default role is `user` and nothing is assigned. | Add a server assignment, or map a claim value to `auditor`. |
| An OIDC user is refused after the upgrade. | No claim value matches and no default role is set. | Map a claim value, or set `HFS_CONSOLE_OIDC_DEFAULT_ROLE=user`. |
| A former editor cannot save data. | Global editors became auditors. | Assign `editor` on the endpoints they work on. |
| An endpoint shows the badge "FHIR API open". | Its FHIR authentication is off. | Turn on FHIR authentication; console roles do not protect the FHIR API. |
| An endpoint shows the badge "FHIR reads open". | Its FHIR authentication is write-protect. | Set it to `full` if its data must not be readable anonymously. |
| A server admin cannot save auth `off`. | Opening the FHIR API needs a system-admin. | Ask a system administrator. |

## Limits and what is not verified

- Identity-provider directories, Keycloak group mapping and back-channel
  logout are later phases and are not covered here.
- The commands on this page were checked through the automated test suite,
  not against a deployed server; a live deployment is **not verified**.
