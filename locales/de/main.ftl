# Helios FHIR-Server — UI-Nachrichtenkatalog
# Gebietsschema: Deutsch (de)
#
# Verwenden Sie dieselben Schlüssel wie in `en/main.ftl` (Quell-Gebietsschema).
# Fehlende Schlüssel greifen gemäß der in crates/ui/docs/multi-language.md beschriebenen
# Fallback-Kette auf Englisch zurück.

## Marke / gemeinsame Begriffe

-app-name = MedWeave
-org-name = HealthyMind Tech

## Seitenstruktur

app-title = { -app-name }
app-short-name = MedWeave
app-product-line = FHIR Server
app-tagline = FHIR-native Infrastruktur für Gesundheitsdaten

nav-dashboard = Übersicht
nav-terminology = Terminologie
nav-terminology-new-window = Terminologie (wird in einem neuen Tab geöffnet)
nav-resources = Ressourcen
nav-settings = Einstellungen
nav-signout = Abmelden

## Sprachauswahl

language-label = Sprache
language-en = Englisch
language-es = Spanisch
language-de = Deutsch
language-zh-hant = Chinesisch (traditionell)
user-menu-label = Kontomenü
user-anonymous = Anonymer Benutzer
user-local-hint = Authentifizierung ist deaktiviert
user-logout = Abmelden

## Startseite

home-lede = Serverseitig gerenderte, HTMX-basierte Oberfläche. Dieses Panel wird als HTML-Fragment aktualisiert.

## Statuspanel

status-last-checked = Zuletzt geprüft: { $timestamp }

## Übersicht / Status

dashboard-heading = Server-Übersicht
health-status-ok = Alle Systeme betriebsbereit
health-status-degraded = Einige Systeme sind beeinträchtigt
health-uptime = Betriebszeit: { $duration }

resource-count = { $count ->
    [one] { $count } Ressource
   *[other] { $count } Ressourcen
}

## Terminologie durchsuchen

terminology-heading = Terminologieserver
terminology-lede = Verbinden Sie HFS mit einem FHIR-Terminologieserver.
terminology-configured-heading = Terminologieserver konfiguriert
terminology-configured-body = HFS_TERMINOLOGY_SERVER verweist auf eine gültige Server-URL.
terminology-configured-open = Terminologieserver öffnen
terminology-invalid-heading = HFS_TERMINOLOGY_SERVER ist ungültig.
terminology-invalid-body = Verwenden Sie eine absolute HTTP- oder HTTPS-URL mit einem Host. Pfade und ein abschließender Schrägstrich sind zulässig. Fügen Sie keine Zugangsdaten, Abfrageparameter oder Fragmente ein.
terminology-invalid-note = Aktualisieren Sie die Umgebungsvariable und starten Sie HFS neu.
terminology-setup-heading = Terminologieserver verbinden
terminology-setup-body = Setzen Sie HFS_TERMINOLOGY_SERVER auf die Basis-URL des FHIR-Terminologieservers, den HFS verwenden soll.
terminology-setup-note = Setzen Sie die Variable in der Umgebung, die HFS startet, und starten Sie den Server danach neu.
terminology-search-label = CodeSystems und ValueSets durchsuchen
terminology-search-placeholder = z. B. 73211009, „Diabetes“, http://snomed.info/sct
terminology-display-language = Anzeigesprache
terminology-no-results = Keine passenden Konzepte gefunden.

## Allgemeine Aktionen

action-search = Suchen
action-save = Speichern
action-cancel = Abbrechen
action-back = Zurück
action-retry = Erneut versuchen

## Fehler (spiegelt den OperationOutcome-Text wider; siehe crates/ui/docs/multi-language.md §5)

error-not-found = Die angeforderte Ressource wurde nicht gefunden.
error-unauthorized = Sie sind nicht berechtigt, diese Aktion auszuführen.
error-generic = Etwas ist schiefgelaufen. Versuchen Sie es erneut.

## Generische "Nicht gefunden"-Seite (#835): ein vollständiger 404 innerhalb
## des Shells, getrennt von error-not-found (OperationOutcome-Text für
## API-Antworten).

not-found-title = Nicht gefunden
not-found-text = Diese Seite existiert nicht oder ist für Sie nicht verfügbar.

## Dashboard-Gerüst (Figma "Dashboard V1.1")

nav-section-work = Arbeit
nav-section-batch-data = Batch & Daten
nav-section-sql-on-fhir = SQL on FHIR
nav-section-server = Server
nav-section-tools = Werkzeuge

nav-home = Startseite
nav-search = Suche
nav-resource-editor = Ressourcen-Editor
nav-history-versions = Verlauf & Versionen
nav-compartments = Compartments
nav-batch-transaction = Batch / Transaktion
nav-import = Importieren
nav-export = Exportieren
nav-sql-view-definitions = View-Definitionen
nav-sql-queries = SQL-Abfragen
nav-sql-views = SQL-Views
nav-sql-export = SQL-Export
nav-capability-conformance = Capability & Konformität
nav-search-parameters = Suchparameter
nav-subscriptions = Abonnements
nav-tenants = Mandanten

## Mandantenverwaltung (/ui/tenants)

tenants-title = Mandantenverwaltung
tenants-lede = Mandanten anlegen, prüfen und löschen, zwischen denen dieser Server Daten isoliert.
tenants-unavailable = Die Mandantenregistrierung ist auf diesem Speicher-Backend nicht verfügbar.
tenants-stat-total = Mandanten gesamt
tenants-stat-total-sub = { $count ->
    [one] { $count } registriert
   *[other] { $count } registriert
}
tenants-stat-resources = Gespeicherte Ressourcen
tenants-stat-resources-sub = über alle Mandanten
tenants-search-placeholder = Nach Name oder Mandanten-ID suchen…
tenants-add = Mandant hinzufügen
tenants-add-title = Mandant hinzufügen
tenants-field-id = Mandanten-ID
tenants-field-id-hint = Wird in der API verwendet (Header X-Tenant-ID, URL-Präfix, JWT-Claim).
tenants-field-name = Anzeigename (optional)
tenants-field-name-hint = Eine lesbare Bezeichnung; nicht für das Routing verwendet.
tenants-add-submit = Mandant bereitstellen
tenants-col-tenant = Mandant
tenants-col-resources = Ressourcen
tenants-col-created = Erstellt
tenants-col-actions = Aktionen
tenants-empty = Keine Mandanten gefunden.
tenants-unregistered = nicht registriert
tenants-delete = Mandant löschen
tenants-delete-confirm = Mandant „{ $id }" abmelden? Die gespeicherten Daten bleiben erhalten, sofern sie nicht über die API bereinigt werden.
tenants-row-provisioning = Wird bereitgestellt … das kann einen Moment dauern.
tenants-row-failed = Der Mandant konnte nicht bereitgestellt werden.
tenants-dismiss = Verwerfen
# TODO review (machine translation)
tenants-error-id-empty = Die Mandanten-ID darf nicht leer sein.
tenants-error-id-too-long = Die Mandanten-ID überschreitet { $max } Zeichen.
tenants-error-id-reserved = Diese ID ist für interne gemeinsame Ressourcen reserviert.
tenants-error-id-invalid-character = Die Mandanten-ID darf nur Buchstaben, Ziffern, '-', '_', '.' und '/' enthalten.
tenants-error-id-empty-segment = Die Mandanten-ID darf nicht mit '/' beginnen oder enden und kein leeres Segment enthalten.
tenants-error-exists = Der Mandant '{ $id }' existiert bereits.
tenants-error-provisioning = Der Mandant '{ $id }' wird bereits bereitgestellt.
tenants-error-still-provisioning = Der Mandant '{ $id }' wird noch bereitgestellt.
tenants-error-not-purged = Der Mandant '{ $id }' wurde abgemeldet, aber seine Daten wurden NICHT gelöscht: { $detail }
tenants-error-list = Mandanten konnten nicht aufgelistet werden: { $detail }
tenants-error-count = Ressourcen konnten nicht gezählt werden: { $detail }
tenants-field-name-placeholder = Beispielklinik
tenants-stat-total-sub-partial = { $count ->
    [one] { $count } registriert · Erkennung unvollständig
   *[other] { $count } registriert · Erkennung unvollständig
}
tenants-stat-resources-sub-stale = über alle Mandanten · möglicherweise veraltet
tenants-stat-pending = Wird gezählt …
tenants-stat-unavailable = Derzeit nicht verfügbar
tenants-stat-unsupported = Auf diesem Speicher nicht verfügbar
tenants-counts-pending = Ressourcen aller Mandanten werden gezählt …
tenants-counts-refreshing = Zählung wird aktualisiert; angezeigt wird der Stand von { $time }.
tenants-counts-ready = Ressourcen gezählt: { $time }.
tenants-counts-partial = Ressourcen gezählt: { $time }, aber nicht alle Mandanten konnten geprüft werden.
tenants-counts-stale = Die Zählung von { $time } ist möglicherweise veraltet: Die letzte Zählung ist fehlgeschlagen.
tenants-counts-unavailable = Ressourcenzählungen sind derzeit nicht verfügbar.
tenants-counts-unsupported = Dieser Speicher kann Ressourcen nicht pro Mandant zählen.
tenants-counts-presence = Dieser Speicher meldet, welche Mandanten Daten enthalten, nicht wie viele Ressourcen.
tenants-counts-approx-pointers = Die Zählungen sind ungefähr: Speicherzeiger, gelöschte Ressourcen eingeschlossen.
tenants-counts-approx-index = Die Zählungen stammen aus dem Suchindex und können neuen Schreibvorgängen hinterherhinken.
tenants-counts-refresh = Aktualisieren
tenants-count-pending = Wird gezählt …
tenants-count-unknown = Unbekannt
tenants-count-unsupported = Auf diesem Speicher nicht gezählt
tenants-count-unavailable = Zählung nicht verfügbar
tenants-count-present = enthält Daten
tenants-count-present-note = Enthält Daten; dieser Speicher zählt sie nicht
tenants-count-stale = möglicherweise veraltet
tenants-count-approx = ungefähr, keine exakte Zählung aktiver Ressourcen

tenant-heading = Mandanten
tenant-all = Alle Mandanten
tenant-search-placeholder = Mandanten durchsuchen

theme-toggle-system = Design: System folgen
theme-toggle-light = Design: hell
theme-toggle-dark = Design: dunkel

fhir-version = FHIR { $version }
fhir-version-heading = FHIR-Version

card-resource-types = Ressourcentypen
card-resource-types-sub = verwendet für { $version }
card-stored-resources = Gespeicherte Ressourcen
card-stored-resources-sub = im aktiven Mandanten
card-export-jobs = Exportaufträge
card-export-jobs-sub = laufend ({ $queued } in der Warteschlange)
card-import-jobs = Importaufträge
card-import-jobs-sub = aktiv
card-jobs-unavailable = nicht verfügbar
card-uptime = Betriebszeit
card-uptime-sub = seit Prozessstart

chart-title = FHIR-Ressourcen im Zeitverlauf
chart-window = Zeitfenster des Diagramms
chart-pick-heading = Dargestellte Ressourcentypen
chart-pick-all = Alle Ressourcentypen anzeigen
chart-pick-filter = Typen filtern
chart-empty = Noch nichts darzustellen — gespeicherte Ressourcen erscheinen hier, sobald sie angelegt werden.
# Nur für einen Build ganz ohne Metrikanbieter. Ein Anbieter, der lediglich zu
# langsam war, bekommt chart-pending-note — beides nie verwechseln (#956).
chart-sample-note = Beispieldaten: dieser Build hat keinen Live-Metrikanbieter, das Diagramm unten ist also ein Platzhalter und keine Messung.
chart-pending-note = Die Live-Zahlen für dieses Zeitfenster werden noch erhoben. Bis sie eintreffen wird nichts dargestellt — es werden keine Platzhalterzahlen gezeigt.
chart-pending-empty = Warten auf die Live-Zahlen…
chart-pending-retry = Erneut versuchen
# #1078: gemessen, aber aus Schreibzählern im Speicher statt aus einem exakten
# Speicherlesevorgang gezählt. Eine Kennzeichnung, keine Warnung.
chart-approximate-note = Näherungswert: aus den jüngsten Schreibvorgängen gezählt und noch nicht mit dem Speicher abgeglichen.
chart-approximate-history-note = Näherungswert: aus den jüngsten Schreibvorgängen gezählt und noch nicht mit dem Speicher abgeglichen. Eine gestrichelte Linie zeigt nur die Schreibvorgänge seit dem Lesen der Zähler aus dem Speicher; ihr früherer Verlauf wird noch geladen.
chart-legend-history-loading = Verlauf wird geladen
chart-counts-unsupported = Ressourcenzählungen sind für dieses Speicher-Backend nicht verfügbar.
chart-counts-unsupported-note = Dieses Speicher-Backend kann gespeicherte Ressourcen nicht zählen, daher werden weder Summen noch ein Diagramm angezeigt. Das bedeutet nicht, dass der Mandant leer ist.
chart-withheld = Ressourcenzahlen werden ohne verifizierte Anmeldung nicht angezeigt.
chart-withheld-note = Es werden weder Summen noch ein Diagramm angezeigt: Diese Anfrage enthält keine verifizierte Anmeldung, daher kann der Server nicht feststellen, für welchen Mandanten er Zahlen zeigen darf. Das bedeutet nicht, dass der Mandant leer ist.
# #1078: wann die Zahlen auf der Seite gelesen wurden. $time ist eine UTC-Uhrzeit,
# mit vorangestelltem Datum, wenn sie nicht von heute ist (z. B. "14:02:31 UTC").
chart-as-of = Stand: { $time }.
search-index-rebuilding = Suchindex wird neu aufgebaut — { $percent } % ({ $processed } von { $total } Ressourcen). Suchen können gespeicherte Ressourcen übersehen, bis der Aufbau abgeschlossen ist.
search-index-rebuilding-counting = Suchindex wird neu aufgebaut. Suchen können gespeicherte Ressourcen übersehen, bis der Aufbau abgeschlossen ist.
search-index-rebuild-failed = { $errors ->
    [one] Der letzte Neuaufbau des Suchindex hat eine Ressource nicht indiziert. Suchen finden sie erst nach einem erfolgreichen Neuaufbau; GET $reindex-status/{ $job } nennt die betroffene Ressource.
   *[other] Der letzte Neuaufbau des Suchindex hat { $count } Ressourcen nicht indiziert. Suchen finden sie erst nach einem erfolgreichen Neuaufbau; GET $reindex-status/{ $job } nennt die betroffenen Ressourcen.
  }
search-index-rebuild-failed-job = Der letzte Neuaufbau des Suchindex ist vor dem Abschluss fehlgeschlagen. Suchen können gespeicherte Ressourcen übersehen, bis ein Neuaufbau erfolgreich ist; GET $reindex-status/{ $job } nennt den Grund.
search-index-pending = { $types ->
    [one] Ein Ressourcentyp ({ $count } Ressourcen) ist nach geänderten SearchParameter noch nicht durchsuchbar: Sein Suchindex muss neu aufgebaut werden.
   *[other] { $types } Ressourcentypen ({ $count } Ressourcen) sind nach geänderten SearchParameter noch nicht durchsuchbar: Ihr Suchindex muss neu aufgebaut werden.
  }
search-index-pending-go = Auf IG-Pakete neu aufbauen
chart-table-toggle = Als Tabelle anzeigen
chart-table-when = Zeitpunkt
chart-focus-series = Diese Serie fokussieren
chart-unfocus-series = Alle Serien anzeigen

## Fußzeile

footer-copyright = © { $year } { -org-name }

## Verlauf & Versionen (#236)

history-heading = Verlauf & Versionen
history-lede = Zwei Versionen einer Ressource vergleichen. Der Speicher ist vollständig versioniert; dies liest ihn über die übliche _history- und vread-API.
history-type-label = Ressourcentyp
history-id-label = Ressourcen-ID
history-id-placeholder = Ressourcen-ID
history-load = Laden
history-tabs-label = Verlaufsbereich
history-tab-instance = Instanz
history-tab-type = Typ-Feed
history-tab-system = System-Feed
history-versions-label = Versionen
history-current = aktuell
history-op-create = erstellt
history-op-update = geändert
history-op-patch = gepatcht
history-op-delete = gelöscht
history-op-version = Version
history-from = Von
history-to = Bis
history-show-metadata = Metadatenänderungen anzeigen
history-empty = Laden Sie eine Ressource und wählen Sie zwei Versionen zum Vergleich.
history-load-error = Der Verlauf dieser Ressource konnte nicht geladen werden.
history-not-found = Kein Verlauf für diese Ressource — Typ und ID prüfen.
history-feed-resource = Ressource
history-feed-version = Version
history-feed-interaction = Interaktion
history-feed-when = Zeitpunkt
history-feed-more = Mehr laden
history-feed-empty = Noch keine Verlaufseinträge.
history-feed-loading = Verlauf wird geladen …
history-feed-error = Der Verlauf konnte nicht geladen werden.
history-diff-heading = { $from }
history-metadata-hidden = { $count ->
    [one] { $count } Metadatenänderung ausgeblendet
   *[other] { $count } Metadatenänderungen ausgeblendet
}
history-textual = Vollständigen Text-Diff anzeigen
history-changes-truncated = Es werden nur die ersten { $count } Feldänderungen angezeigt; diese Versionen unterscheiden sich in weiteren.
history-textual-truncated = Es werden nur die ersten { $count } Zeilen angezeigt; diese Versionen sind für eine vollständige zeilenweise Ansicht zu unterschiedlich.
history-only-metadata = Zwischen diesen Versionen änderten sich nur die Metadaten.
history-identical = Diese beiden Versionen sind identisch.
history-deleted = { $version } ist eine Löschung — es gibt nichts zu vergleichen.
history-parse-error = Diese Versionen konnten nicht als JSON gelesen werden.
## Shared search builder (#234)

queries-run = Ausführen
queries-delete = Löschen

## SearchParameter-Ansicht (#238)

