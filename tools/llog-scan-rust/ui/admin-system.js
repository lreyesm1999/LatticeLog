// LatticeLog console, administration: system sections (overview, alerts, activity, high availability). Loaded after
// admin.js and built on its components (ui.*, adminApi, act).
"use strict";

I18N.add({
  "With a witness, the primary writes only while it holds its lease, and the replica is promoted once that lease has run out. Without the witness nobody writes and nobody is promoted. See docs/operations/replication.md.": "Con un testigo, el primario solo escribe mientras tiene su arrendamiento, y la réplica se promueve cuando ese arrendamiento vence. Sin el testigo nadie escribe y nadie se promueve. Consulta docs/operations/replication.md.",
  "With the default acknowledgement, a failover loses what the replica had not received yet.": "Con la confirmación por defecto, una conmutación pierde lo que la réplica aún no había recibido.",
  "Manual promotion, or automatic with a third server as witness; epochs fence the old primary.": "Promoción manual, o automática con un tercer servidor como testigo; los epochs aíslan al primario antiguo.",
  "It is not a cluster: no quorum, one replica only.": "No es un clúster: sin quórum, una sola réplica.",
  "One primary copies every namespace and its configuration to one replica; a witness decides which one writes, and the replica takes over on its own.": "Un primario copia cada namespace y su configuración a una réplica; un testigo decide cuál escribe y la réplica toma el relevo por sí sola.",
  "Lease": "Arrendamiento",
  "Witness": "Testigo",
  "Held by this server": "En poder de este servidor",
  "Not held: writes are refused": "No vigente: se rechazan las escrituras",
  "Valid for": "Válido durante",
  "Last renewal": "Última renovación",
  "Automatic failover": "Conmutación automática",
  "Automatic promotions": "Promociones automáticas",
  "{ms} ms": "{ms} ms",
  "100 % is one core fully busy; this machine has {cores}. Measured every 10 seconds.": "100 % es un núcleo completamente ocupado; esta máquina tiene {cores}. Se mide cada 10 segundos.",
  "Acknowledge": "Reconocer",
  "Acknowledge this alert": "Reconocer esta alerta",
  "Acknowledged": "Reconocida",
  "Acknowledged or silenced": "Reconocidas o silenciadas",
  "Acknowledgement removed": "Reconocimiento quitado",
  "Acknowledge…": "Reconocer…",
  "Actions for this alert": "Acciones de esta alerta",
  "Active silences": "Silencios activos",
  "Alert": "Alerta",
  "Alert acknowledged": "Alerta reconocida",
  "Alert history": "Historial de alertas",
  "Alerts silenced": "Alertas silenciadas",
  "By": "Por",
  "CPU of the server process": "CPU del proceso del servidor",
  "Cleared": "Resuelta",
  "Conditions that need an administrator. Acknowledge one when someone is on it, or silence it for a while; both are kept in the history.": "Situaciones que necesitan a un administrador. Reconoce una cuando alguien se ocupa de ella, o silénciala durante un tiempo; ambas cosas quedan en el historial.",
  "Entries appear when an alert is raised or cleared, acknowledged or silenced.": "Aparecen entradas cuando una alerta se activa o se resuelve, se reconoce o se silencia.",
  "Every alert of this kind": "Todas las alertas de este tipo",
  "For how long": "Durante cuánto tiempo",
  "History": "Historial",
  "It stays listed, marked acknowledged, and stops counting as needing attention. When it clears the acknowledgement is forgotten: if it comes back, it needs attention again.": "Sigue en la lista, marcada como reconocida, y deja de contar como pendiente de atención. Cuando se resuelve, el reconocimiento se olvida: si vuelve, necesita atención otra vez.",
  "Memory of the server process": "Memoria del proceso del servidor",
  "Needs attention": "Necesitan atención",
  "No active silences": "No hay silencios activos",
  "No history yet": "Aún no hay historial",
  "None acknowledged or silenced": "Ninguna reconocida ni silenciada",
  "Note or reason": "Nota o motivo",
  "Nothing needs attention": "Nada necesita atención",
  "Only an administrator of every namespace can silence this alert": "Solo un administrador de todos los namespaces puede silenciar esta alerta",
  "Only this alert": "Solo esta alerta",
  "Optional: who is on it, a ticket, what is expected": "Opcional: quién se ocupa, un ticket, qué se espera",
  "Raised": "Activada",
  "Remove": "Quitar",
  "Remove the acknowledgement": "Quitar el reconocimiento",
  "Remove the silence": "Quitar el silencio",
  "Required; shown next to the silenced alert and kept in the history.": "Obligatorio; se muestra junto a la alerta silenciada y queda en el historial.",
  "Say why the alert is silenced": "Indica por qué se silencia la alerta",
  "Server over time": "El servidor en el tiempo",
  "Server process CPU": "CPU del proceso del servidor",
  "Silence": "Silenciar",
  "Silence alerts": "Silenciar alertas",
  "Silence an alert from its menu, for a while and with a reason.": "Silencia una alerta desde su menú, durante un tiempo y con un motivo.",
  "Silence ended": "Silencio terminado",
  "Silence removed": "Silencio quitado",
  "Silenced": "Silenciada",
  "Silenced alerts stay listed, marked silenced, but do not count as needing attention until the silence ends. The condition is still checked.": "Las alertas silenciadas siguen en la lista, marcadas como silenciadas, pero no cuentan como pendientes de atención hasta que termina el silencio. La condición se sigue comprobando.",
  "Silences": "Silencios",
  "Silence…": "Silenciar…",
  "The history could not be read": "No se pudo leer el historial",
  "The other alerts raised now are acknowledged or silenced.": "Las demás alertas activas ahora están reconocidas o silenciadas.",
  "The server checks its alerts every 30 seconds, also when nobody has the console open, and records when each is raised and cleared. \"Since\" is when this server process first saw it and starts again on restart.": "El servidor comprueba sus alertas cada 30 segundos, también cuando nadie tiene la consola abierta, y registra cuándo se activa y se resuelve cada una. \"Desde\" es cuando este proceso del servidor la vio por primera vez y vuelve a empezar al reiniciar.",
  "What to silence": "Qué silenciar",
  "When": "Cuándo",
  "Why: planned maintenance, a known issue, a ticket": "Por qué: mantenimiento planificado, un problema conocido, un ticket",
  "by {who}": "por {who}",
  "every {kind} alert": "toda alerta «{kind}»",
  "memory not measured on this system": "memoria no medida en este sistema",
  "the server": "el servidor",
  "until {when}": "hasta {when}",
  "{memory} of memory": "{memory} de memoria",
  "A newer primary replaced this server: it refuses ingestion and administrative changes.": "Un primario más nuevo reemplazó a este servidor: rechaza la ingesta y los cambios administrativos.",
  "A replica does not track the primary's connection: check the link on the primary.": "Una réplica no sigue la conexión del primario: revisa el enlace en el primario.",
  "A replica was promoted with epoch {epoch}, so this server refuses ingestion and administrative changes to avoid two primaries. It stays fenced across restarts.": "Se promovió una réplica con epoch {epoch}, así que este servidor rechaza la ingesta y los cambios administrativos para evitar dos primarios. Sigue aislado aunque se reinicie.",
  "A scheduled job did not finish. What it protects (backups, verification, retention) may be out of date.": "Un job programado no terminó. Lo que protege (backups, verificación, retención) puede estar desactualizado.",
  "A separate store with its own quota and retention.": "Un almacén separado con su propia cuota y retención.",
  "Accepted since start": "Aceptados desde el inicio",
  "Actions and requests": "Acciones y peticiones",
  "Activity": "Actividad",
  "Add a token with the replicate scope and namespaces [\"*\"] to the replica's tokens file (managed tokens cannot carry replicate).": "Añade un token con el ámbito replicate y namespaces [\"*\"] al archivo de tokens de la réplica (los tokens gestionados no pueden llevar replicate).",
  "address set with --replicate-to": "dirección fijada con --replicate-to",
  "Administrative actions": "Acciones administrativas",
  "After the first start, data/ha.json decides the role, not the flags.": "Tras el primer arranque, data/ha.json decide el rol, no las opciones.",
  "All alerts ({n})": "Todas las alertas ({n})",
  "and": "y",
  "Apply filters": "Aplicar filtros",
  "Apply retention, delete old data, or raise the storage quota on the namespace page.": "Aplica la retención, borra datos antiguos o sube la cuota de almacenamiento en la página del namespace.",
  "Asynchronous: lag is the number of records not yet on the replica": "Asíncrona: el retraso es el número de registros que aún no están en la réplica",
  "At 100 % of its quota the namespace refuses new records.": "Al 100 % de su cuota el namespace rechaza registros nuevos.",
  "Audit events dropped": "Eventos de auditoría perdidos",
  "audit log": "log de auditoría",
  "average over the last minute": "media del último minuto",
  "backups are possible but no backup job is scheduled": "los backups son posibles pero no hay ningún job de backup programado",
  "by {actor}": "por {actor}",
  "Check free space and write errors on the data disk. The counter is kept in memory and starts again at zero on restart.": "Revisa el espacio libre y los errores de escritura del disco de datos. El contador está en memoria y vuelve a cero al reiniciar.",
  "Check that the replica is reachable and accepts the replicate token, then watch the state under High availability.": "Comprueba que la réplica es accesible y acepta el token replicate, y sigue el estado en Alta disponibilidad.",
  "Check the data disk and the server log, then recover the namespace from its page.": "Revisa el disco de datos y el log del servidor, y recupera el namespace desde su página.",
  "Checksum mismatch": "El checksum no coincide",
  "Client address": "Dirección del cliente",
  "Clients that use this token are refused once it expires.": "Los clientes que usan este token serán rechazados cuando caduque.",
  "Component": "Componente",
  "Computed from this server's state": "Calculado a partir del estado de este servidor",
  "Control plane": "Plano de control",
  "Control plane not replicated": "Plano de control sin replicar",
  "control plane revision {revision} applied": "revisión {revision} del plano de control aplicada",
  "Copy the command": "Copiar el comando",
  "Damaged audit line": "Línea de auditoría dañada",
  "data disk": "disco de datos",
  "Enable backups": "Activar los backups",
  "epoch {epoch}": "epoch {epoch}",
  "Exact action, or a prefix ending with a dot (token.)": "Acción exacta, o un prefijo que termine en punto (token.)",
  "Failed": "Con fallos",
  "fenced": "aislado",
  "fenced by a newer primary": "aislado por un primario más nuevo",
  "fenced: a newer primary replaced this server": "aislado: un primario más nuevo reemplazó a este servidor",
  "File": "Archivo",
  "Files": "Archivos",
  "Filters": "Filtros",
  "Fix in {section}": "Resolver en {section}",
  "Free space: apply retention, move backups and archives off the data disk, or add capacity.": "Libera espacio: aplica la retención, saca los backups y archivos del disco de datos o añade capacidad.",
  "Getting started": "Primeros pasos",
  "Health": "Salud",
  "Health by component": "Salud por componente",
  "How to set it up": "Cómo configurarla",
  "If the old primary is still running and reachable by producers, both accept writes until it learns of the new epoch (split brain). Stop it or cut it off first.": "Si el primario antiguo sigue en marcha y los productores lo alcanzan, ambos aceptan escrituras hasta que conozca el nuevo epoch (split brain). Detenlo o aíslalo antes.",
  "Info": "Info",
  "Information": "Información",
  "Ingestion into this namespace is refused until space is freed or the quota is raised.": "La ingesta en este namespace se rechaza hasta que se libere espacio o se suba la cuota.",
  "Issue an ingest token": "Emitir un token de ingesta",
  "its address is not known here": "su dirección no se conoce aquí",
  "its own state is shown on the replica": "su propio estado se muestra en la réplica",
  "Job failed": "Job fallido",
  "Job runs": "Ejecuciones de jobs",
  "Job runs and administrative actions": "Ejecuciones de jobs y acciones administrativas",
  "Job runs and administrative actions appear here.": "Aquí aparecen las ejecuciones de jobs y las acciones administrativas.",
  "Job scheduler": "Planificador de jobs",
  "jobs could not be read: {error}": "no se pudieron leer los jobs: {error}",
  "Jobs run backups and integrity checks without anyone remembering to.": "Los jobs hacen backups y comprobaciones de integridad sin que nadie tenga que acordarse.",
  "Jobs since start": "Jobs desde el inicio",
  "Kept in memory since the server started at {time}; lost on restart. One point every {step}.": "En memoria desde que el servidor arrancó a las {time}; se pierde al reiniciar. Un punto cada {step}.",
  "last remote upload failed: {error}": "la última subida remota falló: {error}",
  "Legal hold": "Retención legal",
  "Link": "Enlace",
  "Load older": "Cargar anteriores",
  "Low disk space": "Poco espacio en disco",
  "Method": "Método",
  "Monitored now: failed namespaces, storage quotas, legal holds, free space on the data disk, failed jobs, tokens expiring within 7 days, fencing, replication of data and of the control plane, and dropped audit events.": "Se vigila ahora: namespaces fallidos, cuotas de almacenamiento, retenciones legales, espacio libre en el disco de datos, jobs fallidos, tokens que caducan en 7 días, aislamiento, replicación de datos y del plano de control, y eventos de auditoría perdidos.",
  "Namespace failed": "Namespace fallido",
  "Namespaces, tokens, settings and jobs changed here do not reach the replica; a promotion would lose them.": "Los namespaces, tokens, ajustes y jobs cambiados aquí no llegan a la réplica; una promoción los perdería.",
  "Newer primary": "Primario más nuevo",
  "No activity yet": "Todavía no hay actividad",
  "No audit entries": "No hay entradas de auditoría",
  "no backup directory: the server was started without --backup-dir": "sin directorio de backups: el servidor arrancó sin --backup-dir",
  "No history": "Sin historial",
  "no job running": "ningún job en curso",
  "no namespace yet": "todavía no hay namespaces",
  "No replica is configured, so if this server or its disk is lost, data since the last backup is lost too.": "No hay réplica configurada: si se pierde este servidor o su disco, se pierden también los datos desde el último backup.",
  "No replication reported": "No se informa de replicación",
  "no request refused": "ninguna petición rechazada",
  "Not enough points yet": "Todavía no hay puntos suficientes",
  "not measured yet": "aún sin medir",
  "not measured yet (needs a minute of samples)": "aún sin medir (necesita un minuto de muestras)",
  "not measured: the scheduler is off": "sin medir: el planificador está apagado",
  "not measured: the scheduler is off on this server": "sin medir: el planificador está apagado en este servidor",
  "not sent yet": "aún no enviado",
  "Nothing if the hold is intended. Lift it when it ends, and watch the quota and the disk meanwhile.": "Nada si la retención es intencionada. Levántala cuando termine y vigila mientras tanto la cuota y el disco.",
  "Nothing replicated yet": "Todavía no se ha replicado nada",
  "Nothing was recorded for these filters.": "No hay nada registrado con estos filtros.",
  "off: this server runs without a persistent control plane, so jobs and the metrics history do not run": "apagado: este servidor funciona sin plano de control persistente, así que no se ejecutan jobs ni el historial de métricas",
  "One replica receives every namespace and the control plane (namespaces, tokens, settings, jobs) asynchronously.": "Una réplica recibe todos los namespaces y el plano de control (namespaces, tokens, ajustes, jobs) de forma asíncrona.",
  "Open": "Abrir",
  "Open the entry of {time}": "Abrir la entrada de {time}",
  "plain HTTP allowed (no TLS)": "HTTP sin cifrar permitido (sin TLS)",
  "Point the producers to this server afterwards. Promotion cannot be undone from the console.": "Después, dirige los productores a este servidor. La promoción no se puede deshacer desde la consola.",
  "primary, epoch {epoch}": "primario, epoch {epoch}",
  "producers and administrative changes (409 not_primary), except maintenance of its own copy": "productores y cambios administrativos (409 not_primary), salvo el mantenimiento de su propia copia",
  "Producers can ask to wait for the replica with LatticeLog-Ack: replicated.": "Los productores pueden pedir esperar a la réplica con LatticeLog-Ack: replicated.",
  "Producers need a token with the ingest scope.": "Los productores necesitan un token con el ámbito ingest.",
  "Promote only when the primary is lost": "Promueve solo cuando se haya perdido el primario",
  "promoted": "promovido",
  "Promotion makes this server accept writes. If the old primary still runs, stop it or cut it off from producers first: until it reaches this server it keeps accepting writes, which this server never sees.": "La promoción hace que este servidor acepte escrituras. Si el primario antiguo sigue en marcha, detenlo o aíslalo de los productores antes: hasta que alcance este servidor sigue aceptando escrituras que este servidor nunca verá.",
  "Quota exceeded": "Cuota superada",
  "Quota nearly full": "Cuota casi llena",
  "Read the error in the job's runs, fix the cause and run the job again.": "Lee el error en las ejecuciones del job, corrige la causa y vuelve a ejecutarlo.",
  "Read the last error under High availability; fix the connection or the replica's disk.": "Lee el último error en Alta disponibilidad; corrige la conexión o el disco de la réplica.",
  "Recent activity": "Actividad reciente",
  "Records per second": "Registros por segundo",
  "Refreshed every 15 s": "Se actualiza cada 15 s",
  "Refused requests per step": "Peticiones rechazadas por intervalo",
  "Refuses": "Rechaza",
  "Replaced by a newer primary": "Reemplazado por un primario más nuevo",
  "replica, epoch {epoch}": "réplica, epoch {epoch}",
  "Replicating": "Replicando",
  "Replication": "Replicación",
  "Replication by namespace": "Replicación por namespace",
  "Replication failing": "Replicación con fallos",
  "Replication running": "Replicación en marcha",
  "Request": "Petición",
  "Requests": "Peticiones",
  "Requests are recorded without the token's identity or any secret: method, path, status and client address only.": "Las peticiones se registran sin la identidad del token ni ningún secreto: solo método, ruta, estado y dirección del cliente.",
  "Retention and deletion are suspended, so the namespace only grows.": "La retención y el borrado están suspendidos, así que el namespace solo crece.",
  "Review the retention policy or raise the quota before it fills.": "Revisa la política de retención o sube la cuota antes de que se llene.",
  "revision {revision}": "revisión {revision}",
  "Rotate it with a grace period and give the new secret to its clients.": "Rótalo con un periodo de gracia y entrega el nuevo secreto a sus clientes.",
  "Runs": "Ejecuciones",
  "Schedule a backup or verify job": "Programar un job de backup o verificación",
  "Scheduled jobs": "Jobs programados",
  "Send producers to the new primary. To reuse this server, stop it and turn it into an empty replica with the command line (not available from the console):": "Envía los productores al nuevo primario. Para reutilizar este servidor, detenlo y conviértelo en una réplica vacía con la línea de comandos (no disponible desde la consola):",
  "Send producers to the new primary. With this server stopped, run ha rejoin to turn it into a replica.": "Envía los productores al nuevo primario. Con este servidor detenido, ejecuta ha rejoin para convertirlo en réplica.",
  "sends to this server with epoch {epoch} or newer": "envía a este servidor con epoch {epoch} o posterior",
  "Server fenced": "Servidor aislado",
  "Severity": "Gravedad",
  "Since": "Desde",
  "Some actions or requests were not written to the audit log, so the trail is incomplete.": "Algunas acciones o peticiones no se escribieron en el log de auditoría, así que el rastro está incompleto.",
  "some namespaces refuse records (quota)": "algunos namespaces rechazan registros (cuota)",
  "standalone: no replica configured": "independiente: sin réplica configurada",
  "Start the primary with": "Arranca el primario con",
  "Start the replica with": "Arranca la réplica con",
  "Start the server with --backup-dir; it cannot be set from the console.": "Arranca el servidor con --backup-dir; no se puede configurar desde la consola.",
  "Startup options; not changeable from the console": "Opciones de arranque; no se pueden cambiar desde la consola",
  "Status": "Estado HTTP",
  "succeeded · {failed} failed · {interrupted} interrupted": "correctos · {failed} fallidos · {interrupted} interrumpidos",
  "Tampered": "Alterada",
  "The audit log: administrative actions (who changed what) and requests to the API. Entries are checksummed; secrets are never recorded.": "El log de auditoría: acciones administrativas (quién cambió qué) y peticiones a la API. Las entradas llevan checksum; nunca se registran secretos.",
  "The first points appear after one step of {step}.": "Los primeros puntos aparecen tras un intervalo de {step}.",
  "The namespace stopped accepting writes after an I/O error. Producers sending to it get errors and their records are not stored.": "El namespace dejó de aceptar escrituras tras un error de E/S. Los productores que le envían reciben errores y sus registros no se guardan.",
  "The old primary is fenced as soon as it reaches this server; it must then rejoin as a replica with the command line.": "El primario antiguo queda aislado en cuanto alcanza este servidor; después debe volver como réplica con la línea de comandos.",
  "The replica does not track the primary's connection": "La réplica no sigue la conexión del primario",
  "The replica falls behind for this namespace. Records not yet copied would be lost if this server failed.": "La réplica se queda atrás en este namespace. Los registros aún no copiados se perderían si este servidor fallara.",
  "the replication state could not be read": "no se pudo leer el estado de la replicación",
  "The scheduler is off on this server, so nothing is sampled.": "El planificador está apagado en este servidor, así que no se toman muestras.",
  "the server could not read the free space of the data disk": "el servidor no pudo leer el espacio libre del disco de datos",
  "The server has a backup directory.": "El servidor tiene un directorio de backups.",
  "The state of this server now: what works, what needs attention and what happened last.": "El estado de este servidor ahora: qué funciona, qué requiere atención y qué pasó por último.",
  "The state of your namespaces now: what works, what needs attention and what happened last.": "El estado de tus namespaces ahora: qué funciona, qué requiere atención y qué pasó por último.",
  "The token id that acted": "El id del token que actuó",
  "They could not be written, so the trail has gaps since the server started. Check free space and write errors on the data disk.": "No se pudieron escribir, así que el rastro tiene huecos desde que arrancó el servidor. Revisa el espacio libre y los errores de escritura del disco de datos.",
  "They were changed or damaged after being written. Keep a copy of the audit files (data/audit/ on the server) before anything else, and find out who had access to them.": "Se cambiaron o dañaron después de escribirse. Antes de nada, guarda una copia de los archivos de auditoría (data/audit/ en el servidor) y averigua quién tuvo acceso a ellos.",
  "This line was changed or damaged after it was written. Its content cannot be trusted.": "Esta línea se cambió o dañó después de escribirse. Su contenido no es fiable.",
  "This page is shown to administrators of every namespace (a token with namespaces [\"*\"]).": "Esta página se muestra a los administradores de todos los namespaces (un token con namespaces [\"*\"]).",
  "this server": "este servidor",
  "this server (epoch {from} → {to})": "este servidor (epoch {from} → {to})",
  "This server becomes the primary with the next epoch and starts accepting producers and administrative changes.": "Este servidor pasa a ser el primario con el siguiente epoch y empieza a aceptar productores y cambios administrativos.",
  "This server is fenced": "Este servidor está aislado",
  "This server version does not filter the audit log: the newest 500 entries were read and filtered here, and older ones cannot be loaded.": "Esta versión del servidor no filtra el log de auditoría: se leyeron las 500 entradas más recientes y se filtraron aquí; las anteriores no se pueden cargar.",
  "this server version does not report the scheduler": "esta versión del servidor no informa del planificador",
  "This server version keeps no metrics history.": "Esta versión del servidor no guarda historial de métricas.",
  "This server · {role}": "Este servidor · {role}",
  "to do": "pendiente",
  "Token expiring": "Token a punto de caducar",
  "Tokens": "Tokens",
  "Topology": "Topología",
  "Until": "Hasta",
  "up {duration}": "en marcha desde hace {duration}",
  "waits up to {seconds} s": "espera hasta {seconds} s",
  "Warning": "Aviso",
  "What": "Qué",
  "What replication gives": "Qué aporta la replicación",
  "What to do": "Qué hacer",
  "When the data disk fills, every namespace stops accepting writes.": "Cuando el disco de datos se llena, todos los namespaces dejan de aceptar escrituras.",
  "Why": "Motivo",
  "Why it matters": "Por qué importa",
  "Your local time": "Tu hora local",
  "{critical} critical, {warning} warnings": "{critical} críticas, {warning} avisos",
  "{free} free of {total} on the data disk": "{free} libres de {total} en el disco de datos",
  "{n} at or near its quota": "{n} en su cuota o cerca",
  "{n} at or near their quota": "{n} en su cuota o cerca",
  "{n} audit event was dropped": "Se perdió {n} evento de auditoría",
  "{n} audit events were dropped": "Se perdieron {n} eventos de auditoría",
  "{n} audit line failed its checksum": "{n} línea de auditoría no superó su checksum",
  "{n} audit lines failed their checksum": "{n} líneas de auditoría no superaron su checksum",
  "{n} entries loaded": "{n} entradas cargadas",
  "{n} entry loaded": "{n} entrada cargada",
  "{n} failed": "{n} fallidos",
  "{n} failing": "{n} con fallos",
  "{n} job last failed": "{n} job falló la última vez",
  "{n} job running": "{n} job en curso",
  "{n} jobs last failed": "{n} jobs fallaron la última vez",
  "{n} jobs running": "{n} jobs en curso",
  "{n} last failed": "{n} falló la última vez",
  "{n} namespace failed": "{n} namespace fallido",
  "{n} namespace replicated": "{n} namespace replicado",
  "{n} namespaces failed": "{n} namespaces fallidos",
  "{n} namespaces replicated": "{n} namespaces replicados",
  "{n} record": "{n} registro",
  "{n} records": "{n} registros",
  "{n} request refused": "{n} petición rechazada",
  "{n} requests refused": "{n} peticiones rechazadas",
  "{n} scheduled backup job": "{n} job de backup programado",
  "{n} scheduled backup jobs": "{n} jobs de backup programados",
  "{rate} records/s": "{rate} registros/s",
  "{rate} records/s over the last minute": "{rate} registros/s en el último minuto",
  "A number raised by each promotion. A primary with an older epoch is refused, so two primaries never write at once.": "Un número que sube con cada promoción. Un primario con un epoch anterior es rechazado, así que nunca escriben dos primarios a la vez.",
  "All activity": "Toda la actividad",
  "Checked: fencing and the replication of data and of the control plane.": "Revisado: el aislamiento y la replicación de los datos y del plano de control.",
  "Checked: the alerts, the health of every component and every section.": "Revisado: las alertas, la salud de cada componente y cada sección.",
  "Checked: the checksums of the loaded entries and dropped events.": "Revisado: los checksums de las entradas cargadas y los eventos perdidos.",
  "More filters": "Más filtros",
  "One primary copies every namespace and its configuration to one replica; promotion is manual.": "Un primario copia cada namespace y su configuración a una réplica; la promoción es manual.",
  "Open {name}": "Abrir {name}",
  "Producers that send this header wait until the replica has their records, up to the timeout.": "Los productores que envían esta cabecera esperan a que la réplica tenga sus registros, hasta el tiempo límite.",
  "Schedule a backup": "Programar un backup",
  "Stopped by a newer primary: it refuses ingestion and administrative changes until it rejoins as a replica.": "Detenido por un primario más nuevo: rechaza la ingesta y los cambios administrativos hasta que vuelva como réplica.",
  "The audit log: who changed what, and every request to the API.": "El log de auditoría: quién cambió qué, y cada petición a la API.",
  "This server runs alone: how to add a replica": "Este servidor funciona solo: cómo añadir una réplica",
  "{n} component in order": "{n} componente en orden",
  "{n} components in order": "{n} componentes en orden",
  "{n} more alert": "{n} alerta más",
  "{n} more alerts": "{n} alertas más",
});

