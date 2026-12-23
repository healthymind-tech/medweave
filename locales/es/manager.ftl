# MedWeave — manager console catalog (package P5)
# Locale: Español (es). en is the source locale; zh-Hant must define the same keys
# (checked by crates/ui tests).

## Navigation

mgr-nav-section-manager = Administración
mgr-nav-section-data = Datos
mgr-nav-section-configure = Configurar
mgr-nav-section-operate = Operar
mgr-nav-section-terminology = Terminología
mgr-nav-section-idp = Servidores de autorización
mgr-nav-section-server = Servidor
mgr-nav-section-settings = Configuración
mgr-nav-overview = Todos los endpoints
mgr-nav-endpoint-home = Inicio del endpoint
mgr-nav-config = General
mgr-nav-security = Seguridad
mgr-nav-validation = Validación e IG
mgr-nav-terminology = Servicio de terminología
mgr-nav-sync = Sincronización
mgr-nav-audit = Registro de auditoría
mgr-nav-history = Historial de configuración
mgr-nav-about = Acerca de
mgr-switch-endpoint = Cambiar de endpoint
mgr-all-endpoints = Todos los endpoints
mgr-endpoint-count = { $count ->
    [one] { $count } endpoint
   *[other] { $count } endpoints
}
mgr-breadcrumb = Ruta de navegación
mgr-skip-to-content = Ir al contenido
mgr-footer-brand = MedWeave
mgr-footer-based-on = Basado en Helios FHIR Server (licencia MIT) de Helios Software
mgr-copied = Copiado al portapapeles
mgr-back = Atrás
mgr-next = Siguiente
mgr-back-overview = Volver a todos los endpoints

## Overview

mgr-overview-title = Endpoints FHIR
mgr-overview-lede = Todos los servicios FHIR que expone este servidor, cada uno con su propia URL base, versión de FHIR, seguridad y validación.
mgr-action-new-endpoint = Nuevo endpoint
mgr-action-open = Abrir
mgr-action-browse-data = Explorar datos
mgr-action-duplicate = Duplicar
mgr-action-enable = Habilitar
mgr-action-disable = Deshabilitar
mgr-action-delete = Eliminar endpoint
mgr-action-edit = Editar
mgr-action-view-all = Ver todo
mgr-action-create = Crear endpoint
mgr-more-actions = Más acciones para { $endpoint }
mgr-default-endpoint = Endpoint predeterminado (ruta raíz)
mgr-copy-base-url = Copiar URL base
mgr-copy-of = { $name } (copia)
mgr-stat-resources = Recursos
mgr-stat-types = Tipos
mgr-stat-rpm = Sol./min
mgr-stat-last-write = Última escritura
mgr-sparkline-label = Solicitudes por minuto durante la última hora
mgr-filter-label = Filtrar endpoints
mgr-filter-search = Buscar por nombre, ruta o etiqueta
mgr-filter-status = Estado
mgr-filter-all = Todos
mgr-filter-apply = Aplicar
mgr-filter-clear = Borrar filtros
mgr-showing = { $count ->
    [one] Se muestra { $count } endpoint
   *[other] Se muestran { $count } endpoints
}
mgr-empty-title = Aún no hay endpoints
mgr-empty-text = Un endpoint es un servicio FHIR con su propia URL base, versión de FHIR, autenticación y validación, almacenado por separado de los demás. Cree uno para un entorno de pruebas de una IG, un socio o una copia de preproducción.
mgr-nomatch-title = Ningún endpoint coincide
mgr-nomatch-text = Pruebe con otro término de búsqueda u otro filtro de estado.
mgr-flash-created = Se creó el endpoint { $endpoint }.
mgr-flash-status = Se actualizó el endpoint { $endpoint }.
mgr-health-title = Estado del servidor
mgr-health-database = Base de datos
mgr-health-terminology = Terminología
mgr-health-instances = Instancias
mgr-health-keyring = Anillo de claves secretas
mgr-health-console = Inicio de sesión en la consola
mgr-health-ok = Correcto
mgr-health-degraded = Degradado
mgr-health-down = Inaccesible
mgr-health-unknown = Sin datos
mgr-health-keyring-set = Configurado
mgr-health-keyring-unset = No configurado
mgr-console-none = Abierta (sin inicio de sesión)
mgr-console-oidc = Inicio de sesión único (OIDC)
mgr-console-local = Cuentas integradas

## Badges

mgr-status-enabled = Habilitado
mgr-status-disabled = Deshabilitado
mgr-status-provisioning = Aprovisionando
mgr-status-deleted = Eliminado
mgr-disabled-short = deshabilitado
mgr-auth-off = Sin autenticación
mgr-auth-write-protect = Protegido contra escritura
mgr-auth-full = SMART obligatorio
mgr-validation-off = Validación desactivada
mgr-validation-log = Validación: registrar
mgr-validation-enforce = Validación: aplicar
mgr-inherited-short = servidor
mgr-env-managed = Gestionado por archivo de configuración
mgr-none = Ninguno

## Endpoint home

