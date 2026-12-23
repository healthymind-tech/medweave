# MedWeave — manager console catalog (package P5)
# Locale: German (de). Same keys as en/manager.ftl (source locale);
# missing keys fall back to English.

## Navigation

mgr-nav-section-manager = Manager
mgr-nav-section-data = Daten
mgr-nav-section-configure = Konfigurieren
mgr-nav-section-operate = Betrieb
mgr-nav-section-terminology = Terminologie
mgr-nav-section-idp = Autorisierungsserver
mgr-nav-section-server = Server
mgr-nav-section-settings = Einstellungen
mgr-nav-overview = Alle Endpunkte
mgr-nav-endpoint-home = Endpunkt-Startseite
mgr-nav-config = Allgemein
mgr-nav-security = Sicherheit
mgr-nav-validation = Validierung & IGs
mgr-nav-terminology = Terminologiedienst
mgr-nav-sync = Synchronisierung
mgr-nav-audit = Audit-Protokoll
mgr-nav-history = Konfigurationsverlauf
mgr-nav-about = Info
mgr-switch-endpoint = Endpunkt wechseln
mgr-all-endpoints = Alle Endpunkte
mgr-endpoint-count = { $count ->
    [one] { $count } Endpunkt
   *[other] { $count } Endpunkte
}
mgr-breadcrumb = Pfadnavigation
mgr-skip-to-content = Zum Inhalt springen
mgr-footer-brand = MedWeave
mgr-footer-based-on = Basiert auf Helios FHIR Server (MIT-Lizenz) von Helios Software
mgr-copied = In die Zwischenablage kopiert
mgr-back = Zurück
mgr-next = Weiter
mgr-back-overview = Zurück zu allen Endpunkten

## Overview

mgr-overview-title = FHIR-Endpunkte
mgr-overview-lede = Alle FHIR-Dienste dieses Servers, jeweils mit eigener Basis-URL, FHIR-Version, Sicherheit und Validierung.
mgr-action-new-endpoint = Neuer Endpunkt
mgr-action-open = Öffnen
mgr-action-browse-data = Daten durchsuchen
mgr-action-duplicate = Duplizieren
mgr-action-enable = Aktivieren
mgr-action-disable = Deaktivieren
mgr-action-delete = Endpunkt löschen
mgr-action-edit = Bearbeiten
mgr-action-view-all = Alle anzeigen
mgr-action-create = Endpunkt erstellen
mgr-more-actions = Weitere Aktionen für { $endpoint }
mgr-default-endpoint = Standard-Endpunkt (Stammpfad)
mgr-copy-base-url = Basis-URL kopieren
mgr-copy-of = { $name } (Kopie)
mgr-stat-resources = Ressourcen
mgr-stat-types = Typen
mgr-stat-rpm = Anfr./Min.
mgr-stat-last-write = Letzter Schreibvorgang
mgr-sparkline-label = Anfragen pro Minute in der letzten Stunde
mgr-filter-label = Endpunkte filtern
mgr-filter-search = Nach Name, Pfad oder Label suchen
mgr-filter-status = Status
mgr-filter-all = Alle
mgr-filter-apply = Anwenden
mgr-filter-clear = Filter zurücksetzen
mgr-showing = { $count ->
    [one] { $count } Endpunkt angezeigt
   *[other] { $count } Endpunkte angezeigt
}
mgr-empty-title = Noch keine Endpunkte
mgr-empty-text = Ein Endpunkt ist ein FHIR-Dienst mit eigener Basis-URL, FHIR-Version, Authentifizierung und Validierung, getrennt von den anderen gespeichert. Erstellen Sie einen für eine IG-Sandbox, einen Partner oder eine Staging-Kopie.
mgr-nomatch-title = Kein passender Endpunkt
mgr-nomatch-text = Versuchen Sie einen anderen Suchbegriff oder Statusfilter.
mgr-flash-created = Endpunkt { $endpoint } wurde erstellt.
mgr-flash-status = Endpunkt { $endpoint } wurde aktualisiert.
mgr-health-title = Serverzustand
mgr-health-database = Datenbank
mgr-health-terminology = Terminologie
mgr-health-instances = Instanzen
mgr-health-keyring = Geheimer Schlüsselbund
mgr-health-console = Konsolenanmeldung
mgr-health-ok = Fehlerfrei
mgr-health-degraded = Beeinträchtigt
mgr-health-down = Nicht erreichbar
mgr-health-unknown = Nicht gemeldet
mgr-health-keyring-set = Konfiguriert
mgr-health-keyring-unset = Nicht konfiguriert
mgr-console-none = Offen (ohne Anmeldung)
mgr-console-oidc = Single Sign-on (OIDC)
mgr-console-local = Integrierte Konten

## Badges

mgr-status-enabled = Aktiviert
mgr-status-disabled = Deaktiviert
mgr-status-provisioning = Wird bereitgestellt
mgr-status-deleted = Gelöscht
mgr-disabled-short = deaktiviert
mgr-auth-off = Auth aus
mgr-auth-write-protect = Schreibgeschützt
mgr-auth-full = SMART erforderlich
mgr-validation-off = Validierung aus
mgr-validation-log = Validierung: protokollieren
mgr-validation-enforce = Validierung: erzwingen
mgr-inherited-short = Server
mgr-env-managed = Über Konfigurationsdatei verwaltet
mgr-none = Keine

## Endpoint home

mgr-kpi-title = Kennzahlen
mgr-kpi-types = { $count ->
    [one] { $count } Ressourcentyp
   *[other] { $count } Ressourcentypen
}
mgr-kpi-pending = Wird gezählt…
mgr-kpi-export = Exportaufträge
mgr-kpi-import = Importaufträge
mgr-kpi-active = wartend oder laufend
mgr-kpi-dashboard = Ressourcen im Zeitverlauf
mgr-kpi-dashboard-sub = Dashboard öffnen
mgr-home-config = Konfiguration auf einen Blick
mgr-home-types = Häufigste Ressourcentypen
mgr-home-types-empty = Noch keine Ressourcen gespeichert.
mgr-home-activity = Letzte Aktivität
mgr-home-changes = Letzte Konfigurationsänderungen
mgr-server-default = Server-Standard
mgr-changed-fields = { $count ->
    [one] { $count } Feld geändert
   *[other] { $count } Felder geändert
}
mgr-change-create = Erstellt
mgr-change-update = Aktualisiert
mgr-change-status = Status geändert
mgr-outcome-ok = Erfolgreich
mgr-outcome-failed = Fehlgeschlagen

