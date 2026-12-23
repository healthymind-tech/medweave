# Console sign-in, users and roles (package P3, crates/ui/src/{login,account,
# console_settings,console_users}.rs). en is the source; zh-Hant must define
# the same keys (checked by a test). Configuración regional: Español (es).

console-product = Consola del servidor FHIR
console-product-short = MedWeave
console-login-title = Iniciar sesión
console-login-lede-oidc = Inicie sesión con la cuenta de su organización.
console-login-lede-local = Inicie sesión con su cuenta de la consola.
console-login-lede-break-glass = Acceso de emergencia de administrador con la contraseña de emergencia del servidor (HFS_ADMIN_PASSWORD).
console-login-with-idp = Iniciar sesión con inicio de sesión único
console-login-break-glass = Inicio de sesión de administrador (emergencia)
console-login-back-to-idp = Volver al inicio de sesión único
console-login-signed-out = Ha cerrado la sesión.
console-login-no-oidc = El inicio de sesión único no está disponible: { $reason }
console-login-failed-title = Error al iniciar sesión
console-back = Volver
console-sign-out = Cerrar sesión
console-sign-out-idp = Cerrar sesión en el proveedor de identidad

console-forbidden-title = No permitido
console-forbidden-text = Esta página requiere el rol { $role }. Si necesita acceso, solicítelo a un administrador.
console-noaccess-title = Sin acceso a esta consola
console-noaccess-text = { $user } ha iniciado sesión, pero esta cuenta no tiene asignado ningún rol de la consola.
console-csrf-title = Solicitud rechazada
console-csrf-text = La solicitud no procede de esta página de la consola (o la página está desactualizada). Vuelva a cargar la página e inténtelo de nuevo.

console-mode-none = Ninguno — la consola está abierta (los visitantes reciben el rol anónimo)
console-mode-oidc = Inicio de sesión único OpenID Connect — todas las páginas requieren una sesión
console-mode-local = Cuentas integradas — todas las páginas requieren una sesión

console-settings-auth-title = Inicio de sesión en la consola
console-settings-auth-lede = Cómo inician sesión las personas en esta consola y qué pueden hacer.
console-settings-users-title = Usuarios y roles
console-settings-users-lede = Cuentas integradas, los servidores asignados a cada una y sesiones activas. Roles de sistema: usuario (solo los servidores asignados abajo), auditor (solo lectura en todos los servidores), administrador del sistema (todo, incluidos usuarios y ajustes del servidor). Roles de servidor: lector (consultar), editor (+ escribir datos), administrador (+ ajustes de ese servidor).
console-settings-not-persistent = Este servidor no tiene base de datos PostgreSQL: la configuración, las cuentas y las sesiones se mantienen en memoria hasta el reinicio.
console-settings-no-break-glass = No hay administrador de emergencia: HFS_ADMIN_PASSWORD no está definida o el acceso de emergencia está desactivado. En ese caso, una configuración dañada solo puede repararse mediante el entorno.
console-settings-mode = Modo de inicio de sesión
console-settings-pinned = definido por
console-settings-anonymous-role = Rol de los visitantes anónimos (modo ninguno)
console-settings-break-glass = Permitir el inicio de sesión del administrador HFS_ADMIN_PASSWORD (emergencia)
console-settings-oidc = Cliente OpenID Connect
console-settings-oidc-issuer = URL del emisor
console-settings-oidc-client-id = ID de cliente
console-settings-oidc-scopes = Scopes
console-settings-oidc-role-claim = Claim de rol (ruta con puntos, p. ej., realm_access.roles o groups)
console-settings-oidc-admin-values = Valores de claim que otorgan admin (separados por comas)
console-settings-oidc-editor-values = Valores de claim que otorgan editor
console-settings-oidc-viewer-values = Valores de claim que otorgan viewer
console-settings-oidc-secret = Secreto de cliente (clientes confidenciales)
console-settings-secret-set = definido
console-settings-secret-unset = no definido
console-settings-secret-no-keyring = Para almacenar un secreto se requiere HFS_SECRET_KEYS.
console-settings-secret-clear = Quitar el secreto de cliente almacenado
console-settings-oidc-default-role = Rol cuando ningún valor de claim coincide
console-settings-local = Cuentas y sesiones
console-settings-min-length = Longitud mínima de la contraseña
console-settings-lockout-failures = Intentos fallidos antes del bloqueo
console-settings-lockout-minutes = Bloqueo y ventana de intentos fallidos (minutos)
console-settings-session-idle = Duración de sesión inactiva (minutos)
console-settings-session-absolute = Duración máxima de la sesión (horas)
console-settings-allowed-origins = Orígenes adicionales aceptados en escrituras (separados por comas)
console-settings-saved = Configuración guardada.
console-settings-test-title = Probar inicio de sesión
console-settings-test-lede = Antes de cambiar a OpenID Connect, guarde el cliente y realice un inicio de sesión de prueba con él.
console-settings-test-passed = Un inicio de sesión de prueba con el cliente OpenID Connect guardado fue correcto. Puede cambiar el modo.
console-settings-test-button = Probar inicio de sesión
console-settings-test-ok = Inicio de sesión de prueba correcto para { $user } (rol: { $role }).
console-settings-test-no-role = El inicio de sesión de prueba funcionó para { $user }, pero no se asigna ningún rol a esa cuenta.
console-save = Guardar

