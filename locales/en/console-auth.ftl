# Console sign-in, users and roles (package P3, crates/ui/src/{login,account,
# console_settings,console_users}.rs). en is the source; zh-Hant must define
# the same keys (checked by a test); de and es fall back to en.

console-product = FHIR Server Console
console-product-short = MedWeave
console-login-title = Sign in
console-login-lede-oidc = Sign in with your organization's account.
console-login-lede-local = Sign in with your console account.
console-login-lede-break-glass = Emergency administrator access with the server's break-glass password (HFS_ADMIN_PASSWORD).
console-login-with-idp = Sign in with single sign-on
console-login-break-glass = Administrator sign-in (break-glass)
console-login-back-to-idp = Back to single sign-on
console-login-signed-out = You have signed out.
console-login-no-oidc = Single sign-on is not available: { $reason }
console-login-failed-title = Sign-in failed
console-back = Back
console-sign-out = Sign out
console-sign-out-idp = Sign out of the identity provider

console-forbidden-title = Not allowed
console-forbidden-text = This page needs the { $role } role. Ask an administrator if you need access.
console-noaccess-title = No access to this console
console-noaccess-text = { $user } signed in, but no console role is assigned to this account.
console-csrf-title = Request refused
console-csrf-text = The request did not come from this console page (or the page is out of date). Reload the page and try again.

console-mode-none = None — the console is open (visitors get the anonymous role)
console-mode-oidc = OpenID Connect single sign-on — every page needs a session
console-mode-local = Built-in accounts — every page needs a session

