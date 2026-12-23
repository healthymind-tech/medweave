# Console sign-in, users and roles

The HFS web console (`/ui`) supports three sign-in modes (design
`docs/design/fhir-server-manager.md` §7, package P3):

| Mode | Entry to `/ui` | Who gets which role |
|---|---|---|
| `none` (default) | open, as before | visitors get `anonymousRole` (default `auditor`; `none` = sign-in required); admin pages need the break-glass administrator |
| `oidc` | **every page needs a session**: sign-in page → "Sign in with single sign-on" → IdP (Authorization Code + PKCE S256, `state`, `nonce`) | system role from a token claim (`roleClaim`, e.g. `realm_access.roles` or `groups`) through the role mapping; when nothing matches: refused, unless `defaultRole` is set to `user` or `auditor` (never `system-admin`) |
| `local` | **every page needs a session**: user name / password form | per built-in account (argon2id), set by admins |

## Roles: a system role and per-server assignments

Every account has one **system role** and any number of **server
assignments** (an endpoint and a server role on it).

| System role | What it reaches |
|---|---|
| `user` | only the endpoints assigned to it (with the assigned server role); every other endpoint does not exist for it |
| `auditor` (稽核員) | read-only on every endpoint (it is `viewer` everywhere); an assignment can raise it on one endpoint, never lower it |
| `system-admin` | everything: users and assignments, console sign-in settings, creating, duplicating and deleting endpoints, tenants, leftover data, sync jobs, `$rewrap` |

| Server role | On that endpoint |
|---|---|
| `viewer` | browse its pages and data (secrets never shown) |
| `editor` | + write FHIR data through the console (editor, batch, saved queries, bulk import) |
| `admin` | + manage that endpoint: its configuration, security, validation, terminology, IG packages, enable/disable, validation scans |

The **effective role** on an endpoint: a system-admin has full access;
otherwise the higher of the assignment and the auditor's implied `viewer`;
otherwise none. A server admin manages one endpoint only: never users,
assignments, console settings, or creating, duplicating and deleting
endpoints (no delegated member management in this version).