sp-heading = Suchparameter
sp-lede = Durchsuchen Sie die Parameter, mit denen dieser Server Suchen auflöst, gefiltert nach Basis-Ressourcentyp. Gespeicherte Parameter lassen sich anlegen, bearbeiten und löschen; die Registry übernimmt Änderungen pro Mandant.
sp-version-label = FHIR-Version
sp-degraded = Die Suchparameter konnten gerade nicht von diesem Server geladen werden — der Selbstaufruf an /SearchParameter schlug fehl (bei aktivierter Authentifizierung fehlt meist das ausgehende Service-Token oder es ist ungültig). Die Seite versucht es bei der nächsten Anfrage erneut.
sp-degraded-unsupported = Suchparameter lassen sich auf diesem Speicher nicht auflisten: der Aufruf von /SearchParameter antwortete 501 Not Implemented, weil das Backend für diesen Typ keine Suche hat.
sp-empty = Auf diesem Server sind für diese FHIR-Version keine Suchparameter gespeichert, daher gibt es nichts aufzulisten.
sp-rail-label = Ressourcenfilter
sp-rail-search = Typen filtern
sp-rail-recent = Zuletzt verwendet
sp-rail-types = Ressourcentypen
sp-rail-all = Alle Typen
sp-facet-type = Typ
sp-facet-type-label = Nach Parametertyp filtern
sp-facet-source = Quelle
sp-facet-source-label = Nach Quelle filtern
sp-source-embedded = eingebettet
sp-source-stored = gespeichert
sp-source-config = Konfiguration
sp-chip-conflict = Konflikt
sp-chip-duplicate = gleiche Definition
sp-chip-overrides = überschreibt Spez.
sp-chip-shadowed = verdeckt
sp-col-code = Code
sp-col-type = Typ
sp-col-base = Basis
sp-col-expression = Ausdruck
sp-col-source = Quelle
sp-total = { $count } Parameter
sp-pagination-label = Seiten
sp-page-prev = Zurück
sp-page-next = Weiter
sp-detail-label = Parameterdetails
sp-detail-close = Details schließen
sp-detail-readonly = Spezifikationsparameter (aus der Datendatei einkompiliert) — schreibgeschützt.
sp-field-url = Kanonische URL
sp-field-name = Name
sp-field-status = Status
sp-field-base = Basis-Ressourcentypen
sp-field-expression = FHIRPath-Ausdruck
sp-field-description = Beschreibung
sp-field-target = Zieltypen
sp-field-components = Komponenten
sp-status-hint = Der Loader stuft den Draft-Status der Spezifikation beim Laden auf active hoch.
sp-note-conflict = Doppeltes (base, code) innerhalb derselben Quelle wie { $url } — das Register lehnt diese Kollision ab (DuplicateCode).
sp-note-duplicate = Gleiche Definition wie { $url }: Typ und Ausdruck sind identisch, die Suche verhält sich gleich, egal welche das Register behält. Nichts zu tun.
sp-note-overrides = Überschreibt { $url } auf (base, code): eine gespeicherte Definition hat Vorrang vor dem Spezifikationsparameter und löst daher die Suchen auf. Das Register loggt ein WARN mit beiden URLs.
sp-note-shadowed = Verdeckt durch { $url } auf (base, code): eine Quelle mit höherem Vorrang löst die Suchen für diesen Slot auf.
sp-note-empty-expression = Leerer Ausdruck: der Extractor indexiert keine Zeilen, jede Suche über diesen Parameter liefert stillschweigend nichts.
sp-note-no-target = Referenzparameter ohne Zieltypen: verkettete Suche kann den referenzierten Typ nicht auflösen.
sp-note-choice-type = Choice-Typ-Ausdruck: der Extractor schreibt ofType(T) / as T vor der Auswertung gegen das gespeicherte JSON auf das konkrete Element um (z. B. valueQuantity).
sp-new = Neuer Suchparameter
sp-edit = Bearbeiten
sp-delete = Löschen
sp-delete-confirm = Diesen gespeicherten Suchparameter löschen? Suchen, die ihn verwenden, finden nach der Aktualisierung der Registry keine Treffer mehr.
cmp-new = Neue Compartment-Definition
cmp-edit = Bearbeiten
cmp-delete = Löschen
cmp-delete-confirm = Diese Compartment-Definition löschen? Ihre Compartment-Routen funktionieren dann nicht mehr.
crud-delete-failed = Das Element konnte nicht gelöscht werden.

## Compartment-Ansicht & Tester (#237)

cmp-heading = Compartments
cmp-lede = Die Compartment-Definitionen, mit denen dieser Server /{"{"}compartment{"}"}/{"{"}id{"}"}/{"{"}type{"}"}-Anfragen routet, und ein Tester, der beantwortet: Ist dieser Typ in diesem Compartment, über welche Parameter, und welche Suche führt der Server aus?
cmp-rail-label = Compartment-Definitionen
cmp-rail-heading = Compartments
cmp-degraded = Die Compartment-Definitionen konnten gerade nicht von diesem Server geladen werden — der Selbstaufruf an /CompartmentDefinition schlug fehl (bei aktivierter Authentifizierung fehlt meist das ausgehende Service-Token oder es ist ungültig). Die Seite versucht es bei der nächsten Anfrage erneut.
cmp-degraded-unsupported = Compartment-Definitionen lassen sich auf diesem Speicher nicht auflisten: der Aufruf von /CompartmentDefinition antwortete 501 Not Implemented, weil das Backend für diesen Typ keine Suche hat.
cmp-empty = Auf diesem Server sind für diese FHIR-Version keine Compartment-Definitionen gespeichert, daher gibt es nichts aufzulisten.
cmp-rail-note = Die Definitionen sind gespeicherte Ressourcen, beim Start aus der FHIR-Spezifikation angelegt. Bearbeiten und Löschen wirken hier pro Mandant.
cmp-tabs-label = Compartment-Bereiche
cmp-tab-definition = Definition
cmp-tab-members = Mitglieder
cmp-tab-tester = Test
cmp-field-code = Code
cmp-field-status = Status
cmp-field-url = Kanonische URL
cmp-field-version = Version
cmp-field-publisher = Herausgeber
cmp-field-description = Beschreibung
cmp-field-search = Suche
cmp-field-experimental = Experimentell
cmp-search-why = Aus würde bedeuten, dass keine Compartment-Route für dieses Compartment auflöst.
cmp-on = an
cmp-off = aus
cmp-yes = ja
cmp-no = nein
cmp-readonly-note = Schreibgeschützt: diese Werte stammen aus den in den Server einkompilierten Spezifikationsdefinitionen.
cmp-filter-members = Mitglieder
cmp-filter-all = Alle Typen
cmp-filter-excluded = Ausgeschlossen
cmp-member = Mitglied
cmp-excluded = ausgeschlossen
cmp-tester-id = Id
cmp-tester-target = Zieltyp (oder *)
cmp-tester-run = Testen
cmp-result-member = ✓ Mitglied — über { $params }
cmp-result-flat = // äquivalente flache Suche
cmp-result-member-note = Der Server löst die Compartment-Route zu dieser Suche über die Referenzparameter des Typs auf.
cmp-result-self = ✓ Mitglied — die Compartment-Ressource selbst ({"{"}def{"}"})
cmp-result-self-note = Die Compartment-Instanz ist trivialerweise in ihrem eigenen Compartment; die Route liest die Ressource direkt.
cmp-result-notmember = ✕ { $type } ist kein Mitglied dieses Compartments
cmp-result-notmember-note = Der Server antwortet mit 404 und einem OperationOutcome für Typen, die keine Compartment-Mitglieder sind.
cmp-result-fanout = Fächert auf { $count } Mitgliedstypen auf
cmp-result-fanout-note = Ausgeschlossene Typen werden übersprungen, nicht fehlgeschlagen — der Fan-out lässt Nicht-Mitgliedstypen weg statt zu scheitern.
queries-builder-heading = Such-Builder
queries-url-label = FHIR-Such-URL
queries-url-placeholder = GET /Patient?name=smith&birthdate=ge1980-01-01
queries-recent = Zuletzt
queries-recent-heading = Letzte Suchen
queries-recent-empty = Noch keine letzten Suchen — führen Sie eine aus, um sie hier einzutragen.
queries-invalid-url = Geben Sie eine Suche wie GET /Patient?name=smith ein — der Ressourcentyp kommt aus dem Pfad.
queries-invalid-fhir-escape = Diese Abfrage enthält eine ungültige FHIR-Escapesequenz. Korrigieren Sie den maskierten Wert, bevor Sie ihn visuell bearbeiten.

queries-conditions = Bedingungen
queries-add-condition = Bedingung hinzufügen
queries-includes = Includes
queries-result-controls = Ergebnis-Steuerung
queries-remove = Entfernen
queries-match-is = ist
queries-or = + oder
plain-pill = In einfachen Worten
plain-find = {"{type}"}-Einträge finden
plain-read = {"{type}"} {"{id}"} öffnen
plain-clause = {"{path}"} {"{verb}"} {"{value}"}
plain-clause-no-value = {"{path}"} {"{verb}"}
plain-and = und
plain-or = oder
plain-arrow = {" "}→
plain-has = die ein verknüpftes {"{type}"} haben, dessen {"{param}"} {"{verb}"} {"{value}"}
plain-has-no-value = die ein verknüpftes {"{type}"} haben, dessen {"{param}"} {"{verb}"}
plain-include = Zusätzlich wird der {"{param}"} jedes {"{type}"} zurückgegeben{"{target}"}
plain-revinclude = Plus jedes {"{type}"}, dessen {"{param}"} hierher zeigt
plain-iterate = (wiederholt)
plain-count = Zeigt {"{n}"} pro Seite
plain-unknown-param = "{"{param}"}" ist kein Suchparameter für {"{type}"}
plain-sort = Sortiert nach {"{sort}"}
plain-verb-is = ist
plain-verb-contains = enthält
plain-verb-exact = ist genau
plain-verb-missing = ist vorhanden/fehlt
plain-verb-missing-true = fehlt
plain-verb-missing-false = ist vorhanden
plain-verb-not = ist nicht
plain-verb-text = entspricht dem Text
plain-verb-in = ist im Value Set
plain-verb-not-in = ist nicht im Value Set
plain-verb-identifier = hat den Identifier
plain-verb-of-type = hat einen Identifier vom Typ
plain-verb-ge = ist am oder nach
plain-verb-le = ist am oder vor
plain-verb-gt = ist nach
plain-verb-lt = ist vor
plain-verb-ne = ist nicht
plain-verb-eq = ist
plain-verb-sa = beginnt nach
plain-verb-eb = endet vor
plain-verb-ap = ist ungefähr
queries-related-heading = Verwandte Daten einbeziehen
queries-related-sub = Fügt verbundene Ressourcen zu den Ergebnissen hinzu.
queries-related-add-include = Eine referenzierte Ressource einbeziehen
queries-related-add-revinclude = Hierher verweisende Ressourcen einbeziehen
queries-iterate = Iterieren
queries-sort-label = Sortierung
queries-sort-default = Standard
queries-sort-recent = Neueste zuerst
queries-sort-oldest = Älteste zuerst
queries-sort-id = ID
queries-modify-heading = Modifikatoren
queries-mod-exact = ganzer Wert inkl. Groß-/Kleinschreibung & Akzente
queries-mod-contains = Treffer irgendwo im Text
queries-mod-missing = Feld ist vorhanden / fehlt
queries-mod-text = erweiterte Textbehandlung
queries-mod-not = keiner der Werte trifft zu
queries-mod-above = dieser oder ein Vorfahr
queries-mod-below = dieser oder ein Nachfahre
queries-mod-in = Mitglied des Value Sets
queries-mod-not-in = kein Mitglied des Value Sets
queries-mod-identifier = Referenz nach Identifier abgleichen
queries-mod-of-type = Identifier-Typ, -System und -Wert abgleichen
queries-chain-into = Nach einer Eigenschaft der referenzierten Ressource filtern
queries-chain-any-target = beliebig
queries-has-pill = hat eine verknüpfte
queries-has-type-placeholder = Ressourcentyp
queries-has-via = verknüpft über
queries-has-where = wobei ihr
queries-add-has = ⧉ Eine hierher verweisende Ressource filtern
queries-param-placeholder = Parameter
queries-param-none = Keine passenden Parameter
queries-param-unknown = Kein Suchparameter für {"{type}"}. Wählen Sie einen aus der Liste.
queries-value-placeholder = Wert
queries-results = Ergebnisse
queries-results-total = { $count } Ergebnisse
queries-results-total-partial = { $count }+ Ergebnisse
queries-results-included = { $count } eingeschlossen
queries-results-empty = Keine Ergebnisse.
queries-searching = Suche läuft…
queries-search-elapsed = { $seconds } Sekunden vergangen
queries-search-cancel = Abbrechen
queries-search-slow = Diese Suche dauert länger als erwartet. Sie können weiter warten oder sie abbrechen.
queries-search-keep-waiting = Weiter warten
queries-results-previous = Vorherige Ergebnisse
queries-col-updated = Aktualisiert
queries-copy-id = ID kopieren
queries-copied = Kopiert
queries-prev = Zurück
queries-next = Weiter
queries-results-fetch-error = Ergebnisse von { $origin } konnten nicht geladen werden. Prüfen Sie HFS_BASE_URL und versuchen Sie es erneut.

queries-rail-heading = Ressourcentypen
queries-rail-filter = Typen filtern

## Suche — natürliche Sprache & visueller Builder (#255)

search-heading = Ressourcen suchen
search-lede = Beschreiben Sie, wonach Sie suchen, oder bauen Sie die Abfrage selbst. So oder so erhalten Sie eine FHIR-Suchabfrage, die Sie lesen, korrigieren und ausführen können.
search-query-tag = ABFRAGE
search-copy = Abfrage kopieren

search-mode-label = Wie die Abfrage entsteht
search-mode-nl = Natürliche Sprache
search-mode-builder = Visueller Builder

search-nl-label = Suche beschreiben
search-nl-placeholder = Beschreiben Sie, wonach Sie suchen — z. B. Patienten namens Smith, geboren nach 1980
search-nl-hint = Ihr Text und die Suchparameter dieses Servers gehen an das Sprachmodell. Patientendaten niemals. Die erzeugte Abfrage wird unten angezeigt — zum Prüfen und Ausführen.
search-nl-working = Wird übersetzt…
search-nl-caveats = Wichtig zu wissen:
search-nl-unsupported = Das ist keine Suche, die dieser Server ausführen kann. Beschreiben Sie die Datensätze, die Sie finden möchten.

search-nl-example-1 = Weibliche Patientinnen über 65 mit Diabetes-Diagnose
search-nl-example-2 = Beobachtungen der letzten 30 Tage, neueste zuerst
search-nl-example-3 = Laufende Fälle im Boston General

search-setup-heading = Suche in natürlicher Sprache ist verfügbar
search-setup-body = Verwandelt Beschreibungen in Alltagssprache in FHIR-Suchabfragen. Dafür wird ein API-Schlüssel für ein Sprachmodell benötigt — der Server liest ihn aus der Umgebung, und er gelangt nie auf diese Seite. Bis einer gesetzt ist, nutzen Sie den visuellen Builder unten.
search-setup-key-placeholder = Ihr API-Schlüssel
search-setup-disable = Um die Funktion vollständig zu entfernen — Endpunkt, Seite und diesen Hinweis — setzen Sie HFS_NL_SEARCH_ENABLED=false.
search-setup-docs = Anleitung lesen

## Ressourcen-Editor (#264)

editor-heading = Ressourcen-Editor
editor-lede = Bearbeiten Sie eine Ressource anhand ihres Schemas: fügen Sie jedes vom Schema erlaubte Element in beliebiger Tiefe hinzu — auch Extensions, an jedem Knoten, der sie zulässt.
editor-title = Ressource bearbeiten
editor-view-label = Bearbeitungsmodus
editor-view-form = Geführtes Formular
editor-view-json = JSON
editor-save = Änderungen speichern
editor-delete = Löschen
editor-remove = Diesen Knoten entfernen
editor-saved = Gespeichert.
# Header notice while creating a document that carries an id (#1751).
editor-save-target = Wird gespeichert als { $target }
editor-id-exists = { $target } existiert bereits. Beim Speichern wird eine neue Version hinzugefügt.
editor-id-exists-confirm = Neue Version speichern
# Shared unsaved-changes tracker (#1240): the pill next to a Save button and
# the confirm shown for in-page closes (a modal, an addbox disclosure).
unsaved-changes = Ungespeicherte Änderungen
unsaved-discard-confirm = Es gibt ungespeicherte Änderungen. Verwerfen und schließen?
unsaved-leave-confirm = Es gibt ungespeicherte Änderungen. Verwerfen und diese Seite verlassen?
unsaved-leave-action = Verwerfen und verlassen
# The shared in-page confirmation's confirm button (#1667); its cancel
# button reuses action-cancel.
confirm-dialog-ok = Bestätigen
editor-load-error = Diese Ressource konnte nicht geladen werden.
editor-load-not-found = Auf diesem Server gibt es keine Ressource { $type } mit der ID { $id } — prüfen Sie die ID oder gehen Sie zur Liste zurück.
editor-confirm-delete = Diese Ressource löschen? Das lässt sich nicht rückgängig machen.
editor-invalid-json = Das ist kein gültiges JSON und kann daher nicht als Formular bearbeitet werden. Ihr Text bleibt unverändert.
editor-source-hint = Bearbeiten Sie hier oder im geführten Formular: beide zeigen immer dasselbe Dokument.
editor-format = Formatieren
editor-format-title = Dokument formatieren (Shift+Alt+F)
editor-format-invalid = Beheben Sie zuerst die JSON-Syntaxfehler, bevor Sie formatieren.

editor-add = Element hinzufügen
editor-add-close = Schließen
editor-add-added = hinzugefügt
editor-add-undo = Rückgängig
editor-collection-add = Hinzufügen
editor-add-undo-pending = Rückgängig ist während der Aktualisierung des Formulars nicht verfügbar.
editor-add-undo-unavailable = Rückgängig ist nach einer Änderung des Dokuments nicht mehr verfügbar.
editor-update-failed = Das Formular konnte nicht aktualisiert werden. Versuchen Sie das geänderte Feld erneut, bevor Sie ein Element hinzufügen oder entfernen.
editor-add-elements = Elemente
editor-add-extensions = Extensions
editor-must-support-badge = MS
editor-binding-hint = An ein Value Set gebunden — Codes stammen daraus; Stärke angezeigt
editor-legend-live = Beim Tippen geprüft: Struktur, Kardinalität, erforderliche Bindings
editor-legend-save = Beim Speichern geprüft: Constraints und Terminologie
vd-form-legend-live = Beim Tippen geprüft: Struktur, Kardinalität, erforderliche Bindings sowie FHIRPath-Syntax / SQL-on-FHIR-Regeln
vd-form-invalid-chip = Ungültiges JSON
lib-form-legend-live = Beim Tippen geprüft: Struktur, Kardinalität, erforderliche Bindings
lib-form-legend-save = Beim Speichern geprüft: SQL-on-FHIR-Library-Typ und das SQL-Attachment
lib-form-legend-content = Das SQL-Attachment (content) wird hier nicht aufgeführt: es wird in der SQL-Karte unten bearbeitet
editor-deferred-badge = beim Speichern
editor-deferred-hint = Codes werden beim Speichern gegen das Value Set geprüft (und live im Picker, wenn ein Terminologieserver konfiguriert ist)
editor-must-support-hint = Must-support: Konsumenten dieses Profils müssen dieses Element verarbeiten können
editor-add-filter = Elemente und Extensions filtern
editor-add-another = weiteres hinzufügen
editor-pick-type = Typ wählen…
editor-extension-url = Extension-URL
editor-add-extension = Extension hinzufügen

