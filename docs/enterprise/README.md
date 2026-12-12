# LatticeLog: infraestructura de almacenamiento y administración

Programa iniciado el 2026-12-08. Objetivo: que un administrador gestione desde una consola y una API la recepción,
el acceso, el almacenamiento, la retención, los backups, la recuperación, el cifrado y la disponibilidad, **sin
perder** la instalación local sencilla (sin S3, sin clúster, sin servicios externos).

Este documento es la fuente de verdad del estado del programa. Una funcionalidad solo figura como **hecha** si está
integrada, cubierta por pruebas que fallan cuando se rompe, y documentada con sus límites.

## 1. Auditoría inicial (2026-12-08, sobre `main` d35616a)

Revisado el código (`tools/llog-scan-rust/src/server`), no solo el README: `ROADMAP.md`, `specs/server-api.md`,
`specs/durability.md`, `docs/operations/{runbook,replication}.md`, `docs/security/threat-model.md`.

| área | estado encontrado | evidencia |
|---|---|---|
| Namespaces | implícitos: existen al llegar el primer lote; sin creación, configuración, estados ni borrado | `server/mod.rs` `Server::open` |
| Tokens | fichero `tokens.json` con SHA-256, recarga en caliente, scopes `ingest/read/admin`, namespaces, productores, tasa | `server/auth.rs` |
| Tokens: expiración, revocación, rotación por API | **no existían** | — |
| Auditoría | JSONL con CRC por línea, cola acotada; registraba rutas y estados, no quién hizo qué | `server/ops.rs` `Audit` |
| Retención | manual por API (`max_age`, `max_mb`, `dry_run`), segmentos sellados completos, journal | `ops.rs`, `store/mod.rs` |
| Compactación, verificación, borrado por privacidad | manuales por API | `ops.rs` |
| Backups | manuales, copia completa verificada; restauración solo a mano con el servidor parado | `store/backup.rs`, runbook |
| Tareas programadas | **ninguna** | — |
| Réplica | asíncrona primario → réplica, failover manual, sin fencing (2026-12-08: epochs, fencing, promoción manual, plano de control replicado, ack `replicated` opcional; 2026-12-11: failover automático con testigo) | `server/replica.rs`, `docs/operations/replication.md` |
| Cifrado en reposo | **no existía** (2026-12-08: backups y archivos cifrados; datos vivos aún no) | threat model, P18 NOT PASSED |
| Almacenamiento escalonado / S3 | **no existe** (2026-12-08: copias remotas de backups y archivos en S3; las consultas aún no leen de S3) | P20 NOT STARTED |
| Consola | lectura (fuentes, búsqueda, resumen, almacenamiento); nada administrativo | `ui/` |

**Pruebas de base:** `cargo test --features server-pilot` en Docker (`llog-interop`, 2 CPU): 102 pasan, 0 fallan,
4 ignoradas.

**Riesgos de incompatibilidad identificados**
- Cambiar el formato de los segmentos (cifrado, particionado por severidad) rompe la lectura de N-1 y los SDK que
  leen tiendas locales: cualquier cambio de formato necesita un `required feature` nuevo en la cabecera (§2.1 de
  `specs/llog-format-v0.md`), lector compatible hacia atrás y migración.
- El fichero de tokens debe seguir funcionando sin cambios.
- Las referencias de eventos (`seq`, ids de segmento) no pueden cambiar al mover datos de sitio.
- La máquina de referencia corrompe memoria con carga en todos los núcleos: los números de rendimiento de este
  equipo son orientativos (ver `ROADMAP.md`, *Platform*).

## 2. Matriz de funcionalidades

Estados: **hecho** (integrado, probado, documentado) · **parcial** (lo que falta está escrito al lado) · **diseño**
(ADR propuesto, sin código) · **no empezado**.

