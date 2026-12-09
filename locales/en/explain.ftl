# Explained failures (HfsExplain, ds::explain): what happened, why, and what
# to do, per stable cause code (crates/rest/src/explain.rs). %name% placeholders
# are filled by assets/explain.js: %count%, %type% (resource type),
# %version% (the endpoint's FHIR release), %available% (releases that have the
# type), %near% (the release to use instead), %alt% (the package edition for
# that release), %package%, %dependency%, %packageversions%.

explain-what-to-do = What to do:
explain-items = Affected items and technical details (%count%)
explain-more = …and %count% more
explain-retry = Retry failed items
explain-retry-plan = Try again
explain-retry-busy = Retrying…
explain-retry-failed = The retry could not be started: %detail%
explain-without-examples = Install without examples
explain-other-edition = the %near% edition of this package
explain-list-separator = {" / "}

explain-resource_type_not_in_version-title-example = Examples for another FHIR release skipped (%count%)
explain-resource_type_not_in_version-cause-example = %type% is a resource type of %available%; this endpoint is FHIR %version%. It is an example the package ships for another release — the package's own definitions are not affected.
explain-resource_type_not_in_version-title = Resources of a type FHIR %version% does not have skipped (%count%)
explain-resource_type_not_in_version-cause = %type% is a resource type of %available%, not of FHIR %version% (this endpoint). The package carries it for another release; its definitions for FHIR %version% are not affected.
explain-resource_type_not_in_version-action = To use it, install %alt% into a FHIR %near% endpoint.
explain-resource_type_not_in_version-title-rest = This endpoint cannot store %type%
explain-resource_type_not_in_version-cause-rest = %type% is a resource type of %available%; this endpoint is FHIR %version%, which does not have it.
explain-resource_type_not_in_version-action-rest = Create it in a FHIR %near% endpoint, or use a resource type FHIR %version% has.

explain-unknown_resource_type-title = Unknown resource type (%count%)
explain-unknown_resource_type-cause = %type% is not a resource type of any FHIR release. Resource type names are case-sensitive.
explain-unknown_resource_type-action = Check the spelling (Patient, not patient) against the endpoint's CapabilityStatement.

explain-invalid_json-title = Files that are not valid JSON (%count%)
explain-invalid_json-cause = The file could not be read as JSON, so nothing was written for it. The rest of the package is not affected.
explain-invalid_json-action = Report it to the package publisher, or fix the JSON and try again.

explain-unreadable_entry-title = Files in the package that could not be read (%count%)
explain-unreadable_entry-cause = The archive entry is damaged, too large or not a regular file.
explain-unreadable_entry-action = Download or upload the package again; if it persists, report it to the publisher.

explain-invalid_resource-title = Resources refused as invalid (%count%)
explain-invalid_resource-cause = The server refused the resource as structurally invalid (missing or mismatched resourceType, bad id, …).
explain-invalid_resource-action = Fix the resource as the technical details describe and save it again.

explain-profile_validation_failed-title = Resources that failed validation (%count%)
explain-profile_validation_failed-cause = The resource does not conform to its profile or to the FHIR specification, and this endpoint enforces validation.
explain-profile_validation_failed-action = Fix the issues listed, or change the endpoint's validation mode in its settings.

explain-package_not_found-title = Package not found
explain-package_not_found-cause = %package% is not in the package registry, or not in that version.
explain-package_not_found-action = Check the name and version, or upload the package .tgz.

explain-dependency_not_found-title = Dependencies that could not be found (%count%)
explain-dependency_not_found-cause = A package this one needs (%dependency%) is not in the registry, so it was not installed; profiles that build on it may not validate.
explain-dependency_not_found-action = Upload the dependency's .tgz, or skip it in the plan if you do not need it.

explain-package_fhir_version_mismatch-title = Package for FHIR %packageversions% on a FHIR %version% endpoint
explain-package_fhir_version_mismatch-cause = R4 and R4B conformance resources are largely interchangeable, so the package installs; resources of types FHIR %version% does not have are skipped.
explain-package_fhir_version_mismatch-action = Prefer the FHIR %version% edition of the package when one is published.