editor-valid = Keine Probleme.
editor-issues = { $count ->
    [one] { $count } Problem
   *[other] { $count } Probleme
}

editor-modifier-badge = Modifier
editor-modifier-warning = Eine Modifier-Extension ändert die Bedeutung der Ressource. Ein System, das sie nicht kennt, muss die Verarbeitung verweigern.
editor-unknown-badge = nicht im Schema
editor-unknown-hint = Das Schema beschreibt dieses Element nicht. Es wird angezeigt, damit es nicht stillschweigend verloren geht, und beim Speichern erhalten.

editor-primitive-extension-badge = + Extension
editor-primitive-extension-hint = Dieser Wert trägt eigene Extensions (ein `_`-Geschwister im JSON). Sie bleiben beim Speichern erhalten.

editor-collapse-all = Alle einklappen
editor-expand-all = Alle ausklappen
json-view-toggle-fold = JSON-Abschnitt umschalten
editor-versions = Versionen
editor-versions-none = Keine früheren Versionen.
editor-versions-diff = Diff
editor-versions-all = Alle Versionen und Diffs
## Verlauf & Versionen (#236)

## Ressourcen-Arbeitsbereich (#282)

resources-heading = Ressourcen
resources-lede = FHIR-Ressourcen durchsuchen, suchen, erstellen und bearbeiten. In natürlicher Sprache suchen oder die Abfrage selbst bauen, dann ein Ergebnis zum Bearbeiten öffnen.
resources-create = Ressource erstellen
resources-create-typed = { $type } erstellen
resources-create-invalid-type = Dieser Ressourcentyp ist in der ausgewählten FHIR-Version nicht verfügbar. Korrigieren Sie die Abfrage oder wählen Sie einen Typ aus der Liste.
resources-create-not-advertised = Dieser Server erlaubt das Erstellen dieses Ressourcentyps nicht. Sie können ihn weiterhin durchsuchen.
resources-create-schema-unavailable = Für diesen Ressourcentyp gibt es in der ausgewählten FHIR-Version kein Editorschema. Die UI kann ihn deshalb nicht sicher erstellen.
resources-create-metadata-unavailable = Die Serverfähigkeiten sind nicht verfügbar. Das Erstellen bleibt deaktiviert, bis die UI sie prüfen kann.
resources-save-blocked = Beheben Sie die Validierungsprobleme vor dem Speichern.
resources-save-invalid = Das JSON ist ungültig — beheben Sie es vor dem Speichern.
resources-edit-title = Ressource bearbeiten
resources-tab-edit = Bearbeiten
resources-tab-history = Verlauf
resources-types-heading = Ressourcentypen
rail-all-types-heading = Alle Typen
rail-count-approximate = Näherungswert: aus den jüngsten Schreibvorgängen gezählt und noch nicht mit dem Speicher abgeglichen.

queries-saved-group = Gespeichert

nav-collapse = Menü einklappen
nav-menu-open = Navigationsmenü öffnen
nav-menu-close = Navigationsmenü schließen
nav-main = Hauptnavigation

batch-heading = Batch / Transaction
batch-lede = Laden Sie ein FHIR-Bundle hoch, prüfen Sie die auszuführenden Aktionen, führen Sie es gegen diesen Server aus und lesen Sie das Ergebnis jedes Eintrags.
batch-upload = Hochladen
batch-drop-hint = Bundle-JSON-Datei hier ablegen
batch-drop-browse = oder klicken zum Durchsuchen
ui-drop-tap = Tippen, um eine Datei auszuwählen
batch-invalid-json = Diese Datei ist kein gültiges JSON.
batch-not-a-bundle = Dieses JSON ist kein FHIR-Bundle.
batch-bad-type = Hier lassen sich nur Bundles vom Typ batch oder transaction ausführen.
batch-request = Anfrage
batch-entries = Einträge
batch-semantics-batch = Batch: Einträge laufen unabhängig — ein fehlgeschlagener Eintrag stoppt die anderen nicht und macht sie nicht rückgängig.
batch-semantics-transaction = Transaction: alles oder nichts — schlägt ein Eintrag fehl, rollt der Server das gesamte Bundle zurück.
batch-tab-actions = Aktionen
batch-tab-json = Bundle-JSON
batch-no-body = (kein Body — dieser Eintrag adressiert nur eine Ressource)
batch-cancel = Abbrechen
batch-execute = Ausführen
batch-plan-heading = Ausführungsplan
batch-done = Fertig
batch-response-heading = Ergebnisse pro Aktion
batch-sum-created = erstellt
batch-sum-updated = aktualisiert
batch-sum-other = gelesen/sonstige
batch-sum-failed = fehlgeschlagen
batch-request-failed = Die Anfrage ist fehlgeschlagen.
batch-reading = Bundle wird gelesen…
batch-executing = Wird ausgeführt…
batch-read-failed = Die Datei konnte nicht gelesen werden.

## Bulk Import workspace (#527)

bulk-import-title = Massenimport
bulk-import-lede = Vorkoordinierte FHIR-Datensätze mit der Bulk-Data-Operation $bulk-submit an einen Data Recipient senden.
bulk-import-detail-lede = Manifeste, Status und Ausführungsprotokoll dieser Übermittlung.
bulk-import-new = Neue Übermittlung
bulk-import-create-title = Übermittlung anlegen
bulk-import-field-name = Name der Übermittlung
bulk-import-auth = Authentifizierung
bulk-import-auth-none = Keine
bulk-import-auth-none-hint = Es wird kein Authorization-Header gesendet.
bulk-import-auth-backend = Backend-Services-Authentifizierung
bulk-import-auth-backend-hint = Holt ein Zugriffstoken und sendet es als Bearer im Authorization-Header.
bulk-import-field-client-id = Client-ID
bulk-import-field-client-id-hint = Registrieren Sie diesen Datenanbieter beim Empfänger und erhalten Sie eine Client-ID.
bulk-import-field-token-url = Token-URL
bulk-import-field-token-url-hint = Token-Endpunkt-URL des Autorisierungsservers.
bulk-import-jwks-hint = Registrieren Sie den öffentlichen Schlüssel dieses Servers beim Empfänger über die JWKS-URL:
bulk-import-test-auth = Authentifizierung testen
bulk-import-test-auth-ok = Authentifizierung erfolgreich.
bulk-import-create-submit = Senden
bulk-import-advanced = Erweiterte Optionen
bulk-import-unavailable = Das Storage-Backend hostet keinen Settings-Store; Übermittlungen können nicht gespeichert werden.
bulk-import-save-failed = Die Übermittlung konnte nicht gespeichert werden. Das Server-Log enthält die Details.
bulk-import-submissions = Übermittlungen
bulk-import-records = Einträge
bulk-import-col-name = Name
bulk-import-col-status = Status
bulk-import-col-created = Erstellt
bulk-import-col-destination = Ziel
bulk-import-empty = Noch keine Übermittlungen. Legen Sie eine an, um zu beginnen.
bulk-import-all = Alle Übermittlungen
bulk-import-status-not-started = Nicht gestartet
bulk-import-status-in-progress = In Bearbeitung
bulk-import-status-stopped = Angehalten
bulk-import-status-completed = Abgeschlossen
bulk-import-status-failed = Fehlgeschlagen
bulk-import-status-error = Die letzte Statusänderung hat den Datenempfänger nicht erreicht, diese Übermittlung ist daher unverändert – bitte erneut versuchen. ({ $detail })
bulk-import-status-pending = Die letzte Statusänderung hat den Datenempfänger nicht erreicht; sie bleibt vorgemerkt und wird automatisch erneut gesendet, solange diese Seite geöffnet ist. ({ $detail })
bulk-import-detail-recipient = Datenempfänger
bulk-import-detail-id = Übermittlungs-ID
bulk-import-detail-submitter = Einreicher
bulk-import-detail-created = Erstellt
bulk-import-detail-status = Status
bulk-import-detail-auth = Authentifizierung
bulk-import-abort = Abbrechen
bulk-import-mark-completed = Als abgeschlossen markieren
bulk-import-delete = Löschen
bulk-import-edit = Bearbeiten
bulk-import-edit-title = Übermittlung bearbeiten
bulk-import-edit-submit = Änderungen speichern
bulk-import-field-manifest-url = Manifest-URL
bulk-import-field-manifest-url-hint = URL eines Bulk-Export-Manifests mit einem vorkoordinierten FHIR-Datensatz.
bulk-import-field-output-format = Format
bulk-import-field-output-format-hint = Das Format der Bulk-Data-Dateien im Manifest.
bulk-import-field-headers = Header für Dateiabrufe
bulk-import-field-headers-hint = HTTP-Header, die der Empfänger beim Abruf einer Datendatei verwenden soll, je Zeile "Name: Wert".
bulk-import-log = Übermittlungsprotokoll
bulk-import-log-empty = Noch nichts übermittelt.
bulk-import-field-submitter-system = Einreicher-System
bulk-import-field-submitter-value = Einreicher-Wert
bulk-import-field-submitter-hint = Muss einem beim Empfänger registrierten Identifier entsprechen (außerhalb des Protokolls abgestimmt). Leer lassen für die generierten Standardwerte.
bulk-import-processing = Verarbeitung
bulk-import-processing-waiting = Warten auf den ersten Statusbericht des Empfängers …
bulk-import-result = Ergebnis
bulk-import-result-finished = Verarbeitung abgeschlossen um
bulk-import-result-outputs = Ausgabedateien
bulk-import-result-errors = Fehlerdateien
bulk-import-result-warnings = Warnungen
bulk-import-result-warnings-note = { $count ->
    [one] { $count } Ressource mit Warnungen markiert (z. B. wird für die Suche neu indexiert)
   *[other] { $count } Ressourcen mit Warnungen markiert (z. B. werden für die Suche neu indexiert)
}
ui-cancel = Abbrechen
ui-close = Schließen
ui-combobox-selected-label = Ausgewählte Einträge
ui-combobox-remove = Entfernen
ui-combobox-added = Hinzugefügt
ui-combobox-removed = Entfernt
ui-combobox-loading = Vorschläge werden geladen …
ui-combobox-results-updated = Verfügbare Vorschläge:
ui-combobox-error = Vorschläge konnten nicht geladen werden. Versuchen Sie es erneut.
ui-combobox-name-now = jetzt { $name }
ui-combobox-footer-total = { $count } Treffer · scrollen für mehr
ui-combobox-footer-more = Weitere Treffer · scrollen für mehr
ui-combobox-footer-end = Ende der Ergebnisse
ui-combobox-loading-more = Weitere Treffer werden geladen…
editor-orphans-title = Diese Probleme haben noch kein Feld — fügen Sie die Elemente hinzu, um sie zu beheben
editor-too-large = Dieses Dokument ist zu groß für das geführte Formular. Bearbeiten Sie es in der JSON-Ansicht: Es wird weiterhin bei der Eingabe geprüft und kann gespeichert werden.
editor-too-large-issues = Die ersten Probleme in diesem Dokument
editor-hint-date = FHIR date: YYYY, YYYY-MM oder YYYY-MM-DD
editor-hint-datetime = FHIR dateTime: YYYY, YYYY-MM, YYYY-MM-DD oder ein vollständiger Zeitstempel mit Zeitzone (2024-05-17T14:30:00+02:00)
editor-hint-time = FHIR time: HH:MM:SS
editor-hint-instant = FHIR instant: vollständiger Zeitstempel mit Zeitzone, z. B. 2024-05-17T14:30:00.000Z

## Abonnement-Seite (#580)

subs-title = Abonnements
subs-lede = Schreibgeschützte Sicht auf die Abonnement-Engine: jedes registrierte Abonnement, sein Kanal, Live-Status und Zustellzähler.
subs-unavailable = Die Abonnement-Engine ist auf diesem Server nicht aktiviert.
subs-unavailable-how = Zum Aktivieren HFS starten mit:
subs-empty = Für diesen Mandanten sind keine Abonnements registriert.
subs-card-failing = Fehlgeschlagen
subs-card-failing-sub = Braucht Aufmerksamkeit
subs-card-idle = Inaktiv
subs-card-idle-sub = Keine Clients
subs-card-active = Aktiv
subs-card-active-sub = wird zugestellt
subs-card-delivered = Zugestellt in 24 h
subs-card-delivered-sub = { $rate }% beim ersten Versuch
subs-card-delivered-none = keine Zustellungen im Fenster
subs-table-heading = Abonnements
subs-sort = Sortieren
subs-sort-status = Status
subs-sort-sent = Meistgesendet
subs-sort-fails = Fehlerserie
subs-col-subscription = Abonnement
subs-col-channel = Kanal
subs-col-status = Status
subs-col-last24 = Letzte 24 h
subs-col-sent = Gesendet
subs-col-fails = Fehlerserie
subs-state-active = Aktiv
subs-state-error = Fehler
subs-state-idle = 0 Clients
subs-state-requested = Angefragt
subs-state-off = Aus

## Bulk Export workspace (#537)

bulk-export-title = Massenexport
bulk-export-lede = Daten mit der FHIR-Bulk-Data-Operation $export als NDJSON-Dateien aus diesem Server exportieren.
bulk-export-active-title = Exporte
bulk-export-new = Neuer Export
bulk-export-unavailable = Das Storage-Backend hostet keinen Settings-Store; Exportaufträge können nicht verfolgt werden.
bulk-export-scope = Was möchten Sie exportieren?
bulk-export-scope-system = Alles
bulk-export-scope-system-hint = Der gesamte Server — jeder unten ausgewählte Ressourcentyp.
bulk-export-scope-patient = Patienten
bulk-export-scope-patient-hint = Alle Patienten oder nur die ausgewählten, mit den zugehörigen Datensätzen. Nichts Patientenfremdes.
bulk-export-scope-group = Gruppe
bulk-export-scope-group-hint = Nur die Mitglieder einer bereits definierten Kohorte.
bulk-export-field-group-id = Gruppen-ID
bulk-export-field-group-id-hint = Erforderlich für den Gruppen-Umfang: die ID der zu exportierenden FHIR-Group.
bulk-export-field-patients = Patienten
bulk-export-field-patients-placeholder = Patienten suchen
bulk-export-field-patients-hint = Suchen Sie nach Vorname, Nachname oder exaktem Identifier. Leer lassen, um alle Patienten zu exportieren.
bulk-export-field-patients-fallback-placeholder = FHIR-IDs der Patienten
bulk-export-field-patients-fallback-hint = Geben Sie exakte logische FHIR-IDs durch Kommas oder Zeilenumbrüche getrennt ein. Leer lassen, um alle Patienten zu exportieren.
bulk-export-field-patients-id-only-hint = Suchen Sie nach einer exakten FHIR-ID. Leer lassen, um alle Patienten zu exportieren.
bulk-export-patient-options-empty = Keine passenden Patienten gefunden.
bulk-export-patient-invalid = Geben Sie nur gültige logische Patient-IDs ein, getrennt durch Kommas oder Zeilenumbrüche.
bulk-export-field-name = Name
bulk-export-field-name-placeholder = Diabetes-Register 2024
bulk-export-name-required = Geben Sie einen Namen für diesen Export ein.
bulk-export-types = Ressourcentypen
bulk-export-all-resources = Alle Ressourcen
bulk-export-narrow = Eingrenzen
bulk-export-field-elements = FHIR-Elemente
bulk-export-field-type-filter = Typfilter
bulk-export-field-since = Seit
bulk-export-since-all = Gesamter Zeitraum
bulk-export-since-day = Letzter Tag
bulk-export-since-week = Letzte 7 Tage
bulk-export-since-month = Letzte 4 Wochen
bulk-export-since-custom = Benutzerdefiniert
bulk-export-field-since-custom = Eigener Zeitpunkt
bulk-export-since-invalid = Geben Sie einen gültigen FHIR-Zeitpunkt ein, zum Beispiel 2026-08-01T00:00:00Z.
bulk-export-field-until = Bis
bulk-export-field-until-hint = Optionale Obergrenze. RFC 3339, z. B. 2026-08-01T00:00:00Z.
bulk-export-until-before-since = „Bis“ darf nicht vor „Seit“ liegen.
bulk-export-window-since = Seit
bulk-export-window-until = Bis
bulk-export-start = Export starten
bulk-export-clear = Leeren
bulk-export-files-count = { $count ->
    [one] { $count } Datei
   *[other] { $count } Dateien
}
bulk-export-summary-count = { $count ->
    [one] { $count } Export
   *[other] { $count } Exporte
} · { $running } laufend
bulk-export-none = Noch keine Exporte. Wählen Sie „Neuer Export“, um einen zu starten.
bulk-export-status-in-progress = Läuft
bulk-export-status-complete = Abgeschlossen
bulk-export-status-failed = Fehlgeschlagen
bulk-export-status-cancelled = Abgebrochen
bulk-export-progress = Fortschritt
bulk-export-progress-waiting = Warten auf den ersten Statusbericht …
bulk-export-writing = Schreibt { $name }
bulk-export-types-progress = { $done } von { $total } Typen
bulk-export-files = Dateien
bulk-export-finished-in = fertig in
bulk-export-error = Fehler
bulk-export-cancel = Abbrechen
bulk-export-cancel-refused = Der Server hat den Abbruch abgelehnt:
bulk-export-retry = Erneut versuchen
bulk-export-run-again = Erneut ausführen
bulk-export-download-all = Alle Ressourcen herunterladen
bulk-export-download-all-aria = Alle Ressourcen aus { $name } herunterladen
bulk-export-view-files = Dateien anzeigen
bulk-export-more-actions = Weitere Aktionen
bulk-export-delete = Löschen
bulk-export-delete-aria = Export { $name } löschen
bulk-export-delete-warning = { $name } und die zugehörigen Ausgabedateien vom Server löschen? Dies kann nicht rückgängig gemacht werden.
bulk-export-delete-confirm = Export löschen
bulk-export-delete-cancel = Export behalten
bulk-export-delete-error = Der Export konnte nicht sicher gelöscht werden. Die Karte wurde für einen erneuten Versuch beibehalten.
bulk-export-detail-job-heading = Auftrag
bulk-export-detail-field-scope = Umfang
bulk-export-detail-field-started = Gestartet
bulk-export-detail-field-duration = Dauer
bulk-export-detail-outputs-heading = Ausgabedateien
bulk-export-detail-col-type = Ressourcentyp
bulk-export-detail-col-files = Dateien
bulk-export-detail-outputs-empty = Der Export hat keine Ausgabedateien erzeugt.

