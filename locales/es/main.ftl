# Servidor FHIR Helios — catálogo de mensajes de la interfaz
# Configuración regional: Español (es)
#
# Mantenga las mismas claves que en `en/main.ftl` (la configuración regional
# de origen). Las claves que falten recurren a inglés según la cadena de
# reserva descrita en crates/ui/docs/multi-language.md.

## Marca / términos compartidos

-app-name = MedWeave
-org-name = HealthyMind Tech

## Estructura de página

app-title = { -app-name }
app-short-name = MedWeave
app-product-line = FHIR Server
app-tagline = Infraestructura de datos sanitarios nativa de FHIR

nav-dashboard = Panel
nav-terminology = Terminología
nav-terminology-new-window = Terminología (se abre en una pestaña nueva)
nav-resources = Recursos
nav-settings = Configuración
nav-signout = Cerrar sesión

## Selector de idioma

language-label = Idioma
language-en = Inglés
language-es = Español
language-de = Alemán
language-zh-hant = Chino tradicional
user-menu-label = Menú de la cuenta
user-anonymous = Usuario anónimo
user-local-hint = La autenticación está deshabilitada
user-logout = Cerrar sesión

## Página de inicio

home-lede = Interfaz renderizada en el servidor y basada en HTMX. Este panel se actualiza como un fragmento HTML.

## Panel de estado

status-last-checked = Última comprobación: { $timestamp }

## Panel / estado

dashboard-heading = Panel del servidor
health-status-ok = Todos los sistemas operativos
health-status-degraded = Algunos sistemas están degradados
health-uptime = Tiempo activo: { $duration }

resource-count = { $count ->
    [one] { $count } recurso
   *[other] { $count } recursos
}

## Exploración de terminología

terminology-heading = Servidor de terminología
terminology-lede = Conecte HFS con un servidor de terminología FHIR.
terminology-configured-heading = Servidor de terminología configurado
terminology-configured-body = HFS_TERMINOLOGY_SERVER apunta a una URL válida.
terminology-configured-open = Abrir servidor de terminología
terminology-invalid-heading = HFS_TERMINOLOGY_SERVER no es válida.
terminology-invalid-body = Use una URL HTTP o HTTPS absoluta con un host. Se permiten rutas y una barra final. No incluya credenciales, parámetros de consulta ni fragmentos.
terminology-invalid-note = Actualice la variable de entorno y luego reinicie HFS.
terminology-setup-heading = Conectar un servidor de terminología
terminology-setup-body = Defina HFS_TERMINOLOGY_SERVER con la URL base del servidor de terminología FHIR que debe usar HFS.
terminology-setup-note = Defina la variable en el entorno desde el que se inicia HFS y luego reinicie el servidor.
terminology-search-label = Buscar CodeSystems y ValueSets
terminology-search-placeholder = p. ej. 73211009, «diabetes», http://snomed.info/sct
terminology-display-language = Idioma de visualización
terminology-no-results = No se encontraron conceptos coincidentes.

## Acciones comunes

action-search = Buscar
action-save = Guardar
action-cancel = Cancelar
action-back = Volver
action-retry = Reintentar

## Errores (refleja el texto de OperationOutcome; véase crates/ui/docs/multi-language.md §5)

error-not-found = No se encontró el recurso solicitado.
error-unauthorized = No está autorizado para realizar esta acción.
error-generic = Algo salió mal. Vuelva a intentarlo.

## Página genérica de "no encontrado" (#835): un 404 de página completa dentro
## del shell, distinta de error-not-found (texto de OperationOutcome para
## respuestas de la API).

not-found-title = No encontrado
not-found-text = Esta página no existe, o no está disponible para usted.

## Estructura del panel (Figma «Dashboard V1.1»)

nav-section-work = Trabajo
nav-section-batch-data = Lotes y datos
nav-section-sql-on-fhir = SQL on FHIR
nav-section-server = Servidor
nav-section-tools = Herramientas

nav-home = Inicio
nav-search = Buscar
nav-resource-editor = Editor de recursos
nav-history-versions = Historial y versiones
nav-compartments = Compartimentos
nav-batch-transaction = Lote / Transacción
nav-import = Importar
nav-export = Exportar
nav-sql-view-definitions = Definiciones de vistas
nav-sql-queries = Consultas SQL
nav-sql-views = Vistas SQL
nav-sql-export = Exportación SQL
nav-capability-conformance = Capacidad y conformidad
nav-search-parameters = Parámetros de búsqueda
nav-subscriptions = Suscripciones
nav-tenants = Tenants

## Mantenimiento de tenants (/ui/tenants)

tenants-title = Mantenimiento de tenants
tenants-lede = Aprovisione, inspeccione y elimine los tenants entre los que este servidor aísla los datos.
tenants-unavailable = El registro de tenants no está disponible en este backend de almacenamiento.
tenants-stat-total = Tenants totales
tenants-stat-total-sub = { $count ->
    [one] { $count } registrado
   *[other] { $count } registrados
}
tenants-stat-resources = Recursos almacenados
tenants-stat-resources-sub = en todos los tenants
tenants-search-placeholder = Buscar por nombre o id de tenant…
tenants-add = Añadir tenant
tenants-add-title = Añadir un tenant
tenants-field-id = Id del tenant
tenants-field-id-hint = Se usa en la API (cabecera X-Tenant-ID, prefijo de URL, claim del JWT).
tenants-field-name = Nombre visible (opcional)
tenants-field-name-hint = Una etiqueta legible; no se usa para el enrutamiento.
tenants-add-submit = Aprovisionar tenant
tenants-col-tenant = Tenant
tenants-col-resources = Recursos
tenants-col-created = Creado
tenants-col-actions = Acciones
tenants-empty = Ningún tenant coincide.
tenants-unregistered = sin registrar
tenants-delete = Eliminar tenant
tenants-delete-confirm = ¿Dar de baja el tenant «{ $id }»? Sus datos se conservan salvo que se purguen vía API.
tenants-row-provisioning = Aprovisionando… puede tardar un momento.
tenants-row-failed = No se pudo aprovisionar el tenant.
tenants-dismiss = Descartar
# TODO review (machine translation)
tenants-error-id-empty = El id del tenant no puede estar vacío.
tenants-error-id-too-long = El id del tenant supera los { $max } caracteres.
tenants-error-id-reserved = Ese id está reservado para recursos compartidos internos.
tenants-error-id-invalid-character = El id del tenant solo puede contener letras, dígitos, '-', '_', '.' y '/'.
tenants-error-id-empty-segment = El id del tenant no puede empezar ni terminar con '/' ni contener un segmento vacío.
tenants-error-exists = El tenant '{ $id }' ya existe.
tenants-error-provisioning = El tenant '{ $id }' ya se está aprovisionando.
tenants-error-still-provisioning = El tenant '{ $id }' todavía se está aprovisionando.
tenants-error-not-purged = El tenant '{ $id }' se dio de baja, pero sus datos NO se purgaron: { $detail }
tenants-error-list = No se pudieron listar los tenants: { $detail }
tenants-error-count = No se pudieron contar los recursos: { $detail }
tenants-field-name-placeholder = Clínica Ejemplo
tenants-stat-total-sub-partial = { $count ->
    [one] { $count } registrado · descubrimiento incompleto
   *[other] { $count } registrados · descubrimiento incompleto
}
tenants-stat-resources-sub-stale = en todos los tenants · puede estar desactualizado
tenants-stat-pending = Contando…
tenants-stat-unavailable = No disponible en este momento
tenants-stat-unsupported = No disponible en este almacenamiento
tenants-counts-pending = Contando los recursos de todos los tenants…
tenants-counts-refreshing = Actualizando los recuentos; se muestran los de { $time }.
tenants-counts-ready = Recuento de recursos: { $time }.
tenants-counts-partial = Recuento de recursos: { $time }, pero no se pudieron comprobar todos los tenants.
tenants-counts-stale = Los recuentos de { $time } pueden estar desactualizados: falló el último recuento.
tenants-counts-unavailable = Los recuentos de recursos no están disponibles en este momento.
tenants-counts-unsupported = Este almacenamiento no puede contar los recursos de cada tenant.
tenants-counts-presence = Este almacenamiento indica qué tenants tienen datos, no cuántos recursos.
tenants-counts-approx-pointers = Los recuentos son aproximados: punteros de almacenamiento, recursos eliminados incluidos.
tenants-counts-approx-index = Los recuentos vienen del índice de búsqueda y pueden ir por detrás de las últimas escrituras.
tenants-counts-refresh = Actualizar
tenants-count-pending = Contando…
tenants-count-unknown = Desconocido
tenants-count-unsupported = No se cuenta en este almacenamiento
tenants-count-unavailable = Recuento no disponible
tenants-count-present = tiene datos
tenants-count-present-note = Tiene datos; este almacenamiento no los cuenta
tenants-count-stale = puede estar desactualizado
tenants-count-approx = aproximado, no es un recuento exacto de recursos vivos

tenant-heading = Tenants
tenant-all = Todos los tenants
tenant-search-placeholder = Buscar tenants

theme-toggle-system = Tema: seguir al sistema
theme-toggle-light = Tema: claro
theme-toggle-dark = Tema: oscuro

fhir-version = FHIR { $version }
fhir-version-heading = Versión FHIR

card-resource-types = Tipos de recursos
card-resource-types-sub = usados para { $version }
card-stored-resources = Recursos almacenados
card-stored-resources-sub = en el tenant activo
card-export-jobs = Exportaciones
card-export-jobs-sub = en ejecución ({ $queued } en cola)
card-import-jobs = Importaciones
card-import-jobs-sub = activos
card-jobs-unavailable = no disponible
card-uptime = Tiempo activo
card-uptime-sub = desde el arranque del proceso

chart-title = Recursos FHIR en el tiempo
chart-window = Intervalo de tiempo del gráfico
chart-pick-heading = Tipos de recurso graficados
chart-pick-all = Ver todos los tipos de recurso
chart-pick-filter = Filtrar tipos
chart-empty = Nada que graficar todavía: los recursos almacenados aparecerán aquí a medida que se creen.
# Solo para una build sin proveedor de métricas. Un proveedor que simplemente
# tardó usa chart-pending-note: no deben confundirse nunca (#956).
chart-sample-note = Datos de muestra: esta build no tiene proveedor de métricas en vivo, así que el gráfico de abajo es un marcador de posición, no mediciones.
chart-pending-note = Todavía se están recopilando las cifras en vivo de este intervalo. No se grafica nada hasta que lleguen: no se muestran números de relleno.
chart-pending-empty = Esperando las cifras en vivo…
chart-pending-retry = Reintentar
# #1078: cifras medidas, pero contadas a partir de contadores de escritura en
# memoria, no de una lectura exacta del almacenamiento. Etiqueta, no aviso.
chart-approximate-note = Aproximado: contado a partir de las escrituras recientes y aún en conciliación con el almacenamiento.
chart-approximate-history-note = Aproximado: contado a partir de las escrituras recientes y aún en conciliación con el almacenamiento. Una línea discontinua muestra solo las escrituras registradas desde que los contadores se leyeron del almacenamiento; su historial anterior aún se está cargando.
chart-legend-history-loading = cargando historial
chart-counts-unsupported = Los recuentos de recursos no están disponibles para este backend de almacenamiento.
chart-counts-unsupported-note = Este backend de almacenamiento no puede contar los recursos almacenados, por lo que no se muestran totales ni gráfico. Esto no significa que el tenant esté vacío.
chart-withheld = Las cifras de recursos no se muestran sin un inicio de sesión verificado.
chart-withheld-note = No se muestran totales ni gráfico: esta petición no lleva un inicio de sesión verificado, así que el servidor no puede saber de qué tenant puede mostrar las cifras. Esto no significa que el tenant esté vacío.
# #1078: cuándo se leyeron las cifras de la página. $time es una hora UTC,
# precedida de la fecha cuando no es de hoy (p. ej. "14:02:31 UTC").
chart-as-of = Última lectura: { $time }.
search-index-rebuilding = Reconstruyendo el índice de búsqueda: { $percent } % ({ $processed } de { $total } recursos). Las búsquedas pueden omitir recursos almacenados hasta que termine.
search-index-rebuilding-counting = Reconstruyendo el índice de búsqueda. Las búsquedas pueden omitir recursos almacenados hasta que termine.
search-index-rebuild-failed = { $errors ->
    [one] La última reconstrucción del índice de búsqueda dejó un recurso sin indexar. Las búsquedas no lo encuentran hasta que una reconstrucción termine bien; GET $reindex-status/{ $job } indica cuál.
   *[other] La última reconstrucción del índice de búsqueda dejó { $count } recursos sin indexar. Las búsquedas no los encuentran hasta que una reconstrucción termine bien; GET $reindex-status/{ $job } indica cuáles.
  }
search-index-rebuild-failed-job = La última reconstrucción del índice de búsqueda falló antes de terminar. Las búsquedas pueden omitir recursos almacenados hasta que una reconstrucción termine bien; GET $reindex-status/{ $job } indica el motivo.
search-index-pending = { $types ->
    [one] Un tipo de recurso ({ $count } recursos) aún no se puede buscar por los SearchParameter cambiados: su índice de búsqueda necesita reconstruirse.
   *[other] { $types } tipos de recurso ({ $count } recursos) aún no se pueden buscar por los SearchParameter cambiados: su índice de búsqueda necesita reconstruirse.
  }
search-index-pending-go = Reconstruir en Paquetes IG
chart-table-toggle = Ver como tabla
chart-table-when = Momento
chart-focus-series = Enfocar esta serie
chart-unfocus-series = Mostrar todas las series

## Pie de página

footer-copyright = © { $year } { -org-name }

## Historial y versiones (#236)

history-heading = Historial y versiones
history-lede = Compare dos versiones de un recurso. El almacenamiento está totalmente versionado; esto lo lee con la API estándar _history y vread.
history-type-label = Tipo de recurso
history-id-label = Id del recurso
history-id-placeholder = id del recurso
history-load = Cargar
history-tabs-label = Alcance del historial
history-tab-instance = Instancia
history-tab-type = Feed por tipo
history-tab-system = Feed del sistema
history-versions-label = Versiones
history-current = actual
history-op-create = creado
history-op-update = actualizado
history-op-patch = parcheado
history-op-delete = eliminado
history-op-version = versión
history-from = Desde
history-to = Hasta
history-show-metadata = Mostrar cambios de metadatos
history-empty = Cargue un recurso y elija dos versiones para comparar.
history-load-error = No se pudo cargar el historial de ese recurso.
history-not-found = No hay historial para ese recurso — revise el tipo y el id.
history-feed-resource = Recurso
history-feed-version = Versión
history-feed-interaction = Interacción
history-feed-when = Cuándo
history-feed-more = Cargar más
history-feed-empty = Todavía no hay entradas de historial.
history-feed-loading = Cargando el historial…
history-feed-error = No se pudo cargar el historial.
history-diff-heading = { $from }
history-metadata-hidden = { $count ->
    [one] { $count } cambio de metadatos oculto
   *[other] { $count } cambios de metadatos ocultos
}
history-textual = Ver diff de texto completo
history-changes-truncated = Solo se muestran los primeros { $count } cambios de campo; estas versiones difieren en más.
history-textual-truncated = Solo se muestran las primeras { $count } líneas; estas versiones son demasiado distintas para una vista completa línea por línea.
history-only-metadata = Entre estas versiones solo cambiaron los metadatos.
history-identical = Estas dos versiones son idénticas.
history-deleted = { $version } es una eliminación — no hay contra qué comparar.
history-parse-error = No se pudieron leer esas versiones como JSON.
## Shared search builder (#234)

queries-run = Ejecutar
queries-delete = Eliminar

## Visor de SearchParameters (#238)

