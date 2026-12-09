# Fallos explicados (HfsExplain, ds::explain): qué pasó, por qué y qué hacer,
# por código de causa estable (crates/rest/src/explain.rs). assets/explain.js
# rellena los marcadores %name%.

explain-what-to-do = Qué hacer:
explain-items = Elementos afectados y detalles técnicos (%count%)
explain-more = …y %count% más
explain-retry = Reintentar los elementos fallidos
explain-retry-plan = Intentar de nuevo
explain-retry-busy = Reintentando…
explain-retry-failed = No se pudo iniciar el reintento: %detail%
explain-without-examples = Instalar sin ejemplos
explain-other-edition = la edición %near% de este paquete
explain-list-separator = {" / "}

explain-resource_type_not_in_version-title-example = Ejemplos de otra versión de FHIR omitidos (%count%)
explain-resource_type_not_in_version-cause-example = %type% es un tipo de recurso de %available%; este endpoint es FHIR %version%. Es un ejemplo que el paquete incluye para otra versión: las definiciones del paquete no se ven afectadas.
explain-resource_type_not_in_version-title = Recursos de un tipo que FHIR %version% no tiene omitidos (%count%)
explain-resource_type_not_in_version-cause = %type% es un tipo de recurso de %available%, no de FHIR %version% (este endpoint). El paquete lo incluye para otra versión; sus definiciones para FHIR %version% no se ven afectadas.
explain-resource_type_not_in_version-action = Para usarlo, instale %alt% en un endpoint FHIR %near%.
explain-resource_type_not_in_version-title-rest = Este endpoint no puede guardar %type%
explain-resource_type_not_in_version-cause-rest = %type% es un tipo de recurso de %available%; este endpoint es FHIR %version%, que no lo tiene.
explain-resource_type_not_in_version-action-rest = Créelo en un endpoint FHIR %near% o use un tipo de recurso que tenga FHIR %version%.

explain-unknown_resource_type-title = Tipo de recurso desconocido (%count%)
explain-unknown_resource_type-cause = %type% no es un tipo de recurso de ninguna versión de FHIR. Los nombres distinguen mayúsculas y minúsculas.
explain-unknown_resource_type-action = Revise la ortografía (Patient, no patient) con el CapabilityStatement del endpoint.

explain-invalid_json-title = Archivos que no son JSON válido (%count%)
explain-invalid_json-cause = El archivo no se pudo leer como JSON, así que no se escribió nada para él. El resto del paquete no se ve afectado.
explain-invalid_json-action = Informe al editor del paquete o corrija el JSON e inténtelo de nuevo.

explain-unreadable_entry-title = Archivos del paquete que no se pudieron leer (%count%)
explain-unreadable_entry-cause = La entrada del archivo comprimido está dañada, es demasiado grande o no es un archivo normal.
explain-unreadable_entry-action = Vuelva a descargar o subir el paquete; si persiste, informe al editor.

explain-invalid_resource-title = Recursos rechazados por no válidos (%count%)
explain-invalid_resource-cause = El servidor rechazó el recurso por ser estructuralmente no válido (resourceType ausente o distinto, id incorrecto, …).
explain-invalid_resource-action = Corrija el recurso según los detalles técnicos y vuelva a guardarlo.

explain-profile_validation_failed-title = Recursos que no superaron la validación (%count%)
explain-profile_validation_failed-cause = El recurso no cumple su perfil o la especificación FHIR, y este endpoint exige la validación.
explain-profile_validation_failed-action = Corrija los problemas indicados o cambie el modo de validación en la configuración del endpoint.

explain-package_not_found-title = Paquete no encontrado
explain-package_not_found-cause = %package% no está en el registro de paquetes, o no en esa versión.
explain-package_not_found-action = Revise el nombre y la versión, o suba el .tgz del paquete.

