# Console sign-in, users and roles (package P3, crates/ui/src/{login,account,
# console_settings,console_users}.rs). Locale: German (de). Same keys as
# en/console-auth.ftl (source locale); missing keys fall back to en.

console-product = FHIR-Server-Konsole
console-product-short = MedWeave
console-login-title = Anmelden
console-login-lede-oidc = Melden Sie sich mit dem Konto Ihrer Organisation an.
console-login-lede-local = Melden Sie sich mit Ihrem Konsolenkonto an.
console-login-lede-break-glass = Notfallzugang für Administratoren mit dem Notfallpasswort des Servers (HFS_ADMIN_PASSWORD).
console-login-with-idp = Mit Single Sign-on anmelden
console-login-break-glass = Administratoranmeldung (Notfall)
console-login-back-to-idp = Zurück zu Single Sign-on
console-login-signed-out = Sie haben sich abgemeldet.
console-login-no-oidc = Single Sign-on ist nicht verfügbar: { $reason }
console-login-failed-title = Anmeldung fehlgeschlagen
console-back = Zurück
console-sign-out = Abmelden
console-sign-out-idp = Beim Identitätsanbieter abmelden

console-forbidden-title = Nicht erlaubt
console-forbidden-text = Diese Seite erfordert die Rolle { $role }. Wenden Sie sich an einen Administrator, wenn Sie Zugriff benötigen.
console-noaccess-title = Kein Zugriff auf diese Konsole
console-noaccess-text = { $user } ist angemeldet, aber diesem Konto ist keine Konsolenrolle zugewiesen.
console-csrf-title = Anfrage abgelehnt
console-csrf-text = Die Anfrage stammt nicht von dieser Konsolenseite (oder die Seite ist veraltet). Laden Sie die Seite neu und versuchen Sie es erneut.

console-mode-none = Keine — die Konsole ist offen (Besucher erhalten die anonyme Rolle)
console-mode-oidc = OpenID Connect Single Sign-on — jede Seite erfordert eine Sitzung
console-mode-local = Integrierte Konten — jede Seite erfordert eine Sitzung

console-settings-auth-title = Konsolenanmeldung
console-settings-auth-lede = Wie sich Personen bei dieser Konsole anmelden und was sie tun dürfen.
console-settings-users-title = Benutzer und Rollen
console-settings-users-lede = Integrierte Konten, die ihnen zugewiesenen Server und aktive Sitzungen. Systemrollen: Benutzer (nur die unten zugewiesenen Server), Prüfer (alle Server nur lesend), Systemadministrator (alles, auch Benutzer und Servereinstellungen). Serverrollen: Betrachter (durchsuchen), Bearbeiter (+ Daten schreiben), Admin (+ Einstellungen dieses Servers).
console-settings-not-persistent = Dieser Server hat keine PostgreSQL-Datenbank: Einstellungen, Konten und Sitzungen werden bis zum Neustart im Arbeitsspeicher gehalten.
console-settings-no-break-glass = Kein Notfall-Administrator: HFS_ADMIN_PASSWORD ist nicht gesetzt oder der Notfallzugang ist aus. Eine fehlerhafte Konfiguration kann dann nur über die Umgebung repariert werden.
console-settings-mode = Anmeldemodus
console-settings-pinned = festgelegt durch
console-settings-anonymous-role = Rolle anonymer Besucher (Modus „Keine“)
console-settings-break-glass = Anmeldung des HFS_ADMIN_PASSWORD-Administrators erlauben (Notfall)
console-settings-oidc = OpenID-Connect-Client
console-settings-oidc-issuer = Aussteller-URL
console-settings-oidc-client-id = Client-ID
console-settings-oidc-scopes = Scopes
console-settings-oidc-role-claim = Rollen-Claim (Punktpfad, z. B. realm_access.roles oder groups)
console-settings-oidc-admin-values = Claim-Werte für Admin (kommagetrennt)
console-settings-oidc-editor-values = Claim-Werte für Bearbeiter
console-settings-oidc-viewer-values = Claim-Werte für Betrachter
console-settings-oidc-secret = Client-Secret (vertrauliche Clients)
console-settings-secret-set = gesetzt
console-settings-secret-unset = nicht gesetzt
console-settings-secret-no-keyring = Zum Speichern eines Secrets wird HFS_SECRET_KEYS benötigt.
console-settings-secret-clear = Gespeichertes Client-Secret entfernen
console-settings-oidc-default-role = Rolle, wenn kein Claim-Wert passt
console-settings-local = Konten und Sitzungen
console-settings-min-length = Minimale Passwortlänge
console-settings-lockout-failures = Fehlversuche bis zur Sperre
console-settings-lockout-minutes = Sperr- und Fehlerzeitfenster (Minuten)
console-settings-session-idle = Leerlaufdauer der Sitzung (Minuten)
console-settings-session-absolute = Maximale Sitzungsdauer (Stunden)
console-settings-allowed-origins = Zusätzliche bei Schreibvorgängen akzeptierte Origins (kommagetrennt)
console-settings-saved = Einstellungen gespeichert.
console-settings-test-title = Testanmeldung
console-settings-test-lede = Speichern Sie vor dem Wechsel zu OpenID Connect den Client und führen Sie damit eine Testanmeldung durch.
console-settings-test-passed = Eine Testanmeldung mit dem gespeicherten OpenID-Connect-Client war erfolgreich. Sie können den Modus wechseln.
console-settings-test-button = Testanmeldung
console-settings-test-ok = Testanmeldung für { $user } erfolgreich (Rolle: { $role }).
console-settings-test-no-role = Testanmeldung für { $user } funktionierte, aber diesem Konto ist keine Rolle zugeordnet.
console-save = Speichern