sp-heading = Parámetros de búsqueda
sp-lede = Explore los parámetros con los que este servidor resuelve las búsquedas, filtrados por tipo de recurso base. Los parámetros almacenados se pueden crear, editar y eliminar; el registro recoge los cambios por tenant.
sp-version-label = Versión FHIR
sp-degraded = Los parámetros de búsqueda no se pudieron cargar de este servidor en este momento — la auto-llamada a /SearchParameter falló (con autenticación habilitada esto suele significar que el token de servicio saliente falta o es inválido). La página reintenta en la siguiente petición.
sp-degraded-unsupported = Los parámetros de búsqueda no se pueden listar en este almacenamiento: la llamada a /SearchParameter respondió 501 Not Implemented porque el backend no tiene búsqueda para este tipo.
sp-empty = Este servidor no tiene parámetros de búsqueda guardados para esta versión de FHIR, así que no hay nada que listar.
sp-rail-label = Filtro de recursos
sp-rail-search = Filtrar tipos
sp-rail-recent = Usados recientemente
sp-rail-types = Tipos de recurso
sp-rail-all = Todos los tipos
sp-facet-type = Tipo
sp-facet-type-label = Filtrar por tipo de parámetro
sp-facet-source = Origen
sp-facet-source-label = Filtrar por origen
sp-source-embedded = embebido
sp-source-stored = almacenado
sp-source-config = configuración
sp-chip-conflict = conflicto
sp-chip-duplicate = misma definición
sp-chip-overrides = anula la spec
sp-chip-shadowed = eclipsado
sp-col-code = Código
sp-col-type = Tipo
sp-col-base = Base
sp-col-expression = Expresión
sp-col-source = Origen
sp-total = { $count } parámetros
sp-pagination-label = Páginas
sp-page-prev = Anterior
sp-page-next = Siguiente
sp-detail-label = Detalle del parámetro
sp-detail-close = Cerrar detalle
sp-detail-readonly = Parámetro de la especificación (compilado desde el archivo de datos) — solo lectura.
sp-field-url = URL canónica
sp-field-name = Nombre
sp-field-status = Estado
sp-field-base = Tipos de recurso base
sp-field-expression = Expresión FHIRPath
sp-field-description = Descripción
sp-field-target = Tipos destino
sp-field-components = Componentes
sp-status-hint = El cargador promueve el estado draft de la especificación a active al cargar.
sp-note-conflict = (base, code) duplicado dentro del mismo origen que { $url } — el registro rechaza esta colisión (DuplicateCode).
sp-note-duplicate = Misma definición que { $url }: tipo y expresión idénticos, la búsqueda se comporta igual sea cual sea la que conserve el registro. No hay nada que corregir.
sp-note-overrides = Anula a { $url } en (base, code): una definición almacenada tiene precedencia sobre el parámetro de la spec, así que esta resuelve las búsquedas. El registro emite un WARN con ambas URLs.
sp-note-shadowed = Eclipsado por { $url } en (base, code): un origen de mayor precedencia resuelve las búsquedas de este slot.
sp-note-empty-expression = Expresión vacía: el extractor no indexa ninguna fila, así que toda búsqueda con este parámetro devuelve vacío en silencio.
sp-note-no-target = Parámetro de referencia sin tipos destino: la búsqueda encadenada no puede resolver el tipo referenciado.
sp-note-choice-type = Expresión de tipo choice: el extractor reescribe ofType(T) / as T al elemento concreto (por ejemplo valueQuantity) antes de evaluar contra el JSON almacenado.
sp-new = Nuevo parámetro de búsqueda
sp-edit = Editar
sp-delete = Eliminar
sp-delete-confirm = ¿Eliminar este parámetro de búsqueda almacenado? Las búsquedas que lo usan dejarán de coincidir cuando el registro se actualice.
cmp-new = Nueva definición de compartimento
cmp-edit = Editar
cmp-delete = Eliminar
cmp-delete-confirm = ¿Eliminar esta definición de compartimento? Sus rutas de compartimento dejarán de resolverse.
crud-delete-failed = No se pudo eliminar el elemento.

## Visor y probador de compartments (#237)

cmp-heading = Compartimentos
cmp-lede = Las definiciones de compartment con las que este servidor enruta las peticiones /{"{"}compartment{"}"}/{"{"}id{"}"}/{"{"}type{"}"}, y un probador que responde: ¿está este tipo en este compartment, mediante qué parámetros, y qué búsqueda ejecuta el servidor?
cmp-rail-label = Definiciones de compartment
cmp-rail-heading = Compartimentos
cmp-degraded = Las definiciones de compartimento no se pudieron cargar de este servidor en este momento — la auto-llamada a /CompartmentDefinition falló (con autenticación habilitada esto suele significar que el token de servicio saliente falta o es inválido). La página reintenta en la siguiente petición.
cmp-degraded-unsupported = Las definiciones de compartimento no se pueden listar en este almacenamiento: la llamada a /CompartmentDefinition respondió 501 Not Implemented porque el backend no tiene búsqueda para este tipo.
cmp-empty = Este servidor no tiene definiciones de compartimento guardadas para esta versión de FHIR, así que no hay nada que listar.
cmp-rail-note = Las definiciones son recursos almacenados, sembrados desde la especificación FHIR al arrancar. Las ediciones y eliminaciones aquí son por tenant.
cmp-tabs-label = Secciones del compartment
cmp-tab-definition = Definición
cmp-tab-members = Miembros
cmp-tab-tester = Probador
cmp-field-code = Código
cmp-field-status = Estado
cmp-field-url = URL canónica
cmp-field-version = Versión
cmp-field-publisher = Editor
cmp-field-description = Descripción
cmp-field-search = Búsqueda
cmp-field-experimental = Experimental
cmp-search-why = Apagado significaría que ninguna ruta de compartment resuelve para este compartment.
cmp-on = activado
cmp-off = desactivado
cmp-yes = sí
cmp-no = no
cmp-readonly-note = Solo lectura: estos valores provienen de las definiciones de la especificación compiladas en el servidor.
cmp-filter-members = Miembros
cmp-filter-all = Todos los tipos
cmp-filter-excluded = Excluidos
cmp-member = miembro
cmp-excluded = excluido
cmp-tester-id = Id
cmp-tester-target = Tipo destino (o *)
cmp-tester-run = Probar
cmp-result-member = ✓ miembro — vía { $params }
cmp-result-flat = // búsqueda plana equivalente
cmp-result-member-note = El servidor resuelve la ruta de compartment a esta búsqueda sobre los parámetros de referencia del tipo.
cmp-result-self = ✓ miembro — el propio recurso del compartment ({"{"}def{"}"})
cmp-result-self-note = La instancia del compartment está trivialmente en su propio compartment; la ruta lee el recurso directamente.
cmp-result-notmember = ✕ { $type } no es miembro de este compartment
cmp-result-notmember-note = El servidor devuelve 404 con un OperationOutcome para tipos que no son miembros del compartment.
cmp-result-fanout = Se expande a { $count } tipos miembro
cmp-result-fanout-note = Los tipos excluidos se omiten, no fallan — el fan-out descarta los tipos no miembro en lugar de dar error.
queries-builder-heading = Constructor de búsquedas
queries-url-label = URL de búsqueda FHIR
queries-url-placeholder = GET /Patient?name=smith&birthdate=ge1980-01-01
queries-recent = Recientes
queries-recent-heading = Búsquedas recientes
queries-recent-empty = Aún no hay búsquedas recientes — ejecute una para registrarla aquí.
queries-invalid-url = Escriba una búsqueda como GET /Patient?name=smith — el tipo de recurso sale de la ruta.
queries-invalid-fhir-escape = Esta consulta contiene un escape FHIR no válido. Corrija el valor escapado antes de editarlo visualmente.

queries-conditions = Condiciones
queries-add-condition = Añadir condición
queries-includes = Inclusiones
queries-result-controls = Controles de resultado
queries-remove = Quitar
queries-match-is = es
queries-or = + o
plain-pill = En lenguaje claro
plain-find = Buscar registros de {"{type}"}
plain-read = Abrir {"{type}"} {"{id}"}
plain-clause = {"{path}"} {"{verb}"} {"{value}"}
plain-clause-no-value = {"{path}"} {"{verb}"}
plain-and = y
plain-or = o
plain-arrow = {" "}→
plain-has = que tienen un {"{type}"} relacionado cuyo {"{param}"} {"{verb}"} {"{value}"}
plain-has-no-value = que tienen un {"{type}"} relacionado cuyo {"{param}"} {"{verb}"}
plain-include = Devolviendo también el {"{param}"} de cada {"{type}"}{"{target}"}
plain-revinclude = Más cada {"{type}"} cuyo {"{param}"} apunta aquí
plain-iterate = (repetidamente)
plain-count = Mostrando {"{n}"} por página
plain-unknown-param = "{"{param}"}" no es un parámetro de búsqueda de {"{type}"}
plain-sort = Ordenado por {"{sort}"}
plain-verb-is = es
plain-verb-contains = contiene
plain-verb-exact = es exactamente
plain-verb-missing = está presente/ausente
plain-verb-missing-true = está ausente
plain-verb-missing-false = está presente
plain-verb-not = no es
plain-verb-text = coincide con el texto
plain-verb-in = está en el value set
plain-verb-not-in = no está en el value set
plain-verb-identifier = tiene el identificador
plain-verb-of-type = tiene un identificador de tipo
plain-verb-ge = es igual o posterior a
plain-verb-le = es igual o anterior a
plain-verb-gt = es posterior a
plain-verb-lt = es anterior a
plain-verb-ne = no es
plain-verb-eq = es
plain-verb-sa = comienza después de
plain-verb-eb = termina antes de
plain-verb-ap = es aproximadamente
queries-related-heading = Incluir datos relacionados
queries-related-sub = Añade recursos conectados a los resultados.
queries-related-add-include = Incluir un recurso al que apunta
queries-related-add-revinclude = Incluir recursos que apuntan aquí
queries-iterate = Iterar
queries-sort-label = Orden
queries-sort-default = Predeterminado
queries-sort-recent = Más recientes
queries-sort-oldest = Más antiguos
queries-sort-id = ID
queries-modify-heading = Modificadores
queries-mod-exact = valor completo, incl. mayúsculas y acentos
queries-mod-contains = coincide en cualquier parte del texto
queries-mod-missing = el campo está presente / ausente
queries-mod-text = tratamiento avanzado de texto
queries-mod-not = ningún valor coincide
queries-mod-above = este o un ancestro
queries-mod-below = este o un descendiente
queries-mod-in = miembro del value set
queries-mod-not-in = no es miembro del value set
queries-mod-identifier = compara la referencia por identificador
queries-mod-of-type = compara tipo, sistema y valor del identificador
queries-chain-into = Filtrar por una propiedad del recurso referenciado
queries-chain-any-target = cualquiera
queries-has-pill = tiene un recurso relacionado
queries-has-type-placeholder = tipo de recurso
queries-has-via = enlazado vía
queries-has-where = donde su
queries-add-has = ⧉ Filtrar un recurso que enlaza aquí
queries-param-placeholder = parámetro
queries-param-none = Ningún parámetro coincide
queries-param-unknown = No es un parámetro de búsqueda de {"{type}"}. Elija uno de la lista.
queries-value-placeholder = valor
queries-results = Resultados
queries-results-total = { $count } resultados
queries-results-total-partial = { $count }+ resultados
queries-results-included = { $count } incluidos
queries-results-empty = Sin resultados.
queries-searching = Buscando…
queries-search-elapsed = { $seconds } segundos transcurridos
queries-search-cancel = Cancelar
queries-search-slow = Esta búsqueda está tardando más de lo esperado. Puede seguir esperando o cancelarla.
queries-search-keep-waiting = Seguir esperando
queries-results-previous = Resultados anteriores
queries-col-updated = Actualizado
queries-copy-id = Copiar id
queries-copied = Copiado
queries-prev = Anterior
queries-next = Siguiente
queries-results-fetch-error = No se pudieron cargar los resultados desde { $origin }. Revise HFS_BASE_URL e inténtelo de nuevo.

queries-rail-heading = Tipos de recurso
queries-rail-filter = Filtrar tipos

## Búsqueda — lenguaje natural y constructor visual (#255)

search-heading = Buscar recursos
search-lede = Describa lo que busca o arme la consulta a mano. En ambos casos obtiene una búsqueda FHIR que puede leer, corregir y ejecutar.
search-query-tag = CONSULTA
search-copy = Copiar la consulta

search-mode-label = Cómo escribir la consulta
search-mode-nl = Lenguaje natural
search-mode-builder = Constructor visual

search-nl-label = Describe la búsqueda
search-nl-placeholder = Describa lo que busca — p. ej. pacientes de apellido Smith nacidos después de 1980
search-nl-hint = Su texto y los parámetros de búsqueda de este servidor van al modelo de lenguaje; los datos de pacientes, nunca. La consulta generada se muestra abajo para que la revise y la ejecute.
search-nl-working = Traduciendo…
search-nl-caveats = Tenga en cuenta:
search-nl-unsupported = Eso no es una búsqueda que este servidor pueda ejecutar. Pruebe a describir los registros que quiere encontrar.

search-nl-example-1 = Pacientes mujeres mayores de 65 con diagnóstico de diabetes
search-nl-example-2 = Observaciones de los últimos 30 días, las más recientes primero
search-nl-example-3 = Encuentros en Boston General todavía en curso

search-setup-heading = La búsqueda en lenguaje natural está disponible
search-setup-body = Convierte descripciones en lenguaje llano en consultas de búsqueda FHIR. Necesita una clave de API de un modelo de lenguaje — el servidor la lee del entorno y nunca llega a esta página. Mientras no haya una, use el constructor visual de abajo.
search-setup-key-placeholder = su clave de API
search-setup-disable = Para eliminar la función por completo — endpoint, página y este aviso — defina HFS_NL_SEARCH_ENABLED=false.
search-setup-docs = Leer el instructivo

## Editor de recursos (#264)

editor-heading = Editor de recursos
editor-lede = Edite un recurso contra su esquema: añada cualquier elemento que el esquema permita, a cualquier profundidad — incluidas extensiones, en cualquier nodo que las acepte.
editor-title = Editar recurso
editor-view-label = Cómo editar
editor-view-form = Formulario guiado
editor-view-json = JSON
editor-save = Guardar cambios
editor-delete = Eliminar
editor-remove = Quitar este nodo
editor-saved = Guardado.
# Header notice while creating a document that carries an id (#1751).
editor-save-target = Se guardará como { $target }
editor-id-exists = { $target } ya existe. Al guardar se agregará una nueva versión.
editor-id-exists-confirm = Guardar nueva versión
# Shared unsaved-changes tracker (#1240): the pill next to a Save button and
# the confirm shown for in-page closes (a modal, an addbox disclosure).
unsaved-changes = Cambios sin guardar
unsaved-discard-confirm = Hay cambios sin guardar. ¿Descartarlos y cerrar?
unsaved-leave-confirm = Hay cambios sin guardar. ¿Descartarlos y salir de esta página?
unsaved-leave-action = Descartar y salir
# The shared in-page confirmation's confirm button (#1667); its cancel
# button reuses action-cancel.
confirm-dialog-ok = Confirmar
editor-load-error = No se pudo cargar ese recurso.
editor-load-not-found = No existe ningún { $type } con id { $id } en este servidor — compruebe el id o vuelva a la lista.
editor-confirm-delete = ¿Eliminar este recurso? No se puede deshacer.
editor-invalid-json = Eso no es JSON válido, así que no puede editarse como formulario. Su texto queda intacto.
editor-source-hint = Edite aquí o en el formulario guiado: los dos muestran siempre el mismo documento.
editor-format = Formatear
editor-format-title = Formatear el documento (Shift+Alt+F)
editor-format-invalid = Corrija los errores de sintaxis del JSON antes de formatear.

editor-add = Añadir elemento
editor-add-close = Cerrar
editor-add-added = añadido
editor-add-undo = Deshacer
editor-collection-add = Añadir
editor-add-undo-pending = Deshacer no está disponible mientras se actualiza el formulario.
editor-add-undo-unavailable = Deshacer ya no está disponible porque el documento cambió.
editor-update-failed = No se pudo actualizar el formulario. Reintente el campo modificado antes de añadir o eliminar un elemento.
editor-add-elements = Elementos
editor-add-extensions = Extensiones
editor-must-support-badge = MS
editor-binding-hint = Ligado a un value set — los códigos salen de él; se muestra la fuerza
editor-legend-live = Se comprueba al escribir: estructura, cardinalidad, bindings requeridos
editor-legend-save = Se comprueba al guardar: constraints y terminología
vd-form-legend-live = Se comprueba al escribir: estructura, cardinalidad, bindings requeridos y sintaxis FHIRPath / reglas SQL-on-FHIR
vd-form-invalid-chip = JSON no válido
lib-form-legend-live = Se comprueba al escribir: estructura, cardinalidad, bindings requeridos
lib-form-legend-save = Se comprueba al guardar: tipo de Library de SQL on FHIR y el adjunto SQL
lib-form-legend-content = El adjunto SQL (content) no aparece aquí: se edita en la tarjeta SQL de abajo
editor-deferred-badge = al guardar
editor-deferred-hint = Los códigos se verifican contra el value set al guardar (y en vivo en el picker si hay servidor de terminología configurado)
editor-must-support-hint = Must-support: se espera que los consumidores de este perfil manejen este elemento
editor-add-filter = Filtrar elementos y extensiones
editor-add-another = añadir otro
editor-pick-type = Elija un tipo…
editor-extension-url = URL de la extensión
editor-add-extension = Añadir extensión

editor-valid = Sin problemas.
editor-issues = { $count ->
    [one] { $count } problema
   *[other] { $count } problemas
}

