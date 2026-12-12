// LatticeLog console, administration: protection sections (backup and recovery, security, access). Loaded after
// admin.js and built on its components (ui.*, adminApi, act). Secrets returned by the server are passed straight to
// ui.secret and never kept.
"use strict";

I18N.add({
  "Each frame of a segment and each block index is sealed with its namespace's data key (XChaCha20-Poly1305).": "Cada frame de un segmento y cada índice de bloques se sella con la clave de datos de su namespace (XChaCha20-Poly1305).",
  "Segments and indexes are stored unencrypted.": "Los segmentos y los índices se guardan sin cifrar.",
  "Encrypt live data": "Cifrar los datos vivos",
  "Start the server with --encrypt-data and a key provider, then migrate existing segments with latticelog-server admin keys migrate.": "Inicia el servidor con --encrypt-data y un proveedor de claves, y migra los segmentos existentes con latticelog-server admin keys migrate.",
  "* reaches every namespace, including ones created later, and with admin it can manage the whole server. Prefer listing namespaces.": "* alcanza todos los namespaces, también los que se creen después, y con admin puede gestionar todo el servidor. Mejor enumera los namespaces.",
  "0 to 3650. The purge-trash job removes namespaces older than this.": "De 0 a 3650. El job de vaciado de la papelera elimina los namespaces más antiguos que esto.",
  "1 to 8. More runs jobs sooner but competes with ingestion for disk.": "De 1 a 8. Más ejecuta los jobs antes, pero compite con la ingesta por el disco.",
  "1 year": "1 año",
  "24 hours": "24 horas",
  "90 days": "90 días",
  "A cron expression has five fields": "Una expresión cron tiene cinco campos",
  "A disk or machine loss also loses the backups": "Si se pierde el disco o la máquina, también se pierden los backups",
  "A duration: 12h, 30d, 2w. Empty: no age limit.": "Una duración: 12h, 30d, 2w. Vacío: sin límite de antigüedad.",
  "A leaked secret keeps working until someone revokes it. Prefer an expiry and rotate before it.": "Un secreto filtrado sigue funcionando hasta que alguien lo revoque. Mejor pon una caducidad y rótalo antes.",
  "A local check reads every file back, compares sizes and SHA-256 with the manifest and reads every segment; with the encryption key loaded it also decrypts them. Nothing is changed.": "Una comprobación local relee cada archivo, compara tamaños y SHA-256 con el manifiesto y lee cada segmento; con la clave de cifrado cargada también los descifra. No se cambia nada.",
  "A misconfigured producer otherwise creates namespaces by mistake.": "Si no, un productor mal configurado crea namespaces por error.",
  "A new token with a new secret and the same scopes, namespaces, producers, rate and expiry is created.": "Se crea un token nuevo con un secreto nuevo y los mismos scopes, namespaces, productores, límite y caducidad.",
  "A probe object was written, read back and deleted {when}.": "Se escribió, releyó y borró un objeto de prueba {when}.",
  "A remote copy is configured": "Hay una copia remota configurada",
  "A restore drill proves that the newest backup can be restored and measures how long it takes.": "Un simulacro de restauración demuestra que el backup más reciente se puede restaurar y mide cuánto tarda.",
  "A restore drill restores the newest backup into a scratch directory, compares it with its manifest and removes it, measuring the restore time. It is available only as this scheduled job; you can run it at once from the job list.": "Un simulacro de restauración restaura el backup más reciente en un directorio temporal, lo compara con su manifiesto y lo elimina, midiendo el tiempo de restauración. Solo está disponible como este job programado; puedes ejecutarlo al momento desde la lista de jobs.",
  "A restore never overwrites": "Una restauración nunca sobrescribe",
  "A token never reaches further than yours.": "Un token nunca llega más lejos que el tuyo.",
  "A whole number from {lo} to {hi}": "Un número entero de {lo} a {hi}",
  "A whole number of at least {lo}": "Un número entero de al menos {lo}",
  "Accepted": "Aceptados",
  "Add": "Añadir",
  "Add a namespace": "Añadir un namespace",
  "Add a producer": "Añadir un productor",
  "Add at least one namespace.": "Añade al menos un namespace.",
  "Administers and reads the chosen namespaces": "Administra y lee los namespaces elegidos",
  "Administrator tokens expire": "Los tokens de administrador caducan",
  "After saving": "Después de guardar",
  "Always on": "Siempre activa",
  "Anonymous access to /metrics": "Acceso anónimo a /metrics",
  "Anonymous metrics (/metrics)": "Métricas anónimas (/metrics)",
  "Any token with ingest on * creates a namespace by sending to it": "Cualquier token con ingest sobre * crea un namespace al enviarle registros",
  "Applied at once, no restart": "Se aplican al momento, sin reiniciar",
  "Applied by the retention job to namespaces without their own policy. Both empty: keep everything.": "La aplica el job de retención a los namespaces sin política propia. Ambos vacíos: se conserva todo.",
  "Archive segments before removing them": "Archivar los segmentos antes de eliminarlos",
  "At least 1m: 15m, 6h, 1d, 1w": "Al menos 1m: 15m, 6h, 1d, 1w",
  "At most 128 characters": "Como máximo 128 caracteres",
  "At most 200 characters": "Como máximo 200 caracteres",
  "Attention": "Atención",
  "Audit entries do not match their checksum": "Hay entradas de auditoría que no coinciden con su checksum",
  "Audit events were dropped": "Se descartaron eventos de auditoría",
  "Back up {ns}": "Hacer backup de {ns}",
  "Backup and recovery": "Backup y recuperación",
  "Backup directory": "Directorio de backups",
  "Backup taken, upload failed": "Backup hecho, la subida falló",
  "Backups and archives are written unencrypted": "Los backups y archivos se escriben sin cifrar",
  "Backups are not configured": "Los backups no están configurados",
  "Backups are taken only when someone presses Back up now.": "Solo se hacen backups cuando alguien pulsa Hacer backup ahora.",
  "Backups of {ns}": "Backups de {ns}",
  "Backups stay on this machine only. To copy every verified backup to S3-compatible storage, start the server with:": "Los backups se quedan solo en esta máquina. Para copiar cada backup verificado a un almacenamiento compatible con S3, inicia el servidor con:",
  "Backups to keep": "Backups que conservar",
  "Backups to keep must be a whole number of at least 1": "Los backups que conservar deben ser un número entero de al menos 1",
  "Backups without encryption": "Backups sin cifrar",
  "Backups, backup checks and restore drills run as jobs": "Los backups, sus comprobaciones y los simulacros de restauración se ejecutan como jobs",
  "Both secrets work for a while, so clients can be moved without downtime.": "Los dos secretos funcionan durante un tiempo, así que puedes cambiar los clientes sin cortes.",
  "Change it in the tokens file and restart": "Cámbialo en el archivo de tokens y reinicia",
  "Check connection": "Comprobar la conexión",
  "Check it afterwards: open the new namespace and compare its record count with the backup.": "Compruébalo después: abre el namespace nuevo y compara su número de registros con el del backup.",
  "Check the remote copy": "Comprobar la copia remota",
  "Check {n} more namespace": "Comprobar {n} namespace más",
  "Check {n} more namespaces": "Comprobar {n} namespaces más",
  "Checked {n} of {total} namespaces": "Comprobados {n} de {total} namespaces",
  "Checked {when}": "Comprobado {when}",
  "Choose at least one scope and one namespace.": "Elige al menos un scope y un namespace.",
  "Choose at least one scope.": "Elige al menos un scope.",
  "Choose the scopes yourself": "Elige tú los scopes",
  "Compare this count with the backup to confirm the restore.": "Compara esta cifra con la del backup para confirmar la restauración.",
  "Configure backups": "Configura los backups",
  "Consider accepting records only for namespaces created here": "Plantéate aceptar registros solo para namespaces creados aquí",
  "Control": "Control",
  "Controls": "Controles",
  "Copy off this machine": "Copia fuera de esta máquina",
  "Copy the backup id": "Copiar el id del backup",
  "Copy to check": "Copia que comprobar",
  "Create a key with latticelog-server keygen and start with --encryption-key-file.": "Crea una clave con latticelog-server keygen e inicia con --encryption-key-file.",
  "Create a replacement with an expiry, move its clients, then revoke the old token.": "Crea un sustituto con caducidad, pasa sus clientes a él y luego revoca el token antiguo.",
  "Create a replacement…": "Crear un sustituto…",
  "Create a token": "Crear un token",
  "Create one with Create token.": "Crea uno con Crear token.",
  "Create token": "Crear token",
  "Credentials come from the environment (AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY) and are never shown here.": "Las credenciales vienen del entorno (AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY) y nunca se muestran aquí.",
  "Custom": "Personalizado",
  "Data directory": "Directorio de datos",
  "Default retention": "Retención por defecto",
  "Defined in the tokens file": "Definido en el archivo de tokens",
  "Download every object and compare its SHA-256 (slower; otherwise only presence and size are checked)": "Descargar cada objeto y comparar su SHA-256 (más lento; si no, solo se comprueban presencia y tamaño)",
  "Download every remote object and compare its SHA-256": "Descargar cada objeto remoto y comparar su SHA-256",
  "Downloaded first; every SHA-256 is checked before anything is copied": "Se descarga primero; se comprueba cada SHA-256 antes de copiar nada",
  "Dropped events: {n}": "Eventos descartados: {n}",
  "Each backup copies every segment, is verified by reading it back, and is complete on its own.": "Cada backup copia todos los segmentos, se verifica releyéndolo y está completo por sí solo.",
  "Each backup is uploaded after it is verified; a failed upload is retried by the next backup of that namespace.": "Cada backup se sube después de verificarlo; una subida fallida la reintenta el siguiente backup de ese namespace.",
  "Each check lists the backups of one namespace (and its remote copy), so they are checked {n} at a time.": "Cada comprobación lista los backups de un namespace (y de su copia remota), así que se comprueban de {n} en {n}.",
  "Each entry carries a checksum; entries that no longer match it are reported as tampered.": "Cada entrada lleva un checksum; las que ya no coinciden se marcan como manipuladas.",
  "Effective access": "Acceso efectivo",
  "Empty keeps every backup. Nothing is pruned under legal hold.": "Vacío conserva todos los backups. Con retención legal no se elimina ninguno.",
  "Empty or 0: no limit. A rate-limited token can only grant a lower, non-zero rate.": "Vacío o 0: sin límite. Un token con límite solo puede conceder un límite menor y distinto de cero.",
  "Empty: any producer name. Listed: records must carry one of these producer names.": "Vacío: cualquier nombre de productor. Con lista: los registros deben llevar uno de esos nombres.",
  "Empty: no size limit.": "Vacío: sin límite de tamaño.",
  "Encrypt backups and archives": "Cifra los backups y archivos",
  "Encrypted with key {id}": "Cifrado con la clave {id}",
  "Encryption": "Cifrado",
  "Encryption in transit (TLS)": "Cifrado en tránsito (TLS)",
  "Encryption key file": "Archivo de clave de cifrado",
  "Every client using this token is refused at once.": "Todos los clientes que usan este token se rechazan al momento.",
  "Every managed administrator token has an expiry": "Todos los tokens de administrador gestionados tienen caducidad",
  "Every namespace": "Todos los namespaces",
  "Every namespace checked has a recent backup; backups and restore drills are scheduled.": "Cada namespace comprobado tiene un backup reciente; los backups y los simulacros de restauración están programados.",
  "Every namespace you administer": "Todos los namespaces que administras",
  "Every request needs a bearer token; managed tokens are stored only as SHA-256 hashes": "Cada petición necesita un token bearer; los tokens gestionados se guardan solo como hash SHA-256",
  "Failed: {n} issue": "Falló: {n} problema",
  "Failed: {n} issues": "Falló: {n} problemas",
  "Five numeric fields in UTC: minute hour day month weekday": "Cinco campos numéricos en UTC: minuto hora día mes día-de-la-semana",
  "Fix the rate.": "Corrige el límite.",
  "For a secret that leaked, or when every client can be updated at once.": "Para un secreto filtrado, o cuando puedes actualizar todos los clientes a la vez.",
  "From namespace": "Del namespace",
  "Give a duration of at least 1m, such as 6h or 1d": "Indica una duración de al menos 1m, como 6h o 1d",
  "Give a duration such as 12h, 30d or 2w": "Indica una duración como 12h, 30d o 2w",
  "Give the name of the namespace to create": "Indica el nombre del namespace que se va a crear",
  "Give the new token an expiry, move the clients of {id} to it, then revoke {id}.": "Pon una caducidad al token nuevo, pasa a él los clientes de {id} y luego revoca {id}.",
  "Grace period": "Periodo de gracia",
  "HTTPS with the certificate given at startup (TLS 1.2 or newer)": "HTTPS con el certificado indicado al iniciar (TLS 1.2 o posterior)",
  "Immediately (the old token stops now)": "Inmediatamente (el token antiguo deja de funcionar ya)",
  "Ingest for one service": "Ingesta para un servicio",
  "It expires on {when}.": "Caduca el {when}.",
  "It must be one of the namespaces your token administers, and not exist yet": "Debe ser uno de los namespaces que administra tu token y no existir todavía",
  "It never expires.": "No caduca nunca.",
  "Its own expiry comes first, so it ends then.": "Su propia caducidad llega antes, así que termina entonces.",
  "Its target is shown only to administrators of every namespace. Each backup is uploaded after it is verified.": "Su destino solo lo ven los administradores de todos los namespaces. Cada backup se sube después de verificarlo.",
  "Keep a copy off this machine": "Guarda una copia fuera de esta máquina",
  "Last backup": "Último backup",
  "Last check": "Última comprobación",
  "Last use is tracked in memory since {when}": "El último uso se registra en memoria desde {when}",
  "Last used": "Último uso",
  "Listen address": "Dirección de escucha",
  "Local": "Local",
  "Lowercase letters, digits, dot, dash and underscore; up to three parts separated by /": "Minúsculas, dígitos, punto, guion y guion bajo; hasta tres partes separadas por /",
  "Managed tokens are stored as SHA-256 hashes; the secret is shown only when it is issued or rotated.": "Los tokens gestionados se guardan como hash SHA-256; el secreto solo se muestra al emitirlo o rotarlo.",
  "Manifest authenticated with key {id}": "Manifiesto autenticado con la clave {id}",
  "Mismatching entries in the newest file read: {n}": "Entradas que no coinciden en el archivo más reciente leído: {n}",
  "Namespace administrator": "Administrador de namespaces",
  "Namespaces appear here once they exist.": "Los namespaces aparecen aquí en cuanto existen.",
  "Need attention": "Requieren atención",
  "Never": "Nunca",
  "Newest size": "Tamaño del más reciente",
  "Next": "Siguiente",
  "Next runs (UTC): {list}": "Próximas ejecuciones (UTC): {list}",
  "No backup": "Sin backup",
  "No backup is scheduled": "No hay ningún backup programado",
  "No backups are configured either": "Tampoco hay backups configurados",
  "No backups of this namespace yet": "Todavía no hay backups de este namespace",
  "No manifest (made before 0.4)": "Sin manifiesto (hecho antes de la 0.4)",
  "No protection jobs": "No hay jobs de protección",
  "No remote copy": "Sin copia remota",
  "No restore drill is scheduled": "No hay ningún simulacro de restauración programado",
  "No token expires within 7 days and every administrator token expires.": "Ningún token caduca en 7 días y todos los tokens de administrador caducan.",
  "No tokens you can see": "No hay tokens que puedas ver",
  "None since the server started": "Ninguna desde que arrancó el servidor",
  "Not a valid namespace name": "No es un nombre de namespace válido",
  "Not checked": "Sin comprobar",
  "Not checked here": "No comprobado aquí",
  "Not editable here: change the command line or environment and restart": "No se puede editar aquí: cambia la línea de comandos o el entorno y reinicia",
  "Not encrypted backups": "Backups sin cifrar",
  "Not later than your own token ({when})": "No más tarde que tu propio token ({when})",
  "Not on the remote copy": "No está en la copia remota",
  "Not uploaded": "Sin subir",
  "Nothing existing is overwritten.": "No se sobrescribe nada existente.",
  "Nothing pruned: the namespace is under legal hold": "No se eliminó nada: el namespace está bajo retención legal",
  "Now": "Ahora",
  "Old backups kept": "Backups antiguos conservados",
  "Older backups removed": "Backups antiguos eliminados",
  "Older than 48 h": "Más de 48 h",
  "On remote": "En remoto",
  "On: producers can only send to namespaces an administrator created. Off: sending to a new name creates it.": "Activado: los productores solo pueden enviar a namespaces creados por un administrador. Desactivado: enviar a un nombre nuevo lo crea.",
  "Only an administrator of every namespace can change server settings.": "Solo un administrador de todos los namespaces puede cambiar los ajustes del servidor.",
  "Only an administrator of every namespace can grant *": "Solo un administrador de todos los namespaces puede conceder *",
  "Only namespaces created by an administrator": "Solo namespaces creados por un administrador",
  "Open Access": "Abrir Acceso",
  "Open the audit log": "Abrir el registro de auditoría",
  "Open the schedule": "Abrir la programación",
  "Open the settings": "Abrir los ajustes",
  "Plain HTTP on a listener other clients can reach: tokens and records cross the network readable": "HTTP sin cifrar en un listener accesible para otros clientes: los tokens y registros viajan legibles por la red",
  "Plain HTTP on a remote listener": "HTTP sin cifrar en un listener remoto",
  "Plain HTTP, accepted only because the listener is on this machine (loopback)": "HTTP sin cifrar, aceptado solo porque el listener está en esta máquina (loopback)",
  "Press Back up now, or schedule backups.": "Pulsa Hacer backup ahora o programa los backups.",
  "Previous token": "Token anterior",
  "Profile": "Perfil",
  "Protection by namespace": "Protección por namespace",
  "Protection controls": "Controles de protección",
  "Raises an alert; nothing is deleted for it. Empty: no alert.": "Genera una alerta; no se borra nada por ello. Vacío: sin alerta.",
  "Rate": "Límite",
  "Read back and verified": "Releído y verificado",
  "Read-only": "Solo lectura",
  "Records for unknown namespaces are refused": "Se rechazan los registros para namespaces desconocidos",
  "Refused": "Rechazado",
  "Remote": "Remota",
  "Remote backup target": "Destino de los backups remotos",
  "Remote copy present: {n} files with their sizes": "Copia remota presente: {n} archivos con sus tamaños",
  "Remove sealed segments older than": "Eliminar segmentos sellados más antiguos que",
  "Remove the oldest sealed segments above (MB)": "Eliminar los segmentos sellados más antiguos por encima de (MB)",
  "Remove {value}": "Quitar {value}",
  "Replace them with tokens that expire": "Sustitúyelos por tokens que caduquen",
  "Replace {id}": "Sustituir {id}",
  "Replicated acknowledgement timeout": "Tiempo de espera de la confirmación replicada",
  "Restore steps": "Pasos de la restauración",
  "Reused from the previous backup": "Reutilizado del backup anterior",
  "Review": "Revisión",
  "Review changes…": "Revisar los cambios…",
  "Revoked": "Revocado",
  "Revoke…": "Revocar…",
  "Rotate {id}": "Rotar {id}",
  "Rotated from": "Rotado desde",
  "Rotate…": "Rotar…",
  "Rotation keeps the expiry: create a replacement and move its clients.": "Rotar conserva la caducidad: crea un sustituto y pasa sus clientes a él.",
  "S3-compatible storage": "Almacenamiento compatible con S3",
  "Same access as {id}": "El mismo acceso que {id}",
  "Save server settings": "Guardar los ajustes del servidor",
  "Schedule a drill": "Programar un simulacro",
  "Schedule a protection job": "Programar un job de protección",
  "Schedule backups": "Programar backups",
  "Schedule backups, backup checks and restore drills here.": "Programa aquí backups, comprobaciones de backups y simulacros de restauración.",
  "Scheduled protection": "Protección programada",
  "Schedule…": "Programar…",
  "Scope": "Scope",
  "Searches and reads records": "Busca y lee registros",
  "Segments already in the previous backup are shared, not copied again.": "Los segmentos que ya están en el backup anterior se comparten, no se vuelven a copiar.",
  "Sends records to one namespace; nothing else": "Envía registros a un namespace; nada más",
  "Serve over HTTPS": "Sirve por HTTPS",
  "Set only at startup": "Solo se fijan al iniciar",
  "Setting": "Ajuste",
  "Shared with the previous backup, not copied again": "Compartido con el backup anterior, no se vuelve a copiar",
  "Shorten the description.": "Acorta la descripción.",
  "Shown only now": "Solo se muestra ahora",
  "Someone or something changed the audit files. Keep a copy and investigate.": "Alguien o algo cambió los archivos de auditoría. Guarda una copia e investiga.",
  "Start the server with --cert and remove --allow-insecure-http.": "Inicia el servidor con --cert y quita --allow-insecure-http.",
  "Start the server with --remote-backup to upload every verified backup.": "Inicia el servidor con --remote-backup para subir cada backup verificado.",
  "Startup options": "Opciones de inicio",
  "Startup options change only with a restart.": "Las opciones de inicio solo cambian al reiniciar.",
  "TLS certificate (PKCS#12; password in LATTICELOG_CERT_PASSWORD)": "Certificado TLS (PKCS#12; contraseña en LATTICELOG_CERT_PASSWORD)",
  "Takes a backup, verifies it by reading it back, and uploads it to the remote copy when there is one. Keep limits how many backups stay (locally and remotely).": "Hace un backup, lo verifica releyéndolo y lo sube a la copia remota si la hay. Conservar limita cuántos backups se quedan (en local y en remoto).",
  "The audit log could not be read": "No se pudo leer el registro de auditoría",
  "The audit log could not keep up or could not be written. Check the free disk of the data directory.": "El registro de auditoría no dio abasto o no se pudo escribir. Comprueba el disco libre del directorio de datos.",
  "The backup directory of this server": "El directorio de backups de este servidor",
  "The backup is verified and copied in as a new namespace. To restore under the original name, delete that namespace first; it stays recoverable in the trash.": "El backup se verifica y se copia como un namespace nuevo. Para restaurarlo con el nombre original, elimina antes ese namespace; seguirá recuperable en la papelera.",
  "The backup is verified first; a backup that fails verification is not restored.": "Primero se verifica el backup; uno que no supera la verificación no se restaura.",
  "The backups of this namespace could not be listed": "No se pudieron listar los backups de este namespace",
  "The connection works": "La conexión funciona",
  "The contents were not downloaded; check deeply to compare every SHA-256.": "No se descargó el contenido; haz una comprobación profunda para comparar cada SHA-256.",
  "The job list could not be loaded": "No se pudo cargar la lista de jobs",
  "The last upload to the remote copy failed": "Falló la última subida a la copia remota",
  "The local backup is complete; the upload to the remote copy failed": "El backup local está completo; falló la subida a la copia remota",
  "The manifest could not be authenticated": "No se pudo autenticar el manifiesto",
  "The new secret is shown once.": "El secreto nuevo se muestra una sola vez.",
  "The newest backup has no manifest with its time": "El backup más reciente no tiene manifiesto con su hora",
  "The next backup of each namespace uploads it: {list}": "El siguiente backup de cada namespace lo sube: {list}",
  "The next backup of this namespace uploads it": "El siguiente backup de este namespace lo sube",
  "The next backup of this namespace uploads it. Check the connection under Remote copy.": "El siguiente backup de este namespace lo sube. Comprueba la conexión en Copia remota.",
  "The overview did not load; refresh to try again.": "El resumen no se cargó; actualiza para reintentarlo.",
  "The remote copy cannot be reached": "No se puede acceder a la copia remota",
  "The remote copy is downloaded to a scratch directory and every SHA-256 is checked.": "La copia remota se descarga en un directorio temporal y se comprueba cada SHA-256.",
  "The remote target could not be read": "No se pudo leer el destino remoto",
  "The restore fails unless you accept it above.": "La restauración falla salvo que lo aceptes arriba.",
  "The server does not report whether --metrics-anonymous is set": "El servidor no informa de si --metrics-anonymous está activado",
  "The server refused the token": "El servidor rechazó el token",
  "The settings could not be read": "No se pudieron leer los ajustes",
  "The token cannot be created yet": "Todavía no se puede crear el token",
  "The token list could not be read": "No se pudo leer la lista de tokens",
  "These settings apply to the whole server at once. Only these fields change:": "Estos ajustes se aplican a todo el servidor al momento. Solo cambian estos campos:",
  "This backup is not encrypted": "Este backup no está cifrado",
  "This cannot be undone: a revoked token cannot be restored or rotated.": "No se puede deshacer: un token revocado no se puede recuperar ni rotar.",
  "This server cannot check the connection; update it.": "Este servidor no puede comprobar la conexión; actualízalo.",
  "This server does not report it": "Este servidor no lo informa",
  "This server encrypts its backups, so it authenticates their manifests. A backup that is not encrypted cannot be authenticated and is refused unless you accept it here. Accept it only if you know where it comes from.": "Este servidor cifra sus backups, así que autentica sus manifiestos. Un backup sin cifrar no se puede autenticar y se rechaza salvo que lo aceptes aquí. Acéptalo solo si sabes de dónde viene.",
  "This server has no backup directory, so it cannot take, verify or restore backups. Start it with:": "Este servidor no tiene directorio de backups, así que no puede hacer, verificar ni restaurar backups. Inícialo con:",
  "This token can {what} in {where}": "Este token puede {what} en {where}",
  "This token is read from the tokens file given with --tokens. Change or remove it there and restart the server; it cannot be rotated or revoked here.": "Este token se lee del archivo de tokens indicado con --tokens. Cámbialo o quítalo allí y reinicia el servidor; aquí no se puede rotar ni revocar.",
  "This token never expires": "Este token no caduca nunca",
  "To replace it without downtime, rotate it with a grace period instead.": "Para sustituirlo sin cortes, rótalo con un periodo de gracia.",
  "Token authentication": "Autenticación por token",
  "Token created": "Token creado",
  "Token {id}": "Token {id}",
  "Tokens file": "Archivo de tokens",
  "Tokens grant read, ingest or admin on namespaces; a token never grants more than the token that created it.": "Los tokens conceden read, ingest o admin sobre namespaces; un token nunca concede más que el token que lo creó.",
  "Took": "Tardó",
  "Transport, tokens, audit log, backups and their encryption were checked.": "Se comprobaron el transporte, los tokens, el registro de auditoría, los backups y su cifrado.",
  "Unreferenced objects removed after": "Objetos sin referencia eliminados tras",
  "Up to 200 characters. Shown in this list and the audit log.": "Hasta 200 caracteres. Se muestra en esta lista y en el registro de auditoría.",
  "Uploaded": "Subido",
  "Use is tracked in memory since the server started ({when})": "El uso se registra en memoria desde que arrancó el servidor ({when})",
  "Verification could not run": "No se pudo ejecutar la verificación",
  "Verified": "Verificado",
  "Verifies every backup of the namespace: every file against its manifest and, with a remote copy, every remote object.": "Verifica todos los backups del namespace: cada archivo frente a su manifiesto y, con copia remota, cada objeto remoto.",
  "Verify backup": "Verificar backup",
  "Verify backup {id}": "Verificar el backup {id}",
  "Verify…": "Verificar…",
  "What uses it, e.g. checkout service in production": "Qué lo usa, p. ej. el servicio de pagos en producción",
  "When the old secret stops": "Cuándo deja de funcionar el secreto antiguo",
  "Which protections this server has on, computed from what it reports.": "Qué protecciones tiene activas este servidor, calculado a partir de lo que informa.",
  "With a grace period": "Con un periodo de gracia",
  "Without --backup-dir, a lost disk loses the data.": "Sin --backup-dir, si se pierde el disco se pierden los datos.",
  "Without a replica, the data you can lose (RPO) is everything since the newest backup, plus what producers still hold in their queues.": "Sin réplica, los datos que puedes perder (RPO) son todo lo posterior al backup más reciente, más lo que los productores aún tengan en sus colas.",
  "Writes, reads back and deletes a small probe object": "Escribe, relee y borra un pequeño objeto de prueba",
  "Written": "Escrito",
  "You can grant only the namespaces your token administers: {list}": "Solo puedes conceder los namespaces que administra tu token: {list}",
  "Your token cannot create {ns}": "Tu token no puede crear {ns}",
  "Your token cannot grant this producer": "Tu token no puede conceder este productor",
  "Your token cannot grant {ns}": "Tu token no puede conceder {ns}",
  "Your token does not have this scope, so it cannot grant it": "Tu token no tiene este scope, así que no puede concederlo",
  "Your token expires too soon to grant any of these lifetimes.": "Tu token caduca demasiado pronto para conceder cualquiera de estas duraciones.",
  "Your token is limited to some producers; choose among them.": "Tu token está limitado a algunos productores; elige entre ellos.",
  "Your token: {id} ({scopes}) on {where}": "Tu token: {id} ({scopes}) sobre {where}",
  "Zero (no limit) or a positive number": "Cero (sin límite) o un número positivo",
  "above {n} MB": "por encima de {n} MB",
  "administer": "administrar",
  "as any producer": "como cualquier productor",
  "at up to {n} records per second": "hasta {n} registros por segundo",
  "enabled": "activado",
  "every namespace in scope": "todos los namespaces del alcance",
  "every namespace, including ones created later": "todos los namespaces, también los que se creen después",
  "key {id}": "clave {id}",
  "managed": "gestionado",
  "no alert": "sin alerta",
  "not set": "sin definir",
  "not since start": "no desde el arranque",
  "only as producers {list}": "solo como productores {list}",
  "or set LATTICELOG_BACKUP_DIR. Restoring by hand with latticelog-server restore is described in the runbook.": "o define LATTICELOG_BACKUP_DIR. La restauración manual con latticelog-server restore se describe en el runbook.",
  "read records": "leer registros",
  "replicate": "replicar",
  "send records": "enviar registros",
  "stopped now": "detenido ya",
  "unlimited": "sin límite",
  "with no rate limit": "sin límite de velocidad",
  "works until": "funciona hasta",
  "{id} administers and never expires": "{id} administra y no caduca nunca",
  "{id} expires {when}": "{id} caduca {when}",
  "{id} is revoked now: every client still using it is refused at once.": "{id} se revoca ya: todos los clientes que aún lo usan se rechazan al momento.",
  "{id} keeps working until {when}, then stops. Move every client to the new secret before then.": "{id} sigue funcionando hasta {when} y luego deja de hacerlo. Pasa todos los clientes al secreto nuevo antes.",
  "{ns} (deleted)": "{ns} (eliminado)",
  "{ns} and its other backups are not touched.": "{ns} y sus otros backups no se tocan.",
  "{ns} exists. A restore never overwrites: choose a new name, or delete that namespace first (it stays recoverable in the trash).": "{ns} existe. Una restauración nunca sobrescribe: elige un nombre nuevo o elimina antes ese namespace (seguirá recuperable en la papelera).",
  "{ns} is created from backup {backup} of {from}.": "{ns} se crea a partir del backup {backup} de {from}.",
  "{ns} is created with the records of the backup and starts accepting records.": "{ns} se crea con los registros del backup y empieza a aceptar registros.",
  "{ns} was created with {n} records": "{ns} se creó con {n} registros",
  "{n} active tokens; managed tokens are stored only as SHA-256 hashes": "{n} tokens activos; los tokens gestionados se guardan solo como hash SHA-256",
  "{n} administrator token never expires": "{n} token de administrador no caduca nunca",
  "{n} administrator tokens never expire": "{n} tokens de administrador no caducan nunca",
  "{n} control in order": "{n} control en orden",
  "{n} controls in order": "{n} controles en orden",
  "Remote unknown": "Remoto desconocido",
  "The remote copy could not be listed": "No se pudo listar la copia remota",
  "Remote copy unreachable": "Copia remota inaccesible",
  "The local backups are listed and can still be restored. Uploads resume with the next backup of each namespace once it answers. {error}": "Los backups locales se listan y se pueden restaurar. Las subidas se reanudan con el próximo backup de cada namespace cuando responda. {error}",
  "The local backups are listed and can be restored; whether each one is also on the remote copy is unknown until it answers. {error}": "Los backups locales se listan y se pueden restaurar; si cada uno está también en la copia remota no se sabe hasta que responda. {error}",
  "{n} backup uploaded ({size}); {reused} already there": "{n} backup subido ({size}); {reused} ya estaban",
  "{n} backups uploaded ({size}); {reused} already there": "{n} backups subidos ({size}); {reused} ya estaban",
  "{n} namespace has no backup": "{n} namespace no tiene backup",
  "{n} namespace has no backup from the last 48 h": "{n} namespace no tiene backup de las últimas 48 h",
  "{n} namespace is not protected": "{n} namespace no está protegido",
  "{n} namespaces are not protected": "{n} namespaces no están protegidos",
  "{n} namespaces have no backup": "{n} namespaces no tienen backup",
  "{n} namespaces have no backup from the last 48 h": "{n} namespaces no tienen backup de las últimas 48 h",
  "{n} never expire": "{n} no caducan nunca",
  "{n} never expires": "{n} no caduca nunca",
  "{n} newest backup is not on the remote copy": "{n} backup más reciente no está en la copia remota",
  "{n} newest backups are not on the remote copy": "{n} backups más recientes no están en la copia remota",
  "{n} older key for reading": "{n} clave antigua para lectura",
  "{n} older keys for reading": "{n} claves antiguas para lectura",
  "{n} protection job failed on its last run": "{n} job de protección falló en su última ejecución",
  "{n} protection jobs failed on their last run": "{n} jobs de protección fallaron en su última ejecución",
  "{n} records per second": "{n} registros por segundo",
  "{n} security control is in a bad state": "{n} control de seguridad está en mal estado",
  "{n} security controls are in a bad state": "{n} controles de seguridad están en mal estado",
  "{n} token expires within 7 days": "{n} token caduca en 7 días",
  "{n} token not used since the server started": "{n} token sin usar desde que arrancó el servidor",
  "{n} tokens expire within 7 days": "{n} tokens caducan en 7 días",
  "{n} tokens not used since the server started": "{n} tokens sin usar desde que arrancó el servidor",
  "{scopes} on {where}": "{scopes} sobre {where}",
});