**Unassigned endpoints are invisible.** An endpoint a principal holds no
role on answers `404` exactly as an unknown endpoint, everywhere: the
overview, the sidebar and endpoint switcher, global search, pickers, the
sync and activity summaries, the about page count, the admin API list
(`GET /admin/endpoints` lists only visible endpoints), every direct URL
(`/ui/e/{endpoint}/…`, `/admin/endpoints/{name}/…`), htmx fragments
(including the data pages that infer their endpoint from `Referer` or the
`hm_ep` cookie — a hidden or unknown inferred endpoint is a `404`, never a
fall-back to the default endpoint), the FHIR API through the console
session, exports and audit views. Names of hidden endpoints never appear
in a shared-audience warning or an auth verification (they read "another
endpoint").

**Fail closed.** An unknown stored role, a missing assignment, a role
store that cannot be read: no access. A stored system role this build does
not know makes the console account store unavailable rather than guessed.
An anonymous `system-admin` is refused unless
`HFS_CONSOLE_ALLOW_ANONYMOUS_ADMIN=true` (development only).

**Group code.** Every endpoint has an immutable, unique `code` (lowercase
letters, digits, `-`; the name when not given at creation). It is the
stable key identity-provider groups will refer to (a later phase maps
Keycloak groups to assignments by code); `PUT`/`PATCH` that change it are
refused with `422` on field `code`.

**Hiding is console-level only: endpoints need FHIR auth `full` for real
isolation.** Console roles govern the console, the admin API and the
console session's FHIR calls. The FHIR API itself answers by the
endpoint's FHIR authentication mode, whatever the console shows:

* auth `off` (set, or inherited from a server whose effective mode is off:
  `HFS_AUTH_MODE=off`, or neither `HFS_AUTH_MODE` nor
  `HFS_AUTH_ENABLED=true`) accepts anonymous reads **and writes** from anyone
  who can reach the server;
* auth `write-protect` accepts anonymous **reads**;
* even with auth `full`, an anonymous caller can tell that an endpoint
  exists: `GET /{endpoint}/metadata` (exempt from authentication) answers
  `200` for an existing endpoint and `401` for an unknown path. The console's
  `404` for hidden endpoints does not apply to the FHIR layer.

So an endpoint that must stay private needs auth `full` with an identity
provider. The console marks `off` endpoints "FHIR API open" and
`write-protect` endpoints "FHIR reads open", and the server logs a warning
naming them at start. Setting an endpoint's auth to `off` or
`write-protect` (or removing its auth section while the server's mode is
one of those) needs the **system-admin** role, not the endpoint's server
admin role (`403` from the admin API, a field error in the console); the
change is audited (`fhir-access-opened` detail) and logged at `WARN`.

**Break-glass.** The `HFS_ADMIN_PASSWORD` administrator (user
`HFS_ADMIN_USER`, default `admin`) can sign in in every mode at
`/ui/login?local=1` (the sign-in page links it), unless `breakGlass` is
turned off. Its session also carries the legacy `hfs_admin` cookie, so the
admin API and the FHIR API keep accepting it as before. In mode `none`
break-glass cannot be turned off (it is how administrators sign in there).

## Switching it on

Console sign-in is installed when `HFS_MANAGER=on` or when
`HFS_CONSOLE_AUTH_MODE` is set explicitly, and the UI is served. Without
either, the console behaves exactly as before.

Settings live in the database (`hfs_console_settings`) and are edited by
admins at **Settings → Console sign-in** (`/ui/settings/auth`) or through
`PUT /admin/console/settings`. Environment variables bootstrap them and,
when set, **pin** their field (shown read-only with a 🔒 and the variable
name; a save that changes it is refused) — so a broken configuration can
always be repaired from the environment and a restart.

| Variable | Field | Notes |
|---|---|---|
| `HFS_CONSOLE_AUTH_MODE` | `mode` | `none` \| `oidc` \| `local` |
| `HFS_CONSOLE_ANONYMOUS_ROLE` | `anonymousRole` | `user` \| `auditor` (default) \| `none` (`system-admin` only with `HFS_CONSOLE_ALLOW_ANONYMOUS_ADMIN=true`, development). The legacy `viewer`/`editor` read as `auditor`, `admin` as `system-admin`, with a warning |
| `HFS_CONSOLE_OIDC_ISSUER` | `oidc.issuer` | discovery at `{issuer}/.well-known/openid-configuration` |
| `HFS_CONSOLE_OIDC_CLIENT_ID` | `oidc.clientId` | e.g. `hfs-web` |
| `HFS_CONSOLE_OIDC_CLIENT_SECRET` / `_FILE` | `oidc.clientSecret` | confidential clients; never stored in the DB. A secret typed in the console is stored AES-256-GCM sealed and needs `HFS_SECRET_KEYS` |
| `HFS_CONSOLE_OIDC_SCOPES` | `oidc.scopes` | default `openid profile email` |
| `HFS_CONSOLE_OIDC_ROLE_CLAIM` | `oidc.roleClaim` | dotted path; ID token first, then the access token |
| `HFS_CONSOLE_OIDC_ADMIN_VALUES` / `_EDITOR_VALUES` / `_VIEWER_VALUES` | `oidc.roleMapping.*` | comma lists; the highest match wins. `ADMIN` → `system-admin`; `VIEWER` → `auditor`; `EDITOR` is deprecated and also maps to `auditor` (edit rights are per endpoint) |
| `HFS_CONSOLE_OIDC_DEFAULT_ROLE` | `oidc.defaultRole` | system role when nothing matches: unset or `none` = **refused** (the default, fail closed) \| `user` (signs in, sees only assigned endpoints) \| `auditor`. `system-admin`/`admin` and any invalid value also mean refused, with a startup warning; a default never yields `system-admin` (the console refuses to save it) |
| `HFS_CONSOLE_SESSION_IDLE_MINUTES` | `sessionIdleMinutes` | default 480 |
| `HFS_CONSOLE_SESSION_ABSOLUTE_HOURS` | `sessionAbsoluteHours` | default 24 |
| `HFS_CONSOLE_BREAK_GLASS` | `breakGlass` | default `true` |
| `HFS_CONSOLE_PASSWORD_MIN_LENGTH` | `local.minPasswordLength` | default 12, never below 8 |
| `HFS_CONSOLE_LOCKOUT_FAILURES` / `_LOCKOUT_MINUTES` | `local.lockout*` | default 5 failures / 15 min, per client address **and** per account |
| `HFS_CONSOLE_ALLOWED_ORIGINS` | `allowedOrigins` | extra origins accepted on writes |
| `HFS_CONSOLE_PUBLIC_URL` | — | the console's public origin (default: the origin of `HFS_BASE_URL`); the OIDC redirect URI is `{origin}/ui/callback` |
| `HFS_CONSOLE_STORE_OUTAGE_GRACE_SECONDS` | — | how long a cached session survives a session/account store outage after its last successful check (default 60); then it is refused until the store answers |
| `HFS_CONSOLE_RECHECK_MS` | — | how long an instance trusts a session/settings snapshot (default 10000) — the cluster revocation bound |

Legacy `HFS_UI_LOGIN_CLIENT_ID` / `_SECRET` / `_SCOPES` with
`HFS_AUTH_ISSUER` (upstream #1449) are read as the OIDC bootstrap when the
`HFS_CONSOLE_OIDC_*` variables are unset.

**Switching modes in the console** is refused unless it can work:
`local` needs at least one enabled system-admin account; `oidc` needs a passed
**Test sign-in** of the saved OIDC client in the admin's own browser session
(save the client with the mode unchanged → "Test sign-in" → the IdP round
trip → switch). Through the REST API a switch to `oidc` needs a reachable
discovery document instead. URLs typed in the console (issuer, token
endpoint) pass the outbound SSRF policy (`HFS_OUTBOUND_ALLOW` for internal
IdPs); URLs from the environment are trusted.

### Keycloak example (realm `hfs-test`)

```sh
HFS_MANAGER=on
HFS_CONSOLE_AUTH_MODE=oidc
HFS_CONSOLE_OIDC_ISSUER=https://medweave.gugulu.tw/auth/realms/hfs-test
HFS_CONSOLE_OIDC_CLIENT_ID=hfs-web
HFS_CONSOLE_OIDC_CLIENT_SECRET_FILE=/run/secrets/hfs-web
HFS_CONSOLE_OIDC_ROLE_CLAIM=realm_access.roles
HFS_CONSOLE_OIDC_ADMIN_VALUES=hfs-admin
HFS_CONSOLE_OIDC_VIEWER_VALUES=hfs-auditor
# Unmatched users are refused unless this is set:
HFS_CONSOLE_OIDC_DEFAULT_ROLE=user
```

Register `https://medweave.gugulu.tw/ui/callback` as a valid redirect URI of the
client and `https://medweave.gugulu.tw/ui/login?signed_out=1` as a valid
post-logout redirect URI.

## Accounts (mode `local`)

**Settings → Users** (`/ui/settings/users`) or `/admin/console/users`:
create (a generated one-time password is shown once, or set one; new
accounts are `user` unless chosen), change the system role, disable (ends
the account's sessions), reset password (new one-time password, sessions
end), delete. The users table shows each account's servers; **Server
assignments** on the same page add or remove an assignment (subject
`local:{username}` or `oidc:{issuer}|{sub}`, an endpoint, a server role).
Each endpoint's home page shows system-admins who has access to it. All of
it is system-admin only, every change is audited, and sessions pick it up
within `HFS_CONSOLE_RECHECK_MS`. Accounts created by an admin must change
their password at first sign-in (`/ui/account/password`). The last enabled
system-admin cannot be disabled, demoted or deleted. The user name of the
break-glass administrator is reserved.

The admin API accepts only the system role names (`user`, `auditor`,
`system-admin`) for an account's `role`; the old `viewer`/`editor`/`admin`
are refused with `422`.

Passwords: argon2id (`m=19456 KiB, t=2, p=1`), at least the minimum length,
not containing the user name, not one repeated character, not on the list
of the 10,000 most common passwords (shipped in the binary). Failed
sign-ins are counted per client address and per account; after the limit
the client/account is refused for the lockout window, even with the right
password. Error messages are generic (no user enumeration).

First start in mode `local` with no accounts: only break-glass can sign in;
create the first system-admin account at Settings → Users.

## Sessions

Cookie `__Host-hfs_console` when it is `Secure`, `hfs_console` when it is not
(`Path=/; HttpOnly; SameSite=Strict`; `HFS_ADMIN_COOKIE_SECURE` decides:
`true` always `Secure`, `false` never, `auto` when the sign-in came over
HTTPS — `X-Forwarded-Proto: https`, an `https://` `Origin`/`Referer` — or
`HFS_BASE_URL` is `https://`). A browser accepts a `__Host-` cookie only
from this host over HTTPS, with `Path=/` and no `Domain`, so another host
under the same parent domain cannot plant a session (upstream #3338, the
same scheme as the HFS_AUTH web login's `__Host-hfs_session`); over plain
HTTP it would drop such a cookie, so the plain name stays there and plain-HTTP
sign-in (local development, an internal HTTP deployment) works as before. A
request is signed in by `__Host-hfs_console` whenever it carries one, by
`hfs_console` only when it would itself get plain cookies: on HTTPS the plain
name is not read. Behind a TLS-terminating proxy set
`HFS_ADMIN_COOKIE_SECURE=true` (or an `https://` `HFS_BASE_URL`), so every
request agrees that cookies are `Secure`. Upgrading from a build before the
rename signs every HTTPS console user out once (their `hfs_console` cookie is
no longer read); the next sign-in clears the old cookies. The cookie holds a
random 256-bit token; only its
SHA-256 is stored, in `login_sessions` (`kind='console'`) on PostgreSQL —
shared by every instance and surviving restarts — else in memory. On a
PostgreSQL deployment the server **refuses to start** when the console's
PostgreSQL session or lockout store cannot be opened (it used to fall back
to per-process memory stores, where a sign-out, a disabled account or a
lockout held on one instance only). Idle and
absolute lifetimes as configured. A role change, a disabled account or a
mode switch reaches a session on its next request on the instance that made
the change and within `HFS_CONSOLE_RECHECK_MS` elsewhere. OIDC sessions keep
the IdP tokens server-side, refresh the access token when it expires (and
re-map the role; no role → the session ends), and sign-out sends the
browser to the IdP's end-session endpoint. Admins see and end live
sessions at Settings → Users.

**Store outages fail closed.** When the session store or the account store
cannot be read (a database restart, a rolling upgrade), an instance keeps
serving a session from its cache for 60 s after it last verified it
(`HFS_CONSOLE_STORE_OUTAGE_GRACE_SECONDS`), then refuses it
until the store answers again; an instance with nothing cached (a fresh
instance of a rolling upgrade) refuses at once. Before, a cached session
stayed valid for the whole outage, so a disabled account or a revoked
session kept working there. Role bindings that cannot be read already gave
no endpoint access.

## CSRF

1. `SameSite=Strict` session cookie.
2. Every state-changing request made with the cookie must carry an `Origin`
   (else `Referer`) of this site: the request host, the console's public
   origin, `HFS_ADMIN_ALLOWED_ORIGINS` or `allowedOrigins`.
3. And the session's synchronizer token: header `X-CSRF-Token` or form
   field `_csrf`. The layout loads `/ui/assets/csrf.js`, which adds it to
   htmx requests, same-origin `fetch` writes and post forms from the
   `__Host-hfs_csrf` cookie (`hfs_csrf` over plain HTTP; readable by the
   page only, `SameSite=Strict`); the
   server compares it with the token stored in the session.

Requests with `Authorization` (scripts) are not cookie-authenticated and
need no token.

## Admin API

```text
GET|PUT /admin/console/settings              PUT needs If-Match: "<revision>"; secrets via {"secrets": {"oidc.clientSecret": {"set": "…"} | "clear"}}
POST    /admin/console/settings/$test-oidc   discovery probe
GET|POST /admin/console/users ; GET|PUT|DELETE /admin/console/users/{id}   (PUT: If-Match)
POST    /admin/console/users/{id}/$reset-password
GET     /admin/console/bindings ; PUT|DELETE /admin/console/bindings/{subject}/{endpoint}
GET     /admin/console/sessions ; DELETE /admin/console/sessions/{key}
```

Credentials: a console admin session (with the CSRF token on writes), the
break-glass `Authorization: Basic`/`Bearer <password>`, or — with
SMART/OIDC on — a bearer JWT validated like a FHIR token that holds
`HFS_ADMIN_TOKEN_SCOPE` (default `system/*.cruds`; it acts as
`token:{sub}`). Errors are OperationOutcomes (`422` per field with
`expression`, `409` rule/conflict, `412` stale `If-Match`, `428` without
it).

The endpoint admin API (`/admin/endpoints/**`) admits console sessions by
role: `GET /admin/endpoints` lists the endpoints the caller can see; reads
of one endpoint need `viewer` on it (redacted); writes to it need the
server `admin` role on it; creating, duplicating, deleting endpoints,
provisioning retries, leftover data, the unnamed `$verify-*` probes,
`$rewrap` and everything else need `system-admin`. An endpoint the caller
holds no role on is `404`. A `409` for a taken name, path, code or tenant
names the other endpoint only to callers who can see it ("already used by
another endpoint" otherwise), and `GET /admin/endpoints/{name}/tenant`
omits `purgeAllowed` for callers who cannot see every endpoint (it would
reveal a hidden endpoint sharing the tenant). Opening an endpoint's FHIR
API (auth `off`/`write-protect`) needs `system-admin`, see above.

The console session works on the admin API whatever the FHIR auth mode.
With `HFS_AUTH_MODE=full` (or `write-protect`) the admin tier's
authentication accepts, besides a bearer token and the break-glass
credential, a request that sends no `Authorization` and whose cookie names
a live console session (local, OIDC or break-glass sign-in). It applies the
same rule as the admin guard: the system role and per-endpoint bindings
above, `404` for an endpoint the caller holds no role on, and a same-site
`Origin` plus the session's `X-CSRF-Token` on every write (`403` without).
A request with no session and no token is `401`. An `Authorization` header
always wins over the cookie, and bearer tokens are checked exactly as
before. This applies to the admin tier only: on the FHIR routes a console
session is a credential only through an endpoint's `consoleAccess`, mapped
to SMART scopes. Before this release, such a request under auth `full` got
`401 Missing Authorization header`.

## The administration trail

Console sign-ins and accounts, role bindings (endpoint and terminology),
endpoint administration (create, edit, enable/disable, delete, purges) and
sync jobs are recorded as AuditEvents in the tenant **`_hfs.admin-audit`**
(`helios_audit::ADMIN_AUDIT_TENANT`). No endpoint can be bound to it
(endpoint tenants never start with `_`) and the FHIR tenant door refuses it
from every source (header, URL, token claim), so no endpoint's FHIR API or
`/ui/e/{endpoint}/audit` page serves these events. Auditors and
system-admins read it at **Administration log** (`/ui/admin-log`) or
`GET /admin/audit` (FHIR searchset Bundle, `_count`, `cursor`).

Every event names its actor in `agent.name` and `agent.who.display` (the
**Who** column) as the display name followed by the stable subject, for
example `Alice (local:alice)`, `Alice (oidc:{iss}|{sub})` or
`ops-user (token:{iss}|{sub})`; the subject alone when there is no display
name (the break-glass account shows as `admin`). A display name or an OIDC
`name` claim is chosen by the user, so it is never shown without the
subject. A bearer caller is the token's user (`preferred_username`, else
`name`, then its `sub`), never its OAuth client: the client (`azp`, else
`client_id`) is recorded as the event's `client` detail. The subject is
also kept in `agent.who.identifier`, and the log appends it to the name of
events recorded before this change. Role-binding and account changes carry a readable
action in `subtype` (system `urn:helios:console:admin-action`):
`role-binding-set`, `role-binding-removed`, `user-created`, `user-updated`
(role or status changes), `user-deleted`, `user-password-reset`. Before,
a binding change showed as a bare "Update Endpoint/…" with no **Who**.

The trail also takes:

* the request audit of every admin API call (`/admin`, `/admin/...`,
  writes and refusals; reads are excluded by default) and of console
  requests that resolve no endpoint tenant;
* tenant deletes and purges, from `DELETE /admin/tenants/{id}` and from the
  console's **Tenants** page (refused attempts included).

`HFS_AUDIT_TENANT` does not redirect it: that tenant may be an endpoint's.
`_hfs.admin-audit` is a reserved tenant id: it is never listed (Tenants
page, `GET /admin/tenants`), and no path deregisters or purges it (the
console, the admin API and the storage layer all refuse it). It is erased
only by the retention settings or by the maintenance SQL below.

Before this change the same events were written to the **default
tenant**, where anyone who could read the default endpoint's AuditEvents
(its viewers, `GET /AuditEvent` on it) saw hidden endpoint names, ids,
bindings and console accounts. Those older events are not moved. After
upgrading, review and remove them (PostgreSQL, table audit store; the
trail is append-only, so deletes need the maintenance switch):

```sql
BEGIN;
SET LOCAL hfs.audit_maintenance = 'on';
-- Inspect first: console/admin/sync events in the default tenant.
SELECT id, recorded FROM audit_event
 WHERE tenant_id = 'default'
   AND (resource::text LIKE '%"source"%"console"%'
        OR resource::text LIKE '%"sync-action"%'
        OR resource::text LIKE '%"audit-operation"%"purge"%'
        OR resource::text LIKE '%"Endpoint/%'
        OR resource::text LIKE '%"ConsoleUser/%'
        OR resource::text LIKE '%/admin/%');
-- Then delete the same rows (audit_event_ref first).
DELETE FROM audit_event_ref r USING audit_event e
 WHERE r.tenant_id = e.tenant_id AND r.id = e.id AND e.tenant_id = 'default'
   AND (e.resource::text LIKE '%"source"%"console"%'
        OR e.resource::text LIKE '%"sync-action"%'
        OR e.resource::text LIKE '%"audit-operation"%"purge"%'
        OR e.resource::text LIKE '%"Endpoint/%'
        OR e.resource::text LIKE '%"ConsoleUser/%'
        OR e.resource::text LIKE '%/admin/%');
DELETE FROM audit_event
 WHERE tenant_id = 'default'
   AND (resource::text LIKE '%"source"%"console"%'
        OR resource::text LIKE '%"sync-action"%'
        OR resource::text LIKE '%"audit-operation"%"purge"%'
        OR resource::text LIKE '%"Endpoint/%'
        OR resource::text LIKE '%"ConsoleUser/%'
        OR resource::text LIKE '%/admin/%');
COMMIT;
```

Use your default tenant's id if it is not `default`, and keep a copy first
if your retention policy requires it. Deployments whose audit sink is a
file, CloudWatch or S3 keep those events where the sink put them: restrict
access there. Until they are removed, restrict the default endpoint to
auditors and system-admins.

## The FHIR API from the console

A console session is also a credential on the FHIR API (`/{endpoint}/…`)
when the request carries no `Authorization`: the console principal gets
the scopes of its effective role on the endpoint (none: `404`, as an
unknown endpoint) limited by the endpoint's
`consoleAccess` (`off` = no credential, `read-only` = `system/*.rs`,
`role-based` = viewer `*.rs`, editor `*.cruds`, admin `*.cruds` + purge,
reindex, bulk-submit). Writes need a same-site `Origin`.

## HTS console

HTS keeps its own administrator password. `HTS_CONSOLE_REQUIRE_LOGIN=true`
puts **all** of `/ui/hts` behind the HTS admin session (sign-in at
`/ui/hts/login`), so the visible console has no public area while HFS runs
in mode `oidc` or `local`. It defaults to on when the HTS process sees
`HFS_CONSOLE_AUTH_MODE=oidc|local` (shared environment), else off. With it
on and no `HTS_ADMIN_PASSWORD`, the console refuses every page (`503`) —
it never runs open. HTS single sign-on with the console's OIDC client is a
later step.

## Upgrading to system roles (migration `hm-0070`)

The single global role (`viewer` < `editor` < `admin`) with lowering or
raising bindings became a system role plus per-server assignments. On
PostgreSQL the fork migration `hm-0070-console-system-roles` rewrites the
stored data once, in one transaction; the memory store reads old values the
same way.

| Before | After | Why |
|---|---|---|
| account `admin` | `system-admin` | the same powers |
| account `viewer` | `auditor` | read-only everywhere, as before |
| account `editor` | `auditor` (**downgraded**) | there is no "write everywhere" role any more; mapping it to `system-admin` would escalate it, to `user` would hide every endpoint. Its existing bindings are kept, so an `editor` binding still grants writes there. Each downgraded account is logged at `WARN` and listed in the migration's note (`hm_schema_migrations`); re-grant writes with per-server `editor` assignments |
| binding `viewer`/`editor`/`admin` on an endpoint | the same server role on that endpoint | — |
| binding that **lowered** a global role | no effect any more | an assignment only raises (an auditor stays `viewer` at least; a system-admin has everything). A former `admin` account bound as `viewer`/`editor` somewhere **stays `system-admin`** and so gains full rights there: hm-0070 logs each such case at `WARN` and lists it in the migration note (`REVIEW former admins …`); OIDC subjects with such a binding are listed as possible cases (`REVIEW OIDC subjects …`, their system role comes from the role mapping). Review every listed account: set its system role to `user` and keep the assignments it should have |
| `anonymousRole` `viewer`/`editor` | `auditor` | |
| `oidc.defaultRole` `viewer`/`editor` | `auditor` | read leniently at every load; the stored JSON is **not** rewritten |
| `oidc.defaultRole` `admin` (legacy) or `system-admin` | refused (unmatched users cannot sign in) | a default never makes anyone a system-admin; `auditor` would still open every endpoint's data to every IdP user, so refusing is the safe reading. Map an admin claim value instead |
| `oidc.defaultRole` missing | refused | fail closed; set `user` explicitly to let unmatched users sign in |
| `HFS_CONSOLE_OIDC_EDITOR_VALUES` | maps to `auditor` | deprecated |
| endpoints without a `code` | `code` = name; unique index `uq_hfs_endpoints_code` over **every** row, deleted ones included | codes are never reused: a deleted endpoint keeps its code. A new endpoint under the same name created without a code gets the next free `{name}-2`, `{name}-3`, …; an explicit reused code is refused (`409` on field `code`). Endpoints deleted before hm-0070 have no code |

**Breaking changes.**

* OIDC users matching no role value are **refused** unless
  `HFS_CONSOLE_OIDC_DEFAULT_ROLE=user` (or the settings page's default
  role) says otherwise; this also applies to stored settings without the
  field and to a legacy `defaultRole: "admin"`, which used to make every
  such user an administrator.
* Former admins whose binding lowered their role on an endpoint are now
  `system-admin` everywhere: review the accounts hm-0070 lists.
* Admin, console and sync AuditEvents moved from the default tenant to
  `_hfs.admin-audit` (see [The administration trail](#the-administration-trail));
  clean up the old ones.
* Endpoint codes are never reused after a deletion (a recreated name
  without an explicit code gets `{name}-2`).
* Setting an endpoint's FHIR auth to `off`/`write-protect` needs
  `system-admin`.
* Overview health tiles and `purgeAllowed` are shown only to callers who
  see every endpoint.
* Former global editors are read-only (see above).
* Bindings no longer lower a role.
* Duplicating, deleting, provisioning retries and the sync jobs page's
  writes need `system-admin`; `/ui/sync` and `/ui/status` need `auditor`.
* The admin API refuses the old role names for accounts (`422`).
* PostgreSQL deployments refuse to start when the console stores cannot be
  opened.
* Unassigned endpoints answer `404` (not `403`) to console sessions.

**Revocation delay.** A role change, a removed assignment or a disabled
account takes effect on the instance that made it at the next request and on
the others within `HFS_CONSOLE_RECHECK_MS` (default 10 s). An OIDC user's
system role is re-read from the IdP at token refresh only.
