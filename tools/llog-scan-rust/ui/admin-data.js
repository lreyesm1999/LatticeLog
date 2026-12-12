// LatticeLog console, administration: data sections (namespaces, storage, retention). Loaded after admin.js.
"use strict";

I18N.add({
  "Start the server with --encrypt-data and a key provider (--encryption-key-file, --key-command or --kms).": "Inicia el servidor con --encrypt-data y un proveedor de claves (--encryption-key-file, --key-command o --kms).",
  "Start the server with --tier-storage s3://bucket/prefix, then give namespaces a tiering policy.": "Inicia el servidor con --tier-storage s3://bucket/prefijo y luego da a los namespaces una política de niveles.",
  "Block cache": "Caché de bloques",
  "{hits} hits · {misses} misses · {used} of {limit}": "{hits} aciertos · {misses} fallos · {used} de {limit}",
  "Where the data lives and how much space it takes.": "Dónde están los datos y cuánto espacio ocupan.",
  "Rules by severity, service or attribute (a filter) rewrite a segment to drop only the expired records; event references do not change. Holds on records protect what matches them.": "Las reglas por severidad, servicio o atributo (un filtro) reescriben un segmento para quitar solo los registros vencidos; las referencias de los eventos no cambian. Las retenciones sobre registros protegen lo que coincide con ellas.",
  "Batches since start": "Lotes desde el inicio",
  "Last batch": "Último lote",
  "Last producer sequence": "Última secuencia del productor",
  "Listed below": "Listados abajo",
  "Measured on all {n} blocks.": "Medido sobre los {n} bloques.",
  "Measured on {n} of {total} blocks, spread over the namespace.": "Medido sobre {n} de {total} bloques, repartidos por el namespace.",
  "No compressed blocks yet": "Aún no hay bloques comprimidos",
  "No producer has written here yet": "Ningún productor ha escrito aquí todavía",
  "Producer": "Productor",
  "Records since start": "Registros desde el inicio",
  "The last sequence of each producer is kept with the data. Batches, records and the last batch are counted in memory and start again when the server restarts.": "La última secuencia de cada productor se guarda con los datos. Los lotes, los registros y el último lote se cuentan en memoria y vuelven a empezar cuando el servidor se reinicia.",
  "The {shown} seen most recently, of {n}": "Los {shown} vistos más recientemente, de {n}",
  "not since the server started": "no desde que arrancó el servidor",
  "{raw} of records in {stored}": "{raw} de registros en {stored}",
  "0 to 10; waits 30 s, doubling up to 1 h": "De 0 a 10; espera 30 s y duplica hasta 1 h",
  "5 numeric fields: minute hour day month weekday, in UTC": "5 campos numéricos: minuto hora día mes día-de-la-semana, en UTC",
  "A deleted namespace stays recoverable for a while": "Un namespace eliminado se puede recuperar durante un tiempo",
  "A deleted namespace stays recoverable for {days} days": "Un namespace eliminado se puede recuperar durante {days} días",
  "A namespace with this name already exists": "Ya existe un namespace con este nombre",
  "A number above 0": "Un número mayor que 0",
  "A positive number and a unit: s, m, h, d or w (e.g. 30d)": "Un número positivo y una unidad: s, m, h, d o w (p. ej. 30d)",
  "A retention job applies each namespace's policy (or the server default). Namespaces under legal hold or without a policy are skipped.": "Un job de retención aplica la política de cada namespace (o la predeterminada del servidor). Se omiten los namespaces con retención legal o sin política.",
  "A retention job that runs next may delete segments the hold was keeping.": "El próximo job de retención puede eliminar segmentos que la retención legal conservaba.",
  "A whole number from 0 to 10": "Un número entero de 0 a 10",
  "A whole number from 1 to 4096": "Un número entero de 1 a 4096",
  "A whole number of MB, 1 or more": "Un número entero de MB, 1 o más",
  "Actions": "Acciones",
  "Active": "Activo",
  "Active key": "Clave activa",
  "Adjacent sealed segments are merged up to this size (1 to 4096)": "Los segmentos sellados contiguos se unen hasta este tamaño (de 1 a 4096)",
  "Alert threshold": "Umbral de alerta",
  "All jobs": "Todos los jobs",
  "All namespaces": "Todos los namespaces",
  "Applies": "Se aplica",
  "Apply retention to {ns}": "Aplicar retención a {ns}",
  "Applying will fail": "La aplicación fallará",
  "Archive": "Archivo histórico",
  "At 80 % or more": "Al 80 % o más",
  "At least 1m; e.g. 6h, 1d": "Al menos 1m; p. ej. 6h, 1d",
  "At most 32 labels": "Como máximo 32 etiquetas",
  "Back to namespaces": "Volver a namespaces",
  "Backup, archive and trash directories are server-wide: their sizes are shown to administrators of every namespace.": "Los directorios de backups, archivo histórico y papelera son de todo el servidor: sus tamaños se muestran a los administradores de todos los namespaces.",
  "Backups and archives": "Backups y archivos históricos",
  "Backups and archives keep their copies: a backup can still be restored as a new namespace.": "Los backups y archivos históricos conservan sus copias: un backup se puede seguir restaurando como un namespace nuevo.",
  "Backups and archives keep their copies; a replica moves its copy to its own trash.": "Los backups y archivos históricos conservan sus copias; una réplica mueve su copia a su propia papelera.",
  "Backups on this server": "Backups en este servidor",
  "Being deleted": "Eliminándose",
  "Being moved to the trash": "Moviéndose a la papelera",
  "Being written": "En escritura",
  "Best compression; takes longest": "La mejor compresión; la que más tarda",
  "Bring the namespace back from the trash": "Recupera el namespace de la papelera",
  "Cancelled": "Cancelada",
  "Change in settings": "Cambiar en la configuración",
  "Closed and read-only; retention removes whole sealed segments": "Cerrados y de solo lectura; la retención elimina segmentos sellados completos",
  "Compact": "Compactar",
  "Compact {ns}": "Compactar {ns}",
  "Compaction of {ns}": "Compactación de {ns}",
  "Compact…": "Compactar…",
  "Copied and verified first when the policy says archive": "Se copian y verifican antes cuando la política indica archivar",
  "Copies and encryption": "Copias y cifrado",
  "Copies outside this store are not affected: backups, archives, exports, replicas and producer stores.": "Las copias fuera de este almacén no se ven afectadas: backups, archivos históricos, exportaciones, réplicas y almacenes de los productores.",
  "Could not be read": "No se pudo leer",
  "Create namespace": "Crear namespace",
  "Create namespace {ns}": "Crear el namespace {ns}",
  "Create schedule": "Crear programación",
  "Created by its first batch": "Creado por su primer lote",
  "Critical alert below this free space": "Alerta crítica por debajo de este espacio libre",
  "Cron (UTC)": "Cron (UTC)",
  "Cron expression": "Expresión cron",
  "Data disk {pct} used": "Disco de datos usado al {pct}",
  "Data lifecycle": "Ciclo de vida de los datos",
  "Delete or move data, apply retention, or add disk before writes fail.": "Elimina o mueve datos, aplica la retención o añade disco antes de que fallen las escrituras.",
  "Delete segments": "Eliminar segmentos",
  "Deleted": "Eliminado",
  "Deleted {when}. Recover brings it back with its data and settings.": "Eliminado el {when}. Recuperar lo devuelve con sus datos y su configuración.",
  "Deleted {when}. Recoverable at least until {until}; after that a purge_trash job removes it.": "Eliminado el {when}. Se puede recuperar al menos hasta el {until}; después, un job purge_trash lo elimina.",
  "Deletes": "Elimina",
  "Directories": "Directorios",
  "Disabled": "Deshabilitado",
  "Discard changes": "Descartar cambios",
  "Disk capacity is shown to administrators of every namespace": "La capacidad del disco se muestra a los administradores de todos los namespaces",
  "Edit in settings": "Editar en la configuración",
  "Edit policy": "Editar política",
  "Edit quota": "Editar la cuota",
  "Edit settings": "Editar la configuración",
  "Effect": "Efecto",
  "Encrypted backups": "Backups cifrados",
  "Encryption at rest": "Cifrado en reposo",
  "Erase by filter…": "Suprimir por filtro…",
  "Erase for good": "Suprimir definitivamente",
  "Erase records": "Suprimir registros",
  "Erase records of {ns}": "Suprimir registros de {ns}",
  "Erase…": "Suprimir…",
  "every {every}": "cada {every}",
  "Fails: no archive directory": "Fallará: sin directorio de archivo histórico",
  "Fast": "Rápida",
  "Filter: {filter}": "Filtro: {filter}",
  "First record": "Primer registro",
  "For all producers together; empty for no limit": "Para todos los productores juntos; vacío para no limitar",
  "For namespaces without their own policy": "Para los namespaces sin política propia",
  "Free": "Libre",
  "Free space is below the configured minimum": "El espacio libre está por debajo del mínimo configurado",
  "Free space, directories and remote copies checked.": "Se revisaron el espacio libre, los directorios y las copias remotas.",
  "Held": "Retenido",
  "Hot tier: the data disk": "Nivel caliente: el disco de datos",
  "How data moves through its life": "Cómo se mueven los datos a lo largo de su vida",
  "Identity": "Identidad",
  "In the trash": "En la papelera",
  "Ingest": "Ingesta",
  "Ingestion and reading are refused until the move finishes.": "La ingesta y la lectura se rechazan hasta que termine el traslado.",
  "Ingestion is refused above it; empty for no quota": "La ingesta se rechaza por encima; vacío para no tener cuota",
  "Ingestion is refused at 100 %": "La ingesta se rechaza al 100 %",
  "Interrupted": "Interrumpida",
  "It can be recovered for {days} days with Recover; after that a purge_trash job removes it for good.": "Se puede recuperar durante {days} días con Recuperar; después, un job purge_trash lo elimina definitivamente.",
  "It can be recovered until the trash is purged.": "Se puede recuperar hasta que se purgue la papelera.",
  "Jobs could not be loaded": "No se pudieron cargar los jobs",
  "Keys loaded": "Claves cargadas",
  "Labels": "Etiquetas",
  "Largest namespaces": "Namespaces más grandes",
  "Last result": "Último resultado",
  "Last sequence {seq}": "Última secuencia {seq}",
  "Last upload": "Última subida",
  "LatticeLog data": "Datos de LatticeLog",
  "Less than 10 % of the data disk is free": "Queda menos del 10 % libre en el disco de datos",
  "Lift the hold": "Levantar la retención",
  "Lift the legal hold": "Levantar la retención legal",
  "Light compression; shortest run": "Compresión ligera; la ejecución más corta",
  "Limits": "Límites",
  "Limits placed over your namespaces": "Límites puestos sobre tus namespaces",
  "Line {n}: keys up to 64 and values up to 256 characters": "Línea {n}: claves de hasta 64 y valores de hasta 256 caracteres",
  "Line {n}: the key {key} is repeated": "Línea {n}: la clave {key} está repetida",
  "Line {n}: write key=value": "Línea {n}: escribe clave=valor",
  "Listing segments needs the read scope; this token does not have it for {ns}.": "Listar segmentos requiere el permiso de lectura; este token no lo tiene para {ns}.",
  "Live data": "Datos en vivo",
  "Measured": "Medido",
  "Merges": "Uniones",
  "Mode": "Modo",
  "Namespace sections": "Secciones del namespace",
  "Namespace trash": "Papelera de namespaces",
  "Namespace {ns} created": "Namespace {ns} creado",
  "Namespace {ns} disabled": "Namespace {ns} deshabilitado",
  "Namespace {ns} enabled": "Namespace {ns} habilitado",
  "Namespace {ns} moved to the trash": "Namespace {ns} movido a la papelera",
  "Namespace {ns} purged": "Namespace {ns} purgado",
  "Namespace {ns} recovered": "Namespace {ns} recuperado",
  "Namespace {ns} saved": "Namespace {ns} guardado",
  "Never run": "Nunca ejecutado",
  "New namespace": "Nuevo namespace",
  "New records are refused; reading and administration keep working. Enable it to accept records again.": "Se rechazan registros nuevos; la lectura y la administración siguen funcionando. Habilítalo para volver a aceptar registros.",
  "Next runs ({tz})": "Próximas ejecuciones ({tz})",
  "No": "No",
  "No archive directory: removed segments are not kept": "Sin directorio de archivo histórico: los segmentos eliminados no se conservan",
  "No data stored yet": "Todavía no hay datos guardados",
  "No issues found": "No se encontraron problemas",
  "No limit": "Sin límite",
  "No minimum free space is set.": "No hay un espacio libre mínimo configurado.",
  "No namespaces": "No hay namespaces",
  "No namespaces yet": "Todavía no hay namespaces",
  "no own policy": "sin política propia",
  "No policy applies": "No se aplica ninguna política",
  "No quota": "Sin cuota",
  "No reason given": "Sin motivo indicado",
  "No record matches this filter": "Ningún registro coincide con este filtro",
  "No retention job": "No hay job de retención",
  "No segments to show": "No hay segmentos que mostrar",
  "No segments yet": "Todavía no hay segmentos",
  "No service names recorded yet.": "Todavía no hay nombres de servicio registrados.",
  "No storage quota": "Sin cuota de almacenamiento",
  "No usage figures": "Sin cifras de uso",
  "None: keeps everything": "Ninguna: lo conserva todo",
  "None: namespaces without a policy keep everything": "Ninguna: los namespaces sin política lo conservan todo",
  "Not available on this server": "No disponible en este servidor",
  "Not encrypted": "Sin cifrar",
  "Not held": "Sin retención",
  "Not held. Place a hold in Settings to suspend retention, deletion and erasure (for an investigation or a legal request).": "Sin retención. Pon una retención en Configuración para suspender la retención, la eliminación y la supresión (para una investigación o un requerimiento legal).",
  "Not measured by this server version": "Esta versión del servidor no lo mide",
  "Not recorded": "No registrado",
  "Not recorded by this server version": "Esta versión del servidor no lo registra",
  "Not scheduled": "Sin programar",
  "Not set": "Sin configurar",
  "Not yet: measured shortly after start and then every 5 minutes": "Todavía no: se mide poco después del arranque y luego cada 5 minutos",
  "Nothing changed": "No hay cambios",
  "Nothing is deleted while the hold is in place, whatever the policy says.": "No se elimina nada mientras dure la retención legal, diga lo que diga la política.",
  "Nothing is deleted while the hold is in place.": "No se elimina nada mientras dure la retención legal.",
  "Nothing to apply": "Nada que aplicar",
  "Nothing would be erased.": "No se suprimiría nada.",
  "Nothing would be removed now": "Ahora no se eliminaría nada",
  "of {total}": "de {total}",
  "Offset": "Desplazamiento",
  "Oldest record": "Registro más antiguo",
  "On this server's disks": "En los discos de este servidor",
  "One key=value per line, at most 32": "Un clave=valor por línea, como máximo 32",
  "Only an administrator of every namespace can change the server default.": "Solo un administrador de todos los namespaces puede cambiar la predeterminada del servidor.",
  "Only an administrator of every namespace can lift a legal hold": "Solo un administrador de todos los namespaces puede levantar una retención legal",
  "Only the 10 % free warning applies": "Solo se aplica el aviso del 10 % libre",
  "Open backups of this namespace": "Abrir los backups de este namespace",
  "Open namespace {ns}": "Abrir el namespace {ns}",
  "Open segment": "Segmento abierto",
  "Open {ns}": "Abrir {ns}",
  "Optional, up to 500 characters": "Opcional, hasta 500 caracteres",
  "Optional, up to 500 characters; recorded with who set it and when": "Opcional, hasta 500 caracteres; se registra con quién la puso y cuándo",
  "Optional; empty uses the policy": "Opcional; vacío usa la política",
  "Organization": "Organización",
  "paused": "en pausa",
  "Policies": "Políticas",
  "Policies are applied only when a retention job runs or when you apply them from a preview.": "Las políticas solo se aplican cuando se ejecuta un job de retención o cuando las aplicas desde una vista previa.",
  "Policies by namespace": "Políticas por namespace",
  "Policies, the archive directory and retention jobs checked.": "Se revisaron las políticas, el directorio de archivo histórico y los jobs de retención.",
  "Policy used: {policy}.": "Política usada: {policy}.",
  "Preview and apply…": "Vista previa y aplicar…",
  "Producers": "Productores",
  "Producers create one on their first batch, or create one here.": "Los productores crean uno con su primer lote, o puedes crearlo aquí.",
  "Producers send batches": "Los productores envían lotes",
  "Project": "Proyecto",
  "Purge for good": "Purgar definitivamente",
  "Purged": "Purgado",
  "Quota used": "Cuota usada",
  "Quotas": "Cuotas",
  "Rate quota": "Cuota de ritmo",
  "Reason for the hold": "Motivo de la retención",
  "Reason recorded for the hold: {reason}": "Motivo registrado de la retención: {reason}",
  "Receives new records; never removed by retention": "Recibe registros nuevos; la retención nunca lo elimina",
  "Records matching": "Registros que coinciden con",
  "Recover the namespace to change its settings.": "Recupera el namespace para cambiar su configuración.",
  "Refused while the namespace is under legal hold": "Se rechaza mientras el namespace tenga retención legal",
  "Refuses new records; reading keeps working": "Rechaza registros nuevos; la lectura sigue funcionando",
  "Remote copies": "Copias remotas",
  "Removed for good by Purge or a purge_trash job; backups keep their copies": "Eliminado definitivamente por Purgar o un job purge_trash; los backups conservan sus copias",
  "Removes the matching records for good by rewriting the segments that hold them. Preview first: nothing is erased until you confirm.": "Elimina definitivamente los registros que coinciden reescribiendo los segmentos que los contienen. Primero la vista previa: no se suprime nada hasta que confirmes.",
  "Report only": "Solo informe",
  "Report only: count what would go, delete nothing": "Solo informe: cuenta lo que se iría, no elimina nada",
  "Required": "Obligatorio",
  "Retention and compaction act on sealed segments only": "La retención y la compactación solo actúan sobre segmentos sellados",
  "Retention and deletion suspended": "Retención y eliminación suspendidas",
  "Retention by namespace": "Retención por namespace",
  "Retention jobs": "Jobs de retención",
  "Retention of {ns}": "Retención de {ns}",
  "Retention of {ns} saved": "Retención de {ns} guardada",
  "Retention removes whole sealed segments that are too old or too large; nothing under legal hold is removed.": "La retención elimina segmentos sellados completos demasiado antiguos o grandes; nada con retención legal se elimina.",
  "Retention removes whole sealed segments whose newest record is older than the limit, or the oldest ones over a size. The segment being written is never removed, and nothing under legal hold is.": "La retención elimina segmentos sellados completos cuyo registro más reciente es más antiguo que el límite, o los más antiguos por encima de un tamaño. El segmento en escritura nunca se elimina, ni nada con retención legal.",
  "Retention schedule created": "Programación de retención creada",
  "Retention, deletion and erasure are suspended": "La retención, la eliminación y la supresión están suspendidas",
  "Retention, deletion, purge and erasure are refused. Ingestion, reading, backups and compaction keep working.": "Se rechazan la retención, la eliminación, la purga y la supresión. La ingesta, la lectura, los backups y la compactación siguen funcionando.",
  "Retention, deletion, purge and erasure work again for this namespace.": "La retención, la eliminación, la purga y la supresión vuelven a funcionar para este namespace.",
  "Rewrites small sealed segments into larger ones. Records are not changed; the segment being written is not touched.": "Reescribe segmentos sellados pequeños en otros más grandes. Los registros no cambian; el segmento en escritura no se toca.",
  "Save changes": "Guardar cambios",
  "Save policy": "Guardar política",
  "Save {ns}": "Guardar {ns}",
  "Schedule retention": "Programar retención",
  "Schedule type": "Tipo de programación",
  "Scheduled": "Programado",
  "Sealed": "Sellado",
  "Sealed segments": "Segmentos sellados",
  "See the hold": "Ver la retención",
  "Segments merged": "Segmentos unidos",
  "Segments on this server's disk; every query reads from here": "Segmentos en el disco de este servidor; todas las consultas leen de aquí",
  "Segments that would be removed": "Segmentos que se eliminarían",
  "Separate stores, each with its own quotas, retention and legal hold.": "Almacenes separados, cada uno con sus propias cuotas, retención y retención legal.",
  "Sequences": "Secuencias",
  "Server default": "Predeterminada del servidor",
  "Set a policy for this namespace or a server default, or try values above.": "Configura una política para este namespace o una predeterminada del servidor, o prueba valores arriba.",
  "Set a threshold": "Configurar un umbral",
  "Set by": "Puesta por",
  "Settings": "Configuración",
  "Share": "Proporción",
  "Size after": "Tamaño después",
  "Size before": "Tamaño antes",
  "Smallest": "Mínimo tamaño",
  "Start the server with a key file to encrypt them.": "Arranca el servidor con un archivo de clave para cifrarlos.",
  "Storage quota": "Cuota de almacenamiento",
  "Succeeded": "Correcta",
  "Summary": "Resumen",
  "Suspended by legal hold": "Suspendida por retención legal",
  "suspended by the legal hold": "suspendida por la retención legal",
  "The default": "La predeterminada",
  "The figures come from the preview; records sealed since then may be included.": "Las cifras vienen de la vista previa; pueden incluirse registros sellados desde entonces.",
  "The first batch creates the first segment.": "El primer lote crea el primer segmento.",
  "The last remote upload failed": "La última subida remota falló",
  "The last run of retention job {id} failed": "La última ejecución del job de retención {id} falló",
  "The namespace could not be opened": "No se pudo abrir el namespace",
  "The namespace is in the trash.": "El namespace está en la papelera.",
  "The namespace moves to the trash: ingestion and reading stop at once.": "El namespace pasa a la papelera: la ingesta y la lectura se detienen de inmediato.",
  "The oldest sealed segments go while the namespace is larger": "Se van los segmentos sellados más antiguos mientras el namespace sea más grande",
  "The policy archives first, but this server has no archive directory.": "La política archiva primero, pero este servidor no tiene directorio de archivo histórico.",
  "The policy is applied when a retention job runs or when you apply it from the preview. Saving it deletes nothing.": "La política se aplica cuando se ejecuta un job de retención o cuando la aplicas desde la vista previa. Guardarla no elimina nada.",
  "The preview failed": "La vista previa falló",
  "The search filter language. The filter must not match every record (use retention for that).": "El lenguaje de filtros de la búsqueda. El filtro no debe coincidir con todos los registros (para eso usa la retención).",
  "The server could not read the disk size": "El servidor no pudo leer el tamaño del disco",
  "The server default fails for {n} namespace": "La predeterminada del servidor falla para {n} namespace",
  "The server default fails for {n} namespaces": "La predeterminada del servidor falla para {n} namespaces",
  "The server refused the change": "El servidor rechazó el cambio",
  "The server refuses erasure while the hold is in place. You can still preview; lift the hold in Settings to erase.": "El servidor rechaza la supresión mientras dure la retención legal. Puedes ver la vista previa; levanta la retención en Configuración para suprimir.",
  "The store could not be opened.": "No se pudo abrir el almacén.",
  "The writer stopped after an I/O error. Reading keeps working. Check the disk, then restart the server to reopen the namespace; Verify shows whether data is damaged.": "El escritor se detuvo tras un error de E/S. La lectura sigue funcionando. Revisa el disco y reinicia el servidor para reabrir el namespace; Verificar muestra si hay datos dañados.",
  "The writer stopped after an I/O error; writes are refused": "El escritor se detuvo tras un error de E/S; se rechazan las escrituras",
  "They are archived first.": "Se archivan antes.",
  "They are copied to the archive and verified first.": "Se copian al archivo histórico y se verifican antes.",
  "They are not archived.": "No se archivan.",
  "They are not archived: only existing backups keep a copy.": "No se archivan: solo los backups existentes conservan una copia.",
  "This namespace": "Este namespace",
  "This namespace does not exist": "Este namespace no existe",
  "This server has no archive directory: applying a policy that archives fails until one is configured.": "Este servidor no tiene directorio de archivo histórico: aplicar una política que archiva falla hasta que se configure uno.",
  "This server version cannot preview the next runs.": "Esta versión del servidor no puede mostrar las próximas ejecuciones.",
  "Times in UTC": "Horas en UTC",
  "Top 10 of {n}": "Los 10 primeros de {n}",
  "Trash": "Papelera",
  "Try another age": "Probar otra antigüedad",
  "Try another size (MB)": "Probar otro tamaño (MB)",
  "Under legal hold": "Con retención legal",
  "Up to 500 characters": "Hasta 500 caracteres",
  "Update the server to see the sizes of the backup, archive and trash directories.": "Actualiza el servidor para ver los tamaños de los directorios de backups, archivo histórico y papelera.",
  "Usage is not measured while the namespace is in the trash.": "El uso no se mide mientras el namespace está en la papelera.",
  "Use 1 to 3 segments separated by /, each starting with a lowercase letter or digit and up to 63 characters": "Usa de 1 a 3 segmentos separados por /, cada uno empezando por una minúscula o un dígito y de hasta 63 caracteres",
  "Use the server default": "Usar la predeterminada del servidor",
  "Use the table filters below to see them all.": "Usa los filtros de la tabla de abajo para verlos todos.",
  "Used": "Usado",
  "Used up": "Agotada",
  "Values tried here apply to this preview and to Apply now only, and never archive.": "Los valores que pruebes aquí se aplican solo a esta vista previa y a Aplicar ahora, y nunca archivan.",
  "Verification of {ns}": "Verificación de {ns}",
  "Verify {ns}": "Verificar {ns}",
  "Warm and cold tiers": "Niveles templado y frío",
  "What if": "Y si…",
  "While held, retention, deletion, purge and erasure are refused for this namespace.": "Mientras dure, se rechazan la retención, la eliminación, la purga y la supresión de este namespace.",
  "Whole sealed segments whose newest record is older; e.g. 7d, 12h, 52w": "Segmentos sellados completos cuyo registro más reciente es más antiguo; p. ej. 7d, 12h, 52w",
  "Write a filter": "Escribe un filtro",
  "Writer, quota, legal hold and state checked.": "Se revisaron el escritor, la cuota, la retención legal y el estado.",
  "Writers, quotas and states of every namespace checked.": "Se revisaron los escritores, las cuotas y los estados de todos los namespaces.",
  "Writes are refused": "Se rechazan las escrituras",
  "Yes": "Sí",
  "You can only lower this quota": "Solo puedes bajar esta cuota",
  "Your namespaces on the data disk": "Tus namespaces en el disco de datos",
  "Your namespaces' usage checked.": "Se revisó el uso de tus namespaces.",
  "Your token administers only some namespaces: you can lower or set quotas but not raise or remove them, and you can place a legal hold but not lift it.": "Tu token administra solo algunos namespaces: puedes bajar o poner cuotas pero no subirlas ni quitarlas, y puedes poner una retención legal pero no levantarla.",
  "{active} active · {disabled} disabled · {trash} in the trash": "{active} activos · {disabled} deshabilitados · {trash} en la papelera",
  "{dir}: the directory could not be read": "{dir}: no se pudo leer el directorio",
  "{free} free of {total}.": "{free} libres de {total}.",
  "{mb} MB": "{mb} MB",
  "{ns} is disabled": "{ns} está deshabilitado",
  "{ns} refuses writes": "{ns} rechaza escrituras",
  "{ns}: applying will fail": "{ns}: la aplicación fallará",
  "{ns}: {pct} of its storage quota used": "{ns}: {pct} de su cuota de almacenamiento usado",
  "{n} file": "{n} archivo",
  "{n} files": "{n} archivos",
  "{n} issue found": "{n} problema encontrado",
  "{n} issues found": "{n} problemas encontrados",
  "{n} more": "{n} más",
  "{n} namespace is under legal hold": "{n} namespace tiene retención legal",
  "{n} namespace with a policy has no enabled retention job": "{n} namespace con política no tiene un job de retención habilitado",
  "{n} namespaces are under legal hold": "{n} namespaces tienen retención legal",
  "{n} namespaces with a policy have no enabled retention job": "{n} namespaces con política no tienen un job de retención habilitado",
  "{n} record matching the filter is removed for good. This cannot be undone.": "{n} registro que coincide con el filtro se elimina definitivamente. No se puede deshacer.",
  "{n} record would be erased": "Se suprimiría {n} registro",
  "{n} records erased, {segments} segments rewritten": "{n} registros suprimidos, {segments} segmentos reescritos",
  "{n} records matching the filter are removed for good. This cannot be undone.": "{n} registros que coinciden con el filtro se eliminan definitivamente. No se puede deshacer.",
  "{n} records read and checked.": "{n} registros leídos y comprobados.",
  "{n} records read. Restore from a backup or erase the damaged range; the issues are listed below.": "{n} registros leídos. Restaura desde un backup o suprime el rango dañado; los problemas aparecen abajo.",
  "{n} records would be erased": "Se suprimirían {n} registros",
  "{n} records/s": "{n} registros/s",
  "{n} segments, {sealed} sealed. The open segment receives new records; it is sealed when it is full or the server closes it.": "{n} segmentos, {sealed} sellados. El segmento abierto recibe registros nuevos; se sella cuando se llena o cuando el servidor lo cierra.",
  "{n} service": "{n} servicio",
  "{n} services": "{n} servicios",
  "{own} with their own policy, {def} by the server default": "{own} con política propia, {def} con la predeterminada del servidor",
  "{own} with their own policy, {def} by the server default; {held} held": "{own} con política propia, {def} con la predeterminada del servidor; {held} retenidos",
  "{pct} of the data": "{pct} de los datos",
  "{pct} of the disk": "{pct} del disco",
  "{pct} of the {mb} MB quota": "{pct} de la cuota de {mb} MB",
  "{records} records in {segments} sealed segments ({size}) are removed from {ns}.": "Se eliminan de {ns} {records} registros en {segments} segmentos sellados ({size}).",
  "{records} records in {segments} segments ({size}) would be removed": "Se eliminarían {records} registros en {segments} segmentos ({size})",
  "{records} records in {segments} segments removed from {ns}": "{records} registros en {segments} segmentos eliminados de {ns}",
  "{sealed} of {n} sealed": "{sealed} de {n} sellados",
  "{size} on the local disk": "{size} en el disco local",
  "{used} used of {total}, including files that are not LatticeLog's.": "{used} usados de {total}, incluidos archivos que no son de LatticeLog.",
});