# CapabilityStatement-Seite (#653)
cap-title = Capability Statement
cap-lede = Was dieser Server aktuell leistet, für den gewählten Mandanten und die FHIR-Version — live aus /metadata zusammengesetzt.
cap-summary-heading = Server-Übersicht
cap-summary-description = Beschreibung
cap-summary-url = Basis-URL
cap-summary-fhir-version = FHIR-Version
cap-summary-status = Status
cap-summary-kind = Art
cap-summary-date = Datum
cap-summary-formats = Formate
cap-interactions-heading = System-Interaktionen
cap-transaction-note = transaction wird angeboten, weil das aktive Backend atomare Transaktionen unterstützt; batch ist immer verfügbar.
cap-role-matrix = Backend-Rollenmatrix anzeigen.
cap-operations-heading = Operationen
cap-col-operation = Operation
cap-col-definition = Definition
cap-resources-heading = Fähigkeiten pro Ressource
cap-filter-placeholder = Typen filtern…
cap-col-type = Typ
cap-col-interactions = Interaktionen
cap-col-search-params = Suchparameter
cap-col-includes = Includes
cap-col-revincludes = Revincludes
cap-resources-empty = Kein Ressourcentyp entspricht dem Filter.
cap-raw-toggle = Rohes CapabilityStatement (JSON)
cap-raw-load = Roh-JSON öffnen
cap-raw-loading = Hervorgehobenes JSON wird geladen…
cap-raw-plain = Fallback als unformatiertes JSON. Mit JavaScript wird die Hervorhebung schrittweise geladen.
cap-json-load-error = Dieser JSON-Abschnitt konnte nicht geladen werden. Zum Wiederholen schließen und erneut öffnen.
cap-json-truncated = Anzeige gekürzt
cap-json-path-too-deep = maximale Aufklapptiefe erreicht
cap-json-pagination-label = JSON-Elemente
cap-json-page-prev = Zurück
cap-json-page-next = Weiter
cap-json-collapse-all = Alle einklappen
cap-json-expand-all = Alle ausklappen
cap-json-expanding = Sichtbares JSON wird ausgeklappt…
cap-json-expand-complete = Das gesamte JSON ist ausgeklappt.
cap-json-expand-partial = Die aktuellen Seiten wurden bis zum sicheren Limit ausgeklappt. Die übrigen Knoten bleiben eingeklappt.
cap-json-limit-reached = Das Anzeigelimit für JSON wurde erreicht. Klappen Sie einen anderen Zweig ein, bevor Sie weitere Daten laden.
cap-json-expand-error = Der JSON-Baum konnte nicht ausgeklappt werden. Die aktuelle Ansicht wurde beibehalten; versuchen Sie es erneut.
cap-unavailable = Das CapabilityStatement konnte nicht vom Server geladen werden — der Selbstaufruf benötigt bei aktivierter Authentifizierung eventuell ein Ausgangs-Token.

## Generische JSON-Fold-Labels (#898) — verwendet von Raw-Response-Folds in HTS-UI.
## Die cap-*-Keys oben bleiben spezifisch für CapabilityStatement.
json-fold-loading = JSON wird geladen…
json-fold-load-error = Dieser JSON-Abschnitt konnte nicht geladen werden. Zuklappen und erneut öffnen, um es zu wiederholen.
json-fold-open-plain = Rohes JSON öffnen
json-fold-plain = Roh-JSON-Fallback. Hervorhebung wird inkrementell geladen, wenn JavaScript verfügbar ist.

## Stubs der SQL-on-FHIR-Sektion (#649)


sql-vd-title = View-Definitionen
sql-vd-lede = Erstellen und verwalten Sie die ViewDefinitions, mit denen SQL on FHIR Ressourcen abflacht.

sql-queries-title = SQL-Abfragen
sql-queries-lede = Ad-hoc-SQL über die flachen Tabellen, die Ihre View-Definitionen erzeugen. Die Ergebnisse aktualisieren sich während der Eingabe.

sql-views-title = SQL-Views
sql-views-lede = Benannte Views, aus denen andere Abfragen und Exporte auswählen. Definieren Sie das SQL einmal; die erzeugten Spalten werden zu einer Tabelle, die alle nutzen können.

sql-export-title = SQL-Export
sql-export-lede = Führt gespeicherte ViewDefinitions, SQL-Abfragen und SQL-Views als langlaufenden $sql-export-Auftrag aus und lädt die Ausgabedateien herunter.
sql-export-active-title = SQL-Exporte

## View-Definitionen-Arbeitsbereich (#649)

vd-new = Neu erstellen
vd-new-title = Neue View-Definition
vd-rail-label = View-Definitionen
vd-rail-heading = View-Definitionen
vd-rail-all-heading = Alle View-Definitionen
vd-filter = Views filtern
vd-none = Noch keine View-Definitionen.
vd-empty-lede = Legen Sie mit „Neu erstellen" die erste ViewDefinition an.
vd-degraded = Die Liste der View-Definitionen konnte nicht geladen werden.
vd-saved = Gespeichert.
vd-run-failed = Die View konnte nicht ausgeführt werden.
vd-save = Speichern
vd-duplicate = Duplizieren
sql-duplicate-read-failed = Die vorhandenen Artefakte konnten vor dem Duplizieren nicht geprüft werden: { $reason }
sql-duplicate-incomplete = Es konnten nicht alle vorhandenen Artefakte geprüft werden. Die Kopie wurde nicht gespeichert; versuchen Sie es erneut, sobald der Katalog vollständig gelesen werden kann.
vd-delete = Löschen
vd-delete-confirm = View-Definition „{ $name }" löschen? Das kann nicht rückgängig gemacht werden.
vd-delete-failed = Die View-Definition konnte nicht gelöscht werden.
vd-json-heading = Definition (JSON)
vd-run-hint = Live – folgt der aktuellen Definition
vd-results-heading = Ergebnisse
vd-results-empty = Die View hat keine Zeilen erzeugt.
vd-results-meta = { $rows } Zeilen · { $ms } ms
vd-results-stale = letzter erfolgreicher Lauf
vd-results-running = Abfrage läuft…
vd-pagination-label = View-Definitionsseiten
vd-page-prev = Zurück
vd-page-next = Weiter

## ViewDefinition-Lint-Meldungen und -Fixes (#821): eigene Lokalisierung des
## `/lint`-Handlers für `helios_sof::lint::Diagnostic` — code + args, niemals
## `Diagnostic.message` selbst (immer Englisch, nicht lokalisiert). Die
## Schlüssel `vd-lint-*` tragen den Kebab-Case-Namen von `DiagnosticCode`; ein
## `missing-required`/`wrong-type`-Diagnosewert aus der value[x]-Auswahl einer
## Konstante trägt `$variant` ("missing"/"multiple") statt der generischen
## `$key`/`$expected`+`$found`, unten ausgewählt. Jeder `vd-fix-*`-Schlüssel
## beschriftet einen `Fix`, neben dem Diagnosewert als Ein-Klick-Aktion
## angezeigt.
vd-lint-not-a-view-definition = Kein ViewDefinition: gefunden { $found }
vd-lint-unknown-key = Unbekannter Schlüssel "{ $key }"
vd-lint-missing-required = { $variant ->
    [missing] Eine Konstante muss genau einen Wert setzen
   *[other] Erforderlicher Schlüssel "{ $key }" fehlt
}
vd-lint-wrong-type = { $variant ->
    [multiple] Eine Konstante darf nur einen Wert setzen
   *[other] Erwartet { $expected }, gefunden { $found }
}
vd-lint-empty-required = Der erforderliche Schlüssel "{ $key }" darf nicht leer sein
vd-lint-duplicate-column-name = Doppelter Spaltenname "{ $name }"
vd-lint-multiple-iteration-directives = Ein select darf höchstens eines von forEach, forEachOrNull, repeat setzen (gefunden { $keys })
vd-lint-select-without-output = Ein select muss mindestens eines von column, select oder unionAll enthalten
vd-lint-fhirpath-syntax = FHIRPath-Syntax: { $detail }
vd-lint-undeclared-constant = Nicht deklarierte Konstante "%{ $name }"
vd-lint-unknown-resource-type = Unbekannter Ressourcentyp "{ $found }"
vd-fix-rename-key = Umbenennen zu "{ $to }"
vd-fix-remove-key = "{ $key }" entfernen
vd-fix-set-string = Auf "{ $value }" setzen

## ViewDefinition-Vervollständigung (#821): `vd-editor.js` liest dies einmal
## aus `data-msg-required` von `#vd-editor-grid` — die Markierung, die das
## Vervollständigungselement eines erforderlichen strukturellen Schlüssels
## trägt, clientseitig an seinen `detail`-Text angehängt (`/complete` sendet
## sie nie selbst, da der Endpunkt nicht lokalisiert).
vd-complete-required = erforderlich

## `data-msg-quickfix` von `#vd-editor-grid`: der zugängliche Name des
## Schnellkorrektur-Menüs, das Strg+. neben dem Cursor öffnet, wenn mehrere
## Korrekturen zutreffen.
vd-quickfix-menu = Schnellkorrekturen

## Speichern-mit-Fehlern-Bestätigung des ViewDefinition-Editors (#821):
## `vd-editor.js` wählt eine dieser beiden Renderings von
## `data-msg-save-errors-one`/`-other` von `#vd-editor-grid` und ersetzt den
## literalen Platzhalter `{count}` (den Wert, den `$count` erhielt) durch die
## tatsächliche Anzahl — der Text von `window.confirm` hat keine eigene
## Lokalisierung, das ist der einzige Weg, ihn zu übersetzen. Erscheint nur
## beim Absenden als Save (nicht Duplicate), solange der zuletzt
## abgeschlossene Lint-Durchlauf noch mindestens einen Fehler hat.
vd-save-with-errors-one = Diese View-Definition hat noch { $count } Fehler. Trotzdem speichern?
vd-save-with-errors-other = Diese View-Definition hat noch { $count } Fehler. Trotzdem speichern?

## $sql-run-Ergebnispartial (#752): gemeinsam genutzt von den Playgrounds
## View-Definitionen, SQL-Abfragen und SQL-Views (#839).

sql-run-export = Als Dateien exportieren

## SQL-Abfragen- / SQL-Views-Arbeitsbereiche (#649, editor-first-Layout #839)

sql-queries-new-title = Neue SQL-Abfrage
sql-views-new-title = Neue SQL-View
sql-queries-rail-all-heading = Alle SQL-Abfragen
sql-views-rail-all-heading = Alle SQL-Views
sql-queries-chip = SQL-Abfrage
sql-views-chip = SQL-View
sql-queries-filter = Abfragen filtern
sql-views-filter = Views filtern
sql-queries-rail-empty = Noch keine Abfragen.
sql-views-rail-empty = Noch keine Views.
sql-rail-no-match = Keine Treffer für „{ $filter }“.
sql-rail-clear-filter = Filter entfernen
sql-rail-selection-filtered = Nicht in der nach „{ $filter }“ gefilterten Liste.
sql-queries-empty-title = Noch keine SQL-Abfragen
sql-views-empty-title = Noch keine SQL-Views
sql-queries-empty-lede = Legen Sie mit „Neu erstellen" Ihre erste Abfrage an. Sie läuft gegen die flachen Tabellen jeder aktiven View-Definition.
sql-views-empty-lede = Legen Sie mit „Neu erstellen" Ihren ersten View an. Seine Spalten werden zu einer Tabelle, aus der andere Abfragen und Exporte auswählen können.
sql-queries-editor-heading = SQL
sql-views-editor-heading = View-Definition (SQL)
sql-queries-results-heading = Ergebnisse
sql-views-results-heading = Vorschau
sql-queries-run-failed = Die Abfrage konnte nicht ausgeführt werden.
sql-views-run-failed = Die View konnte nicht ausgeführt werden.
lib-degraded = Die Bibliotheksliste konnte nicht geladen werden.
lib-run-hint = Live – folgt dem aktuellen SQL
lib-sql-attachment-unreadable = SQL-Attachment nicht lesbar: Die SQL-Karte behält ihren letzten lesbaren Text; Tippen hier repariert es
lib-delete-confirm = „{ $name }" löschen? Das kann nicht rückgängig gemacht werden.
lib-delete-failed = Die Bibliothek konnte nicht gelöscht werden.
lib-details-heading = Details
lib-details-json-heading = Library (JSON)
lib-details-json-note = Das SQL-Attachment (content[].data) ist Teil dieses Dokuments. Die SQL-Karte unten bearbeitet dasselbe Attachment.
lib-details-new-lede = Benennen Sie sie um und lassen Sie relatedArtifact[0] auf eine vorhandene ViewDefinition verweisen.
lib-save-wrong-kind = Der SQL-on-FHIR-Library-Typ muss „{ $code }" sein, um sie hier zu speichern.
lib-save-view-parameters = Ein SQL View kann keine Parameter deklarieren (SQLView-Profil, Library.parameter 0..0). Entfernen Sie parameter[] in Details.

## Parameters-Karte (#841, nur SQL Query)

lib-params-heading = Parameter
lib-params-meta = auf der Library deklariert · die Werte unten gelten nur für diesen Lauf
lib-params-empty = Keine Parameter deklariert. Fügen Sie hier oder in Details einen hinzu.
lib-params-hint = :{ $name } wird im SQL verwendet, ist aber auf der Library nicht deklariert.
lib-params-declare = :{ $name } deklarieren
lib-params-add-toggle = Parameter hinzufügen
lib-params-add-name-label = Name
lib-params-add-type-label = Typ
lib-params-add-submit = Hinzufügen
lib-params-add-invalid-name = Parameternamen müssen ^[A-Za-z][A-Za-z0-9_]*$ entsprechen
lib-params-add-duplicate = Ein Parameter namens { $name } ist bereits deklariert
lib-params-add-unknown-type = Unbekannter Parametertyp
lib-run-waiting = Warten auf einen Wert für { $names } – die Ergebnisse unten stammen vom letzten erfolgreichen Lauf.
lib-run-unknown-table = Unbekannte Tabelle { $name } – Zeile { $line }. Deklarieren Sie sie unter Reads from oder korrigieren Sie den Namen. Ihre SQL-Abfrage ist unverändert; die Ergebnisse unten stammen vom letzten erfolgreichen Lauf.
lib-run-unknown-table-more = Unbekannte Tabelle { $name } – Zeile { $line }.

## Tabellenbereich (#842, beide Arten) — Reads from / Used by / Columns

lib-tables-heading = Liest von
lib-tables-no-alias = (kein Label)
lib-tables-empty = Noch keine Tabellen deklariert.
lib-tables-kind-view-definition = ViewDefinition
lib-tables-kind-value-set = ValueSet
lib-tables-kind-concept-map = ConceptMap
lib-tables-target-not-found = Nicht gefunden
lib-tables-target-not-found-detail = Keine ViewDefinition, SQL View, ValueSet oder ConceptMap entspricht { $resource }. Korrigieren Sie den kanonischen Wert in Details oder entfernen Sie die Zeile.
lib-tables-target-not-a-table = Keine Tabelle
lib-tables-target-not-a-table-detail = Es kann nur eine ViewDefinition, eine SQL View, ein ValueSet oder eine ConceptMap gelesen werden.
lib-tables-target-unresolved = Nicht nachgeschlagen
lib-tables-target-unresolved-detail = Nur die ersten { $max } verschiedenen Abhängigkeiten werden nachgeschlagen.
lib-tables-target-withheld-detail = { $resource } ist keine gespeicherte ViewDefinition oder SQL View. Für die Prüfung auf dem Terminologieserver ist die Suchberechtigung für ValueSet und ConceptMap erforderlich, die diese Sitzung nicht hat.
lib-tables-add-table-label = Tabelle
lib-tables-add-table-placeholder = Tabelle hinzufügen…
lib-tables-add-table-fallback-placeholder = ViewDefinition/{"{"}id{"}"} oder Library/{"{"}id{"}"}
lib-tables-alias-label = Alias
lib-tables-add-submit = Hinzufügen
lib-tables-add-hint = Eine View Definition oder SQL View suchen; der Alias übernimmt standardmäßig ihren Namen.
lib-tables-add-error-required = Wählen Sie eine ViewDefinition oder eine SQL View
lib-tables-add-error-alias-required = Alias ist erforderlich
lib-tables-add-error-alias-invalid = Der Alias muss ^[A-Za-z][A-Za-z0-9_]*$ entsprechen
lib-tables-add-error-alias-duplicate = Der Alias { $alias } ist bereits deklariert
lib-tables-options-empty = Keine Treffer.
lib-tables-unknown = Unbekannte Tabelle
lib-tables-unknown-detail = Wird in der SQL-Abfrage verwendet, ist aber nicht deklariert. Wählen Sie eine ViewDefinition oder SQL View, oder korrigieren Sie den Namen.
lib-tables-declare = { $name } deklarieren
lib-tables-declare-short = Deklarieren
lib-tables-remove-row = { $alias } entfernen

lib-used-by-heading = Verwendet von
lib-used-by-empty = Wird noch von nichts verwendet.
lib-used-by-export-kind = SQL-Export

lib-columns-heading = Spalten
lib-columns-meta-query = was die Abfrage liefert
lib-columns-meta-view = was die View liefert
lib-columns-empty-query = Führen Sie die Abfrage aus, um ihre Spalten zu sehen.
lib-columns-empty-view = Führen Sie die View aus, um ihre Spalten zu sehen.
lib-columns-col-name = Spalte
lib-columns-col-type = Typ
lib-columns-col-from = Von

## SQL-Export-Seiten (#649, #833)

export-start-failed = Der Export konnte nicht gestartet werden.
export-format = Ausgabeformat
export-start = Export starten

## Erstellungsformular des SQL-Export-Generators (#834)

sql-export-name-placeholder = Monatliche Patienten-Flachdateien
sql-export-subjects-legend = Was möchten Sie exportieren?
sql-export-subjects-heading = Elemente
sql-export-filter-all = Alle
sql-export-filter-view-definitions = ViewDefinitions
sql-export-filter-queries = Abfragen
sql-export-filter-views = Views
sql-export-filter-subjects = Elemente filtern
sql-export-select-all = Alle auswählen
sql-export-col-subject = Element
sql-export-col-kind = Typ
sql-export-col-status = Status
sql-export-selected-count = { $selected } von { $total } ausgewählt
sql-export-format-ndjson-hint = Ein JSON-Objekt pro Zeile. Läuft gut in Pipelines.
sql-export-format-csv-hint = Kopfzeile plus eine Zeile pro Datensatz. Öffnet sich in jeder Tabellenkalkulation.
sql-export-format-json-hint = Ein einzelnes JSON-Array pro Ausgabe. Am einfachsten von Hand zu prüfen.
sql-export-format-parquet-hint = Spaltenorientiert und typisiert. Am besten für Analyse-Engines geeignet.
sql-export-empty-heading = Noch nichts zu exportieren
sql-export-empty-body = Jede gespeicherte ViewDefinition, SQL-Abfrage und SQL-View erscheint hier als exportierbares Element. Legen Sie zuerst eines an.
sql-export-filter-empty = Keine Elemente gefunden