// Everything below is block-scoped so its names never collide with the other section modules (one global scope).
{
// ------------------------------------------------------------------ shared helpers

const PROT = {
  backups: new Map(),   // namespace → { at, list, remote } | { at, error }
  checked: 20,          // how many namespaces the protection summary has listed the backups of
  checks: new Map(),    // `${ns}\n${backup}` → the last verification result shown inline
  remoteCheck: true,    // false once the server answered 404 (an older server without the endpoint)
  remoteResult: null,
  tokens: null,         // the token list, for the menu badge (no secrets: the list never holds them)
  tokensAt: 0,
  tokensBusy: false,
  nsNames: null,        // the live namespaces the protection summary lists, for the menu badge
  bkAt: 0,              // when the backups badge data was last refreshed
  bkBusy: false,
  lastArg: "",          // the namespace the backups page showed last (a new one opens its tab)
  secBad: 0,            // security controls in a bad state, for the menu badge
  secAt: 0,
  secBusy: false,
};
const BADGE_MS = 60_000;
const BK_TABS = "prot-backups";
const SEC_TABS = "prot-security";

/** Chooses the tab a page opens on (the core keeps the choice per tab set). */
const chooseTab = (tabs, key) => { if (typeof TAB_CHOICE !== "undefined") TAB_CHOICE.set(tabs, key); };
/** A short list of names for a status line: the first three and an ellipsis. */
const fewNames = (names) => names.slice(0, 3).join(", ") + (names.length > 3 ? ", …" : "");
const PROT_BATCH = 20;
const PROT_CACHE_MS = 30_000;
const STALE_MS = 48 * 3600 * 1000;
const WEEK_MS = 7 * 86400 * 1000;
const NS_RE = /^[a-z0-9][a-z0-9._-]{0,62}(\/[a-z0-9][a-z0-9._-]{0,62}){0,2}$/;

/** Runs fn over items with at most `limit` requests in flight. */
async function inPool(items, limit, fn) {
  const out = new Array(items.length);
  let next = 0;
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, async () => {
    while (next < items.length) { const i = next++; out[i] = await fn(items[i]); }
  }));
  return out;
}