// Everything below is private to this file (sibling section files may use the same helper names).
(() => {

// ------------------------------------------------------------------ shared state and helpers

const SYS = {
  overview: null,          // the last /v1/admin/overview answer (also feeds the alerts badge)
  overviewAt: 0,
  ha: null,                // the last /v1/admin/ha answer (feeds the high availability badge)
  haAt: 0,
  badgeTried: 0,
  range: "1h",             // the metrics history range chosen on the overview
  historyMissing: false,   // the server has no /v1/admin/metrics/history (an older version)
  alertFilter: { sev: "", kind: "", ns: "" },
  audit: { q: { kind: "", action: "", actor: "", namespace: "", since: "", until: "" }, legacy: null },
};

const SEVERITY_ORDER = { critical: 0, warning: 1, info: 2 };

/** A request whose failure must not break the page: resolves to { error } instead of throwing. */
const soft = (promise) => promise.catch((error) => ({ error }));

/** A link to a section when the console has it; plain text otherwise (a section may be hidden for this token). */
function sectionLink(keys, text, arg = "") {
  const key = sectionKey(keys);
  return key ? ui.link(key, arg, text) : h("span", { class: "muted", text });
}

/** The first section among keys that this token can open, or null. */
function sectionKey(keys) {
  return [].concat(keys).find((k) => ADMIN.sections.has(k) && (!ADMIN.sections.get(k).visible || ADMIN.sections.get(k).visible())) || null;
}

const rate = (v) => (v < 10 ? v.toFixed(1) : num(Math.round(v)));

/** Records new data and redraws the menu when a badge of this file changes. */
function noteBadges(change) {
  const before = JSON.stringify([alertBadge(true), haBadge()]);
  change();
  if (JSON.stringify([alertBadge(true), haBadge()]) !== before) drawNav();
}

/** Remembers an overview answer (it feeds the alerts and high availability badges). */
function noteOverview(o) {
  noteBadges(() => { SYS.overview = o; SYS.overviewAt = Date.now(); });
}

/** Remembers a /v1/admin/ha answer (it feeds the high availability badge). */
function noteHa(ha) {
  noteBadges(() => { SYS.ha = ha; SYS.haAt = Date.now(); });
}

/** Fenced or failing replication, from the newest of the cached ha and overview answers; no request of its own. */
function haBadge() {
  if (!adm.me?.global) return null;
  let fenced; let failing;
  if (SYS.ha && SYS.haAt >= SYS.overviewAt) {
    fenced = SYS.ha.role === "fenced";
    failing = Object.values(SYS.ha.replication || {}).filter((r) => r.state === "Failed").length + (SYS.ha.control?.state === "Failed" ? 1 : 0);
  } else if (SYS.overview) {
    const alerts = SYS.overview.alerts || [];
    fenced = alerts.some((a) => a.kind === "fenced");
    failing = alerts.filter((a) => a.kind === "replication_failed" || a.kind === "control_replication_failed").length;
  } else {
    fenced = adm.me.features?.ha_role === "fenced";
    failing = 0;
  }
  if (fenced) return { n: 1, tone: "bad", title: tx("This server is fenced") };
  if (failing) return { n: failing, tone: "bad", title: tx("Replication failing") };
  return null;
}

/** Critical and warning alerts of the last overview; fetched in the background when older than a minute. */
function alertBadge(peek = false) {
  if (!peek && Date.now() - SYS.overviewAt > 60000 && Date.now() - SYS.badgeTried > 60000) {
    SYS.badgeTried = Date.now();
    adminApi("GET", "/v1/admin/overview").then(noteOverview).catch(() => {});
  }
  const alerts = (SYS.overview?.alerts || []).filter(needsAttention);
  const critical = alerts.filter((a) => a.level === "critical").length;
  const warning = alerts.filter((a) => a.level === "warning").length;
  if (!critical && !warning) return null;
  return { n: critical + warning, tone: critical ? "bad" : "warn", title: tx("{critical} critical, {warning} warnings", { critical: num(critical), warning: num(warning) }) };
}

/** Refreshes the page every ms, except while the keyboard focus is inside it (a refresh would move it). */
function pollPage(ms) {
  ui.poll(() => {
    const main = $("adm-main");
    const active = document.activeElement;
    if (main && active && active !== main && main.contains(active)) return null;
    if (document.querySelector("dialog[open]")) return null;
    return renderAdmin(true);
  }, ms);
}

/** Severity chip: icon and word. */
function severity(level) {
  if (level === "critical") return ui.status("bad", tx("Critical"));
  if (level === "warning") return ui.status("warn", tx("Warning"));
  return ui.status("info", tx("Info"));
}

/** What each alert kind means, why it matters, what to do, and where it is fixed. */
function alertKind(kind) {
  const kinds = {
    namespace_failed: [tx("Namespace failed"), "namespaces",
      tx("The namespace stopped accepting writes after an I/O error. Producers sending to it get errors and their records are not stored."),
      tx("Check the data disk and the server log, then recover the namespace from its page.")],
    quota_exceeded: [tx("Quota exceeded"), "namespaces",
      tx("Ingestion into this namespace is refused until space is freed or the quota is raised."),
      tx("Apply retention, delete old data, or raise the storage quota on the namespace page.")],
    quota_near: [tx("Quota nearly full"), "namespaces",
      tx("At 100 % of its quota the namespace refuses new records."),
      tx("Review the retention policy or raise the quota before it fills.")],
    legal_hold: [tx("Legal hold"), "retention",
      tx("Retention and deletion are suspended, so the namespace only grows."),
      tx("Nothing if the hold is intended. Lift it when it ends, and watch the quota and the disk meanwhile.")],
    disk_low: [tx("Low disk space"), "storage",
      tx("When the data disk fills, every namespace stops accepting writes."),
      tx("Free space: apply retention, move backups and archives off the data disk, or add capacity.")],
    job_failed: [tx("Job failed"), "operations",
      tx("A scheduled job did not finish. What it protects (backups, verification, retention) may be out of date."),
      tx("Read the error in the job's runs, fix the cause and run the job again.")],
    token_expiring: [tx("Token expiring"), "access",
      tx("Clients that use this token are refused once it expires."),
      tx("Rotate it with a grace period and give the new secret to its clients.")],
    fenced: [tx("Server fenced"), "availability",
      tx("A newer primary replaced this server: it refuses ingestion and administrative changes."),
      tx("Send producers to the new primary. With this server stopped, run ha rejoin to turn it into a replica.")],
    control_replication_failed: [tx("Control plane not replicated"), "availability",
      tx("Namespaces, tokens, settings and jobs changed here do not reach the replica; a promotion would lose them."),
      tx("Check that the replica is reachable and accepts the replicate token, then watch the state under High availability.")],
    replication_failed: [tx("Replication failing"), "availability",
      tx("The replica falls behind for this namespace. Records not yet copied would be lost if this server failed."),
      tx("Read the last error under High availability; fix the connection or the replica's disk.")],
    audit_dropped: [tx("Audit events dropped"), "security",
      tx("Some actions or requests were not written to the audit log, so the trail is incomplete."),
      tx("Check free space and write errors on the data disk. The counter is kept in memory and starts again at zero on restart.")],
  };
  const [label, section, why, todo] = kinds[kind] || [kind, "overview", "", ""];
  return { label, section, why, todo };
}

/** The resource an alert is about. */
function alertResource(a) {
  if (a.target) return a.target;
  if (a.kind === "disk_low") return tx("data disk");
  if (a.kind === "audit_dropped") return tx("audit log");
  return tx("this server");
}

/** One alert as a row of an adm-alerts list. */
/** An alert counts as needing attention until someone acknowledges or silences it. */
const needsAttention = (a) => !a.acknowledged && !a.silenced;

/** Who acknowledged or silenced an alert, and until when: shown under it. */
function handledLine(a) {
  const parts = [];
  if (a.acknowledged) {
    parts.push(h("span", { class: "handled" }, ui.status("ok", tx("Acknowledged")), " ",
      tx("by {who}", { who: a.acknowledged.by }), " · ", ui.time(a.acknowledged.at),
      a.acknowledged.note ? h("span", { class: "note", text: ` · “${a.acknowledged.note}”` }) : null));
  }
  if (a.silenced) {
    parts.push(h("span", { class: "handled" }, ui.status("off", tx("Silenced")), " ",
      tx("until {when}", { when: fmtFull(toMs(a.silenced.until)) }), " · ", tx("by {who}", { who: a.silenced.by }),
      a.silenced.reason ? h("span", { class: "note", text: ` · “${a.silenced.reason}”` }) : null));
  }
  return parts.length ? h("div", { class: "meta handled-line" }, ...parts) : null;
}

function alertMenu(a) {
  const g = adm.me.global;
  const canSilence = g || (nsKind(a.kind) || a.kind === "replication_failed") && a.target;
  return ui.menu([
    a.acknowledged ? { label: tx("Remove the acknowledgement"), run: () => act(tx("Acknowledgement removed"), () => adminApi("POST", "/v1/admin/alerts/unack", {}, { id: a.id })) }
      : { label: tx("Acknowledge…"), run: () => ackDialog(a) },
    a.silenced ? { label: tx("Remove the silence"), run: () => act(tx("Silence removed"), () => adminApi("POST", `/v1/admin/alerts/silences/${encodeURIComponent(a.silenced.id)}/remove`)) }
      : { label: tx("Silence…"), run: () => silenceDialog(a), disabled: canSilence ? null : tx("Only an administrator of every namespace can silence this alert") },
  ], tx("Actions for this alert"));
}

function alertItem(a, { full = true } = {}) {
  const k = alertKind(a.kind);
  const fix = alertAction(a);
  return h("div", { class: `adm-alert sev-${a.level}${needsAttention(a) ? "" : " handled"}`, role: "listitem" },
    icon(a.level === "critical" ? "bad" : a.level === "warning" ? "warn" : "info"),
    h("div", {},
      h("div", { class: "msg", text: a.message }),
      h("div", { class: "meta" }, severity(a.level), h("span", { text: k.label }),
        h("span", {}, tx("Resource"), " ", h("code", { text: alertResource(a) })),
        a.since ? h("span", {}, tx("Since"), " ", ui.time(a.since)) : null),
      handledLine(a)),
    h("div", { class: "adm-alert-actions" }, fix ? ui.link(fix.section, fix.arg || "", fix.label) : null, full ? alertMenu(a) : null),
    full && k.why ? h("p", { class: "why" }, h("strong", { text: tx("Why it matters") + ": " }), k.why) : null,
    full && k.todo ? h("p", { class: "why" }, h("strong", { text: tx("What to do") + ": " }), k.todo) : null);
}

function ackDialog(a) {
  const note = h("textarea", { rows: "3", maxlength: "500", placeholder: tx("Optional: who is on it, a ticket, what is expected") });
  const go = h("button", { type: "button", class: "primary" }, tx("Acknowledge"));
  const d = ui.dialog(tx("Acknowledge this alert"), h("div", { class: "adm-form" },
    h("p", { class: "msg", text: a.message }),
    h("p", { class: "muted", text: tx("It stays listed, marked acknowledged, and stops counting as needing attention. When it clears the acknowledgement is forgotten: if it comes back, it needs attention again.") }),
    ui.field(tx("Note"), note)), [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Cancel")), go]);
  go.addEventListener("click", once(go, async () => {
    d.close();
    await act(tx("Alert acknowledged"), () => adminApi("POST", "/v1/admin/alerts/ack", {}, { id: a.id, note: note.value.trim() || undefined }));
  }));
}

const SILENCE_SPANS = [["1h", "1 h"], ["8h", "8 h"], ["1d", "1 d"], ["7d", "7 d"], ["30d", "30 d"]];

function silenceDialog(a) {
  const g = adm.me.global;
  let span = "1d";
  let scope = "one";
  const scopeField = g ? ui.segmented([["one", tx("Only this alert")], ["kind", tx("Every alert of this kind")]], scope, (v) => { scope = v; }, tx("What to silence")) : null;
  const spans = ui.segmented(SILENCE_SPANS, span, (v) => { span = v; }, tx("For how long"));
  const reason = h("textarea", { rows: "3", maxlength: "500", placeholder: tx("Why: planned maintenance, a known issue, a ticket") });
  const reasonF = ui.field(tx("Reason"), reason, { hint: tx("Required; shown next to the silenced alert and kept in the history.") });
  const go = h("button", { type: "button", class: "primary" }, tx("Silence"));
  const d = ui.dialog(tx("Silence alerts"), h("div", { class: "adm-form" },
    h("p", { class: "msg", text: a.message }),
    h("p", { class: "muted", text: tx("Silenced alerts stay listed, marked silenced, but do not count as needing attention until the silence ends. The condition is still checked.") }),
    scopeField ? ui.field(tx("What to silence"), scopeField) : null,
    ui.field(tx("For how long"), spans),
    reasonF), [h("button", { type: "button", class: "ghost", onclick: () => d.close() }, tx("Cancel")), go]);
  go.addEventListener("click", once(go, async () => {
    if (!reason.value.trim()) { reasonF.setError(tx("Say why the alert is silenced")); return; }
    d.close();
    await act(tx("Alerts silenced"), () => adminApi("POST", "/v1/admin/alerts/silences", {},
      { matcher: scope === "kind" ? a.kind : a.id, for: span, reason: reason.value.trim() }));
  }));
}

/** Alert kinds whose target is a namespace. */
const NS_KINDS = ["namespace_failed", "quota_exceeded", "quota_near", "legal_hold", "replication_failed"];
const nsKind = (kind) => NS_KINDS.includes(kind) && kind !== "replication_failed";

const sortAlerts = (alerts) => [...alerts].sort((a, b) => (SEVERITY_ORDER[a.level] ?? 3) - (SEVERITY_ORDER[b.level] ?? 3));

// ------------------------------------------------------------------ overview

/** One health row per component, each with the real reason and the section that handles it. */
function healthRows(o, extra) {
  const g = adm.me.global;
  const alerts = o.alerts || [];
  const of = (...kinds) => alerts.filter((a) => kinds.includes(a.kind));
  const rows = [];

  const failedNs = of("namespace_failed").length;
  const srv = o.server || {};
  rows.push({ label: tx("Server"), section: ["security", "settings"], kinds: ["fenced", "namespace_failed"],
    health: srv.status === "ok" ? (of("fenced").length ? "critical" : "healthy") : "degraded",
    reason: [tx("version {version}", { version: srv.version }),
      srv.uptime_seconds !== undefined ? tx("up {duration}", { duration: ui.duration(srv.uptime_seconds) }) : null,
      failedNs ? txn("{n} namespace failed", "{n} namespaces failed", failedNs, { n: num(failedNs) }) : null,
      of("fenced").length ? tx("fenced by a newer primary") : null,
      srv.tls === false && srv.insecure_http_allowed ? tx("plain HTTP allowed (no TLS)") : null].filter(Boolean).join(" · ") });

  const rps = o.ingest?.records_per_second;
  rows.push({ label: tx("Ingestion"), section: "namespaces", kinds: ["quota_exceeded", "namespace_failed"],
    health: srv.scheduler === "off" || rps === null || rps === undefined ? "unknown" : of("quota_exceeded", "namespace_failed").length ? "degraded" : "healthy",
    reason: srv.scheduler === "off" ? tx("not measured: the scheduler is off on this server")
      : rps === null || rps === undefined ? tx("not measured yet (needs a minute of samples)")
      : [tx("{rate} records/s over the last minute", { rate: rate(rps) }),
        of("quota_exceeded").length ? tx("some namespaces refuse records (quota)") : null].filter(Boolean).join(" · ") });

  const hot = o.storage?.hot || {};
  const disk = of("disk_low")[0];
  rows.push({ label: tx("Storage"), section: "storage", kinds: ["disk_low"],
    health: hot.disk_free === null || hot.disk_free === undefined ? "unknown" : disk ? (disk.level === "critical" ? "critical" : "degraded") : "healthy",
    reason: hot.disk_free === null || hot.disk_free === undefined ? tx("the server could not read the free space of the data disk")
      : disk ? disk.message : tx("{free} free of {total} on the data disk", { free: bytes(hot.disk_free), total: bytes(hot.disk_total) }) });

  const count = o.namespaces?.count ?? 0;
  const quota = of("quota_exceeded", "quota_near");
  rows.push({ label: tx("Namespaces"), section: "namespaces", kinds: ["namespace_failed", "quota_exceeded", "quota_near"],
    health: !count ? "unconfigured" : failedNs || of("quota_exceeded").length ? "critical" : quota.length ? "degraded" : "healthy",
    reason: !count ? tx("no namespace yet")
      : [byState(o.namespaces.by_state),
        failedNs ? txn("{n} failed", "{n} failed", failedNs, { n: num(failedNs) }) : null,
        quota.length ? txn("{n} at or near its quota", "{n} at or near their quota", quota.length, { n: num(quota.length) }) : null].filter(Boolean).join(" · ") });

  const backupJobs = (extra.jobs?.jobs || []).filter((j) => j.kind === "backup");
  const failedBackup = backupJobs.filter((j) => ["failed", "interrupted"].includes(j.status?.last_outcome));
  const upload = o.storage?.remote?.last_upload;
  rows.push({ label: tx("Backups"), section: "backups", kinds: ["job_failed"], fix: backupJobs.length ? null : { label: tx("Schedule a backup"), section: ["operations", "jobs"] },
    health: !o.storage?.backups ? "unconfigured" : extra.jobs?.error ? "unknown" : failedBackup.length || upload?.ok === false ? "degraded" : backupJobs.length ? "protected" : "unprotected",
    reason: !o.storage?.backups ? tx("no backup directory: the server was started without --backup-dir")
      : extra.jobs?.error ? tx("jobs could not be read: {error}", { error: extra.jobs.error.message })
      : [backupJobs.length ? txn("{n} scheduled backup job", "{n} scheduled backup jobs", backupJobs.length, { n: num(backupJobs.length) }) : tx("backups are possible but no backup job is scheduled"),
        failedBackup.length ? txn("{n} last failed", "{n} last failed", failedBackup.length, { n: num(failedBackup.length) }) : null,
        upload?.ok === false ? tx("last remote upload failed: {error}", { error: upload.error || "" }) : null].filter(Boolean).join(" · ") });

  if (g) {
    const ha = extra.ha;
    const repl = Object.values(o.replication || {});
    const failing = repl.filter((r) => r.state === "Failed").length;
    const role = ha && !ha.error ? ha.role : adm.me.features?.ha_role;
    rows.push({ label: tx("Replication"), section: "availability", kinds: ["fenced", "control_replication_failed", "replication_failed"], fine: role === "standalone",
      health: role === "fenced" ? "critical" : failing || of("control_replication_failed").length ? "degraded" : role === "standalone" ? "unconfigured" : role ? "healthy" : "unknown",
      reason: role === "standalone" ? tx("standalone: no replica configured")
        : role === "fenced" ? tx("fenced: a newer primary replaced this server")
        : role === "replica" ? tx("replica, epoch {epoch}", { epoch: ha?.epoch ?? "–" })
        : role === "primary" ? [tx("primary, epoch {epoch}", { epoch: ha?.epoch ?? "–" }), txn("{n} namespace replicated", "{n} namespaces replicated", repl.length, { n: num(repl.length) }),
          failing ? txn("{n} failing", "{n} failing", failing, { n: num(failing) }) : null].filter(Boolean).join(" · ")
        : tx("the replication state could not be read") });
  }

  const jobFailed = of("job_failed").length;
  const running = o.operations?.running?.length || 0;
  rows.push({ label: tx("Job scheduler"), section: "operations", kinds: ["job_failed"],
    health: srv.scheduler === "off" ? "unavailable" : srv.scheduler === undefined ? "unknown" : jobFailed ? "degraded" : "healthy",
    reason: srv.scheduler === "off" ? tx("off: this server runs without a persistent control plane, so jobs and the metrics history do not run")
      : srv.scheduler === undefined ? tx("this server version does not report the scheduler")
      : [running ? txn("{n} job running", "{n} jobs running", running, { n: num(running) }) : tx("no job running"),
        jobFailed ? txn("{n} job last failed", "{n} jobs last failed", jobFailed, { n: num(jobFailed) }) : null].filter(Boolean).join(" · ") });
  for (const r of rows) r.fine = r.fine || ["healthy", "protected"].includes(r.health);
  return rows;
}

function byState(map = {}) {
  const words = { active: tx("Active"), disabled: tx("Disabled"), deleting: tx("Being deleted"), deleted: tx("In the trash") };
  return Object.entries(map).map(([s, n]) => `${words[s] || s}: ${num(n)}`).join(" · ");
}

/** The one action that fixes an alert: its namespace page when it is about one, else the section that handles it. */
function alertAction(a) {
  const key = sectionKey(a.section || alertKind(a.kind).section);
  if (!key) return null;
  if (nsKind(a.kind) && a.target) return { label: tx("Open {name}", { name: a.target }), section: key, arg: a.target };
  return { label: tx("Fix in {section}", { section: ADMIN.sections.get(key).label }), section: key };
}

/** The overview's status strip: critical and warning alerts, then failing components no alert already names. */
function overviewAttention(alerts, rows) {
  const items = [];
  const acting = alerts.filter((a) => needsAttention(a) && (a.level === "critical" || a.level === "warning"));
  for (const a of acting.slice(0, 5)) {
    items.push({ tone: a.level === "critical" ? "bad" : "warn", title: a.message, text: alertKind(a.kind).todo, action: alertAction(a) });
  }
  if (acting.length > 5) {
    const key = sectionKey("alerts");
    items.push({ tone: acting.slice(5).some((a) => a.level === "critical") ? "bad" : "warn",
      title: txn("{n} more alert", "{n} more alerts", acting.length - 5, { n: num(acting.length - 5) }),
      action: key ? { label: tx("All alerts ({n})", { n: num(alerts.length) }), section: key } : null });
  }
  const present = new Set(acting.map((a) => a.kind));
  for (const r of rows) {
    if (r.fine || !["critical", "degraded", "unprotected", "unavailable"].includes(r.health)) continue;
    if ((r.kinds || []).some((k) => present.has(k))) continue;
    // "unavailable" is a startup choice (the scheduler is off): nothing in the console changes it
    const key = r.health === "unavailable" ? null : sectionKey(r.fix?.section || r.section);
    items.push({ tone: r.health === "critical" ? "bad" : "warn", title: r.label, text: r.reason,
      action: !key ? null : r.fix ? { label: r.fix.label, section: key } : { label: tx("Fix in {section}", { section: ADMIN.sections.get(key).label }), section: key } });
  }
  // what the other sections flag in the menu (security controls, unprotected namespaces…), so the overview never says
  // "all in order" while the menu shows a problem
  const covered = new Set(items.map((i) => i.action?.section).filter(Boolean));
  for (const sec of ADMIN.sections.values()) {
    if (["overview", "alerts", "activity"].includes(sec.key) || covered.has(sec.key) || !sec.badge || (sec.visible && !sec.visible())) continue;
    const b = sec.badge();
    if (!b || !["bad", "warn"].includes(b.tone)) continue;
    items.push({ tone: b.tone, title: sec.label, text: b.title || null, action: { label: tx("Open"), section: sec.key } });
  }
  return ui.attention(items, { ok: tx("Checked: the alerts, the health of every component and every section.") });
}

/** Components with a problem stay visible; the healthy ones are folded. */
function healthBlock(rows) {
  const bad = rows.filter((r) => !r.fine);
  const fine = rows.filter((r) => r.fine);
  return ui.panel(tx("Health"), { note: tx("Refreshed every 15 s") },
    bad.length ? healthTable(bad) : null,
    fine.length ? ui.fold(txn("{n} component in order", "{n} components in order", fine.length, { n: num(fine.length) }), healthTable(fine)) : null);
}

function healthTable(rows) {
  return ui.table({
    caption: tx("Health by component"),
    columns: [
      { key: "label", label: tx("Component"), sort: false, render: (r) => h("strong", { text: r.label }) },
      { key: "health", label: tx("State"), sort: false, render: (r) => ui.health(r.health) },
      { key: "reason", label: tx("Why"), sort: false, cls: "wrap" },
      { key: "go", label: "", sort: false, cls: "actions", render: (r) => sectionLink(r.section, tx("Open")) },
    ],
    rows,
  });
}

/** Up to four figures that the health block does not already say. */
function figures(o) {
  const srv = o.server || {};
  const ing = o.ingest || {};
  const hot = o.storage?.hot || {};
  const ops = o.operations || {};
  const rejected = ing.rejected ? Object.entries(ing.rejected).filter(([, v]) => Number(v) > 0) : null;
  const rejectedTotal = rejected ? rejected.reduce((s, [, v]) => s + Number(v), 0) : null;
  const rps = ing.records_per_second;
  return ui.stats(
    ui.stat(tx("Ingestion"), srv.scheduler === "off" || rps === null || rps === undefined ? "–" : tx("{rate} records/s", { rate: rate(rps) }), {
      sub: srv.scheduler === "off" ? tx("not measured: the scheduler is off") : rps === null || rps === undefined ? tx("not measured yet") : tx("average over the last minute"),
      tone: srv.scheduler === "off" ? "off" : "" }),
    ing.accepted_records !== undefined && ing.accepted_records !== null ? ui.stat(tx("Accepted since start"), num(ing.accepted_records), {
      sub: rejectedTotal ? txn("{n} request refused", "{n} requests refused", rejectedTotal, { n: num(rejectedTotal) }) : tx("no request refused"),
      tone: rejectedTotal ? "warn" : "",
      hint: rejected?.length ? rejected.map(([k, v]) => `${k}: ${num(v)}`).join(", ") : null }) : null,
    ui.stat(tx("Hot storage"), bytes(hot.bytes ?? o.namespaces?.bytes ?? 0), { sub: txn("{n} record", "{n} records", o.namespaces?.records ?? 0, { n: num(o.namespaces?.records ?? 0) }) }),
    ui.stat(tx("Jobs since start"), num(ops.succeeded ?? 0), {
      sub: tx("succeeded · {failed} failed · {interrupted} interrupted", { failed: num(ops.failed ?? 0), interrupted: num(ops.interrupted ?? 0) }),
      tone: ops.failed ? "warn" : "" }),
    processStat(srv.process));
}

/** CPU and memory of the server process, for administrators of every namespace. */
function processStat(p) {
  if (!p) return null;
  const cpu = p.cpu_percent;
  const value = cpu === null || cpu === undefined ? "–" : `${cpu < 10 ? cpu.toFixed(1) : Math.round(cpu)}${NBSP}%`;
  const mem = p.memory_bytes === null || p.memory_bytes === undefined ? tx("memory not measured on this system") : tx("{memory} of memory", { memory: bytes(p.memory_bytes) });
  return ui.stat(tx("Server process CPU"), value, { sub: mem,
    hint: tx("100 % is one core fully busy; this machine has {cores}. Measured every 10 seconds.", { cores: p.cores ?? "?" }) });
}

/** The metrics history chart; hidden with a note when the server does not keep one. */
function historyPanel(o) {
  const box = h("div", { class: "adm-form" });
  const load = async () => {
    box.replaceChildren(h("div", { class: "adm-loading", role: "status" }, h("span", { class: "spinner" }), tx("Loading…")));
    let r;
    try { r = await adminApi("GET", "/v1/admin/metrics/history", { range: SYS.range }); } catch (err) {
      if (err.status === 404) { SYS.historyMissing = true; box.replaceChildren(h("p", { class: "muted small", text: tx("This server version keeps no metrics history.") })); return; }
      box.replaceChildren(ui.empty({ kind: err.status === 403 ? "forbidden" : "error", text: err.message }));
      return;
    }
    if (r.reason === "scheduler_off") { box.replaceChildren(ui.empty({ kind: "unconfigured", title: tx("No history"), text: tx("The scheduler is off on this server, so nothing is sampled.") })); return; }
    const pts = r.points || [];
    const started = r.collecting_since || o.server?.started;
    const note = h("p", { class: "muted small", text: tx("Kept in memory since the server started at {time}; lost on restart. One point every {step}.", { time: started ? fmtFull(toMs(started)) : "–", step: ui.duration(r.step_seconds) }) });
    if (pts.length < 2) { box.replaceChildren(ui.empty({ kind: "none", title: tx("Not enough points yet"), text: tx("The first points appear after one step of {step}.", { step: ui.duration(r.step_seconds) }) }), note); return; }
    const measured = pts.some((p) => p.cpu_percent !== null && p.cpu_percent !== undefined) || pts.some((p) => p.memory_bytes);
    box.replaceChildren(h("div", { class: "adm-cols-2" },
      ui.chart({ points: pts, series: [{ key: "records_per_second", label: tx("Records per second"), tone: "accent" }], unit: "/s", format: rate, label: tx("Records per second") }),
      ui.chart({ points: pts, series: [{ key: "rejected", label: tx("Refused requests per step"), tone: "bad" }], label: tx("Refused requests per step") }),
      measured ? ui.chart({ points: pts, series: [{ key: "cpu_percent", label: tx("CPU of the server process"), tone: "accent" }], format: (v) => `${v < 10 ? v.toFixed(1) : Math.round(v)}${NBSP}%`, label: tx("CPU of the server process") }) : null,
      measured ? ui.chart({ points: pts, series: [{ key: "memory_bytes", label: tx("Memory of the server process"), tone: "accent" }], format: bytes, label: tx("Memory of the server process") }) : null), note);
  };
  const seg = ui.segmented([["5m", "5 min"], ["1h", "1 h"], ["24h", "24 h"], ["7d", "7 d"]], SYS.range, (v) => { SYS.range = v; load(); }, tx("Time range"));
  load();
  return ui.panel(tx("Server over time"), { actions: [seg] }, box);
}

/** Last runs and, for administrators of every namespace, the last administrative actions. */
function recentActivity(o, extra) {
  const items = [];
  for (const r of o.operations?.recent || []) {
    const st = { succeeded: "ok", failed: "bad", interrupted: "warn", cancelled: "off" }[r.state] || "info";
    const word = { succeeded: tx("succeeded"), failed: tx("failed"), interrupted: tx("interrupted"), cancelled: tx("cancelled") }[r.state] || r.state;
    items.push({ t: toMs(r.time), time: r.time, ic: st === "ok" ? "ok" : st === "bad" ? "bad" : st === "warn" ? "warn" : "clock",
      body: h("div", {}, ui.status(st, word), " ", h("span", { text: r.kind }), " ", h("code", { text: r.job }), r.namespace ? h("span", { class: "muted", text: ` · ${r.namespace}` }) : null,
        r.error?.message ? h("div", { class: "small muted", text: r.error.message }) : null) });
  }
  const audit = extra.audit && !extra.audit.error ? (extra.audit.entries || []).filter((e) => e.action).slice(0, 5) : [];
  for (const e of audit) {
    items.push({ t: toMs(e.time), time: e.time, ic: "activity",
      body: h("div", {}, h("code", { text: e.action }), " ", h("span", { class: "muted", text: tx("by {actor}", { actor: e.actor || "–" }) }),
        e.target ? h("span", {}, " → ", h("code", { text: e.target })) : null) });
  }
  items.sort((a, b) => b.t - a.t);
  if (!items.length) return ui.empty({ kind: "none", title: tx("No activity yet"), text: tx("Job runs and administrative actions appear here.") });
  return h("ul", { class: "adm-timeline" }, ...items.slice(0, 5).map((i) => h("li", {}, h("span", { class: "t" }, ui.time(i.time)), icon(i.ic), i.body)));
}

/** First steps, computed from the server's real state; shown only while the server looks new. */
function onboarding(o, extra) {
  if (!adm.me.global) return null;
  const tokens = extra.tokens?.error ? null : extra.tokens?.tokens || [];
  const jobs = extra.jobs?.error ? null : extra.jobs?.jobs || [];
  const hasNs = (o.namespaces?.count ?? 0) > 0;
  const hasToken = tokens ? tokens.some((t) => t.state === "active" && (t.scopes || []).includes("ingest")) : null;
  const hasBackups = !!o.storage?.backups;
  const hasJob = jobs ? jobs.some((j) => ["backup", "verify", "verify_backups"].includes(j.kind)) : null;
  if (hasNs && hasToken !== false && hasBackups) return null;
  const step = (done, title, text, link) => h("div", { class: `step${done ? " done" : ""}` },
    ui.status(done === null ? "unknown" : done ? "ok" : "off", ""),
    h("strong", {}, title, h("span", { class: "sr-only", text: done === null ? ` (${tx("No information")})` : done ? ` (${tx("done")})` : ` (${tx("to do")})` })),
    h("span", { class: "d" }, text, " ", link));
  return ui.panel(tx("Getting started"), { note: tx("Computed from this server's state") }, h("div", { class: "adm-onboard" },
    step(hasNs, tx("Create a namespace"), tx("A separate store with its own quota and retention."), sectionLink("namespaces", tx("Namespaces"))),
    step(hasToken, tx("Issue an ingest token"), tx("Producers need a token with the ingest scope."), sectionLink(["access", "tokens"], tx("Tokens"))),
    step(hasBackups, tx("Enable backups"), hasBackups ? tx("The server has a backup directory.") : tx("Start the server with --backup-dir; it cannot be set from the console."), sectionLink("backups", tx("Backups"))),
    step(hasJob, tx("Schedule a backup or verify job"), tx("Jobs run backups and integrity checks without anyone remembering to."), sectionLink(["operations", "jobs"], tx("Scheduled jobs")))));
}

async function renderOverview() {
  const g = adm.me.global;
  const [o, ha, tokens, jobs, audit] = await Promise.all([
    adminApi("GET", "/v1/admin/overview"),
    g ? soft(adminApi("GET", "/v1/admin/ha")) : null,
    soft(adminApi("GET", "/v1/admin/tokens")),
    soft(adminApi("GET", "/v1/admin/jobs")),
    g ? soft(adminApi("GET", "/v1/admin/audit", { limit: 10, kind: "action" })) : null,
  ]);
  noteOverview(o);
  if (ha && !ha.error) noteHa(ha);
  const extra = { ha, tokens, jobs, audit };
  const alerts = sortAlerts(o.alerts || []);
  const rows = healthRows(o, extra);
  pollPage(15000);
  return ui.page({ title: tx("Overview"), scope: g ? "server" : "mine",
    intro: g ? tx("The state of this server now: what works, what needs attention and what happened last.") : tx("The state of your namespaces now: what works, what needs attention and what happened last.") },
    overviewAttention(alerts, rows),
    onboarding(o, extra),
    healthBlock(rows),
    figures(o),
    g && !SYS.historyMissing ? historyPanel(o) : null,
    g && SYS.historyMissing ? h("p", { class: "muted small", text: tx("This server version keeps no metrics history.") }) : null,
    ui.panel(tx("Recent activity"), { note: g ? tx("Job runs and administrative actions") : tx("Job runs"),
      actions: [g ? sectionLink("activity", tx("All activity")) : sectionLink(["operations", "jobs"], tx("Runs"))] }, recentActivity(o, extra)));
}

// ------------------------------------------------------------------ alerts

async function renderAlerts() {
  const g = adm.me.global;
  const o = await adminApi("GET", "/v1/admin/overview");
  noteOverview(o);
  pollPage(15000);
  const all = sortAlerts(o.alerts || []);
  const open = all.filter(needsAttention);
  const handled = all.filter((a) => !needsAttention(a));
  const silences = o.silences || [];
  const f = SYS.alertFilter;
  const kinds = [...new Set(all.map((a) => a.kind))];
  const nsKinds = NS_KINDS;
  const namespaces = [...new Set(all.filter((a) => nsKinds.includes(a.kind) && a.target).map((a) => a.target))].sort();
  if (f.kind && !kinds.includes(f.kind)) f.kind = "";
  if (f.ns && !namespaces.includes(f.ns)) f.ns = "";
  const filtered = (list) => list.filter((a) => (!f.sev || a.level === f.sev) && (!f.kind || a.kind === f.kind) && (!f.ns || a.target === f.ns && nsKinds.includes(a.kind)));
  const lists = [];
  const listOf = (source, emptyState) => {
    const box = h("div", { class: "adm-form" });
    const draw = () => {
      const shown = filtered(source);
      if (!source.length) { box.replaceChildren(emptyState); return; }
      if (!shown.length) { box.replaceChildren(ui.empty({ kind: "filtered" })); return; }
      const groups = [["critical", tx("Critical")], ["warning", tx("Warnings")], ["info", tx("Information")]];
      box.replaceChildren(...groups.map(([level, title]) => {
        const items = shown.filter((a) => a.level === level);
        return items.length ? ui.panel(`${title} (${num(items.length)})`, {}, h("div", { class: "adm-alerts", role: "list" }, ...items.map((a) => alertItem(a)))) : null;
      }).filter(Boolean));
    };
    lists.push(draw);
    draw();
    return box;
  };
  const sev = ui.select([["", `${tx("Severity")}: ${tx("All")}`], ["critical", tx("Critical")], ["warning", tx("Warning")], ["info", tx("Info")]], f.sev, { "aria-label": tx("Severity") });
  const kind = ui.select([["", `${tx("Kind")}: ${tx("All")}`], ...kinds.map((k) => [k, alertKind(k).label])], f.kind, { "aria-label": tx("Kind") });
  const ns = ui.select([["", `${tx("Namespace")}: ${tx("All")}`], ...namespaces.map((n) => [n, n])], f.ns, { "aria-label": tx("Namespace") });
  const redraw = () => lists.forEach((d) => d());
  sev.addEventListener("change", () => { f.sev = sev.value; redraw(); });
  kind.addEventListener("change", () => { f.kind = kind.value; redraw(); });
  ns.addEventListener("change", () => { f.ns = ns.value; redraw(); });
  const bar = all.length ? h("div", { class: "adm-table-bar" }, sev, kind, ns) : null;
  const worst = open.some((a) => a.level === "critical") ? "bad" : open.some((a) => a.level === "warning") ? "warn" : null;
  return ui.page({ title: tx("Alerts"), scope: g ? "server" : "mine",
    intro: tx("Conditions that need an administrator. Acknowledge one when someone is on it, or silence it for a while; both are kept in the history."),
    more: tx("The server checks its alerts every 30 seconds, also when nobody has the console open, and records when each is raised and cleared. \"Since\" is when this server process first saw it and starts again on restart.") },
    ui.tabs({ id: "alerts-tabs", tabs: [
      { key: "open", label: tx("Needs attention"), count: open.length, tone: worst, render: () => h("div", {}, bar, listOf(open, ui.empty({ kind: "ok", title: tx("Nothing needs attention"),
        text: handled.length ? tx("The other alerts raised now are acknowledged or silenced.") : tx("Monitored now: failed namespaces, storage quotas, legal holds, free space on the data disk, failed jobs, tokens expiring within 7 days, fencing, replication of data and of the control plane, and dropped audit events.") }))) },
      { key: "handled", label: tx("Acknowledged or silenced"), count: handled.length, render: () => h("div", {}, bar, listOf(handled, ui.empty({ kind: "none", title: tx("None acknowledged or silenced") }))) },
      { key: "silences", label: tx("Silences"), count: silences.length, render: () => silencesTable(silences) },
      { key: "history", label: tx("History"), render: () => alertHistory() },
    ] }));
}

function silencesTable(silences) {
  return ui.table({
    id: "alert-silences", rows: silences, caption: tx("Active silences"), pageSize: 25,
    empty: { kind: "none", title: tx("No active silences"), text: tx("Silence an alert from its menu, for a while and with a reason.") },
    columns: [
      { key: "matcher", label: tx("Silences"), cls: "mono", render: (s) => s.matcher.includes(":") ? s.matcher : tx("every {kind} alert", { kind: alertKind(s.matcher).label }) },
      { key: "until", label: tx("Until"), sort: (s) => s.until, render: (s) => ui.time(s.until) },
      { key: "reason", label: tx("Reason"), render: (s) => s.reason },
      { key: "by", label: tx("By"), render: (s) => s.by },
      { key: "actions", label: "", sort: false, cls: "actions", render: (s) => h("button", { type: "button", class: "small",
        onclick: () => act(tx("Silence removed"), () => adminApi("POST", `/v1/admin/alerts/silences/${encodeURIComponent(s.id)}/remove`)) }, tx("Remove")) },
    ],
  });
}

const HISTORY_EVENTS = () => ({
  raised: ["bad", tx("Raised")], cleared: ["ok", tx("Cleared")], acknowledged: ["info", tx("Acknowledged")],
  unacknowledged: ["off", tx("Acknowledgement removed")], silenced: ["off", tx("Silenced")], unsilenced: ["info", tx("Silence removed")],
  silence_expired: ["info", tx("Silence ended")],
});

/** The history, newest first, with a button that loads older entries. */
function alertHistory() {
  const box = h("div", { class: "adm-form" });
  const rows = [];
  let next = null;
  const more = h("button", { type: "button" }, tx("Load older"));
  const tableBox = h("div", {});
  const draw = () => {
    const ev = HISTORY_EVENTS();
    tableBox.replaceChildren(ui.table({
      id: "alert-history", rows, caption: tx("Alert history"), pageSize: 50,
      empty: { kind: "none", title: tx("No history yet"), text: tx("Entries appear when an alert is raised or cleared, acknowledged or silenced.") },
      columns: [
        { key: "time", label: tx("When"), sort: (e) => e.time, render: (e) => ui.time(e.time) },
        { key: "event", label: tx("Event"), render: (e) => (ev[e.event] ? ui.status(ev[e.event][0], ev[e.event][1]) : e.event) },
        { key: "id", label: tx("Alert"), render: (e) => h("span", {}, e.message ? h("span", { text: e.message }) : h("code", { text: e.id.includes(":") ? e.id : tx("every {kind} alert", { kind: alertKind(e.id).label }) })) },
        { key: "by", label: tx("By"), render: (e) => e.by || (["raised", "cleared", "silence_expired"].includes(e.event) ? tx("the server") : "–") },
        { key: "note", label: tx("Note or reason"), render: (e) => e.note || e.reason || "" },
      ],
    }));
    more.hidden = !next;
  };
  const load = async () => {
    try {
      const r = await adminApi("GET", "/v1/admin/alerts/history", { limit: 200, before: next || undefined });
      rows.push(...(r.entries || []));
      next = r.next_before || null;
      draw();
    } catch (err) {
      tableBox.replaceChildren(ui.empty({ kind: "error", title: tx("The history could not be read"), text: err.message }));
      more.hidden = true;
    }
  };
  more.addEventListener("click", once(more, load));
  tableBox.replaceChildren(h("div", { class: "adm-loading", role: "status" }, h("span", { class: "spinner" }), tx("Loading…")));
  load();
  box.append(tableBox, h("div", { class: "adm-more" }, more));
  more.hidden = true;
  return box;
}

// ------------------------------------------------------------------ activity (the audit log)

const AUDIT_ACTIONS = ["namespace.", "token.", "token.create", "token.revoke", "token.rotate", "settings.update", "job.", "backup.", "backup.create", "backup.verify", "backup.restore", "retention.apply", "ha.promote"];

function auditIso(local) {
  if (!local) return undefined;
  const ms = new Date(local).getTime();
  return Number.isFinite(ms) ? new Date(ms).toISOString() : undefined;
}

/** The same filters as the server, for servers that do not filter (no next_before in their answer). */
function auditMatch(e, q) {
  if (q.kind && (q.kind === "action") !== !!e.action) return false;
  if (q.action) { const a = e.action || ""; if (q.action.endsWith(".") ? !a.startsWith(q.action) : a !== q.action) return false; }
  if (q.actor && e.actor !== q.actor) return false;
  if (q.namespace && e.namespace !== q.namespace) return false;
  const t = toMs(e.time);
  if ((q.since || q.until) && !Number.isFinite(t)) return false;
  if (q.since && t < toMs(auditIso(q.since))) return false;
  if (q.until && t > toMs(auditIso(q.until))) return false;
  return true;
}

async function fetchAudit(before) {
  const q = SYS.audit.q;
  if (SYS.audit.legacy !== true) {
    const r = await adminApi("GET", "/v1/admin/audit", { limit: 200, kind: q.kind, action: q.action.trim(), actor: q.actor.trim(), namespace: q.namespace.trim(), since: auditIso(q.since), until: auditIso(q.until), before });
    if ("next_before" in r) { SYS.audit.legacy = false; return r; }
    SYS.audit.legacy = true;
  }
  const r = await adminApi("GET", "/v1/admin/audit", { limit: 500 });
  const trimmed = { ...q, action: q.action.trim(), actor: q.actor.trim(), namespace: q.namespace.trim() };
  return { entries: (r.entries || []).filter((e) => e.tampered || auditMatch(e, trimmed)), dropped: r.dropped, tampered: (r.entries || []).filter((e) => e.tampered).length, next_before: null };
}

function auditDetail(e) {
  const labels = { time: tx("Time"), action: tx("Action"), actor: tx("Actor"), target: tx("Target"), namespace: tx("Namespace"), method: tx("Method"), path: tx("Path"), status: tx("Status"), remote: tx("Client address"), file: tx("File") };
  const rows = Object.entries(e).filter(([k]) => k !== "detail" && k !== "tampered").map(([k, v]) => [labels[k] || k,
    k === "time" ? h("span", {}, ui.time(v, { absolute: true }), h("span", { class: "muted small", text: ` · ${v}` }))
      : v === null || v === undefined ? h("span", { class: "muted", text: "–" }) : h("code", { text: typeof v === "object" ? JSON.stringify(v) : String(v) })]);
  const body = h("div", { class: "adm-form" },
    e.tampered ? ui.notice("bad", tx("Checksum mismatch"), tx("This line was changed or damaged after it was written. Its content cannot be trusted.")) : null,
    ui.kv(rows),
    e.detail !== undefined && e.detail !== null ? ui.panel(tx("Detail"), {}, h("pre", { class: "mono adm-box", text: JSON.stringify(e.detail, null, 2) })) : null,
    !e.tampered && !e.action ? h("p", { class: "muted small", text: tx("Requests are recorded without the token's identity or any secret: method, path, status and client address only.") }) : null);
  ui.drawer(e.tampered ? tx("Damaged audit line") : e.action || `${e.method} ${e.path}`, body, []);
}

function auditTable(entries) {
  return ui.table({
    id: "sys-audit",
    caption: tx("Audit log"),
    rows: entries,
    search: (e) => JSON.stringify(e),
    pageSize: 50,
    onRow: auditDetail,
    rowLabel: (e) => tx("Open the entry of {time}", { time: e.time ? fmtFull(toMs(e.time)) : "–" }),
    empty: { kind: "none", title: tx("No audit entries"), text: tx("Nothing was recorded for these filters.") },
    columns: [
      { key: "time", label: tx("Time"), sort: (e) => (e.time ? toMs(e.time) : null), render: (e) => (e.time ? ui.time(e.time) : h("span", { class: "muted", text: "–" })) },
      { key: "kind", label: tx("Kind"), sort: (e) => (e.tampered ? 0 : e.action ? 1 : 2), render: (e) => (e.tampered ? ui.status("bad", tx("Tampered")) : e.action ? ui.status("info", tx("Action")) : ui.status("off", tx("Request"))) },
      { key: "what", label: tx("What"), sort: (e) => e.action || e.path || "", render: (e) => (e.tampered ? h("span", { class: "muted", text: e.file || "" })
        : e.action ? h("code", { text: e.action }) : h("span", { class: "mono truncate", title: `${e.method} ${e.path}`, text: `${e.method} ${e.path}` })) },
      { key: "actor", label: tx("Actor"), render: (e) => (e.actor ? h("code", { text: e.actor }) : "") },
      { key: "target", label: tx("Target"), optional: true, render: (e) => (e.target ? h("span", { class: "mono truncate", title: e.target, text: e.target }) : "") },
      { key: "namespace", label: tx("Namespace"), optional: true, hidden: true, render: (e) => (e.namespace ? h("code", { text: e.namespace }) : "") },
      { key: "status", label: tx("Status"), num: true, optional: true, render: (e) => (e.status === undefined ? "" : h("span", { class: e.status >= 400 ? "st st-warn" : "", text: String(e.status) })) },
      { key: "remote", label: tx("Client address"), optional: true, hidden: true, render: (e) => (e.remote ? h("code", { text: e.remote }) : "") },
    ],
  });
}

/** Global-only pages opened from an address by an administrator of some namespaces. */
function globalOnly(title) {
  return ui.page({ title, scope: "mine" }, ui.empty({ kind: "forbidden", text: tx("This page is shown to administrators of every namespace (a token with namespaces [\"*\"]).") }));
}

async function renderActivity() {
  if (!adm.me.global) return globalOnly(tx("Activity"));
  const A = SYS.audit;
  const q = A.q;
  const strip = h("div", {});
  const results = h("div", { class: "adm-form", "aria-live": "polite" });
  let rows = [];
  let next = null;
  const drawResults = (r) => {
    const tamperedRows = rows.filter((e) => e.tampered);
    const tampered = typeof r.tampered === "number" ? r.tampered : tamperedRows.length;
    const files = [...new Set(tamperedRows.filter((e) => e.file).map((e) => e.file))];
    const fix = sectionKey(alertKind("audit_dropped").section);
    strip.replaceChildren(ui.attention([
      tampered ? { tone: "bad", title: txn("{n} audit line failed its checksum", "{n} audit lines failed their checksum", tampered, { n: num(tampered) }),
        text: tx("They were changed or damaged after being written. Keep a copy of the audit files (data/audit/ on the server) before anything else, and find out who had access to them.")
          + (files.length ? ` ${tx("Files")}: ${files.join(", ")}` : ""),
        action: tamperedRows.length ? { label: tx("Open"), run: () => auditDetail(tamperedRows[0]) } : null } : null,
      r.dropped ? { tone: "warn", title: txn("{n} audit event was dropped", "{n} audit events were dropped", r.dropped, { n: num(r.dropped) }),
        text: tx("They could not be written, so the trail has gaps since the server started. Check free space and write errors on the data disk."),
        action: fix ? { label: tx("Fix in {section}", { section: ADMIN.sections.get(fix).label }), section: fix } : null } : null,
    ], { ok: tx("Checked: the checksums of the loaded entries and dropped events.") }));
    const more = next ? h("button", { type: "button" }, tx("Load older")) : null;
    more?.addEventListener("click", ui.once(more, async () => {
      try { const r2 = await fetchAudit(next); rows = rows.concat(r2.entries || []); next = r2.next_before || null; drawResults(r2); } catch (err) { toast(err.message); }
    }));
    results.replaceChildren(
      auditTable(rows),
      h("div", { class: "row-end" },
        h("span", { class: "muted small", text: txn("{n} entry loaded", "{n} entries loaded", rows.length, { n: num(rows.length) }) }),
        h("span", { class: "spacer" }), more),
      A.legacy ? h("p", { class: "muted small", text: tx("This server version does not filter the audit log: the newest 500 entries were read and filtered here, and older ones cannot be loaded.") }) : null);
  };
  const load = async () => {
    const r = await fetchAudit(undefined);
    rows = r.entries || []; next = r.next_before || null;
    drawResults(r);
  };

  const kind = ui.select([["", tx("Actions and requests")], ["action", tx("Administrative actions")], ["request", tx("Requests")]], q.kind, { "aria-label": tx("Kind") });
  const action = ui.input({ value: q.action, placeholder: `${tx("Action")} (token.)`, list: "sys-audit-actions", "aria-label": tx("Action"), title: tx("Exact action, or a prefix ending with a dot (token.)") });
  const actions = h("datalist", { id: "sys-audit-actions" }, ...AUDIT_ACTIONS.map((a) => h("option", { value: a })));
  const actor = ui.input({ value: q.actor, placeholder: tx("Actor"), "aria-label": tx("Actor"), title: tx("The token id that acted") });
  const ns = ui.input({ value: q.namespace, placeholder: tx("Namespace"), "aria-label": tx("Namespace") });
  const since = ui.input({ type: "datetime-local", value: q.since });
  const until = ui.input({ type: "datetime-local", value: q.until });
  const apply = h("button", { type: "submit" }, tx("Apply filters"));
  const clear = h("button", { type: "button", class: "ghost" }, tx("Clear filters"));
  const read = () => { q.kind = kind.value; q.action = action.value; q.actor = actor.value; q.namespace = ns.value; q.since = since.value; q.until = until.value; };
  const run = async () => { read(); try { await load(); } catch (err) { results.replaceChildren(ui.empty({ kind: "error", text: err.message })); } };
  apply.addEventListener("click", ui.once(apply, run));
  clear.addEventListener("click", ui.once(clear, async () => {
    for (const el of [kind, action, actor, ns, since, until]) el.value = "";
    await run();
  }));
  const time = ui.fold(tx("More filters"), h("div", { class: "adm-form-grid" },
    ui.field(tx("From"), since, { hint: tx("Your local time") }),
    ui.field(tx("Until"), until, { hint: tx("Your local time") })));
  if (q.since || q.until) time.open = true;
  const form = h("form", { class: "adm-form", "aria-label": tx("Filters"), onsubmit: (ev) => ev.preventDefault() },
    h("div", { class: "adm-table-bar" }, kind, action, actor, ns, h("span", { class: "spacer" }), clear, apply),
    time, actions);
  await load();
  return ui.page({ title: tx("Activity"), scope: "server",
    intro: tx("The audit log: who changed what, and every request to the API."),
    more: tx("The audit log: administrative actions (who changed what) and requests to the API. Entries are checksummed; secrets are never recorded.") },
    strip,
    form,
    results);
}

// ------------------------------------------------------------------ high availability

const REJOIN = "latticelog-server ha rejoin --data <data-dir>";

function roleWord(role) {
  return { standalone: tx("Standalone"), primary: tx("Primary"), replica: tx("Replica"), fenced: tx("Fenced") }[role] || role;
}

function node(title, lines, cls = "") {
  return h("div", { class: `adm-node ${cls}` }, h("strong", { text: title }), ...lines.filter(Boolean).map((l) => (l instanceof Node ? l : h("span", { class: "small muted", text: l }))));
}

function link(state, label) {
  return h("div", { class: `adm-link ${state}`, role: "img", "aria-label": label, title: label });
}

function promoteButton(ha) {
  const b = h("button", { type: "button", class: "danger" }, tx("Promote to primary…"));
  b.addEventListener("click", () => ui.confirm({
    title: tx("Promote to primary"),
    resource: tx("this server (epoch {from} → {to})", { from: ha.epoch, to: Number(ha.epoch) + 1 }),
    impact: [
      tx("This server becomes the primary with the next epoch and starts accepting producers and administrative changes."),
      tx("If the old primary is still running and reachable by producers, both accept writes until it learns of the new epoch (split brain). Stop it or cut it off first."),
      tx("The old primary is fenced as soon as it reaches this server; it must then rejoin as a replica with the command line."),
      tx("Point the producers to this server afterwards. Promotion cannot be undone from the console."),
    ],
    typed: "promote",
    verb: tx("Promote"),
    run: () => act(tx("Promoted"), () => adminApi("POST", "/v1/admin/ha/promote", { confirm: "promote" })),
  }));
  return b;
}

/** Plain explanations of the replication words, shown where they first appear. */
const TERMS = {
  epoch: () => tx("A number raised by each promotion. A primary with an older epoch is refused, so two primaries never write at once."),
  fenced: () => tx("Stopped by a newer primary: it refuses ingestion and administrative changes until it rejoins as a replica."),
  ack: () => tx("Producers that send this header wait until the replica has their records, up to the timeout."),
};

async function renderAvailability() {
  if (!adm.me.global) return globalOnly(tx("High availability"));
  const ha = await adminApi("GET", "/v1/admin/ha");
  noteHa(ha);
  pollPage(15000);
  const repl = Object.entries(ha.replication || {});
  const failingNs = repl.filter(([, r]) => r.state === "Failed");
  const failing = failingNs.length;
  const control = ha.control && Object.keys(ha.control).length ? ha.control : null;
  const linkState = failing || control?.state === "Failed" ? "down" : repl.length || control ? "on" : "none";
  const linkLabel = linkState === "down" ? tx("Replication failing") : linkState === "on" ? tx("Replication running") : tx("No replication reported");
  const epochLine = h("span", { class: "small muted" }, ui.term(tx("Epoch"), TERMS.epoch()), " ", String(ha.epoch ?? "–"));
  const self = (lines) => node(tx("This server · {role}", { role: roleWord(ha.role) }), [epochLine, ...lines], "self");
  const scrollTo = (id) => () => { const el = document.getElementById(id); el?.scrollIntoView({ block: "start" }); el?.querySelector("a, button, [tabindex]")?.focus(); };

  const attention = ui.attention([
    ha.role === "fenced" ? { tone: "bad", title: tx("This server is fenced"),
      text: tx("A replica was promoted with epoch {epoch}, so this server refuses ingestion and administrative changes to avoid two primaries. It stays fenced across restarts.", { epoch: ha.fenced_by_epoch ?? "–" }),
      action: { label: tx("Copy the command"), run: async () => { try { await navigator.clipboard.writeText(REJOIN); toast(tx("Copied")); } catch (err) { toast(err.message); } } } } : null,
    control?.state === "Failed" ? { tone: "bad", title: tx("Control plane not replicated"),
      text: control.last_error || alertKind("control_replication_failed").why, action: { label: tx("Details"), run: scrollTo("sys-ha-topology") } } : null,
    failing ? { tone: "bad", title: `${tx("Replication failing")}: ${txn("{n} namespace failed", "{n} namespaces failed", failing, { n: num(failing) })}`,
      text: failingNs.slice(0, 3).map(([ns, r]) => (r.last_error ? `${ns}: ${r.last_error}` : ns)).join(" · "),
      action: { label: tx("Details"), run: scrollTo("sys-ha-replication") } } : null,
  ], { ok: tx("Checked: fencing and the replication of data and of the control plane.") });

  let topo; let explain;
  if (ha.role === "primary") {
    topo = h("div", { class: "adm-topo pair" },
      self([ha.promoted_at ? h("span", { class: "small muted" }, tx("promoted"), " ", ui.time(ha.promoted_at)) : null]),
      link(linkState, linkLabel),
      node(tx("Replica"), [tx("address set with --replicate-to"), tx("its own state is shown on the replica")]));
    explain = ui.kv([
      [tx("Link"), linkState === "down" ? ui.status("bad", linkLabel) : linkState === "on" ? ui.status("ok", linkLabel) : ui.status("off", linkLabel)],
      [tx("Control plane"), control ? h("span", {}, control.state === "Running" ? ui.status("ok", tx("Replicating")) : ui.status("bad", tx("Failed")),
        control.revision !== null && control.revision !== undefined ? h("span", { class: "muted small", text: tx("revision {revision}", { revision: control.revision }) }) : null) : h("span", { class: "muted", text: tx("not sent yet") })],
      [tx("Replicated acknowledgement"), h("span", {}, ui.term("LatticeLog-Ack: replicated", TERMS.ack()), " ",
        h("span", { class: "muted", text: tx("waits up to {seconds} s", { seconds: ha.replicated_ack_timeout_seconds }) }))],
    ]);
  } else if (ha.role === "replica") {
    topo = h("div", { class: "adm-topo pair" },
      node(tx("Primary"), [tx("sends to this server with epoch {epoch} or newer", { epoch: ha.epoch })]),
      link("none", tx("The replica does not track the primary's connection")),
      self([tx("control plane revision {revision} applied", { revision: ha.applied_revision ?? "–" })]));
    explain = ui.kv([
      [tx("Link"), h("span", { class: "muted", text: tx("A replica does not track the primary's connection: check the link on the primary.") })],
      [tx("Refuses"), tx("producers and administrative changes (409 not_primary), except maintenance of its own copy")],
    ]);
  } else if (ha.role === "fenced") {
    topo = h("div", { class: "adm-topo pair" },
      self([ha.fenced_at ? h("span", { class: "small muted" }, ui.term(tx("fenced"), TERMS.fenced()), " ", ui.time(ha.fenced_at)) : ui.term(tx("fenced"), TERMS.fenced())]),
      link("down", tx("Replaced by a newer primary")),
      node(tx("Newer primary"), [tx("epoch {epoch}", { epoch: ha.fenced_by_epoch ?? "–" }), tx("its address is not known here")], "missing"));
    explain = h("div", { class: "adm-form" },
      h("p", { text: tx("Send producers to the new primary. To reuse this server, stop it and turn it into an empty replica with the command line (not available from the console):") }),
      h("div", { class: "row-end" }, h("code", { class: "mono", text: REJOIN }), ui.copy(REJOIN, tx("Copy the command"))));
  } else {
    topo = h("div", { class: "adm-topo" }, self([tx("standalone: no replica configured")]));
  }

  const replTable = repl.length || ha.role === "primary" ? ui.panel(tx("Replication by namespace"), { id: "sys-ha-replication", note: tx("Asynchronous: lag is the number of records not yet on the replica") }, ui.table({
    id: "sys-replication", caption: tx("Replication by namespace"),
    rows: repl.map(([ns, r]) => ({ ns, ...r })),
    search: (r) => `${r.ns} ${r.last_error || ""}`,
    filters: [{ key: "state", label: tx("State"), options: [["Running", tx("Replicating")], ["Failed", tx("Failed")]], test: (r, v) => r.state === v }],
    empty: { kind: "none", title: tx("Nothing replicated yet") },
    columns: [
      { key: "ns", label: tx("Namespace"), render: (r) => h("code", { text: r.ns }) },
      { key: "state", label: tx("State"), render: (r) => (r.state === "Running" ? ui.status("ok", tx("Replicating")) : ui.status("bad", tx("Failed"))) },
      { key: "lag_records", label: tx("Lag (records)"), num: true, render: (r) => h("span", { class: r.lag_records > 0 ? "st st-warn" : "", text: num(r.lag_records) }) },
      { key: "replicated_through", label: tx("Replicated through"), num: true, optional: true, sort: (r) => Number(r.replicated_through), render: (r) => h("code", { text: r.replicated_through }) },
      { key: "last_error", label: tx("Last error"), cls: "wrap", render: (r) => r.last_error || "" },
    ],
  })) : null;

  const standalone = ha.role === "standalone" ? ui.fold(tx("This server runs alone: how to add a replica"),
    h("p", { text: tx("No replica is configured, so if this server or its disk is lost, data since the last backup is lost too.") }),
    h("div", { class: "adm-cols-2" },
      ui.panel(tx("What replication gives"), {}, h("ul", {},
        h("li", { text: tx("One replica receives every namespace and the control plane (namespaces, tokens, settings, jobs) asynchronously.") }),
        h("li", { text: tx("Manual promotion, or automatic with a third server as witness; epochs fence the old primary.") }),
        h("li", { text: tx("Producers can ask to wait for the replica with LatticeLog-Ack: replicated.") }),
        h("li", { text: tx("It is not a cluster: no quorum, one replica only.") }))),
      ui.panel(tx("How to set it up"), { note: tx("Startup options; not changeable from the console") }, h("ol", {},
        h("li", {}, tx("Add a token with the replicate scope and namespaces [\"*\"] to the replica's tokens file (managed tokens cannot carry replicate)."), " "),
        h("li", {}, tx("Start the replica with"), " ", h("code", { text: "--replica" }), "."),
        h("li", {}, tx("Start the primary with"), " ", h("code", { text: "--replicate-to https://replica:7400" }), " ", tx("and"), " ", h("code", { text: "LATTICELOG_REPLICA_TOKEN=<secret>" }), "."),
        h("li", { text: tx("After the first start, data/ha.json decides the role, not the flags.") }))))) : null;

  return ui.page({ title: tx("High availability"), scope: "node",
    intro: ha.lease ? tx("One primary copies every namespace and its configuration to one replica; a witness decides which one writes, and the replica takes over on its own.") : tx("One primary copies every namespace and its configuration to one replica; promotion is manual."),
    more: ha.lease ? [tx("With a witness, the primary writes only while it holds its lease, and the replica is promoted once that lease has run out. Without the witness nobody writes and nobody is promoted. See docs/operations/replication.md."),
      tx("With the default acknowledgement, a failover loses what the replica had not received yet.")]
      : [tx("One primary replicates every namespace and its configuration to one replica. Promotion is manual; epochs keep an old primary from writing once a replica has been promoted."),
      tx("Not implemented: promotion is a manual decision, and there is one replica. An old primary that cannot reach the promoted server keeps acknowledging writes sent with the default acknowledgement until it does; writes sent with LatticeLog-Ack: replicated are never confirmed by it. See docs/operations/replication.md.")],
    actions: ha.role === "replica" ? [promoteButton(ha)] : [] },
    attention,
    ui.panel(tx("Topology"), { id: "sys-ha-topology" }, topo, explain),
    ha.lease ? ui.panel(tx("Lease"), { id: "sys-ha-lease" }, h("div", { class: "adm-box" }, ui.kv([
      [tx("Witness"), h("code", { text: ha.lease.witness })],
      [tx("Automatic failover"), ha.lease.automatic_failover ? ui.status("ok", tx("On")) : ui.status("off", tx("Off"))],
      ...(ha.role === "primary" ? [[tx("Lease"), ha.lease.held ? ui.status("ok", tx("Held by this server")) : ui.status("bad", tx("Not held: writes are refused"))]] : []),
      ...(ha.lease.held ? [[tx("Valid for"), tx("{ms} ms", { ms: num(ha.lease.valid_for_ms ?? 0) })]] : []),
      [tx("Last renewal"), ha.lease.last_renewal ? ui.time(ha.lease.last_renewal) : "–"],
      [tx("Automatic promotions"), num(ha.lease.automatic_promotions ?? 0)],
      ...(ha.lease.last_error ? [[tx("Last error"), h("span", { class: "st st-warn", text: ha.lease.last_error })]] : []),
    ]))) : null,
    ha.witness ? ui.panel(tx("Witness"), { id: "sys-ha-witness" }, h("div", { class: "adm-box" }, ui.kv([
      [tx("Epoch"), num(ha.witness.epoch ?? 0)],
      [tx("Primary"), ha.witness.holder ? h("code", { text: ha.witness.holder }) : "–"],
    ]))) : null,
    ha.role === "replica" ? ui.notice("warn", tx("Promote only when the primary is lost"),
      tx("Promotion makes this server accept writes. If the old primary still runs, stop it or cut it off from producers first: until it reaches this server it keeps accepting writes, which this server never sees.")) : null,
    standalone,
    replTable);
}

// ------------------------------------------------------------------ configuration (server.toml from the console)

I18N.add({
  "Configuration": "Configuración",
  "What this server reads when it starts: backup folders, S3 and replication. Saved in server.toml; keys and tokens go to the secret store, never to the file.": "Lo que este servidor lee al arrancar: carpetas de backup, S3 y replicación. Se guarda en server.toml; las claves y los tokens van al almacén de secretos, nunca al archivo.",
  "Changes here apply when the server starts again. A value set on the command line or in the environment wins over the file: the page marks it, and changing it here has no effect until it is removed there.": "Los cambios de aquí se aplican cuando el servidor vuelve a arrancar. Un valor fijado en la línea de comandos o en el entorno gana sobre el archivo: la página lo marca, y cambiarlo aquí no tiene efecto hasta que se quite de allí.",
  "Secrets are stored per machine: on Windows encrypted with DPAPI in a folder only SYSTEM, Administrators and the server's account can open; elsewhere in files only the server's user can read. They are never shown again.": "Los secretos se guardan por máquina: en Windows cifrados con DPAPI en una carpeta que solo pueden abrir SYSTEM, los administradores y la cuenta del servidor; en otros sistemas, en archivos que solo puede leer el usuario del servidor. Nunca se vuelven a mostrar.",
  "Restart needed": "Hace falta reiniciar",
  "Saved changes apply when the server starts again.": "Los cambios guardados se aplican cuando el servidor vuelve a arrancar.",
  "Restart now": "Reiniciar ahora",
  "Restart the server": "Reiniciar el servidor",
  "The server stops, and its service manager starts it again with the saved configuration.": "El servidor se detiene y su gestor de servicios lo vuelve a arrancar con la configuración guardada.",
  "Producers and readers are refused for a few seconds; producers that retry lose nothing.": "Los productores y lectores se rechazan durante unos segundos; los productores que reintentan no pierden nada.",
  "Restart": "Reiniciar",
  "Restarting the server…": "Reiniciando el servidor…",
  "The server is back": "El servidor ha vuelto",
  "The server did not come back within two minutes: check its log": "El servidor no volvió en dos minutos: revisa su log",
  "The configuration file cannot be read": "No se puede leer el archivo de configuración",
  "Fix it by hand first: the console does not overwrite a file it cannot read.": "Corrígelo a mano primero: la consola no sobrescribe un archivo que no puede leer.",
  "Read from {file}. The values of the running server are shown under each field when they differ.": "Leído de {file}. Bajo cada campo se muestra el valor con el que corre el servidor cuando es distinto.",
  "Backup folder": "Carpeta de backups",
  "Where backups are written. Relative to the data folder unless absolute. Empty: no backups.": "Dónde se escriben los backups. Relativa a la carpeta de datos salvo que sea absoluta. Vacía: sin backups.",
  "Archive folder": "Carpeta de archivo",
  "Where retention copies segments before removing them, for policies that archive. Empty: no archiving.": "Dónde la retención copia los segmentos antes de quitarlos, para las políticas que archivan. Vacía: sin archivado.",
  "S3 storage": "Almacenamiento S3",
  "s3://bucket/prefix: each backup and archive is copied there. Needs a backup folder.": "s3://bucket/prefijo: cada backup y archivo se copia allí. Necesita una carpeta de backups.",
  "Storage tiers": "Niveles de almacenamiento",
  "s3://bucket/prefix for warm and cold segments, still searchable.": "s3://bucket/prefijo para los segmentos templados y fríos, que se siguen pudiendo buscar.",
  "Tier cache (MB)": "Caché de niveles (MB)",
  "Remote blocks kept on local disk. Empty: 1024.": "Bloques remotos guardados en el disco local. Vacío: 1024.",
  "Endpoint": "Endpoint",
  "Empty: AWS. Otherwise https://host[:port] of an S3-compatible service.": "Vacío: AWS. Si no, https://host[:puerto] de un servicio compatible con S3.",
  "Region": "Región",
  "Empty: us-east-1.": "Vacío: us-east-1.",
  "Addressing": "Direccionamiento",
  "Automatic": "Automático",
  "Path-style": "Por ruta",
  "Virtual-hosted": "Por subdominio",
  "Automatic: virtual-hosted on AWS, path-style on any other endpoint.": "Automático: por subdominio en AWS, por ruta en cualquier otro endpoint.",
  "S3 keys": "Claves de S3",
  "Access key": "Clave de acceso",
  "Secret key": "Clave secreta",
  "Session token": "Token de sesión",
  "Optional, for temporary credentials.": "Opcional, para credenciales temporales.",
  "Role": "Rol",
  "Primary: copies every namespace to one replica. Replica: receives from a primary and refuses producers until promoted.": "Primario: copia cada namespace a una réplica. Réplica: recibe de un primario y rechaza productores hasta que se promueve.",
  "Replica address": "Dirección de la réplica",
  "The replica's address, such as https://replica:7400.": "La dirección de la réplica, como https://replica:7400.",
  "Windows starts the LatticeLogServer service again.": "Windows vuelve a arrancar el servicio LatticeLogServer.",
  "The systemd unit starts the server again.": "La unidad de systemd vuelve a arrancar el servidor.",
  "The service manager starts the server again (LATTICELOG_SUPERVISED=1).": "El gestor de servicios vuelve a arrancar el servidor (LATTICELOG_SUPERVISED=1).",
  "Nothing would start this server again: restart it the way it was started (latticelog-server restart, docker compose restart, or stop and start it).": "Nada volvería a arrancar este servidor: reinícialo como se arrancó (latticelog-server restart, docker compose restart, o detenlo y arráncalo).",
  "Replicated acknowledgement waits up to": "La confirmación replicada espera hasta",
  "A duration such as 10s or 500ms. Empty: 10s.": "Una duración como 10s o 500ms. Vacío: 10s.",
  "Replica token": "Token de la réplica",
  "A token of the replica with the replicate scope for every namespace.": "Un token de la réplica con el ámbito replicate para todos los namespaces.",
  "Stored: type to replace it": "Guardado: escribe para reemplazarlo",
  "Set by the environment of the server": "Fijado por el entorno del servidor",
  "Remove the stored value": "Quitar el valor guardado",
  "Set on the command line or in the environment: this field does not apply": "Fijado en la línea de comandos o en el entorno: este campo no se aplica",
  "Running with: {value}": "Corriendo con: {value}",
  "Save configuration": "Guardar la configuración",
  "Configuration saved": "Configuración guardada",
  "Configuration saved: restart to apply it": "Configuración guardada: reinicia para aplicarla",
  "Fix the marked field": "Corrige el campo marcado",
  "{n} change waits for a restart": "{n} cambio espera un reinicio",
  "{n} changes wait for a restart": "{n} cambios esperan un reinicio",
  "Checked: the configuration file, and what waits for a restart.": "Comprobado: el archivo de configuración y lo que espera un reinicio.",
});

/** How the server comes back after a restart, in the reader's language. */
function restartHint(restart) {
  const hints = {
    "windows-service": tx("Windows starts the LatticeLogServer service again."),
    systemd: tx("The systemd unit starts the server again."),
    declared: tx("The service manager starts the server again (LATTICELOG_SUPERVISED=1)."),
  };
  return hints[restart?.supervisor] || tx("Nothing would start this server again: restart it the way it was started (latticelog-server restart, docker compose restart, or stop and start it).");
}

/** Polls the server until it answers again after a restart; true when it did. */
async function waitForServer(ms = 120000) {
  const end = Date.now() + ms;
  await new Promise((r) => setTimeout(r, 1500));
  while (Date.now() < end) {
    try { await adminApi("GET", "/v1/whoami"); return true; } catch { await new Promise((r) => setTimeout(r, 1000)); }
  }
  return false;
}

function confirmRestart(restart) {
  ui.confirm({
    title: tx("Restart the server"), danger: false, verb: tx("Restart"),
    impact: [tx("The server stops, and its service manager starts it again with the saved configuration."),
      tx("Producers and readers are refused for a few seconds; producers that retry lose nothing."), restartHint(restart)],
    run: async () => {
      await adminApi("POST", "/v1/admin/server-config/restart");
      toast(tx("Restarting the server…"));
      const back = await ui.track(tx("Restarting the server…"), waitForServer());
      toast(back ? tx("The server is back") : tx("The server did not come back within two minutes: check its log"));
      if (back) await renderAdmin(true);
    },
  });
}

async function renderConfiguration() {
  if (!adm.me.global) return globalOnly(tx("Configuration"));
  const view = await adminApi("GET", "/v1/admin/server-config");
  const v = view.values || {};
  const overridden = new Set(view.overridden || []);
  const fields = {};

  /** A field of the file, with what the running server uses when it differs and whether the file applies at all. */
  const field = (key, label, control, hint) => {
    const notes = [];
    if (overridden.has(key)) notes.push(h("span", { class: "muted small", text: tx("Set on the command line or in the environment: this field does not apply") }));
    else if ((view.pending || []).includes(key)) {
      const running = view.running?.[key];
      notes.push(h("span", { class: "muted small", text: tx("Running with: {value}", { value: running === null || running === undefined ? tx("not set") : String(running) }) }));
    }
    const f = ui.field(label, control, { hint });
    f.append(...notes);
    fields[key] = f;
    return f;
  };
  const text = (key, attrs = {}) => ui.input({ value: v[key] ?? "", class: "mono", name: key, ...attrs });

  const backupDir = text("backup_dir", { placeholder: "backups" });
  const archiveDir = text("archive_dir", { placeholder: "archive" });
  const remote = text("remote_backup", { placeholder: "s3://bucket/prefix" });
  const tiers = text("tier_storage", { placeholder: "s3://bucket/prefix" });
  const cache = ui.input({ type: "number", min: "16", step: "1", value: v.tier_cache_mb ?? "", placeholder: "1024", name: "tier_cache_mb" });
  const endpoint = text("s3_endpoint", { placeholder: "https://s3.example.com" });
  const region = text("s3_region", { placeholder: "us-east-1" });
  const style = ui.select([["", tx("Automatic")], ["path", tx("Path-style")], ["virtual", tx("Virtual-hosted")]],
    v.s3_path_style === true ? "path" : v.s3_path_style === false ? "virtual" : "", { name: "s3_path_style" });
  let role = v.replica ? "replica" : v.replicate_to ? "primary" : "standalone";
  const target = text("replicate_to", { placeholder: "https://replica:7400" });
  const ack = text("replicated_ack_timeout", { placeholder: "10s" });

  /** A secret: write-only. Empty keeps the stored value; "remove" deletes it. Values never come back from the server. */
  const secrets = {};
  const secret = (name, label, hint) => {
    const s = view.secrets?.[name] || {};
    const fromEnv = s.source === "environment";
    const input = ui.input({ type: "password", autocomplete: "new-password", name, disabled: fromEnv,
      placeholder: fromEnv ? tx("Set by the environment of the server") : s.set ? tx("Stored: type to replace it") : tx("Not set") });
    const remove = s.source === "store" ? ui.check(tx("Remove the stored value"), false) : null;
    remove?.input.addEventListener("change", () => { input.disabled = remove.input.checked; if (remove.input.checked) input.value = ""; });
    secrets[name] = { input, remove };
    const f = ui.field(label, input, { hint });
    if (remove) f.append(remove);
    if ((view.pending || []).includes(`secret:${name}`)) f.append(h("span", { class: "muted small", text: tx("Saved changes apply when the server starts again.") }));
    fields[name] = f;
    return f;
  };

  const roleTarget = h("div", { class: "adm-form-grid" });
  const drawRole = () => {
    roleTarget.replaceChildren(...(role === "primary" ? [
      field("replicate_to", tx("Replica address"), target, tx("The replica's address, such as https://replica:7400.")),
      field("replicated_ack_timeout", tx("Replicated acknowledgement waits up to"), ack, tx("A duration such as 10s or 500ms. Empty: 10s.")),
      secret("replica_token", tx("Replica token"), tx("A token of the replica with the replicate scope for every namespace.")),
    ] : []));
  };
  const roleSwitch = ui.segmented([["standalone", tx("Standalone")], ["primary", tx("Primary")], ["replica", tx("Replica")]], role, (next) => { role = next; drawRole(); }, tx("Role"));
  drawRole();

  const values = () => {
    const t = (input) => input.value.trim() || null;
    return {
      backup_dir: t(backupDir), archive_dir: t(archiveDir), remote_backup: t(remote), tier_storage: t(tiers),
      tier_cache_mb: cache.value.trim() === "" ? null : Number(cache.value),
      s3_endpoint: t(endpoint), s3_region: t(region), s3_path_style: style.value === "path" ? true : style.value === "virtual" ? false : null,
      replicate_to: role === "primary" ? t(target) : null, replica: role === "replica",
      replicated_ack_timeout: role === "primary" ? t(ack) : null,
    };
  };
  const secretChanges = () => {
    const out = {};
    for (const [name, { input, remove }] of Object.entries(secrets)) {
      if (remove?.input.checked) out[name] = null;
      else if (!input.disabled && input.value.trim()) out[name] = input.value.trim();
    }
    return out;
  };

  const save = h("button", { type: "button", class: "primary", disabled: !!view.file_error }, tx("Save configuration"));
  save.addEventListener("click", once(save, async () => {
    for (const f of Object.values(fields)) f.setError("");
    try {
      const out = await ui.track(tx("Save configuration"), adminApi("PUT", "/v1/admin/server-config", {}, { values: values(), secrets: secretChanges() }));
      for (const { input } of Object.values(secrets)) input.value = "";
      toast(out.restart_required ? tx("Configuration saved: restart to apply it") : tx("Configuration saved"));
      await renderAdmin(true);
    } catch (err) {
      const f = fields[err.data?.field];
      if (f) { f.setError(err.message); f.querySelector("input, select")?.focus(); toast(tx("Fix the marked field")); } else toast(err.message);
    }
  }));

  const pending = (view.pending || []).length;
  const strip = ui.attention([
    view.file_error ? { tone: "bad", title: tx("The configuration file cannot be read"), text: `${view.file_error} ${tx("Fix it by hand first: the console does not overwrite a file it cannot read.")}` } : null,
    pending ? { tone: "warn", title: `${tx("Restart needed")}: ${txn("{n} change waits for a restart", "{n} changes wait for a restart", pending, { n: num(pending) })}`,
      text: view.restart.supported ? tx("Saved changes apply when the server starts again.") : restartHint(view.restart),
      action: view.restart.supported ? { label: tx("Restart now"), run: () => confirmRestart(view.restart) } : null } : null,
  ], { ok: tx("Checked: the configuration file, and what waits for a restart.") });

  return ui.page({ title: tx("Configuration"), scope: "node",
    intro: tx("What this server reads when it starts: backup folders, S3 and replication. Saved in server.toml; keys and tokens go to the secret store, never to the file."),
    more: [tx("Changes here apply when the server starts again. A value set on the command line or in the environment wins over the file: the page marks it, and changing it here has no effect until it is removed there."),
      tx("Secrets are stored per machine: on Windows encrypted with DPAPI in a folder only SYSTEM, Administrators and the server's account can open; elsewhere in files only the server's user can read. They are never shown again.")] },
  strip,
  ui.panel("", { note: tx("Read from {file}. The values of the running server are shown under each field when they differ.", { file: view.file }) },
    h("form", { class: "adm-form", id: "server-config", onsubmit: (ev) => ev.preventDefault() },
      configFieldset(tx("Backups"), h("div", { class: "adm-form-grid" },
        field("backup_dir", tx("Backup folder"), backupDir, tx("Where backups are written. Relative to the data folder unless absolute. Empty: no backups.")),
        field("archive_dir", tx("Archive folder"), archiveDir, tx("Where retention copies segments before removing them, for policies that archive. Empty: no archiving.")))),
      configFieldset(tx("S3 storage"),
        h("div", { class: "adm-form-grid" },
          field("remote_backup", tx("Remote copies"), remote, tx("s3://bucket/prefix: each backup and archive is copied there. Needs a backup folder.")),
          field("tier_storage", tx("Storage tiers"), tiers, tx("s3://bucket/prefix for warm and cold segments, still searchable.")),
          field("tier_cache_mb", tx("Tier cache (MB)"), cache, tx("Remote blocks kept on local disk. Empty: 1024."))),
        h("div", { class: "adm-form-grid" },
          field("s3_endpoint", tx("Endpoint"), endpoint, tx("Empty: AWS. Otherwise https://host[:port] of an S3-compatible service.")),
          field("s3_region", tx("Region"), region, tx("Empty: us-east-1.")),
          field("s3_path_style", tx("Addressing"), style, tx("Automatic: virtual-hosted on AWS, path-style on any other endpoint."))),
        h("div", { class: "adm-form-grid", role: "group", "aria-label": tx("S3 keys") },
          secret("s3_access_key", tx("Access key")),
          secret("s3_secret_key", tx("Secret key")),
          secret("s3_session_token", tx("Session token"), tx("Optional, for temporary credentials.")))),
      configFieldset(tx("Replication"),
        ui.field(tx("Role"), roleSwitch, { hint: tx("Primary: copies every namespace to one replica. Replica: receives from a primary and refuses producers until promoted.") }),
        roleTarget),
      h("div", { class: "row-end" }, save))));
}

function configFieldset(legend, ...children) {
  return h("fieldset", { class: "adm-fieldset" }, h("legend", { text: legend }), ...children);
}

// ------------------------------------------------------------------ registration

ADMIN.section({ key: "overview", group: "system", label: tx("Overview"), icon: "server", hotkey: "i", render: renderOverview });
ADMIN.section({ key: "alerts", group: "system", label: tx("Alerts"), icon: "bell", hotkey: "l", render: renderAlerts, badge: () => alertBadge() });
ADMIN.section({ key: "activity", group: "system", label: tx("Activity"), icon: "activity", hotkey: "c", render: renderActivity, visible: () => !!adm.me?.global });
ADMIN.section({ key: "availability", group: "system", label: tx("High availability"), icon: "nodes", hotkey: "h", render: renderAvailability, badge: haBadge, visible: () => !!adm.me?.global });
ADMIN.section({ key: "configuration", group: "system", label: tx("Configuration"), icon: "gear", hotkey: "e", render: renderConfiguration, visible: () => !!adm.me?.global });

})();