| § | funcionalidad | estado | dónde |
|---|---|---|---|
| 4 | Crear, consultar, editar namespaces (API, CLI, consola) | hecho | `server/admin.rs`, `admin_cli.rs`, `ui/admin.js` |
| 4 | Desactivar / reactivar | hecho | idem; ingesta 403 `namespace_disabled` |
| 4 | Borrado controlado y recuperable (papelera, confirmación, purga, job `purge_trash`) | hecho | idem |
| 4 | Organización empresa/proyecto/entorno | hecho (el nombre `a/b/c` ya lo era; la API lo expone) | — |
| 4 | Servicios, registros y almacenamiento por namespace | parcial: servicios solo de segmentos sellados con índice (limitación previa del catálogo) | `admin.rs` `describe` |
| 4 | Cuotas de almacenamiento e ingestión | hecho (almacenamiento con hasta 5 s de retraso) | `admin::admit`, `over_quota` |
| 4 | Tokens gestionados: emitir, revocar, rotar (con gracia), expirar | hecho | `admin.rs`, `auth.rs` |
| 4 | Permisos `ingest/read/admin`, por namespace y productor | hecho (ya existía; ahora también en tokens gestionados) | `auth.rs` |
| 4 | Sin escalamiento de privilegios en la delegación | hecho, probado | `admin::check_grant` |
| 4 | Auditoría de acciones administrativas (quién, qué, sobre qué) | hecho | `ops::Audit::action` |
| 4 | Solo hashes; secreto mostrado una vez | hecho, probado (fichero, listados y auditoría) | — |
| 5 | Operations Engine: persistencia, intervalos, cron, manual, concurrencia, exclusión, reintentos con backoff, recuperación tras reinicio, historial, métricas, alertas, cancelación | hecho | `server/operations.rs` |
| 5 | Control de CPU / memoria / disco / ancho de banda | parcial: límite de concurrencia (1 por defecto) y fuera del camino de ingesta; **sin** limitación de ancho de banda ni prioridad de SO | — |
| 6 | Políticas persistentes por namespace + valor global por defecto | hecho | `control.rs`, `operations::retention` |
| 6 | Archivado previo a la eliminación | hecho: solo se borran los segmentos archivados y verificados | `backups::archive_segments` |
| 6 | Dry-run, historial de lo eliminado, conservación legal | hecho | `retention`, `MANIFEST.jsonl`, `legal_hold` |
| 6 | Alertas por cuota / espacio libre mínimo | hecho (alertas; nunca se borra por falta de espacio) | `admin::overview` |
| 6 | Retención por severidad / servicio / tipo / atributo (reglas `where` + `max_age`/`keep`), retenciones legales sobre registros | hecho (2026-12-11): un segmento con registros que conservar se reescribe sin los vencidos, con las mismas referencias; historial por regla | `retention.rs`, `tests/admin.rs` `retention_by_record_class_rewrites_segments_and_respects_holds` |
| 7 | Backups completos e incrementales (enlaces duros a segmentos sellados) | hecho | `store/backup.rs` `copy_backup_reusing` |
| 7 | Programación, conservación (`keep`), manifiesto con SHA-256, verificación automática | hecho | job `backup`, `verify_backups` |
| 7 | Restauración por namespace (API y fuera de línea), prueba periódica de restauración | hecho | `namespace/restore`, `latticelog-server restore`, job `restore_test` |
| 7 | Cifrado de backups y de archivos de retención (XChaCha20-Poly1305, STREAM; rotación de claves) | hecho (feature `encryption`) | `crypt.rs` (vectores de manipulación, truncado, rotación), `tests/admin.rs` (backup, verificación, restauración, archivo, rotación, manipulación con manifiesto reescrito) |
| 7 | Destinos remotos / S3: copia de backups y archivos, deduplicación por SHA-256, conservación y barrido con periodo de gracia, verificación remota (tamaños o SHA-256 completo), restauración desde el remoto (API, consola, fuera de línea), recuperación de subidas fallidas | hecho (cliente SigV4 propio sobre `ureq`; probado solo contra SeaweedFS 4.57) | `s3.rs` (vectores AWS), `tests/admin.rs` contra SeaweedFS: objeto sobrescrito, objeto borrado, manifiesto remoto borrado, credenciales erróneas sin filtrar el secreto, `keep` y barrido, archivo, copia cifrada |
| 7 | Subida multiparte, límite de ancho de banda, bloqueo de objetos (WORM), otros proveedores certificados | no empezado | ADR-0016 |
| 8 | Niveles hot/warm/cold en S3: segmentos remotos consultables (stub local con cabecera y pie, lecturas por HTTP Range, caché en disco acotada con SingleFlight), clase de almacenamiento fría, recall, barrido; reescrituras, backups y verificación sobre segmentos remotos | hecho (2026-12-11; probado solo contra SeaweedFS; sin restore de Glacier ni multiparte; lectura remota con caché vacía ~6× más lenta en un escaneo completo, igual que local con bloques en caché: `reports/live-encryption-and-tiers.md`) | `tiers.rs`, `store/tier.rs`, `tests/admin.rs` `segments_move_to_object_storage_stay_queryable_and_survive_interruptions` (caída tras cada fase: subida, stub, intercambio, recall) |
| 9 | Cifrado en reposo de los datos vivos: AEAD por frame (XChaCha20-Poly1305), claves de datos por namespace envueltas (envelope), índices sellados, rotación, re-envoltura, migración | hecho (2026-12-11, feature `encryption`; sobrecoste medido en `reports/live-encryption-and-tiers.md`: +2 % ingesta, +7 % escaneo completo, +0,5 % disco) | `frames.rs`, `datakeys.rs`, `security.rs`, `tests/admin.rs` `live_data_is_encrypted_rotated_migrated_and_restored` |
| 9 | Gestión de claves: fichero de claves, comando (almacenes de secretos del SO), Vault Transit, AWS KMS | hecho; Vault Transit probado de extremo a extremo contra OpenBao 2.7.3 en CI (token limitado, reinicio, rotación y re-envoltura, revocación); AWS KMS solo con pruebas unitarias | `kms.rs`, ADR-0015 |
| 10 | Una réplica: roles y epochs, fencing del primario antiguo, replicación del plano de control, promoción manual, `rejoin`, ack `replicated` opcional | hecho (binario open source; sin dependencias nuevas) | `ha.rs`; `tests/admin.rs`: primario matado durante la escritura con `replicated` (todo lo confirmado está en la réplica), primario antiguo que reaparece (fenced, también tras reiniciar), `rejoin` con `not_replicated`, replicación de vuelta; mutantes: réplica que acepta cualquier epoch, ack que no espera |
| 10 | Failover automático con testigo (`--witness-server`): lease con margen, autodegradación del primario, toma de control por la réplica, fencing, reinicio del testigo | hecho (2026-12-11) | `lease.rs`; `tests/admin.rs`: primario muerto, partición asimétrica (nunca dos escritores), testigo caído (nadie escribe, nadie se promueve) |
| 10 | Varias réplicas y quórum, testigo replicado, pérdida de paquetes | diseño | ADR-0017 |
| 11 | Consola: Infraestructura, Namespaces, Acceso, Retención, Backups, Operaciones, Almacenamiento, HA, Seguridad | hecho con datos reales; las secciones sin backend lo dicen ("not available") | `ui/admin.js` |
| 12 | Rendimiento medido antes/después | parcial: ver §5 | — |