## Configuration forms

mgr-saved = Änderungen gespeichert. Sie gelten sofort für neue Anfragen.
mgr-save = Änderungen speichern
mgr-save-bar = Änderungen speichern
mgr-review-changes = Änderungen prüfen
mgr-diff-none = Noch keine Änderungen.
mgr-diff-field = Feld
mgr-diff-before = Vorher
mgr-diff-after = Nachher
mgr-form-errors = { $count ->
    [one] Bitte beheben Sie { $count } Problem unten.
   *[other] Bitte beheben Sie { $count } Probleme unten.
}
mgr-conflict = Jemand anderes hat diesen Endpunkt während Ihrer Bearbeitung geändert (jetzt Revision { $revision }). Laden Sie neu, um die Änderung zu sehen, oder überschreiben Sie sie mit Ihrer.
mgr-conflict-reload = Neu laden
mgr-conflict-overwrite = Mit meinen Änderungen überschreiben
mgr-locked-env = Dieser Endpunkt ist in HFS_ENDPOINTS_FILE deklariert und hier schreibgeschützt; ändern Sie die Datei und starten Sie neu.
mgr-locked-readonly = Die Endpunktkonfiguration ist in dieser Bereitstellung schreibgeschützt.
mgr-locked-role = Sie können diese Konfiguration ansehen; zum Ändern ist die Rolle Server-Administrator nötig.
mgr-inherit-label = Vom Server übernehmen
mgr-own-settings = Eigene Einstellungen
mgr-inherit-auth = Servereinstellung: { $mode }
mgr-inherit-validation = Servereinstellung: { $mode }
mgr-inherit-terminology = Servereinstellung: { $url }
mgr-inherit-cors = Servereinstellung: { $origins }
mgr-inherit-rate = Servereinstellung (anonym / authentifiziert pro Minute): { $limits }

mgr-sec-identity = Identität
mgr-sec-identity-desc = Wie dieser Endpunkt in der Konsole benannt ist.
mgr-sec-address = Adresse und FHIR-Version
mgr-sec-address-desc = Wo Clients diesen Endpunkt erreichen und welches FHIR-Release er spricht.
mgr-sec-console = Konsolenzugriff
mgr-sec-console-desc = Ob ein angemeldeter Konsolenbenutzer die Daten dieses Endpunkts über die Konsole lesen oder schreiben kann.
mgr-field-display-name = Anzeigename
mgr-field-name = Name
mgr-field-name-hint = Der Name kann nach dem Erstellen nicht mehr geändert werden.
mgr-field-name-rules = Kleinbuchstaben, Ziffern und Bindestriche; beginnt mit einem Buchstaben.
mgr-field-description = Beschreibung
mgr-field-labels = Labels
mgr-field-labels-hint = Ein Schlüssel=Wert pro Zeile, z. B. env=test. Wird zum Filtern verwendet.
mgr-field-path = Pfad
mgr-field-path-root = Stamm der FHIR-Basis-URL (der Standard-Endpunkt)
mgr-field-path-hint = Das URL-Segment nach der FHIR-Basis. Leer lassen, um den Namen zu verwenden.
mgr-field-path-same = wie Name
mgr-field-path-change-hint = Eine Pfadänderung ändert die Basis-URL: Alle Clients müssen angepasst werden.
mgr-field-fhir-version = FHIR-Version
mgr-field-fhir-version-hint = Nur Releases, mit denen dieser Server gebaut wurde, werden angeboten.
mgr-field-storage = Speicher
mgr-field-storage-tenant = Mandant
mgr-field-storage-hint = Nach dem Erstellen unveränderlich.
mgr-field-tenant = Speicher-Mandant
mgr-field-cors = CORS-Origins
mgr-field-rate-limit = Ratenlimits
mgr-field-terminology-server = Terminologieserver
mgr-field-console-access = Konsolenzugriff auf Daten
mgr-console-access-role-based = Nach Rolle
mgr-console-access-role-based-desc = Betrachter lesen; Bearbeiter und Administratoren schreiben auch.
mgr-console-access-read-only = Nur lesen
mgr-console-access-read-only-desc = Jede Konsolenrolle liest; niemand schreibt über die Konsole.
mgr-console-access-off = Aus
mgr-console-access-off-desc = Die Konsolensitzung gilt hier nicht als Berechtigungsnachweis; verwenden Sie ein Token.
mgr-field-legacy-header = X-Tenant-ID akzeptieren (alte Mandantenfähigkeit)
mgr-field-legacy-header-hint = Clients können auf dem Standard-Endpunkt einen ungebundenen Mandanten wählen. An einen benannten Endpunkt gebundene Mandanten werden immer abgelehnt.