console-users-one-time = Einmalpasswort (wird nur einmal angezeigt; der Benutzer muss es bei der ersten Anmeldung ändern):
console-users-not-local = Integrierte Konten können sich nur im Modus „Integrierte Konten“ anmelden.
console-users-list = Konten
console-users-name = Name
console-users-role = Rolle
console-users-status = Status
console-users-last-login = Letzte Anmeldung
console-users-disabled = deaktiviert
console-users-reset = Passwort zurücksetzen
console-users-delete = Löschen
console-users-delete-confirm = Dieses Konto löschen?
console-users-create = Konto erstellen
console-users-email = E-Mail
console-users-initial-password = Anfangspasswort (leer = generieren)
console-users-initial-password-hint = Mindestens { $min } Zeichen; kein gängiges Passwort; darf den Benutzernamen nicht enthalten.
console-users-created = Konto erstellt.
console-users-updated = Konto aktualisiert.
console-users-deleted = Konto gelöscht.
console-users-reset-done = Passwort zurückgesetzt.
console-bindings-title = Serverzuweisungen
console-bindings-lede = Weisen Sie einen Benutzer mit einer Serverrolle einem Server zu. Ein Benutzer sieht nur die hier zugewiesenen Server; ein Prüfer liest alle Server, eine Zuweisung kann das auf einem Server erhöhen. Ein Server-Admin verwaltet nur diesen Server: nie Benutzer, Servereinstellungen oder das Anlegen und Löschen von Servern.
console-users-empty = Noch keine integrierten Konten. Legen Sie unten das erste an.
console-bindings-empty = Keine Zuweisungen: Konten mit der Systemrolle Benutzer sehen keinen Server.
console-bindings-subject = Subjekt
console-bindings-endpoint = Endpunkt
console-bindings-add = Zuordnung hinzufügen
console-bindings-saved = Zuordnung gespeichert.
console-sessions-title = Aktive Sitzungen
console-sessions-via = Angemeldet über
console-sessions-client = Client
console-sessions-last-seen = Zuletzt aktiv
console-sessions-current = diese Sitzung
console-sessions-revoke = Sitzung beenden
console-via-anonymous = anonymer Besucher
console-via-local = integriertes Konto
console-via-oidc = OpenID Connect Single Sign-on
console-via-break-glass = Notfall-Administrator (HFS_ADMIN_PASSWORD)
console-sessions-revoked = Sitzung beendet.

console-account-title = Konto
console-account-must-change = Wählen Sie ein neues Passwort, bevor Sie fortfahren.
console-account-password = Passwort ändern
console-account-current = Aktuelles Passwort
console-account-new = Neues Passwort
console-account-confirm = Neues Passwort wiederholen
console-account-change = Passwort ändern
console-account-changed = Passwort geändert.
console-account-mismatch = Die neuen Passwörter stimmen nicht überein.

console-password-too-short = Das Passwort muss mindestens { $min } Zeichen haben.
console-password-too-long = Das Passwort ist zu lang.
console-password-username = Das Passwort darf den Benutzernamen nicht enthalten.
console-password-repetitive = Das Passwort darf nicht nur aus einem wiederholten Zeichen bestehen.
console-password-common = Dieses Passwort steht auf der Liste gängiger Passwörter.
console-error-conflict = Jemand hat dies inzwischen geändert. Laden Sie neu und versuchen Sie es erneut.
console-error-unavailable = Der Konsolenspeicher ist nicht verfügbar: { $detail }