## 3. Decisiones (ADR)

- [ADR-0012](../decisions/ADR-0012.md) Plano de control en un fichero JSON con reemplazo atómico (sin base de datos).
- [ADR-0013](../decisions/ADR-0013.md) Operations Engine dentro del servidor.
- [ADR-0014](../decisions/ADR-0014.md) Backups incrementales por enlaces duros a segmentos sellados.
- [ADR-0015](../decisions/ADR-0015.md) Cifrado en reposo (backups, archivos y datos vivos).
- [ADR-0016](../decisions/ADR-0016.md) S3: copias remotas, niveles de almacenamiento, retención por clase de registro.
- [ADR-0017](../decisions/ADR-0017.md) Alta disponibilidad: epochs, fencing, plano de control, ack `replicated`, failover automático con testigo (propuesto: varias réplicas y quórum).

## 4. Plan por fases

Dependencias: F1 → F2 → F3 → F4; F5 acompaña a cada fase una vez estable su API. Las tareas marcadas ∥ pueden ir en
paralelo (ramas distintas, ficheros distintos).

| fase | contenido | estado | criterio de aceptación |
|---|---|---|---|
| F0 | Auditoría, línea base, contratos (`specs/server-api.md` §5a, `control.json`) | hecha | este documento; 102/102 pruebas de base |
| F1 | ∥ Namespaces y permisos · ∥ Operations Engine | hecha | `tests/admin.rs`: aislamiento, no escalamiento, revocación/rotación/expiración, ciclo de vida, reinicio durante un job |
| F2 | Retención automática, backups programados, verificación, restauración | hecha (salvo destinos remotos) | `tests/admin.rs`: archivado antes de borrar, conservación legal, incremental, backup dañado detectado, restauración |
| F2 | Cifrado de backups y archivos | hecha (2026-12-08, decisión del propietario: alcance y `chacha20poly1305`) | ver fila 7 de la matriz; medición en `reports/encrypted-backups.md` |
| F2 | Cifrado de los datos vivos | diseño (ADR-0015) | nueva versión de `.llog` con AEAD por bloque, lectores N-1 |
| F3 | Copias remotas de backups y archivos en S3 | hecha (2026-12-08, decisión del propietario: alcance, SigV4 propio, SeaweedFS para pruebas) | ver fila 7 de la matriz; `tests/s3/README.md` |
| F3 | ∥ Niveles de almacenamiento en S3 · ∥ catálogo remoto · caché SingleFlight · consultas históricas | diseño (ADR-0016) | prueba de corte en cada fase del ciclo de vida del segmento contra SeaweedFS |
| F4 | Fencing por epoch, promoción manual, replicación del plano de control, ack `replicated` con una réplica | hecha (2026-12-08, decisión del propietario: base segura, `fsync` por defecto, en el servidor open source) | ver fila 10 de la matriz; `docs/operations/replication.md` |
| F4 | Elección automática con lease externo, quórum de N réplicas, pruebas de partición con pérdida de paquetes | diseño (ADR-0017) | — |
| F5 | Consola para F3/F4 | hecha para lo implementado: copias remotas, rol, epoch, replicación y promoción | `ui/admin.js` |
| F6 | Revisión de seguridad, prueba de actualización desde 0.3, revisión de la consola | hecha (2026-12-08) | §7; `tests/upgrade/README.md` |
| F6 | Benchmarks en hardware estable, versión candidata | pendiente (no hay hardware estable) | — |