/** The first registered section among `keys` (other modules own them), or null. */
const sectionOf = (...keys) => keys.find((k) => ADMIN.sections.has(k)) || null;
const validNs = (v) => NS_RE.test(v) && !v.includes("..");
const validDuration = (v) => /^\d+(\.\d+)?[smhdw]$/.test(v.trim());
const durationSeconds = (v) => { const m = /^(\d+(?:\.\d+)?)([smhdw])$/.exec(v.trim()); return m ? Number(m[1]) * { s: 1, m: 60, h: 3600, d: 86400, w: 604800 }[m[2]] : NaN; };
const codeText = (text) => h("code", { text });

/** A labelled radio card (adm-option). */
function option(name, value, label, desc, checked, onchange) {
  const input = h("input", { type: "radio", name, value });
  input.checked = !!checked;
  input.addEventListener("change", () => { if (input.checked) onchange?.(value); });
  const el = h("label", { class: "adm-option" }, input, h("span", { text: label }), desc ? h("span", { class: "d", text: desc }) : null);
  el.input = input;
  return el;
}

function fieldset(legend, ...children) {
  return h("fieldset", { class: "adm-fieldset" }, h("legend", { text: legend }), ...children);
}

// ------------------------------------------------------------------ backup and recovery

async function backupsOf(ns, force = false) {
  const cached = PROT.backups.get(ns);
  if (!force && cached && Date.now() - cached.at < PROT_CACHE_MS) return cached;
  let entry;
  try {
    const d = await adminApi("GET", "/v1/admin/backups", { ns });
    entry = { at: Date.now(), list: d.backups || [], remote: d.remote ?? null, remoteError: d.remote_error || null };
  } catch (err) {
    entry = { at: Date.now(), error: err.message || String(err) };
  }
  PROT.backups.set(ns, entry);
  return entry;
}

/** The protection state of one namespace, from its newest backup. */
function protectionOf(entry, remoteOn) {
  if (!entry) return { tone: "unknown", kind: "unknown", text: tx("Not checked") };
  if (entry.error) return { tone: "unknown", kind: "unknown", text: tx("No information"), title: entry.error };
  const latest = entry.list[0];
  if (!latest) return { tone: "warn", kind: "none", text: tx("No backup") };
  const ms = toMs(latest.created);
  if (!Number.isFinite(ms)) return { tone: "unknown", kind: "unknown", text: tx("No information"), title: tx("The newest backup has no manifest with its time") };
  if (Date.now() - ms > STALE_MS) return { tone: "warn", kind: "stale", text: tx("Older than 48 h") };
  if (remoteOn && latest.remote === false) return { tone: "warn", kind: "remote", text: tx("Not on the remote copy") };
  if (remoteOn && entry.remoteError) return { tone: "warn", kind: "unreachable", text: tx("Remote copy unreachable"), title: entry.remoteError };
  return { tone: "ok", kind: "ok", text: tx("Protected") };
}

/** Opens the backups page on one tab, optionally for one namespace. */
function openBackups(ns, tab = "ns") {
  chooseTab(BK_TABS, tab);
  PROT.lastArg = ns || "";
  go("backups", ns || "");
}

/** The menu badge: namespaces not protected, from the data the page already has, refreshed at most once a minute. */
function backupsBadge() {
  const f = adm.me?.features;
  if (!f?.backups) return null;
  if (!PROT.bkBusy && Date.now() - PROT.bkAt > BADGE_MS && adm.section !== "backups") {
    PROT.bkBusy = true;
    (async () => {
      const d = await adminApi("GET", "/v1/admin/namespaces");
      PROT.nsNames = (d.namespaces || []).filter((n) => n.state !== "deleted").map((n) => n.name).sort((a, b) => a.localeCompare(b));
      await inPool(PROT.nsNames.slice(0, PROT_BATCH), 4, (ns) => backupsOf(ns));
    })().catch(() => {}).finally(() => { PROT.bkAt = Date.now(); PROT.bkBusy = false; drawNav(); });
  }
  const n = (PROT.nsNames || []).slice(0, PROT_BATCH).filter((ns) => protectionOf(PROT.backups.get(ns), !!f.remote_backups).tone === "warn").length;
  return n ? { n, tone: "warn", title: txn("{n} namespace is not protected", "{n} namespaces are not protected", n, { n: num(n) }) } : null;
}

const copiesCell = (b) => h("span", {},
  b.local ? ui.status("ok", tx("Local")) : null,
  b.remote === true ? ui.status("ok", tx("Remote")) : b.remote === false ? ui.status("warn", tx("Not uploaded"), { title: tx("The next backup of this namespace uploads it") })
    : b.remote === null ? ui.status("unknown", tx("Remote unknown"), { title: tx("The remote copy could not be listed") }) : null);

const encryptionCell = (b) => (b.key_id
  ? ui.status("ok", tx("Encrypted"), { title: tx("Encrypted with key {id}", { id: b.key_id }) })
  : ui.status("warn", tx("Not encrypted")));

/** What a verification found, as a status and lines. */
function verifyOutcome(r, source) {
  const issues = (r.issues || []).map((i) => (i.file ? `${i.file}: ${i.message}` : i.message));
  if (!r.ok) return { tone: "bad", text: txn("Failed: {n} issue", "Failed: {n} issues", issues.length), lines: issues };
  if (source === "remote") {
    return r.deep
      ? { tone: "ok", text: tx("Remote copy verified: {n} files, every SHA-256 matches", { n: num(r.files) }), lines: [bytes(r.bytes)] }
      : { tone: "ok", text: tx("Remote copy present: {n} files with their sizes", { n: num(r.files) }), lines: [tx("The contents were not downloaded; check deeply to compare every SHA-256.")] };
  }
  if (r.encrypted && !r.contents_checked) return { tone: "warn", text: tx("Hashes match; the key for this backup is not loaded, so its contents were not checked"), lines: [r.note].filter(Boolean) };
  const lines = [];
  if (r.encrypted) lines.push(r.manifest_authenticated ? tx("Manifest authenticated with key {id}", { id: r.key_id }) : tx("The manifest could not be authenticated"));
  return { tone: r.encrypted && !r.manifest_authenticated ? "warn" : "ok", text: tx("Verified: {n} records", { n: num(r.records) }), lines };
}

function checkCell(ns, b) {
  const holder = h("span", { class: "small" });
  const draw = () => {
    const c = PROT.checks.get(`${ns}\n${b.backup}`);
    if (!c) { holder.replaceChildren(h("span", { class: "muted", text: tx("Not checked here") })); return; }
    const o = verifyOutcome(c.result, c.source);
    holder.replaceChildren(ui.status(o.tone, o.text, { title: [...o.lines, tx("Checked {when}", { when: fmtFull(c.at) })].join("\n") }),
      h("span", { class: "sub", text: `${c.source === "remote" ? tx("Remote copy") : tx("Local copy")} · ${ago(c.at)}` }));
  };
  draw();
  holder.redraw = draw;
  return holder;
}