// Everything below is private to this file (sibling section files may use the same helper names).
(() => {

// ------------------------------------------------------------------ shared helpers

// What the menu badges are computed from: the pages store what they fetched, and the badges ask the server again at
// most once a minute (four GETs, deduplicated with any page fetching the same thing).
const dataCache = { at: 0, asked: false, namespaces: null, overview: null, settings: null, jobs: null };

const badgeSignature = () => JSON.stringify(["namespaces", "storage", "retention"].map((k) => ADMIN.sections.get(k)?.badge?.() || null));

/** Stores what a page fetched; redraws the menu when a badge changes. */
function note(part) {
  const before = badgeSignature();
  for (const [k, v] of Object.entries(part)) if (v !== null && v !== undefined) dataCache[k] = v;
  if (badgeSignature() !== before) drawNav();
}
const noteNamespaces = (namespaces) => note({ namespaces });

function refreshCache() {
  if (dataCache.asked || !adm.me || Date.now() - dataCache.at < 60000) return;
  dataCache.asked = true;
  dataCache.at = Date.now();
  const global = adm.me.global !== false;
  Promise.all([
    adminApi("GET", "/v1/admin/namespaces").then((r) => r.namespaces).catch(() => null),
    adminApi("GET", "/v1/admin/overview").catch(() => null),
    global ? adminApi("GET", "/v1/admin/settings").catch(() => null) : null,
    adminApi("GET", "/v1/admin/jobs").catch(() => null),
  ]).then(([namespaces, overview, settings, jobs]) => note({ namespaces, overview, settings, jobs }))
    .finally(() => { dataCache.asked = false; });
}

/** A menu badge from a page's status strip: only what is broken (bad) or should be looked at (warn). */
function badgeOf(items, title) {
  const real = items.filter((it) => it.tone === "bad" || it.tone === "warn");
  if (!real.length) return null;
  return { n: real.length, tone: real.some((it) => it.tone === "bad") ? "bad" : "warn", title: title || real.map((it) => it.title).join(" · ") };
}

const TONE_ORDER = { bad: 0, warn: 1, info: 2 };

/** Keeps the status strip short: the worst first, the rest summed up in one line. */
function capped(items, max = 6) {
  const list = items.filter(Boolean).sort((a, b) => (TONE_ORDER[a.tone] ?? 3) - (TONE_ORDER[b.tone] ?? 3));
  if (list.length <= max) return list;
  const rest = list.length - (max - 1);
  return [...list.slice(0, max - 1), { tone: list[max - 1].tone, title: txn("{n} more", "{n} more", rest, { n: num(rest) }), text: tx("Use the table filters below to see them all.") }];
}

/** The key of the first of these sections this console has, or null. */
const sectionKey = (keys) => keys.find((k) => ADMIN.sections.has(k)) || null;

/** A link to another section when this console has it; plain text otherwise. */
function linkTo(keys, arg, text) {
  const key = sectionKey(keys);
  return key ? ui.link(key, arg, text) : h("span", { text });
}
const SETTINGS_KEYS = ["settings", "security"];
const JOBS_KEYS = ["jobs", "operations", "automation"];
const BACKUP_KEYS = ["backups"];

/** Mirrors the server's namespace name rule (1 to 3 segments of a-z 0-9 . _ -, starting with a letter or digit). */
function validNamespaceName(value) {
  const parts = value.split("/");
  return parts.length >= 1 && parts.length <= 3 && !value.includes("..")
    && parts.every((p) => /^[a-z0-9][a-z0-9._-]{0,62}$/.test(p));
}

/** Mirrors the server's duration rule: a positive number and one unit of s, m, h, d or w, at most 100 years. */
function validDuration(text) {
  const m = /^(.+)([smhdw])$/.exec(String(text).trim());
  if (!m) return false;
  const n = Number(m[1]);
  if (!Number.isFinite(n) || n <= 0 || !/^[0-9.eE+]+$/.test(m[1])) return false;
  const seconds = n * { s: 1, m: 60, h: 3600, d: 86400, w: 604800 }[m[2]];
  return seconds * 1e9 >= 1 && seconds <= 100 * 365.25 * 86400;
}

function policyText(p) {
  if (!p) return "";
  return [p.max_age ? tx("older than {age}", { age: p.max_age }) : "", p.max_mb ? tx("over {mb} MB", { mb: num(p.max_mb) }) : "", p.archive ? tx("archived first") : ""].filter(Boolean).join(" · ");
}

/** The policy that applies to a namespace and where it comes from. */
function effectivePolicy(ns, settings) {
  if (ns.retention) return { policy: ns.retention, source: "namespace" };
  if (settings?.default_retention) return { policy: settings.default_retention, source: "server" };
  return { policy: null, source: "none" };
}

const SOURCE_LABEL = () => ({ namespace: tx("This namespace"), server: tx("Server default"), none: tx("None: keeps everything") });

/** The policy that applies, with where it comes from as muted text under it. */
function policyCell(ns, settings) {
  const { policy, source } = effectivePolicy(ns, settings);
  if (!policy) return h("span", { class: "muted", text: settings || source !== "none" ? tx("None: keeps everything") : tx("No information") });
  return h("span", {}, policyText(policy), h("span", { class: "sub", text: SOURCE_LABEL()[source] }));
}

function nsState(ns) {
  if (ns.usage?.failed) return ui.status("bad", tx("Failed"), { title: tx("The writer stopped after an I/O error; writes are refused") });
  switch (ns.state) {
    case "active": return ui.status("ok", tx("Active"));
    case "disabled": return ui.status("off", tx("Disabled"), { title: tx("Refuses new records; reading keeps working") });
    case "deleting": return ui.status("info", tx("Being deleted"));
    case "deleted": return ui.status("warn", tx("In the trash"));
    default: return ui.status("unknown", ns.state || tx("No information"));
  }
}
const holdChip = (ns) => (ns.legal_hold ? ui.status("warn", tx("Legal hold"), { title: tx("Retention, deletion and erasure are suspended") }) : null);

/** A share as a percentage that never shows a non-zero share as 0 %. */
const share = (f) => (f > 0 && f < 0.005 ? `< 1${NBSP}%` : pct(f));

const isLive = (ns) => ns.state !== "deleted" && ns.state !== "deleting";

function quotaMeter(ns) {
  const used = ns.usage?.quota_used;
  if (used === null || used === undefined) return h("span", { class: "muted", text: ns.quota?.max_mb ? "–" : tx("no quota") });
  return ui.meter(used, { label: tx("{pct} of the {mb} MB quota", { pct: pct(used), mb: num(ns.quota.max_mb) }) });
}

const intOrNull = (input) => { const v = input.value.trim(); return v === "" ? null : Number(v); };

/** True when `next` allows no more than `prev` (a missing limit is no limit), as the server checks it. */
const tighter = (prev, next) => prev === null || prev === undefined || (next !== null && next !== undefined && next <= prev);

function labelsText(labels) { return Object.entries(labels || {}).map(([k, v]) => `${k}=${v}`).join("\n"); }
function parseLabels(text) {
  const out = {};
  const lines = text.split("\n").map((l) => l.trim()).filter(Boolean);
  for (const [i, line] of lines.entries()) {
    const at = line.indexOf("=");
    const k = at < 0 ? line : line.slice(0, at).trim();
    const v = at < 0 ? "" : line.slice(at + 1).trim();
    if (at < 0 || !k) return { error: tx("Line {n}: write key=value", { n: i + 1 }) };
    if (k.length > 64 || v.length > 256) return { error: tx("Line {n}: keys up to 64 and values up to 256 characters", { n: i + 1 }) };
    if (Object.hasOwn(out, k)) return { error: tx("Line {n}: the key {key} is repeated", { n: i + 1, key: k }) };
    out[k] = v;
  }
  if (Object.keys(out).length > 32) return { error: tx("At most 32 labels") };
  return { labels: out };
}

/** Retention fields (max age, max size, archive), shared by the namespace form and the retention editor. */
function retentionFields(policy) {
  const age = ui.input({ placeholder: tx("e.g. 30d"), value: policy?.max_age || "" });
  const mb = ui.input({ type: "number", min: "1", step: "1", inputmode: "numeric", value: policy?.max_mb ?? "" });
  const archive = ui.check(tx("Archive before deleting"), !!policy?.archive);
  const ageF = ui.field(tx("Delete records older than"), age, { hint: tx("Whole sealed segments whose newest record is older; e.g. 7d, 12h, 52w") });
  const mbF = ui.field(tx("Keep at most (MB)"), mb, { hint: tx("The oldest sealed segments go while the namespace is larger") });
  const archiveNote = adm.me.features?.archive ? null
    : h("p", { class: "hint small muted", text: tx("This server has no archive directory: applying a policy that archives fails until one is configured.") });
  const node = h("fieldset", { class: "adm-fieldset" }, h("legend", { text: tx("Retention") }), h("div", { class: "adm-form-grid" }, ageF, mbF), archive, archiveNote);
  return {
    node,
    /** {policy} (null when both limits are empty) or {error}. */
    read() {
      ageF.setError(""); mbF.setError("");
      const a = age.value.trim(); const m = intOrNull(mb);
      let bad = false;
      if (a && !validDuration(a)) { ageF.setError(tx("A positive number and a unit: s, m, h, d or w (e.g. 30d)")); bad = true; }
      if (m !== null && (!Number.isInteger(m) || m < 1)) { mbF.setError(tx("A whole number of MB, 1 or more")); bad = true; }
      if (bad) return { error: true };
      if (!a && m === null) return { policy: null };
      const policy = { archive: archive.input.checked };
      if (a) policy.max_age = a;
      if (m !== null) policy.max_mb = m;
      return { policy };
    },
    focus: () => age.focus(),
  };
}

const samePolicy = (a, b) => (a?.max_age || null) === (b?.max_age || null) && (a?.max_mb ?? null) === (b?.max_mb ?? null) && !!a?.archive === !!b?.archive;

/**
 * The namespace form: create (ns null) or edit (ns given). collect() validates, shows errors next to each field and
 * returns { body, lifting } (only what changed when editing) or null.
 */
function namespaceForm(ns) {
  const create = !ns;
  const global = adm.me.global !== false;
  const name = ui.input({ placeholder: tx("company/project/environment"), required: true });
  const nameF = create ? ui.field(tx("Name"), name, { hint: tx("1 to 3 segments of lowercase letters, digits, dots, dashes or underscores: company/project/environment") }) : null;
  const desc = h("textarea", { rows: "2", maxlength: "500" }); desc.value = ns?.description || "";
  const descF = ui.field(tx("Description"), desc, { hint: tx("Optional, up to 500 characters") });
  const labels = h("textarea", { rows: "3", class: "mono", spellcheck: "false", placeholder: "team=payments\ntier=gold" }); labels.value = labelsText(ns?.labels);
  const labelsF = ui.field(tx("Labels"), labels, { hint: tx("One key=value per line, at most 32") });
  const qmb = ui.input({ type: "number", min: "1", step: "1", inputmode: "numeric", value: ns?.quota?.max_mb ?? "" });
  const qrate = ui.input({ type: "number", min: "0", step: "any", inputmode: "decimal", value: ns?.quota?.records_per_second ?? "" });
  const qmbF = ui.field(tx("Storage quota (MB)"), qmb, { hint: tx("Ingestion is refused above it; empty for no quota") });
  const qrateF = ui.field(tx("Rate quota (records/s)"), qrate, { hint: tx("For all producers together; empty for no limit") });
  const ret = retentionFields(ns?.retention);
  const hold = ui.check(tx("Legal hold: never delete or erase"), !!ns?.legal_hold);
  const reason = h("textarea", { rows: "2", maxlength: "500" }); reason.value = ns?.legal_hold_reason || "";
  const reasonF = ui.field(tx("Reason for the hold"), reason, { hint: tx("Optional, up to 500 characters; recorded with who set it and when") });
  const lockedHold = !create && !global && ns.legal_hold;
  if (lockedHold) { hold.input.disabled = true; hold.title = tx("Only an administrator of every namespace can lift a legal hold"); }
  const syncReason = () => { reasonF.hidden = !hold.input.checked; };
  hold.input.addEventListener("change", syncReason); syncReason();
  const top = h("div", {});
  const restrictedNote = !global ? ui.notice("info", tx("Limits placed over your namespaces"), tx("Your token administers only some namespaces: you can lower or set quotas but not raise or remove them, and you can place a legal hold but not lift it.")) : null;
  const node = h("div", { class: "adm-form" }, top, restrictedNote, nameF, descF, labelsF,
    h("fieldset", { class: "adm-fieldset" }, h("legend", { text: tx("Quotas") }), h("div", { class: "adm-form-grid" }, qmbF, qrateF)),
    ret.node,
    h("fieldset", { class: "adm-fieldset" }, h("legend", { text: tx("Legal hold") }), hold, reasonF,
      h("p", { class: "hint small muted", text: tx("While held, retention, deletion, purge and erasure are refused for this namespace.") })));

  function collect() {
    top.replaceChildren();
    for (const f of [nameF, descF, labelsF, qmbF, qrateF, reasonF]) f?.setError("");
    let bad = false;
    const n = name.value.trim();
    if (create && !validNamespaceName(n)) { nameF.setError(tx("Use 1 to 3 segments separated by /, each starting with a lowercase letter or digit and up to 63 characters")); bad = true; }
    if (desc.value.length > 500) { descF.setError(tx("Up to 500 characters")); bad = true; }
    const parsed = parseLabels(labels.value);
    if (parsed.error) { labelsF.setError(parsed.error); bad = true; }
    const mb = intOrNull(qmb); const rate = intOrNull(qrate);
    if (mb !== null && (!Number.isInteger(mb) || mb < 1)) { qmbF.setError(tx("A whole number of MB, 1 or more")); bad = true; }
    if (rate !== null && !(rate > 0)) { qrateF.setError(tx("A number above 0")); bad = true; }
    if (!global && !create) {
      if (!tighter(ns.quota?.max_mb, mb)) { qmbF.setError(tx("You can only lower this quota")); bad = true; }
      if (!tighter(ns.quota?.records_per_second, rate)) { qrateF.setError(tx("You can only lower this quota")); bad = true; }
    }
    const r = ret.read();
    if (r.error) bad = true;
    if (reason.value.length > 500) { reasonF.setError(tx("Up to 500 characters")); bad = true; }
    if (bad) return null;
    const quota = {};
    if (mb !== null) quota.max_mb = mb;
    if (rate !== null) quota.records_per_second = rate;
    const held = hold.input.checked;
    const why = reason.value.trim();
    if (create) {
      const body = { name: n, description: desc.value, labels: parsed.labels, quota, legal_hold: held };
      if (r.policy) body.retention = r.policy;
      if (held && why) body.legal_hold_reason = why;
      return { body, lifting: false };
    }
    const body = {};
    if (desc.value !== (ns.description || "")) body.description = desc.value;
    if (labelsText(parsed.labels) !== labelsText(ns.labels)) body.labels = parsed.labels;
    if ((ns.quota?.max_mb ?? null) !== mb || (ns.quota?.records_per_second ?? null) !== rate) body.quota = quota;
    if (r.policy && !samePolicy(r.policy, ns.retention)) body.retention = r.policy;
    if (!r.policy && ns.retention) body.clear_retention = true;
    if (held !== !!ns.legal_hold) body.legal_hold = held;
    if (held && why !== (ns.legal_hold_reason || "")) { body.legal_hold = true; body.legal_hold_reason = why; }
    return { body, lifting: !!ns.legal_hold && !held };
  }
  return { node, collect, top, nameF, focus: () => (create ? name : desc).focus() };
}

/** Shows a server refusal next to the form, as the server wrote it. */
function formError(form, err) {
  if (err.status === 409 && err.code === "namespace_exists" && form.nameF) { form.nameF.setError(tx("A namespace with this name already exists")); return; }
  form.top.replaceChildren(ui.notice("bad", err.status === 403 ? tx("Not allowed") : tx("The server refused the change"), err.message));
}

// ------------------------------------------------------------------ namespaces: list

function newNamespaceDrawer() {
  const form = namespaceForm(null);
  const cancel = h("button", { type: "button", class: "ghost" }, tx("Cancel"));
  const save = h("button", { type: "button", class: "primary" }, tx("Create namespace"));
  const d = ui.drawer(tx("New namespace"), form.node, [cancel, save]);
  cancel.addEventListener("click", () => d.close());
  save.addEventListener("click", ui.once(save, async () => {
    const out = form.collect();
    if (!out) return;
    try {
      const created = await ui.track(tx("Create namespace {ns}", { ns: out.body.name }), adminApi("POST", "/v1/admin/namespaces", {}, out.body));
      d.close();
      toast(tx("Namespace {ns} created", { ns: created.name }));
      dataCache.at = 0; // the badges ask again
      ui.go("namespaces", created.name);
    } catch (err) { formError(form, err); }
  }));
  form.focus();
}

/** What needs action among these namespaces: failed writers, quotas at 80 % or more, disabled ones. */
function namespaceIssues(namespaces) {
  const items = [];
  for (const n of namespaces) {
    const open = { label: tx("Open {ns}", { ns: n.name }), section: "namespaces", arg: n.name };
    if (n.usage?.failed) { items.push({ tone: "bad", title: tx("{ns} refuses writes", { ns: n.name }), text: tx("The writer stopped after an I/O error; writes are refused"), action: open }); continue; }
    if (!isLive(n)) continue;
    const used = n.usage?.quota_used;
    if (used !== null && used !== undefined && used >= 0.8) {
      items.push({ tone: used >= 1 ? "bad" : "warn", title: tx("{ns}: {pct} of its storage quota used", { ns: n.name, pct: pct(used) }), text: tx("Ingestion is refused at 100 %"), action: open });
    }
    if (n.state === "disabled") items.push({ tone: "info", title: tx("{ns} is disabled", { ns: n.name }), text: tx("Refuses new records; reading keeps working"), action: open });
  }
  return items;
}

/** A row's secondary actions (none of them destructive: those live on the namespace's own page). */
function nsRowMenu(n) {
  const q = { ns: n.name };
  return ui.menu([
    n.state === "active" ? { label: tx("Disable"), run: () => act(tx("Namespace {ns} disabled", { ns: n.name }), () => adminApi("POST", "/v1/admin/namespace/disable", q)) } : null,
    n.state === "disabled" ? { label: tx("Enable"), run: () => act(tx("Namespace {ns} enabled", { ns: n.name }), () => adminApi("POST", "/v1/admin/namespace/enable", q)) } : null,
    n.state === "deleted" ? { label: tx("Recover"), run: () => act(tx("Namespace {ns} recovered", { ns: n.name }), () => adminApi("POST", "/v1/admin/namespace/recover", q)) } : null,
    isLive(n) ? { label: tx("Verify"), run: () => verifyNamespace(n.name) } : null,
    isLive(n) ? { label: tx("Compact…"), run: () => compactDialog(n.name) } : null,
  ]);
}

async function renderNamespaceList() {
  const { namespaces } = await adminApi("GET", "/v1/admin/namespaces");
  noteNamespaces(namespaces);
  const global = adm.me.global !== false;
  const count = (fn) => namespaces.filter(fn).length;
  const held = count((n) => n.legal_hold);
  const records = namespaces.reduce((s, n) => s + (n.usage?.records || 0), 0);
  const size = namespaces.reduce((s, n) => s + (n.usage?.bytes || 0), 0);
  const strip = ui.attention(capped(namespaceIssues(namespaces)), { ok: tx("Writers, quotas and states of every namespace checked.") });
  const stats = namespaces.length ? ui.stats(
    ui.stat(tx("Namespaces"), num(namespaces.length), { sub: tx("{active} active · {disabled} disabled · {trash} in the trash", { active: num(count((n) => n.state === "active")), disabled: num(count((n) => n.state === "disabled")), trash: num(count((n) => n.state === "deleted")) }) }),
    ui.stat(tx("Records"), num(records), { sub: tx("{size} on the local disk", { size: bytes(size) }) }),
    ui.stat(tx("Legal hold"), num(held), { sub: tx("Retention and deletion suspended") })) : null;
  const newBtn = () => h("button", { type: "button", class: "primary", onclick: newNamespaceDrawer }, icon("plus"), " ", tx("New namespace"));
  const table = ui.table({
    id: "ns-list",
    caption: tx("Namespaces"),
    rows: namespaces,
    search: (n) => [n.name, n.description, ...Object.entries(n.labels || {}).map(([k, v]) => `${k}=${v}`), ...(n.services || [])].join(" "),
    filters: [
      { key: "state", label: tx("State"), options: [["active", tx("Active")], ["disabled", tx("Disabled")], ["deleted", tx("In the trash")], ["failed", tx("Failed")]],
        test: (n, v) => (v === "failed" ? !!n.usage?.failed : n.state === v) },
      { key: "hold", label: tx("Legal hold"), options: [["yes", tx("Held")], ["no", tx("Not held")]], test: (n, v) => !!n.legal_hold === (v === "yes") },
      { key: "quota", label: tx("Quota"), options: [["over", tx("At 80 % or more")], ["full", tx("Used up")], ["none", tx("No quota")]],
        test: (n, v) => (v === "none" ? !n.quota?.max_mb : (n.usage?.quota_used ?? 0) >= (v === "full" ? 1 : 0.8)) },
    ],
    columns: [
      { key: "name", label: tx("Namespace"), cls: "nowrap", sort: (n) => n.name, render: (n) => ui.link("namespaces", n.name, n.name) },
      { key: "state", label: tx("State"), sort: (n) => (n.usage?.failed ? "0" : n.state), render: (n) => nsState(n) },
      { key: "records", label: tx("Records"), num: true, sort: (n) => n.usage?.records ?? -1, render: (n) => (n.usage ? num(n.usage.records) : "–") },
      { key: "size", label: tx("Size"), num: true, sort: (n) => n.usage?.bytes ?? -1, render: (n) => (n.usage ? bytes(n.usage.bytes) : "–") },
      { key: "quota", label: tx("Quota used"), sort: (n) => n.usage?.quota_used ?? -1, render: quotaMeter },
      { key: "hold", label: tx("Legal hold"), optional: true, hidden: true, sort: (n) => (n.legal_hold ? 0 : 1), render: (n) => holdChip(n) || h("span", { class: "muted", text: "–" }) },
      { key: "retention", label: tx("Retention"), optional: true, hidden: true, sort: (n) => policyText(n.retention), render: (n) => policyText(n.retention) || h("span", { class: "muted", text: tx("no own policy") }) },
      { key: "description", label: tx("Description"), optional: true, hidden: true, sort: (n) => n.description || "", render: (n) => (n.description ? h("span", { class: "truncate", title: n.description, text: n.description }) : "") },
      { key: "services", label: tx("Services"), optional: true, hidden: true, sort: false, render: (n) => { const s = n.services || []; return h("span", { title: s.join(", "), text: s.slice(0, 3).join(", ") + (s.length > 3 ? ` +${s.length - 3}` : "") }); } },
      { key: "last", label: tx("Last record"), optional: true, hidden: true, sort: (n) => n.usage?.last_time || "", render: (n) => ui.time(n.usage?.last_time) },
      { key: "actions", label: "", sort: false, cls: "actions", render: (n) => [
        h("button", { type: "button", class: "small", "aria-label": tx("Open namespace {ns}", { ns: n.name }), onclick: () => ui.go("namespaces", n.name) }, tx("Open")),
        nsRowMenu(n)] },
    ],
    onRow: (n) => ui.go("namespaces", n.name),
    rowLabel: (n) => tx("Open namespace {ns}", { ns: n.name }),
    empty: { title: tx("No namespaces yet"), text: tx("Producers create one on their first batch, or create one here."), action: newBtn() },
  });
  return ui.page({
    title: tx("Namespaces"), scope: global ? "server" : "mine",
    intro: tx("Separate stores, each with its own quotas, retention and legal hold."),
    actions: [newBtn()],
  }, strip, stats, table);
}

// ------------------------------------------------------------------ namespaces: lifecycle actions

/** The detail page's header actions: one primary action, everything else (destructive ones marked) in one menu. */
function nsActions(ns, settings, pick) {
  const q = { ns: ns.name };
  const held = !!ns.legal_hold;
  const heldReason = held ? tx("Refused while the namespace is under legal hold") : undefined;
  const live = isLive(ns);
  let primary = null;
  if (ns.state === "deleted") primary = h("button", { type: "button", class: "primary", title: tx("Bring the namespace back from the trash"), onclick: () => recoverNs(ns) }, tx("Recover"));
  else if (ns.state === "disabled") primary = h("button", { type: "button", class: "primary", onclick: () => enableNs(ns) }, tx("Enable"));
  else if (live) primary = h("button", { type: "button", class: "primary", onclick: () => pick("settings", true) }, tx("Edit settings"));
  const menu = ui.menu([
    ns.state === "active" ? { label: tx("Disable"), run: () => act(tx("Namespace {ns} disabled", { ns: ns.name }), () => adminApi("POST", "/v1/admin/namespace/disable", q)) } : null,
    live ? { label: tx("Verify"), run: () => verifyNamespace(ns.name) } : null,
    live ? { label: tx("Compact…"), run: () => compactDialog(ns.name) } : null,
    live ? { label: tx("Erase by filter…"), danger: true, run: () => eraseDrawer(ns) } : null,
    live ? { label: tx("Delete…"), danger: true, disabled: heldReason, run: () => ui.confirm({
      title: tx("Delete namespace"), resource: ns.name, typed: ns.name, verb: tx("Delete"),
      impact: [
        tx("The namespace moves to the trash: ingestion and reading stop at once."),
        settings ? tx("It can be recovered for {days} days with Recover; after that a purge_trash job removes it for good.", { days: num(settings.trash_days) }) : tx("It can be recovered until the trash is purged."),
        tx("Backups and archives keep their copies; a replica moves its copy to its own trash."),
      ],
      run: () => act(tx("Namespace {ns} moved to the trash", { ns: ns.name }), () => adminApi("POST", "/v1/admin/namespace/delete", { ...q, confirm: ns.name })),
    }) } : null,
    ns.state === "deleted" ? { label: tx("Purge…"), danger: true, disabled: heldReason, run: () => ui.confirm({
      title: tx("Purge namespace"), resource: ns.name, typed: ns.name, verb: tx("Purge for good"),
      impact: [tx("Every record of {ns} in the trash is removed for good. This cannot be undone.", { ns: ns.name }), tx("Backups and archives keep their copies: a backup can still be restored as a new namespace.")],
      run: () => act(tx("Namespace {ns} purged", { ns: ns.name }), async () => { const r = await adminApi("POST", "/v1/admin/namespace/purge", { ...q, confirm: ns.name }); ui.go("namespaces"); return r; }),
    }) } : null,
  ], tx("Actions"));
  return [primary, menu];
}

const enableNs = (ns) => act(tx("Namespace {ns} enabled", { ns: ns.name }), () => adminApi("POST", "/v1/admin/namespace/enable", { ns: ns.name }));
const recoverNs = (ns) => act(tx("Namespace {ns} recovered", { ns: ns.name }), () => adminApi("POST", "/v1/admin/namespace/recover", { ns: ns.name }));

async function verifyNamespace(name) {
  try {
    const r = await ui.track(tx("Verify {ns}", { ns: name }), adminApi("POST", "/v1/admin/verify", { ns: name }));
    const issues = r.issues || [];
    ui.dialog(tx("Verification of {ns}", { ns: name }), h("div", { class: "adm-form" },
      r.ok ? ui.notice("ok", tx("No issues found"), tx("{n} records read and checked.", { n: num(r.records) }))
        : ui.notice("bad", txn("{n} issue found", "{n} issues found", issues.length), tx("{n} records read. Restore from a backup or erase the damaged range; the issues are listed below.", { n: num(r.records) })),
      issues.length ? ui.table({ columns: [
        { key: "kind", label: tx("Kind"), cls: "mono" }, { key: "file", label: tx("File"), cls: "mono" }, { key: "offset", label: tx("Offset"), num: true },
        { key: "message", label: tx("Message"), cls: "wrap" }], rows: issues, pageSize: 10 }) : null), []);
  } catch (err) { toast(tx("{action} failed: {error}", { action: tx("Verify {ns}", { ns: name }), error: err.message })); }
}

function compactDialog(name) {
  const policies = [["fast", tx("Fast"), tx("Light compression; shortest run")], ["balanced", tx("Balanced"), tx("The default")], ["compact", tx("Smallest"), tx("Best compression; takes longest")]];
  const group = `cp${Date.now()}`;
  const radios = policies.map(([v, label, d]) => {
    const r = h("input", { type: "radio", name: group, value: v }); r.checked = v === "balanced";
    return h("label", { class: "adm-option" }, r, h("span", { text: label }), h("span", { class: "d", text: d }));
  });
  const target = ui.input({ type: "number", min: "1", max: "4096", step: "1", value: "256" });
  const targetF = ui.field(tx("Target segment size (MB)"), target, { hint: tx("Adjacent sealed segments are merged up to this size (1 to 4096)") });
  const go = h("button", { type: "button", class: "primary" }, tx("Compact"));
  const cancel = h("button", { type: "button", class: "ghost" }, tx("Cancel"));
  const d = ui.dialog(tx("Compact {ns}", { ns: name }), h("div", { class: "adm-form" },
    h("p", { class: "muted", text: tx("Rewrites small sealed segments into larger ones. Records are not changed; the segment being written is not touched.") }),
    h("fieldset", { class: "adm-fieldset", role: "radiogroup" }, h("legend", { text: tx("Compression") }), ...radios), targetF), [cancel, go]);
  cancel.addEventListener("click", () => d.close());
  go.addEventListener("click", async () => {
    const mb = intOrNull(target);
    if (mb === null || !Number.isInteger(mb) || mb < 1 || mb > 4096) { targetF.setError(tx("A whole number from 1 to 4096")); return; }
    const policy = radios.map((l) => l.querySelector("input")).find((r) => r.checked)?.value || "balanced";
    d.close();
    const r = await act(tx("Compact {ns}", { ns: name }), () => adminApi("POST", "/v1/admin/compact", { ns: name, policy, target_mb: mb }));
    if (!r) return;
    const runs = r.compactions || [];
    const sum = (k) => runs.reduce((s, c) => s + (Number(c[k]) || 0), 0);
    ui.dialog(tx("Compaction of {ns}", { ns: name }), ui.kv([
      [tx("Merges"), num(runs.length)],
      [tx("Segments merged"), num(runs.reduce((s, c) => s + (c.inputs?.length || 0), 0))],
      [tx("Records"), num(sum("records"))],
      [tx("Size before"), bytes(sum("input_bytes"))],
      [tx("Size after"), bytes(sum("output_bytes"))],
      [tx("Time"), ui.duration(sum("elapsed_ms") / 1000)],
    ]), []);
  });
}

function eraseDrawer(ns) {
  const held = !!ns.legal_hold;
  const filter = h("textarea", { rows: "3", class: "mono", spellcheck: "false", placeholder: "service = 'orders-api' AND level >= ERROR" });
  const filterF = ui.field(tx("Records matching"), filter, { hint: tx("The search filter language. The filter must not match every record (use retention for that).") });
  const result = h("div", {});
  const preview = h("button", { type: "button" }, tx("Preview"));
  const erase = h("button", { type: "button", class: "danger", disabled: true }, tx("Erase…"));
  const close = h("button", { type: "button", class: "ghost" }, tx("Close"));
  let checked = null; // the filter and count of the last preview
  filter.addEventListener("input", () => { erase.disabled = true; checked = null; });
  const d = ui.drawer(tx("Erase records of {ns}", { ns: ns.name }), h("div", { class: "adm-form" },
    h("p", { class: "muted", text: tx("Removes the matching records for good by rewriting the segments that hold them. Preview first: nothing is erased until you confirm.") }),
    held ? ui.notice("warn", tx("Under legal hold"), tx("The server refuses erasure while the hold is in place. You can still preview; lift the hold in Settings to erase.")) : null,
    filterF, result), [close, h("span", { class: "spacer" }), preview, erase], { wide: true });
  close.addEventListener("click", () => d.close());
  preview.addEventListener("click", ui.once(preview, async () => {
    filterF.setError(""); result.replaceChildren();
    const where = filter.value.trim();
    if (!where) { filterF.setError(tx("Write a filter")); return; }
    try {
      const r = await adminApi("POST", "/v1/admin/erase", { ns: ns.name, where, dry_run: "true" });
      checked = { where, records: r.records };
      result.replaceChildren(r.records
        ? ui.notice("warn", txn("{n} record would be erased", "{n} records would be erased", r.records, { n: num(r.records) }), r.note || "")
        : ui.notice("info", tx("No record matches this filter"), tx("Nothing would be erased.")));
      erase.disabled = held || !r.records;
    } catch (err) { filterF.setError(err.message); }
  }));
  erase.addEventListener("click", () => {
    if (!checked) return;
    const { where, records } = checked;
    ui.confirm({
      title: tx("Erase records"), resource: ns.name, typed: ns.name, verb: tx("Erase for good"),
      impact: [
        txn("{n} record matching the filter is removed for good. This cannot be undone.", "{n} records matching the filter are removed for good. This cannot be undone.", records, { n: num(records) }),
        tx("Filter: {filter}", { filter: where }),
        tx("Copies outside this store are not affected: backups, archives, exports, replicas and producer stores."),
      ],
      run: async () => {
        const r = await act(tx("Erase records of {ns}", { ns: ns.name }), () => adminApi("POST", "/v1/admin/erase", { ns: ns.name, where }));
        if (r) { d.close(); toast(tx("{n} records erased, {segments} segments rewritten", { n: num(r.records), segments: num(r.segments_rewritten) })); }
      },
    });
  });
  filter.focus();
}

// ------------------------------------------------------------------ namespaces: detail

/** What needs action on one namespace: its writer, its quota, a hold, a disabled or deleted state. */
function namespaceDetailIssues(ns, settings, pick) {
  const items = [];
  if (ns.usage?.failed) items.push({ tone: "bad", title: tx("Writes are refused"), text: tx("The writer stopped after an I/O error. Reading keeps working. Check the disk, then restart the server to reopen the namespace; Verify shows whether data is damaged."), action: { label: tx("Verify"), run: () => verifyNamespace(ns.name) } });
  if (ns.error) items.push({ tone: "bad", title: tx("The namespace could not be opened"), text: ns.error.message || ns.error.error || JSON.stringify(ns.error) });
  const used = ns.usage?.quota_used;
  if (isLive(ns) && used !== null && used !== undefined && used >= 0.8) {
    items.push({ tone: used >= 1 ? "bad" : "warn", title: tx("{pct} of the {mb} MB quota", { pct: pct(used), mb: num(ns.quota?.max_mb ?? 0) }), text: tx("Ingestion is refused at 100 %"), action: { label: tx("Edit quota"), run: () => pick("settings", true) } });
  }
  if (ns.state === "deleting") items.push({ tone: "info", title: tx("Being moved to the trash"), text: tx("Ingestion and reading are refused until the move finishes.") });
  if (ns.state === "deleted") {
    const until = ns.deleted_at && settings ? toMs(ns.deleted_at) + settings.trash_days * 864e5 : null;
    items.push({ tone: "warn", title: tx("In the trash"), text: until
      ? tx("Deleted {when}. Recoverable at least until {until}; after that a purge_trash job removes it.", { when: when(ns.deleted_at), until: fmtFull(until) })
      : tx("Deleted {when}. Recover brings it back with its data and settings.", { when: when(ns.deleted_at) }),
    action: { label: tx("Recover"), run: () => recoverNs(ns) } });
  }
  if (ns.state === "disabled") items.push({ tone: "info", title: tx("Disabled"), text: tx("New records are refused; reading and administration keep working. Enable it to accept records again."), action: { label: tx("Enable"), run: () => enableNs(ns) } });
  if (ns.legal_hold) items.push({ tone: "info", title: tx("Under legal hold"), text: ns.legal_hold_reason ? tx("Reason recorded for the hold: {reason}", { reason: ns.legal_hold_reason }) : tx("Retention, deletion and erasure are suspended"), action: { label: tx("See the hold"), run: () => pick("protection", true) } });
  return items;
}

const detail = { ns: "", tab: "summary" };

async function renderNamespaceDetail(name) {
  let ns;
  const [nsRes, settings] = await Promise.all([
    adminApi("GET", "/v1/admin/namespace", { ns: name }).catch((err) => err),
    adminApi("GET", "/v1/admin/settings").catch(() => null),
  ]);
  if (nsRes instanceof Error) {
    if (nsRes.status !== 404 && nsRes.status !== 403) throw nsRes;
    return ui.page({ title: name, crumbs: [name] }, ui.empty({ kind: nsRes.status === 403 ? "forbidden" : "none", title: nsRes.status === 404 ? tx("This namespace does not exist") : undefined, text: nsRes.message,
      action: ui.link("namespaces", "", tx("Back to namespaces")) }));
  } else ns = nsRes;
  if (detail.ns !== ns.name) { detail.ns = ns.name; detail.tab = "summary"; }
  const tabs = [["summary", tx("Summary")], ["settings", tx("Settings")], ["segments", tx("Segments")], ["protection", tx("Protection")]];
  const panel = h("div", { class: "adm-form", role: "tabpanel", id: "ns-tabpanel", tabindex: "0" });
  const bar = h("div", { class: "adm-tabs", role: "tablist", "aria-label": tx("Namespace sections") });
  const pick = (key, focus) => {
    detail.tab = key;
    for (const b of bar.children) { const on = b.dataset.tab === key; b.setAttribute("aria-selected", String(on)); b.tabIndex = on ? 0 : -1; if (on && focus) b.focus(); }
    panel.setAttribute("aria-labelledby", `ns-tab-${key}`);
    drawTab(key, ns, settings, panel);
  };
  for (const [key, label] of tabs) bar.append(h("button", { type: "button", role: "tab", id: `ns-tab-${key}`, "data-tab": key, "aria-controls": "ns-tabpanel", onclick: () => pick(key),
    onkeydown: (ev) => {
      if (ev.key !== "ArrowRight" && ev.key !== "ArrowLeft") return;
      ev.preventDefault();
      const i = tabs.findIndex(([k]) => k === key);
      pick(tabs[(i + (ev.key === "ArrowRight" ? 1 : tabs.length - 1)) % tabs.length][0], true);
    } }, label));
  pick(detail.tab);
  return ui.page({ title: ns.name, scope: { ns: ns.name }, crumbs: [ns.name], actions: nsActions(ns, settings, pick) },
    h("div", { class: "adm-title-row" }, nsState(ns), ns.explicit ? null : h("span", { class: "muted small", text: tx("Created by its first batch") })),
    ui.attention(namespaceDetailIssues(ns, settings, pick), { ok: tx("Writer, quota, legal hold and state checked.") }),
    bar, panel);
}

function drawTab(key, ns, settings, panel) {
  if (key === "summary") panel.replaceChildren(...summaryTab(ns, settings));
  else if (key === "settings") panel.replaceChildren(...settingsTab(ns));
  else if (key === "protection") panel.replaceChildren(...protectionTab(ns, settings));
  else {
    panel.replaceChildren(h("div", { class: "adm-loading", role: "status" }, h("span", { class: "spinner" }), tx("Loading…")));
    segmentsTab(ns).then((nodes) => { if (detail.tab === "segments" && panel.isConnected) panel.replaceChildren(...nodes); });
  }
}

function summaryTab(ns, settings) {
  const u = ns.usage;
  const out = [];
  if (u) {
    out.push(ui.stats(
      ui.stat(tx("Records"), num(u.records), { sub: tx("Last sequence {seq}", { seq: u.last_sequence ?? "–" }) }),
      ui.stat(tx("Size"), bytes(u.bytes), { sub: ns.quota?.max_mb ? quotaMeter(ns) : tx("No storage quota") }),
      ui.stat(tx("Segments"), tx("{sealed} of {n} sealed", { sealed: num(u.sealed_segments), n: num(u.segments) }), { sub: tx("Retention and compaction act on sealed segments only") }),
      ui.stat(tx("Producers"), num(u.producers ?? 0), { sub: tx("Listed below") }),
      compressionStat(ns.compression),
      ui.stat(tx("First record"), ui.time(u.first_time), { sub: u.first_time ? when(u.first_time) : null }),
      ui.stat(tx("Last record"), ui.time(u.last_time), { sub: u.last_time ? when(u.last_time) : null })));
  } else {
    out.push(ui.empty({ kind: "unconfigured", title: tx("No usage figures"), text: isLive(ns) ? tx("The store could not be opened.") : tx("Usage is not measured while the namespace is in the trash.") }));
  }
  const labels = Object.entries(ns.labels || {});
  out.push(h("div", { class: "adm-cols-2" },
    ui.panel(tx("Identity"), {}, h("div", { class: "adm-box" }, ui.kv([
      [tx("Organization"), ns.organization ? h("code", { text: ns.organization }) : null],
      [tx("Project"), ns.project ? h("code", { text: ns.project }) : null],
      [tx("Environment"), ns.environment ? h("code", { text: ns.environment }) : null],
      [tx("Description"), ns.description || null],
      [tx("Labels"), labels.length ? h("div", { class: "adm-chips" }, ...labels.map(([k, v]) => h("span", { class: "adm-chip", text: `${k}=${v}` }))) : null],
      [tx("Created"), ns.created ? ui.time(ns.created) : tx("on first batch")],
      [tx("Deleted"), ns.deleted_at ? ui.time(ns.deleted_at) : null],
    ]))),
    ui.panel(tx("Limits"), {}, h("div", { class: "adm-box" }, ui.kv([
      [tx("Storage quota"), ns.quota?.max_mb ? tx("{mb} MB", { mb: num(ns.quota.max_mb) }) : tx("No quota")],
      [tx("Rate quota"), ns.quota?.records_per_second ? tx("{n} records/s", { n: num(ns.quota.records_per_second) }) : tx("No limit")],
      [tx("Retention"), retentionLine(ns, settings)],
      [tx("Legal hold"), ns.legal_hold ? holdChip(ns) : tx("Not held")],
    ])))));
  if (isLive(ns) && ns.producers) out.push(producersPanel(ns));
  const services = ns.services || [];
  if (isLive(ns)) out.push(ui.panel(tx("Services"), { note: services.length ? txn("{n} service", "{n} services", services.length, { n: num(services.length) }) : null },
    services.length ? h("div", { class: "adm-chips" }, ...services.map((s) => h("span", { class: "adm-chip", text: s }))) : h("p", { class: "muted", text: tx("No service names recorded yet.") })));
  return out;
}

/** How much smaller the stored blocks are than the records they hold; measured on up to 512 blocks. */
function compressionStat(c) {
  if (!c) return null;
  if (!c.blocks_sampled || !c.ratio) return ui.stat(tx("Compression"), "–", { sub: tx("No compressed blocks yet") });
  const sampled = c.blocks_sampled < c.blocks;
  return ui.stat(tx("Compression"), `${c.ratio < 10 ? c.ratio.toFixed(1) : Math.round(c.ratio)}×`, {
    sub: tx("{raw} of records in {stored}", { raw: bytes(c.raw_bytes), stored: bytes(c.stored_bytes) }),
    hint: sampled ? tx("Measured on {n} of {total} blocks, spread over the namespace.", { n: num(c.blocks_sampled), total: num(c.blocks) }) : tx("Measured on all {n} blocks.", { n: num(c.blocks) }) });
}

/** The producers that wrote to the namespace: the last sequence each wrote, and what it sent since the server started. */
function producersPanel(ns) {
  const list = ns.producers;
  const total = ns.usage?.producers ?? list.length;
  return ui.panel(tx("Producers"), { note: total > list.length ? tx("The {shown} seen most recently, of {n}", { shown: num(list.length), n: num(total) }) : null },
    ui.table({
      id: "ns-producers", rows: list, caption: tx("Producers"), pageSize: 25,
      empty: { kind: "none", title: tx("No producer has written here yet") },
      columns: [
        { key: "producer", label: tx("Producer"), cls: "mono", render: (p) => h("code", { text: p.producer }) },
        { key: "last_seen", label: tx("Last batch"), sort: (p) => p.last_seen || "", render: (p) => (p.last_seen ? ui.time(p.last_seen) : h("span", { class: "muted", text: tx("not since the server started") })) },
        { key: "batches", label: tx("Batches since start"), num: true, sort: (p) => p.batches ?? -1, render: (p) => (p.batches === null || p.batches === undefined ? "–" : num(p.batches)) },
        { key: "records", label: tx("Records since start"), num: true, sort: (p) => p.records ?? -1, render: (p) => (p.records === null || p.records === undefined ? "–" : num(p.records)) },
        { key: "through", label: tx("Last producer sequence"), num: true, optional: true, sort: (p) => Number(p.through), render: (p) => p.through },
      ],
    }),
    h("p", { class: "muted small", text: tx("The last sequence of each producer is kept with the data. Batches, records and the last batch are counted in memory and start again when the server restarts.") }));
}

function retentionLine(ns, settings) {
  const { policy, source } = effectivePolicy(ns, settings);
  const label = SOURCE_LABEL()[source];
  if (!policy) return h("span", { text: settings ? label : tx("No information") });
  return h("span", {}, policyText(policy), " ", h("span", { class: "muted small", text: `(${label})` }), ns.legal_hold ? h("span", { class: "muted small", text: ` · ${tx("suspended by the legal hold")}` }) : null);
}

function settingsTab(ns) {
  if (!isLive(ns)) return [ui.empty({ kind: "unconfigured", title: tx("Read only"), text: tx("Recover the namespace to change its settings.") })];
  const form = namespaceForm(ns);
  const save = h("button", { type: "button", class: "primary" }, tx("Save changes"));
  const reset = h("button", { type: "button", class: "ghost", onclick: () => renderAdmin(true) }, tx("Discard changes"));
  const send = (body) => ui.track(tx("Save {ns}", { ns: ns.name }), adminApi("PATCH", "/v1/admin/namespace", { ns: ns.name }, body))
    .then(() => { toast(tx("Namespace {ns} saved", { ns: ns.name })); return renderAdmin(true); }, (err) => formError(form, err));
  save.addEventListener("click", ui.once(save, async () => {
    const out = form.collect();
    if (!out) return;
    if (!Object.keys(out.body).length) { toast(tx("Nothing changed")); return; }
    if (out.lifting) {
      ui.confirm({ title: tx("Lift the legal hold"), resource: ns.name, verb: tx("Lift the hold"),
        impact: [tx("Retention, deletion, purge and erasure work again for this namespace."), tx("A retention job that runs next may delete segments the hold was keeping."), ns.legal_hold_reason ? tx("Reason recorded for the hold: {reason}", { reason: ns.legal_hold_reason }) : null],
        run: () => send(out.body) });
      return;
    }
    await send(out.body);
  }));
  return [form.node, h("div", { class: "row-end" }, reset, " ", save)];
}

async function segmentsTab(ns) {
  if (!isLive(ns)) return [ui.empty({ kind: "unconfigured", title: tx("No segments to show"), text: tx("The namespace is in the trash.") })];
  let cat;
  try { cat = await adminApi("GET", "/v1/catalog", { ns: ns.name }); } catch (err) {
    if (err.status === 403) return [ui.empty({ kind: "forbidden", text: tx("Listing segments needs the read scope; this token does not have it for {ns}.", { ns: ns.name }) })];
    return [ui.empty({ kind: err.status === 0 ? "offline" : "error", text: err.message })];
  }
  const segs = cat.segments || [];
  const sealed = segs.filter((s) => s.sealed).length;
  return [
    h("p", { class: "muted", text: tx("{n} segments, {sealed} sealed. The open segment receives new records; it is sealed when it is full or the server closes it.", { n: num(segs.length), sealed: num(sealed) }) }),
    ui.table({
      id: "ns-segments", caption: tx("Segments"), rows: segs, pageSize: 25,
      search: (s) => [s.id, ...(s.services || [])].join(" "),
      filters: [{ key: "sealed", label: tx("State"), options: [["yes", tx("Sealed")], ["no", tx("Being written")]], test: (s, v) => !!s.sealed === (v === "yes") }],
      columns: [
        { key: "id", label: tx("Segment"), cls: "mono", sort: (s) => Number(s.id) || s.id },
        { key: "sealed", label: tx("State"), sort: (s) => (s.sealed ? 1 : 0), render: (s) => (s.sealed ? ui.status("ok", tx("Sealed")) : ui.status("live", tx("Being written"))) },
        { key: "records", label: tx("Records"), num: true, sort: (s) => s.records ?? 0, render: (s) => num(s.records ?? 0) },
        { key: "bytes", label: tx("Size"), num: true, sort: (s) => s.bytes ?? -1, render: (s) => (s.bytes === undefined ? "–" : bytes(s.bytes)) },
        { key: "seq", label: tx("Sequences"), optional: true, sort: false, render: (s) => (s.first_seq ? h("span", { class: "mono", text: `${s.first_seq}–${s.last_seq}` }) : "–") },
        { key: "min_time", label: tx("Oldest record"), sort: (s) => s.min_time || "", render: (s) => ui.time(s.min_time, { absolute: true }) },
        { key: "max_time", label: tx("Newest record"), sort: (s) => s.max_time || "", render: (s) => ui.time(s.max_time, { absolute: true }) },
        { key: "services", label: tx("Services"), optional: true, hidden: true, sort: false, render: (s) => (s.services || []).join(", ") },
      ],
      empty: { title: tx("No segments yet"), text: tx("The first batch creates the first segment.") },
    })];
}

function protectionTab(ns, settings) {
  const f = adm.me.features || {};
  return [
    h("div", { class: "adm-cols-2" },
      ui.panel(tx("Backups"), { actions: [linkTo(BACKUP_KEYS, ns.name, tx("Open backups of this namespace"))] }, h("div", { class: "adm-box" }, ui.kv([
        [tx("Backups on this server"), f.backups ? ui.health("protected", tx("Configured")) : ui.health("unconfigured", tx("No backup directory"))],
        [tx("Encrypted backups"), f.encrypted_backups ? ui.status("ok", tx("Yes")) : ui.status("off", tx("No"))],
        [tx("Remote copies"), f.remote_backups ? ui.status("ok", tx("Configured")) : ui.health("unconfigured")],
      ]))),
      ui.panel(tx("Retention"), { actions: [ui.link("retention", "", tx("Open retention"))] }, h("div", { class: "adm-box" }, ui.kv([
        [tx("Policy"), retentionLine(ns, settings)],
        [tx("Archive directory"), f.archive ? ui.status("ok", tx("Configured")) : ui.health("unconfigured")],
        [tx("Trash"), settings ? tx("A deleted namespace stays recoverable for {days} days", { days: num(settings.trash_days) }) : null],
      ])))),
    ui.panel(tx("Legal hold"), {}, h("div", { class: "adm-box" }, ns.legal_hold ? ui.kv([
      [tx("State"), holdChip(ns)],
      [tx("Since"), ns.legal_hold_since ? ui.time(ns.legal_hold_since) : h("span", { class: "muted", text: tx("Not recorded by this server version") })],
      [tx("Set by"), ns.legal_hold_by ? h("code", { text: ns.legal_hold_by }) : h("span", { class: "muted", text: tx("Not recorded") })],
      [tx("Reason"), ns.legal_hold_reason || h("span", { class: "muted", text: tx("No reason given") })],
      [tx("Effect"), tx("Retention, deletion, purge and erasure are refused. Ingestion, reading, backups and compaction keep working.")],
    ]) : h("p", { class: "muted", text: tx("Not held. Place a hold in Settings to suspend retention, deletion and erasure (for an investigation or a legal request).") }))),
  ];
}

async function renderNamespaces(arg) { return arg ? renderNamespaceDetail(arg) : renderNamespaceList(); }

// ------------------------------------------------------------------ storage

function dirRow(label, value, configured) {
  if (value === null || value === undefined) return [label, configured === false ? ui.health("unconfigured") : ui.health("unknown")];
  if (value.error || value.bytes === null) return [label, ui.status("bad", tx("Could not be read"), { title: value.error || null })];
  return [label, h("span", {}, bytes(value.bytes), " ", h("span", { class: "muted small", text: txn("{n} file", "{n} files", value.files ?? 0, { n: num(value.files ?? 0) }) }))];
}

/** What needs action on the storage: free space, the threshold, directories that could not be measured, remote uploads. */
function storageIssues(o, settings) {
  const items = [];
  if (!o) return items;
  const global = adm.me.global !== false;
  const st = o.storage || {};
  const hot = st.hot || {};
  const toRetention = { label: tx("Open retention"), section: "retention" };
  if (global && Number.isFinite(hot.disk_total) && hot.disk_total > 0 && Number.isFinite(hot.disk_free)) {
    const floor = settings?.min_free_mb ? settings.min_free_mb * 1048576 : null;
    const free = tx("{free} free of {total}.", { free: bytes(hot.disk_free), total: bytes(hot.disk_total) });
    if (floor !== null && hot.disk_free < floor) items.push({ tone: "bad", title: tx("Free space is below the configured minimum"), text: `${free} ${tx("Delete or move data, apply retention, or add disk before writes fail.")}`, action: toRetention });
    else if (hot.disk_free * 10 < hot.disk_total) items.push({ tone: "warn", title: tx("Less than 10 % of the data disk is free"), text: `${free} ${tx("Delete or move data, apply retention, or add disk before writes fail.")}`, action: toRetention });
    const key = sectionKey(SETTINGS_KEYS);
    if (floor === null && settings) items.push({ tone: "info", title: tx("No minimum free space is set."), text: tx("Only the 10 % free warning applies"), action: key ? { label: tx("Set a threshold"), section: key } : undefined });
  }
  if (global && st.dirs === undefined) items.push({ tone: "info", title: tx("Not measured by this server version"), text: tx("Update the server to see the sizes of the backup, archive and trash directories.") });
  if (global && st.dirs) {
    for (const [k, label] of [["backups", tx("Backups")], ["archive", tx("Archive")], ["trash", tx("Trash")]]) {
      const d = st.dirs[k];
      if (d && (d.error || d.bytes === null)) items.push({ tone: "warn", title: tx("{dir}: the directory could not be read", { dir: label }), text: d.error || "" });
    }
  }
  const up = st.remote?.last_upload;
  if (up && up.ok === false) {
    const key = sectionKey(BACKUP_KEYS);
    items.push({ tone: "bad", title: tx("The last remote upload failed"), text: up.error || "", action: key ? { label: tx("Open backups"), section: key } : undefined });
  }
  return items;
}

async function renderStorage() {
  const global = adm.me.global !== false;
  const [o, { namespaces }, settings] = await Promise.all([adminApi("GET", "/v1/admin/overview"), adminApi("GET", "/v1/admin/namespaces"), adminApi("GET", "/v1/admin/settings").catch(() => null)]);
  note({ namespaces, overview: o, settings });
  const st = o.storage || {};
  const hot = st.hot || {};
  const used = namespaces.reduce((s, n) => s + (n.usage?.bytes || 0), 0);
  const out = [ui.attention(storageIssues(o, settings), { ok: global ? tx("Free space, directories and remote copies checked.") : tx("Your namespaces' usage checked.") })];

  // Hot tier
  if (global && Number.isFinite(hot.disk_total) && hot.disk_total > 0 && Number.isFinite(hot.disk_free)) {
    const diskUsed = hot.disk_total - hot.disk_free;
    const floor = settings?.min_free_mb ? settings.min_free_mb * 1048576 : null;
    const low = floor !== null && hot.disk_free < floor;
    const meter = ui.meter(diskUsed / hot.disk_total, { tone: low ? "bad" : undefined, label: tx("Data disk {pct} used", { pct: pct(diskUsed / hot.disk_total) }) });
    meter.classList.add("wide");
    out.push(ui.panel(tx("Hot tier: the data disk"), { note: tx("Segments on this server's disk; every query reads from here"), actions: [linkTo(SETTINGS_KEYS, "", tx("Change in settings"))] },
      ui.stats(
        ui.stat(tx("LatticeLog data"), bytes(hot.bytes ?? used), { sub: tx("{pct} of the disk", { pct: share((hot.bytes ?? used) / hot.disk_total) }) }),
        ui.stat(tx("Free"), bytes(hot.disk_free), { tone: low ? "bad" : hot.disk_free * 10 < hot.disk_total ? "warn" : null, sub: tx("of {total}", { total: bytes(hot.disk_total) }) }),
        ui.stat(tx("Alert threshold"), floor !== null ? bytes(floor) : tx("Not set"), { sub: floor !== null ? tx("Critical alert below this free space") : null })),
      h("div", { class: "adm-box" }, meter,
        h("p", { class: "muted small", text: tx("{used} used of {total}, including files that are not LatticeLog's.", { used: bytes(diskUsed), total: bytes(hot.disk_total) }) }))));
  } else if (global) {
    out.push(ui.panel(tx("Hot tier: the data disk"), {}, ui.stats(ui.stat(tx("LatticeLog data"), bytes(hot.bytes ?? used)), ui.stat(tx("Free"), ui.health("unknown"), { sub: tx("The server could not read the disk size") }))));
  } else {
    out.push(ui.panel(tx("Your namespaces on the data disk"), { note: tx("Disk capacity is shown to administrators of every namespace") },
      ui.stats(ui.stat(tx("Used"), bytes(used), { sub: txn("{n} namespace", "{n} namespaces", namespaces.length, { n: num(namespaces.length) }) }),
        ui.stat(tx("Records"), num(namespaces.reduce((s, n) => s + (n.usage?.records || 0), 0))))));
  }

  // Largest namespaces
  const ranked = namespaces.filter((n) => n.usage).sort((a, b) => b.usage.bytes - a.usage.bytes);
  const top = ranked.slice(0, 10);
  out.push(ui.panel(tx("Largest namespaces"), { note: ranked.length > 10 ? tx("Top 10 of {n}", { n: num(ranked.length) }) : null, actions: [ui.link("namespaces", "", tx("All namespaces"))] },
    ui.table({
      id: "storage-largest", caption: tx("Largest namespaces"), rows: top, pageSize: 10,
      columns: [
        { key: "name", label: tx("Namespace"), sort: false, render: (n) => ui.link("namespaces", n.name, n.name) },
        { key: "size", label: tx("Size"), num: true, sort: false, render: (n) => bytes(n.usage.bytes) },
        { key: "share", label: tx("Share"), sort: false, render: (n) => ui.meter(used ? n.usage.bytes / used : 0, { tone: "share", text: share(used ? n.usage.bytes / used : 0), label: tx("{pct} of the data", { pct: share(used ? n.usage.bytes / used : 0) }) }) },
        { key: "records", label: tx("Records"), num: true, sort: false, render: (n) => num(n.usage.records) },
        { key: "segments", label: tx("Segments"), num: true, optional: true, hidden: true, sort: false, render: (n) => num(n.usage.segments) },
        { key: "quota", label: tx("Quota used"), sort: false, render: quotaMeter },
      ],
      empty: { title: tx("No data stored yet") },
    })));

  // Directories
  const f = adm.me.features || {};
  let dirs;
  if (!global) dirs = h("p", { class: "muted", text: tx("Backup, archive and trash directories are server-wide: their sizes are shown to administrators of every namespace.") });
  else if (st.dirs === undefined) dirs = ui.health("unknown"); // the strip says why
  else {
    const d = st.dirs || {};
    dirs = h("div", { class: "adm-box" }, ui.kv([
      dirRow(tx("Backups"), d.backups, st.backups ?? f.backups),
      dirRow(tx("Archive"), d.archive, st.archive ?? f.archive),
      dirRow(tx("Trash"), d.trash, true),
      [tx("Measured"), d.measured_at ? ui.time(d.measured_at) : tx("Not yet: measured shortly after start and then every 5 minutes")],
    ]));
  }

  // Copies and encryption: what this server has is shown; what it does not have is folded away.
  const enc = st.encryption || {};
  const have = [];
  const missing = [];
  if (st.remote) {
    have.push([tx("Remote copies (S3)"), ui.status("ok", tx("Configured"))]);
    if (st.remote.location || st.remote.target) have.push([tx("Target"), h("code", { text: st.remote.location || st.remote.target })]);
    if (st.remote.last_upload) have.push([tx("Last upload"), h("span", {}, st.remote.last_upload.ok ? ui.status("ok", tx("Succeeded")) : ui.status("bad", tx("Failed"), { title: st.remote.last_upload.error || null }), " ", ui.time(st.remote.last_upload.time))]);
  } else missing.push([tx("Remote copies (S3)"), ui.health("unconfigured")]);
  if (enc.backups_and_archives) {
    have.push([tx("Backups and archives"), ui.health("protected", tx("Encrypted"))]);
    if (enc.key_id) have.push([tx("Active key"), h("code", { text: enc.key_id })]);
    have.push([tx("Keys loaded"), num(enc.keys ?? 0)]);
  } else missing.push([tx("Backups and archives"), ui.health("unprotected", tx("Not encrypted")), h("span", { class: "muted small", text: tx("Start the server with a key file to encrypt them.") })]);
  if (enc.live_data) have.push([tx("Live data"), ui.status("ok", tx("Encrypted"))]);
  else missing.push([tx("Encryption at rest"), ui.health("unconfigured"), h("span", { class: "muted small", text: tx("Start the server with --encrypt-data and a key provider (--encryption-key-file, --key-command or --kms).") })]);
  const warm = st.warm || {};
  if (warm.available) {
    have.push([tx("Warm and cold tiers"), ui.status("ok", tx("Configured"))]);
    if (warm.target) have.push([tx("Target"), h("code", { text: warm.target })]);
    const c = warm.cache || {};
    have.push([tx("Block cache"), tx("{hits} hits · {misses} misses · {used} of {limit}", { hits: num(c.hits ?? 0), misses: num(c.misses ?? 0), used: bytes(c.bytes ?? 0), limit: bytes(c.limit_bytes ?? 0) })]);
  } else missing.push([tx("Warm and cold tiers"), ui.health("unconfigured"), h("span", { class: "muted small", text: tx("Start the server with --tier-storage s3://bucket/prefix, then give namespaces a tiering policy.") })]);

  out.push(h("div", { class: "adm-cols-2" },
    ui.panel(tx("Directories"), { note: tx("On this server's disks") }, dirs),
    have.length ? ui.panel(tx("Copies and encryption"), {}, h("div", { class: "adm-box" }, ui.kv(have))) : null));
  out.push(ui.fold(tx("Not available on this server"), h("div", { class: "adm-box" }, ui.kv(missing))));

  return ui.page({ title: tx("Storage"), scope: global ? "server" : "mine", intro: tx("Where the data lives and how much space it takes.") }, ...out);
}

// ------------------------------------------------------------------ retention

function lifecycleFlow(namespaces, settings) {
  const f = adm.me.features || {};
  const live = namespaces.filter(isLive);
  const held = live.filter((n) => n.legal_hold).length;
  const own = live.filter((n) => n.retention).length;
  const byDefault = settings?.default_retention ? live.filter((n) => !n.retention).length : 0;
  const step = (title, text, cls = "") => h("div", { class: `step ${cls}`, role: "listitem" }, h("strong", { text: title }), h("span", { text }));
  const arrow = () => h("span", { class: "arrow", "aria-hidden": "true", text: "→" });
  return h("div", { class: "adm-flow", role: "list", "aria-label": tx("Data lifecycle") },
    step(tx("Ingest"), tx("Producers send batches")), arrow(),
    step(tx("Open segment"), tx("Receives new records; never removed by retention")), arrow(),
    step(tx("Sealed segments"), tx("Closed and read-only; retention removes whole sealed segments")), arrow(),
    step(tx("Retention"), held ? tx("{own} with their own policy, {def} by the server default; {held} held", { own: num(own), def: num(byDefault), held: num(held) }) : tx("{own} with their own policy, {def} by the server default", { own: num(own), def: num(byDefault) }), held ? "held" : ""), arrow(),
    f.archive ? step(tx("Archive"), tx("Copied and verified first when the policy says archive")) : step(tx("Archive"), tx("No archive directory: removed segments are not kept"), "off"), arrow(),
    step(tx("Namespace trash"), settings ? tx("A deleted namespace stays recoverable for {days} days", { days: num(settings.trash_days) }) : tx("A deleted namespace stays recoverable for a while")), arrow(),
    step(tx("Purged"), tx("Removed for good by Purge or a purge_trash job; backups keep their copies")));
}

function policyDrawer(ns) {
  const fields = retentionFields(ns.retention);
  const top = h("div", {});
  const cancel = h("button", { type: "button", class: "ghost" }, tx("Cancel"));
  const clear = ns.retention ? h("button", { type: "button" }, tx("Use the server default")) : null;
  const save = h("button", { type: "button", class: "primary" }, tx("Save policy"));
  const d = ui.drawer(tx("Retention of {ns}", { ns: ns.name }), h("div", { class: "adm-form" }, top,
    h("p", { class: "muted", text: tx("The policy is applied when a retention job runs or when you apply it from the preview. Saving it deletes nothing.") }),
    ns.legal_hold ? ui.notice("warn", tx("Under legal hold"), tx("Nothing is deleted while the hold is in place, whatever the policy says.")) : null,
    fields.node), [cancel, h("span", { class: "spacer" }), clear, save]);
  const send = (body) => ui.track(tx("Save {ns}", { ns: ns.name }), adminApi("PATCH", "/v1/admin/namespace", { ns: ns.name }, body))
    .then(() => { d.close(); toast(tx("Retention of {ns} saved", { ns: ns.name })); return renderAdmin(true); }, (err) => top.replaceChildren(ui.notice("bad", tx("The server refused the change"), err.message)));
  cancel.addEventListener("click", () => d.close());
  clear?.addEventListener("click", ui.once(clear, () => send({ clear_retention: true })));
  save.addEventListener("click", ui.once(save, async () => {
    const r = fields.read();
    if (r.error) return;
    if (!r.policy) { if (ns.retention) await send({ clear_retention: true }); else d.close(); return; }
    if (samePolicy(r.policy, ns.retention)) { toast(tx("Nothing changed")); return; }
    await send({ retention: r.policy });
  }));
  fields.focus();
}

function previewDrawer(ns, settings) {
  const { policy } = effectivePolicy(ns, settings);
  const age = ui.input({ placeholder: policy?.max_age || tx("e.g. 30d") });
  const mb = ui.input({ type: "number", min: "1", step: "1", placeholder: policy?.max_mb ? String(policy.max_mb) : "" });
  const ageF = ui.field(tx("Try another age"), age, { hint: tx("Optional; empty uses the policy") });
  const mbF = ui.field(tx("Try another size (MB)"), mb, { hint: tx("Optional; empty uses the policy") });
  const result = h("div", { class: "adm-form" });
  const run = h("button", { type: "button" }, tx("Preview"));
  const apply = h("button", { type: "button", class: "danger", disabled: true }, tx("Apply now…"));
  const close = h("button", { type: "button", class: "ghost" }, tx("Close"));
  let last = null;
  const d = ui.drawer(tx("Retention preview · {ns}", { ns: ns.name }), h("div", { class: "adm-form" },
    ui.kv([[tx("Policy"), retentionLine(ns, settings)]]),
    h("fieldset", { class: "adm-fieldset" }, h("legend", { text: tx("What if") }), h("div", { class: "adm-form-grid" }, ageF, mbF),
      h("p", { class: "hint small muted", text: tx("Values tried here apply to this preview and to Apply now only, and never archive.") })),
    result), [close, h("span", { class: "spacer" }), run, apply], { wide: true });
  close.addEventListener("click", () => d.close());
  const params = () => {
    ageF.setError(""); mbF.setError("");
    const a = age.value.trim(); const m = intOrNull(mb);
    if (a && !validDuration(a)) { ageF.setError(tx("A positive number and a unit: s, m, h, d or w (e.g. 30d)")); return null; }
    if (m !== null && (!Number.isInteger(m) || m < 1)) { mbF.setError(tx("A whole number of MB, 1 or more")); return null; }
    const p = { ns: ns.name };
    if (a) p.max_age = a;
    if (m !== null) p.max_mb = m;
    return p;
  };
  const preview = async () => {
    const p = params();
    if (!p) return;
    apply.disabled = true; last = null;
    result.replaceChildren(h("div", { class: "adm-loading", role: "status" }, h("span", { class: "spinner" }), tx("Loading…")));
    try {
      const r = await adminApi("POST", "/v1/admin/retention", { ...p, dry_run: "true" });
      last = { p, r };
      const archives = r.policy?.archive && r.policy_source !== "request";
      result.replaceChildren(
        r.segments ? ui.notice("warn", tx("{records} records in {segments} segments ({size}) would be removed", { records: num(r.records), segments: num(r.segments), size: bytes(r.bytes) }),
          [tx("Policy used: {policy}.", { policy: policyText(r.policy) }), archives ? tx("They are archived first.") : tx("They are not archived.")].join(" "))
          : ui.notice("ok", tx("Nothing would be removed now"), tx("Policy used: {policy}.", { policy: policyText(r.policy) })),
        r.segments ? ui.table({ caption: tx("Segments that would be removed"), rows: r.deleted || [], pageSize: 10, columns: [
          { key: "segment_id", label: tx("Segment"), cls: "mono" },
          { key: "reason", label: tx("Why"), render: (s) => h("span", { class: "mono", text: s.reason }) },
          { key: "records", label: tx("Records"), num: true, render: (s) => num(s.records) },
          { key: "bytes", label: tx("Size"), num: true, render: (s) => bytes(s.bytes) },
          { key: "seq", label: tx("Sequences"), sort: false, render: (s) => h("span", { class: "mono", text: `${s.first_seq}–${s.last_seq}` }) },
          { key: "max_time", label: tx("Newest record"), render: (s) => ui.time(s.max_time, { absolute: true }) }] }) : null,
        archives && !adm.me.features?.archive ? ui.notice("bad", tx("Applying will fail"), tx("The policy archives first, but this server has no archive directory.")) : null);
      apply.disabled = !r.segments;
    } catch (err) {
      const why = err.code === "legal_hold" ? [tx("Under legal hold"), tx("Nothing is deleted while the hold is in place.")]
        : err.code === "retention_skipped" ? [tx("No policy applies"), tx("Set a policy for this namespace or a server default, or try values above.")]
        : [tx("The preview failed"), err.message];
      result.replaceChildren(ui.notice(err.code === "legal_hold" || err.code === "retention_skipped" ? "info" : "bad", why[0], why[1]));
    }
  };
  run.addEventListener("click", ui.once(run, preview));
  apply.addEventListener("click", () => {
    if (!last) return;
    const { p, r } = last;
    const archives = r.policy?.archive && r.policy_source !== "request";
    ui.confirm({
      title: tx("Apply retention"), resource: ns.name, typed: ns.name, verb: tx("Delete segments"),
      impact: [
        tx("{records} records in {segments} sealed segments ({size}) are removed from {ns}.", { records: num(r.records), segments: num(r.segments), size: bytes(r.bytes), ns: ns.name }),
        archives ? tx("They are copied to the archive and verified first.") : tx("They are not archived: only existing backups keep a copy."),
        tx("The figures come from the preview; records sealed since then may be included."),
      ],
      run: async () => {
        const out = await act(tx("Apply retention to {ns}", { ns: ns.name }), () => adminApi("POST", "/v1/admin/retention", p));
        if (out) { d.close(); toast(tx("{records} records in {segments} segments removed from {ns}", { records: num(out.records), segments: num(out.segments), ns: ns.name })); }
      },
    });
  });
  if (policy && !ns.legal_hold) preview();
}

function outcomeText(o) {
  return { succeeded: tx("Succeeded"), failed: tx("Failed"), interrupted: tx("Interrupted"), cancelled: tx("Cancelled") }[o] || o;
}

function scheduleText(s) { return s?.cron ? `cron ${s.cron}` : s?.every ? tx("every {every}", { every: s.every }) : "–"; }

function scheduleDrawer(namespaces) {
  const nsSel = ui.select([["*", tx("Every namespace I administer")], ...namespaces.filter(isLive).map((n) => [n.name, n.name])], "*");
  let mode = "every";
  const value = ui.input({ class: "mono", value: "1d" });
  const valueF = ui.field(tx("Every"), value, { hint: tx("At least 1m; e.g. 6h, 1d") });
  const seg = ui.segmented([["every", tx("Interval")], ["cron", tx("Cron (UTC)")]], mode, (v) => {
    mode = v; value.value = v === "cron" ? "30 2 * * *" : "1d";
    valueF.querySelector("label").textContent = v === "cron" ? tx("Cron expression") : tx("Every");
    valueF.querySelector(".hint").textContent = v === "cron" ? tx("5 numeric fields: minute hour day month weekday, in UTC") : tx("At least 1m; e.g. 6h, 1d");
    upcoming();
  }, tx("Schedule type"));
  const dry = ui.check(tx("Report only: count what would go, delete nothing"), false);
  const retries = ui.input({ type: "number", min: "0", max: "10", step: "1", value: "3" });
  const retriesF = ui.field(tx("Retries after a failure"), retries, { hint: tx("0 to 10; waits 30 s, doubling up to 1 h") });
  const next = h("div", { class: "small", "aria-live": "polite" });
  const top = h("div", {});
  let seq = 0; let timer = 0;
  async function upcoming() {
    const mine = ++seq;
    const v = value.value.trim();
    valueF.setError("");
    if (!v) { next.replaceChildren(); return; }
    try {
      const r = await adminApi("GET", "/v1/admin/schedule/preview", { [mode]: v, count: 5 });
      if (mine !== seq) return;
      next.replaceChildren(h("span", { class: "muted", text: tx("Next runs ({tz})", { tz: r.timezone || "UTC" }) }),
        h("ul", {}, ...(r.next || []).map((t) => h("li", {}, ui.time(t, { absolute: true })))));
    } catch (err) {
      if (mine !== seq) return;
      if (err.status === 404) next.replaceChildren(h("span", { class: "muted", text: tx("This server version cannot preview the next runs.") }));
      else { next.replaceChildren(); valueF.setError(err.message); }
    }
  }
  value.addEventListener("input", () => { clearTimeout(timer); timer = setTimeout(upcoming, 400); });
  const cancel = h("button", { type: "button", class: "ghost" }, tx("Cancel"));
  const save = h("button", { type: "button", class: "primary" }, tx("Create schedule"));
  const d = ui.drawer(tx("Schedule retention"), h("div", { class: "adm-form" }, top,
    h("p", { class: "muted", text: tx("A retention job applies each namespace's policy (or the server default). Namespaces under legal hold or without a policy are skipped.") }),
    ui.field(tx("Namespace"), nsSel), h("div", {}, seg), valueF, next, dry, retriesF), [cancel, save]);
  cancel.addEventListener("click", () => d.close());
  save.addEventListener("click", ui.once(save, async () => {
    const v = value.value.trim();
    const n = intOrNull(retries);
    retriesF.setError("");
    if (!v) { valueF.setError(tx("Required")); return; }
    if (n === null || !Number.isInteger(n) || n < 0 || n > 10) { retriesF.setError(tx("A whole number from 0 to 10")); return; }
    const body = { kind: "retention", namespace: nsSel.value, [mode]: v, max_retries: n };
    if (dry.input.checked) body.options = { dry_run: true };
    try {
      await ui.track(tx("Schedule retention"), adminApi("POST", "/v1/admin/jobs", {}, body));
      d.close(); toast(tx("Retention schedule created"));
      await renderAdmin(true);
    } catch (err) {
      if (err.code === "invalid_schedule") valueF.setError(err.message);
      else top.replaceChildren(ui.notice("bad", tx("The server refused the change"), err.message));
    }
  }));
  upcoming();
}

const retentionJobsOf = (jobsRes) => (jobsRes?.jobs || []).filter((j) => j.kind === "retention");
const coveredBy = (jobs, n) => jobs.filter((j) => j.namespace === n.name || j.namespace === "*");

/** What needs action on retention: policies that will fail, policies no job applies, failed runs, held namespaces. */
function retentionIssues(namespaces, settings, jobsRes) {
  const items = [];
  const live = namespaces.filter(isLive);
  const noArchive = !adm.me.features?.archive;
  let defaultFails = 0;
  for (const n of live) {
    const e = effectivePolicy(n, settings);
    if (n.legal_hold || !e.policy?.archive || !noArchive) continue;
    if (e.source === "server") { defaultFails++; continue; }
    items.push({ tone: "bad", title: tx("{ns}: applying will fail", { ns: n.name }), text: tx("The policy archives first, but this server has no archive directory."), action: { label: tx("Edit policy"), run: () => policyDrawer(n) } });
  }
  if (defaultFails) {
    const key = adm.me.global !== false ? sectionKey(SETTINGS_KEYS) : null;
    items.push({ tone: "bad", title: txn("The server default fails for {n} namespace", "The server default fails for {n} namespaces", defaultFails, { n: num(defaultFails) }), text: tx("The policy archives first, but this server has no archive directory."), action: key ? { label: tx("Edit in settings"), section: key } : undefined });
  }
  if (jobsRes) {
    const jobs = retentionJobsOf(jobsRes);
    const schedule = { label: tx("Schedule retention"), run: () => scheduleDrawer(namespaces) };
    const withPolicy = live.filter((n) => !n.legal_hold && effectivePolicy(n, settings).policy);
    const uncovered = withPolicy.filter((n) => !coveredBy(jobs, n).some((j) => j.enabled));
    if (withPolicy.length && !jobs.length) items.push({ tone: "warn", title: tx("No retention job"), text: tx("Policies are applied only when a retention job runs or when you apply them from a preview."), action: schedule });
    else if (uncovered.length) {
      items.push({ tone: "warn", title: txn("{n} namespace with a policy has no enabled retention job", "{n} namespaces with a policy have no enabled retention job", uncovered.length, { n: num(uncovered.length) }),
        text: uncovered.slice(0, 3).map((n) => n.name).join(", ") + (uncovered.length > 3 ? ` +${uncovered.length - 3}` : ""), action: schedule });
    }
    const jobsKey = sectionKey(JOBS_KEYS);
    for (const j of jobs) {
      if (j.status?.last_outcome === "failed") items.push({ tone: "bad", title: tx("The last run of retention job {id} failed", { id: j.id }), text: j.status.last_finished ? when(j.status.last_finished) : "", action: jobsKey ? { label: tx("All jobs"), section: jobsKey } : undefined });
    }
  }
  const held = live.filter((n) => n.legal_hold);
  if (held.length) {
    items.push({ tone: "info", title: txn("{n} namespace is under legal hold", "{n} namespaces are under legal hold", held.length, { n: num(held.length) }), text: tx("Nothing is deleted while the hold is in place."),
      action: held.length === 1 ? { label: tx("Open {ns}", { ns: held[0].name }), section: "namespaces", arg: held[0].name } : undefined });
  }
  return items;
}

async function renderRetention() {
  const global = adm.me.global !== false;
  const [{ namespaces }, settings, jobsRes] = await Promise.all([
    adminApi("GET", "/v1/admin/namespaces"), adminApi("GET", "/v1/admin/settings").catch(() => null), adminApi("GET", "/v1/admin/jobs").catch(() => null)]);
  note({ namespaces, settings, jobs: jobsRes });
  const live = namespaces.filter(isLive);
  const jobs = retentionJobsOf(jobsRes);
  const issues = retentionIssues(namespaces, settings, jobsRes);
  const failing = live.filter((n) => { const e = effectivePolicy(n, settings); return !n.legal_hold && e.policy?.archive && !adm.me.features?.archive; }).length;

  const policiesTab = () => {
    const defaults = settings ? (settings.default_retention ? policyText(settings.default_retention) : tx("None: namespaces without a policy keep everything")) : null;
    const defaultPanel = ui.panel(tx("Server default"), { note: tx("For namespaces without their own policy"), actions: global ? [linkTo(SETTINGS_KEYS, "", tx("Edit in settings"))] : [] },
      h("div", { class: "adm-box" }, settings ? ui.kv([[tx("Policy"), defaults]]) : ui.health("unknown"),
        global ? null : h("p", { class: "muted small", text: tx("Only an administrator of every namespace can change the server default.") })));
    const table = ui.table({
      id: "retention-policies", caption: tx("Retention by namespace"), rows: live,
      search: (n) => n.name,
      filters: [
        { key: "source", label: tx("Policy"), options: [["namespace", tx("This namespace")], ["server", tx("Server default")], ["none", tx("None: keeps everything")]], test: (n, v) => effectivePolicy(n, settings).source === v },
        { key: "hold", label: tx("Legal hold"), options: [["yes", tx("Held")], ["no", tx("Not held")]], test: (n, v) => !!n.legal_hold === (v === "yes") },
        { key: "sched", label: tx("Schedule"), options: [["yes", tx("Scheduled")], ["no", tx("Not scheduled")]], test: (n, v) => (coveredBy(jobs, n).some((j) => j.enabled)) === (v === "yes") },
      ],
      columns: [
        { key: "name", label: tx("Namespace"), sort: (n) => n.name, render: (n) => ui.link("namespaces", n.name, n.name) },
        { key: "policy", label: tx("Policy"), sort: (n) => policyText(effectivePolicy(n, settings).policy), render: (n) => policyCell(n, settings) },
        { key: "hold", label: tx("State"), sort: (n) => (n.legal_hold ? 0 : 1), render: (n) => { const e = effectivePolicy(n, settings); return n.legal_hold ? ui.status("warn", tx("Suspended by legal hold")) : !e.policy ? ui.status("off", tx("Nothing to apply"))
          : e.policy.archive && !adm.me.features?.archive ? ui.status("bad", tx("Fails: no archive directory"), { title: tx("The policy archives first, but this server has no archive directory.") }) : ui.status("ok", tx("Applies")); } },
        { key: "sched", label: tx("Schedule"), sort: false, render: (n) => { const js = coveredBy(jobs, n); return jobsRes ? (js.length ? h("span", { class: "mono", title: js.map((j) => j.id).join(", "), text: js.map((j) => scheduleText(j.schedule) + (j.enabled ? "" : ` (${tx("paused")})`)).join("; ") }) : h("span", { class: "muted", text: tx("Not scheduled") })) : ui.health("unknown"); } },
        { key: "size", label: tx("Size"), num: true, optional: true, hidden: true, sort: (n) => n.usage?.bytes ?? -1, render: (n) => (n.usage ? bytes(n.usage.bytes) : "–") },
        { key: "actions", label: "", sort: false, cls: "actions", render: (n) => [
          h("button", { type: "button", class: "small", onclick: () => policyDrawer(n) }, tx("Edit policy")),
          ui.menu([{ label: tx("Preview and apply…"), run: () => previewDrawer(n, settings) }])] },
      ],
      empty: { title: tx("No namespaces") },
    });
    return [defaultPanel, ui.panel(tx("Policies by namespace"), {}, table)];
  };

  const scheduleTab = () => (jobsRes ? ui.panel(tx("Retention jobs"), { note: tx("Times in UTC"), actions: [linkTo(JOBS_KEYS, "", tx("All jobs"))] }, ui.table({
    id: "retention-jobs", caption: tx("Retention jobs"), rows: jobs, pageSize: 10,
    columns: [
      { key: "id", label: tx("Job"), cls: "mono", optional: true, hidden: true },
      { key: "namespace", label: tx("Namespace"), render: (j) => (j.namespace === "*" ? tx("Every namespace I administer") : h("code", { text: j.namespace })) },
      { key: "schedule", label: tx("Schedule"), sort: false, render: (j) => h("span", { class: "mono", text: scheduleText(j.schedule) }) },
      { key: "enabled", label: tx("State"), render: (j) => (j.running ? ui.status("live", tx("running")) : j.enabled ? ui.status("ok", tx("Enabled")) : ui.status("off", tx("paused"))) },
      { key: "mode", label: tx("Mode"), sort: false, render: (j) => (j.options?.dry_run ? tx("Report only") : tx("Deletes")) },
      { key: "next", label: tx("Next run"), sort: (j) => j.status?.next_due || "", render: (j) => (j.enabled ? ui.time(j.status?.next_due) : "–") },
      { key: "last", label: tx("Last result"), sort: (j) => j.status?.last_finished || "", render: (j) => (j.status?.last_outcome ? h("span", {}, ui.status(j.status.last_outcome === "succeeded" ? "ok" : "bad", outcomeText(j.status.last_outcome)), " ", ui.time(j.status.last_finished)) : h("span", { class: "muted", text: tx("Never run") })) },
    ],
    empty: { title: tx("No retention job"), text: tx("Policies are applied only when a retention job runs or when you apply them from a preview.") },
  })) : ui.empty({ kind: "error", title: tx("Jobs could not be loaded") }));

  const failedRuns = jobs.filter((j) => j.status?.last_outcome === "failed").length;
  return ui.page({
    title: tx("Retention"), scope: global ? "server" : "mine",
    intro: tx("Retention removes whole sealed segments that are too old or too large; nothing under legal hold is removed."),
    more: [
      tx("Retention removes whole sealed segments whose newest record is older than the limit, or the oldest ones over a size. The segment being written is never removed, and nothing under legal hold is."),
      h("p", {}, ui.term(tx("Sealed segments"), tx("Closed and read-only; retention removes whole sealed segments")), " · ", ui.term(tx("Open segment"), tx("Receives new records; never removed by retention"))),
      tx("Rules by severity, service or attribute (a filter) rewrite a segment to drop only the expired records; event references do not change. Holds on records protect what matches them."),
    ],
    actions: [h("button", { type: "button", class: "primary", onclick: () => scheduleDrawer(namespaces) }, icon("plus"), " ", tx("Schedule retention"))],
  },
  ui.attention(capped(issues), { ok: tx("Policies, the archive directory and retention jobs checked.") }),
  ui.tabs({ id: "retention", tabs: [
    { key: "policies", label: tx("Policies"), count: failing || null, tone: "bad", render: policiesTab },
    { key: "schedule", label: tx("Schedule"), count: failedRuns || jobs.length || null, tone: failedRuns ? "bad" : "", render: scheduleTab },
  ] }),
  ui.fold(tx("How data moves through its life"), lifecycleFlow(namespaces, settings)));
}

// ------------------------------------------------------------------ registration

ADMIN.section({
  key: "namespaces", group: "data", label: tx("Namespaces"), icon: "box", hotkey: "n", render: renderNamespaces,
  badge: () => { refreshCache(); return dataCache.namespaces ? badgeOf(namespaceIssues(dataCache.namespaces)) : null; },
});
ADMIN.section({
  key: "storage", group: "data", label: tx("Storage"), icon: "disk", hotkey: "s", render: renderStorage,
  badge: () => { refreshCache(); return badgeOf(storageIssues(dataCache.overview, dataCache.settings)); },
});
ADMIN.section({
  key: "retention", group: "data", label: tx("Retention"), icon: "clock", hotkey: "r", render: renderRetention,
  badge: () => { refreshCache(); return dataCache.namespaces ? badgeOf(retentionIssues(dataCache.namespaces, dataCache.settings, dataCache.jobs)) : null; },
});
})();