## SQL-Export-Generator — „Eingrenzen" und „Erweitert" (#836)

sql-export-narrow-title = Eingrenzen
sql-export-narrow-meta = optional — leer lassen, um alles zu exportieren
sql-export-field-patients = Patienten
sql-export-field-patients-placeholder = Patienten suchen
sql-export-field-patients-hint = Suchen Sie nach Vorname, Nachname oder exaktem Identifier. Leer lassen, um alle Patienten zu exportieren.
sql-export-field-patients-fallback-placeholder = FHIR-IDs der Patienten
sql-export-field-patients-fallback-hint = Geben Sie exakte logische FHIR-IDs durch Kommas oder Zeilenumbrüche getrennt ein. Leer lassen, um alle Patienten zu exportieren.
sql-export-field-patients-id-only-hint = Suchen Sie nach einer exakten FHIR-ID. Leer lassen, um alle Patienten zu exportieren.
sql-export-field-groups = Gruppen
sql-export-field-groups-placeholder = Gruppen suchen
sql-export-field-groups-hint-r4 = Suchen Sie nach exakter FHIR-ID oder Identifier.
sql-export-field-groups-hint-r5 = Suchen Sie nach Namen, exakter FHIR-ID oder Identifier.
sql-export-field-groups-fallback-placeholder = FHIR-IDs der Gruppen
sql-export-field-groups-fallback-hint = Geben Sie exakte FHIR-IDs oder Identifier durch Kommas oder Zeilenumbrüche getrennt ein.
sql-export-group-options-empty = Keine passenden Gruppen gefunden.
sql-export-field-since = Seit
sql-export-since-all = Gesamter Zeitraum
sql-export-since-day = Letzter Tag
sql-export-since-week = Letzte 7 Tage
sql-export-since-month = Letzte 4 Wochen
sql-export-since-custom = Benutzerdefiniert
sql-export-field-since-custom = Eigener Zeitpunkt
sql-export-since-invalid = Geben Sie einen gültigen FHIR-Zeitpunkt ein, zum Beispiel 2026-08-01T00:00:00Z.
sql-export-patient-invalid = Geben Sie nur gültige logische Patient-IDs ein, getrennt durch Kommas oder Zeilenumbrüche.
sql-export-group-invalid = Geben Sie nur gültige logische Group-IDs ein, getrennt durch Kommas oder Zeilenumbrüche.
sql-export-advanced = Erweitert
sql-export-field-tracking-id = Tracking-ID
sql-export-field-tracking-id-hint = Optionale Kennzeichnung für Ihre eigenen Unterlagen, für jedes Format. Wird in den Exportdetails angezeigt und nach Abschluss als clientTrackingId zurückgegeben.
sql-export-tracking-id-too-long = Die Tracking-ID darf höchstens 200 Zeichen lang sein.
sql-export-field-header = Kopfzeile einschließen
sql-export-field-header-hint = (nur CSV — wird für andere Formate ignoriert)

## Liste der aktiven SQL-Exporte und Auftragskarten (#833)

sql-export-new = Neuer SQL-Export
sql-export-unavailable = Das Storage-Backend hostet keinen Settings-Store; SQL-Exportaufträge können nicht verfolgt werden.
sql-export-none = Noch keine SQL-Exporte. Wählen Sie „Neuer SQL-Export", um einen zu starten.
sql-export-store-error = Der Export wurde gestartet, konnte dieser Liste aber nicht hinzugefügt werden. Auftrags-ID:
sql-export-summary-count = { $count ->
    [one] { $count } Export
   *[other] { $count } Exporte
} · { $running } laufend
sql-export-select-subject = Wählen Sie mindestens ein Element aus.
sql-export-unknown-subject = Ein oder mehrere ausgewählte Elemente sind nicht mehr verfügbar. Aktualisieren Sie die Seite und versuchen Sie es erneut.
sql-export-cancelled-reason = der Server kennt diesen Auftrag nicht mehr
sql-export-status-in-progress = Läuft
sql-export-status-complete = Abgeschlossen
sql-export-status-failed = Fehlgeschlagen
sql-export-status-cancelled = Abgebrochen
sql-export-view-files = Dateien anzeigen
sql-export-cancel = Abbrechen
sql-export-retry = Erneut versuchen
sql-export-run-again = Erneut ausführen
sql-export-remove = Aus der Liste entfernen
sql-export-more-actions = Weitere Aktionen
sql-export-copy-job-id = Auftrags-ID kopieren
sql-export-copied = Kopiert
sql-export-progress-waiting = Warten auf den ersten Statusbericht …
sql-export-writing = Schreibt { $name }
sql-export-subjects-progress = { $total ->
    [one] { $done } von { $total } Element
   *[other] { $done } von { $total } Elementen
}
sql-export-started = gestartet
sql-export-finished-in = fertig in
sql-export-cancelled-at = abgebrochen um
sql-export-status-unavailable = Status nicht verfügbar
sql-export-format-ndjson = NDJSON
sql-export-format-csv = CSV
sql-export-format-json = JSON
sql-export-format-parquet = Parquet
sql-export-subjects-count = { $count ->
    [one] { $count } Element
   *[other] { $count } Elemente
}
sql-export-kind-view-definition = { $count ->
    [one] { $count } ViewDefinition
   *[other] { $count } ViewDefinitions
}
sql-export-kind-sql-query = { $count ->
    [one] { $count } SQL-Abfrage
   *[other] { $count } SQL-Abfragen
}
sql-export-kind-sql-view = { $count ->
    [one] { $count } SQL-View
   *[other] { $count } SQL-Views
}
sql-export-files-count = { $count ->
    [one] { $count } Datei
   *[other] { $count } Dateien
}

## Auftrags-Detailseite (#835)

sql-export-detail-finished = Abgeschlossen
sql-export-detail-failed = Fehlgeschlagen
sql-export-detail-cancelled = Abgebrochen
sql-export-detail-started = Gestartet
sql-export-detail-after = nach
sql-export-failure-subject = Der Export stoppte beim Element
sql-export-failure-generic = Der Export ist fehlgeschlagen:
sql-export-detail-job-heading = Auftrag
sql-export-detail-field-job-id = Auftrags-ID
sql-export-detail-field-format = Format
sql-export-detail-field-started = Gestartet
sql-export-detail-field-duration = Dauer
sql-export-detail-field-subjects = Elemente
sql-export-detail-header-included = mit Kopfzeile
sql-export-detail-header-omitted = ohne Kopfzeile
sql-export-detail-outputs-heading = Ausgabedateien
sql-export-detail-col-output = Ausgabe
sql-export-detail-col-subject = Element
sql-export-detail-col-files = Dateien
sql-export-detail-outputs-empty = Der Auftrag hat keine Ausgabedateien erzeugt.

## #837: Parameterwerte je SQL-Query im SQL-Export-Formular
sql-export-param-count = { $count ->
    [one] { $count } Parameter
   *[other] { $count } Parameter
}
sql-export-param-required = Dieser Wert ist erforderlich.
sql-export-param-type-mismatch = Erwartet wurde ein Wert vom Typ { $type }.
sql-export-param-required-chip = erforderlich
sql-export-toggle-values = Werte ein- oder ausblenden
sql-export-values-missing-one = { $count } Wert fehlt
sql-export-values-missing-other = { $count } Werte fehlen

## partials/sql_parameter_fields.html (#837) — gemeinsam mit dem
## Parameterformular der SQL-Query-Seite
sql-param-default = Standardwert

## Administrative HTS-UI (crates/hts-ui) — Phase-1-Stubs
##
## Schlüssel für die HTS-UI folgen der Konvention
## hts-<seite>-<rolle>-<control>. Diese Stubs decken Base-Layout,
## Seitennavigation und den Dashboard-Platzhalter der Phase-1-Blocker-Slice ab.
## Sie müssen paritätisch zu en/es/main.ftl bleiben.

-hts-app-name = MedWeave Terminologieserver




## Dashboard-Zeilen (visuell verborgen, nur für Screenreader).


## Dashboard-Kacheln.


## Anfragerate-Diagramm der Startseite (Design-Dokument §7.1). Zeigt eine aus
## den kumulativen `/metrics`-Zählern gebildete Rate, die nur erfasst wird,
## solange diese Seite geöffnet ist — daher braucht jeder „nichts zu
## zeichnen“-Zustand einen eigenen Text.


## `status`-Werte aus /health, per Schlüssel übersetzbar.


## Degradiert-Banner (Design-Dokument §7-Kontrakt).


## Dialekt-Chip (Topbar, sitzungsweiter displayLanguage / Accept-Language — §7.1).


## OperationOutcome-Partial (gemeinsam — §7 / §11).


## HTS Slice B — CodeSystem-Browser + Detailansicht mit eingebettetem Workbench
## (Design-Dokument §7.2 + §7.3). Jeder Schlüssel hat ein Pendant in en/es/main.ftl.

## CodeSystem-Statuspillen (Browser-Zeilen und Detail-Kopfzeile).


## CodeSystem-Browserseite.


## Phase 5 — HTS-Suchformular: gemeinsame Zeichenketten (CS / VS / CM).


## CodeSystem-Detailseite.


## $lookup-Formular + Ergebnisbeschriftungen.


## $validate-code-Formular + Ergebnisbeschriftungen.


## $subsumes-Formular + Ergebnisbeschriftungen.


## Geteilte Workbench-Chrome (auch für Slice C/D/E).


## Zusätzlicher Degradiert-Grund für 404 beim CodeSystem-Read (§7.3).


## HTS Slice C — ValueSet-Browser + Detailseite mit $expand-Werkbank
## (design doc §7.4 + §7.4.1). Jeder Schlüssel hat ein Pendant in en/es/main.ftl.

## Statusabzeichen für ValueSet.


## VS-Browser-Seite.


## VS-Detailseite.


## $expand — Formular und Ergebnisse.


## HTS Slice D — ConceptMap-Browser und Detail mit eingebettetem
## $translate-Workbench (Designdokument §7.5). Jeder Schlüssel hat ein
## Pendant in en/es/main.ftl.

## ConceptMap-Status-Pillen.


## CM-Browser-Seite.


## CM-Detailseite.


## $translate-Formular und -Ergebnisse.


## HTS Slice E -- Standalone-Operations-Workbench (design doc s7.6).











## Slice F — Import (§7.7). Erste Uebersetzung; im i18n-Review pruefen
## (# TODO(F): review de).



## Slice G — Diagnose (§7.9). Erste Uebersetzung; im i18n-Review pruefen
## (# TODO(G): review de).






## HTS-Detailseiten -- kompakte Kopfzeile V3 (#551, Slices B/C/D).
## Gemeinsame Beschriftungen für die Chip-Zeile und die Aufklappbox der
## CodeSystem-/ValueSet-/ConceptMap-Detailseiten sowie die Überschriften
## der Ergebnispanels und die beiden Ehrlichkeitshinweise (Baummodus-Pager,
## originMap im Rückwärtsmodus).






