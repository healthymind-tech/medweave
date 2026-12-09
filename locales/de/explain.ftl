# Erklärte Fehler (HfsExplain, ds::explain): was passiert ist, warum und was zu
# tun ist, je stabilem Ursachencode (crates/rest/src/explain.rs).
# assets/explain.js füllt die %name%-Platzhalter.

explain-what-to-do = Was tun:
explain-items = Betroffene Einträge und technische Details (%count%)
explain-more = …und %count% weitere
explain-retry = Fehlgeschlagene Einträge erneut versuchen
explain-retry-plan = Erneut versuchen
explain-retry-busy = Wird erneut versucht…
explain-retry-failed = Der erneute Versuch konnte nicht gestartet werden: %detail%
explain-without-examples = Ohne Beispiele installieren
explain-other-edition = die %near%-Ausgabe dieses Pakets
explain-list-separator = {" / "}

explain-resource_type_not_in_version-title-example = Beispiele für ein anderes FHIR-Release übersprungen (%count%)
explain-resource_type_not_in_version-cause-example = %type% ist ein Ressourcentyp von %available%; dieser Endpunkt ist FHIR %version%. Es ist ein Beispiel, das das Paket für ein anderes Release mitliefert – die Definitionen des Pakets sind nicht betroffen.
explain-resource_type_not_in_version-title = Ressourcen eines Typs, den FHIR %version% nicht kennt, übersprungen (%count%)
explain-resource_type_not_in_version-cause = %type% ist ein Ressourcentyp von %available%, nicht von FHIR %version% (diesem Endpunkt). Das Paket liefert ihn für ein anderes Release mit; seine Definitionen für FHIR %version% sind nicht betroffen.
explain-resource_type_not_in_version-action = Um ihn zu nutzen, installieren Sie %alt% in einen FHIR-%near%-Endpunkt.
explain-resource_type_not_in_version-title-rest = Dieser Endpunkt kann %type% nicht speichern
explain-resource_type_not_in_version-cause-rest = %type% ist ein Ressourcentyp von %available%; dieser Endpunkt ist FHIR %version% und kennt ihn nicht.
explain-resource_type_not_in_version-action-rest = Legen Sie ihn in einem FHIR-%near%-Endpunkt an oder verwenden Sie einen Ressourcentyp von FHIR %version%.

explain-unknown_resource_type-title = Unbekannter Ressourcentyp (%count%)
explain-unknown_resource_type-cause = %type% ist in keinem FHIR-Release ein Ressourcentyp. Bei den Namen zählt die Groß- und Kleinschreibung.
explain-unknown_resource_type-action = Prüfen Sie die Schreibweise (Patient, nicht patient) am CapabilityStatement des Endpunkts.

explain-invalid_json-title = Dateien ohne gültiges JSON (%count%)
explain-invalid_json-cause = Die Datei ließ sich nicht als JSON lesen, daher wurde für sie nichts geschrieben. Der Rest des Pakets ist nicht betroffen.
explain-invalid_json-action = Melden Sie es dem Herausgeber des Pakets oder korrigieren Sie das JSON und versuchen Sie es erneut.

explain-unreadable_entry-title = Nicht lesbare Dateien im Paket (%count%)
explain-unreadable_entry-cause = Der Archiveintrag ist beschädigt, zu groß oder keine normale Datei.
explain-unreadable_entry-action = Laden Sie das Paket erneut herunter oder hoch; bleibt der Fehler, melden Sie ihn dem Herausgeber.

explain-invalid_resource-title = Als ungültig abgelehnte Ressourcen (%count%)
explain-invalid_resource-cause = Der Server hat die Ressource als strukturell ungültig abgelehnt (resourceType fehlt oder passt nicht, falsche id, …).
explain-invalid_resource-action = Korrigieren Sie die Ressource gemäß den technischen Details und speichern Sie erneut.

explain-profile_validation_failed-title = Ressourcen mit fehlgeschlagener Validierung (%count%)
explain-profile_validation_failed-cause = Die Ressource entspricht nicht ihrem Profil oder der FHIR-Spezifikation, und dieser Endpunkt erzwingt die Validierung.
explain-profile_validation_failed-action = Beheben Sie die aufgeführten Probleme oder ändern Sie den Validierungsmodus in den Endpunkt-Einstellungen.

explain-package_not_found-title = Paket nicht gefunden
explain-package_not_found-cause = %package% ist nicht in der Paket-Registry oder nicht in dieser Version.
explain-package_not_found-action = Prüfen Sie Name und Version oder laden Sie das .tgz des Pakets hoch.