**Por qué el cifrado de los datos vivos y partes de F3 y F4 siguen sin implementar.** Cada uno cambia garantías de durabilidad o
el formato en disco, y el encargo pide no declarar hecho nada parcial ni introducir regresiones. El propietario eligió
(2026-12-08) cifrar primero backups y archivos con `chacha20poly1305`; el cifrado de los segmentos vivos cambia el
formato público `.llog` y todos sus lectores. De F3 están hechas las copias remotas (cliente SigV4 propio); los niveles
que las consultas leen desde S3 cambian el camino de lectura y siguen en diseño. De F4 está hecha la base segura; el
propietario decidió no añadir elección automática (ni `openraft` ni un almacén de leases externo) por ahora. Los ADR 0015–0017 dejan el diseño listo.

## 5. Rendimiento

El único cambio en el camino de ingesta es `admin::admit` (un `RwLock` de lectura y una búsqueda en un `BTreeMap` por
lote; un *token bucket* solo si el namespace tiene cuota de tasa) y `over_quota` (una lectura atómica). Los jobs
corren en hilos bloqueantes, uno a la vez por defecto. Medición: `reports/enterprise-ingest-overhead.md`.

## 6. Limitaciones conocidas (registro)

- Las cuotas de almacenamiento se comprueban contra un tamaño refrescado cada 5 s.
- Los backups incrementales comparten ficheros (enlaces duros): un fallo del medio que dañe un segmento compartido
  afecta a todos los backups que lo comparten. El job `verify_backups` lo detecta; para protegerse del medio, copiar
  los backups a otro disco o sitio.