mgr-sec-auth = FHIR-Authentifizierung (SMART on FHIR)
mgr-sec-auth-desc = Welche Anfragen an diesen Endpunkt ein OAuth-Token benötigen und welcher Identitätsanbieter es ausstellt.
mgr-field-auth-mode = Authentifizierungsmodus
mgr-auth-mode-off = Aus
mgr-auth-mode-off-desc = Kein Berechtigungsnachweis nötig; Tokens werden ignoriert.
mgr-auth-mode-write-protect = Schreibgeschützt
mgr-auth-mode-write-protect-desc = Jeder darf lesen; Schreibvorgänge benötigen ein Token.
mgr-auth-mode-full = SMART erforderlich
mgr-auth-mode-full-desc = Jede Anfrage außer Discovery und Metadaten benötigt ein Token.
mgr-field-issuer = Aussteller
mgr-field-issuer-hint = Exakter iss-Wert akzeptierter Tokens.
mgr-field-jwks = JWKS-URL
mgr-field-jwks-hint = Wo dieser Server die Signaturschlüssel abruft (kann eine interne Adresse sein).
mgr-field-audience = Audience
mgr-field-audience-hint = Erforderlicher aud-Wert. Geben Sie jedem Endpunkt einen eigenen, damit ein Token für einen von den anderen abgelehnt wird.
mgr-field-algorithms = Algorithmen
mgr-field-algorithms-hint = Kommagetrennt; leer bedeutet RS256, RS384, ES256, ES384.
mgr-field-clock-skew = Uhrabweichung (Sekunden)
mgr-field-jwks-max-age = JWKS-Cache-Dauer (Sekunden)
mgr-field-seconds-default-60 = Leer bedeutet 60.
mgr-field-seconds-default-300 = Leer bedeutet 300.
mgr-test-auth = Aussteller und JWKS testen
mgr-test-auth-unavailable = Der Verbindungstest ist mit der Endpunkt-Admin-API verfügbar.
mgr-field-scopes = Akzeptierte Scopes
mgr-scope-patient = patient/-Scopes
mgr-scope-user = user/-Scopes
mgr-scope-system = system/-Scopes
mgr-scope-v1 = SMART-v1-Scopes (.read, .write)
mgr-scope-v1-hint = v2-Scopes (.rs, .cruds) werden immer akzeptiert.
mgr-field-non-compartment = Patienten-Tokens und gemeinsame Referenztypen
mgr-non-compartment-allow = Lesbar (Medication, Practitioner, Organization…)
mgr-non-compartment-deny = Nicht erreichbar
mgr-sec-smart = SMART-Discovery-Dokument
mgr-smart-discover = Aus der OpenID-Konfiguration des Ausstellers füllen
mgr-smart-discover-hint = Leere Felder werden beim Aussteller ermittelt.
mgr-smart-authorize = Autorisierungsendpunkt
mgr-smart-token = Token-Endpunkt
mgr-smart-jwks = Öffentliche JWKS-URI
mgr-accept-admin = Administrator-Anmeldedaten akzeptieren
mgr-accept-admin-hint = Der Notfall-Administrator (HFS_ADMIN_PASSWORD) darf auf diesem Endpunkt handeln.
mgr-sec-cors = CORS
mgr-sec-cors-desc = Welche Browser-Apps anderer Origins diesen Endpunkt aufrufen dürfen.
mgr-cors-enabled = CORS-Anfragen beantworten
mgr-cors-origins = Erlaubte Origins
mgr-cors-origins-hint = Ein Origin pro Zeile (https://app.example.org) oder * für alle.
mgr-cors-credentials = Anmeldedaten erlauben (nie mit *)
mgr-cors-headers = Zusätzliche Request-Header
mgr-cors-headers-hint = Kommagetrennt, ergänzt die Standardliste.
mgr-sec-rate = Ratenlimits
mgr-sec-rate-desc = Anfragen pro Minute pro Client, pro Serverinstanz.
mgr-rate-anonymous = Anonym pro Minute
mgr-rate-authenticated = Authentifiziert pro Minute
mgr-rate-burst = Burst (Sekunden an Budget)
mgr-rate-zero-unlimited = 0 bedeutet unbegrenzt.
mgr-rate-burst-hint = 0 bedeutet Server-Standard (10).

mgr-sec-validation = Schreibvalidierung
mgr-sec-validation-desc = Ob in diesen Endpunkt geschriebene Ressourcen gegen ihre Profile geprüft werden.
mgr-field-validation-mode = Validierungsmodus
mgr-validation-mode-off = Aus
mgr-validation-mode-off-desc = Schreibvorgänge werden nicht validiert ($validate funktioniert weiterhin).
mgr-validation-mode-log = Protokollieren
mgr-validation-mode-log-desc = Validiert; Probleme werden protokolliert und Schreibvorgänge akzeptiert.
mgr-validation-mode-enforce = Erzwingen
mgr-validation-mode-enforce-desc = Ein Schreibvorgang mit Fehlern wird abgelehnt (422).
mgr-field-terminology-check = Terminologieprüfung
mgr-field-terminology-check-hint = Wie Code-Bindungen bei der Validierung geprüft werden.
mgr-term-check-off = Aus
mgr-term-check-embedded = Nur eingebettete Value Sets
mgr-term-check-remote = Eingebettet, dann Terminologieserver
mgr-term-check-remote-only = Nur Terminologieserver
mgr-stored-profiles = In diesem Endpunkt gespeicherte Profile verwenden
mgr-stored-profiles-hint = StructureDefinitions aus installierten IG-Paketen und Uploads.
mgr-required-profiles = Erforderliche Profile
mgr-required-profiles-hint = Ein „ResourceType canonical-url“ pro Zeile; jeder Schreibvorgang dieses Typs muss konform sein.
mgr-sec-igs = Implementation-Guide-Pakete
mgr-sec-igs-desc = IG-Pakete werden in den eigenen Speicher dieses Endpunkts installiert; andere Endpunkte sind nicht betroffen.
mgr-igs-manage = IG-Pakete verwalten
mgr-igs-validate = Ressource validieren

mgr-sec-terminology = Terminologieserver
mgr-sec-terminology-desc = Der Server für $expand, :in-Suchen, Remote-Validierung und IG-Terminologieimporte.
mgr-term-server = Server-URL
mgr-term-server-hint = Adresse, die dieser Server aufruft (kann intern sein).
mgr-term-public = Konsolen-URL
mgr-term-public-hint = Adresse, die ein Browser öffnen kann, für Links.
mgr-term-timeout = Zeitlimit (Sekunden)
mgr-term-timeout-hint = Leer bedeutet Server-Standard.
mgr-term-token = Zugriffstoken
mgr-term-token-hint = Wird bei Terminologieimporten gesendet.
mgr-sec-hts = Terminologiebereich
mgr-sec-hts-desc = Durchsuchen Sie Codesysteme, Value Sets und Konzeptzuordnungen des Terminologiedienstes in dieser Konsole.
mgr-open-hts = Terminologie öffnen

mgr-secret-set = Gesetzt
mgr-secret-unset = Nicht gesetzt
mgr-secret-replace = Ersetzen durch
mgr-secret-enter = Wert
mgr-secret-hint = Nur schreibbar: Der gespeicherte Wert wird nie angezeigt. Leer lassen, um ihn zu behalten.
mgr-secret-clear = Gespeicherten Wert löschen

mgr-danger-title = Gefahrenbereich
mgr-danger-desc = Diese Aktionen betreffen alle Clients dieses Endpunkts.
mgr-danger-disable-desc = Anfragen werden mit 503 beantwortet, bis er wieder aktiviert wird. Daten und Konfiguration bleiben erhalten.
mgr-danger-enable-desc = Der Endpunkt beantwortet wieder Anfragen.
mgr-danger-delete-desc = Der Endpunkt wird nicht mehr geroutet, Name und Pfad werden frei. Sie entscheiden, ob seine gespeicherten Daten mitgelöscht oder behalten werden.
mgr-danger-type-name = Geben Sie zur Bestätigung { $endpoint } ein
mgr-danger-confirm-mismatch = Der Name stimmt nicht überein.
mgr-confirm-disable = Endpunkt { $endpoint } deaktivieren? Seine Clients erhalten 503, bis er wieder aktiviert wird.

mgr-warn-no-audience = Authentifizierung ist aktiv, aber keine Audience gesetzt: Ein Token, das für einen anderen Endpunkt desselben Identitätsanbieters ausgestellt wurde, würde akzeptiert.
mgr-warn-shared-audience = Ein anderer Endpunkt verwendet denselben Aussteller und dieselbe Audience: Tokens sind zwischen ihnen austauschbar.
mgr-warn-http-jwks = Die JWKS-URL verwendet unverschlüsseltes http; verwenden Sie https, sofern es keine interne Adresse ist.
mgr-info-admin-credential = Die Administrator-Anmeldedaten werden hier akzeptiert (üblich für Notfallzugriff).
mgr-info-enforce = Validierung wird erzwungen: Schreibvorgänge mit Fehlern werden abgelehnt.
mgr-info-cors-any = CORS erlaubt jeden Origin.

## Sync, audit, history

mgr-sync-jobs = Sync-Aufträge für diesen Endpunkt
mgr-sync-new = Neuer Sync-Auftrag
mgr-sync-all = Alle Sync-Aufträge
mgr-sync-none = Kein Sync-Auftrag liest aus diesem Endpunkt oder schreibt in ihn.
mgr-sync-empty-title = Noch keine Sync-Aufträge
mgr-sync-empty-text = Sync-Aufträge kopieren Ressourcen in eine Richtung zwischen Endpunkten oder von und zu externen FHIR-Servern, einmalig oder fortlaufend.
mgr-sync-unavailable-title = Synchronisierung nicht verfügbar
mgr-sync-unavailable = Sync-Aufträge sind auf diesem Server noch nicht aktiviert.
mgr-sync-col-job = Auftrag
mgr-sync-col-direction = Quelle → Ziel
mgr-sync-col-trigger = Auslöser
mgr-sync-col-last-run = Letzter Lauf
mgr-sync-col-progress = Fortschritt
mgr-sync-written = { $count } geschrieben
mgr-trigger-manual = Manuell
mgr-trigger-interval = Intervall
mgr-trigger-continuous = Fortlaufend
mgr-trigger-subscription = Bei Benachrichtigung
mgr-run-queued = Wartend
mgr-run-running = Läuft
mgr-run-succeeded = Erfolgreich
mgr-run-failed = Fehlgeschlagen
mgr-run-cancelled = Abgebrochen

mgr-audit-latest = Letzte { $count } Ereignisse
mgr-audit-search = AuditEvents durchsuchen
mgr-audit-empty = Noch keine Audit-Ereignisse
mgr-audit-empty-text = Lese- und Schreibzugriffe auf diesen Endpunkt werden hier erfasst, wenn das Auditing aktiviert ist.
mgr-audit-unavailable = Audit-Ereignisse konnten nicht gelesen werden.
mgr-audit-col-time = Zeit
mgr-audit-col-event = Ereignis
mgr-audit-col-entity = Ressource
mgr-audit-col-agent = Wer
mgr-audit-col-outcome = Ergebnis
mgr-load-more = Mehr laden

mgr-history-empty = Keine Konfigurationsänderungen erfasst
mgr-history-empty-text = Jede Änderung an der Konfiguration dieses Endpunkts wird hier mit ihrem Urheber aufbewahrt.

## New endpoint and duplicate

mgr-new-title = Neuer Endpunkt
mgr-new-lede = Erstellen Sie einen FHIR-Dienst mit eigener Basis-URL, eigenen Daten, eigener Sicherheit und Validierung.
mgr-new-step-basics = Grundlagen
mgr-new-step-basics-desc = Benennen Sie den Endpunkt und wählen Sie Adresse und FHIR-Version.
mgr-new-step-data = Daten
mgr-new-step-data-desc = Leer beginnen, einen vorhandenen Mandanten übernehmen oder einen anderen Endpunkt kopieren.
mgr-new-step-security = Sicherheit
mgr-new-step-security-desc = Wer diesen Endpunkt aufrufen darf.
mgr-new-step-validation = Validierung
mgr-new-step-validation-desc = Wie Schreibvorgänge geprüft werden und welcher Terminologieserver verwendet wird.
mgr-new-step-review = Prüfen
mgr-new-step-review-desc = Prüfen Sie, was erstellt wird, bevor Sie es erstellen.
mgr-new-display-hint = Wird in der Konsole angezeigt, z. B. „TW Core sandbox“.
mgr-check-empty = Geben Sie einen Namen ein.
mgr-check-default = „default“ ist für den Standard-Endpunkt reserviert.
mgr-check-taken = Bereits von Endpunkt { $endpoint } verwendet.
mgr-check-available = Verfügbar:
mgr-data-empty = Leer
mgr-data-empty-desc = Ein neuer, leerer Speicher-Mandant, benannt nach dem Endpunkt.
mgr-data-adopt = Vorhandenen Mandanten übernehmen
mgr-data-adopt-desc = Daten bereitstellen, die bereits unter einem von keinem Endpunkt genutzten Mandanten gespeichert sind.
mgr-data-adopt-tenant = Zu übernehmender Mandant
mgr-data-adopt-none = Jeder Mandant ist bereits an einen Endpunkt gebunden.
mgr-data-duplicate = Anderen Endpunkt kopieren
mgr-data-duplicate-desc = Seine Konfiguration, optional seine Daten und IG-Pakete.
mgr-data-duplicate-from = Kopieren von
mgr-data-duplicate-what = Zu kopierende Daten
mgr-dup-data-none = Nur Konfiguration
mgr-dup-data-current = Aktuelle Ressourcen
mgr-dup-data-history = Aktuelle Ressourcen und ihr Verlauf
mgr-dup-packages = IG-Pakete kopieren
mgr-dup-auth = Authentifizierungseinstellungen kopieren
mgr-dup-auth-hint = Ändern Sie danach die Audience, damit Tokens nicht austauschbar sind.
mgr-dup-keep-in-sync = Mit der Quelle synchron halten
mgr-dup-keep-in-sync-hint = Erstellt einen fortlaufenden Sync-Auftrag in eine Richtung.
mgr-duplicate-unavailable = Das Kopieren von Endpunkten erfordert das Sync-Paket, das auf diesem Server nicht aktiviert ist. Erstellen Sie stattdessen einen leeren Endpunkt.
mgr-dup-target = Neuer Endpunkt
mgr-dup-target-desc = Die Kopie erhält eigenen Namen, Pfad und Speicher-Mandanten.
mgr-dup-data = Was kopiert wird
mgr-dup-data-desc = Das Kopieren von Daten läuft als Auftrag; die Kopie bleibt bis zum Abschluss im Status „Wird bereitgestellt“.
mgr-isolation-note = Endpunkte teilen sich eine Datenbank und sind nach Mandant getrennt. Für Daten, die isoliert sein müssen (PHI vs. öffentliche Sandbox), verwenden Sie eine separate Bereitstellung.
mgr-own-auth-desc = Wählen Sie einen Modus und einen Identitätsanbieter für diesen Endpunkt.
mgr-own-validation-desc = Wählen Sie einen Validierungsmodus für diesen Endpunkt.
mgr-own-terminology-desc = Einen anderen Terminologieserver verwenden.
mgr-new-igs-later = IG-Pakete werden nach dem Erstellen über die Validierungsseite des Endpunkts installiert.
mgr-new-preview = Vorschau
mgr-new-preview-json = Endpunktdefinition
mgr-new-preview-duplicate = Die Konfiguration der Quelle wird kopiert; die Kopie wird bei Ihrer Bestätigung erstellt.

## Errors

mgr-error-endpoint-title = Endpunkt nicht gefunden
mgr-error-endpoint-text = Es gibt keinen Endpunkt mit diesem Namen. Er wurde möglicherweise gelöscht oder umbenannt.
mgr-error-forbidden-title = Nicht erlaubt
mgr-error-forbidden-text = Ihre Rolle erlaubt diese Aktion nicht. Wenden Sie sich an einen Administrator.
mgr-error-unavailable-title = Konfigurationsspeicher nicht verfügbar
mgr-error-unavailable-text = Die Endpunktkonfiguration konnte nicht gelesen oder geschrieben werden. Versuchen Sie es gleich noch einmal.
mgr-error-details = Technische Details

## About

mgr-about-version = Version
mgr-about-default-fhir = Standard-FHIR-Version
mgr-about-endpoints = Endpunkte
mgr-about-attribution = Namensnennung
mgr-about-attribution-text = MedWeave basiert auf Helios FHIR Server von Helios Software (MIT). MedWeave wird von HealthyMind Tech entwickelt; der ursprüngliche Helios-Urheberrechtshinweis und der Text der MIT-Lizenz sind in der mitgelieferten LICENSE.md enthalten.
mgr-about-licenses = Open-Source-Komponenten
mgr-about-component = Komponente
mgr-about-license = Lizenz
mgr-updated-at = Zuletzt geändert { $at }
mgr-nav-settings-auth = Konsolenanmeldung
mgr-nav-settings-users = Benutzer & Rollen
mgr-nav-account = Mein Konto

## Persistent shell (in-place navigation, shell.js)
shell-nav-error = Diese Seite konnte nicht geladen werden.
shell-nav-retry = Erneut versuchen
shell-nav-offline = Der Server war nicht erreichbar. Prüfen Sie Ihre Verbindung und versuchen Sie es erneut.

## Verify panels (configure-then-verify): the panel chrome. Step messages
## (`verify-{code}`) live in verify.ftl.
verify-run = Konfiguration prüfen
verify-run-terminology = Terminologieserver prüfen
verify-run-peer = Verbindung testen
verify-running = Wird geprüft… dabei wird der Server kontaktiert, was einige Sekunden dauern kann.
verify-intro-auth = Führt eine vollständige Prüfung des Autorisierungsservers durch: Adresse, ausgehende Regeln, Verbindung, Discovery-Dokument, Aussteller, Signaturschlüssel, SMART-Funktionen und Audience.
verify-intro-terminology = Prüft den Terminologieserver: Adresse, ausgehende Regeln, Verbindung, CapabilityStatement, eine LOINC-Abfrage, eine Value-Set-Expansion und Antwortzeit.
verify-intro-peer = Prüft den anderen Server: Adresse, ausgehende Regeln, Verbindung, FHIR-Version, Anmeldedaten, Ressourcenanzahlen und inkrementelle Unterstützung.
verify-token-toggle = Auch mit einem Token testen
verify-token-label = Zugriffstoken (JWT)
verify-token-hint = Fügen Sie ein vom Autorisierungsserver ausgestelltes Token ein. Es wird genau so geprüft, wie dieser Endpunkt es prüfen würde, und nie gespeichert oder protokolliert.
verify-status-pass = Bestanden
verify-status-warn = Warnung
verify-status-fail = Fehlgeschlagen
verify-status-skipped = Übersprungen
verify-summary-fail = { $count ->
    [one] 1 Problem gefunden. Beheben Sie es und prüfen Sie erneut.
   *[other] { $count } Probleme gefunden. Beheben Sie das erste; die anderen können Folgefehler sein.
}
verify-summary-ok-endpoint-auth = Alle Prüfungen bestanden — Tokens dieses Ausstellers werden akzeptiert.
verify-summary-ok-terminology = Alle Prüfungen bestanden — dieser Terminologieserver antwortet wie erwartet.
verify-summary-ok-sync-source = Alle Prüfungen bestanden — der Quellserver kann gelesen werden.
verify-summary-ok-sync-target = Alle Prüfungen bestanden — in den Zielserver kann geschrieben werden.
verify-summary-warn-endpoint-auth = { $count ->
    [one] Mit 1 Warnung bestanden — Tokens werden akzeptiert, lesen Sie aber die Warnung.
   *[other] Mit { $count } Warnungen bestanden — Tokens werden akzeptiert, lesen Sie aber die Warnungen.
}
verify-summary-warn-terminology = { $count ->
    [one] Mit 1 Warnung bestanden.
   *[other] Mit { $count } Warnungen bestanden.
}
verify-summary-warn-sync-source = { $count ->
    [one] Mit 1 Warnung bestanden.
   *[other] Mit { $count } Warnungen bestanden.
}
verify-summary-warn-sync-target = { $count ->
    [one] Mit 1 Warnung bestanden.
   *[other] Mit { $count } Warnungen bestanden.
}
verify-checked-at = Geprüft um { $time }
verify-stale = Einstellungen seit dieser Prüfung geändert — erneut prüfen
verify-how-to-fix = So beheben Sie es:
verify-contacted = Kontaktiert
verify-go-to-field = Zum Feld
verify-use-value = { $value } verwenden
verify-elapsed = { $ms } ms
verify-unavailable = Die Prüfung ist auf diesem Server nicht verfügbar.
verify-failed-to-run = Die Prüfung konnte nicht ausgeführt werden: { $reason }

## Security section (UX-11, UX-23)
mgr-effective-title = Während der Übernahme verwendet dieser Endpunkt die Einstellungen des Servers:
mgr-effective-unset = nicht gesetzt
mgr-effective-from-discovery = aus dem Discovery-Dokument des Ausstellers
mgr-effective-customise = Schalten Sie „Vom Server übernehmen“ aus, um sie für diesen Endpunkt anzupassen; „Konfiguration prüfen“ prüft bis dahin diese Werte.
mgr-field-audience-recommended = Audience (empfohlen)
mgr-field-audience-hint-recommended = Der aud-Wert, den ein Token tragen muss. Geben Sie jedem Endpunkt einen eigenen, damit ein Token für einen von den anderen abgelehnt wird.
mgr-field-jwks-hint-optional = Leer lassen, um die vom Aussteller veröffentlichte zu verwenden. Nur setzen, wenn dieser Server die Schlüssel von einer anderen (z. B. internen) Adresse abrufen muss.
mgr-sec-advanced = Erweitert

## Field errors in the request's language (UX-21)
mgr-err-required-auth = Erforderlich, solange Tokens geprüft werden.
mgr-err-url = Geben Sie eine absolute http://- oder https://-Adresse ein.
mgr-err-url-credentials = Entfernen Sie Benutzername und Passwort aus der Adresse.
mgr-err-scopes = Erlauben Sie mindestens eine Scope-Art (patient, user oder system).
mgr-err-display-name = Verwenden Sie 1 bis 120 Zeichen.
mgr-err-required = Erforderlich.
mgr-err-algorithm = { $alg } ist kein unterstützter Signaturalgorithmus.
mgr-errors-fix-in-step = In Schritt { $step } beheben
mgr-errors-go = Zum Feld

## Endpoint status outcomes (UX-14)
mgr-flash-deleted = Endpunkt { $endpoint } wurde gelöscht. Seine URL antwortet jetzt mit 404; seine gespeicherten FHIR-Daten wurden im Mandanten { $tenant } behalten (unter „Verbliebene Daten“ aufgeführt, bis Sie sie bereinigen).
mgr-flash-disabled = Endpunkt { $endpoint } wurde deaktiviert: Seine URL antwortet mit 503, bis Sie ihn wieder aktivieren.
mgr-flash-enabled = Endpunkt { $endpoint } wurde aktiviert und beantwortet wieder Anfragen.
verify-block-title = Diese Konfiguration besteht die Prüfung nicht:
verify-block-consequence = So gespeichert würde jede Anfrage mit Token abgelehnt. Korrigieren Sie die Einstellung oder speichern Sie trotzdem, wenn Sie wissen, dass der Autorisierungsserver von hier aus noch nicht erreichbar ist.
verify-block-details = Alle Prüfungen anzeigen
verify-block-save-anyway = Trotzdem speichern
verify-block-create-anyway = Trotzdem erstellen
verify-block-anyway-hint = Wird wie jede Änderung im Konfigurationsverlauf erfasst.
mgr-copy = Kopieren
mgr-review-edit = Bearbeiten

# Console redesign: sidebar blocks and route tabs (REDESIGN.md §5)
mgr-nav-section-endpoint = Endpunkt
mgr-nav-home = Übersicht
mgr-nav-ep-home = Start
mgr-nav-group-data-tools = Datenwerkzeuge
mgr-nav-group-sql = SQL on FHIR
mgr-nav-group-conformance = Konformität
mgr-nav-group-activity = Aktivität
mgr-nav-group-settings = Einstellungen
mgr-nav-group-console = Konsoleneinstellungen

# Endpoint delete dialog and leftover data (lifecycle.rs)
mgr-delete-title = Endpunkt { $endpoint } löschen
mgr-delete-holds-title = Daten im Mandanten { $tenant }
mgr-delete-holds-unknown = Ressourcenanzahlen sind auf diesem Server nicht verfügbar.
mgr-delete-holds-none = Mandant { $tenant } enthält keine Ressourcen.
mgr-delete-holds-total = { $count } Ressourcen in { $types } Ressourcentypen
mgr-delete-more-types = { $count } weitere Typen
mgr-delete-choice-legend = Was passiert mit den Daten?
mgr-delete-choice-purge = Endpunkt und Daten löschen
mgr-delete-choice-purge-hint = Entfernt die { $count } Ressourcen des Mandanten { $tenant } endgültig (samt Verlauf und Suchindex). Dies kann nicht rückgängig gemacht werden.
mgr-delete-choice-purge-hint-empty = Entfernt auch den (leeren) Mandanten { $tenant } und seine Registrierung.
mgr-delete-choice-purge-hint-unknown = Entfernt alles im Mandanten { $tenant } Gespeicherte endgültig. Dies kann nicht rückgängig gemacht werden.
mgr-delete-choice-keep = Endpunkt löschen, Daten behalten
mgr-delete-choice-keep-hint = Die Daten bleiben im Mandanten { $tenant } für ein späteres erneutes Anbinden. Sie werden in der Übersicht unter „Verbliebene Daten“ aufgeführt und können dort später bereinigt werden.
mgr-delete-purge-shared = Nicht verfügbar: Der Mandant wird auch von Endpunkt { $endpoints } verwendet. Seine Daten können nur behalten werden.
mgr-delete-purge-unsupported = Nicht verfügbar: Dieser Server kann Mandantendaten nicht bereinigen.
mgr-delete-choose = Wählen Sie, was mit den Daten geschieht.
mgr-delete-failed = Der Endpunkt konnte nicht gelöscht werden: { $detail }
mgr-delete-conflict = Jemand hat diesen Endpunkt inzwischen geändert (jetzt Revision { $revision }). Prüfen und bestätigen Sie erneut.
mgr-delete-submit = Endpunkt löschen
mgr-delete-busy = Wird gelöscht…
mgr-flash-deleted-purged = Endpunkt { $endpoint } wurde samt Daten gelöscht: { $count } Ressourcen aus Mandant { $tenant } entfernt.
mgr-leftover-title = Verbliebene Daten
mgr-leftover-lede = Gelöschte Endpunkte, deren Daten behalten wurden. Bereinigen Sie sie, wenn sie nicht mehr benötigt werden, oder verwenden Sie den Namen erneut, um sie wieder anzubinden.
mgr-leftover-row = Mandant { $tenant } enthält noch { $count } Ressourcen des gelöschten Endpunkts { $endpoint }.
mgr-leftover-purge = Bereinigen
mgr-leftover-busy = Wird bereinigt…
mgr-leftover-confirm = Die { $count } verbliebenen Ressourcen im Mandanten { $tenant } endgültig löschen? Dies kann nicht rückgängig gemacht werden.
mgr-flash-leftover-purged = Verbliebene Daten des Mandanten { $endpoint } bereinigt: { $count } Ressourcen entfernt.
mgr-leftover-purge-failed = Die verbliebenen Daten des Mandanten { $tenant } konnten nicht bereinigt werden. Möglicherweise werden sie wieder von einem Endpunkt verwendet.
mgr-dup-leftover = Mandant { $tenant } enthält noch { $count } Ressourcen des gelöschten Endpunkts { $endpoint }. Bereinigen Sie diese verbliebenen Daten und fahren Sie fort, oder wählen Sie einen anderen Namen.
mgr-dup-unbound-data = Mandant { $tenant } enthält bereits { $count } Ressourcen, die zu keinem Endpunkt gehören. Wählen Sie einen anderen Namen.
mgr-dup-tenant-holds-short = Mandant { $tenant } enthält noch { $count } Ressourcen.
mgr-dup-tenant-in-use = Mandant { $tenant } wird von Endpunkt { $endpoint } verwendet. Wählen Sie einen anderen Namen.
mgr-dup-purge-continue = Verbliebene Daten bereinigen und fortfahren
mgr-dup-use-name = { $name } verwenden
mgr-dup-other-name = Oder geben Sie unten einen anderen Namen ein; der Mandant des neuen Endpunkts ist sein Name.
mgr-delete-sync-jobs = { $count ->
    [one] 1 Sync-Auftrag, der diesen Endpunkt verwendet, wird entfernt: { $jobs }
   *[other] { $count } Sync-Aufträge, die diesen Endpunkt verwenden, werden entfernt: { $jobs }
}
mgr-dup-title = { $endpoint } duplizieren

## Phase B admin pages (notices, endpoint home, settings)
mgr-warn-auth-off = Die Authentifizierung ist aus: Jeder, der diese URL erreicht, kann lesen und schreiben.
mgr-warn-shared-audience-named = { $endpoint } nutzt denselben Aussteller und dieselbe Audience: Ein für den einen ausgestelltes Token gilt auch beim anderen.
mgr-fix-audience = Eigene Audience festlegen
mgr-fix-auth = Authentifizierung einschalten
mgr-fix-in-security = Sicherheit öffnen
mgr-verify-auth-off = Die Authentifizierung ist aus: Es gibt keinen Autorisierungsserver, Aussteller oder Schlüssel zu prüfen.
mgr-audit-action-c = Anlegen
mgr-audit-action-r = Lesen
mgr-audit-action-u = Ändern
mgr-audit-action-d = Löschen
mgr-audit-action-e = Ausführen
mgr-audit-kind-rest = REST-Vorgang
mgr-audit-kind-read = Lesen
mgr-audit-kind-vread = Version lesen
mgr-audit-kind-update = Ändern
mgr-audit-kind-patch = Patch
mgr-audit-kind-delete = Löschen
mgr-audit-kind-create = Anlegen
mgr-audit-kind-search = Suche
mgr-audit-kind-history = Verlauf
mgr-audit-kind-capabilities = Fähigkeiten
mgr-audit-kind-transaction = Transaktion
mgr-audit-kind-batch = Batch
mgr-audit-kind-operation = Operation
mgr-audit-kind-role-binding-set = Rollenzuweisung gesetzt
mgr-audit-kind-role-binding-removed = Rollenzuweisung entfernt
mgr-audit-kind-user-created = Konsolenbenutzer angelegt
mgr-audit-kind-user-updated = Konsolenbenutzer geändert
mgr-audit-kind-user-deleted = Konsolenbenutzer gelöscht
mgr-audit-kind-user-password-reset = Passwort des Konsolenbenutzers zurückgesetzt
mgr-audit-show-console = Konsolen-Verkehr zeigen
mgr-audit-hide-console = Konsolen-Verkehr ausblenden
mgr-audit-failed-only = Nur fehlgeschlagene
mgr-audit-all = Alle
mgr-home-chart = Ressourcen im Zeitverlauf
mgr-home-sync-sub = Jobs mit diesem Endpunkt
mgr-history-no-fields = Keine Feldänderungen erfasst.
mgr-col-change = Änderung
mgr-card-sync = Sync: { $state }
mgr-dup-data-none-desc = Kopiert nur die Einstellungen; die Kopie startet leer.
mgr-dup-data-current-desc = Kopiert jede Ressource im aktuellen Stand (neueste Versionen).
mgr-dup-data-history-desc = Kopiert jede Ressource mit allen Versionen; dauert am längsten.
mgr-dup-also = Außerdem kopieren
mgr-new-url-preview = URL des Endpunkts
mgr-role-none = Keine
mgr-role-viewer = Betrachter
mgr-role-editor = Bearbeiter
mgr-role-admin = Administrator
mgr-cs-mode-none = Ohne Anmeldung
mgr-cs-mode-none-desc = Die Konsole ist offen; Besucher erhalten die anonyme Rolle.
mgr-cs-mode-oidc = OpenID Connect
mgr-cs-mode-oidc-desc = Single Sign-on über Ihren Identitätsanbieter; jede Seite braucht eine Sitzung.
mgr-cs-mode-local = Integrierte Konten
mgr-cs-mode-local-desc = Hier verwaltete Konten; jede Seite braucht eine Sitzung.
mgr-cs-role-claim = Rollen-Claim
mgr-cs-role-claim-hint = Pfad mit Punkten, z. B. realm_access.roles oder groups.
mgr-cs-admin-values = Admin-Werte
mgr-cs-editor-values = Bearbeiter-Werte
mgr-cs-viewer-values = Betrachter-Werte
mgr-cs-values-hint = Claim-Werte, durch Kommas getrennt.
mgr-cs-anonymous-role = Rolle anonymer Besucher
mgr-cs-anonymous-role-hint = Gilt nur bei „Ohne Anmeldung“.
mgr-cs-secret = Client-Geheimnis
mgr-cs-secret-hint = Nur für vertrauliche Clients.
mgr-cs-origins = Weitere Schreib-Origins
mgr-cs-origins-hint = Durch Kommas getrennte Origins, die neben diesem Server Schreibzugriffe senden dürfen.
mgr-cs-mode-desc = Wer die Konsole öffnen darf und wie die Anmeldung erfolgt.
mgr-cs-oidc-desc = Der Client, den diese Konsole bei Ihrem Identitätsanbieter nutzt.
mgr-cs-local-desc = Passwortregeln, Sperre und Sitzungsdauer.
mgr-cs-oidc-show = OpenID-Connect-Client anzeigen
mgr-cs-users-desc = Integrierte Konten. Rolle oder Status über das Zeilenmenü bearbeiten.
mgr-cs-create-desc = Ein neues Konto erhält ein Einmalpasswort, sofern Sie keines festlegen.
mgr-cs-bindings-desc = Rollen je Endpunkt ersetzen dort die Kontorolle.
mgr-cs-sessions-desc = Angemeldete Browser. Widerrufen meldet einen ab.
mgr-cs-filter-sessions = Sitzungen filtern
mgr-cs-filter-users = Konten filtern
mgr-cs-edit = Bearbeiten
mgr-cs-status-active = Aktiv
mgr-cs-status-disabled = Deaktiviert
mgr-account-lede = Mit welchem Konto Sie angemeldet sind, Ihre Rolle je Endpunkt und Ihr Passwort.
mgr-dash-stored-sub = im Mandanten dieses Endpunkts

# Zweiachsige Rollen (Phase 1).
mgr-role-user = Benutzer
mgr-role-auditor = Prüfer
mgr-role-system-admin = Systemadministrator
mgr-auth-open-needs-system-admin = Die FHIR-API für anonyme Aufrufer zu öffnen (Authentifizierung aus oder Schreibschutz) erfordert die Rolle Systemadministrator.
mgr-dup-tenant-in-use-hidden = Mandant { $tenant } wird von einem anderen Endpunkt verwendet. Wählen Sie einen anderen Namen.
mgr-admin-log-unavailable = Dieser Server führt kein durchsuchbares Audit-Protokoll (konfigurieren Sie eine Audit-Senke, die AuditEvents speichert).
mgr-admin-log-empty = Noch keine Verwaltungsereignisse aufgezeichnet.
mgr-admin-log-lede = Konsolenanmeldungen und -konten, Rollenzuweisungen, Endpunktverwaltung und Synchronisierungsaufträge. Getrennt von den Daten aller Endpunkte; nur für Prüfer und Systemadministratoren.
mgr-nav-admin-log = Verwaltungsprotokoll
mgr-role-server-admin = Server-Administrator
mgr-auth-off-badge = FHIR-API offen
mgr-auth-off-warning = Die FHIR-Authentifizierung ist aus: Jeder, der diesen Server erreicht, kann die Daten dieses Endpunkts lesen und schreiben. Konsolenrollen gelten nur für die Konsole.
mgr-auth-reads-open-badge = FHIR-Lesezugriff offen
mgr-auth-reads-open-warning = Die FHIR-Authentifizierung ist auf Schreibschutz gestellt: Jeder, der diesen Server erreicht, kann die Daten dieses Endpunkts ohne Anmeldedaten lesen (Schreiben braucht ein Token). Konsolenrollen gelten nur für die Konsole; stellen Sie die Authentifizierung auf „vollständig“, um Lesezugriffe zu schützen.
mgr-field-code = Code
mgr-field-code-hint = Gruppencode: bei der Erstellung festgelegt, Gruppen des Identitätsanbieters verweisen darauf
mgr-field-code-new-hint = Der Gruppencode, auf den Gruppen des Identitätsanbieters verweisen. Kleinbuchstaben, Ziffern und Bindestriche. Nach der Erstellung nicht änderbar; leer verwendet den Namen.
mgr-hidden-endpoint = ein anderer Endpunkt
mgr-access-title = Wer hat Zugriff
mgr-access-lede = Diesem Endpunkt zugewiesene Konten und Konten, deren Systemrolle jeden Endpunkt erreicht.
mgr-access-manage = Zuweisungen verwalten
mgr-access-error = Der Kontospeicher konnte nicht gelesen werden; die Liste ist möglicherweise unvollständig.
mgr-access-empty = Niemand ist diesem Endpunkt zugewiesen.
mgr-access-server-wide = jeder Endpunkt