explain-dependency_not_found-title = Nicht gefundene Abhängigkeiten (%count%)
explain-dependency_not_found-cause = Ein Paket, das dieses braucht (%dependency%), ist nicht in der Registry und wurde nicht installiert; darauf aufbauende Profile validieren eventuell nicht.
explain-dependency_not_found-action = Laden Sie das .tgz der Abhängigkeit hoch oder überspringen Sie sie im Plan, wenn Sie sie nicht brauchen.

explain-package_fhir_version_mismatch-title = Paket für FHIR %packageversions% auf einem FHIR-%version%-Endpunkt
explain-package_fhir_version_mismatch-cause = Die Konformitätsressourcen von R4 und R4B sind weitgehend austauschbar, daher wird das Paket installiert; Ressourcen von Typen, die FHIR %version% nicht kennt, werden übersprungen.
explain-package_fhir_version_mismatch-action = Verwenden Sie die FHIR-%version%-Ausgabe des Pakets, sobald es eine gibt.

explain-package_fhir_version_incompatible-title = Paket für ein anderes FHIR-Release
explain-package_fhir_version_incompatible-cause = %package% ist für FHIR %packageversions% gebaut; dieser Endpunkt ist FHIR %version%. Seine Definitionen sind hier nicht nutzbar, daher wird es nicht installiert.
explain-package_fhir_version_incompatible-action = Installieren Sie es in einen FHIR-%packageversions%-Endpunkt oder wählen Sie die Ausgabe des Pakets für FHIR %version%.
explain-package_fhir_version_incompatible-cause-to-r5 = %package% ist für FHIR %packageversions% erstellt; dieser Endpunkt ist FHIR R5. R5 hat viele Ressourcen geändert (MedicationRequest.medication, Encounter.class, Subscription, …), daher würden die Profile und Suchparameter des Pakets Elemente beschreiben, die R5-Ressourcen nicht haben. Es wird nicht installiert.
explain-package_fhir_version_incompatible-action-to-r5 = Wählen Sie die FHIR-R5-Ausgabe des Pakets (oft ….r5 genannt), sofern veröffentlicht, oder installieren Sie es in einen R4- oder R4B-Endpunkt.
explain-package_fhir_version_incompatible-cause-from-r5 = %package% ist für FHIR %packageversions% erstellt; dieser Endpunkt ist FHIR %version%. Seine Profile und Suchparameter beschreiben R5-Ressourcen, die ein FHIR-%version%-Endpunkt nicht speichert. Es wird nicht installiert.
explain-package_fhir_version_incompatible-action-from-r5 = Installieren Sie es in einen FHIR-R5-Endpunkt (unter FHIR-Endpunkte anlegen) oder wählen Sie die FHIR-%version%-Ausgabe des Pakets.
explain-package_fhir_version_incompatible-title-dependency = Abhängigkeiten für ein anderes FHIR-Release ausgelassen (%count%)
explain-package_fhir_version_incompatible-cause-dependency = %dependency% ist für FHIR %packageversions% erstellt; dieser Endpunkt ist FHIR %version%, daher wird es nicht mit dem Paket installiert. Profile, die darauf aufbauen, lassen sich womöglich nicht validieren.
explain-package_fhir_version_incompatible-action-dependency = Installieren Sie die FHIR-%version%-Ausgabe der Abhängigkeit, sofern veröffentlicht, oder installieren Sie das Paket in einen Endpunkt mit FHIR %packageversions%.

explain-registry_unreachable-title = Die Paket-Registry war nicht erreichbar
explain-registry_unreachable-cause = Der Download schlug fehl, weil die Registry nicht antwortete (Netzwerk, Zeitüberschreitung oder Serverfehler). Mit dem Paket ist alles in Ordnung.
explain-registry_unreachable-action = Versuchen Sie es gleich noch einmal. Wenn es weiter fehlschlägt, prüfen Sie den Internetzugang dieses Servers oder seine Einstellung HFS_PACKAGE_REGISTRY.

explain-registry_off-title = Die Paket-Registry ist abgeschaltet
explain-registry_off-cause = Dieser Server lädt keine Pakete herunter (HFS_PACKAGE_REGISTRY=off), und %package% ist nicht in seinem Cache.
explain-registry_off-action = Laden Sie stattdessen das .tgz des Pakets hoch.

explain-terminology_unreachable-title = Terminologie nicht gesendet: Terminologieserver nicht erreichbar (%count%)
explain-terminology_unreachable-cause = Der Terminologieserver antwortete nicht, daher wurden diese CodeSystems, ValueSets oder ConceptMaps nicht geladen. Alles andere aus dem Paket ist installiert.
explain-terminology_unreachable-action = Versuchen Sie die fehlgeschlagenen Einträge erneut, sobald der Terminologieserver wieder erreichbar ist.

explain-terminology_rejected-title = Vom Terminologieserver abgelehnte Terminologie (%count%)
explain-terminology_rejected-cause = Der Terminologieserver hat geantwortet, die Ressource aber nicht angenommen.
explain-terminology_rejected-action = Siehe die technischen Details; meist muss das Paket korrigiert werden.

