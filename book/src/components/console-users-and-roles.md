# Console Users and Roles

The web console (`/ui`) gives every account one **system role** and any
number of **server assignments**. A user sees only the FHIR endpoints
assigned to them; an auditor reads every endpoint; a system administrator
manages everything. This page covers the role model, identity-provider
users and pre-provisioning, the configuration and the upgrades. Sign-in modes, sessions and CSRF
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

## Identity-provider users and pre-provisioning

With OIDC sign-in, everyone who signs in becomes a console user that
**Settings → Users** lists next to the built-in accounts, with its source,
e-mail, last sign-in and status. A system administrator can disable or
delete it, store a system role for it and assign servers to it. An auditor
can read the page but not change it.

- A person is recognised by the issuer and subject of their ID token,
  never by e-mail. Changing an e-mail address at the identity provider
  moves no access.
- The effective system role is the higher of the stored role and the role
  mapped from the token's role claim. A disabled user is always refused,
  and their open sessions end within `HFS_CONSOLE_RECHECK_MS`.
- A claim makes someone `system-admin` only through
  `HFS_CONSOLE_OIDC_ADMIN_VALUES`, never through the default role.

To give someone access **before their first sign-in**:

1. In the identity provider, require verified e-mail addresses
   (Keycloak: realm settings → **Login** → **Verify email**). Their account
   must show **Email verified**. The client's `email` scope must stay
   assigned, so ID tokens carry `email` and `email_verified`.
2. In the console, open **Settings → Users → Pre-provision an
   identity-provider user**. Enter their e-mail address, a system role
   (`user` sees only assigned servers) and how many days the entry stays
   valid.
3. Under **Server assignments**, pick the new entry (`pending:…`), a
   server and a server role.
4. The person signs in with single sign-on. The entry becomes **Active**
   and they see exactly the assigned servers; no role mapping is needed.

The first sign-in links the entry only when the token comes from the
configured issuer, the e-mail is verified, it matches the entry's address
(ignoring case) and exactly one enabled, unexpired entry has that address.
E-mails with non-ASCII characters never match and cannot be
pre-provisioned, because lookalike letters can pass for another address.
If any of
these fails, nothing is linked: the administration log records why, and
the sign-in falls back to the role mapping alone. An address that a linked
user already has cannot be pre-provisioned again. Deleting a user removes
the entry and its assignments and ends its sessions.

If the console's issuer URL changes, existing users no longer match their
entries and sign in as new users. `docs/ops/console-sign-in.md` has the
SQL that moves the entries and assignments to the new issuer when the
subjects stay the same.

The same operations are available in the admin API under
`/admin/console/oidc-users`.

## Configuration

| Variable | Default | Description |
|----------|---------|-------------|
| `HFS_CONSOLE_OIDC_DEFAULT_ROLE` | *(unset: refused)* | System role of an OIDC user whose token matches no mapped value: `user`, `auditor` or `none` (refused). Unset, `system-admin`, `admin` or an invalid value also refuse, with a startup warning. |
| `HFS_CONSOLE_OIDC_ADMIN_VALUES` | *(unset)* | Claim values that grant `system-admin`. |
| `HFS_CONSOLE_OIDC_VIEWER_VALUES` | *(unset)* | Claim values that grant `auditor`. |
| `HFS_CONSOLE_OIDC_EDITOR_VALUES` | *(unset)* | Deprecated; grants `auditor`. |
| `HFS_CONSOLE_ANONYMOUS_ROLE` | `auditor` | Role of visitors in mode `none`: `user`, `auditor` or `none`. |
| `HFS_CONSOLE_RECHECK_MS` | `10000` | How long another instance may keep using a changed role or a disabled account. |
| `HFS_CONSOLE_OIDC_PENDING_DAYS` | `30` | How many days a pre-provisioned identity-provider user stays valid for its first sign-in (1–3650). |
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

## Upgrade to the identity-provider user directory

Migration `hm-0071` adds the directory table and a `source` column on
assignments. Nothing else is rewritten.

- Existing OIDC users get an entry at their next sign-in, with no stored
  role, so their access does not change.
- Sessions that started before the upgrade keep using the role mapping
  until their next sign-in, and disabling a user does not end them. The
  server logs how many there are at startup. Revoke them under
  **Settings → Users → Sessions** after upgrading, or revoke all console
  sessions.
- Auditors can now read the users page and the user and assignment lists
  of the admin API.
- OIDC sign-in now fails when the console database cannot be read.
- A user with a stored role keeps it when their role claim disappears.
  Disable or delete the user to lock them out.

## Troubleshooting

| Symptom | Cause | Fix |
|---------|-------|-----|
| An OIDC user signs in and sees no endpoint. | The default role is `user` and nothing is assigned. | Add a server assignment, or map a claim value to `auditor`. |
| An OIDC user is refused after the upgrade. | No claim value matches and no default role is set. | Map a claim value, or set `HFS_CONSOLE_OIDC_DEFAULT_ROLE=user`. |
| A former editor cannot save data. | Global editors became auditors. | Assign `editor` on the endpoints they work on. |
| An endpoint shows the badge "FHIR API open". | Its FHIR authentication is off. | Turn on FHIR authentication; console roles do not protect the FHIR API. |
| An endpoint shows the badge "FHIR reads open". | Its FHIR authentication is write-protect. | Set it to `full` if its data must not be readable anonymously. |
| A server admin cannot save auth `off`. | Opening the FHIR API needs a system-admin. | Ask a system administrator. |
| A pre-provisioned user is not linked at sign-in. | Their e-mail is unverified, another entry has the same address, the entry expired, or the token comes from another issuer. | Read the reason in the administration log ("console OIDC user not linked"), fix it, and let them sign in again. |
| Every OIDC user starts over after an identity-provider move. | Users are keyed by issuer and subject. | Move the entries as `docs/ops/console-sign-in.md` describes, or pre-provision them again. |

## Limits and what is not verified

- Keycloak group mapping, ID-token signature checks (JWKS) and back-channel
  logout are later phases and are not covered here. Pre-provisioning
  trusts the identity provider's `email_verified` claim.
- The commands on this page were checked through the automated test suite,
  not against a deployed server; a live deployment is **not verified**.