console-users-one-time = Contraseña de un solo uso (se muestra una vez; el usuario debe cambiarla en el primer inicio de sesión):
console-users-not-local = Las cuentas integradas solo pueden iniciar sesión cuando el modo es «Cuentas integradas».
console-users-list = Cuentas
console-users-name = Nombre
console-users-role = Rol
console-users-status = Estado
console-users-last-login = Último inicio de sesión
console-users-disabled = deshabilitada
console-users-reset = Restablecer contraseña
console-users-delete = Eliminar
console-users-delete-confirm = ¿Desea eliminar esta cuenta?
console-users-create = Crear cuenta
console-users-email = Correo electrónico
console-users-initial-password = Contraseña inicial (vacío = generar una)
console-users-initial-password-hint = Al menos { $min } caracteres; no debe ser una contraseña común ni contener el nombre de usuario.
console-users-created = Cuenta creada.
console-users-updated = Cuenta actualizada.
console-users-deleted = Cuenta eliminada.
console-users-reset-done = Contraseña restablecida.
console-bindings-title = Asignaciones de servidores
console-bindings-lede = Asigne un usuario a un servidor con un rol de servidor. Un usuario solo ve los servidores asignados aquí; un auditor lee todos los servidores y una asignación puede elevar eso en un servidor. Un administrador de servidor gestiona solo ese servidor: nunca usuarios, ajustes del servidor ni crear o eliminar servidores.
console-users-empty = Aún no hay cuentas integradas. Cree la primera a continuación.
console-bindings-empty = Sin asignaciones: las cuentas con el rol de sistema usuario no ven ningún servidor.
console-bindings-subject = Sujeto
console-bindings-endpoint = Endpoint
console-bindings-add = Añadir vinculación
console-bindings-saved = Vinculación guardada.
console-sessions-title = Sesiones activas
console-sessions-via = Inició sesión con
console-sessions-client = Cliente
console-sessions-last-seen = Última actividad
console-sessions-current = esta sesión
console-sessions-revoke = Finalizar sesión
console-via-anonymous = visitante anónimo
console-via-local = cuenta integrada
console-via-oidc = inicio de sesión único OpenID Connect
console-via-break-glass = administrador de emergencia (HFS_ADMIN_PASSWORD)
console-sessions-revoked = Sesión finalizada.

console-account-title = Cuenta
console-account-must-change = Elija una nueva contraseña antes de continuar.
console-account-password = Cambiar contraseña
console-account-current = Contraseña actual
console-account-new = Nueva contraseña
console-account-confirm = Repita la nueva contraseña
console-account-change = Cambiar contraseña
console-account-changed = Contraseña cambiada.
console-account-mismatch = Las contraseñas nuevas no coinciden.

console-password-too-short = La contraseña debe tener al menos { $min } caracteres.
console-password-too-long = La contraseña es demasiado larga.
console-password-username = La contraseña no debe contener el nombre de usuario.
console-password-repetitive = La contraseña no debe consistir en un único carácter repetido.
console-password-common = Esta contraseña figura en la lista de contraseñas comunes.
console-error-conflict = Otra persona ha modificado esto mientras tanto. Vuelva a cargar e inténtelo de nuevo.
console-error-unavailable = El almacén de la consola no está disponible: { $detail }