# Standalone pages (sign-in, break-glass, forced password change, access and
# sign-in messages, sign-out): crates/ui/templates/layouts/auth.html, the HTS
# console's sign-in, and the shared pieces in crates/ui-chrome (auth-*.html).
auth-hts-lede = Melden Sie sich mit dem Administratorkonto des Terminologieservers an.
auth-password-show = Passwort anzeigen
auth-password-hide = Passwort verbergen
auth-caps-lock = Die Feststelltaste ist aktiv.
auth-required-username = Geben Sie Ihren Benutzernamen ein.
auth-required-password = Geben Sie Ihr Passwort ein.
auth-signing-in = Anmeldung läuft…
auth-signing-out = Abmeldung läuft…
auth-saving = Wird gespeichert…
auth-or = oder
auth-idp-via = über { $host }
auth-session-expired = Ihre Sitzung ist abgelaufen. Melden Sie sich erneut an, um fortzufahren.
auth-back-to-console = Zurück zur Konsole
auth-signed-in-as = Sie sind als { $user } angemeldet (Rolle: { $role }).
auth-signout-title = Abmelden?
auth-signout-text = Sie sind als { $user } angemeldet. Beim Abmelden endet Ihre Sitzung in dieser Konsole.
auth-cancel = Abbrechen
auth-noaccess-hint = Bitten Sie einen Administrator, Ihrem Konto eine Rolle zuzuweisen, und melden Sie sich dann erneut an.
auth-use-other-account = Mit anderem Konto anmelden
auth-login-failed-text = Die Anmeldung konnte nicht abgeschlossen werden. Versuchen Sie es erneut; wenn es weiterhin fehlschlägt, wenden Sie sich an Ihren Administrator.
auth-try-again = Erneut versuchen
auth-sso-unavailable = Single Sign-on ist derzeit nicht verfügbar. Versuchen Sie es später erneut oder verwenden Sie unten die Administratoranmeldung.
auth-technical-details = Technische Details
auth-current-wrong = Das aktuelle Passwort ist falsch.
auth-password-same = Wählen Sie ein anderes Passwort als das aktuelle.
auth-pw-title = Neues Passwort wählen
auth-pw-lede = Willkommen, { $user }. Ihr Konto wurde mit einem Einmalpasswort eingerichtet — wählen Sie ein eigenes, bevor Sie fortfahren.
auth-pw-policy = Passwortanforderungen
auth-pw-rule-length = Mindestens { $min } Zeichen
auth-pw-rule-user = Enthält nicht Ihren Benutzernamen
auth-pw-rule-match = Beide neuen Passwörter stimmen überein
auth-pw-rule-common = Kein gängiges Passwort (wird beim Speichern geprüft)
auth-pw-submit = Passwort speichern und fortfahren
auth-pw-later = Abmelden und später erledigen
auth-account-identity = Angemeldet als
console-settings-register-title = Registrieren Sie diese Adressen im Client des Identitätsanbieters:
console-settings-redirect-uri = Weiterleitungs-URI
console-settings-post-logout-uri = Weiterleitungs-URI nach Abmeldung
console-settings-pinned-explain = Festgelegt durch die Umgebungsvariable { $var }. Ändern Sie sie in der Bereitstellung (docker-compose / .env) und starten Sie den Server neu.

# Phase B step 5 (IdP admin + auth pages)
auth-continue-to = Melden Sie sich an, um zu { $page } weiterzugehen.
console-forbidden-direct = Sie haben keinen Zugriff auf diese Seite.

# Zweiachsige Rollen (Phase 1): Systemrolle und Serverzuweisungen.
console-notfound-title = Nicht gefunden
console-notfound-text = Diese Seite oder dieser Server existiert nicht oder ist für Ihr Konto nicht verfügbar.
console-users-system-role = Systemrolle
console-users-system-role-hint = Benutzer: nur die zugewiesenen Server. Prüfer: alle Server nur lesend. Systemadministrator: alles.
console-users-access = Server
console-users-access-all = Alle Server (verwalten)
console-users-access-read-all = Alle Server (nur lesen)
console-users-access-none = Kein Server
console-bindings-terminology = Terminologie-Bereich
console-bindings-subject-hint = local:Benutzername für integrierte Konten; oidc:Aussteller|Subjekt für Benutzer des Identitätsanbieters; pending:ID für vorab angelegte Benutzer.

# OIDC user directory (phase 2): pre-provisioning and sources.
console-users-read-only = Sie können diese Seite lesen; nur ein System-Admin kann Benutzer und Zuweisungen ändern.
console-users-source = Quelle
console-users-source-local = Integriert
console-users-source-oidc = Identitätsanbieter
console-users-status-pending = Ausstehend
console-users-status-expired = Abgelaufen
console-users-expires = Verknüpfbar bis { $date }
console-users-assign = Server zuweisen
console-oidc-role-idp = Vom Identitätsanbieter
console-oidc-create = Benutzer des Identitätsanbieters vorab anlegen
console-oidc-create-desc = Systemrolle und Serverzuweisungen vergeben, bevor sich die Person anmeldet. Ihre erste Anmeldung verknüpft diesen Eintrag, wenn der Identitätsanbieter dieselbe E-Mail-Adresse als verifiziert bestätigt.
console-oidc-not-oidc = Ausstehende Benutzer werden nur verknüpft, wenn der Anmeldemodus OpenID Connect ist.
console-oidc-email-hint = Die E-Mail-Adresse ihres Kontos beim Identitätsanbieter; sie muss dort verifiziert sein.
console-oidc-days = Gültig für (Tage)
console-oidc-days-hint = Ein Eintrag, mit dem sich bis dahin niemand angemeldet hat, kann nicht mehr verknüpft werden.
console-oidc-created = Ausstehender Benutzer angelegt. Weisen Sie ihm unten Server zu.
console-oidc-delete-confirm = Diesen Benutzer, seine Serverzuweisungen und Sitzungen löschen?
console-oidc-duplicate = Ein Konsolenbenutzer hat diese E-Mail-Adresse bereits.