editor-modifier-badge = modificadora
editor-modifier-warning = Una extensión modificadora cambia el significado del recurso. Un sistema que no la reconozca debe negarse a procesarlo.
editor-unknown-badge = fuera del esquema
editor-unknown-hint = El esquema no describe este elemento. Se muestra para que no se pierda en silencio, y se conserva al guardar.

editor-primitive-extension-badge = + extensión
editor-primitive-extension-hint = Este valor lleva extensiones propias (un hermano `_` en el JSON). Se conservan al guardar.

editor-collapse-all = Colapsar todo
editor-expand-all = Expandir todo
json-view-toggle-fold = Alternar sección JSON
editor-versions = Versiones
editor-versions-none = Sin versiones anteriores.
editor-versions-diff = Diferencias
editor-versions-all = Todas las versiones y diferencias
## Historial y versiones (#236)

## Espacio de recursos (#282)

resources-heading = Recursos
resources-lede = Explore, busque, cree y edite recursos FHIR. Busque en lenguaje natural o arme la consulta a mano, y abra cualquier resultado para editarlo.
resources-create = Crear recurso
resources-create-typed = Crear { $type }
resources-create-invalid-type = Este tipo de recurso no está disponible en la versión FHIR seleccionada. Corrija la consulta o elija un tipo de la lista.
resources-create-not-advertised = Este servidor no permite crear este tipo de recurso. Aún puede buscarlo.
resources-create-schema-unavailable = Este tipo de recurso no tiene un esquema de edición en la versión FHIR seleccionada, por lo que la UI no puede crearlo de forma segura.
resources-create-metadata-unavailable = Las capacidades del servidor no están disponibles. La creación seguirá deshabilitada hasta que la UI pueda verificarlas.
resources-save-blocked = Corrija los problemas de validación antes de guardar.
resources-save-invalid = El JSON no es válido — corríjalo antes de guardar.
resources-edit-title = Editar recurso
resources-tab-edit = Editar
resources-tab-history = Historial
resources-types-heading = Tipos de recurso
rail-all-types-heading = Todos los tipos
rail-count-approximate = Aproximado: contado a partir de las escrituras recientes y aún en conciliación con el almacenamiento.

queries-saved-group = Guardadas

nav-collapse = Colapsar menú
nav-menu-open = Abrir el menú de navegación
nav-menu-close = Cerrar el menú de navegación
nav-main = Navegación principal

batch-heading = Lote / Transacción
batch-lede = Suba un Bundle FHIR, revise las acciones que va a ejecutar, ejecútelo contra este servidor y lea el resultado de cada entrada.
batch-upload = Subir
batch-drop-hint = Suelte aquí un archivo JSON de bundle
batch-drop-browse = o haga clic para explorar
ui-drop-tap = Toque para elegir un archivo
batch-invalid-json = Ese fichero no es JSON válido.
batch-not-a-bundle = Ese JSON no es un Bundle FHIR.
batch-bad-type = Aquí solo se ejecutan Bundles de tipo batch o transaction.
batch-request = Petición
batch-entries = entradas
batch-semantics-batch = Batch: las entradas se ejecutan de forma independiente — una entrada fallida no detiene ni deshace las demás.
batch-semantics-transaction = Transaction: todo o nada — si alguna entrada falla, el servidor revierte el bundle completo.
batch-tab-actions = Acciones
batch-tab-json = JSON del bundle
batch-no-body = (sin cuerpo — esta entrada solo direcciona un recurso)
batch-cancel = Cancelar
batch-execute = Ejecutar
batch-plan-heading = Plan de ejecución
batch-done = Hecho
batch-response-heading = Resultados por acción
batch-sum-created = creados
batch-sum-updated = actualizados
batch-sum-other = lecturas/otros
batch-sum-failed = fallidos
batch-request-failed = La petición falló.
batch-reading = Leyendo el bundle…
batch-executing = Ejecutando…
batch-read-failed = No se pudo leer el archivo.

## Bulk Import workspace (#527)

bulk-import-title = Importación masiva
bulk-import-lede = Envíe conjuntos de datos FHIR precoordinados a un Data Recipient con la operación $bulk-submit de Bulk Data.
bulk-import-detail-lede = Los manifests, el estado y el registro de ejecución de este envío.
bulk-import-new = Nueva submission
bulk-import-create-title = Crear Bulk Submission
bulk-import-field-name = Nombre de la submission
bulk-import-auth = Autenticación
bulk-import-auth-none = Ninguna
bulk-import-auth-none-hint = No se enviará cabecera de autorización.
bulk-import-auth-backend = Autenticación backend services
bulk-import-auth-backend-hint = Obtiene un token de acceso y lo envía como Bearer en la cabecera de autorización.
bulk-import-field-client-id = ID de cliente
bulk-import-field-client-id-hint = Registre este proveedor de datos con el receptor y obtenga un client ID.
bulk-import-field-token-url = URL del token
bulk-import-field-token-url-hint = URL del endpoint de token del servidor de autorización.
bulk-import-jwks-hint = Registre la clave pública de este servidor con el destinatario mediante la URL de JWKS:
bulk-import-test-auth = Probar autenticación
bulk-import-test-auth-ok = Autenticación correcta.
bulk-import-create-submit = Enviar
bulk-import-advanced = Opciones avanzadas
bulk-import-unavailable = El backend de almacenamiento no aloja el settings store; no se pueden guardar submissions.
bulk-import-save-failed = No se pudo guardar la submission. El log del servidor tiene el detalle.
bulk-import-submissions = Submissions
bulk-import-records = registros
bulk-import-col-name = Nombre
bulk-import-col-status = Estado
bulk-import-col-created = Creada
bulk-import-col-destination = Destino
bulk-import-empty = Aún no hay submissions. Cree una para empezar.
bulk-import-all = Todas las submissions
bulk-import-status-not-started = Sin iniciar
bulk-import-status-in-progress = En curso
bulk-import-status-stopped = Detenida
bulk-import-status-completed = Completada
bulk-import-status-failed = Fallido
bulk-import-status-error = El último cambio de estado no llegó al receptor de datos, así que esta submission sigue igual: inténtelo de nuevo. ({ $detail })
bulk-import-status-pending = El último cambio de estado no llegó al receptor de datos; se conserva y se reenviará automáticamente mientras esta página siga abierta. ({ $detail })
bulk-import-detail-recipient = Receptor de datos
bulk-import-detail-id = ID de submission
bulk-import-detail-submitter = Remitente
bulk-import-detail-created = Creada
bulk-import-detail-status = Estado
bulk-import-detail-auth = Autenticación
bulk-import-abort = Abortar
bulk-import-mark-completed = Marcar completada
bulk-import-delete = Eliminar
bulk-import-edit = Editar
bulk-import-edit-title = Editar submission
bulk-import-edit-submit = Guardar cambios
bulk-import-field-manifest-url = URL del manifest
bulk-import-field-manifest-url-hint = URL de un Bulk Export Manifest con un conjunto de datos FHIR precoordinado.
bulk-import-field-output-format = Formato
bulk-import-field-output-format-hint = El formato de los archivos Bulk Data del manifest.
bulk-import-field-headers = Cabeceras de petición de archivos
bulk-import-field-headers-hint = Cabeceras HTTP que el receptor debe usar al pedir un archivo de datos, una "Nombre: valor" por línea.
bulk-import-log = Registro de la submission
bulk-import-log-empty = Todavía no se ha enviado nada.
bulk-import-field-submitter-system = Sistema del remitente
bulk-import-field-submitter-value = Valor del remitente
bulk-import-field-submitter-hint = Debe coincidir con un identificador registrado con el receptor (coordinado fuera de banda). Déjelo vacío para usar los valores generados.
bulk-import-processing = Procesando
bulk-import-processing-waiting = Esperando el primer reporte de estado del receptor…
bulk-import-result = Resultado
bulk-import-result-finished = Procesamiento terminado a las
bulk-import-result-outputs = Archivos de salida
bulk-import-result-errors = Archivos de error
bulk-import-result-warnings = Avisos
bulk-import-result-warnings-note = { $count ->
    [one] { $count } recurso marcado con avisos (p. ej., en reindexación para búsqueda)
   *[other] { $count } recursos marcados con avisos (p. ej., en reindexación para búsqueda)
}
ui-cancel = Cancelar
ui-close = Cerrar
ui-combobox-selected-label = Elementos seleccionados
ui-combobox-remove = Quitar
ui-combobox-added = Añadido
ui-combobox-removed = Quitado
ui-combobox-loading = Cargando sugerencias…
ui-combobox-results-updated = Sugerencias disponibles:
ui-combobox-error = No se pudieron cargar las sugerencias. Inténtelo de nuevo.
ui-combobox-name-now = ahora { $name }
ui-combobox-footer-total = { $count } coincidencias · desplázate para ver más
ui-combobox-footer-more = Hay más coincidencias · desplázate para ver más
ui-combobox-footer-end = Fin de los resultados
ui-combobox-loading-more = Cargando más coincidencias…
editor-orphans-title = Estos problemas aún no tienen campo — añada los elementos para corregirlos
editor-too-large = Este documento es demasiado grande para el formulario guiado. Edítelo en la vista JSON: se sigue comprobando mientras escribe y se puede guardar.
editor-too-large-issues = Los primeros problemas de este documento
editor-hint-date = FHIR date: YYYY, YYYY-MM o YYYY-MM-DD
editor-hint-datetime = FHIR dateTime: YYYY, YYYY-MM, YYYY-MM-DD o un timestamp completo con zona horaria (2024-05-17T14:30:00+02:00)
editor-hint-time = FHIR time: HH:MM:SS
editor-hint-instant = FHIR instant: timestamp completo con zona horaria, p. ej. 2024-05-17T14:30:00.000Z

## Página de suscripciones (#580)

subs-title = Suscripciones
subs-lede = Vista de solo lectura del motor de suscripciones: cada suscripción registrada, su canal, estado en vivo y contadores de entrega.
subs-unavailable = El motor de suscripciones no está habilitado en este servidor.
subs-unavailable-how = Actívelo iniciando HFS con:
subs-empty = No hay suscripciones registradas para este tenant.
subs-card-failing = Fallando
subs-card-failing-sub = Requiere atención
subs-card-idle = Inactivas
subs-card-idle-sub = Sin clientes
subs-card-active = Activas
subs-card-active-sub = entregando
subs-card-delivered = Entregadas en 24 h
subs-card-delivered-sub = { $rate }% al primer intento
subs-card-delivered-none = sin entregas en la ventana
subs-table-heading = Suscripciones
subs-sort = Ordenar
subs-sort-status = Estado
subs-sort-sent = Más enviadas
subs-sort-fails = Racha de fallos
subs-col-subscription = Suscripción
subs-col-channel = Canal
subs-col-status = Estado
subs-col-last24 = Últimas 24 h
subs-col-sent = Enviadas
subs-col-fails = Racha de fallos
subs-state-active = Activa
subs-state-error = Error
subs-state-idle = 0 clientes
subs-state-requested = Solicitada
subs-state-off = Apagada

## Bulk Export workspace (#537)

bulk-export-title = Exportación masiva
bulk-export-lede = Extraiga datos de este servidor como archivos NDJSON con la operación $export de FHIR Bulk Data.
bulk-export-active-title = Exportaciones
bulk-export-new = Nueva exportación
bulk-export-unavailable = El backend de almacenamiento no aloja el settings store; no se pueden rastrear los trabajos de exportación.
bulk-export-scope = ¿Qué desea exportar?
bulk-export-scope-system = Todo
bulk-export-scope-system-hint = El servidor completo — cada tipo de recurso que seleccione abajo.
bulk-export-scope-patient = Pacientes
bulk-export-scope-patient-hint = Todos los pacientes, o solo los que elija, con los registros que les pertenecen. Nada ajeno a pacientes.
bulk-export-scope-group = Grupo
bulk-export-scope-group-hint = Solo los miembros de una cohorte ya definida.
bulk-export-field-group-id = ID del grupo
bulk-export-field-group-id-hint = Requerido para el alcance Grupo: el id del Group FHIR a exportar.
bulk-export-field-patients = Pacientes
bulk-export-field-patients-placeholder = Buscar pacientes
bulk-export-field-patients-hint = Busque por nombre, apellido o identificador exacto. Déjelo vacío para exportar todos los pacientes.
bulk-export-field-patients-fallback-placeholder = IDs FHIR de pacientes
bulk-export-field-patients-fallback-hint = Introduzca IDs lógicos FHIR exactos separados por comas o saltos de línea. Déjelo vacío para exportar todos los pacientes.
bulk-export-field-patients-id-only-hint = Busque por ID FHIR exacto. Déjelo vacío para exportar todos los pacientes.
bulk-export-patient-options-empty = No se encontraron pacientes coincidentes.
bulk-export-patient-invalid = Introduzca solo IDs lógicos de Patient válidos, separados por comas o saltos de línea.
bulk-export-field-name = Nombre
bulk-export-field-name-placeholder = Registro de diabetes 2024
bulk-export-name-required = Introduzca un nombre para esta exportación.
bulk-export-types = Tipos de recurso
bulk-export-all-resources = Todos los recursos
bulk-export-narrow = Acotar
bulk-export-field-elements = Elementos FHIR
bulk-export-field-type-filter = Filtro por tipo
bulk-export-field-since = Desde
bulk-export-since-all = Todo el tiempo
bulk-export-since-day = Último día
bulk-export-since-week = Últimos 7 días
bulk-export-since-month = Últimas 4 semanas
bulk-export-since-custom = Personalizado
bulk-export-field-since-custom = Instante personalizado
bulk-export-since-invalid = Introduzca un instante FHIR válido, como 2026-08-01T00:00:00Z.
bulk-export-field-until = Hasta
bulk-export-field-until-hint = Límite superior opcional. RFC 3339, p. ej. 2026-08-01T00:00:00Z.
bulk-export-until-before-since = «Hasta» no puede ser anterior a «Desde».
bulk-export-window-since = Desde
bulk-export-window-until = Hasta
bulk-export-start = Iniciar exportación
bulk-export-clear = Limpiar
bulk-export-files-count = { $count ->
    [one] { $count } archivo
   *[other] { $count } archivos
}
bulk-export-summary-count = { $count ->
    [one] { $count } exportación
   *[other] { $count } exportaciones
} · { $running } en curso
bulk-export-none = Aún no hay exportaciones. Use Nueva exportación para iniciar una.
bulk-export-status-in-progress = En curso
bulk-export-status-complete = Completada
bulk-export-status-failed = Fallida
bulk-export-status-cancelled = Cancelada
bulk-export-progress = Progreso
bulk-export-progress-waiting = Esperando el primer reporte de estado…
bulk-export-writing = Escribiendo { $name }
bulk-export-types-progress = { $done } de { $total } tipos
bulk-export-files = Archivos
bulk-export-finished-in = terminada en
bulk-export-error = Error
bulk-export-cancel = Cancelar
bulk-export-cancel-refused = El servidor rechazó la cancelación:
bulk-export-retry = Reintentar
bulk-export-run-again = Volver a ejecutar
bulk-export-download-all = Descargar todos los recursos
bulk-export-download-all-aria = Descargar todos los recursos de { $name }
bulk-export-view-files = Ver archivos
bulk-export-more-actions = Más acciones
bulk-export-delete = Eliminar
bulk-export-delete-aria = Eliminar la exportación { $name }
bulk-export-delete-warning = ¿Eliminar { $name } y sus archivos de salida del servidor? Esta acción no se puede deshacer.
bulk-export-delete-confirm = Eliminar exportación
bulk-export-delete-cancel = Conservar
bulk-export-delete-error = No se pudo eliminar la exportación de forma segura. Se conservó la tarjeta para que pueda volver a intentarlo.
bulk-export-detail-job-heading = Trabajo
bulk-export-detail-field-scope = Alcance
bulk-export-detail-field-started = Iniciado
bulk-export-detail-field-duration = Duración
bulk-export-detail-outputs-heading = Archivos de salida
bulk-export-detail-col-type = Tipo de recurso
bulk-export-detail-col-files = Archivos
bulk-export-detail-outputs-empty = La exportación no produjo archivos de salida.