- Un backup anterior a 0.4 (sin `BACKUP.json`) no se restaura por la API (no hay manifiesto que comprobar); se
  restaura a mano siguiendo el runbook.
- La cancelación de un job actúa entre namespaces, no a mitad de uno.
- Borrar un namespace no toca backups ni archivos. Con una réplica, el plano de control le lleva el borrado, la
  recuperación y la purga.
- Restaurar con otro nombre conserva el `store_id` original.
- En Windows, borrar un namespace con un lector abierto puede fallar con 409 `namespace_busy` (reintentar).
- La consola muestra los servicios solo de segmentos sellados con índice.
- Cifrado (ADR-0015): perder el fichero de claves hace ilegibles los backups y archivos cifrados; las claves están en
  claro en el fichero y en memoria (sin KMS/HSM ni borrado de memoria); tras una rotación el siguiente backup copia
  todos los segmentos de nuevo; tamaños, número de ficheros y `BACKUP.json` quedan visibles; el directorio de datos no
  se cifra.
- La verificación sin conexión de un backup cifrado (`verify-backup --key-file`) descifra cada segmento, de uno en uno,
  en un directorio nuevo, de nombre aleatorio y solo para su dueño, dentro del directorio temporal del sistema.
- Un backup cifrado puede sustituirse por otro backup auténtico, más antiguo, del mismo namespace sin que se detecte;
  las líneas de `ARCHIVE.jsonl` no están autenticadas (cada fichero archivado sí).
- Dos servidores no deben compartir el mismo prefijo S3 para el mismo namespace: el barrido de uno puede borrar
  objetos que el otro acaba de subir.
- Una verificación remota `deep` descarga cada objeto: puede tardar mucho en backups grandes.
- Cualquier administrador de `*` puede promover una réplica.

## 7. Revisión de seguridad (F6, 2026-12-08)

Alcance: toda la superficie nueva de las fases 1–4 (tokens y scopes, aislamiento entre namespaces, confirmaciones,
jobs, backups cifrados, S3, HA) y la actualización desde 0.3.0-alpha.2. Cada hallazgo tiene una prueba en
`tests/admin.rs` (sección "Findings of the phase 5 security review") o una prueba unitaria; los dos más delicados
(H1, M3) se comprobaron además con mutantes: al deshacer la corrección, la prueba falla.