## Nur-Bearer-Authentifizierung (#1560): Auth aktiv, keine Browser-Anmeldung konfiguriert
auth-bearer-only = Die Authentifizierung ist auf diesem Server aktiviert, aber keine Browser-Anmeldung ist konfiguriert. Seiten, die die FHIR-API aus dem Browser aufrufen — Ressourcen, Batch / Transaction, gespeicherte Abfragen und Einstellungen — werden mit 401 abgewiesen. Setzen Sie HFS_UI_LOGIN_CLIENT_ID, um die Anmeldung zu aktivieren, oder verwenden Sie die API direkt mit einem Bearer-Token.
auth-admin-scope = Diese Seite verwaltet Mandanten und Massenimport-Übermittlungen für den gesamten Server. Ihre Anmeldung enthält keinen System-Scope mit der nötigen Berechtigung (system/*.r zum Anzeigen, system/*.c zum Anlegen, system/*.d zum Löschen), daher wurde die Anfrage abgelehnt.
auth-admin-tenant-bound = Diese Seite verwaltet Mandanten und Massenimport-Übermittlungen für den gesamten Server. Ihre Anmeldung ist an einen Mandanten gebunden und kann den Server daher unabhängig von ihren Scopes nicht verwalten. Melden Sie sich mit einem Systemkonto ohne Mandanten-Claim an.
auth-unverified-session = Dieser Server konnte das Zugriffstoken Ihrer Anmeldung nicht verifizieren und kann daher nicht feststellen, welchen Mandanten Sie sehen dürfen; diese Seite wurde abgelehnt. Melden Sie sich ab und erneut an; tritt das weiterhin auf, bitten Sie die Administration, die Token-Validierung des Servers zu prüfen (Aussteller, Zielgruppe und Signaturschlüssel).
auth-login-unavailable = Anmeldung fehlgeschlagen: Dieser Server konnte die Anmeldung nicht abschließen. Das Problem liegt beim Server, nicht bei Ihrer Anfrage. Versuchen Sie es gleich noch einmal; tritt das weiterhin auf, bitten Sie die Administration, das Serverprotokoll zu prüfen.
auth-tenant-claim-refused = Ihre Anmeldung ist verifiziert, aber der im Zugriffstoken genannte Mandant kann von diesem Server nicht bedient werden (der Claim ist fehlerhaft oder nennt einen für interne Zwecke reservierten Mandanten); diese Seite wurde daher abgelehnt. Bitten Sie die Administration, den Mandanten-Claim zu prüfen, den Ihr Identitätsanbieter für Ihr Konto ausstellt.
batch-sign-in-required = Dieser Server hat keine Browser-Anmeldung konfiguriert, daher kann diese Seite die Anfrage nicht authentifizieren. Setzen Sie HFS_UI_LOGIN_CLIENT_ID, um Bundles von hier auszuführen.
batch-too-large = Das Bundle ist größer, als dieser Server annimmt. Teilen Sie es in kleinere Bundles auf oder erhöhen Sie HFS_MAX_BODY_SIZE auf dem Server.

## Batch / Transaction: Einfügemodus und clientseitige Prüfungen (p1-ui)
batch-mode-label = Bundle-Eingabe
batch-mode-file = Datei hochladen
batch-mode-paste = JSON einfügen
batch-paste-label = Bundle-JSON
batch-paste-placeholder = Ein batch- oder transaction-Bundle hier einfügen…
batch-paste-hint = Wird beim Tippen geprüft; jedes Problem nennt Zeile und Spalte.
batch-format = Formatieren
batch-format-failed = Beheben Sie zuerst den JSON-Syntaxfehler.
batch-continue = Plan prüfen
batch-check-ok = Keine Probleme gefunden.
batch-check-errors = Fehler
batch-check-warnings = Warnungen
batch-check-by-method = Nach Methode
batch-check-by-type = Nach Ressourcentyp
batch-check-entries = %count% Einträge insgesamt
batch-check-blocked = Beheben Sie die Fehler, um fortzufahren. Warnungen blockieren nicht.
batch-check-at = Zeile %line%, Spalte %col%

## Gemeinsame Bundle-Prüfungen (bundle-check.js). %name%-Platzhalter füllt der Browser.
bundle-check-empty = Noch nichts zu prüfen: Fügen Sie ein Bundle ein oder laden Sie eines hoch.
bundle-check-json-syntax = JSON-Syntaxfehler: %detail%.
bundle-check-json-eof = der Text endet, bevor das JSON vollständig ist
bundle-check-json-unexpected = unerwartetes Zeichen %char%
bundle-check-json-expected = erwartet: %expected%
bundle-check-not-object = Das JSON muss ein einzelnes Ressourcenobjekt sein.
bundle-check-not-bundle = resourceType ist „%found%“; ein batch oder eine transaction muss ein Bundle sein.
bundle-check-missing-type = Bundle.type fehlt: Setzen Sie batch oder transaction.
bundle-check-bad-type = Bundle.type ist „%found%“. Nur batch- und transaction-Bundles können übermittelt werden, denn nur sie tragen für jeden Eintrag eine Anfrage (method und url).
bundle-check-entry-not-array = Bundle.entry muss ein Array sein.
bundle-check-no-entries = Das Bundle hat keine Einträge, es würde also nichts ausgeführt.
bundle-check-entry-not-object = Eintrag %entry% ist kein JSON-Objekt.
bundle-check-no-request = Eintrag %entry% hat keine request: Jeder batch- oder transaction-Eintrag braucht request.method und request.url.
bundle-check-no-method = Eintrag %entry%: request.method fehlt.
bundle-check-bad-method = Eintrag %entry%: request.method „%method%“ ist keines von GET, POST, PUT, PATCH, DELETE, HEAD.
bundle-check-no-url = Eintrag %entry%: request.url fehlt.
bundle-check-bad-url = Eintrag %entry%: Eine %method%-request.url muss wie Type/id aussehen (oder Type?search für ein bedingtes %method%), nicht „%url%“.
bundle-check-no-resource = Eintrag %entry%: Ein %method%-Eintrag braucht eine resource.
bundle-check-no-resource-type = Eintrag %entry%: Die Ressource hat keinen resourceType.
bundle-check-url-type-mismatch = Eintrag %entry%: request.url zielt auf %url_type%, die Ressource ist aber ein(e) %type%.
bundle-check-id-mismatch = Eintrag %entry%: request.url nennt die id „%url_id%“, resource.id ist aber „%id%“.
bundle-check-duplicate-full-url = Eintrag %entry%: fullUrl %fullurl% wird auch von Eintrag %other% verwendet.
bundle-check-unresolved-urn = Eintrag %entry%: Referenz %ref% passt zu keiner fullUrl in dieser Transaktion.
bundle-check-too-large = Das Bundle ist %size% groß, mehr als dieser Server annimmt (%limit%). Teilen Sie es auf oder erhöhen Sie HFS_MAX_BODY_SIZE auf dem Server.

## Validieren ohne Import ($validate): Batch-Seite und Validierungsseite
nav-validate = Validieren
validate-run = Validieren
validate-run-hint = Prüft das Bundle auf dem Server ($validate), ohne etwas zu importieren.
validate-per-entry = Jeden Eintrag einzeln validieren
validate-per-entry-hint = Führt zusätzlich $validate für die Ressource jedes Eintrags gegen ihr eigenes meta.profile aus.
validate-running = Wird validiert…
validate-progress = Eintrag %done% von %total% wird validiert…
validate-result-heading = Validierungsergebnis
validate-heading-bundle = Bundle
validate-heading-resource = Ressource
validate-heading-entries = Einzeln validierte Einträge
validate-verdict-ok = Gültig: keine Fehler oder Warnungen
validate-verdict-errors = Fehler: %errors% · Warnungen: %warnings%
validate-verdict-warnings = Gültig, mit Warnungen: %warnings%
validate-group-error = Fehler
validate-group-warning = Warnungen
validate-group-information = Informationen
validate-sev-fatal = Schwerwiegend
validate-sev-error = Fehler
validate-sev-warning = Warnung
validate-sev-information = Information
validate-col-severity = Schweregrad
validate-col-location = Ort
validate-col-code = Code
validate-col-message = Meldung
validate-entry-label = Eintrag %n% (%name%)
validate-entry-label-bare = Eintrag %n%
validate-request-failed = Die Validierungsanfrage ist fehlgeschlagen (%detail%).
validate-page-heading = Validieren
validate-page-lede = Prüfen Sie eine beliebige Ressource oder ein Bundle gegen die FHIR-Regeln und die Profile, die dieser Server kennt, ohne etwas zu speichern.
validate-input = Ressource
validate-input-label = Ressourcen- oder Bundle-JSON
validate-input-placeholder = Eine FHIR-Ressource oder ein Bundle einfügen…
validate-profile = Profil (optional)
validate-profile-placeholder = z. B. https://twcore.mohw.gov.tw/ig/twcore/StructureDefinition/Patient-twcore
validate-profile-hint = Eine kanonische StructureDefinition-URL; die Liste bietet die auf diesem Server gespeicherten Profile an. Das eigene meta.profile der Ressource wird immer mitgeprüft.
validate-profiles-loaded = %count% Profile verfügbar

## FHIR package (IG) management (/ui/packages)
nav-packages = IG-Pakete
packages-title = IG-Pakete
packages-lede = FHIR-Implementierungsleitfäden (npm-Pakete) installieren, aktualisieren und entfernen. Profile und andere Konformitätsressourcen kommen auf diesen Server, Terminologie auf den Terminologieserver.
packages-disabled = Die Paketverwaltung ist ausgeschaltet. Setzen Sie HFS_ADMIN_UI=true auf dem Server, um hier Pakete zu installieren und zu entfernen.
packages-back = Zurück zu den IG-Paketen
packages-tabs-label = Paketansichten
packages-tab-installed = Installiert
packages-tab-market = Marktplatz
packages-tab-upload = .tgz hochladen
packages-status-registry = Registry
packages-status-terminology = Terminologieserver
packages-status-cache = Paket-Cache
packages-registry-public = packages.fhir.org (Ausweichquelle packages2.fhir.org)
packages-registry-mirror = Spiegel: %urls%
packages-registry-off = Aus — nur Uploads und zwischengespeicherte Pakete
packages-terminology-none = Nicht konfiguriert — Terminologie wird auf diesem Server gespeichert
packages-installed-search = Installierte Pakete durchsuchen…
packages-col-name = Paket
packages-col-version = Version
packages-col-fhir = FHIR
packages-col-installed = Installiert
packages-col-resources = Ressourcen
packages-col-dependencies = Abhängigkeiten
packages-col-status = Status
packages-installed-count = Installierte Pakete: %count%
packages-state-installed = installiert
packages-state-installing = wird installiert
packages-state-failed = fehlgeschlagen
packages-state-cancelled = abgebrochen
packages-explicit = angefordert
packages-dependency-of = Abhängigkeit
packages-jobs-empty = Seit dem Serverstart gab es keine Paketaufträge.
packages-job-plan = Vorschau (nicht installiert)
packages-job-install = Installation
packages-job-uninstall = Entfernen
packages-job-queued = wartet
packages-job-running = läuft
packages-job-succeeded = fertig
packages-job-completed-with-errors = fertig mit Fehlern
packages-job-failed = fehlgeschlagen
packages-job-cancelled = gestoppt
packages-market-search = Leitfäden nach Name, Titel oder Herausgeber suchen…
packages-filter-category = Kategorie
packages-filter-country = Land
packages-filter-authority = Herausgeber
packages-filter-fhir = FHIR-Version
packages-market-count = Leitfäden: %count%
packages-market-unavailable = Der Marktplatz-Index ist nicht verfügbar: %detail%
packages-market-empty = Keine Leitfäden passen zu diesen Filtern.
packages-installed-versions = Installiert: %versions%
packages-install = Installieren…
packages-install-name = Paketname
packages-install-name-placeholder = z. B. hl7.fhir.us.core
packages-install-version = Version
packages-install-version-latest = Neueste
packages-install-version-hint = Die Versionen stammen aus der Registry; ist sie aus, aus dem Paket-Cache.
packages-upload-drop = FHIR-Paket (.tgz) hier ablegen
packages-upload-browse = oder klicken, um eine Datei zu wählen
packages-upload-hint = Funktioniert offline: Das Archiv wird geprüft (Pfade, Größen, Manifest) und im Paket-Cache des Servers abgelegt. Ist die Registry aus, laden Sie auch die Abhängigkeiten hoch oder überspringen Sie sie im Plan.
packages-upload-reading = %name% wird hochgeladen…
packages-upload-failed = Hochladen fehlgeschlagen: %detail%
packages-wizard-heading = %package% installieren
packages-wizard-steps = Installationsschritte
packages-step-options = Optionen
packages-step-progress = Fortschritt
packages-step-result = Ergebnis
packages-wizard-planning = Abhängigkeiten werden aufgelöst und Pakete gelesen…
packages-tree-lede = Das Paket und alles, was es benötigt. Die FHIR-Kerndefinitionen sind in diesen Server eingebaut und werden nie importiert.
packages-action-install = installieren
packages-action-reinstall = neu installieren
packages-action-upgrade = Aktualisierung von %from%
packages-action-satisfied = bereits installiert (%by%)
packages-action-embedded = im Server eingebaut
packages-action-skipped = übersprungen
packages-action-missing = nicht gefunden
packages-skip-dependency = Überspringen
packages-counts-hfs = %count% Ressourcen auf diesen Server
packages-counts-hts = %count% auf den Terminologieserver
packages-counts-examples = %count% Beispiele übersprungen
packages-conflict-adopts = %count% bereits gespeichert, identisch (übernommen)
packages-conflict-overwrites-unmanaged = %count% überschreiben eine Ressource ohne Paket (bleibt beim Entfernen erhalten)
packages-conflict-shared = %count% mit einem anderen Paket geteilt
packages-conflict-replaces-version = %count% ersetzen die installierte Version
packages-conflict-renamed = %count% erhalten eine Id mit Versionssuffix
packages-conflict-renamed-clash = %count% teilen die Id mit einer anderen Ressource und erhalten eine neue Id
packages-plan-totals = Zu installierende Pakete: %packages% · Ressourcen auf diesen Server: %hfs% · auf den Terminologieserver: %hts%
packages-plan-warning = Hinweis: %detail%
packages-plan-failed = Der Plan konnte nicht erstellt werden: %detail%
packages-plan-package-error = %package%: %detail%
packages-opt-examples = Beispielressourcen einschließen
packages-opt-examples-hint = Beispiele (package/example/ oder vom IG als Beispiel markiert) werden standardmäßig nicht importiert.
packages-opt-dependencies = Abhängigkeiten installieren
packages-opt-mode = Wenn eine andere Version installiert ist
packages-opt-mode-upgrade = Aktualisieren: Die neue Version ersetzt sie
packages-opt-mode-side = Nebeneinander: Beide behalten (kollidierende Ids erhalten ein Versionssuffix)
packages-opt-policy = Versionen der Abhängigkeiten
packages-opt-policy-newer = Eine installierte neuere Version erfüllt eine Abhängigkeit (empfohlen)
packages-opt-policy-exact = Genau die Versionen installieren, die jedes Paket nennt
packages-opt-terminology = Terminologie (CodeSystem, ValueSet, ConceptMap)
packages-opt-terminology-auto = Der Terminologieserver (dieser Server, wenn keiner konfiguriert ist)
packages-opt-terminology-hfs = Nur dieser Server
packages-opt-terminology-both = Beide
packages-next = Weiter
packages-back-step = Zurück
packages-cancel = Abbrechen
packages-stop = Installation abbrechen
packages-close = Schließen
packages-progress-packages = Paket %done% von %total%
packages-progress-resources = %done% von %total% Ressourcen
packages-col-type = Ressourcentyp
packages-col-written = Geschrieben
packages-col-failed = Fehlgeschlagen
packages-col-skipped = Übersprungen
packages-log = Protokoll
packages-result-ok = Installation ohne Fehler abgeschlossen. Installierte Pakete: %count%.
packages-result-ok-skipped = Installation ohne Fehler abgeschlossen. Installierte Pakete: %count% · übersprungen: %skipped% (unten erklärt).
packages-result-retry = Erneuter Versuch von %job%: %count% Pakete erneut versucht.
packages-plan-blocked = Dieses Paket kann nicht in diesen Endpunkt installiert werden.
packages-result-errors = Installation abgeschlossen. Installierte Pakete: %count% · Fehler: %errors%.
packages-result-failed = Die Installation ist fehlgeschlagen: %detail%
packages-result-cancelled = Gestoppt. Bisher Geschriebenes ist dem Paket zugeordnet; entfernen Sie es zum Aufräumen.
packages-errors-heading = Probleme und übersprungene Einträge
packages-col-package = Paket
packages-col-resource = Ressource
packages-col-message = Meldung
packages-download-report = Bericht herunterladen (JSON)
packages-view-installed = Installierte Pakete anzeigen
packages-reindex-label = Neuaufbau des Suchindex
packages-reindex-progress = %done% / %total%
packages-reindex-done = Suchindex neu aufgebaut: %count% Ressourcen (%duration%)
packages-reindex-done-errors = %errors% Ressourcen konnten nicht indiziert werden; Details im Serverprotokoll.
packages-reindex-cancelled = Der Neuaufbau des Suchindex wurde nach %done% von %total% Ressourcen abgebrochen.
packages-reindex-running-elsewhere = Auf diesem Endpunkt läuft bereits ein Neuaufbau des Suchindex; sein Fortschritt wird im Seitenkopf angezeigt.
packages-reindex-head = Index neu aufbauen (%count% Typen)
packages-reindex-head-one = Index neu aufbauen (1 Typ)
packages-reindex-why = Warum der Suchindex neu aufgebaut werden muss
packages-reindex-running = Index wird neu aufgebaut
packages-reindex-pop-title = %count% Ressourcen brauchen einen Neuaufbau des Suchindex
packages-reindex-pop-text = Sie wurden vor diesen SearchParameter-Änderungen gespeichert; Suchen nach den geänderten Parametern finden sie erst nach dem Neuaufbau.
packages-reindex-pop-count = %count% Ressourcen
packages-reindex-reason-added = %who%: %count% SearchParameter hinzugefügt (%codes%)
packages-reindex-reason-changed = %who%: %count% SearchParameter geändert (%codes%)
packages-reindex-reason-removed = %who%: %count% SearchParameter entfernt (%codes%)
packages-reindex-reason-direct = Direkt geschrieben
packages-reindex-reason-upgrade = Server-Upgrade: Die Suchindizierung hat sich geändert (%codes%)
packages-reindex-sp-notice = Diese Installation hat %count% SearchParameter hinzugefügt. Vorhandene Daten brauchen einen Neuaufbau des Suchindex, bevor diese Parameter sie finden – „Index neu aufbauen“ im Seitenkopf.
packages-reindex-sp-notice-go = Zu „Index neu aufbauen“
packages-reindex-detail-notice = %count% SearchParameter dieses Pakets gelten noch nicht für die vorhandenen Daten: Der Suchindex des Endpunkts muss neu aufgebaut werden.
packages-reindex-detail-go = Auf IG-Pakete neu aufbauen
packages-job-reindex = Index-Neuaufbau
packages-job-interrupted = unterbrochen
packages-reindex-scope-all = Ganzer Endpunkt
packages-reindex-scope-more = %types% …(+%more%)
packages-reindex-started-by = Gestartet von %who%
packages-reindex-by-server = Vom Server gestartet
packages-reindex-view-job = Auftrag ansehen
packages-reindex-cancel = Abbrechen
packages-reindex-cancel-requested = Neuaufbau des Suchindex wird abgebrochen: er stoppt nach der aktuellen Seite.
packages-reindex-cancel-failed = Der Neuaufbau konnte nicht abgebrochen werden: %detail%
packages-reindex-job-title = Neuaufbau des Suchindex
packages-reindex-not-found = Dieser Neuaufbau-Auftrag existiert nicht mehr.
packages-reindex-fact-scope = Umfang
packages-reindex-fact-mode = Gestartet als
packages-reindex-fact-started-by = Gestartet von
packages-reindex-fact-created = Erstellt
packages-reindex-fact-finished = Beendet
packages-reindex-fact-duration = Dauer
packages-reindex-fact-resources = Ressourcen
packages-reindex-fact-entries = Indexeinträge
packages-reindex-fact-errors = Fehler
packages-reindex-fact-cancelled-by = Abgebrochen von
packages-reindex-fact-id = Auftrags-ID
packages-reindex-mode-whole = Ganzer Endpunkt
packages-reindex-mode-pending = Ausstehende Typen (Index neu aufbauen)
packages-reindex-mode-types = Benannte Typen
packages-reindex-mode-resources = Benannte Ressourcen (Wiederholung)
packages-reindex-mode-range = ID-Bereich
packages-reindex-mode-since = Aktualisiert seit
packages-reindex-mode-clear = Nur leeren
packages-reindex-mode-metadata = Nur Suchmetadaten
packages-reindex-mode-automatic = Automatisch (nach einem Bulk-Submit)
packages-reindex-types-title = Nach Ressourcentyp
packages-reindex-col-type = Typ
packages-reindex-col-status = Status
packages-reindex-col-resources = Ressourcen
packages-reindex-col-entries = Einträge
packages-reindex-col-errors = Fehler
packages-reindex-col-duration = Dauer
packages-reindex-type-pending = nicht erreicht
packages-reindex-type-running = läuft
packages-reindex-type-completed = fertig
packages-reindex-type-failed = fehlgeschlagen
packages-reindex-type-cancelled = abgebrochen
packages-reindex-cleared-title = Ausstehende Typen
packages-reindex-cleared-all = Alle Ressourcentypen des Endpunkts gelten jetzt als aktuell.
packages-reindex-cleared-types = Nicht mehr ausstehend: %types%
packages-reindex-cleared-none = Nichts wurde als aktuell vermerkt: die abgedeckten Typen stehen weiter aus.
packages-reindex-cleared-partial = Dieser Auftrag baute nur einen Teil seiner Typen neu auf und ändert nichts an den ausstehenden.
packages-reindex-cleared-running = Typen gelten als aktuell, wenn der Neuaufbau endet.
packages-reindex-errors-omitted = %count% weitere Fehler sind gezählt, aber nicht aufgeführt.
packages-request-failed = Anfrage fehlgeschlagen: %detail%
packages-sign-in = Melden Sie sich mit einem Administratorkonto an, um Pakete zu verwalten.
packages-detail-loading = Wird geladen…
packages-detail-not-installed = %package% ist nicht installiert.
packages-meta-canonical = Canonical
packages-meta-fhir = FHIR-Versionen
packages-meta-source = Quelle
packages-meta-sha1 = SHA-1
packages-meta-verified = mit der Registry abgeglichen
packages-meta-installed-at = Installiert
packages-meta-requested-by = Angefordert von
packages-meta-status = Status
packages-detail-dependencies = Abhängigkeiten
packages-detail-no-dependencies = Keine Abhängigkeiten.
packages-detail-dependents = Benötigt von
packages-detail-no-dependents = Kein installiertes Paket hängt von diesem ab.
packages-dep-embedded = eingebaut
packages-dep-skipped = übersprungen
packages-dep-missing = nicht installiert
packages-detail-resources = Ressourcen
packages-detail-resources-count = Ressourcen: %count%
packages-target-hfs = dieser Server
packages-target-hts = Terminologieserver
packages-res-shared = auch in %packages%
packages-res-preexisting = existierte vor der Installation (bleibt beim Entfernen erhalten)
packages-col-id = Id
packages-col-url = Canonical
packages-col-where = Gespeichert in
packages-col-note = Hinweis
packages-upgrade = Aktualisieren…
packages-upgrade-to = Auf %version% aktualisieren
packages-remove = Entfernen…
packages-remove-title = %package% entfernen
packages-remove-lede = Löscht die Ressourcen, die nur dieses Paket mitgebracht hat, meldet seine Profile ab und entfernt seine Terminologie vom Terminologieserver. Mit anderen Paketen geteilte oder schon vorher vorhandene Ressourcen bleiben.
packages-remove-blocked = Es kann nicht entfernt werden, solange diese Pakete davon abhängen: %packages%.
packages-remove-confirm = Geben Sie %name% zur Bestätigung ein
packages-remove-submit = Paket entfernen
packages-removing = Wird entfernt…
packages-removed = Entfernt: %deleted% Ressourcen gelöscht, %kept% behalten.


## Terminology management (HTS_ADMIN_UI): inventory, delete, jobs, archive import

## Administrator sign-in (HFS_ADMIN_PASSWORD / HTS_ADMIN_PASSWORD), shared by
## both consoles: /ui/admin/login and /ui/hts/login.
admin-login-title = Administrator-Anmeldung
admin-login-lede = Pakete installieren, Mandanten verwalten, Terminologie importieren und die übrigen Verwaltungsseiten erfordern das Administratorpasswort.
admin-login-user = Benutzername
admin-login-password = Passwort
admin-login-submit = Anmelden
admin-login-invalid = Benutzername oder Passwort falsch.
admin-login-throttled = Zu viele fehlgeschlagene Versuche von Ihrer Adresse. Versuchen Sie es in { $minutes } Minuten erneut.
admin-login-cross-site = Das Anmeldeformular muss von dieser Website gesendet werden. Laden Sie die Seite neu und versuchen Sie es erneut.
admin-login-locked = Die Verwaltung ist gesperrt: Für diesen Server ist kein Administratorpasswort festgelegt. Setzen Sie { $var } (oder { $var }_FILE) und starten Sie ihn neu.
admin-user-hint = Administrator

## Navigation between and within the consoles (UI/UX review §4.2): the
## topbar product switcher both consoles share, and the breadcrumb trail.
product-switch-label = Konsole wechseln
product-switch-fhir = FHIR-Server
product-switch-terminology = Terminologie
product-switch-new-tab = Öffnet in einem neuen Tab
breadcrumb-label = Pfadnavigation
editor-new-title = Neue Ressource: { $type }
editor-crumb-new = Neu
history-heading-for = Verlauf · { $subject }
history-crumb = Verlauf
tenants-default-tag = Standard
tenants-default-hint = Der Standardmandant des Servers: Anfragen ohne Mandantenangabe landen hier, daher kann er nicht gelöscht werden.
tenants-error-delete-default = „{ $id }" ist der Standardmandant des Servers und kann hier nicht abgemeldet werden.
tenants-delete-title = Mandant „{ $id }" abmelden?
tenants-delete-impact = { $count ->
    [one] Mandant „{ $id }" enthält eine Ressource.
   *[other] Mandant „{ $id }" enthält { $count } Ressourcen.
    } Beim Abmelden wird er aus dem Mandantenregister entfernt; die gespeicherten Daten bleiben erhalten, sofern sie nicht über die API bereinigt werden.
tenants-delete-type-id = Zur Bestätigung { $id } eingeben
tenants-delete-submit = Abmelden
batch-connection-dropped = Die Verbindung wurde geschlossen, bevor der Server geantwortet hat. Falls Ihre Sitzung abgelaufen ist, melden Sie sich erneut an; das Bundle kann auch größer sein, als dieser Server annimmt.

# SQL Library selection and unavailable collection states (#1884).
sql-library-select-title = Abfrage oder Ansicht auswählen
sql-library-select-lede = Wählen Sie einen Eintrag aus der Liste oder erstellen Sie einen neuen.
sql-library-unavailable-title = Die Auswahl ist nicht verfügbar
sql-library-unavailable-lede = Die verfügbaren Abfragen und Ansichten konnten nicht überprüft werden.


# Console redesign: sidebar blocks and route tabs (REDESIGN.md §5)
nav-route-tabs = Seiten dieses Bereichs
rail-show-empty = Leere zeigen
activity-jobs = Aufträge
activity-idle = Keine Aufträge aktiv
activity-running = { $count ->
    [one] 1 Auftrag läuft
   *[other] { $count } Aufträge laufen
}
activity-detail = Laufende Terminologie-Importe: { $imports } · Synchronisationen: { $syncs } · Validierungsläufe: { $scans }

## Bereitstellungsfortschritt eines duplizierten Endpunkts (src/manager/provisioning.rs)
activity-detail-provisioning = Endpunkte in Bereitstellung: { $count }
activity-provisioning-one = { $endpoint } wird bereitgestellt · { $percent } %
activity-detail-packages = IG-Paket-Aufträge: { $count }
activity-detail-reindex = Neuaufbauten des Suchindex: { $count }
activity-reindex-one = Suchindex wird neu aufgebaut · { $endpoint }
activity-package-one = Paketauftrag läuft · { $endpoint }
prov-title = Bereitstellung
prov-queued = Wartet auf einen Worker
prov-running = Kopiert
prov-complete = Bereit
prov-failed = Bereitstellung fehlgeschlagen
prov-cancelled = Bereitstellung abgebrochen
prov-resuming = Fortgesetzt (Versuch { $attempt }) ·
prov-phase-preparing = Vorbereitung
prov-phase-settings = Einstellungen werden kopiert
prov-phase-resources = Ressourcen werden kopiert
prov-phase-history = Historie wird kopiert
prov-phase-search-index = Suchindex wird kopiert
prov-phase-full-text = Volltextindex wird kopiert
prov-phase-packages = Pakete werden kopiert
prov-phase-finalizing = Kopie wird abgeschlossen
prov-phase-validation = Profile werden registriert
prov-phase-catch-up = Neue Änderungen werden nachgezogen
prov-phase-enabling = Wird aktiviert
prov-state-pending = Ausstehend
prov-state-running = Läuft
prov-state-done = Fertig
prov-state-skipped = Übersprungen
prov-state-failed = Fehlgeschlagen
prov-unit-resources = Ressourcen
prov-unit-rows = Zeilen
prov-eta-sec = { $n ->
    [one] Noch etwa 1 Sekunde
   *[other] Noch etwa { $n } Sekunden
}
prov-eta-min = { $n ->
    [one] Noch etwa 1 Minute
   *[other] Noch etwa { $n } Minuten
}
prov-eta-unknown = Restzeit wird geschätzt…
prov-started = Gestartet { $at }
prov-retry = Erneut versuchen
prov-target-holds-data = Mandant { $tenant } enthält noch übrig gebliebene Daten (vermutlich eines gelöschten Endpunkts), daher wurde nichts kopiert. Übrige Daten löschen und erneut versuchen.
prov-purge-retry = Reste löschen und wiederholen
prov-purge-retry-confirm = Alles im Mandanten { $tenant } endgültig löschen und erneut kopieren? Dies kann nicht rückgängig gemacht werden.
prov-delete = Endpunkt löschen
prov-cancel = Kopie abbrechen
prov-cancel-confirm = Kopie abbrechen? Bereits Kopiertes wird verworfen; der Endpunkt bleibt in Bereitstellung, bis Sie es erneut versuchen oder ihn löschen.
prov-phases = Phasen der Bereitstellung
prov-types = { $count ->
    [one] 1 Ressourcentyp
   *[other] { $count } Ressourcentypen
}

## List-and-editor workspace (hm/vd-layout): rail toggle, quick switcher, editor/form split.
ws-rail-collapse = Liste einklappen
ws-rail-expand = Liste anzeigen
ws-switch-vd = View-Definition wechseln
ws-switch-lib = Zu einem anderen Eintrag wechseln
ws-switch-filter = Nach Name filtern
ws-switch-none = Keine Treffer
ws-switch-more = Vollständige Liste öffnen
ws-pane-label = Editor-Layout
ws-pane-json = JSON
ws-pane-both = Beide
ws-pane-form = Formular
ws-split-label = Breite von Editor und Formular ändern
sb-collapse = Seitenleiste einklappen
sb-expand = Seitenleiste ausklappen
sb-collapsed = Seitenleiste eingeklappt
sb-expanded = Seitenleiste ausgeklappt

## Validation scan (crates/ui/src/validation_scan.rs)
nav-validation-scan = Validierungslauf
vscan-title = Validierungslauf
vscan-lede = Prüfen Sie jede bereits gespeicherte Ressource dieses Endpunkts genau so, wie der Modus „Erzwingen“ es täte, bevor Sie ihn einschalten.
vscan-validate-one = Eine Ressource validieren
vscan-endpoint-settings = Validierungseinstellungen
vscan-unavailable-title = Validierungsläufe sind nicht verfügbar
vscan-unavailable = Validierungsläufe benötigen die Endpunktverwaltung (HFS_MANAGER=on).
vscan-start-title = Lauf starten
vscan-types = Ressourcentypen
vscan-types-hint = Lassen Sie alle Kästchen leer, um alle Typen zu prüfen.
vscan-types-text-hint = Ressourcentypen durch Kommas getrennt; leer lassen, um alle zu scannen.
vscan-types-total = Insgesamt { $total } aktuelle Ressourcen.
vscan-advanced = Tempolimits
vscan-defaults = Servervorgaben:
vscan-concurrency = Gleichzeitig validierte Ressourcen
vscan-rate = Ressourcen pro Sekunde
vscan-rate-hint = 0 bedeutet ohne Limit. Auf einem ausgelasteten Endpunkt niedrig halten.
vscan-one-active = Dieser Endpunkt hat bereits einen aktiven Lauf. Setzen Sie ihn fort oder brechen Sie ihn zuerst ab.
vscan-needs-admin = Läufe starten, pausieren und abbrechen erfordert die Administratorrolle auf diesem Endpunkt.
vscan-start = Lauf starten
vscan-settings-title = Validator-Einstellungen
vscan-settings-lede = Der Lauf wendet an, was der Modus „Erzwingen“ auf einen Schreibvorgang an diesem Endpunkt anwenden würde.
vscan-setting-scan-as = Validiert als
vscan-setting-scan-as-value = Erzwingen (Fehler zählen als ungültig)
vscan-setting-mode = Aktueller Modus
vscan-setting-inherited = { $value } (Servereinstellung)
vscan-setting-terminology = Terminologieprüfung
vscan-setting-terminology-server = Terminologieserver
vscan-setting-stored-profiles = Gespeicherte Profile
vscan-setting-required-profiles = Pflichtprofile
vscan-setting-meta-profiles = meta.profile-Angaben
vscan-setting-fhir-version = FHIR-Version
vscan-yes = Ja
vscan-no = Nein
vscan-none = Keine
vscan-unlimited = ohne Limit
vscan-limits = { $concurrency } gleichzeitig · { $rate } pro Sekunde · { $page } pro Seite
vscan-limits-label = Grenzen
vscan-started-by = Gestartet von
vscan-none-yet-title = Noch kein Lauf
vscan-none-yet = Starten Sie einen Lauf, um zu sehen, wie viele gespeicherte Ressourcen der Modus „Erzwingen“ beim Aktualisieren ablehnen würde.
vscan-state-queued = Wartend
vscan-state-running = Läuft
vscan-state-paused = Pausiert
vscan-state-completed = Abgeschlossen
vscan-state-failed = Fehlgeschlagen
vscan-state-cancelled = Abgebrochen
vscan-progress = { $scanned } von { $planned } Ressourcen
vscan-progress-planning = Ressourcen werden gezählt…
vscan-verdict-safe = „Erzwingen“ kann eingeschaltet werden: 0 ungültig von { $total }.
vscan-verdict-unsafe = „Erzwingen“ noch nicht einschalten: { $invalid } ungültig von { $total }.
vscan-verdict-partial = Bisher: { $invalid } ungültig von { $total } geprüften.
vscan-pause = Pausieren
vscan-resume = Fortsetzen
vscan-cancel = Lauf abbrechen
vscan-cancel-confirm = Diesen Lauf abbrechen? Die bisherigen Zählungen bleiben erhalten.
vscan-pausing = Pausiert nach der aktuellen Seite…
vscan-cancelling = Bricht nach der aktuellen Seite ab…
vscan-run-settings = Einstellungen dieses Laufs
vscan-by-type = Nach Ressourcentyp
vscan-by-issue = Nach Problem
vscan-col-type = Typ
vscan-col-scanned = Geprüft
vscan-col-invalid = Ungültig
vscan-col-warnings = Nur Warnungen
vscan-col-severity = Schweregrad
vscan-col-code = Code
vscan-col-path = Pfad
vscan-col-resources = Ressourcen
vscan-col-example = Beispiel
vscan-col-started = Gestartet
vscan-col-state = Status
vscan-col-result = Ergebnis
vscan-occurrences = { $count } Vorkommen
vscan-no-issues = Keine Probleme.
vscan-issues-more = { $count } weitere nicht angezeigt.
vscan-failures-dropped = Die Liste enthält { $kept } fehlerhafte Ressourcen; { $dropped } weitere sind gezählt, aber nicht aufgeführt.
vscan-failures = Fehlerhafte Ressourcen
vscan-failures-total = { $total } fehlerhafte Ressourcen · Seite { $page } von { $pages }
vscan-filter-any = Alle
vscan-filter-apply = Filtern
vscan-filter-clear = Filter löschen
vscan-errors = { $n ->
    [one] { $count } Fehler
   *[other] { $count } Fehler
}
vscan-warnings = { $n ->
    [one] { $count } Warnung
   *[other] { $count } Warnungen
}
vscan-no-failures = Keine fehlerhaften Ressourcen.
vscan-pages = Seiten der fehlerhaften Ressourcen
vscan-prev = Zurück
vscan-next = Weiter
vscan-history = Läufe dieses Endpunkts
vscan-history-verdict = { $invalid } ungültig von { $total }
vscan-hint-last = Letzter Validierungslauf ({ $date }): { $invalid } ungültig von { $total }.
vscan-hint-none = Noch kein Validierungslauf: gespeicherte Ressourcen, die die Validierung nicht bestehen, werden bei „Erzwingen“ beim Aktualisieren abgelehnt.
vscan-hint-run = Prüfen Sie den gespeicherten Bestand, bevor Sie „Erzwingen“ einschalten.
vscan-hint-open = Validierungslauf öffnen
vscan-exclude-legend = Was übersprungen wird
vscan-exclude-packages = IG-Paketressourcen und eingebaute Definitionen überspringen
vscan-exclude-packages-hint = Konformitätsressourcen und Beispiele, die ein installiertes Paket geschrieben hat, und die Suchparameter und Compartment-Definitionen, die der Server aus der FHIR-Spezifikation lädt, sind keine Daten dieses Endpunkts; ihre eigenen Mängel würden das Ergebnis überdecken.
vscan-exclude-audit = AuditEvent überspringen
vscan-exclude-audit-hint = Der Server schreibt Audit-Ereignisse und ändert sie nie, daher kann Enforce sie nicht betreffen. Wird AuditEvent oben ausgewählt, wird es trotzdem geprüft.
vscan-exclude-packages-short = Paket- und eingebaute Ressourcen überspringen
vscan-exclude-audit-short = Ohne AuditEvent
vscan-col-skipped = Übersprungen (Paket / eingebaut)
vscan-skipped-packages = { $n ->
    [one] { $count } Paket- oder eingebaute Ressource übersprungen
   *[other] { $count } Paket- oder eingebaute Ressourcen übersprungen
}
vscan-skipped-audit = { $n ->
    [one] { $count } AuditEvent übersprungen
   *[other] { $count } AuditEvents übersprungen
}
vscan-settings-label = Validator:
vscan-tabs-label = Scan-Ergebnisse
vscan-history-tab = Verlauf
vscan-group-errors = Fehler
vscan-group-warnings = Warnungen
vscan-group-info = Hinweise
vscan-group-kinds = { $count ->
    [one] { $count } Problemart
   *[other] { $count } Problemarten
}
vscan-show-more = Alles anzeigen
vscan-kpi-of = von { $planned } geplant
vscan-kpi-invalid-sub = Von Enforce beim Update abgelehnt
vscan-kpi-warnings-sub = Gültig, mit Warnungen
vscan-kpi-skipped = Übersprungen
vscan-kpi-skipped-sub = Paket- und eingebaute Ressourcen, AuditEvents
vscan-types-show-all = Alle { $count } Typen anzeigen
vscan-types-only-findings = Nur Typen mit Befunden
vscan-types-all-clean = Alle gescannten Typen sind fehlerfrei.
vscan-types-hidden = { $count ->
    [one] { $count } Typ ohne Befund ist ausgeblendet.
   *[other] { $count } Typen ohne Befund sind ausgeblendet.
}

## Shared typed FHIR inputs (assets/fhir-inputs.js)
fhir-input-invalid-integer = Geben Sie eine ganze Zahl ein.
fhir-input-invalid-decimal = Geben Sie eine Zahl ein, z. B. 1.50.
fhir-input-invalid-date = Verwenden Sie JJJJ, JJJJ-MM oder JJJJ-MM-TT.
fhir-input-invalid-datetime = Verwenden Sie JJJJ, JJJJ-MM, JJJJ-MM-TT oder JJJJ-MM-TTThh:mm:ss mit Zeitzone.
fhir-input-invalid-instant = Verwenden Sie JJJJ-MM-TTThh:mm:ss.sss mit Zeitzone.
fhir-input-invalid-time = Verwenden Sie hh:mm:ss.
fhir-input-invalid-uri = Ein URI darf keine Leerzeichen enthalten.
fhir-input-invalid-url = Geben Sie eine absolute URL ein, z. B. https://example.org/x.
fhir-input-invalid-canonical = Geben Sie eine kanonische URL ein, optional mit |Version.
fhir-input-invalid-reference = Verwenden Sie Typ/id, eine absolute URL oder #enthaltene-id.
fhir-input-blank = Geben Sie einen Wert ein oder entfernen Sie das Feld.
fhir-input-too-long = Höchstens { $max } Zeichen.
fhir-input-below-min = Muss mindestens { $min } sein.
fhir-input-above-max = Darf höchstens { $max } sein.
fhir-input-below-min-exclusive = Muss größer als { $min } sein.
fhir-input-above-max-exclusive = Muss kleiner als { $max } sein.
fhir-input-not-in-list = Wählen Sie einen Wert aus der Liste.
fhir-input-no-matches = Keine Treffer.
fhir-input-type-to-search = Zum Suchen tippen …
fhir-input-searching = Suche …
fhir-input-unavailable = Werteliste nicht verfügbar – geben Sie einen Code ein.
fhir-input-too-many = { $shown } von { $total } angezeigt – zum Eingrenzen tippen.
fhir-input-max-items = Höchstens { $max } ausgewählt.
fhir-input-use-typed = „{ $text }“ verwenden
fhir-input-remove-chip = { $label } entfernen

## Resource editor typed controls (hm/editor-smart-inputs)
editor-switch-unset = nicht gesetzt
editor-date-pick = Datum wählen
editor-date-day = Datum
editor-date-precision = Genauigkeit
editor-date-precision-day = Tag (JJJJ-MM-TT)
editor-date-precision-month = Monat (JJJJ-MM)
editor-date-precision-year = Jahr (JJJJ)
editor-date-time = Uhrzeit
editor-date-datetime = Datum und Uhrzeit
editor-date-zone = Zeitzone
editor-date-apply = Übernehmen
editor-choose-code = Auswählen …
editor-code-not-listed = nicht in der Werteliste
editor-search-or-type = Suchen oder eingeben …
editor-quantity-value = Wert
editor-quantity-unit = Einheit
editor-multi-add = Code hinzufügen …
editor-max-chars = ≤ { $max } Zeichen
editor-profile = Profil
editor-show-all = Alle Elemente anzeigen
editor-server-checking = Prüfung auf dem Server …
editor-server-ok = Serverprüfung bestanden
editor-server-issues = Server: { $count } Probleme
editor-server-title = Servervalidierung (was beim Speichern geprüft wird)
editor-server-unavailable = Serverprüfung nicht verfügbar
editor-confirm-switch-type = Zu einem anderen Typ wechseln? Der aktuelle Wert wird entfernt.
editor-show-fields = Felder anzeigen
editor-hide-fields = Felder ausblenden
editor-invalid-fields = Korrigieren Sie die markierten Felder vor dem Speichern.
editor-required-hint = Pflichtfeld (min. 1)
editor-help = Über dieses Feld
editor-help-cardinality = Kardinalität
editor-help-required = Pflicht
editor-help-binding = Bindung
editor-help-range = Bereich
editor-help-max-length = Maximale Länge
editor-help-targets = Ziele
editor-help-path = Pfad
editor-switch-type = Typ wechseln
editor-move-up = Nach oben
editor-move-down = Nach unten
editor-check-period = Der Beginn liegt nach dem Ende.
editor-check-range = Der untere Wert ist größer als der obere.

## Search builder: typed value controls (search_value.rs)
sv-choose-codes = Codes wählen…
sv-or-hint = Mehrere Codes treffen auf jeden davon zu (ODER).
sv-system = System
sv-code = Code
sv-code-placeholder = Code suchen oder System|Code eingeben
sv-date = Datum
sv-range = Zeitraum (von – bis)
sv-from = Von
sv-to = Bis
sv-number = Zahl
sv-unit = Einheit (UCUM)
sv-reference = Ressource
sv-reference-placeholder = Suchen oder Typ/ID eingeben
sv-chain = Oder nach einem Feld der referenzierten Ressource suchen
sv-chain-type = Referenzierter Typ
sv-chain-none = — keine Verkettung —
sv-chain-leaf = Dessen Parameter
sv-chain-hint = Verkettete Suche: Der Wert oben wird mit diesem Parameter der referenzierten Ressource verglichen.
sv-text = Wert
sv-composite-hint = Alle Teile werden gemeinsam verglichen (mit $ verbunden).
sv-missing = Vorhandensein
sv-missing-off = Wert vergleichen
sv-missing-true = Fehlt (:missing=true)
sv-missing-false = Vorhanden (:missing=false)
sv-apply = Übernehmen
sv-prefix = Vergleich
sv-prefix-eq = gleich
sv-prefix-ne = ungleich
sv-prefix-gt = größer als
sv-prefix-lt = kleiner als
sv-prefix-ge = größer oder gleich
sv-prefix-le = kleiner oder gleich
sv-prefix-sa = beginnt nach
sv-prefix-eb = endet vor
sv-prefix-ap = ungefähr
sv-match = Vergleich
sv-match-default = Standard
sv-error-param = Wählen Sie zuerst einen Parameter.
sv-error-empty = Geben Sie einen Wert ein.
sv-error-number = Geben Sie eine Zahl ein, z. B. 5.4.
sv-error-chain = Wählen Sie den referenzierten Typ und dessen Parameter.
sv-value-control = Werthilfe
sv-param-info = Über diesen Parameter
sv-info-type = Typ
sv-info-modifiers = Modifikatoren
sv-info-binding = Value Set
sv-info-targets = Ziele

## Endpoint switcher (crates/ui/src/manager/switch.rs): the toast after a
## switch that could not keep the page exactly.
switch-notice-page = Diese Seite gibt es auf diesem Endpunkt nicht – die nächstgelegene wird angezeigt.
switch-notice-unsupported = { $endpoint } unterstützt { $type } nicht – stattdessen werden die Ressourcen angezeigt.
switch-notice-missing = { $type }/{ $id } ist auf { $endpoint } nicht vorhanden – stattdessen wird die { $type }-Liste angezeigt.
switch-notice-empty = Auf { $endpoint } gibt es noch keine { $type }-Ressourcen.

## CQL logic console (/ui/cql): the CQL in an endpoint's implementation guides.
nav-cql = CQL-Logik
packages-cql-link = CQL-Logik dieses Pakets ansehen
cql-title = CQL-Logik
cql-lede = Die Library-, Measure-, PlanDefinition- und ActivityDefinition-Ressourcen dieses Endpunkts und ihre Abhängigkeiten.
cql-back = CQL-Logik
cql-degraded = Einige Artefakte konnten nicht aufgelistet werden; die Übersicht ist möglicherweise unvollständig.
cql-package-unavailable = Der Paketfilter benötigt die IG-Paketverwaltung (HFS_ADMIN_UI) und das Recht, sie zu lesen; alle Artefakte werden angezeigt.
cql-package-invalid = Der Paketfilter muss die Form name#version haben; alle Artefakte werden angezeigt.
cql-filter-text = Name oder URL
cql-filter-text-hint = z. B. Immunization, cqfmeasures
cql-filter-type = Typ
cql-filter-type-all = Alle Typen ({ $count })
cql-filter-package = Paket
cql-filter-apply = Filtern
cql-filter-reset = Zurücksetzen
cql-engine-on = Libraries nur mit CQL werden von der konfigurierten CQL-Engine zu ELM kompiliert.
cql-engine-off = Keine CQL-Engine konfiguriert (HFS_CQL_ENGINE_URL): Libraries ohne veröffentlichtes ELM zeigen nur ihren CQL-Quelltext.
cql-map-graph = Beziehungen
cql-map-shown = { $count } angezeigt
cql-map-too-big = Zu viele Artefakte für den Beziehungsgraphen. Grenzen Sie den Filter ein, um ihn zu sehen.
cql-map-empty = Keine Beziehungen darzustellen.
cql-legend = Legende
cql-node-missing = Nicht auf diesem Endpunkt
cql-graph-needs-js = Der Graph benötigt JavaScript; die Listen dieser Seite funktionieren ohne.
cql-col-type = Typ
cql-col-name = Name
cql-col-canonical = Canonical
cql-col-status = Status
cql-col-deps = Verweise
cql-empty = Keine passenden CQL-Artefakte.
cql-rows-truncated = Nur die ersten 2.000 Zeilen werden aufgelistet. Grenzen Sie den Filter ein, um den Rest zu sehen.
cql-library-lede = CQL-Library
cql-open-editor = Im Editor öffnen
cql-field-url = Canonical-URL
cql-field-using = Datenmodell
cql-field-elm = ELM
cql-field-description = Beschreibung
cql-field-used-by = Verwendet von
cql-field-libraries = Bibliotheken
cql-elm-embedded = Mit der Library veröffentlicht
cql-elm-engine = Von der CQL-Engine kompiliert
cql-elm-none = Nicht verfügbar
cql-elm-unavailable-engine = ELM nicht verfügbar: Die Library veröffentlicht kein application/elm+json und es ist keine CQL-Engine konfiguriert (HFS_CQL_ENGINE_URL). Quelltext und Deklarationen stehen unten.
cql-elm-unavailable-cql = Diese Library enthält weder CQL-Quelltext (text/cql) noch lesbares ELM.
cql-graph-title = Define-Abhängigkeiten
cql-define-pick = Define
cql-logic-title = Logik
cql-source-title = CQL-Quelltext
cql-source-lines = { $count ->
    [one] { $count } Zeile
   *[other] { $count } Zeilen
}
cql-no-source = Diese Library enthält keinen CQL-Quelltext.
cql-decl-title = Deklarationen
cql-decl-empty = Keine Deklarationen.
cql-decl-includes = Einbindungen
cql-decl-valuesets = Value Sets
cql-decl-codes = Codes
cql-decl-codesystems = Codesysteme
cql-decl-parameters = Parameter
cql-decl-called = genannt { $alias }
cql-decl-not-found = Nicht auf diesem Endpunkt
cql-decl-expand = Expandieren
cql-decl-lookup = Nachschlagen
cql-decl-default = Standard
cql-measure-lede = Die Populationen des Measures und das CQL, das sie definiert.
cql-measure-scoring = Bewertung
cql-measure-improvement = Verbesserungsrichtung
cql-measure-type = Typ
cql-measure-group = Gruppe { $group }
cql-measure-population = Population
cql-measure-criteria = Kriterium
cql-measure-stratifier = Stratifizierer
cql-measure-supplemental = Ergänzende Daten
cql-measure-no-groups = Dieses Measure definiert keine Gruppen.
cql-plan-lede = Die Aktionen des Plans, wann sie gelten und welche Werte sie setzen.
cql-plan-type = Typ
cql-plan-actions = Aktionen
cql-plan-action-count = { $count ->
    [one] { $count } Aktion
   *[other] { $count } Aktionen
}
cql-plan-no-actions = Diese PlanDefinition definiert keine Aktionen.
cql-plan-untitled = Unbenannte Aktion
cql-plan-condition = Bedingung
cql-plan-dynamic = Setzt
cql-plan-definition = Definition:
cql-plan-truncated = Nur die ersten 400 Aktionen werden aufgelistet.
cql-js-all-of = Alle
cql-js-any-of = Mindestens eine
cql-js-not = Nicht
cql-js-exists = Existiert
cql-js-if = Wenn
cql-js-case = Fallunterscheidung
cql-js-when = Wenn
cql-js-query = Abfrage
cql-js-union = Vereinigung von
cql-js-intersect = Schnittmenge von
cql-js-except = Ohne
cql-js-call = Aufruf
cql-js-op = Operation
cql-js-role-if = wenn
cql-js-role-then = dann
cql-js-role-else = sonst
cql-js-role-case = Fall
cql-js-role-when = wenn
cql-js-role-from = aus
cql-js-role-where = wo
cql-js-role-return = liefert
cql-js-role-with = mit
cql-js-role-without = ohne
cql-js-role-such-that = sodass
cql-js-role-let = sei
cql-js-role-sort = sortiert
cql-js-join-and = und
cql-js-join-or = oder
cql-js-loading = ELM der Library wird gelesen…
cql-js-tree-empty = Wählen Sie ein Define im Graphen oder in der Liste, um seine Logik zu sehen.
cql-js-tree-back = Zurück
cql-js-expand-all = Alle ausklappen
cql-js-collapse-all = Alle einklappen
cql-js-lines = Zeilen %start%–%end%
cql-js-open-page = Öffnen
cql-js-reason-engine-not-configured = ELM nicht verfügbar: keine Engine konfiguriert.
cql-js-reason-no-cql = ELM nicht verfügbar: Die Library hat keinen CQL-Quelltext.
cql-js-reason-engine-failed = Die CQL-Engine konnte diese Library nicht kompilieren: %message%
cql-js-error = Die Analyse ist fehlgeschlagen: %message%
cql-js-missing = Auf diesem Endpunkt nicht gefundene Einbindungen: %list%
cql-js-translator-messages = Meldungen des Übersetzers
cql-js-source-embedded = ELM mit der Library veröffentlicht
cql-js-source-engine = ELM von der CQL-Engine kompiliert
cql-js-cached = zwischengespeichert
cql-js-meta-dataType = Datentyp
cql-js-meta-profile = Profil
cql-js-meta-codePath = Code-Pfad
cql-js-meta-valueSet = Value Set
cql-js-meta-code = Code
cql-js-meta-library = Library
cql-js-meta-context = Kontext
cql-js-meta-url = URL
cql-js-kind-define = Define
cql-js-kind-function = Funktion
cql-js-kind-external = Eingebundene Library
cql-js-kind-retrieve = Datenanforderung
cql-js-graph-count = %defines% Defines · %retrieves% Datenanforderungen · %external% extern
cql-js-graph-empty = Diese Library hat keine Definitionen.
cql-js-graph-find = Define suchen
cql-js-details = Details

# ---- Phase B data area (console UI consolidation, step 3) ----
history-feed-heading = Verlauf
bulk-export-empty-title = Noch keine Exporte
bulk-export-empty-text = Gestartete Exporte erscheinen hier mit Fortschritt und Dateien.
bulk-export-basics = Grundlagen
bulk-export-all-types-hint = { $count } Ressourcentypen. Abwählen, um einzelne zu wählen.
bulk-import-empty-title = Noch keine Übermittlungen
bulk-import-empty-text = Legen Sie eine Übermittlung an, um ein Bulk-Data-Manifest in diesen Endpunkt zu laden.
bulk-import-detail-summary = Übermittlung
sql-export-empty-title = Noch keine SQL-Exporte
sql-export-empty-text = Exportieren Sie ViewDefinitions und SQL-Abfragen als Dateien; jeder Auftrag zeigt hier Fortschritt und Ergebnisse.
sql-export-subject-status-active = Aktiv
sql-export-subject-status-draft = Entwurf
sql-export-subject-status-retired = Zurückgezogen
sql-export-subject-status-unknown = Unbekannt
sql-export-output-heading = Ausgabe
cap-page-summary = { $from }–{ $to } von { $total }
cap-page-prev = Zurück
cap-page-next = Weiter
cmp-col-type = Ressourcentyp
cmp-col-membership = Mitgliedschaft
cmp-col-params = Verknüpfende Parameter
packages-required-by = Benötigt von %count%
packages-page-summary = %from%–%to% von %total%
packages-page-prev = Zurück
packages-page-next = Weiter
packages-col-requested = Angefordert
packages-col-resolved = Aufgelöst
packages-show-all = Alle %count% anzeigen
packages-show-resources = Ressourcen anzeigen
cql-artifacts-heading = Wissensartefakte
cql-define-pick-placeholder = Define auswählen…
cql-decl-col-name = Name
cql-decl-col-value = Wert
cql-decl-col-detail = Detail

# ---- Phase C page templates ----
hts-detail-description = Beschreibung
cql-filter-more = Filter
bulk-export-col-name = Export
bulk-export-col-status = Status
bulk-export-col-progress = Fortschritt
bulk-export-col-files = Dateien
bulk-export-col-actions = Aktionen
sp-facet-type-all = Alle Typen
sp-facet-source-all = Alle Quellen
sp-filter-apply = Anwenden
packages-jobs-col-package = Paket
packages-jobs-col-kind = Auftrag
packages-jobs-col-status = Status
packages-jobs-col-when = Gestartet
packages-jobs-col-actions = Aktionen
packages-tab-jobs = Jobs
packages-toolbar-label = Pakete filtern
packages-install-open = Paket installieren
packages-install-title = Ein Paket installieren
packages-install-ways = Installationswege
packages-way-search = Registry durchsuchen
packages-way-name = Name und Version
packages-search-registry = Pakete nach Name, Titel oder Canonical suchen…
packages-search-hint = Die Ergebnisse stammen aus der FHIR-Paket-Registry; ist sie aus, aus dem Marktplatz-Index.
packages-search-start = Mindestens zwei Zeichen eingeben, um zu suchen.
packages-search-empty = Keine passenden Pakete.
packages-choose = Auswählen
packages-review-plan = Installationsplan prüfen
packages-step-plan = Plan
packages-step-confirm = Bestätigen
packages-preview-badge = Vorschau (nicht installiert)
packages-preview-lede = Noch ist nichts installiert. Prüfen Sie Plan und Optionen; die Installation beginnt erst, wenn Sie sie im letzten Schritt bestätigen.
packages-col-action = Aktion
packages-col-actions = Aktionen
packages-col-required-by = Benötigt von
packages-col-skip = Überspringen
packages-col-publisher = Herausgeber
packages-col-latest = Neueste
packages-col-date = Veröffentlicht
packages-next-options = Weiter: Optionen
packages-next-confirm = Weiter: bestätigen
packages-confirm-title = Bereit zur Installation — noch nicht installiert
packages-confirm-lede = Diese Pakete und Ressourcen werden in diesen Endpunkt geschrieben, sobald Sie unten auf Installieren klicken.
packages-confirm-replanning = Plan wird mit diesen Optionen aktualisiert…
packages-confirm-install = %packages% Pakete installieren (%resources% Ressourcen)
packages-confirm-install-one = 1 Paket installieren (%resources% Ressourcen)
packages-nothing-to-install = Nichts zu installieren: Alle Pakete des Plans sind bereits installiert.
packages-fact-package = Paket
packages-fact-packages = Zu installierende Pakete
packages-fact-hfs = Ressourcen auf diesen Server
packages-fact-hts = Auf den Terminologieserver
packages-yes = Ja
packages-no = Nein
packages-wizard-installing = %package% wird installiert
packages-wizard-removing = %package% wird entfernt
packages-wizard-waiting = Warten auf das erste Paket…
packages-progress-close-note = Sie können dieses Fenster schließen: Die Installation läuft weiter und erscheint unter Jobs.
packages-continue-install = Installation fortsetzen
packages-preview-notice-title = Installation nicht abgeschlossen
packages-preview-notice = Der Installationsplan für %package% wurde angesehen, aber nichts wurde installiert.
packages-discard-preview = Vorschau verwerfen
packages-discard-hint = Verwerfen lässt sich nicht rückgängig machen: Die Vorschau kann danach nicht mehr fortgesetzt werden. Es wurde nichts installiert, daher wird nichts entfernt.
packages-job-discarded = verworfen
packages-job-consumed = installiert
packages-job-superseded = ersetzt
packages-plan-step = Schritt 1 · Vorschau (%when%): %packages% Pakete · %hfs% Ressourcen auf diesen Server · %hts% auf den Terminologieserver
packages-plan-step-gone = Schritt 1 · Vorschau: auf diesem Server nicht mehr vorhanden
packages-kind-discarded = Beendete Vorschauen
packages-discarded-toast = Vorschau von %package% verworfen. Es wurde nichts installiert.
packages-discard-all = Abgeschlossene Vorschauen verwerfen (%count%)
packages-discard-all-toast = %count% Vorschauen verworfen. Es wurde nichts installiert.
packages-discard-failed = Die Vorschau konnte nicht verworfen werden: %detail%
packages-cancel-requested = Installation von %package% wird abgebrochen…
packages-cancel-failed = Abbrechen fehlgeschlagen: %detail%
packages-result-cancelled-none = Abgebrochen, bevor etwas geschrieben wurde.
packages-filter-status = Status
packages-status-all = Alle Status
packages-status-requested = Auf Anfrage installiert
packages-status-dependency = Abhängigkeiten
packages-status-update = Update verfügbar
packages-status-problem = Fehlgeschlagen oder unvollständig
packages-state-update = Update %version%
packages-installed-empty-title = Noch keine Pakete installiert
packages-installed-empty-text = Installieren Sie einen Implementierungsleitfaden aus der Registry, nach Name und Version oder aus einer .tgz-Datei.
packages-installed-none-match = Kein installiertes Paket passt zu diesen Filtern.
packages-detail = Details
packages-facets = Filter
packages-facets-hide = Filter ausblenden
packages-facets-show = Filter einblenden
packages-facet-all = Alle
packages-facet-more = Alle anzeigen (%count%)
packages-facet-less = Weniger anzeigen
packages-filter-clear = Filter zurücksetzen
packages-jobs-search = Jobs nach Paket suchen…
packages-market-fhir-endpoint = FHIR-Version dieses Endpunkts
packages-market-all-fhir = Alle FHIR-Versionen
packages-market-all-countries = Alle Länder
packages-market-all-categories = Alle Kategorien
packages-market-all-publishers = Alle Herausgeber
packages-country-uv = International
packages-market-detail-versions = Versionen
packages-market-detail-deps = Abhängigkeiten stehen im Installationsplan, bevor etwas installiert wird.
packages-install-latest = %version% installieren
packages-not-installed = Nicht installiert
packages-latest-tag = neueste
packages-pagination = Seiten
packages-jobs-col-progress = Fortschritt
packages-jobs-col-resources = Ressourcen
packages-jobs-col-duration = Dauer
packages-jobs-col-errors = Fehler
packages-jobs-filter-kind = Art
packages-kind-all = Alle Jobs
packages-jobs-count = Jobs: %count%
packages-jobs-none-match = Kein Job dieser Art.
packages-job-view = Ansehen
packages-duration-s = %s% s
packages-duration-m = %m% min %s% s
packages-detail-no-resources = Dieses Paket hat keine Ressourcen geschrieben.
packages-detail-versions = Versionen
packages-detail-versions-sub = Hier installiert und in der Registry veröffentlicht
packages-detail-versions-unavailable = Die Registry konnte keine Versionen liefern: %detail%
packages-version-this = diese Version
packages-version-available = verfügbar
packages-res-browse-package = In Ressourcen öffnen
packages-opt-mode-upgrade-title = Aktualisieren
packages-opt-mode-side-title = Nebeneinander
packages-opt-policy-newer-title = Neuere genügt
packages-opt-policy-exact-title = Exakte Versionen
packages-opt-terminology-auto-title = Terminologieserver
packages-opt-terminology-hfs-title = Dieser Server
packages-opt-terminology-both-title = Beide