# Página CapabilityStatement (#653)
cap-title = Declaración de capacidades
cap-lede = Lo que este servidor hace ahora mismo, para el tenant y la versión FHIR seleccionados — compuesto en vivo desde /metadata.
cap-summary-heading = Resumen del servidor
cap-summary-description = Descripción
cap-summary-url = URL base
cap-summary-fhir-version = Versión FHIR
cap-summary-status = Estado
cap-summary-kind = Tipo
cap-summary-date = Fecha
cap-summary-formats = Formatos
cap-interactions-heading = Interacciones de sistema
cap-transaction-note = transaction se anuncia porque el backend activo soporta transacciones atómicas; batch está siempre disponible.
cap-role-matrix = Ver la matriz de roles de backend.
cap-operations-heading = Operaciones
cap-col-operation = Operación
cap-col-definition = Definición
cap-resources-heading = Capacidades por recurso
cap-filter-placeholder = Filtrar tipos…
cap-col-type = Tipo
cap-col-interactions = Interacciones
cap-col-search-params = Parámetros
cap-col-includes = Includes
cap-col-revincludes = Revincludes
cap-resources-empty = Ningún tipo de recurso coincide con el filtro.
cap-raw-toggle = CapabilityStatement en bruto (JSON)
cap-raw-load = Abrir JSON sin formato
cap-raw-loading = Cargando JSON resaltado…
cap-raw-plain = Alternativa en JSON sin formato. El resaltado se carga de forma incremental cuando JavaScript está disponible.
cap-json-load-error = No se pudo cargar esta sección JSON. Ciérrela y vuelva a abrirla para reintentar.
cap-json-truncated = visualización truncada
cap-json-path-too-deep = se alcanzó la profundidad máxima de expansión
cap-json-pagination-label = Elementos JSON
cap-json-page-prev = Anterior
cap-json-page-next = Siguiente
cap-json-collapse-all = Colapsar todo
cap-json-expand-all = Expandir todo
cap-json-expanding = Expandiendo el JSON visible…
cap-json-expand-complete = Todo el JSON está expandido.
cap-json-expand-partial = Se expandieron las páginas actuales hasta el límite seguro. Los nodos restantes permanecen colapsados.
cap-json-limit-reached = Se alcanzó el límite de visualización del JSON. Contraiga otra rama antes de cargar más.
cap-json-expand-error = No se pudo expandir el árbol JSON. Se conservó la vista actual; inténtelo de nuevo.
cap-unavailable = No se pudo obtener la CapabilityStatement del servidor — la autollamada puede necesitar un token saliente cuando la autenticación está activada.

## Etiquetas genéricas de desplegable JSON (#898) — usadas por las respuestas raw en HTS-UI.
## Las claves cap-* anteriores se mantienen específicamente para CapabilityStatement.
json-fold-loading = Cargando JSON…
json-fold-load-error = No se pudo cargar esta sección JSON. Colapse y vuelva a abrir para reintentar.
json-fold-open-plain = Abrir JSON plano
json-fold-plain = JSON plano de reserva. El resaltado se carga incrementalmente cuando JavaScript está disponible.

## Stubs de la sección SQL on FHIR (#649)


sql-vd-title = Definiciones de vistas
sql-vd-lede = Cree y gestione las ViewDefinitions con las que SQL on FHIR aplana recursos.

sql-queries-title = Consultas SQL
sql-queries-lede = SQL ad hoc sobre las tablas planas que producen sus view definitions. Los resultados se actualizan mientras escribe.

sql-views-title = Vistas SQL
sql-views-lede = Vistas con nombre que otras consultas y exportaciones pueden seleccionar. Defina el SQL una vez; las columnas que produce se convierten en una tabla que cualquiera puede usar.

sql-export-title = Exportación SQL
sql-export-lede = Ejecute ViewDefinitions, consultas SQL y vistas SQL almacenadas como un trabajo $sql-export de larga duración y descarga los archivos de salida.
sql-export-active-title = Exportaciones SQL

## Espacio de definiciones de vistas (#649)

vd-new = Crear nueva
vd-new-title = Nueva definición de vista
vd-rail-label = Definiciones de vistas
vd-rail-heading = Definiciones de vistas
vd-rail-all-heading = Todas las ViewDefinitions
vd-filter = Filtrar vistas
vd-none = Aún no hay definiciones de vistas.
vd-empty-lede = Cree su primera ViewDefinition con «Crear nueva».
vd-degraded = No se pudo cargar la lista de definiciones de vistas.
vd-saved = Guardado.
vd-run-failed = No se pudo ejecutar la vista.
vd-save = Guardar
vd-duplicate = Duplicar
sql-duplicate-read-failed = No se pudieron comprobar los artefactos existentes antes de duplicar: { $reason }
sql-duplicate-incomplete = No se pudieron comprobar todos los artefactos existentes. La copia no se guardó; inténtelo de nuevo cuando se pueda leer el catálogo completo.
vd-delete = Eliminar
vd-delete-confirm = ¿Eliminar la definición de vista «{ $name }»? Esta acción no se puede deshacer.
vd-delete-failed = No se pudo eliminar la definición de vista.
vd-json-heading = Definición (JSON)
vd-run-hint = Se ejecuta mientras escribe: los resultados siguen la definición actual, esté guardada o no
vd-results-heading = Resultados
vd-results-empty = La vista no produjo filas.
vd-results-meta = { $rows } filas · { $ms } ms
vd-results-stale = última ejecución exitosa
vd-results-running = Ejecutando consulta…
vd-pagination-label = Páginas de definiciones de vistas
vd-page-prev = Anterior
vd-page-next = Siguiente

## Mensajes y arreglos del lint de ViewDefinition (#821): localización propia
## del handler `/lint` para `helios_sof::lint::Diagnostic` — code + args,
## nunca `Diagnostic.message` (siempre en inglés, sin localizar). Las claves
## `vd-lint-*` llevan el nombre kebab-case de `DiagnosticCode`; el diagnóstico
## `missing-required`/`wrong-type` de la elección value[x] de una constante
## lleva `$variant` ("missing"/"multiple") en vez de los `$key`/`$expected`+
## `$found` genéricos, seleccionado abajo. Cada clave `vd-fix-*` etiqueta un
## `Fix`, mostrado junto al diagnóstico como una acción de un clic.
vd-lint-not-a-view-definition = No es un ViewDefinition: se encontró { $found }
vd-lint-unknown-key = Clave desconocida "{ $key }"
vd-lint-missing-required = { $variant ->
    [missing] Una constante debe establecer exactamente un valor
   *[other] Falta la clave obligatoria "{ $key }"
}
vd-lint-wrong-type = { $variant ->
    [multiple] Una constante solo puede establecer un valor
   *[other] Se esperaba { $expected }, se encontró { $found }
}
vd-lint-empty-required = La clave obligatoria "{ $key }" no puede estar vacía
vd-lint-duplicate-column-name = Nombre de columna duplicado "{ $name }"
vd-lint-multiple-iteration-directives = Un select solo puede establecer una de forEach, forEachOrNull, repeat (se encontraron { $keys })
vd-lint-select-without-output = Un select debe tener al menos uno de column, select o unionAll
vd-lint-fhirpath-syntax = Sintaxis FHIRPath: { $detail }
vd-lint-undeclared-constant = Constante no declarada "%{ $name }"
vd-lint-unknown-resource-type = Tipo de recurso desconocido "{ $found }"
vd-fix-rename-key = Renombrar a "{ $to }"
vd-fix-remove-key = Quitar "{ $key }"
vd-fix-set-string = Establecer en "{ $value }"

## Completado de ViewDefinition (#821): `vd-editor.js` lo lee una vez desde
## `data-msg-required` de `#vd-editor-grid` — el marcador que lleva el
## elemento de completado de una clave estructural obligatoria, añadido a su
## texto `detail` en el cliente (nunca lo envía `/complete`, que no traduce).
vd-complete-required = obligatorio

## `data-msg-quickfix` de `#vd-editor-grid`: el nombre accesible del menú de
## arreglos rápidos que Ctrl+. abre junto al cursor cuando aplican varios.
vd-quickfix-menu = Arreglos rápidos

## Aviso de guardado con errores del editor de ViewDefinition (#821):
## `vd-editor.js` elige cuál de estos renderiza `data-msg-save-errors-one`/
## `-other` de `#vd-editor-grid` y sustituye el marcador literal `{count}`
## (el valor que se le dio a `$count`) por el número real — el texto de
## `window.confirm` no tiene traducción propia, así que esta es la única
## forma de traducirlo. Se muestra solo al enviar como Save (no Duplicate)
## mientras la última pasada de lint completada aún tenga algún error.
vd-save-with-errors-one = Esta definición de vista aún tiene { $count } error. ¿Guardar de todas formas?
vd-save-with-errors-other = Esta definición de vista aún tiene { $count } errores. ¿Guardar de todas formas?

## Partial de resultados de $sql-run (#752): compartido por los playgrounds
## de View Definitions, SQL Queries y SQL Views (#839).

sql-run-export = Exportar como archivos

## Espacios de consultas y vistas SQL (#649, layout editor-first #839)

sql-queries-new-title = Nueva consulta SQL
sql-views-new-title = Nueva vista SQL
sql-queries-rail-all-heading = Todas las consultas SQL
sql-views-rail-all-heading = Todas las vistas SQL
sql-queries-chip = Consulta SQL
sql-views-chip = Vista SQL
sql-queries-filter = Filtrar consultas
sql-views-filter = Filtrar vistas
sql-queries-rail-empty = Aún no hay consultas.
sql-views-rail-empty = Aún no hay vistas.
sql-rail-no-match = Sin resultados para «{ $filter }».
sql-rail-clear-filter = Quitar el filtro
sql-rail-selection-filtered = No aparece en la lista filtrada por «{ $filter }».
sql-queries-empty-title = Aún no hay consultas SQL
sql-views-empty-title = Aún no hay vistas SQL
sql-queries-empty-lede = Escriba su primera consulta con «Crear nueva». Se ejecuta contra las tablas planas de cada view definition activa.
sql-views-empty-lede = Defina su primera vista con «Crear nueva». Sus columnas se convierten en una tabla que otras consultas y exportaciones pueden seleccionar.
sql-queries-editor-heading = SQL
sql-views-editor-heading = Definición de vista (SQL)
sql-queries-results-heading = Resultados
sql-views-results-heading = Vista previa
sql-queries-run-failed = No se pudo ejecutar la consulta.
sql-views-run-failed = No se pudo ejecutar la vista.
lib-degraded = No se pudo cargar la lista de bibliotecas.
lib-run-hint = Se ejecuta mientras escribe: los resultados siguen el SQL actual, esté guardado o no
lib-sql-attachment-unreadable = Adjunto SQL ilegible: la tarjeta SQL conserva su último texto legible; escribir aquí lo repara
lib-delete-confirm = ¿Eliminar «{ $name }»? Esta acción no se puede deshacer.
lib-delete-failed = No se pudo eliminar la biblioteca.
lib-details-heading = Detalles
lib-details-json-heading = Library (JSON)
lib-details-json-note = El adjunto SQL (content[].data) forma parte de este documento. La tarjeta SQL de abajo edita el mismo adjunto.
lib-details-new-lede = Cámbiele el nombre y haga que relatedArtifact[0] apunte a una ViewDefinition que exista.
lib-save-wrong-kind = El tipo de Library de SQL on FHIR debe ser «{ $code }» para guardarla aquí.
lib-save-view-parameters = Un SQL View no puede declarar parámetros (perfil SQLView, Library.parameter 0..0). Quite parameter[] en Detalles.

## Tarjeta Parameters (#841, solo SQL Query)

lib-params-heading = Parámetros
lib-params-meta = declarado en la Library · los valores de abajo son solo para esta ejecución
lib-params-empty = No hay parámetros declarados. Añada uno aquí o en Detalles.
lib-params-hint = :{ $name } se usa en el SQL pero no está declarado en la Library.
lib-params-declare = Declarar :{ $name }
lib-params-add-toggle = Añadir parámetro
lib-params-add-name-label = Nombre
lib-params-add-type-label = Tipo
lib-params-add-submit = Añadir
lib-params-add-invalid-name = Los nombres de parámetro deben coincidir con ^[A-Za-z][A-Za-z0-9_]*$
lib-params-add-duplicate = Ya existe un parámetro llamado { $name }
lib-params-add-unknown-type = Tipo de parámetro desconocido
lib-run-waiting = Esperando un valor para { $names } — los resultados de abajo son de la última ejecución correcta.
lib-run-unknown-table = Tabla desconocida { $name } — línea { $line }. Declárela en Lee de o corrija el nombre. Su SQL no ha cambiado; los resultados de abajo son de la última ejecución correcta.
lib-run-unknown-table-more = Tabla desconocida { $name } — línea { $line }.

## Panel de tablas (#842, ambos tipos) — Reads from / Used by / Columns

lib-tables-heading = Lee de
lib-tables-no-alias = (sin etiqueta)
lib-tables-empty = Aún no hay tablas declaradas.
lib-tables-kind-view-definition = ViewDefinition
lib-tables-kind-value-set = ValueSet
lib-tables-kind-concept-map = ConceptMap
lib-tables-target-not-found = No encontrado
lib-tables-target-not-found-detail = Ninguna ViewDefinition, SQL View, ValueSet ni ConceptMap responde a { $resource }. Corrija el canónico en Detalles o quite la fila.
lib-tables-target-not-a-table = No es una tabla
lib-tables-target-not-a-table-detail = Solo se puede leer una ViewDefinition, una SQL View, un ValueSet o un ConceptMap.
lib-tables-target-unresolved = Sin consultar
lib-tables-target-unresolved-detail = Solo se consultan las primeras { $max } dependencias distintas.
lib-tables-target-withheld-detail = { $resource } no es una ViewDefinition ni una SQL View almacenada. Consultarlo en el servidor de terminología requiere permiso de búsqueda sobre ValueSet y ConceptMap, y esta sesión no lo tiene.
lib-tables-add-table-label = Tabla
lib-tables-add-table-placeholder = Añadir una tabla…
lib-tables-add-table-fallback-placeholder = ViewDefinition/{"{"}id{"}"} o Library/{"{"}id{"}"}
lib-tables-alias-label = Alias
lib-tables-add-submit = Añadir
lib-tables-add-hint = Busque una view definition o SQL view; el alias toma su nombre por defecto.
lib-tables-add-error-required = Elija una view definition o una SQL view
lib-tables-add-error-alias-required = El alias es obligatorio
lib-tables-add-error-alias-invalid = El alias debe coincidir con ^[A-Za-z][A-Za-z0-9_]*$
lib-tables-add-error-alias-duplicate = El alias { $alias } ya está declarado
lib-tables-options-empty = Sin coincidencias.
lib-tables-unknown = Tabla desconocida
lib-tables-unknown-detail = Se usa en el SQL pero no está declarada. Elija una view definition o SQL view, o corrija el nombre.
lib-tables-declare = Declarar { $name }
lib-tables-declare-short = Declarar
lib-tables-remove-row = Quitar { $alias }

lib-used-by-heading = Usado por
lib-used-by-empty = Nada lo usa todavía.
lib-used-by-export-kind = Exportación SQL

lib-columns-heading = Columnas
lib-columns-meta-query = lo que produce la consulta
lib-columns-meta-view = lo que produce la vista
lib-columns-empty-query = Ejecute la consulta para ver sus columnas.
lib-columns-empty-view = Ejecute la vista para ver sus columnas.
lib-columns-col-name = Columna
lib-columns-col-type = Tipo
lib-columns-col-from = De

## Páginas de exportación SQL (#649, #833)

export-start-failed = No se pudo iniciar la exportación.
export-format = Formato de salida
export-start = Iniciar exportación

## Formulario de creación del generador de exportaciones SQL (#834)

sql-export-name-placeholder = Archivos planos mensuales de pacientes
sql-export-subjects-legend = ¿Qué vas a exportar?
sql-export-subjects-heading = Elementos
sql-export-filter-all = Todos
sql-export-filter-view-definitions = ViewDefinitions
sql-export-filter-queries = Consultas
sql-export-filter-views = Vistas
sql-export-filter-subjects = Filtrar elementos
sql-export-select-all = Seleccionar todo
sql-export-col-subject = Elemento
sql-export-col-kind = Tipo
sql-export-col-status = Estado
sql-export-selected-count = { $selected } de { $total } seleccionados
sql-export-format-ndjson-hint = Un objeto JSON por fila. Se transmite bien hacia otras canalizaciones.
sql-export-format-csv-hint = Fila de encabezado más una línea por fila. Se abre en cualquier hoja de cálculo.
sql-export-format-json-hint = Un único arreglo JSON por salida. El más fácil de inspeccionar a mano.
sql-export-format-parquet-hint = Columnar y tipado. El mejor para motores de análisis.
sql-export-empty-heading = Aún no hay nada que exportar
sql-export-empty-body = Cada ViewDefinition, consulta SQL y vista SQL almacenada aparece aquí como un elemento exportable. Cree uno primero.
sql-export-filter-empty = Ningún elemento coincide

## Generador de exportaciones SQL — "Acotar" y "Avanzado" (#836)