mgr-kpi-title = Cifras clave
mgr-kpi-types = { $count ->
    [one] { $count } tipo de recurso
   *[other] { $count } tipos de recurso
}
mgr-kpi-pending = Contando…
mgr-kpi-export = Trabajos de exportación
mgr-kpi-import = Trabajos de importación
mgr-kpi-active = en cola o en ejecución
mgr-kpi-dashboard = Recursos a lo largo del tiempo
mgr-kpi-dashboard-sub = Abrir el panel
mgr-home-config = Configuración de un vistazo
mgr-home-types = Tipos de recurso principales
mgr-home-types-empty = Aún no hay recursos almacenados.
mgr-home-activity = Actividad reciente
mgr-home-changes = Cambios de configuración recientes
mgr-server-default = Predeterminado del servidor
mgr-changed-fields = { $count ->
    [one] { $count } campo modificado
   *[other] { $count } campos modificados
}
mgr-change-create = Creado
mgr-change-update = Actualizado
mgr-change-status = Estado cambiado
mgr-outcome-ok = Correcto
mgr-outcome-failed = Error

## Configuration forms

mgr-saved = Cambios guardados. Se aplican de inmediato a las nuevas solicitudes.
mgr-save = Guardar cambios
mgr-save-bar = Guardar cambios
mgr-review-changes = Revisar cambios
mgr-diff-none = Aún no hay cambios.
mgr-diff-field = Campo
mgr-diff-before = Antes
mgr-diff-after = Después
mgr-form-errors = { $count ->
    [one] Corrija { $count } problema a continuación.
   *[other] Corrija { $count } problemas a continuación.
}
mgr-conflict = Otra persona modificó este endpoint mientras usted lo editaba (ahora revisión { $revision }). Vuelva a cargar para ver su cambio o sobrescríbalo con el suyo.
mgr-conflict-reload = Volver a cargar
mgr-conflict-overwrite = Sobrescribir con mis cambios
mgr-locked-env = Este endpoint está declarado en HFS_ENDPOINTS_FILE y aquí es de solo lectura; modifique el archivo y reinicie.
mgr-locked-readonly = La configuración de endpoints es de solo lectura en esta implementación.
mgr-locked-role = Puede ver esta configuración; para modificarla se requiere el rol de administrador del servidor.
mgr-inherit-label = Heredar del servidor
mgr-own-settings = Configuración propia
mgr-inherit-auth = Configuración del servidor: { $mode }
mgr-inherit-validation = Configuración del servidor: { $mode }
mgr-inherit-terminology = Configuración del servidor: { $url }
mgr-inherit-cors = Configuración del servidor: { $origins }
mgr-inherit-rate = Configuración del servidor (anónimas / autenticadas por minuto): { $limits }

mgr-sec-identity = Identidad
mgr-sec-identity-desc = Cómo se denomina este endpoint en la consola.
mgr-sec-address = Dirección y versión de FHIR
mgr-sec-address-desc = Dónde acceden los clientes a este endpoint y qué versión de FHIR utiliza.
mgr-sec-console = Acceso desde la consola
mgr-sec-console-desc = Si un usuario con sesión iniciada en la consola puede leer o escribir los datos de este endpoint a través de la consola.
mgr-field-display-name = Nombre visible
mgr-field-name = Nombre
mgr-field-name-hint = El nombre no puede cambiarse después de la creación.
mgr-field-name-rules = Letras minúsculas, dígitos y guiones; debe empezar por una letra.
mgr-field-description = Descripción
mgr-field-labels = Etiquetas
mgr-field-labels-hint = Un par clave=valor por línea, p. ej., env=test. Se utiliza para filtrar.
mgr-field-path = Ruta
mgr-field-path-root = Raíz de la URL base de FHIR (el endpoint predeterminado)
mgr-field-path-hint = El segmento de URL que sigue a la base de FHIR. Déjelo vacío para usar el nombre.
mgr-field-path-same = igual que el nombre
mgr-field-path-change-hint = Cambiar la ruta cambia la URL base: habrá que actualizar todos los clientes.
mgr-field-fhir-version = Versión de FHIR
mgr-field-fhir-version-hint = Solo se ofrecen las versiones con las que se compiló este servidor.
mgr-field-storage = Almacenamiento
mgr-field-storage-tenant = Tenant
mgr-field-storage-hint = No se puede cambiar después de la creación.
mgr-field-tenant = Tenant de almacenamiento
mgr-field-cors = Orígenes CORS
mgr-field-rate-limit = Límites de solicitudes
mgr-field-terminology-server = Servidor de terminología
mgr-field-console-access = Acceso a los datos desde la consola
mgr-console-access-role-based = Según el rol
mgr-console-access-role-based-desc = Los lectores leen; los editores y administradores también escriben.
mgr-console-access-read-only = Solo lectura
mgr-console-access-read-only-desc = Todos los roles de la consola leen; nadie escribe a través de la consola.
mgr-console-access-off = Desactivado
mgr-console-access-off-desc = Aquí la sesión de la consola no sirve como credencial; utilice un token.
mgr-field-legacy-header = Aceptar X-Tenant-ID (multitenencia heredada)
mgr-field-legacy-header-hint = Permite a los clientes elegir un tenant no vinculado en el endpoint predeterminado. Los tenants vinculados a un endpoint con nombre siempre se rechazan.

