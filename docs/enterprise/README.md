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
| Réplica | asíncrona primario → réplica, failover manual, sin fencing | `server/replica.rs`, `docs/operations/replication.md` |
| Cifrado en reposo | **no existe** | threat model, P18 NOT PASSED |
| Almacenamiento escalonado / S3 | **no existe** | P20 NOT STARTED |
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
| 6 | Retención por severidad / servicio / tipo / atributo | diseño: requiere separar segmentos por esos valores (ver ADR-0016) | — |
| 7 | Backups completos e incrementales (enlaces duros a segmentos sellados) | hecho | `store/backup.rs` `copy_backup_reusing` |
| 7 | Programación, conservación (`keep`), manifiesto con SHA-256, verificación automática | hecho | job `backup`, `verify_backups` |
| 7 | Restauración por namespace (API y fuera de línea), prueba periódica de restauración | hecho | `namespace/restore`, `latticelog-server restore`, job `restore_test` |
| 7 | Destinos remotos / S3, cifrado de backups | no empezado (depende del proveedor de almacenamiento y del cifrado) | — |
| 8 | Almacenamiento escalonado, S3, catálogo remoto, caché, Range | diseño | ADR-0016 |
| 9 | Cifrado en reposo y gestión de claves | diseño | ADR-0015 |
| 10 | Alta disponibilidad, failover automático, quórum | diseño | ADR-0017 |
| 11 | Consola: Infraestructura, Namespaces, Acceso, Retención, Backups, Operaciones, Almacenamiento, HA, Seguridad | hecho con datos reales; las secciones sin backend lo dicen ("not available") | `ui/admin.js` |
| 12 | Rendimiento medido antes/después | parcial: ver §5 | — |

## 3. Decisiones (ADR)

- [ADR-0012](../decisions/ADR-0012.md) Plano de control en un fichero JSON con reemplazo atómico (sin base de datos).
- [ADR-0013](../decisions/ADR-0013.md) Operations Engine dentro del servidor.
- [ADR-0014](../decisions/ADR-0014.md) Backups incrementales por enlaces duros a segmentos sellados.
- [ADR-0015](../decisions/ADR-0015.md) (propuesto) Cifrado en reposo.
- [ADR-0016](../decisions/ADR-0016.md) (propuesto) Almacenamiento escalonado y S3.
- [ADR-0017](../decisions/ADR-0017.md) (propuesto) Alta disponibilidad.

## 4. Plan por fases

Dependencias: F1 → F2 → F3 → F4; F5 acompaña a cada fase una vez estable su API. Las tareas marcadas ∥ pueden ir en
paralelo (ramas distintas, ficheros distintos).

| fase | contenido | estado | criterio de aceptación |
|---|---|---|---|
| F0 | Auditoría, línea base, contratos (`specs/server-api.md` §5a, `control.json`) | hecha | este documento; 102/102 pruebas de base |
| F1 | ∥ Namespaces y permisos · ∥ Operations Engine | hecha | `tests/admin.rs`: aislamiento, no escalamiento, revocación/rotación/expiración, ciclo de vida, reinicio durante un job |
| F2 | Retención automática, backups programados, verificación, restauración | hecha (salvo destinos remotos) | `tests/admin.rs`: archivado antes de borrar, conservación legal, incremental, backup dañado detectado, restauración |
| F2 | Cifrado en reposo | diseño (ADR-0015) | ver ADR: vectores de prueba, rotación sin reescritura, migración N-1 |
| F3 | ∥ Proveedor S3 (abstracción `ObjectStore`) · ∥ catálogo remoto · caché SingleFlight · consultas históricas | diseño (ADR-0016) | prueba de corte en cada fase del ciclo de vida del segmento contra MinIO |
| F4 | Fencing por epoch, réplica síncrona/quórum, árbitro para 2 nodos, failover | diseño (ADR-0017) | pruebas de partición y de líder antiguo que reaparece, en contenedores |
| F5 | Consola para F3/F4 | pendiente de F3/F4 | — |
| F6 | Integración, benchmarks en hardware estable, revisión de seguridad, versión candidata | pendiente | — |

**Por qué F2-cifrado, F3 y F4 no se implementaron en esta iteración.** Cada uno cambia garantías de durabilidad o el
formato en disco, y el encargo pide no declarar hecho nada parcial ni introducir regresiones. Necesitan además
decisiones del propietario: dependencias criptográficas nuevas (RustCrypto `aes-gcm`/`chacha20poly1305`), un cliente
S3 (o una implementación propia de SigV4 sobre `ureq`), y si el consenso usa una biblioteca (`openraft`) o un árbitro
externo. Los ADR 0015–0017 dejan el diseño listo para empezar.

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
- Borrar un namespace no toca backups, archivos ni réplicas; la réplica debe recibir la misma operación.
- Restaurar con otro nombre conserva el `store_id` original.
- En Windows, borrar un namespace con un lector abierto puede fallar con 409 `namespace_busy` (reintentar).
- La consola muestra los servicios solo de segmentos sellados con índice.