explain-dependency_not_found-title = Dependencias que no se encontraron (%count%)
explain-dependency_not_found-cause = Un paquete que este necesita (%dependency%) no está en el registro y no se instaló; los perfiles que dependen de él podrían no validar.
explain-dependency_not_found-action = Suba el .tgz de la dependencia u omítala en el plan si no la necesita.

explain-package_fhir_version_mismatch-title = Paquete para FHIR %packageversions% en un endpoint FHIR %version%
explain-package_fhir_version_mismatch-cause = Los recursos de conformidad de R4 y R4B son en gran parte intercambiables, así que el paquete se instala; se omiten los recursos de tipos que FHIR %version% no tiene.
explain-package_fhir_version_mismatch-action = Prefiera la edición FHIR %version% del paquete cuando exista.

explain-package_fhir_version_incompatible-title = Paquete para otra versión de FHIR
explain-package_fhir_version_incompatible-cause = %package% está hecho para FHIR %packageversions%; este endpoint es FHIR %version%. Sus definiciones no se pueden usar aquí, por lo que no se instala.
explain-package_fhir_version_incompatible-action = Instálelo en un endpoint FHIR %packageversions% o elija la edición del paquete para FHIR %version%.
explain-package_fhir_version_incompatible-cause-to-r5 = %package% está creado para FHIR %packageversions%; este endpoint es FHIR R5. R5 cambió muchos recursos (MedicationRequest.medication, Encounter.class, Subscription, …), por lo que los perfiles y parámetros de búsqueda del paquete describirían elementos que los recursos R5 no tienen. No se instala.
explain-package_fhir_version_incompatible-action-to-r5 = Elija la edición FHIR R5 del paquete (a menudo llamada ….r5) si está publicada, o instálelo en un endpoint R4 o R4B.
explain-package_fhir_version_incompatible-cause-from-r5 = %package% está creado para FHIR %packageversions%; este endpoint es FHIR %version%. Sus perfiles y parámetros de búsqueda describen recursos R5, que un endpoint FHIR %version% no almacena. No se instala.
explain-package_fhir_version_incompatible-action-from-r5 = Instálelo en un endpoint FHIR R5 (créelo en Endpoints FHIR) o elija la edición FHIR %version% del paquete.
explain-package_fhir_version_incompatible-title-dependency = Dependencias para otra versión de FHIR omitidas (%count%)
explain-package_fhir_version_incompatible-cause-dependency = %dependency% está creado para FHIR %packageversions%; este endpoint es FHIR %version%, por lo que no se instala con el paquete. Los perfiles que se basan en él podrían no validarse.
explain-package_fhir_version_incompatible-action-dependency = Instale la edición FHIR %version% de la dependencia si está publicada, o instale el paquete en un endpoint FHIR %packageversions%.

explain-registry_unreachable-title = No se pudo conectar con el registro de paquetes
explain-registry_unreachable-cause = La descarga falló porque el registro no respondió (red, tiempo de espera o error del servidor). El paquete está bien.
explain-registry_unreachable-action = Inténtelo de nuevo en un momento. Si sigue fallando, revise el acceso a internet de este servidor o su ajuste HFS_PACKAGE_REGISTRY.

explain-registry_off-title = El registro de paquetes está desactivado
explain-registry_off-cause = Este servidor no descarga paquetes (HFS_PACKAGE_REGISTRY=off) y %package% no está en su caché.
explain-registry_off-action = Suba el .tgz del paquete en su lugar.

explain-terminology_unreachable-title = Terminología no enviada: servidor de terminología inaccesible (%count%)
explain-terminology_unreachable-cause = El servidor de terminología no respondió, así que estos CodeSystem, ValueSet o ConceptMap no se cargaron. Todo lo demás del paquete se instaló.
explain-terminology_unreachable-action = Reintente los elementos fallidos cuando el servidor de terminología vuelva a estar disponible.

explain-terminology_rejected-title = Terminología rechazada por el servidor de terminología (%count%)
explain-terminology_rejected-cause = El servidor de terminología respondió pero no aceptó el recurso.
explain-terminology_rejected-action = Vea los detalles técnicos; normalmente hay que corregir el paquete.