explain-package_fhir_version_incompatible-title = Package for another FHIR release
explain-package_fhir_version_incompatible-cause = %package% is built for FHIR %packageversions%; this endpoint is FHIR %version%. Its definitions cannot be used here, so it is not installed.
explain-package_fhir_version_incompatible-action = Install it into an endpoint of FHIR %packageversions%, or choose the package's edition for FHIR %version%.
explain-package_fhir_version_incompatible-cause-to-r5 = %package% is built for FHIR %packageversions%; this endpoint is FHIR R5. R5 changed many resources (MedicationRequest.medication, Encounter.class, Subscription, …), so the package's profiles and search parameters would describe elements R5 resources do not have. It is not installed.
explain-package_fhir_version_incompatible-action-to-r5 = Choose the package's FHIR R5 edition (often named ….r5) when one is published, or install it into an R4 or R4B endpoint.
explain-package_fhir_version_incompatible-cause-from-r5 = %package% is built for FHIR %packageversions%; this endpoint is FHIR %version%. Its profiles and search parameters describe R5 resources, which a FHIR %version% endpoint does not store. It is not installed.
explain-package_fhir_version_incompatible-action-from-r5 = Install it into a FHIR R5 endpoint (create one under FHIR endpoints), or choose the package's FHIR %version% edition.
explain-package_fhir_version_incompatible-title-dependency = Dependencies for another FHIR release left out (%count%)
explain-package_fhir_version_incompatible-cause-dependency = %dependency% is built for FHIR %packageversions%; this endpoint is FHIR %version%, so it is not installed with the package. Profiles that build on it may not validate.
explain-package_fhir_version_incompatible-action-dependency = Install the dependency's FHIR %version% edition if one is published, or install the package into an endpoint of FHIR %packageversions%.

explain-registry_unreachable-title = The package registry could not be reached
explain-registry_unreachable-cause = The download failed because the registry did not answer (network, timeout or server error). Nothing is wrong with the package.
explain-registry_unreachable-action = Try again in a moment. If it keeps failing, check this server's internet access or its HFS_PACKAGE_REGISTRY setting.

explain-registry_off-title = The package registry is switched off
explain-registry_off-cause = This server does not download packages (HFS_PACKAGE_REGISTRY=off) and %package% is not in its cache.
explain-registry_off-action = Upload the package .tgz instead.

explain-terminology_unreachable-title = Terminology not sent: terminology server unreachable (%count%)
explain-terminology_unreachable-cause = The terminology server did not answer, so these CodeSystems, ValueSets or ConceptMaps were not loaded. Everything else in the package installed.
explain-terminology_unreachable-action = Retry the failed items once the terminology server is reachable again.

explain-terminology_rejected-title = Terminology refused by the terminology server (%count%)
explain-terminology_rejected-cause = The terminology server answered but did not accept the resource.
explain-terminology_rejected-action = See the technical details; this usually needs a fix in the package.

explain-version_conflict-title = Changed by someone else
explain-version_conflict-cause = The resource was modified after it was loaded, so saving would overwrite that change.
explain-version_conflict-action = Reload the resource and make your change again.

explain-storage_error-title = Not stored: database error (%count%)
explain-storage_error-cause = The database failed while writing. Nothing is wrong with the content.
explain-storage_error-action = Retry the failed items; if it keeps failing, check the database.

explain-permission_denied-title = Not allowed
explain-permission_denied-cause = Your sign-in does not allow this action on this endpoint.
explain-permission_denied-action = Ask an administrator for access, or sign in with another account.

explain-unknown-title = Failed (%count%)
explain-unknown-cause = The server reported an error it did not classify.
explain-unknown-action = See the technical details below.

explain-preview-again = Preview again
explain-preview_discarded-title = Preview discarded
explain-preview_discarded-cause = The preview of %package% was discarded, so nothing can be installed from it. Nothing was installed.
explain-preview_discarded-action = Preview the package again to install it.
explain-preview_consumed-title = Preview already installed
explain-preview_consumed-cause = The preview of %package% was already used for an install, so it cannot be continued again.
explain-preview_consumed-action = Open that install in Jobs, or preview the package again to install it once more.
explain-preview_superseded-title = Preview replaced
explain-preview_superseded-cause = A newer preview of %package% (other options or another version) replaced this one, so it cannot be continued.
explain-preview_superseded-action = Continue the newest preview, or preview the package again.
explain-install_cancelled-title = Install cancelled: %written% resources already written
explain-install_cancelled-cause = The install was cancelled after it had written resources of %package%. They are kept and recorded against the package; nothing was rolled back.
explain-install_cancelled-action = Remove the package to delete what was written, or install it again to finish.
explain-reindex_running-title = A search index rebuild is already running
explain-reindex_running-cause = Only one rebuild of the whole endpoint runs at a time.
explain-reindex_running-action = Wait for the running rebuild to finish; its progress is shown here.
explain-reindex_failed-title = Search index rebuild failed
explain-reindex_failed-cause = The rebuild stopped before it finished. Resources it did not reach are not yet searchable by the new SearchParameters.
explain-reindex_failed-action = Try again; if it keeps failing, check the server log.
explain-reindex_interrupted-title = The server stopped during the rebuild
explain-reindex_interrupted-cause = The search index rebuild was still running when the server restarted or stopped. Nothing it rebuilt was recorded as up to date, so its types are still pending.
explain-reindex_interrupted-action = Rebuild again; the types still pending are offered in the page head.
explain-reindex_resource_rejected-title = Resources the search index could not take (%count%)
explain-reindex_resource_rejected-cause = The search index refused these resources (%type%), or their stored copy could not be read. They stay stored, but searches do not find them; rebuilding again fails the same way.
explain-reindex_resource_rejected-action = Open each resource, fix or re-save it, then rebuild its type.
explain-reindex-again = Rebuild again