mgr-sec-auth = Autenticación FHIR (SMART on FHIR)
mgr-sec-auth-desc = Qué solicitudes a este endpoint requieren un token OAuth y qué proveedor de identidad los emite.
mgr-field-auth-mode = Modo de autenticación
mgr-auth-mode-off = Desactivado
mgr-auth-mode-off-desc = No se requiere credencial; los tokens se ignoran.
mgr-auth-mode-write-protect = Protegido contra escritura
mgr-auth-mode-write-protect-desc = Cualquiera puede leer; las escrituras requieren un token.
mgr-auth-mode-full = SMART obligatorio
mgr-auth-mode-full-desc = Todas las solicitudes, excepto las de descubrimiento y metadatos, requieren un token.
mgr-field-issuer = Emisor
mgr-field-issuer-hint = Valor iss exacto de los tokens aceptados.
mgr-field-jwks = URL de JWKS
mgr-field-jwks-hint = Dónde obtiene este servidor las claves de firma (puede ser una dirección interna).
mgr-field-audience = Audiencia
mgr-field-audience-hint = Valor aud obligatorio. Asigne uno propio a cada endpoint para que los demás rechacen un token emitido para uno de ellos.
mgr-field-algorithms = Algoritmos
mgr-field-algorithms-hint = Separados por comas; vacío significa RS256, RS384, ES256, ES384.
mgr-field-clock-skew = Desfase de reloj (segundos)
mgr-field-jwks-max-age = Duración de la caché de JWKS (segundos)
mgr-field-seconds-default-60 = Vacío significa 60.
mgr-field-seconds-default-300 = Vacío significa 300.
mgr-test-auth = Probar emisor y JWKS
mgr-test-auth-unavailable = La prueba de conexión estará disponible con la API de administración de endpoints.
mgr-field-scopes = Scopes aceptados
mgr-scope-patient = Scopes patient/
mgr-scope-user = Scopes user/
mgr-scope-system = Scopes system/
mgr-scope-v1 = Scopes SMART v1 (.read, .write)
mgr-scope-v1-hint = Los scopes v2 (.rs, .cruds) siempre se aceptan.
mgr-field-non-compartment = Tokens de paciente y tipos de referencia compartidos
mgr-non-compartment-allow = Legibles (Medication, Practitioner, Organization…)
mgr-non-compartment-deny = No accesibles
mgr-sec-smart = Documento de descubrimiento SMART
mgr-smart-discover = Completar a partir de la configuración OpenID del emisor
mgr-smart-discover-hint = Los campos vacíos se obtienen del emisor.
mgr-smart-authorize = Endpoint de autorización
mgr-smart-token = Endpoint de token
mgr-smart-jwks = URI pública de JWKS
mgr-accept-admin = Aceptar la credencial de administrador
mgr-accept-admin-hint = El administrador de emergencia (HFS_ADMIN_PASSWORD) puede actuar en este endpoint.
mgr-sec-cors = CORS
mgr-sec-cors-desc = Qué aplicaciones de navegador de otros orígenes pueden llamar a este endpoint.
mgr-cors-enabled = Responder a solicitudes CORS
mgr-cors-origins = Orígenes permitidos
mgr-cors-origins-hint = Un origen por línea (https://app.example.org), o * para cualquiera.
mgr-cors-credentials = Permitir credenciales (nunca con *)
mgr-cors-headers = Encabezados de solicitud adicionales
mgr-cors-headers-hint = Separados por comas; se añaden a la lista predeterminada.
mgr-sec-rate = Límites de solicitudes
mgr-sec-rate-desc = Solicitudes por minuto por cliente, por instancia del servidor.
mgr-rate-anonymous = Anónimas por minuto
mgr-rate-authenticated = Autenticadas por minuto
mgr-rate-burst = Ráfaga (segundos de margen)
mgr-rate-zero-unlimited = 0 significa ilimitado.
mgr-rate-burst-hint = 0 significa el valor predeterminado del servidor (10).

mgr-sec-validation = Validación de escrituras
mgr-sec-validation-desc = Si los recursos escritos en este endpoint se comprueban con respecto a sus perfiles.
mgr-field-validation-mode = Modo de validación
mgr-validation-mode-off = Desactivado
mgr-validation-mode-off-desc = Las escrituras no se validan ($validate sigue funcionando).
mgr-validation-mode-log = Registrar
mgr-validation-mode-log-desc = Se validan; los problemas se registran y las escrituras se aceptan.
mgr-validation-mode-enforce = Aplicar
mgr-validation-mode-enforce-desc = Una escritura con errores se rechaza (422).
mgr-field-terminology-check = Comprobación de terminología
mgr-field-terminology-check-hint = Cómo se comprueban los enlaces de códigos durante la validación.
mgr-term-check-off = Desactivada
mgr-term-check-embedded = Solo value sets integrados
mgr-term-check-remote = Integrados y, después, el servidor de terminología
mgr-term-check-remote-only = Solo el servidor de terminología
mgr-stored-profiles = Usar los perfiles almacenados en este endpoint
mgr-stored-profiles-hint = StructureDefinitions de los paquetes IG instalados y de los archivos subidos.
mgr-required-profiles = Perfiles obligatorios
mgr-required-profiles-hint = Un "ResourceType canonical-url" por línea; toda escritura de ese tipo debe cumplirlo.
mgr-sec-igs = Paquetes de guías de implementación (IG)
mgr-sec-igs-desc = Los paquetes IG se instalan en el almacenamiento propio de este endpoint; los demás endpoints no se ven afectados.
mgr-igs-manage = Gestionar paquetes IG
mgr-igs-validate = Validar un recurso

mgr-sec-terminology = Servidor de terminología
mgr-sec-terminology-desc = El servidor utilizado para $expand, búsquedas :in, validación remota e importaciones de terminología de IG.
mgr-term-server = URL del servidor
mgr-term-server-hint = Dirección a la que llama este servidor (puede ser interna).
mgr-term-public = URL de la consola
mgr-term-public-hint = Dirección que un navegador puede abrir, para los enlaces.
mgr-term-timeout = Tiempo de espera (segundos)
mgr-term-timeout-hint = Vacío significa el valor predeterminado del servidor.
mgr-term-token = Token de acceso
mgr-term-token-hint = Se envía en las importaciones de terminología.
mgr-sec-hts = Sección de terminología
mgr-sec-hts-desc = Explore los sistemas de códigos, value sets y mapas de conceptos del servicio de terminología en esta consola.
mgr-open-hts = Abrir Terminología

mgr-secret-set = Definido
mgr-secret-unset = No definido
mgr-secret-replace = Reemplazar por
mgr-secret-enter = Valor
mgr-secret-hint = Solo escritura: el valor almacenado nunca se muestra. Déjelo vacío para conservarlo.
mgr-secret-clear = Borrar el valor almacenado

mgr-danger-title = Zona de peligro
mgr-danger-desc = Estas acciones afectan a todos los clientes de este endpoint.
mgr-danger-disable-desc = Las solicitudes responden 503 hasta que se vuelva a habilitar. Los datos y la configuración se conservan.
mgr-danger-enable-desc = El endpoint vuelve a atender solicitudes.
mgr-danger-delete-desc = El endpoint deja de enrutarse y su nombre y ruta quedan libres. Usted elige si sus datos almacenados se eliminan con él o se conservan.
mgr-danger-type-name = Escriba { $endpoint } para confirmar
mgr-danger-confirm-mismatch = El nombre no coincide.
mgr-confirm-disable = ¿Desea deshabilitar el endpoint { $endpoint }? Sus clientes recibirán 503 hasta que se vuelva a habilitar.

mgr-warn-no-audience = La autenticación está activada, pero no se ha definido ninguna audiencia: se aceptaría un token emitido para otro endpoint del mismo proveedor de identidad.
mgr-warn-shared-audience = Otro endpoint usa el mismo emisor y la misma audiencia: los tokens son intercambiables entre ellos.
mgr-warn-http-jwks = La URL de JWKS usa http sin cifrar; utilice https, salvo que sea una dirección interna.
mgr-info-admin-credential = Aquí se acepta la credencial de administrador (habitual para el acceso de emergencia).
mgr-info-enforce = La validación se aplica: las escrituras con errores se rechazan.
mgr-info-cors-any = CORS permite cualquier origen.

## Sync, audit, history

mgr-sync-jobs = Trabajos de sincronización que afectan a este endpoint
mgr-sync-new = Nueva sincronización
mgr-sync-all = Todas las sincronizaciones
mgr-sync-none = Ningún trabajo de sincronización lee de este endpoint ni escribe en él.
mgr-sync-empty-title = Aún no hay sincronizaciones
mgr-sync-empty-text = Los trabajos de sincronización copian recursos en un solo sentido entre endpoints, o desde y hacia servidores FHIR externos, una vez o de forma continua.
mgr-sync-unavailable-title = La sincronización no está disponible
mgr-sync-unavailable = Los trabajos de sincronización aún no están habilitados en este servidor.
mgr-sync-col-job = Trabajo
mgr-sync-col-direction = Origen → destino
mgr-sync-col-trigger = Activador
mgr-sync-col-last-run = Última ejecución
mgr-sync-col-progress = Progreso
mgr-sync-written = { $count } escritos
mgr-trigger-manual = Manual
mgr-trigger-interval = Intervalo
mgr-trigger-continuous = Continuo
mgr-trigger-subscription = Al recibir notificación
mgr-run-queued = En cola
mgr-run-running = En ejecución
mgr-run-succeeded = Correcto
mgr-run-failed = Error
mgr-run-cancelled = Cancelado

mgr-audit-latest = Últimos { $count } eventos
mgr-audit-search = Buscar AuditEvents
mgr-audit-empty = Aún no hay eventos de auditoría
mgr-audit-empty-text = Las lecturas y escrituras en este endpoint se registran aquí cuando la auditoría está habilitada.
mgr-audit-unavailable = No se pudieron leer los eventos de auditoría.
mgr-audit-col-time = Hora
mgr-audit-col-event = Evento
mgr-audit-col-entity = Recurso
mgr-audit-col-agent = Quién
mgr-audit-col-outcome = Resultado
mgr-load-more = Cargar más

mgr-history-empty = No hay cambios de configuración registrados
mgr-history-empty-text = Aquí se conserva cada cambio en la configuración de este endpoint junto con quién lo realizó.

## New endpoint and duplicate

mgr-new-title = Nuevo endpoint
mgr-new-lede = Cree un servicio FHIR con su propia URL base, datos, seguridad y validación.
mgr-new-step-basics = Datos básicos
mgr-new-step-basics-desc = Asigne un nombre al endpoint y elija su dirección y versión de FHIR.
mgr-new-step-data = Datos
mgr-new-step-data-desc = Empiece vacío, adopte un tenant existente o copie otro endpoint.
mgr-new-step-security = Seguridad
mgr-new-step-security-desc = Quién puede llamar a este endpoint.
mgr-new-step-validation = Validación
mgr-new-step-validation-desc = Cómo se comprueban las escrituras y qué servidor de terminología se utiliza.
mgr-new-step-review = Revisión
mgr-new-step-review-desc = Compruebe lo que se va a crear antes de crearlo.
mgr-new-display-hint = Se muestra en la consola, p. ej., «Entorno de pruebas TW Core».
mgr-check-empty = Introduzca un nombre.
mgr-check-default = «default» está reservado para el endpoint predeterminado.
mgr-check-taken = Ya lo usa el endpoint { $endpoint }.
mgr-check-available = Disponible:
mgr-data-empty = Vacío
mgr-data-empty-desc = Un tenant de almacenamiento nuevo y vacío con el nombre del endpoint.
mgr-data-adopt = Adoptar un tenant existente
mgr-data-adopt-desc = Servir datos ya almacenados en un tenant que ningún endpoint utiliza.
mgr-data-adopt-tenant = Tenant que adoptar
mgr-data-adopt-none = Todos los tenants ya están vinculados a un endpoint.
mgr-data-duplicate = Copiar otro endpoint
mgr-data-duplicate-desc = Su configuración y, opcionalmente, sus datos y paquetes IG.
mgr-data-duplicate-from = Copiar de
mgr-data-duplicate-what = Datos que copiar
mgr-dup-data-none = Solo la configuración
mgr-dup-data-current = Recursos actuales
mgr-dup-data-history = Recursos actuales y su historial
mgr-dup-packages = Copiar paquetes IG
mgr-dup-auth = Copiar la configuración de autenticación
mgr-dup-auth-hint = Cambie después la audiencia para que los tokens no sean intercambiables.
mgr-dup-keep-in-sync = Mantener sincronizado con el origen
mgr-dup-keep-in-sync-hint = Crea un trabajo de sincronización continuo y unidireccional.
mgr-duplicate-unavailable = Para copiar endpoints se requiere el paquete de sincronización, que no está habilitado en este servidor. Cree un endpoint vacío en su lugar.
mgr-dup-target = Nuevo endpoint
mgr-dup-target-desc = La copia recibe su propio nombre, ruta y tenant de almacenamiento.
mgr-dup-data = Qué copiar
mgr-dup-data-desc = La copia de datos se ejecuta como un trabajo; la copia permanece en «aprovisionando» hasta que termina.
mgr-isolation-note = Los endpoints comparten una base de datos y se separan por tenant. Para datos que deban estar aislados (PHI frente a un entorno de pruebas público), utilice una implementación independiente.
mgr-own-auth-desc = Elija un modo y un proveedor de identidad para este endpoint.
mgr-own-validation-desc = Elija un modo de validación para este endpoint.
mgr-own-terminology-desc = Usar otro servidor de terminología.
mgr-new-igs-later = Los paquetes IG se instalan después de la creación, desde la página Validación del endpoint.
mgr-new-preview = Vista previa
mgr-new-preview-json = Definición del endpoint
mgr-new-preview-duplicate = Se copia la configuración del origen; la copia se crea cuando usted confirma.

## Errors

mgr-error-endpoint-title = Endpoint no encontrado
mgr-error-endpoint-text = No existe ningún endpoint con este nombre. Puede que se haya eliminado o cambiado de nombre.
mgr-error-forbidden-title = No permitido
mgr-error-forbidden-text = Su rol no permite esta acción. Consulte a un administrador.
mgr-error-unavailable-title = Almacén de configuración no disponible
mgr-error-unavailable-text = No se pudo leer ni escribir la configuración del endpoint. Inténtelo de nuevo en unos instantes.
mgr-error-details = Detalles técnicos

## About

mgr-about-version = Versión
mgr-about-default-fhir = Versión de FHIR predeterminada
mgr-about-endpoints = Endpoints
mgr-about-attribution = Atribución
mgr-about-attribution-text = MedWeave se basa en Helios FHIR Server de Helios Software (MIT). MedWeave está desarrollado por HealthyMind Tech; el aviso de copyright original de Helios y el texto de la licencia MIT se conservan en el archivo LICENSE.md incluido.
mgr-about-licenses = Componentes de código abierto
mgr-about-component = Componente
mgr-about-license = Licencia
mgr-updated-at = Última modificación: { $at }
mgr-nav-settings-auth = Inicio de sesión
mgr-nav-settings-users = Usuarios y roles
mgr-nav-account = Mi cuenta

## Persistent shell (in-place navigation, shell.js)
shell-nav-error = No se pudo cargar esta página.
shell-nav-retry = Reintentar
shell-nav-offline = No se pudo contactar con el servidor. Compruebe su conexión y vuelva a intentarlo.

## Verify panels (configure-then-verify): the panel chrome. Step messages
## (`verify-{code}`) live in verify.ftl.
verify-run = Verificar configuración
verify-run-terminology = Verificar servidor de terminología
verify-run-peer = Probar conexión
verify-running = Verificando… se contacta con el servidor y puede tardar unos segundos.
verify-intro-auth = Realiza una comprobación completa del servidor de autorización: dirección, reglas de salida, conexión, documento de descubrimiento, emisor, claves de firma, capacidades SMART y audiencia.
verify-intro-terminology = Comprueba el servidor de terminología: dirección, reglas de salida, conexión, CapabilityStatement, una búsqueda LOINC, una expansión de value set y tiempo de respuesta.
verify-intro-peer = Comprueba el otro servidor: dirección, reglas de salida, conexión, versión de FHIR, credenciales, recuentos de recursos y compatibilidad incremental.
verify-token-toggle = Probar también con un token
verify-token-label = Token de acceso (JWT)
verify-token-hint = Pegue un token emitido por el servidor de autorización. Se comprueba exactamente como lo haría este endpoint y nunca se almacena ni se registra.
verify-status-pass = Correcto
verify-status-warn = Advertencia
verify-status-fail = Error
verify-status-skipped = Omitido
verify-summary-fail = { $count ->
    [one] Se encontró 1 problema. Corríjalo y vuelva a verificar.
   *[other] Se encontraron { $count } problemas. Corrija el primero; los demás pueden ser consecuencia de él.
}
verify-summary-ok-endpoint-auth = Todas las comprobaciones son correctas: se aceptarán los tokens de este emisor.
verify-summary-ok-terminology = Todas las comprobaciones son correctas: este servidor de terminología responde según lo esperado.
verify-summary-ok-sync-source = Todas las comprobaciones son correctas: se puede leer el servidor de origen.
verify-summary-ok-sync-target = Todas las comprobaciones son correctas: se puede escribir en el servidor de destino.
verify-summary-warn-endpoint-auth = { $count ->
    [one] Correcto con 1 advertencia: se aceptarán los tokens, pero lea la advertencia.
   *[other] Correcto con { $count } advertencias: se aceptarán los tokens, pero lea las advertencias.
}
verify-summary-warn-terminology = { $count ->
    [one] Correcto con 1 advertencia.
   *[other] Correcto con { $count } advertencias.
}
verify-summary-warn-sync-source = { $count ->
    [one] Correcto con 1 advertencia.
   *[other] Correcto con { $count } advertencias.
}
verify-summary-warn-sync-target = { $count ->
    [one] Correcto con 1 advertencia.
   *[other] Correcto con { $count } advertencias.
}
verify-checked-at = Comprobado a las { $time }
verify-stale = la configuración ha cambiado desde esta comprobación: vuelva a verificar
verify-how-to-fix = Cómo corregirlo:
verify-contacted = Contactado
verify-go-to-field = Ir al campo
verify-use-value = Usar { $value }
verify-elapsed = { $ms } ms
verify-unavailable = La verificación no está disponible en este servidor.
verify-failed-to-run = No se pudo ejecutar la comprobación: { $reason }

## Security section (UX-11, UX-23)
mgr-effective-title = Mientras hereda, este endpoint utiliza la configuración del servidor:
mgr-effective-unset = no definido
mgr-effective-from-discovery = del documento de descubrimiento del emisor
mgr-effective-customise = Desactive «Heredar» para personalizarlos para este endpoint; mientras tanto, Verificar comprueba estos valores.
mgr-field-audience-recommended = Audiencia (recomendado)
mgr-field-audience-hint-recommended = El valor aud que debe incluir un token. Asigne uno propio a cada endpoint para que los demás rechacen un token emitido para uno de ellos.
mgr-field-jwks-hint-optional = Déjelo vacío para usar la que publica el emisor. Defínala solo si este servidor debe obtener las claves desde otra dirección (p. ej., interna).
mgr-sec-advanced = Avanzado

## Field errors in the request's language (UX-21)
mgr-err-required-auth = Obligatorio mientras se comprueban los tokens.
mgr-err-url = Introduzca una dirección absoluta http:// o https://.
mgr-err-url-credentials = Quite el nombre de usuario y la contraseña de la dirección.
mgr-err-scopes = Permita al menos un tipo de scope (patient, user o system).
mgr-err-display-name = Use entre 1 y 120 caracteres.
mgr-err-required = Obligatorio.
mgr-err-algorithm = { $alg } no es un algoritmo de firma compatible.
mgr-errors-fix-in-step = Corregir en el paso { $step }
mgr-errors-go = Ir al campo

## Endpoint status outcomes (UX-14)
mgr-flash-deleted = Se eliminó el endpoint { $endpoint }. Su URL responde ahora 404; sus datos FHIR almacenados se conservaron en el tenant { $tenant } (aparecen en Datos residuales hasta que los purgue).
mgr-flash-disabled = Se deshabilitó el endpoint { $endpoint }: su URL responde 503 hasta que lo vuelva a habilitar.
mgr-flash-enabled = Se habilitó el endpoint { $endpoint } y vuelve a atender solicitudes.
verify-block-title = Esta configuración no supera la verificación:
verify-block-consequence = Si se guarda así, se rechazarán todas las solicitudes que incluyan un token. Corrija la configuración o guarde de todos modos si sabe que el servidor de autorización aún no es accesible desde aquí.
verify-block-details = Mostrar todas las comprobaciones
verify-block-save-anyway = Guardar de todos modos
verify-block-create-anyway = Crear de todos modos
verify-block-anyway-hint = Se registra en el historial de configuración como cualquier cambio.
mgr-copy = Copiar
mgr-review-edit = Editar

# Console redesign: sidebar blocks and route tabs (REDESIGN.md §5)
mgr-nav-section-endpoint = Endpoint
mgr-nav-home = Resumen
mgr-nav-ep-home = Inicio
mgr-nav-group-data-tools = Herramientas de datos
mgr-nav-group-sql = SQL on FHIR
mgr-nav-group-conformance = Conformidad
mgr-nav-group-activity = Actividad
mgr-nav-group-settings = Configuración
mgr-nav-group-console = Configuración de la consola

# Endpoint delete dialog and leftover data (lifecycle.rs)
mgr-delete-title = Eliminar el endpoint { $endpoint }
mgr-delete-holds-title = Datos del tenant { $tenant }
mgr-delete-holds-unknown = Los recuentos de recursos no están disponibles en este servidor.
mgr-delete-holds-none = El tenant { $tenant } no contiene recursos.
mgr-delete-holds-total = { $count } recursos en { $types } tipos de recurso
mgr-delete-more-types = { $count } tipos más
mgr-delete-choice-legend = ¿Qué ocurre con los datos?
mgr-delete-choice-purge = Eliminar el endpoint y sus datos
mgr-delete-choice-purge-hint = Elimina de forma permanente los { $count } recursos del tenant { $tenant } (con su historial y su índice de búsqueda). No se puede deshacer.
mgr-delete-choice-purge-hint-empty = También elimina el tenant { $tenant } (vacío) y su registro.
mgr-delete-choice-purge-hint-unknown = Elimina de forma permanente todo lo almacenado en el tenant { $tenant }. No se puede deshacer.
mgr-delete-choice-keep = Eliminar el endpoint y conservar los datos
mgr-delete-choice-keep-hint = Los datos permanecen en el tenant { $tenant } para volver a vincularlos más adelante. Aparecen en Datos residuales en el resumen, donde pueden purgarse más tarde.
mgr-delete-purge-shared = No disponible: el tenant también lo usa el endpoint { $endpoints }. Sus datos solo pueden conservarse.
mgr-delete-purge-unsupported = No disponible: este servidor no puede purgar datos de tenants.
mgr-delete-choose = Elija qué ocurre con los datos.
mgr-delete-failed = No se pudo eliminar el endpoint: { $detail }
mgr-delete-conflict = Otra persona modificó este endpoint mientras tanto (ahora revisión { $revision }). Revise y vuelva a confirmar.
mgr-delete-submit = Eliminar endpoint
mgr-delete-busy = Eliminando…
mgr-flash-deleted-purged = Se eliminó el endpoint { $endpoint } junto con sus datos: { $count } recursos eliminados del tenant { $tenant }.
mgr-leftover-title = Datos residuales
mgr-leftover-lede = Endpoints eliminados cuyos datos se conservaron. Púrguelos cuando ya no sean necesarios o reutilice el nombre para volver a vincularlos.
mgr-leftover-row = El tenant { $tenant } aún contiene { $count } recursos del endpoint eliminado { $endpoint }.
mgr-leftover-purge = Purgar
mgr-leftover-busy = Purgando…
mgr-leftover-confirm = ¿Desea eliminar de forma permanente los { $count } recursos que quedan en el tenant { $tenant }? No se puede deshacer.
mgr-flash-leftover-purged = Datos residuales del tenant { $endpoint } purgados: { $count } recursos eliminados.
mgr-leftover-purge-failed = No se pudieron purgar los datos residuales del tenant { $tenant }. Puede que un endpoint vuelva a utilizarlo.
mgr-dup-leftover = El tenant { $tenant } aún contiene { $count } recursos del endpoint eliminado { $endpoint }. Purgue esos datos residuales y continúe, o elija otro nombre.
mgr-dup-unbound-data = El tenant { $tenant } ya contiene { $count } recursos que no pertenecen a ningún endpoint. Elija otro nombre.
mgr-dup-tenant-holds-short = El tenant { $tenant } aún contiene { $count } recursos.
mgr-dup-tenant-in-use = El tenant { $tenant } está en uso por el endpoint { $endpoint }. Elija otro nombre.
mgr-dup-purge-continue = Purgar datos residuales y continuar
mgr-dup-use-name = Usar { $name }
mgr-dup-other-name = O escriba otro nombre a continuación; el tenant del nuevo endpoint lleva su nombre.
mgr-delete-sync-jobs = { $count ->
    [one] Se eliminará 1 trabajo de sincronización que usa este endpoint: { $jobs }
   *[other] Se eliminarán { $count } trabajos de sincronización que usan este endpoint: { $jobs }
}
mgr-dup-title = Duplicar { $endpoint }

## Phase B admin pages (notices, endpoint home, settings)
mgr-warn-auth-off = La autenticación está desactivada: cualquiera que alcance esta URL puede leer y escribir.
mgr-warn-shared-audience-named = { $endpoint } usa el mismo emisor y la misma audiencia: un token emitido para uno se acepta en el otro.
mgr-fix-audience = Definir una audiencia propia
mgr-fix-auth = Activar la autenticación
mgr-fix-in-security = Abrir Seguridad
mgr-verify-auth-off = La autenticación está desactivada: no hay servidor de autorización, emisor ni clave que verificar.
mgr-audit-action-c = Crear
mgr-audit-action-r = Leer
mgr-audit-action-u = Actualizar
mgr-audit-action-d = Eliminar
mgr-audit-action-e = Ejecutar
mgr-audit-kind-rest = Operación REST
mgr-audit-kind-read = Lectura
mgr-audit-kind-vread = Lectura de versión
mgr-audit-kind-update = Actualización
mgr-audit-kind-patch = Parche
mgr-audit-kind-delete = Eliminación
mgr-audit-kind-create = Creación
mgr-audit-kind-search = Búsqueda
mgr-audit-kind-history = Historial
mgr-audit-kind-capabilities = Capacidades
mgr-audit-kind-transaction = Transacción
mgr-audit-kind-batch = Lote
mgr-audit-kind-operation = Operación
mgr-audit-kind-role-binding-set = Asignación de rol establecida
mgr-audit-kind-role-binding-removed = Asignación de rol eliminada
mgr-audit-kind-user-created = Usuario de consola creado
mgr-audit-kind-user-updated = Usuario de consola actualizado
mgr-audit-kind-user-deleted = Usuario de consola eliminado
mgr-audit-kind-user-password-reset = Contraseña del usuario de consola restablecida
mgr-audit-show-console = Mostrar tráfico de la consola
mgr-audit-hide-console = Ocultar tráfico de la consola
mgr-audit-failed-only = Solo fallidos
mgr-audit-all = Todos
mgr-home-chart = Recursos a lo largo del tiempo
mgr-home-sync-sub = trabajos que usan este endpoint
mgr-history-no-fields = No se registraron cambios de campos.
mgr-col-change = Cambio
mgr-card-sync = Sincronización: { $state }
mgr-dup-data-none-desc = Copia solo la configuración; la copia empieza vacía.
mgr-dup-data-current-desc = Copia cada recurso tal como está ahora (últimas versiones).
mgr-dup-data-history-desc = Copia cada recurso con todas sus versiones; es lo que más tarda.
mgr-dup-also = Copiar también
mgr-new-url-preview = URL del endpoint
mgr-role-none = Ninguno
mgr-role-viewer = Lector
mgr-role-editor = Editor
mgr-role-admin = Administrador
mgr-cs-mode-none = Sin inicio de sesión
mgr-cs-mode-none-desc = La consola está abierta; los visitantes reciben el rol anónimo.
mgr-cs-mode-oidc = OpenID Connect
mgr-cs-mode-oidc-desc = Inicio de sesión único con su proveedor de identidad; cada página requiere sesión.
mgr-cs-mode-local = Cuentas integradas
mgr-cs-mode-local-desc = Cuentas gestionadas aquí; cada página requiere sesión.
mgr-cs-role-claim = Claim de rol
mgr-cs-role-claim-hint = Ruta con puntos, p. ej. realm_access.roles o groups.
mgr-cs-admin-values = Valores de administrador
mgr-cs-editor-values = Valores de editor
mgr-cs-viewer-values = Valores de lector
mgr-cs-values-hint = Valores del claim separados por comas.
mgr-cs-anonymous-role = Rol de visitantes anónimos
mgr-cs-anonymous-role-hint = Solo con «Sin inicio de sesión».
mgr-cs-secret = Secreto del cliente
mgr-cs-secret-hint = Solo para clientes confidenciales.
mgr-cs-origins = Orígenes de escritura adicionales
mgr-cs-origins-hint = Orígenes separados por comas aceptados en escrituras además de este servidor.
mgr-cs-mode-desc = Quién puede abrir la consola y cómo inicia sesión.
mgr-cs-oidc-desc = El cliente que usa esta consola en su proveedor de identidad.
mgr-cs-local-desc = Reglas de contraseña, bloqueo y duración de sesiones.
mgr-cs-oidc-show = Mostrar el cliente OpenID Connect
mgr-cs-users-desc = Cuentas integradas. Edite el rol o el estado desde el menú de la fila.
mgr-cs-create-desc = Una cuenta nueva recibe una contraseña de un solo uso salvo que defina una.
mgr-cs-bindings-desc = Los roles por endpoint sustituyen al rol de la cuenta en ese endpoint.
mgr-cs-sessions-desc = Navegadores con sesión iniciada. Revoque uno para cerrar su sesión.
mgr-cs-filter-sessions = Filtrar sesiones
mgr-cs-filter-users = Filtrar cuentas
mgr-cs-edit = Editar
mgr-cs-status-active = Activa
mgr-cs-status-disabled = Desactivada
mgr-account-lede = Con qué cuenta ha iniciado sesión, su rol en cada endpoint y su contraseña.
mgr-dash-stored-sub = en el tenant de este endpoint

# Roles en dos ejes (fase 1).
mgr-role-user = Usuario
mgr-role-auditor = Auditor
mgr-role-system-admin = Administrador del sistema
mgr-auth-open-needs-system-admin = Abrir la API FHIR a llamadas anónimas (autenticación desactivada o protección de escritura) requiere el rol de administrador del sistema.
mgr-dup-tenant-in-use-hidden = El tenant { $tenant } está en uso por otro endpoint. Elija otro nombre.
mgr-admin-log-unavailable = Este servidor no conserva un registro de auditoría consultable (configure un destino de auditoría que almacene AuditEvents).
mgr-admin-log-empty = Aún no se han registrado eventos de administración.
mgr-admin-log-lede = Inicios de sesión y cuentas de la consola, asignaciones de roles, administración de endpoints y trabajos de sincronización. Separado de los datos de todos los endpoints; solo auditores y administradores del sistema.
mgr-nav-admin-log = Registro de administración
mgr-role-server-admin = administrador del servidor
mgr-auth-off-badge = API FHIR abierta
mgr-auth-off-warning = La autenticación FHIR está desactivada: cualquiera que alcance este servidor puede leer y escribir los datos de este endpoint. Los roles de la consola solo rigen la consola.
mgr-auth-reads-open-badge = Lecturas FHIR abiertas
mgr-auth-reads-open-warning = La autenticación FHIR está en protección de escritura: cualquiera que alcance este servidor puede leer los datos de este endpoint sin credenciales (escribir requiere un token). Los roles de la consola solo rigen la consola; configure la autenticación como completa para proteger las lecturas.
mgr-field-code = Código
mgr-field-code-hint = Código de grupo: fijado al crear, los grupos del proveedor de identidad lo referencian
mgr-field-code-new-hint = El código de grupo que referenciarán los grupos del proveedor de identidad. Minúsculas, dígitos y guiones. No se puede cambiar tras la creación; vacío usa el nombre.
mgr-hidden-endpoint = otro endpoint
mgr-access-title = Quién tiene acceso
mgr-access-lede = Cuentas asignadas a este endpoint y cuentas cuyo rol de sistema alcanza todos los endpoints.
mgr-access-manage = Gestionar asignaciones
mgr-access-error = No se pudo leer el almacén de cuentas; la lista puede estar incompleta.
mgr-access-empty = Nadie está asignado a este endpoint.
mgr-access-server-wide = todos los endpoints