function verifyDialog(ns, b, cell) {
  let source = b.local ? "local" : "remote";
  const deep = ui.check(tx("Download every object and compare its SHA-256 (slower; otherwise only presence and size are checked)"), false);
  const sourcePick = b.local && b.remote ? ui.segmented([["local", tx("Local copy")], ["remote", tx("Remote copy")]], source, (v) => { source = v; deep.hidden = v !== "remote"; }, tx("Copy to check")) : null;
  deep.hidden = source !== "remote";
  const result = h("div", { "aria-live": "polite" });
  const run = h("button", { type: "button", class: "primary" }, tx("Verify"));
  const body = h("div", { class: "adm-form" },
    ui.kv([[tx("Namespace"), codeText(ns)], [tx("Backup"), h("span", { class: "mono", text: b.backup })]]),
    sourcePick ? ui.field(tx("Copy to check"), sourcePick) : null,
    deep,
    h("p", { class: "muted small", text: tx("A local check reads every file back, compares sizes and SHA-256 with the manifest and reads every segment; with the encryption key loaded it also decrypts them. Nothing is changed.") }),
    result);
  const d = ui.dialog(tx("Verify backup"), body, [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Close")), run]);
  run.addEventListener("click", once(run, async () => {
    const params = source === "remote" ? { ns, backup: b.backup, source: "remote", deep: deep.input.checked ? "true" : undefined } : { ns, backup: b.backup };
    try {
      const r = await ui.track(tx("Verify backup {id}", { id: b.backup }), adminApi("POST", "/v1/admin/backups/verify", params));
      PROT.checks.set(`${ns}\n${b.backup}`, { result: r, source, at: Date.now() });
      cell?.redraw();
      const o = verifyOutcome(r, source);
      result.replaceChildren(ui.notice(o.tone === "ok" ? "ok" : o.tone === "bad" ? "bad" : "warn", o.text, "",
        o.lines.length ? h("ul", {}, ...o.lines.map((l) => h("li", { text: l }))) : null));
    } catch (err) {
      result.replaceChildren(ui.notice("bad", tx("Verification could not run"), err.message));
    }
  }));
}

async function backupNow(ns) {
  const label = tx("Back up {ns}", { ns });
  try {
    const r = await ui.track(label, adminApi("POST", "/v1/admin/backup", { ns }));
    PROT.backups.delete(ns);
    toast(tx("Backup taken"));
    ui.dialog(tx("Backup taken"), h("div", { class: "adm-form" },
      ui.kv([
        [tx("Backup"), h("span", { class: "mono", text: r.backup }), ui.copy(r.backup)],
        [tx("Records"), num(r.records)],
        [tx("Segments"), num(r.segments)],
        [tx("Written"), bytes(r.written_bytes ?? 0)],
        [tx("Reused from the previous backup"), bytes(r.reused_bytes ?? 0)],
        [tx("Took"), ui.duration(r.seconds)],
        [tx("Verified"), r.verified ? ui.status("ok", tx("Read back and verified")) : ui.status("warn", tx("No"))],
        [tx("Encryption"), r.encrypted ? h("span", {}, ui.status("ok", tx("Encrypted")), " ", h("span", { class: "mono", text: r.key_id || "" })) : ui.status("warn", tx("Not encrypted"))],
        [tx("Older backups removed"), r.removed?.length ? r.removed.join(", ") : null],
        [tx("Remote copy"), r.remote ? txn("{n} backup uploaded ({size}); {reused} already there", "{n} backups uploaded ({size}); {reused} already there", r.remote.uploaded?.length ?? r.remote.uploaded ?? 0, { n: num(r.remote.uploaded?.length ?? r.remote.uploaded ?? 0), size: bytes(r.remote.uploaded_bytes ?? 0), reused: bytes(r.remote.reused_bytes ?? 0) }) : null],
        [tx("Old backups kept"), r.pruning_skipped === "legal_hold" ? tx("Nothing pruned: the namespace is under legal hold") : null],
      ])), [h("button", { type: "button", class: "primary", onclick: (ev) => ev.target.closest("dialog").close() }, tx("Close"))]);
  } catch (err) {
    if (err.code === "remote_backup_failed") {
      PROT.backups.delete(ns);
      ui.dialog(tx("Backup taken, upload failed"), h("div", { class: "adm-form" },
        ui.notice("warn", tx("The local backup is complete; the upload to the remote copy failed"), err.message),
        ui.kv([[tx("Backup"), h("span", { class: "mono", text: err.data?.local_backup || "" })]]),
        h("p", { class: "muted small", text: tx("The next backup of this namespace uploads it. Check the connection under Remote copy.") })),
      [h("button", { type: "button", class: "primary", onclick: (ev) => ev.target.closest("dialog").close() }, tx("Close"))]);
    } else {
      toast(tx("{action} failed: {error}", { action: label, error: err.message }));
      return;
    }
  }
  await renderAdmin(true);
}

/** The guided restore: source, target, review; the server is asked with confirm=<target>. */
function restoreDrawer(from, list, selected, known) {
  const encryptedServer = !!adm.me.features.encrypted_backups;
  const st = { step: 0, backup: selected || list[0]?.backup, source: "local", target: `${from}-restored`, plaintext: false };
  const pickB = () => list.find((b) => b.backup === st.backup) || list[0];
  const fixSource = () => { const b = pickB(); if (st.source === "local" && !b.local) st.source = "remote"; if (st.source === "remote" && !b.remote) st.source = "local"; };
  fixSource();
  const steps = [tx("Backup"), tx("Target"), tx("Review")];
  const flow = h("div", { class: "adm-flow", role: "list", "aria-label": tx("Restore steps") });
  const content = h("div", { class: "adm-form" });
  const back = h("button", { type: "button", class: "ghost" }, tx("Back"));
  const next = h("button", { type: "button", class: "primary" }, tx("Next"));
  const cancel = h("button", { type: "button", class: "ghost" }, tx("Cancel"));
  const d = ui.drawer(tx("Restore a backup"), h("div", { class: "adm-form" }, flow, content), [cancel, h("span", { class: "spacer" }), back, next]);
  cancel.addEventListener("click", () => d.close());

  const targetInput = ui.input({ value: st.target, maxlength: "190" });
  const targetField = ui.field(tx("New namespace"), targetInput, { hint: adm.me.global ? tx("Lowercase letters, digits, dot, dash and underscore; up to three parts separated by /") : tx("It must be one of the namespaces your token administers, and not exist yet") });
  targetInput.addEventListener("input", () => { st.target = targetInput.value.trim(); targetField.setError(""); });
  const plain = ui.check(tx("Accept a backup that is not encrypted"), st.plaintext);
  plain.input.addEventListener("change", () => { st.plaintext = plain.input.checked; });

  function targetError() {
    const t = st.target;
    if (!t) return tx("Give the name of the namespace to create");
    if (!validNs(t)) return tx("Not a valid namespace name");
    if (known.has(t)) return tx("{ns} exists. A restore never overwrites: choose a new name, or delete that namespace first (it stays recoverable in the trash).", { ns: t });
    if (!adm.me.global && !adm.me.namespaces.includes(t)) return tx("Your token cannot create {ns}", { ns: t });
    return "";
  }

  function draw() {
    flow.replaceChildren(...steps.flatMap((s, i) => [i ? h("span", { class: "arrow", "aria-hidden": "true", text: "→" }) : null,
      h("div", { class: `step${i > st.step ? " off" : ""}`, role: "listitem", "aria-current": i === st.step ? "step" : null },
        h("strong", { text: `${i + 1}. ${s}` }),
        h("span", { text: i === 0 ? (pickB()?.backup || "") : i === 1 ? st.target : "" }))]));
    back.hidden = st.step === 0;
    next.textContent = st.step === 2 ? tx("Restore…") : tx("Next");
    const b = pickB();
    if (st.step === 0) {
      const sel = ui.select(list.map((x) => [x.backup, `${x.backup} · ${x.created ? fmtFull(toMs(x.created)) : "–"}`]), st.backup);
      sel.classList.add("mono");
      sel.addEventListener("change", () => { st.backup = sel.value; fixSource(); draw(); });
      const sources = fieldset(tx("Restore from"),
        b.local ? option("rs-src", "local", tx("Local copy"), tx("The backup directory of this server"), st.source === "local", (v) => { st.source = v; }) : null,
        b.remote ? option("rs-src", "remote", tx("Remote copy"), tx("Downloaded first; every SHA-256 is checked before anything is copied"), st.source === "remote", (v) => { st.source = v; }) : null);
      content.replaceChildren(
        ui.kv([[tx("From namespace"), codeText(from)]]),
        ui.field(tx("Backup"), sel),
        ui.kv([[tx("Created"), ui.time(b.created)], [tx("Records"), b.records === null || b.records === undefined ? "–" : num(b.records)],
          [tx("Size"), b.bytes === null || b.bytes === undefined ? "–" : bytes(b.bytes)], [tx("Encryption"), encryptionCell(b)]]),
        sources);
    } else if (st.step === 1) {
      content.replaceChildren(
        ui.notice("info", tx("A restore never overwrites"), tx("The backup is verified and copied in as a new namespace. To restore under the original name, delete that namespace first; it stays recoverable in the trash.")),
        targetField,
        encryptedServer ? fieldset(tx("Backups without encryption"), plain,
          h("p", { class: "muted small", text: tx("This server encrypts its backups, so it authenticates their manifests. A backup that is not encrypted cannot be authenticated and is refused unless you accept it here. Accept it only if you know where it comes from.") }),
          b.key_id ? null : ui.notice("warn", tx("This backup is not encrypted"), tx("The restore fails unless you accept it above."))) : null);
      targetInput.focus();
    } else {
      content.replaceChildren(
        ui.kv([[tx("From namespace"), codeText(from)], [tx("Backup"), h("span", { class: "mono", text: b.backup })],
          [tx("Copy"), st.source === "remote" ? tx("Remote copy") : tx("Local copy")], [tx("New namespace"), codeText(st.target)],
          encryptedServer ? [tx("Not encrypted backups"), st.plaintext ? tx("Accepted") : tx("Refused")] : null]),
        h("div", {}, h("span", { class: "muted small", text: tx("What happens") }), h("ul", { class: "impact" },
          h("li", { text: tx("The backup is verified first; a backup that fails verification is not restored.") }),
          st.source === "remote" ? h("li", { text: tx("The remote copy is downloaded to a scratch directory and every SHA-256 is checked.") }) : null,
          h("li", { text: tx("{ns} is created with the records of the backup and starts accepting records.", { ns: st.target }) }),
          h("li", { text: tx("{ns} and its other backups are not touched.", { ns: from }) }))),
        h("p", { class: "muted small", text: tx("Check it afterwards: open the new namespace and compare its record count with the backup.") }));
    }
  }

  back.addEventListener("click", () => { st.step = Math.max(0, st.step - 1); draw(); });
  next.addEventListener("click", () => {
    if (st.step === 1) { const e = targetError(); if (e) { targetField.setError(e); targetInput.focus(); return; } }
    if (st.step < 2) { st.step++; draw(); return; }
    const b = pickB();
    const target = st.target;
    const query = st.source === "remote" ? { ns: target, from, backup: b.backup, confirm: target, source: "remote" } : { ns: target, from, backup: b.backup, confirm: target };
    if (encryptedServer && st.plaintext) query.allow_plaintext = "true";
    ui.confirm({
      title: tx("Restore a backup"), resource: target, verb: tx("Restore"), danger: false, typed: target,
      impact: [tx("{ns} is created from backup {backup} of {from}.", { ns: target, backup: b.backup, from }), tx("Nothing existing is overwritten.")],
      run: async () => {
        const r = await act(tx("Backup restored"), () => adminApi("POST", "/v1/admin/namespace/restore", query));
        if (!r) return;
        d.close();
        const nsKey = sectionOf("namespaces");
        ui.dialog(tx("Backup restored"), h("div", { class: "adm-form" },
          ui.notice("ok", tx("{ns} was created with {n} records", { ns: r.namespace || target, n: num(r.records ?? 0) }), tx("Compare this count with the backup to confirm the restore.")),
          nsKey ? ui.link(nsKey, r.namespace || target, tx("Open the namespace")) : null), []);
      },
    });
  });
  draw();
}

function scheduleDialog(namespaces, preset = "backup") {
  const remoteOn = !!adm.me.features.remote_backups;
  const st = { kind: preset, mode: "every" };
  const kindHelp = h("p", { class: "muted small" });
  const helpText = {
    backup: tx("Takes a backup, verifies it by reading it back, and uploads it to the remote copy when there is one. Keep limits how many backups stay (locally and remotely)."),
    verify_backups: tx("Verifies every backup of the namespace: every file against its manifest and, with a remote copy, every remote object."),
    restore_test: tx("A restore drill restores the newest backup into a scratch directory, compares it with its manifest and removes it, measuring the restore time. It is available only as this scheduled job; you can run it at once from the job list."),
  };
  const optsBox = h("div", { class: "adm-form-grid" });
  const keep = ui.input({ type: "number", min: "1", step: "1", placeholder: tx("all") });
  const deep = ui.check(tx("Download every remote object and compare its SHA-256"), false);
  const drill = ui.select([["local", tx("Local copy")], ["remote", tx("Remote copy")]], "local");
  const drawOpts = () => {
    kindHelp.textContent = helpText[st.kind];
    optsBox.replaceChildren(
      st.kind === "backup" ? ui.field(tx("Backups to keep"), keep, { hint: tx("Empty keeps every backup. Nothing is pruned under legal hold.") }) : null,
      st.kind === "verify_backups" && remoteOn ? deep : null,
      st.kind === "restore_test" && remoteOn ? ui.field(tx("Restore drill from"), drill) : null);
  };
  const kind = ui.segmented([["backup", tx("Back up")], ["verify_backups", tx("Verify backups")], ["restore_test", tx("Restore drill")]], st.kind, (v) => { st.kind = v; drawOpts(); }, tx("Kind"));
  const nsSel = ui.select([["*", tx("Every namespace you administer")], ...namespaces.map((n) => [n, n])], "*");
  const when = ui.input({ value: "1d", class: "mono" });
  const whenField = ui.field(tx("Interval"), when, { hint: tx("At least 1m: 15m, 6h, 1d, 1w") });
  const preview = h("p", { class: "muted small", "aria-live": "polite" });
  const mode = ui.segmented([["every", tx("Interval")], ["cron", tx("Cron (UTC)")]], "every", (v) => {
    st.mode = v; when.value = v === "every" ? "1d" : "0 3 * * *";
    whenField.querySelector("label").textContent = v === "every" ? tx("Interval") : tx("Cron (UTC)");
    whenField.querySelector(".hint").textContent = v === "every" ? tx("At least 1m: 15m, 6h, 1d, 1w") : tx("Five numeric fields in UTC: minute hour day month weekday");
    schedulePreview();
  }, tx("Schedule"));
  let timer = 0; let previewOff = false;
  function scheduleError() {
    const v = when.value.trim();
    if (st.mode === "every") return !validDuration(v) || durationSeconds(v) < 60 ? tx("Give a duration of at least 1m, such as 6h or 1d") : "";
    return v.split(/\s+/).length !== 5 ? tx("A cron expression has five fields") : "";
  }
  function schedulePreview() {
    clearTimeout(timer);
    if (previewOff) return;
    timer = setTimeout(async () => {
      if (scheduleError()) { preview.textContent = ""; return; }
      try {
        const r = await adminApi("GET", "/v1/admin/schedule/preview", { [st.mode]: when.value.trim(), count: 3 });
        whenField.setError("");
        preview.textContent = r.next?.length ? tx("Next runs (UTC): {list}", { list: r.next.map((t) => utcText(toMs(t))).join(" · ") }) : "";
      } catch (err) {
        if (err.status === 404) { previewOff = true; preview.textContent = ""; } else if (err.status === 400) whenField.setError(err.message);
      }
    }, 400);
  }
  when.addEventListener("input", () => { whenField.setError(""); schedulePreview(); });
  const create = h("button", { type: "button", class: "primary" }, tx("Create job"));
  drawOpts();
  const d = ui.dialog(tx("Schedule a protection job"), h("div", { class: "adm-form" },
    ui.field(tx("Kind"), kind), kindHelp, ui.field(tx("Namespace"), nsSel),
    ui.field(tx("Schedule"), mode), whenField, preview, optsBox),
  [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Cancel")), create]);
  schedulePreview();
  create.addEventListener("click", once(create, async () => {
    const e = scheduleError();
    if (e) { whenField.setError(e); when.focus(); return; }
    const body = { kind: st.kind, namespace: nsSel.value, [st.mode]: when.value.trim() };
    if (st.kind === "backup" && keep.value) {
      const k = Number(keep.value);
      if (!Number.isInteger(k) || k < 1) { toast(tx("Backups to keep must be a whole number of at least 1")); return; }
      body.options = { keep: k };
    }
    if (st.kind === "verify_backups" && remoteOn && deep.input.checked) body.options = { deep: true };
    if (st.kind === "restore_test" && remoteOn && drill.value === "remote") body.options = { source: "remote" };
    const r = await act(tx("Job created"), () => adminApi("POST", "/v1/admin/jobs", {}, body));
    if (r) d.close();
  }));
}

const JOB_LABEL = { backup: tx("Back up"), verify_backups: tx("Verify backups"), restore_test: tx("Restore drill") };
const OUTCOME_TONE = { succeeded: "ok", failed: "bad", interrupted: "warn", cancelled: "warn" };
const OUTCOME_LABEL = { succeeded: tx("succeeded"), failed: tx("failed"), interrupted: tx("interrupted"), cancelled: tx("cancelled") };

function jobsPanel(jobs, namespaces) {
  const mine = (jobs || []).filter((j) => JOB_LABEL[j.kind]);
  const jobsKey = sectionOf("jobs", "operations", "automation");
  const actions = [h("button", { type: "button", onclick: () => scheduleDialog(namespaces) }, icon("plus"), " ", tx("Schedule…"))];
  if (jobsKey) actions.unshift(ui.link(jobsKey, "", tx("All jobs")));
  if (jobs === null) return ui.panel(tx("Scheduled protection"), { actions }, ui.empty({ kind: "error", title: tx("The job list could not be loaded") }));
  return ui.panel(tx("Scheduled protection"), { actions, note: tx("Backups, backup checks and restore drills run as jobs") },
    ui.table({
      id: "prot-jobs", rows: mine, pageSize: 10,
      empty: { kind: "none", title: tx("No protection jobs"), text: tx("Schedule backups, backup checks and restore drills here.") },
      columns: [
        { key: "kind", label: tx("Kind"), render: (j) => JOB_LABEL[j.kind] },
        { key: "namespace", label: tx("Namespace"), cls: "mono", render: (j) => (j.namespace === "*" ? tx("every namespace in scope") : j.namespace) },
        { key: "schedule", label: tx("Schedule"), cls: "mono", sort: (j) => j.schedule?.every || j.schedule?.cron, render: (j) => (j.schedule?.every ? tx("every {interval}", { interval: j.schedule.every }) : `${j.schedule?.cron || ""} UTC`) },
        { key: "state", label: tx("State"), sort: (j) => (j.running ? 0 : j.enabled ? 1 : 2), render: (j) => (j.running ? ui.status("live", tx("running")) : j.enabled ? ui.status("ok", tx("enabled")) : ui.status("off", tx("disabled"))) },
        { key: "next", label: tx("Next run"), sort: (j) => j.status?.next_due || "", render: (j) => (j.enabled ? ui.time(j.status?.next_due) : "–") },
        { key: "last", label: tx("Last outcome"), sort: (j) => j.status?.last_outcome || "", render: (j) => (j.status?.last_outcome ? h("span", {}, ui.status(OUTCOME_TONE[j.status.last_outcome] || "info", OUTCOME_LABEL[j.status.last_outcome] || j.status.last_outcome), " ", ui.time(j.status.last_finished)) : h("span", { class: "muted", text: tx("never run") })) },
      ],
    }));
}

function remotePanel(o) {
  const f = adm.me.features;
  if (!f.remote_backups) {
    return ui.panel(tx("Remote copy"), {}, ui.empty({ kind: "unconfigured", title: tx("No remote copy"),
      text: tx("Backups stay on this machine only. To copy every verified backup to S3-compatible storage, start the server with:"),
      action: h("div", {}, codeText("--remote-backup s3://bucket/prefix"), h("p", { class: "muted small", text: tx("Credentials come from the environment (AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY) and are never shown here.") })) }));
  }
  if (!adm.me.global) {
    return ui.panel(tx("Remote copy"), {}, ui.notice("info", tx("A remote copy is configured"), tx("Its target is shown only to administrators of every namespace. Each backup is uploaded after it is verified.")));
  }
  const r = o?.storage?.remote;
  const result = h("div", { "aria-live": "polite" });
  const drawResult = () => {
    const c = PROT.remoteResult;
    if (!c) { result.replaceChildren(); return; }
    result.replaceChildren(c.ok
      ? ui.notice("ok", tx("The connection works"), tx("A probe object was written, read back and deleted {when}.", { when: c.checked_at ? fmtFull(toMs(c.checked_at)) : "" }))
      : ui.notice("bad", tx("The remote copy cannot be reached"), c.error || ""));
  };
  drawResult();
  const actions = [];
  if (PROT.remoteCheck) {
    const btn = h("button", { type: "button", title: tx("Writes, reads back and deletes a small probe object") }, tx("Check connection"));
    btn.addEventListener("click", once(btn, async () => {
      try {
        PROT.remoteResult = await ui.track(tx("Check the remote copy"), adminApi("POST", "/v1/admin/remote/check"));
      } catch (err) {
        if (err.status === 404) { PROT.remoteCheck = false; btn.remove(); toast(tx("This server cannot check the connection; update it.")); return; }
        PROT.remoteResult = { ok: false, error: err.message };
      }
      drawResult();
    }));
    actions.push(btn);
  }
  const upload = r && "last_upload" in r ? (r.last_upload
    ? h("span", {}, r.last_upload.ok ? ui.status("ok", tx("Uploaded")) : ui.status("bad", tx("Failed")), " ", ui.time(r.last_upload.time), " · ",
      h("span", { class: "mono", text: `${r.last_upload.namespace || ""} ${r.last_upload.backup || ""}`.trim() }),
      r.last_upload.error ? h("span", { class: "sub", text: r.last_upload.error }) : null)
    : h("span", { class: "muted", text: tx("None since the server started") })) : null;
  return ui.panel(tx("Remote copy"), { actions },
    r ? ui.kv([
      [tx("Target"), r.target ? h("span", { class: "mono", text: r.target }) : null],
      [tx("Location"), r.location || null],
      [tx("Unreferenced objects removed after"), r.sweep_grace_seconds !== undefined ? ui.duration(r.sweep_grace_seconds) : null],
      [tx("Last upload"), upload],
    ]) : ui.empty({ kind: "error", title: tx("The remote target could not be read"), text: tx("The overview did not load; refresh to try again.") }),
    h("p", { class: "muted small", text: tx("Each backup is uploaded after it is verified; a failed upload is retried by the next backup of that namespace.") }),
    result);
}

function backupsTable(ns, entry, remoteOn, known) {
  if (entry.error) return ui.empty({ kind: "error", title: tx("The backups of this namespace could not be listed"), text: entry.error });
  const rows = entry.list.map((b) => ({ ...b, _check: checkCell(ns, b) }));
  const down = entry.remoteError
    ? ui.notice("warn", tx("The remote copy cannot be reached"), tx("The local backups are listed and can be restored; whether each one is also on the remote copy is unknown until it answers. {error}", { error: entry.remoteError }))
    : null;
  return h("div", {}, down, ui.table({
    id: "prot-backups", rows, search: (b) => b.backup, pageSize: 10, caption: tx("Backups of {ns}", { ns }),
    empty: { kind: "none", title: tx("No backups of this namespace yet"), text: tx("Press Back up now, or schedule backups.") },
    columns: [
      { key: "backup", label: tx("Backup"), cls: "mono", render: (b) => h("span", {}, h("span", { class: "truncate", title: b.backup, text: b.backup }), " ", ui.copy(b.backup, tx("Copy the backup id")), b.manifest === false ? h("span", { class: "sub", text: tx("No manifest (made before 0.4)") }) : null) },
      { key: "created", label: tx("Created"), sort: (b) => b.created || "", render: (b) => ui.time(b.created) },
      { key: "records", label: tx("Records"), num: true, render: (b) => (b.records === null || b.records === undefined ? "–" : num(b.records)) },
      { key: "bytes", label: tx("Size"), num: true, render: (b) => (b.bytes === null || b.bytes === undefined ? "–" : bytes(b.bytes)) },
      { key: "reused_bytes", label: tx("Reused"), num: true, optional: true, hidden: true, render: (b) => (b.reused_bytes ? h("span", { title: tx("Shared with the previous backup, not copied again") }, bytes(b.reused_bytes)) : "–") },
      { key: "key_id", label: tx("Encryption"), sort: (b) => b.key_id || "", render: encryptionCell },
      remoteOn ? { key: "copies", label: tx("Copies"), sort: false, render: copiesCell } : null,
      { key: "check", label: tx("Last check"), sort: false, optional: true, render: (b) => b._check },
      { key: "actions", label: "", sort: false, cls: "actions", render: (b) => [
        h("button", { type: "button", class: "small", onclick: () => restoreDrawer(ns, entry.list, b.backup, known) }, tx("Restore…")),
        ui.menu([{ label: tx("Verify…"), run: () => verifyDialog(ns, b, b._check) }])] },
    ].filter(Boolean),
  }));
}

async function renderBackups(arg) {
  const f = adm.me.features;
  const remoteOn = !!f.remote_backups;
  const header = { title: tx("Backup and recovery"), scope: adm.me.global ? "server" : "mine",
    intro: tx("Each backup copies every segment, is verified by reading it back, and is complete on its own."),
    more: [tx("Segments already in the previous backup are shared, not copied again."),
      tx("Without a replica, the data you can lose (RPO) is everything since the newest backup, plus what producers still hold in their queues.")] };
  if (!f.backups) {
    return ui.page(header, ui.empty({ kind: "unconfigured", title: tx("Backups are not configured"),
      text: tx("This server has no backup directory, so it cannot take, verify or restore backups. Start it with:"),
      action: h("div", {}, codeText("--backup-dir <directory>"), h("p", { class: "muted small", text: tx("or set LATTICELOG_BACKUP_DIR. Restoring by hand with latticelog-server restore is described in the runbook.") })) }));
  }
  const [nsRes, ovRes, jobsRes] = await Promise.allSettled([adminApi("GET", "/v1/admin/namespaces"), adminApi("GET", "/v1/admin/overview"), adminApi("GET", "/v1/admin/jobs")]);
  if (nsRes.status === "rejected") throw nsRes.reason;
  const all = (nsRes.value.namespaces || []).slice().sort((a, b) => a.name.localeCompare(b.name));
  const known = new Set(all.map((n) => n.name));
  const live = all.filter((n) => n.state !== "deleted");
  const names = live.map((n) => n.name);
  const o = ovRes.status === "fulfilled" ? ovRes.value : null;
  const jobs = jobsRes.status === "fulfilled" ? jobsRes.value.jobs || [] : null;

  // Backups listed for a bounded number of namespaces, a few requests at a time; the menu badge reuses them.
  const checkedNs = live.slice(0, PROT.checked);
  await inPool(checkedNs, 4, (n) => backupsOf(n.name));
  PROT.nsNames = names; PROT.bkAt = Date.now();
  const RANK = { warn: 0, unknown: 1, ok: 2 };
  const sumRows = checkedNs.map((n) => {
    const e = PROT.backups.get(n.name);
    return { ns: n.name, e, latest: e?.list?.[0], p: protectionOf(e, remoteOn) };
  }).sort((a, b) => (RANK[a.p.tone] ?? 3) - (RANK[b.p.tone] ?? 3) || a.ns.localeCompare(b.ns));
  const more = live.length - checkedNs.length;

  // The status strip: what needs action on this page, worst first.
  const ofKind = (k) => sumRows.filter((r) => r.p.kind === k);
  const openFirst = (rows) => ({ label: tx("Open {ns}", { ns: rows[0].ns }), run: () => openBackups(rows[0].ns) });
  const noBackup = ofKind("none"); const stale = ofKind("stale"); const notUp = ofKind("remote"); const unreachable = ofKind("unreachable");
  const enabled = new Set((jobs || []).filter((j) => j.enabled && JOB_LABEL[j.kind]).map((j) => j.kind));
  const failedJobs = (jobs || []).filter((j) => JOB_LABEL[j.kind] && j.status?.last_outcome === "failed");
  const upload = o?.storage?.remote?.last_upload;
  const uploadFailed = remoteOn && upload && upload.ok === false;
  const items = [
    unreachable.length ? { tone: "bad", title: tx("The remote copy cannot be reached"),
      text: tx("The local backups are listed and can still be restored. Uploads resume with the next backup of each namespace once it answers. {error}", { error: unreachable[0].p.title || "" }),
      action: { label: tx("Check the remote copy"), run: () => openBackups(arg, "remote") } } : null,
    uploadFailed && !unreachable.length ? { tone: "bad", title: tx("The last upload to the remote copy failed"), text: [upload.namespace, upload.error].filter(Boolean).join(": "),
      action: { label: tx("Check the remote copy"), run: () => openBackups(arg, "remote") } } : null,
    failedJobs.length ? { tone: "bad", title: txn("{n} protection job failed on its last run", "{n} protection jobs failed on their last run", failedJobs.length, { n: num(failedJobs.length) }),
      text: fewNames(failedJobs.map((j) => `${JOB_LABEL[j.kind]} · ${j.namespace}`)), action: { label: tx("Open the schedule"), run: () => openBackups(arg, "schedule") } } : null,
    noBackup.length ? { tone: "warn", title: txn("{n} namespace has no backup", "{n} namespaces have no backup", noBackup.length, { n: num(noBackup.length) }),
      text: fewNames(noBackup.map((r) => r.ns)), action: openFirst(noBackup) } : null,
    stale.length ? { tone: "warn", title: txn("{n} namespace has no backup from the last 48 h", "{n} namespaces have no backup from the last 48 h", stale.length, { n: num(stale.length) }),
      text: fewNames(stale.map((r) => r.ns)), action: openFirst(stale) } : null,
    notUp.length ? { tone: "warn", title: txn("{n} newest backup is not on the remote copy", "{n} newest backups are not on the remote copy", notUp.length, { n: num(notUp.length) }),
      text: tx("The next backup of each namespace uploads it: {list}", { list: fewNames(notUp.map((r) => r.ns)) }), action: openFirst(notUp) } : null,
    jobs && !enabled.has("backup") ? { tone: "warn", title: tx("No backup is scheduled"), text: tx("Backups are taken only when someone presses Back up now."),
      action: { label: tx("Schedule backups"), run: () => scheduleDialog(names, "backup") } } : null,
    jobs && !enabled.has("restore_test") ? { tone: "info", title: tx("No restore drill is scheduled"), text: tx("A restore drill proves that the newest backup can be restored and measures how long it takes."),
      action: { label: tx("Schedule a drill"), run: () => scheduleDialog(names, "restore_test") } } : null,
  ];
  const strip = ui.attention(items, { ok: tx("Every namespace checked has a recent backup; backups and restore drills are scheduled.") });

  // A namespace given in the address opens its tab.
  if (arg && arg !== PROT.lastArg) chooseTab(BK_TABS, "ns");
  PROT.lastArg = arg || "";
  const target = arg || names[0] || "";
  const targetState = all.find((n) => n.name === target)?.state;
  const canBackUp = !!target && known.has(target) && targetState !== "deleted";
  const nowButton = (cls) => {
    const b = h("button", { type: "button", class: cls, title: tx("Back up {ns}", { ns: target }) }, tx("Back up now"));
    b.addEventListener("click", once(b, () => backupNow(target)));
    return b;
  };
  // The one primary action: back up the namespace chosen in the address, or schedule backups.
  const primary = arg && canBackUp ? nowButton("primary")
    : h("button", { type: "button", class: "primary", onclick: () => scheduleDialog(names, "backup") }, tx("Schedule backups"));

  const protectionTab = () => h("div", {},
    ui.table({
      id: "prot-summary", rows: sumRows, search: (r) => r.ns, pageSize: 25, caption: tx("Protection by namespace"),
      rowLabel: (r) => tx("Backups of {ns}", { ns: r.ns }), onRow: (r) => openBackups(r.ns),
      empty: { kind: "none", title: tx("No namespaces"), text: tx("Namespaces appear here once they exist.") },
      filters: [{ key: "p", label: tx("Protection"), options: [["ok", tx("Protected")], ["warn", tx("Need attention")], ["unknown", tx("No information")]], test: (r, v) => r.p.tone === v }],
      columns: [
        { key: "ns", label: tx("Namespace"), cls: "mono", render: (r) => r.ns },
        { key: "p", label: tx("Protection"), sort: (r) => RANK[r.p.tone] ?? 3, render: (r) => ui.status(r.p.tone, r.p.text, { title: r.p.title }) },
        { key: "last", label: tx("Last backup"), sort: (r) => r.latest?.created || "", render: (r) => ui.time(r.latest?.created, { none: tx("never") }) },
        { key: "count", label: tx("Backups"), num: true, sort: (r) => r.e?.list?.length ?? -1, render: (r) => (r.e?.list ? num(r.e.list.length) : "–") },
        remoteOn ? { key: "remote", label: tx("On remote"), sort: (r) => r.latest?.remote, render: (r) => (!r.latest ? "–" : r.latest.remote ? ui.status("ok", tx("Yes")) : ui.status("warn", tx("No"))) } : null,
        { key: "enc", label: tx("Encrypted"), optional: true, hidden: remoteOn, sort: (r) => !!r.latest?.key_id, render: (r) => (r.latest ? (r.latest.key_id ? ui.status("ok", tx("Yes"), { title: r.latest.key_id }) : ui.status("warn", tx("No"))) : "–") },
        { key: "size", label: tx("Newest size"), num: true, optional: true, hidden: true, sort: (r) => r.latest?.bytes ?? -1, render: (r) => (r.latest?.bytes !== undefined && r.latest?.bytes !== null ? bytes(r.latest.bytes) : "–") },
        { key: "actions", label: "", sort: false, cls: "actions", render: (r) => h("button", { type: "button", class: "small", onclick: () => openBackups(r.ns) }, tx("Open")) },
      ].filter(Boolean),
    }),
    more > 0 ? h("div", { class: "adm-table-bar" },
      h("span", { class: "muted small", title: tx("Each check lists the backups of one namespace (and its remote copy), so they are checked {n} at a time.", { n: PROT_BATCH }),
        text: tx("Checked {n} of {total} namespaces", { n: checkedNs.length, total: live.length }) }),
      h("span", { class: "spacer" }),
      h("button", { type: "button", onclick: () => { PROT.checked += PROT_BATCH; renderAdmin(true); } }, txn("Check {n} more namespace", "Check {n} more namespaces", Math.min(PROT_BATCH, more), { n: Math.min(PROT_BATCH, more) }))) : null);

  const namespaceTab = async () => {
    if (!target) return ui.empty({ kind: "none", title: tx("No namespaces"), text: tx("Namespaces appear here once they exist.") });
    const entry = await backupsOf(target);
    const pick = ui.select(all.map((n) => [n.name, n.state === "deleted" ? tx("{ns} (deleted)", { ns: n.name }) : n.name]), target, { "aria-label": tx("Namespace"), class: "mono" });
    if (!known.has(target)) { pick.prepend(h("option", { value: target, text: target })); pick.value = target; }
    pick.addEventListener("change", () => openBackups(pick.value));
    // Back up now is in the header when the address names the namespace; here otherwise.
    return ui.panel("", { id: "prot-detail", actions: [pick, !arg && canBackUp ? nowButton("") : null].filter(Boolean) },
      backupsTable(target, entry, remoteOn, known));
  };

  const scheduleCount = failedJobs.length + (jobs && !enabled.has("backup") ? 1 : 0);
  return ui.page({ ...header, actions: [primary] }, strip,
    ui.tabs({ id: BK_TABS, tabs: [
      { key: "protection", label: tx("Protection"), count: sumRows.filter((r) => r.p.tone === "warn").length, tone: "warn", render: protectionTab },
      { key: "ns", label: target ? tx("Backups of {ns}", { ns: target }) : tx("Backups"), render: namespaceTab },
      { key: "remote", label: tx("Remote copy"), count: uploadFailed ? 1 : 0, tone: "bad", render: () => remotePanel(o) },
      { key: "schedule", label: tx("Schedule"), count: scheduleCount, tone: failedJobs.length ? "bad" : "warn", render: () => jobsPanel(jobs, names) },
    ] }));
}

ADMIN.section({ key: "backups", group: "protection", label: tx("Backup and recovery"), icon: "shield", hotkey: "b", render: renderBackups, badge: backupsBadge });

// ------------------------------------------------------------------ security

const SETTING_LABEL = {
  require_explicit_namespaces: tx("Only accept records for namespaces created here"),
  default_retention: tx("Default retention"),
  min_free_mb: tx("Alert below this free disk (MB)"),
  trash_days: tx("Days a deleted namespace stays recoverable"),
  max_concurrent_jobs: tx("Jobs at the same time"),
};

function settingText(key, v) {
  if (key === "require_explicit_namespaces") return v ? tx("On") : tx("Off");
  if (key === "default_retention") {
    if (!v) return tx("keep everything");
    return [v.max_age ? tx("older than {age}", { age: v.max_age }) : "", v.max_mb ? tx("above {n} MB", { n: num(v.max_mb) }) : "", v.archive ? tx("archived first") : ""].filter(Boolean).join(", ");
  }
  if (v === null || v === undefined) return tx("not set");
  return num(v);
}

/**
 * The server's protection controls, computed from what it reports: { key, label, tone, chip, detail, fix?: { title, text, action } }.
 * tone ok|warn|bad|info|unknown|off; a control that is not ok says what to do about it in `fix`.
 */
function securityControls(o, settings, audit, tokens) {
  const f = adm.me.features;
  const srv = o?.server || {};
  const enc = o?.storage?.encryption;
  const auditKey = sectionOf("activity", "audit");
  const list = [];
  const add = (key, label, tone, state, detail, fix) => list.push({ key, label, tone, chip: state instanceof Node ? state : ui.status(tone, state), detail, fix });
  const unknown = (key, label, why) => add(key, label, "unknown", ui.health("unknown"), why);
  // Transport.
  if (!("tls" in srv)) unknown("tls", tx("Encryption in transit (TLS)"), tx("This server does not report it"));
  else if (srv.tls) add("tls", tx("Encryption in transit (TLS)"), "ok", tx("On"), tx("HTTPS with the certificate given at startup (TLS 1.2 or newer)"));
  else if (srv.insecure_http_allowed) {
    add("tls", tx("Encryption in transit (TLS)"), "bad", tx("Off"), tx("Plain HTTP on a listener other clients can reach: tokens and records cross the network readable"),
      { title: tx("Serve over HTTPS"), text: tx("Start the server with --cert and remove --allow-insecure-http."), action: { label: tx("Startup options"), run: () => { chooseTab(SEC_TABS, "startup"); renderAdmin(true); } } });
  } else add("tls", tx("Encryption in transit (TLS)"), "info", tx("Off"), tx("Plain HTTP, accepted only because the listener is on this machine (loopback)"));
  // Identity.
  const active = (tokens || []).filter((t) => t.state === "active");
  add("auth", tx("Token authentication"), "ok", tx("Always on"), tokens
    ? tx("{n} active tokens; managed tokens are stored only as SHA-256 hashes", { n: num(active.length) })
    : tx("Every request needs a bearer token; managed tokens are stored only as SHA-256 hashes"));
  if (!tokens) unknown("expiry", tx("Administrator tokens expire"), tx("The token list could not be read"));
  else {
    const forever = active.filter((t) => t.source === "managed" && !t.expires && t.scopes?.includes("admin"));
    if (forever.length) {
      add("expiry", tx("Administrator tokens expire"), "warn", txn("{n} never expires", "{n} never expire", forever.length, { n: num(forever.length) }), fewNames(forever.map((t) => t.id)),
        { title: tx("Replace them with tokens that expire"), text: tx("Create a replacement with an expiry, move its clients, then revoke the old token."), action: { label: tx("Open Access"), section: "access" } });
    } else add("expiry", tx("Administrator tokens expire"), "ok", tx("Yes"), tx("Every managed administrator token has an expiry"));
  }
  // Audit.
  const auditAction = auditKey ? { label: tx("Open the audit log"), section: auditKey } : null;
  if (!audit) unknown("audit", tx("Audit log"), tx("The audit log could not be read"));
  else if (audit.tampered > 0 || audit.dropped > 0) {
    const tampered = audit.tampered > 0;
    add("audit", tx("Audit log"), tampered ? "bad" : "warn", tx("Attention"),
      [tx("Dropped events: {n}", { n: num(audit.dropped || 0) }), "tampered" in audit ? tx("Mismatching entries in the newest file read: {n}", { n: num(audit.tampered || 0) }) : null].filter(Boolean).join(" · "),
      tampered ? { title: tx("Audit entries do not match their checksum"), text: tx("Someone or something changed the audit files. Keep a copy and investigate."), action: auditAction }
        : { title: tx("Audit events were dropped"), text: tx("The audit log could not keep up or could not be written. Check the free disk of the data directory."), action: auditAction });
  } else add("audit", tx("Audit log"), "ok", tx("On"), tx("Each entry carries a checksum; entries that no longer match it are reported as tampered."));
  // Data at rest.
  const backupsKey = sectionOf("backups");
  if (f.backups) add("backups", tx("Backups"), "ok", tx("On"), backupsKey ? ui.link(backupsKey, "", tx("Backup and recovery")) : null);
  else add("backups", tx("Backups"), "warn", tx("Off"), tx("Not configured"), { title: tx("Configure backups"), text: tx("Without --backup-dir, a lost disk loses the data.") });
  if (f.encrypted_backups) {
    add("encryption", tx("Backup and archive encryption"), "ok", tx("On"),
      `XChaCha20-Poly1305${enc?.key_id ? " · " + tx("key {id}", { id: enc.key_id }) : ""}${enc?.keys > 1 ? " · " + txn("{n} older key for reading", "{n} older keys for reading", enc.keys - 1) : ""}`);
  } else if (!f.backups) add("encryption", tx("Backup and archive encryption"), "off", tx("Off"), tx("No backups are configured either"));
  else {
    add("encryption", tx("Backup and archive encryption"), "warn", tx("Off"), tx("Backups and archives are written unencrypted"),
      { title: tx("Encrypt backups and archives"), text: tx("Create a key with latticelog-server keygen and start with --encryption-key-file.") });
  }
  if (f.encryption_at_rest) add("live", tx("Encryption of live data"), "ok", tx("On"), tx("Each frame of a segment and each block index is sealed with its namespace's data key (XChaCha20-Poly1305)."));
  else add("live", tx("Encryption of live data"), "info", tx("Off"), tx("Segments and indexes are stored unencrypted."),
    { title: tx("Encrypt live data"), text: tx("Start the server with --encrypt-data and a key provider, then migrate existing segments with latticelog-server admin keys migrate.") });
  if (f.remote_backups) add("remote", tx("Copy off this machine"), "ok", tx("On"), o?.storage?.remote?.target ? h("span", { class: "mono", text: o.storage.remote.target }) : tx("S3-compatible storage"));
  else if (!f.backups) add("remote", tx("Copy off this machine"), "off", tx("Off"), tx("No backups are configured either"));
  else {
    add("remote", tx("Copy off this machine"), "warn", tx("Off"), tx("A disk or machine loss also loses the backups"),
      { title: tx("Keep a copy off this machine"), text: tx("Start the server with --remote-backup to upload every verified backup.") });
  }
  // Namespaces.
  if (!settings) unknown("explicit", tx("Only namespaces created by an administrator"), tx("The settings could not be read"));
  else if (settings.require_explicit_namespaces) add("explicit", tx("Only namespaces created by an administrator"), "ok", tx("On"), tx("Records for unknown namespaces are refused"));
  else {
    add("explicit", tx("Only namespaces created by an administrator"), "info", tx("Off"), tx("Any token with ingest on * creates a namespace by sending to it"),
      { title: tx("Consider accepting records only for namespaces created here"), text: tx("A misconfigured producer otherwise creates namespaces by mistake."),
        action: adm.me.global ? { label: tx("Open the settings"), run: () => { chooseTab(SEC_TABS, "settings"); renderAdmin(true); } } : null });
  }
  unknown("metrics", tx("Anonymous metrics (/metrics)"), tx("The server does not report whether --metrics-anonymous is set"));
  const RANK = { bad: 0, warn: 1, info: 2, unknown: 3, off: 4, ok: 5 };
  return list.sort((a, b) => RANK[a.tone] - RANK[b.tone]);
}

/** A control's fix: what to do, why, and the one action that leads there. */
function fixCell(c) {
  if (!c.fix) return h("span", { class: "muted", text: "–" });
  const a = c.fix.action;
  return h("div", {}, h("strong", { text: c.fix.title }), h("span", { class: "sub", text: c.fix.text }),
    a ? (a.section ? ui.link(a.section, a.arg || "", a.label) : h("button", { type: "button", class: "small", onclick: a.run }, a.label)) : null);
}

function controlsTable(rows, withFix) {
  return h("div", { class: "adm-scroll" }, h("table", { class: "adm-grid-table adm-matrix" },
    h("caption", { class: "sr-only", text: tx("Protection controls") }),
    h("thead", {}, h("tr", {}, ...[tx("Control"), tx("State"), withFix ? tx("What to do") : null].filter(Boolean).map((t) => h("th", { scope: "col", text: t })))),
    h("tbody", {}, ...rows.map((c) => h("tr", {}, h("td", { text: c.label }),
      h("td", { class: "wrap" }, c.chip, c.detail ? h("span", { class: "sub" }, c.detail instanceof Node ? c.detail : String(c.detail)) : null),
      withFix ? h("td", { class: "wrap" }, fixCell(c)) : null)))));
}

/** The menu badge: controls in a bad state (whole server only), refreshed at most once a minute. */
function securityBadge() {
  if (!adm.me?.global) return null;
  if (!PROT.secBusy && Date.now() - PROT.secAt > BADGE_MS && adm.section !== "security") {
    PROT.secBusy = true;
    Promise.allSettled([adminApi("GET", "/v1/admin/overview"), adminApi("GET", "/v1/admin/audit", { limit: 1 })]).then(([ov, au]) => {
      if (ov.status === "fulfilled") PROT.secBad = securityControls(ov.value, null, au.status === "fulfilled" ? au.value : null, null).filter((c) => c.tone === "bad").length;
    }).finally(() => { PROT.secAt = Date.now(); PROT.secBusy = false; drawNav(); });
  }
  const n = PROT.secBad;
  return n ? { n, tone: "bad", title: txn("{n} security control is in a bad state", "{n} security controls are in a bad state", n, { n: num(n) }) } : null;
}

const STARTUP_ONLY = [
  ["--data", tx("Data directory")], ["--tokens", tx("Tokens file")], ["--listen", tx("Listen address")],
  ["--cert", tx("TLS certificate (PKCS#12; password in LATTICELOG_CERT_PASSWORD)")], ["--allow-insecure-http", tx("Plain HTTP on a remote listener")],
  ["--backup-dir", tx("Backup directory")], ["--archive-dir", tx("Archive directory")], ["--encryption-key-file", tx("Encryption key file")],
  ["--remote-backup", tx("Remote backup target")], ["--replicate-to / --replica", tx("Replication")], ["--replicated-ack-timeout", tx("Replicated acknowledgement timeout")],
  ["--metrics-anonymous", tx("Anonymous access to /metrics")],
];

function settingsPanel(settings) {
  if (!settings) return ui.panel(tx("Server settings"), {}, ui.empty({ kind: "error", title: tx("The settings could not be read") }));
  const editable = adm.me.global;
  const explicit = ui.check(SETTING_LABEL.require_explicit_namespaces, settings.require_explicit_namespaces, { disabled: !editable });
  const age = ui.input({ value: settings.default_retention?.max_age || "", placeholder: tx("e.g. 30d"), class: "mono", disabled: !editable });
  const mb = ui.input({ type: "number", min: "1", step: "1", value: settings.default_retention?.max_mb ?? "", disabled: !editable });
  const archive = ui.check(tx("Archive segments before removing them"), !!settings.default_retention?.archive, { disabled: !editable || !adm.me.features.archive });
  const minFree = ui.input({ type: "number", min: "0", step: "1", value: settings.min_free_mb ?? "", placeholder: tx("no alert"), disabled: !editable });
  const trash = ui.input({ type: "number", min: "0", max: "3650", step: "1", value: settings.trash_days, disabled: !editable });
  const jobs = ui.input({ type: "number", min: "1", max: "8", step: "1", value: settings.max_concurrent_jobs, disabled: !editable });
  const fAge = ui.field(tx("Remove sealed segments older than"), age, { hint: tx("A duration: 12h, 30d, 2w. Empty: no age limit.") });
  const fMb = ui.field(tx("Remove the oldest sealed segments above (MB)"), mb, { hint: tx("Empty: no size limit.") });
  const fMin = ui.field(SETTING_LABEL.min_free_mb, minFree, { hint: tx("Raises an alert; nothing is deleted for it. Empty: no alert.") });
  const fTrash = ui.field(SETTING_LABEL.trash_days, trash, { hint: tx("0 to 3650. The purge-trash job removes namespaces older than this.") });
  const fJobs = ui.field(SETTING_LABEL.max_concurrent_jobs, jobs, { hint: tx("1 to 8. More runs jobs sooner but competes with ingestion for disk.") });

  /** The full settings object as it would be saved (PUT replaces the whole object), or the field errors. */
  function collect() {
    for (const fl of [fAge, fMb, fMin, fTrash, fJobs]) fl.setError("");
    const errors = [];
    const int = (fl, input, lo, hi, optional) => {
      const v = input.value.trim();
      if (!v && optional) return null;
      const n = Number(v);
      if (!v || !Number.isInteger(n) || n < lo || (hi !== undefined && n > hi)) { fl.setError(hi !== undefined ? tx("A whole number from {lo} to {hi}", { lo, hi }) : tx("A whole number of at least {lo}", { lo })); errors.push(fl); return undefined; }
      return n;
    };
    const maxAge = age.value.trim();
    if (maxAge && !validDuration(maxAge)) { fAge.setError(tx("Give a duration such as 12h, 30d or 2w")); errors.push(fAge); }
    const maxMb = int(fMb, mb, 1, undefined, true);
    const next = {
      ...settings,
      require_explicit_namespaces: explicit.input.checked,
      default_retention: maxAge || maxMb ? { ...(maxAge ? { max_age: maxAge } : {}), ...(maxMb ? { max_mb: maxMb } : {}), archive: archive.input.checked } : null,
      min_free_mb: int(fMin, minFree, 0, undefined, true),
      trash_days: int(fTrash, trash, 0, 3650),
      max_concurrent_jobs: int(fJobs, jobs, 1, 8),
    };
    return errors.length ? { errors } : { next };
  }

  const save = h("button", { type: "button", class: "primary", disabled: !editable }, tx("Review changes…"));
  save.addEventListener("click", () => {
    const { next, errors } = collect();
    if (errors) { errors[0].querySelector("input")?.focus(); return; }
    const changed = Object.keys(SETTING_LABEL).filter((k) => JSON.stringify(settings[k] ?? null) !== JSON.stringify(next[k] ?? null));
    if (!changed.length) { toast(tx("Nothing changed")); return; }
    const go_ = h("button", { type: "button", class: "primary" }, tx("Save settings"));
    const d = ui.dialog(tx("Save server settings"), h("div", { class: "adm-form" },
      h("p", { text: tx("These settings apply to the whole server at once. Only these fields change:") }),
      h("table", { class: "adm-grid-table" },
        h("thead", {}, h("tr", {}, h("th", { scope: "col", text: tx("Setting") }), h("th", { scope: "col", text: tx("Now") }), h("th", { scope: "col", text: tx("After saving") }))),
        h("tbody", {}, ...changed.map((k) => h("tr", {}, h("td", { text: SETTING_LABEL[k] }), h("td", { text: settingText(k, settings[k]) }), h("td", { text: settingText(k, next[k]) })))))),
    [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Cancel")), go_]);
    go_.addEventListener("click", once(go_, async () => { const r = await act(tx("Settings saved"), () => adminApi("PUT", "/v1/admin/settings", {}, next)); if (r) d.close(); }));
  });

  return ui.panel(tx("Server settings"), { note: editable ? tx("Applied at once, no restart") : null },
    editable ? null : ui.notice("info", tx("Read only"), tx("Only an administrator of every namespace can change server settings.")),
    h("div", { class: "adm-form" },
      fieldset(tx("Namespaces"), explicit, h("p", { class: "muted small", text: tx("On: producers can only send to namespaces an administrator created. Off: sending to a new name creates it.") })),
      fieldset(tx("Default retention"), h("p", { class: "muted small", text: tx("Applied by the retention job to namespaces without their own policy. Both empty: keep everything.") }),
        h("div", { class: "adm-form-grid" }, fAge, fMb), archive),
      h("div", { class: "adm-form-grid" }, fMin, fTrash, fJobs),
      editable ? h("div", { class: "row-end" }, save) : null));
}

async function renderSecurity() {
  const [ov, st, au, tk] = await Promise.allSettled([adminApi("GET", "/v1/admin/overview"), adminApi("GET", "/v1/admin/settings"),
    adminApi("GET", "/v1/admin/audit", { limit: 1 }), adminApi("GET", "/v1/admin/tokens")]);
  const val = (r) => (r.status === "fulfilled" ? r.value : null);
  const o = val(ov); const settings = val(st); const audit = val(au); const tokens = val(tk)?.tokens || null;
  const controls = securityControls(o, settings, audit, tokens);
  const bad = controls.filter((c) => c.tone === "bad");
  const warn = controls.filter((c) => c.tone === "warn");
  if (adm.me.global && o) { PROT.secBad = bad.length; PROT.secAt = Date.now(); }
  const open = controls.filter((c) => c.tone !== "ok");
  const fine = controls.filter((c) => c.tone === "ok");
  const strip = ui.attention([...bad, ...warn].map((c) => ({ tone: c.tone, title: c.label, text: c.fix?.title, action: c.fix?.action || null })),
    { ok: tx("Transport, tokens, audit log, backups and their encryption were checked.") });
  const auditKey = sectionOf("activity", "audit");
  return ui.page({ title: tx("Security"), scope: adm.me.global ? "server" : "mine",
    intro: tx("Which protections this server has on, computed from what it reports."),
    more: tx("Startup options change only with a restart.") },
  strip,
  ui.tabs({ id: SEC_TABS, tabs: [
    { key: "controls", label: tx("Controls"), count: bad.length + warn.length, tone: bad.length ? "bad" : "warn", render: () => ui.panel("", { actions: auditKey ? [ui.link(auditKey, "", tx("Open the audit log"))] : [] },
      open.length ? controlsTable(open, true) : null,
      fine.length ? ui.fold(txn("{n} control in order", "{n} controls in order", fine.length, { n: num(fine.length) }), controlsTable(fine, false)) : null) },
    { key: "settings", label: tx("Settings"), render: () => settingsPanel(settings) },
    { key: "startup", label: tx("Startup options"), render: () => ui.panel(tx("Set only at startup"), { note: tx("Not editable here: change the command line or environment and restart") },
      ui.kv(STARTUP_ONLY.map(([flag, what]) => [what, codeText(flag)]))) },
  ] }));
}

ADMIN.section({ key: "security", group: "protection", label: tx("Security"), icon: "lock", hotkey: "y", render: renderSecurity, badge: securityBadge });

// ------------------------------------------------------------------ access

const expiresSoon = (t) => t.state === "active" && t.expires && toMs(t.expires) - Date.now() < WEEK_MS;

/** Loads the token list for the menu badge, at most every five minutes. */
function tokensForBadge() {
  if (PROT.tokensBusy || Date.now() - PROT.tokensAt < 300_000) return;
  PROT.tokensBusy = true;
  adminApi("GET", "/v1/admin/tokens").then((d) => { PROT.tokens = d.tokens || []; }, () => {})
    .finally(() => { PROT.tokensAt = Date.now(); PROT.tokensBusy = false; drawNav(); });
}

function accessBadge() {
  tokensForBadge();
  const n = (PROT.tokens || []).filter(expiresSoon).length;
  return n ? { n, tone: "warn", title: txn("{n} token expires within 7 days", "{n} tokens expire within 7 days", n) } : null;
}

const SCOPE_VERB = { read: tx("read records"), ingest: tx("send records"), admin: tx("administer"), replicate: tx("replicate") };
const PROFILES = [
  ["ingest", tx("Ingest for one service"), tx("Sends records to one namespace; nothing else"), ["ingest"]],
  ["read", tx("Read-only"), tx("Searches and reads records"), ["read"]],
  ["nsadmin", tx("Namespace administrator"), tx("Administers and reads the chosen namespaces"), ["read", "admin"]],
  ["custom", tx("Custom"), tx("Choose the scopes yourself"), null],
];
const EXPIRY = [["7d", tx("7 days")], ["30d", tx("30 days")], ["90d", tx("90 days")], ["365d", tx("1 year")], ["never", tx("Never")]];

/** Chips with an input to add values: namespaces or producers. */
function chipInput({ values, suggestions = [], validate, placeholder, label, onchange }) {
  const list = `dl${Math.random().toString(36).slice(2, 8)}`;
  const chips = h("div", { class: "adm-chips" });
  const input = ui.input({ placeholder, list, class: "mono" });
  const add = h("button", { type: "button", class: "small" }, tx("Add"));
  const wrap = h("div", { class: "adm-form" }, chips, h("div", { class: "adm-table-bar" }, input, add), h("datalist", { id: list }, ...suggestions.map((s) => h("option", { value: s }))));
  wrap.values = [...values];
  const draw = () => chips.replaceChildren(...wrap.values.map((v) => h("span", { class: "adm-chip" }, v,
    h("button", { type: "button", "aria-label": tx("Remove {value}", { value: v }), onclick: () => { wrap.values = wrap.values.filter((x) => x !== v); draw(); onchange?.(); } }, "×"))));
  const push = () => {
    const v = input.value.trim();
    if (!v) return;
    const err = validate?.(v);
    if (err) { wrap.onerror?.(err); return; }
    if (!wrap.values.includes(v)) wrap.values.push(v);
    input.value = ""; wrap.onerror?.(""); draw(); onchange?.();
  };
  wrap.flush = push;
  add.addEventListener("click", push);
  input.addEventListener("keydown", (ev) => { if (ev.key === "Enter") { ev.preventDefault(); push(); } });
  input.addEventListener("change", () => { if (suggestions.includes(input.value.trim())) push(); });
  input.setAttribute("aria-label", label);
  draw();
  return wrap;
}

/** The create form; `from` (a token) fills it with that token's access, to replace it with a new token that expires. */
function createTokenDrawer(namespaces, from = null) {
  const me = adm.me;
  const anyProducer = (me.producers || ["*"]).includes("*");
  const st = from
    ? { profile: "custom", scopes: new Set((from.scopes || []).filter((s) => s !== "replicate" && me.scopes.includes(s))), expiry: "90d" }
    : { profile: "ingest", scopes: new Set(["ingest"]), expiry: "90d" };
  const scopeBoxes = ["read", "ingest", "admin"].map((s) => {
    const c = ui.check(s, st.scopes.has(s), { disabled: !me.scopes.includes(s) });
    c.input.addEventListener("change", () => { if (c.input.checked) st.scopes.add(s); else st.scopes.delete(s); st.profile = "custom"; profiles.forEach((p) => { p.input.checked = p.input.value === "custom"; }); preview(); });
    c.scope = s;
    if (!me.scopes.includes(s)) c.title = tx("Your token does not have this scope, so it cannot grant it");
    return c;
  });
  const profiles = PROFILES.map(([key, label, desc, scopes]) => option("tok-profile", key, label, desc, key === st.profile, () => {
    st.profile = key;
    if (scopes) { st.scopes = new Set(scopes.filter((s) => me.scopes.includes(s))); scopeBoxes.forEach((c) => { c.input.checked = st.scopes.has(c.scope); }); }
    preview();
  }));
  const nsSuggest = me.global ? [...namespaces, "*"] : me.namespaces.filter((n) => n !== "*");
  const nsErr = h("span", { class: "field-error", role: "alert" });
  const nsStart = from ? (from.namespaces || []).filter((n) => me.global || (n !== "*" && me.namespaces.includes(n))) : !me.global && me.namespaces.length === 1 ? [me.namespaces[0]] : [];
  const nsChips = chipInput({ values: nsStart, suggestions: nsSuggest, label: tx("Add a namespace"), placeholder: "acme/web/prod",
    validate: (v) => (v === "*" ? (me.global ? "" : tx("Only an administrator of every namespace can grant *"))
      : !validNs(v) ? tx("Not a valid namespace name") : !me.global && !me.namespaces.includes(v) ? tx("Your token cannot grant {ns}", { ns: v }) : ""),
    onchange: () => preview() });
  nsChips.onerror = (e) => { nsErr.textContent = e; };
  const starWarn = ui.notice("warn", tx("Every namespace"), tx("* reaches every namespace, including ones created later, and with admin it can manage the whole server. Prefer listing namespaces."));
  const prodErr = h("span", { class: "field-error", role: "alert" });
  const prodChips = chipInput({ values: from ? (from.producers || []).filter((p) => p !== "*") : [], suggestions: anyProducer ? [] : me.producers, label: tx("Add a producer"), placeholder: "web-01",
    validate: (v) => (v.length > 128 ? tx("At most 128 characters") : !anyProducer && !me.producers.some((p) => p.toLowerCase() === v.toLowerCase()) ? tx("Your token cannot grant this producer") : ""),
    onchange: () => preview() });
  prodChips.onerror = (e) => { prodErr.textContent = e; };
  const rate = ui.input({ type: "number", min: "0", step: "any", placeholder: tx("unlimited"), value: from?.records_per_second > 0 ? String(from.records_per_second) : "" });
  const rateField = ui.field(tx("Records per second"), rate, { hint: tx("Empty or 0: no limit. A rate-limited token can only grant a lower, non-zero rate.") });
  rate.addEventListener("input", () => preview());
  // A token that expires cannot grant a longer lifetime than its own.
  const myEnd = me.expires ? toMs(me.expires) : Infinity;
  const expiries = EXPIRY.filter(([v]) => (v === "never" ? myEnd === Infinity : Date.now() + durationSeconds(v) * 1000 <= myEnd));
  if (!expiries.some(([v]) => v === st.expiry)) st.expiry = expiries[0]?.[0] || "";
  const neverWarn = ui.notice("warn", tx("This token never expires"), tx("A leaked secret keeps working until someone revokes it. Prefer an expiry and rotate before it."));
  const expiry = ui.segmented(expiries, st.expiry, (v) => { st.expiry = v; preview(); }, tx("Expires"));
  const descr = ui.input({ maxlength: "200", placeholder: tx("What uses it, e.g. checkout service in production"), value: from?.description || "" });
  const descrField = ui.field(tx("Description"), descr, { hint: tx("Up to 200 characters. Shown in this list and the audit log.") });
  descr.addEventListener("input", () => preview());
  const sentence = h("p", { "aria-live": "polite" });
  const formErr = h("div", { "aria-live": "polite" });

  function preview() {
    const scopes = [...st.scopes];
    const nss = nsChips.values;
    const r = Number(rate.value);
    starWarn.hidden = !nss.includes("*");
    neverWarn.hidden = st.expiry !== "never";
    if (!scopes.length || !nss.length) { sentence.textContent = tx("Choose at least one scope and one namespace."); return; }
    const where = nss.includes("*") ? tx("every namespace, including ones created later") : nss.join(", ");
    const end = st.expiry && st.expiry !== "never" ? fmtFull(Date.now() + durationSeconds(st.expiry) * 1000) : "";
    sentence.textContent = [
      tx("This token can {what} in {where}", { what: scopes.map((s) => SCOPE_VERB[s] || s).join(", "), where }),
      prodChips.values.length ? tx("only as producers {list}", { list: prodChips.values.join(", ") }) : tx("as any producer"),
      r > 0 ? tx("at up to {n} records per second", { n: num(r) }) : tx("with no rate limit"),
    ].join(", ") + ". " + (end ? tx("It expires on {when}.", { when: end }) : tx("It never expires."));
  }

  const create = h("button", { type: "button", class: "primary" }, tx("Create token"));
  const d = ui.drawer(from ? tx("Replace {id}", { id: from.id }) : tx("Create a token"), h("div", { class: "adm-form" },
    from ? ui.notice("info", tx("Same access as {id}", { id: from.id }), tx("Give the new token an expiry, move the clients of {id} to it, then revoke {id}.", { id: from.id })) : null,
    fieldset(tx("Profile"), ...profiles),
    fieldset(tx("Scopes"), h("div", { class: "adm-chips" }, ...scopeBoxes)),
    fieldset(tx("Namespaces"), nsChips, nsErr, starWarn,
      h("p", { class: "muted small", text: me.global ? tx("A token never reaches further than yours.") : tx("You can grant only the namespaces your token administers: {list}", { list: me.namespaces.join(", ") }) })),
    fieldset(tx("Producers"), prodChips, prodErr, h("p", { class: "muted small", text: anyProducer ? tx("Empty: any producer name. Listed: records must carry one of these producer names.") : tx("Your token is limited to some producers; choose among them.") })),
    h("div", { class: "adm-form-grid" }, rateField, ui.field(tx("Expires"), expiry, { hint: me.expires ? tx("Not later than your own token ({when})", { when: fmtFull(myEnd) }) : "" })),
    neverWarn, descrField,
    ui.panel(tx("Effective access"), {}, sentence), formErr),
  [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Cancel")), create], { wide: true });
  preview();

  create.addEventListener("click", once(create, async () => {
    formErr.replaceChildren();
    nsChips.flush(); prodChips.flush();
    rateField.setError(""); descrField.setError("");
    const problems = [];
    if (!st.scopes.size) problems.push(tx("Choose at least one scope."));
    if (!nsChips.values.length) problems.push(tx("Add at least one namespace."));
    const r = rate.value.trim() ? Number(rate.value) : 0;
    if (!Number.isFinite(r) || r < 0) { rateField.setError(tx("Zero (no limit) or a positive number")); problems.push(tx("Fix the rate.")); }
    if (descr.value.length > 200) { descrField.setError(tx("At most 200 characters")); problems.push(tx("Shorten the description.")); }
    if (!st.expiry) problems.push(tx("Your token expires too soon to grant any of these lifetimes."));
    if (problems.length) { formErr.replaceChildren(ui.notice("bad", tx("The token cannot be created yet"), problems.join(" "))); return; }
    const body = { scopes: [...st.scopes], namespaces: nsChips.values };
    if (prodChips.values.length) body.producers = prodChips.values;
    if (r > 0) body.records_per_second = r;
    if (st.expiry !== "never") body.expires_in = st.expiry;
    if (descr.value.trim()) body.description = descr.value.trim();
    let res;
    try { res = await ui.track(tx("Create a token"), adminApi("POST", "/v1/admin/tokens", {}, body)); } catch (err) {
      formErr.replaceChildren(ui.notice("bad", tx("The server refused the token"), err.message)); return;
    }
    d.close();
    PROT.tokensAt = 0;
    toast(tx("Token created"));
    showTokenSecret(tx("Copy the new token now"), res, []);
    renderAdmin(true);
  }));
}

/** The secret of a new or rotated token, shown once; the response object is not kept. */
function showTokenSecret(title, res, extra) {
  ui.secret(title, res.token, [
    ui.notice("warn", tx("Shown only now"), tx("This is the only time the token is shown. LatticeLog keeps only its SHA-256.")),
    ui.kv([[tx("Token"), h("span", { class: "mono", text: res.id })], [tx("Scopes"), (res.scopes || []).join(", ")],
      [tx("Namespaces"), h("span", { class: "mono", text: (res.namespaces || []).join(", ") })], [tx("Expires"), res.expires ? ui.time(res.expires) : tx("never")], ...extra]),
  ]);
}

function rotateDialog(t) {
  const st = { mode: "now", grace: "24h" };
  const explain = h("ul", { class: "impact" });
  const expMs = t.expires ? toMs(t.expires) : Infinity;
  const graceSeg = ui.segmented([["1h", tx("1 hour")], ["24h", tx("24 hours")], ["7d", tx("7 days")]], st.grace, (v) => { st.grace = v; draw(); }, tx("Grace period"));
  const draw = () => {
    graceSeg.hidden = st.mode !== "grace";
    const end = st.mode === "grace" ? Math.min(expMs, Date.now() + durationSeconds(st.grace) * 1000) : Date.now();
    explain.replaceChildren(
      h("li", { text: tx("A new token with a new secret and the same scopes, namespaces, producers, rate and expiry is created.") }),
      st.mode === "now"
        ? h("li", { text: tx("{id} is revoked now: every client still using it is refused at once.", { id: t.id }) })
        : h("li", { text: tx("{id} keeps working until {when}, then stops. Move every client to the new secret before then.", { id: t.id, when: fmtFull(end) }) }),
      st.mode === "grace" && expMs < Date.now() + durationSeconds(st.grace) * 1000 ? h("li", { text: tx("Its own expiry comes first, so it ends then.") }) : null,
      h("li", { text: tx("The new secret is shown once.") }));
  };
  const modes = fieldset(tx("When the old secret stops"),
    option("rot-mode", "now", tx("Immediately (the old token stops now)"), tx("For a secret that leaked, or when every client can be updated at once."), true, (v) => { st.mode = v; draw(); }),
    option("rot-mode", "grace", tx("With a grace period"), tx("Both secrets work for a while, so clients can be moved without downtime."), false, (v) => { st.mode = v; draw(); }),
    graceSeg);
  draw();
  const go_ = h("button", { type: "button", class: "primary" }, tx("Rotate"));
  const d = ui.dialog(tx("Rotate token"), h("div", { class: "adm-form" },
    ui.kv([[tx("Token"), h("span", { class: "mono", text: t.id })], [tx("Description"), t.description || null]]), modes,
    h("div", {}, h("span", { class: "muted small", text: tx("What happens") }), explain)),
  [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Cancel")), go_]);
  go_.addEventListener("click", once(go_, async () => {
    let res;
    try {
      res = await ui.track(tx("Rotate {id}", { id: t.id }), adminApi("POST", `/v1/admin/tokens/${encodeURIComponent(t.id)}/rotate`, {}, st.mode === "grace" ? { grace: st.grace } : {}));
    } catch (err) { toast(tx("{action} failed: {error}", { action: tx("Rotate token"), error: err.message })); return; }
    d.close();
    PROT.tokensAt = 0;
    toast(tx("Token rotated"));
    showTokenSecret(tx("Copy the new token now"), res, res.previous ? [[tx("Previous token"), h("span", {}, h("span", { class: "mono", text: res.previous.id }), " ",
      toMs(res.previous.ends) <= Date.now() + 1000 ? ui.status("off", tx("stopped now")) : h("span", {}, tx("works until"), " ", ui.time(res.previous.ends)))]] : []);
    renderAdmin(true);
  }));
}

function revokeToken(t) {
  ui.confirm({
    title: tx("Revoke token"), resource: t.id, typed: t.id, verb: tx("Revoke"),
    impact: [tx("Every client using this token is refused at once."), tx("This cannot be undone: a revoked token cannot be restored or rotated."),
      tx("To replace it without downtime, rotate it with a grace period instead.")],
    run: async () => { const r = await act(tx("Token revoked"), () => adminApi("POST", `/v1/admin/tokens/${encodeURIComponent(t.id)}/revoke`)); if (r) PROT.tokensAt = 0; },
  });
}

function tokenDrawer(t, lastUsedSince) {
  const file = t.source === "file";
  const actions = [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Close"))];
  if (!file && t.state === "active") {
    actions.push(h("button", { type: "button", onclick: () => { d.close(); rotateDialog(t); } }, tx("Rotate…")),
      h("button", { type: "button", class: "danger", onclick: () => { d.close(); revokeToken(t); } }, tx("Revoke…")));
  }
  const d = ui.drawer(tx("Token {id}", { id: t.id }), h("div", { class: "adm-form" },
    file ? ui.notice("info", tx("Defined in the tokens file"), tx("This token is read from the tokens file given with --tokens. Change or remove it there and restart the server; it cannot be rotated or revoked here.")) : null,
    ui.kv([
      [tx("Token"), h("span", { class: "mono", text: t.id }), ui.copy(t.id)],
      [tx("State"), tokenState(t)],
      [tx("Source"), file ? tx("tokens file") : tx("managed")],
      [tx("Description"), t.description || t.note || null],
      [tx("Scopes"), (t.scopes || []).join(", ")],
      [tx("Namespaces"), h("span", { class: "mono", text: (t.namespaces || []).join(", ") })],
      [tx("Producers"), h("span", { class: "mono", text: (t.producers || []).join(", ") })],
      [tx("Records per second"), rateText(t.records_per_second)],
      [tx("Created"), t.created ? ui.time(t.created) : null],
      [tx("Created by"), t.created_by ? h("span", { class: "mono", text: t.created_by }) : null],
      [tx("Rotated from"), t.rotated_from ? h("span", { class: "mono", text: t.rotated_from }) : null],
      [tx("Expires"), file ? null : t.expires ? ui.time(t.expires) : tx("never")],
      [tx("Revoked"), t.revoked ? ui.time(t.revoked) : null],
      ["last_used" in t ? tx("Last used") : null, "last_used" in t ? lastUsedCell(t, lastUsedSince) : null],
    ].filter((r) => r[0]))), actions, {});
}

const rateText = (r) => (r > 0 ? tx("{n} records per second", { n: num(r) }) : tx("unlimited"));
const STATE_TONE = { active: "ok", expired: "warn", revoked: "bad" };
const tokenState = (t) => ui.status(STATE_TONE[t.state] || "unknown", t.state === "active" ? tx("active") : t.state === "expired" ? tx("expired") : t.state === "revoked" ? tx("revoked") : t.state);
const lastUsedCell = (t, since) => (t.last_used ? ui.time(t.last_used)
  : h("span", { class: "muted", title: since ? tx("Use is tracked in memory since the server started ({when})", { when: fmtFull(toMs(since)) }) : null, text: tx("not since start") }));

/** What a token reaches in a few words: "read · ingest on 2 namespaces". */
function accessText(t) {
  const ns = t.namespaces || [];
  const where = ns.includes("*") ? tx("every namespace") : ns.length === 1 ? ns[0] : txn("{n} namespace", "{n} namespaces", ns.length, { n: num(ns.length) });
  return tx("{scopes} on {where}", { scopes: (t.scopes || []).join(" · "), where });
}

async function renderAccess() {
  const [tkRes, nsRes] = await Promise.allSettled([adminApi("GET", "/v1/admin/tokens"), adminApi("GET", "/v1/admin/namespaces")]);
  if (tkRes.status === "rejected") throw tkRes.reason;
  const { tokens = [], last_used_since: since } = tkRes.value;
  PROT.tokens = tokens; PROT.tokensAt = Date.now();
  const namespaces = nsRes.status === "fulfilled" ? (nsRes.value.namespaces || []).filter((n) => n.state !== "deleted").map((n) => n.name) : [];
  const hasLastUsed = tokens.some((t) => "last_used" in t);
  const active = tokens.filter((t) => t.state === "active");
  const soon = tokens.filter(expiresSoon);
  const forever = active.filter((t) => t.source === "managed" && !t.expires && t.scopes?.includes("admin"));
  const unused = hasLastUsed ? active.filter((t) => !t.last_used) : [];
  const replace = (t) => ({ label: tx("Create a replacement…"), run: () => createTokenDrawer(namespaces, t) });
  const sinceText = since ? fmtFull(toMs(since)) : "";

  // The status strip: tokens about to stop, administrator tokens that never stop, tokens nobody used.
  const items = [];
  if (soon.length <= 3) {
    for (const t of soon) items.push({ tone: "warn", title: tx("{id} expires {when}", { id: t.id, when: ui.time(t.expires).textContent }),
      text: tx("Rotation keeps the expiry: create a replacement and move its clients."), action: replace(t) });
  } else {
    items.push({ tone: "warn", title: txn("{n} token expires within 7 days", "{n} tokens expire within 7 days", soon.length, { n: num(soon.length) }), text: fewNames(soon.map((t) => t.id)) });
  }
  if (forever.length <= 3) {
    for (const t of forever) items.push({ tone: "warn", title: tx("{id} administers and never expires", { id: t.id }),
      text: tx("Create a replacement with an expiry, move its clients, then revoke the old token."), action: replace(t) });
  } else {
    items.push({ tone: "warn", title: txn("{n} administrator token never expires", "{n} administrator tokens never expire", forever.length, { n: num(forever.length) }),
      text: `${fewNames(forever.map((t) => t.id))} · ${tx("Create a replacement with an expiry, move its clients, then revoke the old token.")}` });
  }
  if (unused.length) {
    items.push({ tone: "info", title: txn("{n} token not used since the server started", "{n} tokens not used since the server started", unused.length, { n: num(unused.length) }),
      text: fewNames(unused.map((t) => t.id)) });
  }

  const columns = [
    { key: "id", label: tx("Token"), cls: "mono", render: (t) => t.id },
    { key: "description", label: tx("Description"), render: (t) => (t.source === "file"
      ? h("span", { class: "muted", title: tx("Defined in the tokens file; change it there."), text: tx("tokens file") })
      : t.description ? h("span", { class: "truncate", title: t.description, text: t.description }) : "–") },
    { key: "access", label: tx("Access"), sort: (t) => accessText(t), render: (t) => h("span", { class: "truncate", title: `${(t.scopes || []).join(", ")} · ${(t.namespaces || []).join(", ")}`, text: accessText(t) }) },
    { key: "state", label: tx("State"), render: tokenState },
    { key: "expires", label: tx("Expires"), sort: (t) => (t.expires ? toMs(t.expires) : Infinity), render: (t) => (t.source === "file" ? "–" : !t.expires ? tx("never")
      : expiresSoon(t) ? ui.status("warn", ui.time(t.expires).textContent, { title: fmtFull(toMs(t.expires)) }) : ui.time(t.expires)) },
    hasLastUsed ? { key: "last_used", label: tx("Last used"), sort: (t) => t.last_used || "", render: (t) => lastUsedCell(t, since) } : null,
    { key: "producers", label: tx("Producers"), cls: "mono", optional: true, hidden: true, sort: (t) => (t.producers || []).join(","), render: (t) => { const s = (t.producers || []).join(", "); return h("span", { class: "truncate", title: s, text: s }); } },
    { key: "rate", label: tx("Rate"), num: true, optional: true, hidden: true, sort: (t) => t.records_per_second || Infinity, render: (t) => (t.records_per_second > 0 ? num(t.records_per_second) : tx("unlimited")) },
    { key: "source", label: tx("Source"), optional: true, hidden: true, render: (t) => (t.source === "file" ? tx("tokens file") : tx("managed")) },
    { key: "created", label: tx("Created"), optional: true, hidden: true, sort: (t) => t.created || "", render: (t) => ui.time(t.created) },
    { key: "created_by", label: tx("Created by"), cls: "mono", optional: true, hidden: true, render: (t) => t.created_by || "–" },
    { key: "rotated_from", label: tx("Rotated from"), cls: "mono", optional: true, hidden: true, render: (t) => t.rotated_from || "–" },
    { key: "actions", label: "", sort: false, cls: "actions", render: (t) => {
      const managedActive = t.source !== "file" && t.state === "active";
      return [managedActive ? h("button", { type: "button", class: "small", onclick: () => rotateDialog(t) }, tx("Rotate…")) : null,
        ui.menu([
          managedActive ? { label: tx("Revoke…"), danger: true, run: () => revokeToken(t) }
            : t.source === "file" ? { label: tx("Revoke…"), danger: true, disabled: tx("Change it in the tokens file and restart"), run: () => {} } : null,
          { label: tx("Details"), run: () => tokenDrawer(t, since) },
        ])].filter(Boolean);
    } },
  ].filter(Boolean);

  const createBtn = h("button", { type: "button", class: "primary", onclick: () => createTokenDrawer(namespaces) }, icon("plus"), " ", tx("Create token"));
  return ui.page({ title: tx("Access"), scope: adm.me.global ? "server" : "mine", actions: [createBtn],
    intro: tx("Tokens grant read, ingest or admin on namespaces; a token never grants more than the token that created it."),
    more: [tx("Managed tokens are stored as SHA-256 hashes; the secret is shown only when it is issued or rotated."),
      hasLastUsed && since ? tx("Last use is tracked in memory since {when}", { when: sinceText }) : null,
      tx("Your token: {id} ({scopes}) on {where}", { id: adm.me.id, scopes: adm.me.scopes.join(", "), where: adm.me.global ? tx("every namespace") : adm.me.namespaces.join(", ") })].filter(Boolean) },
  ui.attention(items, { ok: tx("No token expires within 7 days and every administrator token expires.") }),
  ui.table({
    id: "prot-tokens", rows: tokens, columns, pageSize: 25, caption: tx("Tokens"),
    search: (t) => [t.id, t.description, t.note, ...(t.scopes || []), ...(t.namespaces || []), ...(t.producers || []), t.created_by].filter(Boolean).join(" "),
    rowLabel: (t) => tx("Token {id}", { id: t.id }), onRow: (t) => tokenDrawer(t, since),
    empty: { kind: "none", title: tx("No tokens you can see"), text: tx("Create one with Create token.") },
    filters: [
      { key: "state", label: tx("State"), options: [["active", tx("active")], ["expired", tx("expired")], ["revoked", tx("revoked")]], test: (t, v) => t.state === v },
      { key: "source", label: tx("Source"), options: [["managed", tx("managed")], ["file", tx("tokens file")]], test: (t, v) => t.source === v },
      { key: "scope", label: tx("Scope"), options: [["read", "read"], ["ingest", "ingest"], ["admin", "admin"], ["replicate", "replicate"]], test: (t, v) => (t.scopes || []).includes(v) },
    ],
  }));
}

ADMIN.section({ key: "access", group: "protection", label: tx("Access"), icon: "key", hotkey: "a", render: renderAccess, badge: accessBadge });
}