sql-export-narrow-title = Acotar
sql-export-narrow-meta = opcional — déjelo vacío para exportar todo
sql-export-field-patients = Pacientes
sql-export-field-patients-placeholder = Buscar pacientes
sql-export-field-patients-hint = Busque por nombre, apellido o identificador exacto. Déjelo vacío para exportar todos los pacientes.
sql-export-field-patients-fallback-placeholder = IDs FHIR de pacientes
sql-export-field-patients-fallback-hint = Introduzca IDs lógicos FHIR exactos separados por comas o saltos de línea. Déjelo vacío para exportar todos los pacientes.
sql-export-field-patients-id-only-hint = Busque por ID FHIR exacto. Déjelo vacío para exportar todos los pacientes.
sql-export-field-groups = Grupos
sql-export-field-groups-placeholder = Buscar grupos
sql-export-field-groups-hint-r4 = Busque por ID FHIR exacto o identificador.
sql-export-field-groups-hint-r5 = Busque por nombre, ID FHIR exacto o identificador.
sql-export-field-groups-fallback-placeholder = IDs FHIR de grupos
sql-export-field-groups-fallback-hint = Introduzca IDs FHIR o identificadores exactos separados por comas o saltos de línea.
sql-export-group-options-empty = No se encontraron grupos coincidentes.
sql-export-field-since = Desde
sql-export-since-all = Todo el tiempo
sql-export-since-day = Último día
sql-export-since-week = Últimos 7 días
sql-export-since-month = Últimas 4 semanas
sql-export-since-custom = Personalizado
sql-export-field-since-custom = Instante personalizado
sql-export-since-invalid = Introduzca un instante FHIR válido, como 2026-08-01T00:00:00Z.
sql-export-patient-invalid = Introduzca solo IDs lógicos de Patient válidos, separados por comas o saltos de línea.
sql-export-group-invalid = Introduzca solo IDs lógicos de Group válidos, separados por comas o saltos de línea.
sql-export-advanced = Avanzado
sql-export-field-tracking-id = Id de seguimiento
sql-export-field-tracking-id-hint = Etiqueta opcional para sus propios registros, válida para cualquier formato. Se muestra en el detalle de la exportación y se devuelve como clientTrackingId al terminar.
sql-export-tracking-id-too-long = El id de seguimiento debe tener 200 caracteres o menos.
sql-export-field-header = Incluir una fila de encabezado
sql-export-field-header-hint = (solo CSV — se ignora para otros formatos)

## Lista de exportaciones SQL activas y tarjetas de trabajo (#833)

sql-export-new = Nueva exportación SQL
sql-export-unavailable = El backend de almacenamiento no aloja el settings store; no se pueden rastrear los trabajos de exportación SQL.
sql-export-none = Aún no hay exportaciones SQL. Use Nueva exportación SQL para iniciar una.
sql-export-store-error = La exportación se inició, pero no se pudo agregar a esta lista. Id del trabajo:
sql-export-summary-count = { $count ->
    [one] { $count } exportación
   *[other] { $count } exportaciones
} · { $running } en curso
sql-export-select-subject = Seleccione al menos un elemento.
sql-export-unknown-subject = Uno o más elementos seleccionados ya no están disponibles. Actualice la página e inténtelo de nuevo.
sql-export-cancelled-reason = el servidor ya no conoce este trabajo
sql-export-status-in-progress = En curso
sql-export-status-complete = Completada
sql-export-status-failed = Fallida
sql-export-status-cancelled = Cancelada
sql-export-view-files = Ver archivos
sql-export-cancel = Cancelar
sql-export-retry = Reintentar
sql-export-run-again = Volver a ejecutar
sql-export-remove = Quitar de la lista
sql-export-more-actions = Más acciones
sql-export-copy-job-id = Copiar id del trabajo
sql-export-copied = Copiado
sql-export-progress-waiting = Esperando el primer reporte de estado…
sql-export-writing = Escribiendo { $name }
sql-export-subjects-progress = { $total ->
    [one] { $done } de { $total } elemento
   *[other] { $done } de { $total } elementos
}
sql-export-started = iniciada
sql-export-finished-in = terminada en
sql-export-cancelled-at = cancelada a las
sql-export-status-unavailable = estado no disponible
sql-export-format-ndjson = NDJSON
sql-export-format-csv = CSV
sql-export-format-json = JSON
sql-export-format-parquet = Parquet
sql-export-subjects-count = { $count ->
    [one] { $count } elemento
   *[other] { $count } elementos
}
sql-export-kind-view-definition = { $count ->
    [one] { $count } ViewDefinition
   *[other] { $count } ViewDefinitions
}
sql-export-kind-sql-query = { $count ->
    [one] { $count } consulta SQL
   *[other] { $count } consultas SQL
}
sql-export-kind-sql-view = { $count ->
    [one] { $count } vista SQL
   *[other] { $count } vistas SQL
}
sql-export-files-count = { $count ->
    [one] { $count } archivo
   *[other] { $count } archivos
}

## Página de detalle del trabajo (#835)

sql-export-detail-finished = Finalizada
sql-export-detail-failed = Fallida
sql-export-detail-cancelled = Cancelada
sql-export-detail-started = Iniciada
sql-export-detail-after = luego de
sql-export-failure-subject = La exportación se detuvo en el elemento
sql-export-failure-generic = La exportación falló:
sql-export-detail-job-heading = Trabajo
sql-export-detail-field-job-id = Id del trabajo
sql-export-detail-field-format = Formato
sql-export-detail-field-started = Iniciado
sql-export-detail-field-duration = Duración
sql-export-detail-field-subjects = Elementos
sql-export-detail-header-included = con fila de encabezado
sql-export-detail-header-omitted = sin fila de encabezado
sql-export-detail-outputs-heading = Archivos de salida
sql-export-detail-col-output = Salida
sql-export-detail-col-subject = Elemento
sql-export-detail-col-files = Archivos
sql-export-detail-outputs-empty = El trabajo no produjo archivos de salida.

## #837: valores de parámetros por SQL Query en el formulario de SQL Export
sql-export-param-count = { $count ->
    [one] { $count } parámetro
   *[other] { $count } parámetros
}
sql-export-param-required = Este valor es obligatorio.
sql-export-param-type-mismatch = Se esperaba un valor de tipo { $type }.
sql-export-param-required-chip = obligatorio
sql-export-toggle-values = Mostrar u ocultar valores
sql-export-values-missing-one = falta { $count } valor
sql-export-values-missing-other = faltan { $count } valores

## partials/sql_parameter_fields.html (#837) — compartido con el formulario
## de parámetros de la página de SQL Query
sql-param-default = predeterminado

## UI administrativa de HTS (crates/hts-ui) — stubs de Phase 1
##
## Las claves de la UI de HTS siguen la convención
## hts-<pagina>-<rol>-<control>. Estos stubs cubren el layout base, la nav
## lateral y el placeholder del dashboard de la Phase 1 blocker slice. Deben
## mantenerse en paridad con en/de/main.ftl.

-hts-app-name = Servidor de Terminología MedWeave




## Filas del panel (encabezados ocultos visualmente para lectores de pantalla).


## Tarjetas del panel.


## Gráfico de tasa de solicitudes de Inicio (design doc §7.1). Traza una tasa
## calculada a partir de los contadores acumulados de `/metrics`, muestreada
## solo mientras esta página está abierta, por lo que cada estado «nada que
## dibujar» necesita su propio texto.


## Valores del campo `status` de /health, con clave para traducción.


## Banner degradado (contrato del design doc §7).


## Chip de dialecto (topbar, displayLanguage / Accept-Language de sesión — §7.1).


## Partial de OperationOutcome (compartido — §7 / §11).


## HTS Slice B — Navegador de CodeSystem + detalle con banco de trabajo integrado
## (design doc §7.2 + §7.3). Cada clave tiene su equivalente en en/de/main.ftl.

## Píldoras de estado de CodeSystem (usadas en el navegador y en la cabecera del detalle).


## Página del navegador de CodeSystem.


## Fase 5 — Cadenas compartidas del formulario de búsqueda HTS.


## Página de detalle del CodeSystem.


## Formulario y resultados de $lookup.


## Formulario y resultados de $validate-code.


## Formulario y resultados de $subsumes.


## Cromo compartido del banco de trabajo (reutilizado por Slice C/D/E).


## Razón degradada adicional para 404 al leer CS (states matrix §7.3).


## HTS Slice C — Navegador de ValueSet + detalle con banco de trabajo $expand
## (design doc §7.4 + §7.4.1). Cada clave aquí tiene par en en/de/main.ftl.

## Píldoras de estado de ValueSet.


## Página del navegador VS.


## Página de detalle VS.


## Formulario y resultados de $expand.


## HTS Slice D — Explorador y detalle de ConceptMap con banco de trabajo
## de $translate embebido (doc. de diseño §7.5). Cada clave tiene su par
## en en/de/main.ftl.

## Estados del ConceptMap.


## Explorador de CM.


## Detalle de CM.


## Formulario y resultados de $translate.


## HTS Slice E -- operaciones (design doc s7.6).











## Slice F — Importacion (§7.7). Traducciones iniciales; revisar en la
## pasada de i18n (# TODO(F): review es).



## Slice G — Diagnostico (§7.9). Traducciones iniciales; revisar en la
## pasada de i18n (# TODO(G): review es).






## Páginas de detalle de HTS -- cabecera compacta V3 (#551, capas B/C/D).
## Etiquetas compartidas de la fila de chips y del desplegable de las
## páginas de detalle de CodeSystem / ValueSet / ConceptMap, además de los
## títulos de los paneles de resultado y las dos notas de honestidad
## (paginador en modo árbol, originMap en modo inverso).