explain-version_conflict-title = Modificado por otra persona
explain-version_conflict-cause = El recurso se modificó después de cargarlo, así que guardar sobrescribiría ese cambio.
explain-version_conflict-action = Vuelva a cargar el recurso y repita su cambio.

explain-storage_error-title = No guardado: error de base de datos (%count%)
explain-storage_error-cause = La base de datos falló al escribir. El contenido está bien.
explain-storage_error-action = Reintente los elementos fallidos; si sigue fallando, revise la base de datos.

explain-permission_denied-title = No permitido
explain-permission_denied-cause = Su inicio de sesión no permite esta acción en este endpoint.
explain-permission_denied-action = Pida acceso a un administrador o inicie sesión con otra cuenta.

explain-unknown-title = Fallido (%count%)
explain-unknown-cause = El servidor informó de un error que no clasificó.
explain-unknown-action = Vea los detalles técnicos más abajo.

explain-preview-again = Nueva vista previa
explain-preview_discarded-title = Vista previa descartada
explain-preview_discarded-cause = La vista previa de %package% se descartó, así que ya no se puede instalar desde ella. No se instaló nada.
explain-preview_discarded-action = Genere de nuevo la vista previa del paquete para instalarlo.
explain-preview_consumed-title = Vista previa ya instalada
explain-preview_consumed-cause = La vista previa de %package% ya se usó para una instalación, así que no se puede continuar de nuevo.
explain-preview_consumed-action = Abra esa instalación en Trabajos, o genere de nuevo la vista previa para instalar otra vez.
explain-preview_superseded-title = Vista previa reemplazada
explain-preview_superseded-cause = Una vista previa más reciente de %package% (otras opciones u otra versión) reemplazó a esta, así que no se puede continuar.
explain-preview_superseded-action = Continúe la vista previa más reciente, o genere una nueva.
explain-install_cancelled-title = Instalación cancelada: %written% recursos ya escritos
explain-install_cancelled-cause = La instalación se canceló después de escribir recursos de %package%. Se conservan y quedan registrados en el paquete; no se deshizo nada.
explain-install_cancelled-action = Elimine el paquete para borrar lo escrito, o instálelo de nuevo para terminar.
explain-reindex_running-title = Ya hay una reconstrucción del índice en curso
explain-reindex_running-cause = Solo se ejecuta una reconstrucción de todo el endpoint a la vez.
explain-reindex_running-action = Espere a que termine la reconstrucción en curso; aquí se muestra su progreso.
explain-reindex_failed-title = Falló la reconstrucción del índice de búsqueda
explain-reindex_failed-cause = La reconstrucción se detuvo antes de terminar. Los recursos que no alcanzó aún no se pueden buscar con los nuevos SearchParameters.
explain-reindex_failed-action = Inténtelo de nuevo; si sigue fallando, revise el registro del servidor.
explain-reindex_interrupted-title = El servidor se detuvo durante la reconstrucción
explain-reindex_interrupted-cause = La reconstrucción del índice seguía en curso cuando el servidor se reinició o se detuvo. Nada de lo reconstruido quedó registrado como al día, así que sus tipos siguen pendientes.
explain-reindex_interrupted-action = Reconstruya de nuevo; los tipos pendientes se ofrecen en la cabecera de la página.
explain-reindex_resource_rejected-title = Recursos que el índice de búsqueda no pudo indexar (%count%)
explain-reindex_resource_rejected-cause = El índice de búsqueda rechazó estos recursos (%type%), o no se pudo leer su copia almacenada. Siguen almacenados, pero las búsquedas no los encuentran; reconstruir de nuevo falla igual.
explain-reindex_resource_rejected-action = Abra cada recurso, corríjalo o vuelva a guardarlo y reconstruya su tipo.
explain-reindex-again = Reconstruir de nuevo