# Standalone pages (sign-in, break-glass, forced password change, access and
# sign-in messages, sign-out): crates/ui/templates/layouts/auth.html, the HTS
# console's sign-in, and the shared pieces in crates/ui-chrome (auth-*.html).
auth-hts-lede = Inicie sesión con la cuenta de administrador del servidor de terminología.
auth-password-show = Mostrar contraseña
auth-password-hide = Ocultar contraseña
auth-caps-lock = Bloq Mayús está activado.
auth-required-username = Introduzca su nombre de usuario.
auth-required-password = Introduzca su contraseña.
auth-signing-in = Iniciando sesión…
auth-signing-out = Cerrando sesión…
auth-saving = Guardando…
auth-or = o
auth-idp-via = a través de { $host }
auth-session-expired = Su sesión ha finalizado. Inicie sesión de nuevo para continuar.
auth-back-to-console = Volver a la consola
auth-signed-in-as = Ha iniciado sesión como { $user } (rol: { $role }).
auth-signout-title = ¿Cerrar sesión?
auth-signout-text = Ha iniciado sesión como { $user }. Al cerrar sesión finalizará su sesión en esta consola.
auth-cancel = Cancelar
auth-noaccess-hint = Solicite a un administrador que asigne un rol a su cuenta y, a continuación, vuelva a iniciar sesión.
auth-use-other-account = Iniciar sesión con otra cuenta
auth-login-failed-text = No se pudo completar el inicio de sesión. Inténtelo de nuevo; si el problema persiste, póngase en contacto con su administrador.
auth-try-again = Reintentar
auth-sso-unavailable = El inicio de sesión único no está disponible en este momento. Inténtelo más tarde o utilice el inicio de sesión de administrador que aparece a continuación.
auth-technical-details = Detalles técnicos
auth-current-wrong = La contraseña actual es incorrecta.
auth-password-same = Elija una contraseña distinta de la actual.
auth-pw-title = Elija una nueva contraseña
auth-pw-lede = Bienvenido/a, { $user }. Su cuenta se configuró con una contraseña de un solo uso: elija la suya propia antes de continuar.
auth-pw-policy = Requisitos de la contraseña
auth-pw-rule-length = Al menos { $min } caracteres
auth-pw-rule-user = No contiene su nombre de usuario
auth-pw-rule-match = Ambas contraseñas nuevas coinciden
auth-pw-rule-common = No es una contraseña de uso común (se comprueba al guardar)
auth-pw-submit = Guardar contraseña y continuar
auth-pw-later = Cerrar sesión y hacerlo más tarde
auth-account-identity = Sesión iniciada como
console-settings-register-title = Registre estas direcciones en el cliente del proveedor de identidad:
console-settings-redirect-uri = URI de redirección
console-settings-post-logout-uri = URI de redirección tras cerrar sesión
console-settings-pinned-explain = Definido por la variable de entorno { $var }. Cámbiela en el despliegue (docker-compose / .env) y reinicie el servidor.

# Phase B step 5 (IdP admin + auth pages)
auth-continue-to = Inicie sesión para continuar a { $page }.
console-forbidden-direct = No tiene acceso a esa página.

# Roles en dos ejes (fase 1): rol de sistema y asignaciones por servidor.
console-notfound-title = No encontrado
console-notfound-text = No existe esa página o servidor, o no está disponible para su cuenta.
console-users-system-role = Rol de sistema
console-users-system-role-hint = Usuario: solo los servidores que asigne. Auditor: solo lectura en todos los servidores. Administrador del sistema: todo.
console-users-access = Servidores
console-users-access-all = Todos los servidores (administrar)
console-users-access-read-all = Todos los servidores (solo lectura)
console-users-access-none = Ningún servidor
console-bindings-terminology = Sección de terminología
console-bindings-subject-hint = local:usuario para cuentas integradas; oidc:emisor|sujeto para usuarios del proveedor de identidad; pending:id para usuarios preaprovisionados.

# OIDC user directory (phase 2): pre-provisioning and sources.
console-users-read-only = Puede leer esta página; solo un administrador del sistema puede cambiar usuarios y asignaciones.
console-users-source = Origen
console-users-source-local = Integrada
console-users-source-oidc = Proveedor de identidad
console-users-status-pending = Pendiente
console-users-status-expired = Caducado
console-users-expires = Vinculable hasta { $date }
console-users-assign = Asignar servidores
console-oidc-role-idp = Del proveedor de identidad
console-oidc-create = Preaprovisionar un usuario del proveedor de identidad
console-oidc-create-desc = Conceda un rol de sistema y asignaciones de servidor antes de que la persona inicie sesión. Su primer inicio de sesión vincula esta entrada cuando el proveedor de identidad confirma la misma dirección de correo como verificada.
console-oidc-not-oidc = Los usuarios pendientes solo se vinculan cuando el modo de inicio de sesión es OpenID Connect.
console-oidc-email-hint = La dirección de correo de su cuenta en el proveedor de identidad; debe estar verificada allí.
console-oidc-days = Válido durante (días)
console-oidc-days-hint = Una entrada con la que nadie haya iniciado sesión para entonces ya no se puede vincular.
console-oidc-created = Usuario pendiente creado. Asígnele servidores abajo.
console-oidc-delete-confirm = ¿Eliminar este usuario, sus asignaciones de servidor y sus sesiones?
console-oidc-duplicate = Un usuario de la consola ya tiene esta dirección de correo.