explain-version_conflict-title = Von jemand anderem geändert
explain-version_conflict-cause = Die Ressource wurde nach dem Laden geändert; Speichern würde diese Änderung überschreiben.
explain-version_conflict-action = Laden Sie die Ressource neu und nehmen Sie Ihre Änderung erneut vor.

explain-storage_error-title = Nicht gespeichert: Datenbankfehler (%count%)
explain-storage_error-cause = Die Datenbank ist beim Schreiben fehlgeschlagen. Mit dem Inhalt ist alles in Ordnung.
explain-storage_error-action = Versuchen Sie die fehlgeschlagenen Einträge erneut; wenn es weiter fehlschlägt, prüfen Sie die Datenbank.

explain-permission_denied-title = Nicht erlaubt
explain-permission_denied-cause = Ihre Anmeldung erlaubt diese Aktion auf diesem Endpunkt nicht.
explain-permission_denied-action = Bitten Sie einen Administrator um Zugriff oder melden Sie sich mit einem anderen Konto an.

explain-unknown-title = Fehlgeschlagen (%count%)
explain-unknown-cause = Der Server hat einen nicht klassifizierten Fehler gemeldet.
explain-unknown-action = Siehe die technischen Details unten.

explain-preview-again = Neue Vorschau
explain-preview_discarded-title = Vorschau verworfen
explain-preview_discarded-cause = Die Vorschau von %package% wurde verworfen; daraus kann nichts mehr installiert werden. Es wurde nichts installiert.
explain-preview_discarded-action = Erstellen Sie eine neue Vorschau des Pakets, um es zu installieren.
explain-preview_consumed-title = Vorschau bereits installiert
explain-preview_consumed-cause = Die Vorschau von %package% wurde bereits für eine Installation verwendet und kann nicht erneut fortgesetzt werden.
explain-preview_consumed-action = Öffnen Sie diese Installation unter Aufträge, oder erstellen Sie eine neue Vorschau, um erneut zu installieren.
explain-preview_superseded-title = Vorschau ersetzt
explain-preview_superseded-cause = Eine neuere Vorschau von %package% (andere Optionen oder Version) hat diese ersetzt; sie kann nicht fortgesetzt werden.
explain-preview_superseded-action = Setzen Sie die neueste Vorschau fort, oder erstellen Sie eine neue Vorschau.
explain-install_cancelled-title = Installation abgebrochen: %written% Ressourcen bereits geschrieben
explain-install_cancelled-cause = Die Installation wurde abgebrochen, nachdem Ressourcen von %package% geschrieben waren. Sie bleiben erhalten und sind dem Paket zugeordnet; nichts wurde zurückgesetzt.
explain-install_cancelled-action = Entfernen Sie das Paket, um das Geschriebene zu löschen, oder installieren Sie es erneut, um fertig zu werden.
explain-reindex_running-title = Ein Neuaufbau des Suchindex läuft bereits
explain-reindex_running-cause = Es läuft immer nur ein Neuaufbau des ganzen Endpunkts gleichzeitig.
explain-reindex_running-action = Warten Sie, bis der laufende Neuaufbau fertig ist; sein Fortschritt wird hier angezeigt.
explain-reindex_failed-title = Neuaufbau des Suchindex fehlgeschlagen
explain-reindex_failed-cause = Der Neuaufbau stoppte vor dem Ende. Nicht erreichte Ressourcen sind mit den neuen SearchParameters noch nicht durchsuchbar.
explain-reindex_failed-action = Versuchen Sie es erneut; wenn es weiter fehlschlägt, prüfen Sie das Serverprotokoll.
explain-reindex_interrupted-title = Der Server stoppte während des Neuaufbaus
explain-reindex_interrupted-cause = Der Neuaufbau des Suchindex lief noch, als der Server neu startete oder stoppte. Nichts davon wurde als aktuell vermerkt, seine Typen stehen also weiter aus.
explain-reindex_interrupted-action = Bauen Sie erneut auf; die ausstehenden Typen bietet der Seitenkopf an.
explain-reindex_resource_rejected-title = Ressourcen, die der Suchindex nicht aufnehmen konnte (%count%)
explain-reindex_resource_rejected-cause = Der Suchindex hat diese Ressourcen abgelehnt (%type%), oder ihre gespeicherte Kopie war nicht lesbar. Sie bleiben gespeichert, werden aber nicht gefunden; ein erneuter Neuaufbau scheitert genauso.
explain-reindex_resource_rejected-action = Öffnen Sie jede Ressource, korrigieren oder speichern Sie sie erneut und bauen Sie dann ihren Typ neu auf.
explain-reindex-again = Erneut aufbauen