console-settings-auth-title = Console sign-in
console-settings-auth-lede = How people sign in to this console, and what they may do.
console-settings-users-title = Users and roles
console-settings-users-lede = Built-in accounts, the servers each one is assigned to, and live sessions. System roles: user (only the servers assigned below), auditor (read-only on every server), system-admin (everything, including users and server settings). Server roles: viewer (browse), editor (+ write data), admin (+ that server's settings).
console-settings-not-persistent = This server has no PostgreSQL database: settings, accounts and sessions are kept in memory until restart.
console-settings-no-break-glass = No break-glass administrator: HFS_ADMIN_PASSWORD is not set or break-glass is off. A broken configuration can then only be repaired through the environment.
console-settings-mode = Sign-in mode
console-settings-pinned = set by
console-settings-anonymous-role = Role of anonymous visitors (mode none)
console-settings-break-glass = Allow the HFS_ADMIN_PASSWORD administrator to sign in (break-glass)
console-settings-oidc = OpenID Connect client
console-settings-oidc-issuer = Issuer URL
console-settings-oidc-client-id = Client id
console-settings-oidc-scopes = Scopes
console-settings-oidc-role-claim = Role claim (dotted path, e.g. realm_access.roles or groups)
console-settings-oidc-admin-values = Claim values granting admin (comma separated)
console-settings-oidc-editor-values = Claim values granting editor
console-settings-oidc-viewer-values = Claim values granting viewer
console-settings-oidc-secret = Client secret (confidential clients)
console-settings-secret-set = set
console-settings-secret-unset = not set
console-settings-secret-no-keyring = Storing a secret needs HFS_SECRET_KEYS.
console-settings-secret-clear = Remove the stored client secret
console-settings-oidc-default-role = Role when no claim value matches
console-settings-local = Accounts and sessions
console-settings-min-length = Minimum password length
console-settings-lockout-failures = Failed sign-ins before lockout
console-settings-lockout-minutes = Lockout and failure window (minutes)
console-settings-session-idle = Session idle lifetime (minutes)
console-settings-session-absolute = Session absolute lifetime (hours)
console-settings-allowed-origins = Extra origins accepted on writes (comma separated)
console-settings-saved = Settings saved.
console-settings-test-title = Test sign-in
console-settings-test-lede = Before switching to OpenID Connect, save the client and run a test sign-in with it.
console-settings-test-passed = A test sign-in with the saved OpenID Connect client passed. You may switch the mode.
console-settings-test-button = Test sign-in
console-settings-test-ok = Test sign-in passed for { $user } (role: { $role }).
console-settings-test-no-role = Test sign-in worked for { $user }, but no role maps for that account.
console-save = Save

console-users-one-time = One-time password (shown once; the user must change it at first sign-in):
console-users-not-local = Built-in accounts sign in only when the mode is "Built-in accounts".
console-users-list = Accounts
console-users-name = Name
console-users-role = Role
console-users-status = Status
console-users-last-login = Last sign-in
console-users-disabled = disabled
console-users-reset = Reset password
console-users-delete = Delete
console-users-delete-confirm = Delete this account?
console-users-create = Create account
console-users-email = E-mail
console-users-initial-password = Initial password (empty = generate one)
console-users-initial-password-hint = At least { $min } characters; not a common password; not containing the user name.
console-users-created = Account created.
console-users-updated = Account updated.
console-users-deleted = Account deleted.
console-users-reset-done = Password reset.
console-bindings-title = Server assignments
console-bindings-lede = Assign a user to a server with a server role. A user sees only the servers assigned here; an auditor reads every server and an assignment can raise that on one server. A server admin manages that server only: never users, server settings, or creating and deleting servers.
console-users-empty = No built-in accounts yet. Create the first one below.
console-bindings-empty = No assignments: users with the user system role see no server.
console-bindings-subject = Subject
console-bindings-endpoint = Endpoint
console-bindings-add = Add binding
console-bindings-saved = Binding saved.
console-sessions-title = Live sessions
console-sessions-via = Signed in with
console-sessions-client = Client
console-sessions-last-seen = Last seen
console-sessions-current = this session
console-sessions-revoke = End session
console-via-anonymous = anonymous visitor
console-via-local = built-in account
console-via-oidc = OpenID Connect single sign-on
console-via-break-glass = break-glass administrator (HFS_ADMIN_PASSWORD)
console-sessions-revoked = Session ended.

console-account-title = Account
console-account-must-change = Choose a new password before continuing.
console-account-password = Change password
console-account-current = Current password
console-account-new = New password
console-account-confirm = Repeat the new password
console-account-change = Change password
console-account-changed = Password changed.
console-account-mismatch = The new passwords do not match.

console-password-too-short = The password must have at least { $min } characters.
console-password-too-long = The password is too long.
console-password-username = The password must not contain the user name.
console-password-repetitive = The password must not repeat one character.
console-password-common = This password is on the list of common passwords.
console-error-conflict = Someone changed this meanwhile. Reload and try again.
console-error-unavailable = The console store is unavailable: { $detail }

# Standalone pages (sign-in, break-glass, forced password change, access and
# sign-in messages, sign-out): crates/ui/templates/layouts/auth.html, the HTS
# console's sign-in, and the shared pieces in crates/ui-chrome (auth-*.html).
auth-hts-lede = Sign in with the terminology server's administrator account.
auth-password-show = Show password
auth-password-hide = Hide password
auth-caps-lock = Caps Lock is on.
auth-required-username = Enter your user name.
auth-required-password = Enter your password.
auth-signing-in = Signing in…
auth-signing-out = Signing out…
auth-saving = Saving…
auth-or = or
auth-idp-via = via { $host }
auth-session-expired = Your session has ended. Sign in again to continue.
auth-back-to-console = Back to the console
auth-signed-in-as = You are signed in as { $user } (role: { $role }).
auth-signout-title = Sign out?
auth-signout-text = You are signed in as { $user }. Signing out ends your session in this console.
auth-cancel = Cancel
auth-noaccess-hint = Ask an administrator to assign a role to your account, then sign in again.
auth-use-other-account = Sign in with another account
auth-login-failed-text = The sign-in could not be completed. Try again; if it keeps failing, contact your administrator.
auth-try-again = Try again
auth-sso-unavailable = Single sign-on is not available right now. Try again later, or use the administrator sign-in below.
auth-technical-details = Technical details
auth-current-wrong = The current password is wrong.
auth-password-same = Choose a password different from the current one.
auth-pw-title = Choose a new password
auth-pw-lede = Welcome, { $user }. Your account was set up with a one-time password — choose your own before you continue.
auth-pw-policy = Password requirements
auth-pw-rule-length = At least { $min } characters
auth-pw-rule-user = Does not contain your user name
auth-pw-rule-match = Both new passwords match
auth-pw-rule-common = Not a commonly used password (checked when you save)
auth-pw-submit = Save password and continue
auth-pw-later = Sign out and do this later
auth-account-identity = Signed in as
console-settings-register-title = Register these addresses in the identity provider's client:
console-settings-redirect-uri = Redirect URI
console-settings-post-logout-uri = Post-logout redirect URI
console-settings-pinned-explain = Set by the environment variable { $var }. Change it in the deployment (docker-compose / .env) and restart the server.

# Phase B step 5 (IdP admin + auth pages)
auth-continue-to = Sign in to continue to { $page }.
console-forbidden-direct = You do not have access to that page.

# Two-axis roles (phase 1): system role and per-server assignments.
console-notfound-title = Not found
console-notfound-text = There is no such page or server, or it is not available to your account.
console-users-system-role = System role
console-users-system-role-hint = User: only the servers you assign. Auditor: read-only on every server. System-admin: everything.
console-users-access = Servers
console-users-access-all = All servers (administer)
console-users-access-read-all = All servers (read-only)
console-users-access-none = No server
console-bindings-terminology = Terminology section
console-bindings-subject-hint = local:username for built-in accounts; oidc:issuer|subject for identity-provider users; pending:id for pre-provisioned users.

# OIDC user directory (phase 2): pre-provisioning and sources.
console-users-read-only = You can read this page; only a system-admin can change users and assignments.
console-users-source = Source
console-users-source-local = Built-in
console-users-source-oidc = Identity provider
console-users-status-pending = Pending
console-users-status-expired = Expired
console-users-expires = Linkable until { $date }
console-users-assign = Assign servers
console-oidc-role-idp = From the identity provider
console-oidc-create = Pre-provision an identity-provider user
console-oidc-create-desc = Grant a system role and server assignments before the person signs in. Their first sign-in links this entry when the identity provider confirms the same e-mail address as verified.
console-oidc-not-oidc = Pending users are linked only when the sign-in mode is OpenID Connect.
console-oidc-email-hint = The e-mail address of their identity-provider account; it must be verified there.
console-oidc-days = Valid for (days)
console-oidc-days-hint = An entry nobody signed in to by then can no longer be linked.
console-oidc-created = Pending user created. Assign servers to it below.
console-oidc-delete-confirm = Delete this user, their server assignments and sessions?
console-oidc-duplicate = A console user already has this e-mail address.