| id | hallazgo | corrección | prueba |
|---|---|---|---|
| H1 | Una petición sin autenticar con `LatticeLog-Epoch` alto hacía que la réplica adoptara ese epoch y quedara aislada del primario legítimo | el token se comprueba antes que el epoch; con epoch hace falta `replicate` sobre `*`; epoch máximo 2^53 (400 `invalid_epoch`); una promoción que lo superaría se rechaza sin cambiar el rol | `only_an_authenticated_primary_moves_a_replicas_epoch` |
| H2 | Una duración con caracteres no ASCII o enorme (`expires_in`, `grace`, `every`) hacía entrar en pánico al hilo o desbordaba | `duration()` devuelve error para no ASCII y limita a 100 años | `a_malformed_duration_is_refused_without_harming_the_server`, `durations_never_panic_or_overflow` |
| H3 | Un administrador de un namespace podía quitar su cuota o levantar la conservación legal | solo un administrador de `*` puede subir o quitar cuotas y levantar la conservación; los demás solo endurecen (403) | `namespace_administrators_tighten_limits_but_never_lift_them` |
| H4 | Un job seguía ejecutándose con los permisos de un token ya revocado; el historial de jobs borrados era visible para cualquier administrador | el creador se comprueba en cada ejecución, siguiendo las rotaciones (`creator_revoked`); las ejecuciones de jobs borrados solo las ve `*` | `jobs_stop_with_their_creator_and_their_runs_stay_private` |
| H5 | `keep` borraba backups de un namespace en conservación legal | no se poda en conservación legal (`pruning_skipped: legal_hold`), ni en local ni en remoto | `a_backup_under_legal_hold_is_never_pruned` |
| H6 | Dos servidores, o `ha rejoin` / `restore` sin conexión, podían abrir el mismo directorio de datos a la vez | `data/server.lock` con bloqueo exclusivo | `a_data_directory_serves_one_server_at_a_time` |
| M1 | Rutas de `FILES.json` remoto (`..`, `C:`) y nombres de segmento en manifiestos podían salir del directorio de restauración; un objeto remoto podía ser más grande que lo declarado | solo segmentos `[A-Za-z0-9._-]`; descarga limitada al tamaño del manifiesto (502) | `manifest_paths_stay_inside_the_restore_directory`; prueba S3 (`C:evil.dll`, objeto sobredimensionado) |
| M2 | El plano de control de la réplica podía quedar atascado tras un fallo parcial, aplicarse dos veces a la vez, o reabrir un namespace borrado con datos replicados | aplicación de una en una; errores reunidos y 409 `control_partially_applied` sin avanzar la revisión; un namespace borrado no se reabre (410); conservación legal aplicada primero; borrado y purga entre dos envíos se reconcilian; un primario no purga hasta que la réplica aplicó el borrado (409 `replica_behind`), porque un namespace implícito borrado y purgado en un mismo envío quedaba en la réplica (lo encontró la suite completa bajo carga) | `the_replica_control_plane_never_wedges`, `a_recreated_namespace_is_replicated_before_it_is_confirmed` (con mutante) |
| M3 | El ack `replicated` retenía el hueco de ingesta mientras esperaba y confundía un namespace recreado con el anterior | el hueco se suelta antes de esperar; el seguimiento es por `(namespace, store_id)` | `waiting_for_the_replica_does_not_starve_other_producers`, `a_recreated_namespace_is_replicated_before_it_is_confirmed` |
| M4 | Sin la clave, alguien con acceso de escritura a los backups podía cambiar `BACKUP.json` o quitar el cifrado y la restauración lo aceptaba | `BACKUP.json.enc` autentica el manifiesto; un backup en claro en un servidor con clave exige `allow_plaintext`; el namespace del manifiesto debe coincidir con `from` | `an_encrypted_backup_cannot_be_changed_or_downgraded_without_the_key` |
| L1 | La CLI descifraba en un directorio temporal predecible con permisos por defecto | directorio aleatorio 0700 y ficheros 0600 (Unix) | revisión de código |
| L2 | El resumen mostraba el destino remoto y el `key_id` a administradores de un solo namespace | solo para `*` | revisión de la consola como administrador de un namespace (sin prueba automática) |
| L3 | `ha rejoin` no dejaba registro del informe y no contaba namespaces nunca replicados | `REJOIN.json` junto a los datos apartados; sin cursor cuenta todo; los tokens gestionados se borran | prueba del primario matado (`kill`) |

Actualización: `data_tokens_and_a_replica_of_the_previous_release_keep_working` arranca el servidor de
0.3.0-alpha.2 (datos, fichero de tokens, réplica, backup), abre lo mismo con esta versión y vuelve a la anterior
(`tests/upgrade/README.md`; job `upgrade` en CI).

Consola: revisada de extremo a extremo como administrador global y como administrador de un namespace (lo que no le
corresponde no aparece; las acciones destructivas piden confirmación; la restauración ofrece `allow_plaintext` solo
con cifrado).

Fuera de esta revisión: benchmarks (no hay hardware estable), una auditoría externa, y los riesgos residuales que
siguen en §6.