## Autenticación solo con bearer (#1560): auth activa, sin inicio de sesión de navegador
auth-bearer-only = La autenticación está habilitada en este servidor, pero no hay un inicio de sesión de navegador configurado. Las páginas que llaman a la API FHIR desde el navegador — Recursos, Batch / Transaction, consultas guardadas y preferencias — se rechazan con 401. Configure HFS_UI_LOGIN_CLIENT_ID para habilitar el inicio de sesión, o use la API directamente con un token bearer.
auth-admin-scope = Esta página administra los tenants y los envíos de importación masiva de todo el servidor. Tu inicio de sesión no incluye un ámbito de sistema con el permiso necesario (system/*.r para ver, system/*.c para crear, system/*.d para borrar), así que la petición se ha rechazado.
auth-admin-tenant-bound = Esta página administra los tenants y los envíos de importación masiva de todo el servidor. Tu inicio de sesión está vinculado a un tenant, así que no puede administrar el servidor sean cuales sean sus ámbitos. Inicia sesión con una cuenta de sistema que no tenga claim de tenant.
auth-unverified-session = Este servidor no ha podido verificar el token de acceso de tu inicio de sesión, así que no puede saber qué tenant puedes ver y esta página se ha rechazado. Cierra la sesión y vuelve a iniciarla; si sigue ocurriendo, pide al administrador que revise la validación de tokens del servidor (emisor, audiencia y claves de firma).
batch-sign-in-required = Este servidor no tiene un inicio de sesión de navegador configurado, así que esta página no puede autenticar la petición. Configure HFS_UI_LOGIN_CLIENT_ID para ejecutar bundles desde aquí.
batch-too-large = El bundle supera el tamaño que acepta este servidor. Divídalo en bundles más pequeños o aumente HFS_MAX_BODY_SIZE en el servidor.

## Batch / Transaction: modo pegar y comprobaciones en el cliente (p1-ui)
batch-mode-label = Entrada del Bundle
batch-mode-file = Subir archivo
batch-mode-paste = Pegar JSON
batch-paste-label = JSON del Bundle
batch-paste-placeholder = Pegue aquí un Bundle de tipo batch o transaction…
batch-paste-hint = Se comprueba mientras escribe; cada problema indica su línea y columna.
batch-format = Formatear
batch-format-failed = Corrija el error de sintaxis JSON antes de formatear.
batch-continue = Revisar el plan
batch-check-ok = No se encontraron problemas.
batch-check-errors = Errores
batch-check-warnings = Advertencias
batch-check-by-method = Por método
batch-check-by-type = Por tipo de recurso
batch-check-entries = %count% entradas en total
batch-check-blocked = Corrija los errores para continuar. Las advertencias no bloquean.
batch-check-at = línea %line%, col. %col%

## Comprobaciones de Bundle compartidas (bundle-check.js). El navegador rellena los marcadores %name%.
bundle-check-empty = Aún no hay nada que comprobar: pegue o suba un Bundle.
bundle-check-json-syntax = Error de sintaxis JSON: %detail%.
bundle-check-json-eof = el texto termina antes de que el JSON esté completo
bundle-check-json-unexpected = carácter inesperado %char%
bundle-check-json-expected = se esperaba %expected%
bundle-check-not-object = El JSON debe ser un único objeto de recurso.
bundle-check-not-bundle = resourceType es «%found%»; un batch o una transaction debe ser un Bundle.
bundle-check-missing-type = Falta Bundle.type: establézcalo en batch o transaction.
bundle-check-bad-type = Bundle.type es «%found%». Solo se pueden enviar Bundles batch y transaction, porque solo ellos llevan una petición (method y url) en cada entrada.
bundle-check-entry-not-array = Bundle.entry debe ser un arreglo.
bundle-check-no-entries = El Bundle no tiene entradas, así que no se ejecutaría nada.
bundle-check-entry-not-object = La entrada %entry% no es un objeto JSON.
bundle-check-no-request = La entrada %entry% no tiene request: cada entrada de batch o transaction necesita request.method y request.url.
bundle-check-no-method = Entrada %entry%: falta request.method.
bundle-check-bad-method = Entrada %entry%: request.method «%method%» no es GET, POST, PUT, PATCH, DELETE ni HEAD.
bundle-check-no-url = Entrada %entry%: falta request.url.
bundle-check-bad-url = Entrada %entry%: una request.url de %method% debe tener la forma Type/id (o Type?search para un %method% condicional), no «%url%».
bundle-check-no-resource = Entrada %entry%: una entrada %method% necesita un resource.
bundle-check-no-resource-type = Entrada %entry%: el recurso no tiene resourceType.
bundle-check-url-type-mismatch = Entrada %entry%: request.url apunta a %url_type%, pero el recurso es %type%.
bundle-check-id-mismatch = Entrada %entry%: request.url indica el id «%url_id%», pero resource.id es «%id%».
bundle-check-duplicate-full-url = Entrada %entry%: la fullUrl %fullurl% también la usa la entrada %other%.
bundle-check-unresolved-urn = Entrada %entry%: la referencia %ref% no coincide con la fullUrl de ninguna entrada de esta transacción.
bundle-check-too-large = El Bundle ocupa %size%, más de lo que acepta este servidor (%limit%). Divídalo o aumente HFS_MAX_BODY_SIZE en el servidor.

## Validar sin importar ($validate): página Batch y página Validar
nav-validate = Validar
validate-run = Validar
validate-run-hint = Comprueba el Bundle en el servidor ($validate) sin importar nada.
validate-per-entry = Validar cada entrada por separado
validate-per-entry-hint = Además ejecuta $validate sobre el recurso de cada entrada, contra su propio meta.profile.
validate-running = Validando…
validate-progress = Validando la entrada %done% de %total%…
validate-result-heading = Resultado de la validación
validate-heading-bundle = Bundle
validate-heading-resource = Recurso
validate-heading-entries = Entradas validadas por separado
validate-verdict-ok = Válido: sin errores ni advertencias
validate-verdict-errors = Errores: %errors% · Advertencias: %warnings%
validate-verdict-warnings = Válido, con advertencias: %warnings%
validate-group-error = Errores
validate-group-warning = Advertencias
validate-group-information = Información
validate-sev-fatal = Fatal
validate-sev-error = Error
validate-sev-warning = Advertencia
validate-sev-information = Información
validate-col-severity = Gravedad
validate-col-location = Ubicación
validate-col-code = Código
validate-col-message = Mensaje
validate-entry-label = entrada %n% (%name%)
validate-entry-label-bare = entrada %n%
validate-request-failed = La petición de validación falló (%detail%).
validate-page-heading = Validar
validate-page-lede = Compruebe cualquier recurso o Bundle contra las reglas FHIR y los perfiles que conoce este servidor, sin guardar nada.
validate-input = Recurso
validate-input-label = JSON del recurso o Bundle
validate-input-placeholder = Pegue un recurso FHIR o un Bundle…
validate-profile = Perfil (opcional)
validate-profile-placeholder = p. ej. https://twcore.mohw.gov.tw/ig/twcore/StructureDefinition/Patient-twcore
validate-profile-hint = Una URL canónica de StructureDefinition; la lista ofrece los perfiles guardados en este servidor. El meta.profile propio del recurso siempre se comprueba también.
validate-profiles-loaded = %count% perfiles disponibles

## FHIR package (IG) management (/ui/packages)
nav-packages = Paquetes IG
packages-title = Paquetes IG
packages-lede = Instale, actualice y elimine guías de implementación FHIR (paquetes npm). Los perfiles y demás recursos de conformidad van a este servidor; la terminología, al servidor de terminología.
packages-disabled = La administración de paquetes está desactivada. Configure HFS_ADMIN_UI=true en el servidor para instalar y eliminar paquetes aquí.
packages-back = Volver a Paquetes IG
packages-tabs-label = Vistas de paquetes
packages-tab-installed = Instalados
packages-tab-market = Mercado
packages-tab-upload = Subir .tgz
packages-status-registry = Registro
packages-status-terminology = Servidor de terminología
packages-status-cache = Caché de paquetes
packages-registry-public = packages.fhir.org (packages2.fhir.org como respaldo)
packages-registry-mirror = Réplica: %urls%
packages-registry-off = Desactivado — solo paquetes subidos o en caché
packages-terminology-none = No configurado — la terminología se guarda en este servidor
packages-installed-search = Buscar paquetes instalados…
packages-col-name = Paquete
packages-col-version = Versión
packages-col-fhir = FHIR
packages-col-installed = Instalado
packages-col-resources = Recursos
packages-col-dependencies = Dependencias
packages-col-status = Estado
packages-installed-count = Paquetes instalados: %count%
packages-state-installed = instalado
packages-state-installing = instalando
packages-state-failed = fallido
packages-state-cancelled = cancelado
packages-explicit = solicitado
packages-dependency-of = dependencia
packages-jobs-empty = No hay trabajos de paquetes desde que se inició el servidor.
packages-job-plan = vista previa (no instalado)
packages-job-install = instalación
packages-job-uninstall = eliminación
packages-job-queued = en cola
packages-job-running = en curso
packages-job-succeeded = terminado
packages-job-completed-with-errors = terminado con errores
packages-job-failed = fallido
packages-job-cancelled = detenido
packages-market-search = Buscar guías por nombre, título o editor…
packages-filter-category = Categoría
packages-filter-country = País
packages-filter-authority = Editor
packages-filter-fhir = Versión de FHIR
packages-market-count = Guías: %count%
packages-market-unavailable = El índice del catálogo no está disponible: %detail%
packages-market-empty = Ninguna guía coincide con estos filtros.
packages-installed-versions = Instalado: %versions%
packages-install = Instalar…
packages-install-name = Nombre del paquete
packages-install-name-placeholder = p. ej. hl7.fhir.us.core
packages-install-version = Versión
packages-install-version-latest = Última
packages-install-version-hint = Las versiones provienen del registro; con el registro desactivado, de la caché de paquetes.
packages-upload-drop = Suelte aquí un paquete FHIR (.tgz)
packages-upload-browse = o haga clic para elegir un archivo
packages-upload-hint = Funciona sin conexión: se comprueba el archivo (rutas, tamaños, manifiesto) y se guarda en la caché de paquetes del servidor. Con el registro desactivado, suba también las dependencias u omítalas en el plan.
packages-upload-reading = Subiendo %name%…
packages-upload-failed = Error al subir: %detail%
packages-wizard-heading = Instalar %package%
packages-wizard-steps = Pasos de la instalación
packages-step-options = Opciones
packages-step-progress = Progreso
packages-step-result = Resultado
packages-wizard-planning = Resolviendo dependencias y leyendo paquetes…
packages-tree-lede = El paquete y todo lo que necesita. Las definiciones básicas de FHIR vienen integradas en este servidor y nunca se importan.
packages-action-install = instalar
packages-action-reinstall = reinstalar
packages-action-upgrade = actualizar desde %from%
packages-action-satisfied = ya instalado (%by%)
packages-action-embedded = integrado en el servidor
packages-action-skipped = omitido
packages-action-missing = no encontrado
packages-skip-dependency = Omitir
packages-counts-hfs = %count% recursos a este servidor
packages-counts-hts = %count% al servidor de terminología
packages-counts-examples = %count% ejemplos omitidos
packages-conflict-adopts = %count% ya guardados, idénticos (adoptados)
packages-conflict-overwrites-unmanaged = %count% sobrescriben un recurso sin paquete (se conserva al eliminar)
packages-conflict-shared = %count% compartidos con otro paquete
packages-conflict-replaces-version = %count% reemplazan la versión instalada
packages-conflict-renamed = %count% reciben un id con sufijo de versión
packages-conflict-renamed-clash = %count% comparten el id con otro recurso y reciben un id nuevo
packages-plan-totals = Paquetes a instalar: %packages% · recursos a este servidor: %hfs% · al servidor de terminología: %hts%
packages-plan-warning = Nota: %detail%
packages-plan-failed = No se pudo preparar el plan: %detail%
packages-plan-package-error = %package%: %detail%
packages-opt-examples = Incluir recursos de ejemplo
packages-opt-examples-hint = Los ejemplos (package/example/ o marcados como ejemplo por la IG) no se importan por defecto.
packages-opt-dependencies = Instalar dependencias
packages-opt-mode = Si hay otra versión instalada
packages-opt-mode-upgrade = Actualizar: la nueva versión la reemplaza
packages-opt-mode-side = En paralelo: conservar ambas (los id en conflicto reciben un sufijo de versión)
packages-opt-policy = Versiones de las dependencias
packages-opt-policy-newer = Una versión más reciente instalada satisface la dependencia (recomendado)
packages-opt-policy-exact = Instalar exactamente las versiones que indica cada paquete
packages-opt-terminology = Terminología (CodeSystem, ValueSet, ConceptMap)
packages-opt-terminology-auto = El servidor de terminología (este servidor si no hay ninguno)
packages-opt-terminology-hfs = Solo este servidor
packages-opt-terminology-both = Ambos
packages-next = Siguiente
packages-back-step = Atrás
packages-cancel = Cancelar
packages-stop = Cancelar instalación
packages-close = Cerrar
packages-progress-packages = Paquete %done% de %total%
packages-progress-resources = %done% de %total% recursos
packages-col-type = Tipo de recurso
packages-col-written = Escritos
packages-col-failed = Fallidos
packages-col-skipped = Omitidos
packages-log = Registro
packages-result-ok = Instalación terminada sin errores. Paquetes instalados: %count%.
packages-result-ok-skipped = Instalación terminada sin errores. Paquetes instalados: %count% · omitidos: %skipped% (explicados abajo).
packages-result-retry = Reintento de %job%: %count% paquetes intentados de nuevo.
packages-plan-blocked = Este paquete no se puede instalar en este endpoint.
packages-result-errors = Instalación terminada. Paquetes instalados: %count% · errores: %errors%.
packages-result-failed = La instalación falló: %detail%
packages-result-cancelled = Detenido. Lo escrito hasta ahora queda registrado en el paquete; elimínelo para limpiar.
packages-errors-heading = Problemas y elementos omitidos
packages-col-package = Paquete
packages-col-resource = Recurso
packages-col-message = Mensaje
packages-download-report = Descargar informe (JSON)
packages-view-installed = Ver paquetes instalados
packages-reindex-label = Reconstrucción del índice de búsqueda
packages-reindex-progress = %done% / %total%
packages-reindex-done = Índice de búsqueda reconstruido: %count% recursos (%duration%)
packages-reindex-done-errors = %errors% recursos no se pudieron indexar; consulte el registro del servidor.
packages-reindex-cancelled = La reconstrucción del índice se canceló tras %done% de %total% recursos.
packages-reindex-running-elsewhere = Ya hay una reconstrucción del índice en curso en este endpoint; su progreso se muestra en la cabecera de la página.
packages-reindex-head = Reconstruir índice (%count% tipos)
packages-reindex-head-one = Reconstruir índice (1 tipo)
packages-reindex-why = Por qué hay que reconstruir el índice de búsqueda
packages-reindex-running = Reconstruyendo índice
packages-reindex-pop-title = %count% recursos necesitan reconstruir el índice de búsqueda
packages-reindex-pop-text = Se guardaron antes de estos cambios de SearchParameter, así que las búsquedas por los parámetros cambiados no los encuentran hasta reconstruir el índice.
packages-reindex-pop-count = %count% recursos
packages-reindex-reason-added = %who%: %count% SearchParameter añadidos (%codes%)
packages-reindex-reason-changed = %who%: %count% SearchParameter cambiados (%codes%)
packages-reindex-reason-removed = %who%: %count% SearchParameter eliminados (%codes%)
packages-reindex-reason-direct = Escritos directamente
packages-reindex-reason-upgrade = Actualización del servidor: cambió la indexación de búsqueda (%codes%)
packages-reindex-sp-notice = Esta instalación añadió %count% SearchParameter. Los datos existentes necesitan reconstruir el índice de búsqueda para que estos parámetros los encuentren: use «Reconstruir índice» en la cabecera de la página.
packages-reindex-sp-notice-go = Ir a «Reconstruir índice»
packages-reindex-detail-notice = %count% SearchParameter de este paquete aún no se aplican a los datos existentes: el índice de búsqueda del endpoint necesita reconstruirse.
packages-reindex-detail-go = Reconstruir en Paquetes IG
packages-job-reindex = Reconstrucción del índice
packages-job-interrupted = interrumpido
packages-reindex-scope-all = Todo el endpoint
packages-reindex-scope-more = %types% …(+%more%)
packages-reindex-started-by = Iniciado por %who%
packages-reindex-by-server = Iniciado por el servidor
packages-reindex-view-job = Ver trabajo
packages-reindex-cancel = Cancelar
packages-reindex-cancel-requested = Cancelando la reconstrucción del índice: se detiene tras la página en curso.
packages-reindex-cancel-failed = No se pudo cancelar la reconstrucción: %detail%
packages-reindex-job-title = Reconstrucción del índice de búsqueda
packages-reindex-not-found = Este trabajo de reconstrucción ya no existe.
packages-reindex-fact-scope = Alcance
packages-reindex-fact-mode = Iniciado como
packages-reindex-fact-started-by = Iniciado por
packages-reindex-fact-created = Creado
packages-reindex-fact-finished = Terminado
packages-reindex-fact-duration = Duración
packages-reindex-fact-resources = Recursos
packages-reindex-fact-entries = Entradas del índice
packages-reindex-fact-errors = Errores
packages-reindex-fact-cancelled-by = Cancelado por
packages-reindex-fact-id = ID del trabajo
packages-reindex-mode-whole = Todo el endpoint
packages-reindex-mode-pending = Tipos pendientes (Reconstruir índice)
packages-reindex-mode-types = Tipos indicados
packages-reindex-mode-resources = Recursos indicados (reintento)
packages-reindex-mode-range = Rango de ids
packages-reindex-mode-since = Actualizados desde
packages-reindex-mode-clear = Solo vaciar
packages-reindex-mode-metadata = Solo metadatos de búsqueda
packages-reindex-mode-automatic = Automática (tras un envío masivo)
packages-reindex-types-title = Por tipo de recurso
packages-reindex-col-type = Tipo
packages-reindex-col-status = Estado
packages-reindex-col-resources = Recursos
packages-reindex-col-entries = Entradas
packages-reindex-col-errors = Errores
packages-reindex-col-duration = Duración
packages-reindex-type-pending = sin alcanzar
packages-reindex-type-running = en curso
packages-reindex-type-completed = terminado
packages-reindex-type-failed = fallido
packages-reindex-type-cancelled = cancelado
packages-reindex-cleared-title = Tipos pendientes
packages-reindex-cleared-all = Todos los tipos de recurso del endpoint quedan al día.
packages-reindex-cleared-types = Ya no están pendientes: %types%
packages-reindex-cleared-none = Nada quedó al día: los tipos que cubre siguen pendientes.
packages-reindex-cleared-partial = Este trabajo reconstruyó solo parte de sus tipos, así que no cambia lo pendiente.
packages-reindex-cleared-running = Los tipos quedan al día cuando termina la reconstrucción.
packages-reindex-errors-omitted = Hay %count% errores más contados pero no listados.
packages-request-failed = La solicitud falló: %detail%
packages-sign-in = Inicie sesión con una cuenta de administrador para gestionar paquetes.
packages-detail-loading = Cargando…
packages-detail-not-installed = %package% no está instalado.
packages-meta-canonical = Canonical
packages-meta-fhir = Versiones de FHIR
packages-meta-source = Origen
packages-meta-sha1 = SHA-1
packages-meta-verified = verificado con el registro
packages-meta-installed-at = Instalado
packages-meta-requested-by = Solicitado por
packages-meta-status = Estado
packages-detail-dependencies = Dependencias
packages-detail-no-dependencies = Sin dependencias.
packages-detail-dependents = Requerido por
packages-detail-no-dependents = Ningún paquete instalado depende de este.
packages-dep-embedded = integrado
packages-dep-skipped = omitido
packages-dep-missing = no instalado
packages-detail-resources = Recursos
packages-detail-resources-count = Recursos: %count%
packages-target-hfs = este servidor
packages-target-hts = servidor de terminología
packages-res-shared = también en %packages%
packages-res-preexisting = existía antes de la instalación (se conserva al eliminar)
packages-col-id = Id
packages-col-url = Canonical
packages-col-where = Guardado en
packages-col-note = Nota
packages-upgrade = Actualizar…
packages-upgrade-to = Actualizar a %version%
packages-remove = Eliminar…
packages-remove-title = Eliminar %package%
packages-remove-lede = Borra los recursos que solo trajo este paquete, da de baja sus perfiles y elimina su terminología del servidor de terminología. Los recursos compartidos con otros paquetes, o que ya existían antes de la instalación, se conservan.
packages-remove-blocked = No se puede eliminar mientras estos paquetes dependan de él: %packages%.
packages-remove-confirm = Escriba %name% para confirmar
packages-remove-submit = Eliminar paquete
packages-removing = Eliminando…
packages-removed = Eliminado: %deleted% recursos borrados, %kept% conservados.


## Terminology management (HTS_ADMIN_UI): inventory, delete, jobs, archive import

## Administrator sign-in (HFS_ADMIN_PASSWORD / HTS_ADMIN_PASSWORD), shared by
## both consoles: /ui/admin/login and /ui/hts/login.
admin-login-title = Inicio de sesión de administrador
admin-login-lede = Instalar paquetes, gestionar tenants, importar terminología y las demás páginas de administración requieren la contraseña de administrador.
admin-login-user = Nombre de usuario
admin-login-password = Contraseña
admin-login-submit = Iniciar sesión
admin-login-invalid = Nombre de usuario o contraseña incorrectos.
admin-login-throttled = Demasiados intentos fallidos desde su dirección. Vuelva a intentarlo en { $minutes } minutos.
admin-login-cross-site = El formulario de inicio de sesión debe enviarse desde este sitio. Recargue la página e inténtelo de nuevo.
admin-login-locked = La administración está bloqueada: este servidor no tiene contraseña de administrador. Defina { $var } (o { $var }_FILE) y reinícielo.
admin-user-hint = Administrador

## Navigation between and within the consoles (UI/UX review §4.2): the
## topbar product switcher both consoles share, and the breadcrumb trail.
product-switch-label = Cambiar de consola
product-switch-fhir = Servidor FHIR
product-switch-terminology = Terminología
product-switch-new-tab = Se abre en una pestaña nueva
breadcrumb-label = Ruta de navegación
editor-new-title = Nuevo recurso { $type }
editor-crumb-new = Nuevo
history-heading-for = Historial · { $subject }
history-crumb = Historial
tenants-default-tag = Predeterminado
tenants-default-hint = El tenant predeterminado del servidor: las solicitudes que no indican tenant llegan aquí, por lo que no se puede eliminar.
tenants-error-delete-default = «{ $id }» es el tenant predeterminado del servidor y no se puede dar de baja aquí.
tenants-delete-title = ¿Dar de baja el tenant «{ $id }»?
tenants-delete-impact = { $count ->
    [one] El tenant «{ $id }» contiene un recurso.
   *[other] El tenant «{ $id }» contiene { $count } recursos.
    } Al darlo de baja se quita del registro de tenants; sus datos almacenados se conservan salvo que se purguen vía API.
tenants-delete-type-id = Escriba { $id } para confirmar
tenants-delete-submit = Dar de baja
batch-connection-dropped = La conexión se cerró antes de que el servidor respondiera. Si su sesión ha caducado, vuelva a iniciar sesión; también puede que el bundle supere el tamaño que acepta este servidor.
auth-login-unavailable = Inicio de sesión fallido: este servidor no ha podido completar el inicio de sesión. El problema está en el servidor, no en tu petición. Vuelve a intentarlo en un momento; si sigue ocurriendo, pide al administrador que revise el registro del servidor.
auth-tenant-claim-refused = Tu inicio de sesión está verificado, pero el tenant indicado en su token de acceso no es uno que este servidor pueda servir (el claim está mal formado o nombra un tenant reservado para uso interno), así que esta página se ha rechazado. Pide al administrador que revise el claim de tenant que tu proveedor de identidad emite para tu cuenta.

# SQL Library selection and unavailable collection states (#1884).
sql-library-select-title = Seleccione una consulta o vista
sql-library-select-lede = Elija un elemento de la lista o cree uno nuevo.
sql-library-unavailable-title = La selección no está disponible
sql-library-unavailable-lede = No se pudieron verificar las consultas y vistas disponibles.


# Console redesign: sidebar blocks and route tabs (REDESIGN.md §5)
nav-route-tabs = Páginas de esta sección
rail-show-empty = Mostrar vacíos
activity-jobs = Trabajos
activity-idle = Ningún trabajo en curso
activity-running = { $count ->
    [one] 1 trabajo en curso
   *[other] { $count } trabajos en curso
}
activity-detail = Importaciones de terminología en curso: { $imports } · Sincronizaciones: { $syncs } · Análisis de validación: { $scans }

## Progreso de aprovisionamiento de un endpoint duplicado (src/manager/provisioning.rs)
activity-detail-provisioning = Endpoints en aprovisionamiento: { $count }
activity-provisioning-one = Aprovisionando { $endpoint } · { $percent } %
activity-detail-packages = Trabajos de paquetes IG: { $count }
activity-detail-reindex = Reconstrucciones del índice: { $count }
activity-reindex-one = Reconstruyendo el índice · { $endpoint }
activity-package-one = Trabajo de paquete en curso · { $endpoint }
prov-title = Aprovisionamiento
prov-queued = Esperando a un proceso de trabajo
prov-running = Copiando
prov-complete = Listo
prov-failed = El aprovisionamiento falló
prov-cancelled = Aprovisionamiento cancelado
prov-resuming = Reanudado (intento { $attempt }) ·
prov-phase-preparing = Preparando
prov-phase-settings = Copiando la configuración
prov-phase-resources = Copiando recursos
prov-phase-history = Copiando el historial
prov-phase-search-index = Copiando el índice de búsqueda
prov-phase-full-text = Copiando el índice de texto completo
prov-phase-packages = Copiando paquetes
prov-phase-finalizing = Confirmando la copia
prov-phase-validation = Registrando perfiles
prov-phase-catch-up = Incorporando cambios nuevos
prov-phase-enabling = Habilitando
prov-state-pending = Pendiente
prov-state-running = En curso
prov-state-done = Hecho
prov-state-skipped = Omitido
prov-state-failed = Falló
prov-unit-resources = recursos
prov-unit-rows = filas
prov-eta-sec = { $n ->
    [one] Queda aproximadamente 1 segundo
   *[other] Quedan aproximadamente { $n } segundos
}
prov-eta-min = { $n ->
    [one] Queda aproximadamente 1 minuto
   *[other] Quedan aproximadamente { $n } minutos
}
prov-eta-unknown = Calculando el tiempo restante…
prov-started = Iniciado { $at }
prov-retry = Reintentar
prov-target-holds-data = El tenant { $tenant } aún contiene datos sobrantes (probablemente de un endpoint eliminado), así que no se copió nada. Purgue los datos sobrantes y reintente.
prov-purge-retry = Purgar sobrantes y reintentar
prov-purge-retry-confirm = ¿Eliminar permanentemente todo lo del tenant { $tenant } y copiar de nuevo? No se puede deshacer.
prov-delete = Eliminar endpoint
prov-cancel = Cancelar la copia
prov-cancel-confirm = ¿Cancelar la copia? No se conserva nada de lo copiado; el endpoint sigue en aprovisionamiento hasta que lo reintente o lo elimine.
prov-phases = Fases del aprovisionamiento
prov-types = { $count ->
    [one] 1 tipo de recurso
   *[other] { $count } tipos de recurso
}

## List-and-editor workspace (hm/vd-layout): rail toggle, quick switcher, editor/form split.
ws-rail-collapse = Contraer la lista
ws-rail-expand = Mostrar lista
ws-switch-vd = Cambiar de definición de vista
ws-switch-lib = Cambiar a otro elemento
ws-switch-filter = Filtrar por nombre
ws-switch-none = Sin coincidencias
ws-switch-more = Abrir la lista completa
ws-pane-label = Diseño del editor
ws-pane-json = JSON
ws-pane-both = Ambos
ws-pane-form = Formulario
ws-split-label = Cambiar el ancho del editor y del formulario
sb-collapse = Contraer la barra lateral
sb-expand = Expandir la barra lateral
sb-collapsed = Barra lateral contraída
sb-expanded = Barra lateral expandida

## Validation scan (crates/ui/src/validation_scan.rs)
nav-validation-scan = Análisis de validación
vscan-title = Análisis de validación
vscan-lede = Valide todos los recursos que este endpoint ya almacena, igual que lo haría el modo forzado, antes de activarlo.
vscan-validate-one = Validar un recurso
vscan-endpoint-settings = Configuración de validación
vscan-unavailable-title = Los análisis de validación no están disponibles
vscan-unavailable = Los análisis de validación requieren el gestor de endpoints (HFS_MANAGER=on).
vscan-start-title = Iniciar un análisis
vscan-types = Tipos de recurso
vscan-types-hint = Deje todas las casillas vacías para analizar todos los tipos.
vscan-types-text-hint = Tipos de recurso separados por comas; déjelo vacío para analizar todos.
vscan-types-total = { $total } recursos actuales en total.
vscan-advanced = Límites de velocidad
vscan-defaults = Valores del servidor:
vscan-concurrency = Recursos validados a la vez
vscan-rate = Recursos por segundo
vscan-rate-hint = 0 significa sin límite. Manténgalo bajo en un endpoint con mucha carga.
vscan-one-active = Este endpoint ya tiene un análisis activo. Reanúdelo o cancélelo primero.
vscan-needs-admin = Iniciar, pausar y cancelar análisis requiere el rol de administrador en este endpoint.
vscan-start = Iniciar análisis
vscan-settings-title = Configuración del validador
vscan-settings-lede = El análisis aplica lo que el modo forzado aplicaría a una escritura en este endpoint.
vscan-setting-scan-as = Validado como
vscan-setting-scan-as-value = Forzado (los errores cuentan como no válidos)
vscan-setting-mode = Modo actual
vscan-setting-inherited = { $value } (configuración del servidor)
vscan-setting-terminology = Comprobación de terminología
vscan-setting-terminology-server = Servidor de terminología
vscan-setting-stored-profiles = Perfiles almacenados
vscan-setting-required-profiles = Perfiles obligatorios
vscan-setting-meta-profiles = Declaraciones meta.profile
vscan-setting-fhir-version = Versión de FHIR
vscan-yes = Sí
vscan-no = No
vscan-none = Ninguno
vscan-unlimited = sin límite
vscan-limits = { $concurrency } a la vez · { $rate } por segundo · { $page } por página
vscan-limits-label = Límites
vscan-started-by = Iniciado por
vscan-none-yet-title = Aún no hay análisis
vscan-none-yet = Inicie un análisis para ver cuántos recursos almacenados no podría actualizar el modo forzado.
vscan-state-queued = En cola
vscan-state-running = En curso
vscan-state-paused = En pausa
vscan-state-completed = Completado
vscan-state-failed = Fallido
vscan-state-cancelled = Cancelado
vscan-progress = { $scanned } de { $planned } recursos
vscan-progress-planning = Contando recursos…
vscan-verdict-safe = Se puede activar el modo forzado: 0 no válidos de { $total }.
vscan-verdict-unsafe = Aún no es seguro activar el modo forzado: { $invalid } no válidos de { $total }.
vscan-verdict-partial = Hasta ahora: { $invalid } no válidos de { $total } analizados.
vscan-pause = Pausar
vscan-resume = Reanudar
vscan-cancel = Cancelar análisis
vscan-cancel-confirm = ¿Cancelar este análisis? Se conservan los recuentos obtenidos.
vscan-pausing = Pausando tras la página actual…
vscan-cancelling = Cancelando tras la página actual…
vscan-run-settings = Configuración de este análisis
vscan-by-type = Por tipo de recurso
vscan-by-issue = Por problema
vscan-col-type = Tipo
vscan-col-scanned = Analizados
vscan-col-invalid = No válidos
vscan-col-warnings = Solo advertencias
vscan-col-severity = Gravedad
vscan-col-code = Código
vscan-col-path = Ruta
vscan-col-resources = Recursos
vscan-col-example = Ejemplo
vscan-col-started = Inicio
vscan-col-state = Estado
vscan-col-result = Resultado
vscan-occurrences = { $count } apariciones
vscan-no-issues = Sin problemas.
vscan-issues-more = { $count } más no mostrados.
vscan-failures-dropped = La lista conserva { $kept } recursos con errores; { $dropped } más se cuentan pero no se listan.
vscan-failures = Recursos con errores
vscan-failures-total = { $total } recursos con errores · página { $page } de { $pages }
vscan-filter-any = Cualquiera
vscan-filter-apply = Filtrar
vscan-filter-clear = Quitar filtro
vscan-errors = { $n ->
    [one] { $count } error
   *[other] { $count } errores
}
vscan-warnings = { $n ->
    [one] { $count } advertencia
   *[other] { $count } advertencias
}
vscan-no-failures = Ningún recurso con errores.
vscan-pages = Páginas de recursos con errores
vscan-prev = Anterior
vscan-next = Siguiente
vscan-history = Análisis de este endpoint
vscan-history-verdict = { $invalid } no válidos de { $total }
vscan-hint-last = Último análisis de validación ({ $date }): { $invalid } no válidos de { $total }.
vscan-hint-none = Aún no hay análisis: los recursos almacenados que no superen la validación se rechazarán al actualizarlos con el modo forzado.
vscan-hint-run = Compruebe lo que ya está almacenado antes de activar el modo forzado.
vscan-hint-open = Abrir análisis de validación
vscan-exclude-legend = Qué omitir
vscan-exclude-packages = Omitir recursos de paquetes de IG y definiciones integradas
vscan-exclude-packages-hint = Los recursos de conformidad y ejemplos que escribió un paquete instalado, y los parámetros de búsqueda y definiciones de compartimento que el servidor carga de la especificación FHIR, no son datos de este endpoint; sus propios defectos ocultarían el resultado.
vscan-exclude-audit = Omitir AuditEvent
vscan-exclude-audit-hint = El servidor escribe los eventos de auditoría y nunca los modifica, así que enforce no puede afectarlos. Si selecciona AuditEvent arriba, se analizan igualmente.
vscan-exclude-packages-short = Omitir recursos de paquetes e integrados
vscan-exclude-audit-short = Omitir AuditEvent
vscan-col-skipped = Omitidos (paquete / integrados)
vscan-skipped-packages = { $n ->
    [one] { $count } recurso de paquete o integrado omitido
   *[other] { $count } recursos de paquete o integrados omitidos
}
vscan-skipped-audit = { $n ->
    [one] { $count } AuditEvent omitido
   *[other] { $count } AuditEvent omitidos
}
vscan-settings-label = Validador:
vscan-tabs-label = Resultados del análisis
vscan-history-tab = Historial
vscan-group-errors = Errores
vscan-group-warnings = Advertencias
vscan-group-info = Información
vscan-group-kinds = { $count ->
    [one] { $count } tipo de problema
   *[other] { $count } tipos de problema
}
vscan-show-more = Ver todo
vscan-kpi-of = de { $planned } previstos
vscan-kpi-invalid-sub = Rechazados por enforce al actualizar
vscan-kpi-warnings-sub = Válidos, con advertencias
vscan-kpi-skipped = Omitidos
vscan-kpi-skipped-sub = Recursos de paquetes e integrados, AuditEvent
vscan-types-show-all = Mostrar los { $count } tipos
vscan-types-only-findings = Solo tipos con hallazgos
vscan-types-all-clean = Todos los tipos analizados están limpios.
vscan-types-hidden = { $count ->
    [one] { $count } tipo sin hallazgos está oculto.
   *[other] { $count } tipos sin hallazgos están ocultos.
}

## Shared typed FHIR inputs (assets/fhir-inputs.js)
fhir-input-invalid-integer = Introduzca un número entero.
fhir-input-invalid-decimal = Introduzca un número, p. ej. 1.50.
fhir-input-invalid-date = Use AAAA, AAAA-MM o AAAA-MM-DD.
fhir-input-invalid-datetime = Use AAAA, AAAA-MM, AAAA-MM-DD o AAAA-MM-DDThh:mm:ss con zona horaria.
fhir-input-invalid-instant = Use AAAA-MM-DDThh:mm:ss.sss con zona horaria.
fhir-input-invalid-time = Use hh:mm:ss.
fhir-input-invalid-uri = Un URI no puede contener espacios.
fhir-input-invalid-url = Introduzca una URL absoluta, p. ej. https://example.org/x.
fhir-input-invalid-canonical = Introduzca una URL canónica, opcionalmente con |versión.
fhir-input-invalid-reference = Use Tipo/id, una URL absoluta o #id-contenido.
fhir-input-blank = Introduzca un valor o elimine el campo.
fhir-input-too-long = Como máximo { $max } caracteres.
fhir-input-below-min = Debe ser al menos { $min }.
fhir-input-above-max = Debe ser como máximo { $max }.
fhir-input-below-min-exclusive = Debe ser mayor que { $min }.
fhir-input-above-max-exclusive = Debe ser menor que { $max }.
fhir-input-not-in-list = Elija un valor de la lista.
fhir-input-no-matches = Sin resultados.
fhir-input-type-to-search = Escriba para buscar…
fhir-input-searching = Buscando…
fhir-input-unavailable = Value set no disponible: escriba un código.
fhir-input-too-many = Mostrando { $shown } de { $total }: escriba para acotar.
fhir-input-max-items = Como máximo { $max } seleccionados.
fhir-input-use-typed = Usar «{ $text }»
fhir-input-remove-chip = Quitar { $label }

## Resource editor typed controls (hm/editor-smart-inputs)
editor-switch-unset = sin valor
editor-date-pick = Elegir fecha
editor-date-day = Fecha
editor-date-precision = Precisión
editor-date-precision-day = Día (AAAA-MM-DD)
editor-date-precision-month = Mes (AAAA-MM)
editor-date-precision-year = Año (AAAA)
editor-date-time = Hora
editor-date-datetime = Fecha y hora
editor-date-zone = Zona horaria
editor-date-apply = Usar
editor-choose-code = Elegir…
editor-code-not-listed = no está en el value set
editor-search-or-type = Buscar o escribir…
editor-quantity-value = valor
editor-quantity-unit = unidad
editor-multi-add = Añadir un código…
editor-max-chars = ≤ { $max } caracteres
editor-profile = Perfil
editor-show-all = Mostrar todos los elementos
editor-server-checking = Comprobando con el servidor…
editor-server-ok = Comprobación del servidor correcta
editor-server-issues = Servidor: { $count } problemas
editor-server-title = Validación del servidor (lo que comprobará Guardar)
editor-server-unavailable = Comprobación del servidor no disponible
editor-confirm-switch-type = ¿Cambiar a otro tipo? Se eliminará el valor actual.
editor-show-fields = Mostrar campos
editor-hide-fields = Ocultar campos
editor-invalid-fields = Corrija los campos marcados antes de guardar.
editor-required-hint = Obligatorio (mín. 1)
editor-help = Acerca de este campo
editor-help-cardinality = Cardinalidad
editor-help-required = obligatorio
editor-help-binding = Vinculación
editor-help-range = Rango
editor-help-max-length = Longitud máxima
editor-help-targets = Destinos
editor-help-path = Ruta
editor-switch-type = cambiar tipo
editor-move-up = Subir
editor-move-down = Bajar
editor-check-period = El inicio es posterior al fin.
editor-check-range = El mínimo es mayor que el máximo.

## Search builder: typed value controls (search_value.rs)
sv-choose-codes = Elegir códigos…
sv-or-hint = Varios códigos coinciden con cualquiera de ellos (O).
sv-system = Sistema
sv-code = Código
sv-code-placeholder = Busque un código o escriba sistema|código
sv-date = Fecha
sv-range = Rango de fechas (desde – hasta)
sv-from = Desde
sv-to = Hasta
sv-number = Número
sv-unit = Unidad (UCUM)
sv-reference = Recurso
sv-reference-placeholder = Busque o escriba Tipo/id
sv-chain = O busque por un campo del recurso referenciado
sv-chain-type = Tipo referenciado
sv-chain-none = — sin encadenar —
sv-chain-leaf = Su parámetro
sv-chain-hint = Búsqueda encadenada: el valor de arriba se compara con este parámetro del recurso referenciado.
sv-text = Valor
sv-composite-hint = Las partes se comparan juntas (unidas con $).
sv-missing = Presencia
sv-missing-off = Coincidir con el valor
sv-missing-true = Ausente (:missing=true)
sv-missing-false = Presente (:missing=false)
sv-apply = Aplicar
sv-prefix = Comparación
sv-prefix-eq = igual a
sv-prefix-ne = distinto de
sv-prefix-gt = mayor que
sv-prefix-lt = menor que
sv-prefix-ge = mayor o igual
sv-prefix-le = menor o igual
sv-prefix-sa = empieza después
sv-prefix-eb = termina antes
sv-prefix-ap = aproximadamente
sv-match = Coincidencia
sv-match-default = Predeterminado
sv-error-param = Elija primero un parámetro.
sv-error-empty = Introduzca un valor.
sv-error-number = Introduzca un número, p. ej. 5.4.
sv-error-chain = Elija el tipo referenciado y su parámetro.
sv-value-control = Asistente de valor
sv-param-info = Acerca de este parámetro
sv-info-type = Tipo
sv-info-modifiers = Modificadores
sv-info-binding = Value set
sv-info-targets = Destinos

## Endpoint switcher (crates/ui/src/manager/switch.rs): the toast after a
## switch that could not keep the page exactly.
switch-notice-page = Esa página no está disponible en este endpoint: se muestra la más cercana que sí lo está.
switch-notice-unsupported = { $endpoint } no admite { $type }: se muestra Recursos en su lugar.
switch-notice-missing = { $type }/{ $id } no existe en { $endpoint }: se muestra la lista de { $type } en su lugar.
switch-notice-empty = Todavía no hay recursos { $type } en { $endpoint }.

## CQL logic console (/ui/cql): the CQL in an endpoint's implementation guides.
nav-cql = Lógica CQL
packages-cql-link = Explorar la lógica CQL de este paquete
cql-title = Lógica CQL
cql-lede = Las Library, Measure, PlanDefinition y ActivityDefinition de este endpoint y cómo dependen entre sí.
cql-back = Lógica CQL
cql-degraded = No se pudieron listar algunos artefactos; el mapa puede estar incompleto.
cql-package-unavailable = El filtro por paquete requiere la administración de paquetes IG (HFS_ADMIN_UI) y permiso para leerla; se muestran todos los artefactos.
cql-package-invalid = El filtro por paquete debe tener la forma nombre#versión; se muestran todos los artefactos.
cql-filter-text = Nombre o URL
cql-filter-text-hint = p. ej. Immunization, cqfmeasures
cql-filter-type = Tipo
cql-filter-type-all = Todos los tipos ({ $count })
cql-filter-package = Paquete
cql-filter-apply = Filtrar
cql-filter-reset = Restablecer
cql-engine-on = Las Library con solo CQL se compilan a ELM con el motor CQL configurado.
cql-engine-off = No hay motor CQL configurado (HFS_CQL_ENGINE_URL): las Library sin ELM publicado muestran solo su código CQL.
cql-map-graph = Relaciones
cql-map-shown = Mostrados: { $count }
cql-map-too-big = Demasiados artefactos para el grafo de relaciones. Restrinja el filtro para verlo.
cql-map-empty = No hay relaciones que dibujar.
cql-legend = Leyenda
cql-node-missing = No está en este endpoint
cql-graph-needs-js = El grafo necesita JavaScript; las listas de esta página funcionan sin él.
cql-col-type = Tipo
cql-col-name = Nombre
cql-col-canonical = Canónico
cql-col-status = Estado
cql-col-deps = Referencias
cql-empty = Ningún artefacto CQL coincide.
cql-rows-truncated = Solo se listan las primeras 2.000 filas. Restrinja el filtro para ver el resto.
cql-library-lede = Library CQL
cql-open-editor = Abrir en el editor
cql-field-url = URL canónica
cql-field-using = Modelo de datos
cql-field-elm = ELM
cql-field-description = Descripción
cql-field-used-by = Usada por
cql-field-libraries = Library
cql-elm-embedded = Publicado con la Library
cql-elm-engine = Compilado por el motor CQL
cql-elm-none = No disponible
cql-elm-unavailable-engine = ELM no disponible: la Library no publica application/elm+json y no hay motor CQL configurado (HFS_CQL_ENGINE_URL). Abajo se muestran el código y las declaraciones.
cql-elm-unavailable-cql = Esta Library no contiene código CQL (text/cql) ni ELM que leer.
cql-graph-title = Dependencias de define
cql-define-pick = Define
cql-logic-title = Lógica
cql-source-title = Código CQL
cql-source-lines = { $count ->
    [one] { $count } línea
   *[other] { $count } líneas
}
cql-no-source = Esta Library no tiene código CQL.
cql-decl-title = Declaraciones
cql-decl-empty = Sin declaraciones.
cql-decl-includes = Inclusiones
cql-decl-valuesets = Value sets
cql-decl-codes = Códigos
cql-decl-codesystems = Sistemas de códigos
cql-decl-parameters = Parámetros
cql-decl-called = llamada { $alias }
cql-decl-not-found = No está en este endpoint
cql-decl-expand = Expandir
cql-decl-lookup = Consultar
cql-decl-default = por defecto
cql-measure-lede = Las poblaciones del Measure y el CQL que las define.
cql-measure-scoring = Puntuación
cql-measure-improvement = Notación de mejora
cql-measure-type = Tipo
cql-measure-group = Grupo { $group }
cql-measure-population = Población
cql-measure-criteria = Criterio
cql-measure-stratifier = Estratificador
cql-measure-supplemental = Datos suplementarios
cql-measure-no-groups = Este Measure no define grupos.
cql-plan-lede = Las acciones del plan, cuándo se aplican y los valores que asignan.
cql-plan-type = Tipo
cql-plan-actions = Acciones
cql-plan-action-count = { $count ->
    [one] { $count } acción
   *[other] { $count } acciones
}
cql-plan-no-actions = Este PlanDefinition no define acciones.
cql-plan-untitled = Acción sin título
cql-plan-condition = Condición
cql-plan-dynamic = Asigna
cql-plan-definition = Definición:
cql-plan-truncated = Solo se listan las primeras 400 acciones.
cql-js-all-of = Todas
cql-js-any-of = Cualquiera
cql-js-not = No
cql-js-exists = Existe
cql-js-if = Si
cql-js-case = Según
cql-js-when = Cuando
cql-js-query = Consulta
cql-js-union = Unión de
cql-js-intersect = Intersección de
cql-js-except = Excepto
cql-js-call = Llamada
cql-js-op = Operación
cql-js-role-if = si
cql-js-role-then = entonces
cql-js-role-else = si no
cql-js-role-case = según
cql-js-role-when = cuando
cql-js-role-from = desde
cql-js-role-where = donde
cql-js-role-return = devuelve
cql-js-role-with = con
cql-js-role-without = sin
cql-js-role-such-that = tal que
cql-js-role-let = sea
cql-js-role-sort = orden
cql-js-join-and = y
cql-js-join-or = o
cql-js-loading = Leyendo el ELM de la Library…
cql-js-tree-empty = Seleccione un define en el grafo o en la lista para ver su lógica.
cql-js-tree-back = Atrás
cql-js-expand-all = Expandir todo
cql-js-collapse-all = Contraer todo
cql-js-lines = Líneas %start%–%end%
cql-js-open-page = Abrir
cql-js-reason-engine-not-configured = ELM no disponible: motor no configurado.
cql-js-reason-no-cql = ELM no disponible: la Library no tiene código CQL.
cql-js-reason-engine-failed = El motor CQL no pudo compilar esta Library: %message%
cql-js-error = El análisis falló: %message%
cql-js-missing = Inclusiones no encontradas en este endpoint: %list%
cql-js-translator-messages = Mensajes del traductor
cql-js-source-embedded = ELM publicado con la Library
cql-js-source-engine = ELM compilado por el motor CQL
cql-js-cached = en caché
cql-js-meta-dataType = Tipo de datos
cql-js-meta-profile = Perfil
cql-js-meta-codePath = Ruta del código
cql-js-meta-valueSet = Value set
cql-js-meta-code = Código
cql-js-meta-library = Library
cql-js-meta-context = Contexto
cql-js-meta-url = URL
cql-js-kind-define = Define
cql-js-kind-function = Función
cql-js-kind-external = Library incluida
cql-js-kind-retrieve = Requisito de datos
cql-js-graph-count = %defines% define · %retrieves% requisitos de datos · %external% externos
cql-js-graph-empty = Esta Library no tiene definiciones.
cql-js-graph-find = Buscar un define
cql-js-details = Detalles

# ---- Phase B data area (console UI consolidation, step 3) ----
history-feed-heading = Historial
bulk-export-empty-title = Aún no hay exportaciones
bulk-export-empty-text = Las exportaciones que inicie aparecen aquí con su progreso y sus archivos.
bulk-export-basics = Datos básicos
bulk-export-all-types-hint = { $count } tipos de recurso. Desmarque para elegir algunos.
bulk-import-empty-title = Aún no hay envíos
bulk-import-empty-text = Cree un envío para cargar un manifiesto de datos masivos en este endpoint.
bulk-import-detail-summary = Envío
sql-export-empty-title = Aún no hay exportaciones SQL
sql-export-empty-text = Exporte ViewDefinitions y consultas SQL como archivos; cada trabajo muestra aquí su progreso y sus resultados.
sql-export-subject-status-active = Activo
sql-export-subject-status-draft = Borrador
sql-export-subject-status-retired = Retirado
sql-export-subject-status-unknown = Desconocido
sql-export-output-heading = Salida
cap-page-summary = { $from }–{ $to } de { $total }
cap-page-prev = Anterior
cap-page-next = Siguiente
cmp-col-type = Tipo de recurso
cmp-col-membership = Pertenencia
cmp-col-params = Parámetros de enlace
packages-required-by = Requerido por %count%
packages-page-summary = %from%–%to% de %total%
packages-page-prev = Anterior
packages-page-next = Siguiente
packages-col-requested = Solicitado
packages-col-resolved = Resuelto
packages-show-all = Mostrar los %count%
packages-show-resources = Mostrar recursos
cql-artifacts-heading = Artefactos de conocimiento
cql-define-pick-placeholder = Elija un define…
cql-decl-col-name = Nombre
cql-decl-col-value = Valor
cql-decl-col-detail = Detalle

# ---- Phase C page templates ----
hts-detail-description = Descripción
cql-filter-more = Filtros
bulk-export-col-name = Exportación
bulk-export-col-status = Estado
bulk-export-col-progress = Progreso
bulk-export-col-files = Archivos
bulk-export-col-actions = Acciones
sp-facet-type-all = Todos los tipos
sp-facet-source-all = Todos los orígenes
sp-filter-apply = Aplicar
packages-jobs-col-package = Paquete
packages-jobs-col-kind = Trabajo
packages-jobs-col-status = Estado
packages-jobs-col-when = Inicio
packages-jobs-col-actions = Acciones
packages-tab-jobs = Trabajos
packages-toolbar-label = Filtrar paquetes
packages-install-open = Instalar paquete
packages-install-title = Instalar un paquete
packages-install-ways = Formas de instalar
packages-way-search = Buscar en el registro
packages-way-name = Nombre y versión
packages-search-registry = Busque paquetes por nombre, título o canonical…
packages-search-hint = Los resultados vienen del registro de paquetes FHIR; con el registro desactivado, del índice del mercado.
packages-search-start = Escriba al menos dos caracteres para buscar.
packages-search-empty = Ningún paquete coincide.
packages-choose = Elegir
packages-review-plan = Revisar el plan de instalación
packages-step-plan = Plan
packages-step-confirm = Confirmar
packages-preview-badge = Vista previa (no instalado)
packages-preview-lede = Todavía no se ha instalado nada. Revise el plan y las opciones; la instalación solo empieza cuando la confirme en el último paso.
packages-col-action = Acción
packages-col-actions = Acciones
packages-col-required-by = Requerido por
packages-col-skip = Omitir
packages-col-publisher = Editor
packages-col-latest = Última
packages-col-date = Publicado
packages-next-options = Siguiente: opciones
packages-next-confirm = Siguiente: confirmar
packages-confirm-title = Listo para instalar — aún no instalado
packages-confirm-lede = Estos paquetes y recursos se escriben en este endpoint cuando pulse el botón de instalar de abajo.
packages-confirm-replanning = Actualizando el plan con estas opciones…
packages-confirm-install = Instalar %packages% paquetes (%resources% recursos)
packages-confirm-install-one = Instalar 1 paquete (%resources% recursos)
packages-nothing-to-install = Nada que instalar: todos los paquetes del plan ya están instalados.
packages-fact-package = Paquete
packages-fact-packages = Paquetes a instalar
packages-fact-hfs = Recursos a este servidor
packages-fact-hts = Al servidor de terminología
packages-yes = Sí
packages-no = No
packages-wizard-installing = Instalando %package%
packages-wizard-removing = Eliminando %package%
packages-wizard-waiting = Esperando el primer paquete…
packages-progress-close-note = Puede cerrar esta ventana: la instalación sigue y aparece en Trabajos.
packages-continue-install = Continuar la instalación
packages-preview-notice-title = Instalación sin terminar
packages-preview-notice = Se previsualizó el plan de instalación de %package%, pero no se instaló nada.
packages-discard-preview = Descartar vista previa
packages-discard-hint = Descartar no se puede deshacer: la vista previa ya no podrá continuarse. No se instaló nada, así que no se elimina nada.
packages-job-discarded = descartada
packages-job-consumed = instalada
packages-job-superseded = reemplazada
packages-plan-step = Paso 1 · Vista previa (%when%): %packages% paquetes · %hfs% recursos a este servidor · %hts% al servidor de terminología
packages-plan-step-gone = Paso 1 · Vista previa: este servidor ya no la conserva
packages-kind-discarded = Vistas previas finalizadas
packages-discarded-toast = Vista previa de %package% descartada. No se instaló nada.
packages-discard-all = Borrar vistas previas terminadas (%count%)
packages-discard-all-toast = %count% vistas previas descartadas. No se instaló nada.
packages-discard-failed = No se pudo descartar la vista previa: %detail%
packages-cancel-requested = Cancelando la instalación de %package%…
packages-cancel-failed = No se pudo cancelar: %detail%
packages-result-cancelled-none = Cancelada antes de escribir nada.
packages-filter-status = Estado
packages-status-all = Todos los estados
packages-status-requested = Instalados a petición
packages-status-dependency = Dependencias
packages-status-update = Actualización disponible
packages-status-problem = Fallidos o incompletos
packages-state-update = actualización %version%
packages-installed-empty-title = Aún no hay paquetes instalados
packages-installed-empty-text = Instale una guía de implementación desde el registro, por nombre y versión o desde un archivo .tgz.
packages-installed-none-match = Ningún paquete instalado coincide con estos filtros.
packages-detail = Detalles
packages-facets = Filtros
packages-facets-hide = Ocultar filtros
packages-facets-show = Mostrar filtros
packages-facet-all = Todas
packages-facet-more = Mostrar todo (%count%)
packages-facet-less = Mostrar menos
packages-filter-clear = Borrar filtros
packages-jobs-search = Buscar trabajos por paquete…
packages-market-fhir-endpoint = Versión FHIR de este endpoint
packages-market-all-fhir = Todas las versiones FHIR
packages-market-all-countries = Todos los países
packages-market-all-categories = Todas las categorías
packages-market-all-publishers = Todos los editores
packages-country-uv = Internacional
packages-market-detail-versions = Versiones
packages-market-detail-deps = Las dependencias se muestran en el plan de instalación, antes de instalar nada.
packages-install-latest = Instalar %version%
packages-not-installed = No instalado
packages-latest-tag = última
packages-pagination = Páginas
packages-jobs-col-progress = Progreso
packages-jobs-col-resources = Recursos
packages-jobs-col-duration = Duración
packages-jobs-col-errors = Errores
packages-jobs-filter-kind = Tipo
packages-kind-all = Todos los trabajos
packages-jobs-count = Trabajos: %count%
packages-jobs-none-match = Ningún trabajo de este tipo.
packages-job-view = Ver
packages-duration-s = %s% s
packages-duration-m = %m% min %s% s
packages-detail-no-resources = Este paquete no escribió recursos.
packages-detail-versions = Versiones
packages-detail-versions-sub = Instaladas aquí y publicadas en el registro
packages-detail-versions-unavailable = El registro no pudo listar versiones: %detail%
packages-version-this = esta versión
packages-version-available = disponible
packages-res-browse-package = Abrir en Recursos
packages-opt-mode-upgrade-title = Actualizar
packages-opt-mode-side-title = En paralelo
packages-opt-policy-newer-title = Una más nueva sirve
packages-opt-policy-exact-title = Versiones exactas
packages-opt-terminology-auto-title = Servidor de terminología
packages-opt-terminology-hfs-title = Este servidor
packages-opt-terminology-both-title = Ambos
