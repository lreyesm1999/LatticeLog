# Motores, formatos y técnicas: investigación verificada para LatticeLog

Fecha de consulta: 2026-11-30. Contexto de aplicabilidad: `.llog` v0.3 (`specs/llog-format-v0.md`), un solo nodo, Rust,
MIT, dependencias mínimas, `unsafe` desaconsejado, reconstrucción exacta obligatoria, ningún modelo de IA en el motor.

**Convenciones.** Todo lo que no lleva marca procede de una fuente abierta en esta sesión (URL al final de cada ficha).
`UNVERIFIED` = no se pudo comprobar en una fuente abierta. `CÁLCULO` = aritmética propia sobre una fórmula citada, no una
medición. `VENDOR` = cifra producida por el fabricante o por el autor de la propia técnica. Las licencias se leyeron con la
API de GitHub (`license.spdx_id`), crates.io o el fichero del repositorio. Nada de aquí se ha reproducido en LatticeLog.
Veredictos: **ADOPT** (hacerlo), **EXPERIMENT** (medir antes), **DEFER** (más tarde), **REJECT** (no).

## 0. Hallazgos en el propio repositorio que condicionan todo lo demás

Leídos en el árbol actual (rama `next-generation/foundation`, `29794ef`), no son medidas nuevas:

1. **El Bloom de segmento se escribe pero ningún lector nativo lo consulta.** `tools/llog-scan-rust/src/index.rs:123-131`
   valida sus parámetros y descarta los bytes (`bytes.take(...)`); la única otra aparición en `src/` es el escritor
   (`server/store/encoding.rs:152,184`). `Expr::may_match` (`server/query.rs:506-547`) poda por tiempo, secuencia, nivel,
   evento y servicio; `trace_id`, `operation_id` y `correlation_id` caen en `_ => true`. Es decir, hoy una búsqueda por
   traza descodifica todos los bloques que no elimine otro predicado. Contradice `specs/query-language.md:25`,
   `docs/quality/nonfunctional-requirements.md:13` ("met") y los borradores de lanzamiento de entonces. Las cifras de la
   [medición histórica de consultas](https://github.com/lreyesm1999/LatticeLog/blob/6aaaab0/research/results/queries-20261118-080231.csv)
   (segmentos podados por Bloom) son del motor .NET retirado.
2. **Aun con Bloom de segmento, la granularidad era el problema**: en ese CSV, consulta `trace` en `http-api`: 2 aciertos,
   1/3 segmentos, 12 bloques descodificados, 23,6 ms; `inventory`: 5 aciertos, 14 bloques, 50,2 ms frente a 89,5 ms de
   escaneo completo; `queue`: 25 bloques y 29,3 ms, **más lento** que el escaneo completo (28,4 ms). (100 000 eventos, caché
   caliente, un hilo, motor .NET.)
3. **`sync_data` no es más barato que `sync_all` en Windows** con la std de Rust (§1.2). El servidor usa `sync_all` en la ruta
   de ingesta (`server/store/mod.rs:821`), también en Linux, donde sí habría diferencia.
4. El *group commit* propio no mejora de forma uniforme (`research/results/durable-ingest-group-commit.csv`): en Windows
   `paced-mcp-no-linger` el p95 de visibilidad varía entre 52 ms y 3576 ms **con el mismo binario `before`**; en WSL2
   `paced-mcp` pasa de 123-127 ms (`before`) a 774 y 2134 ms (`group`). La varianza entre repeticiones supera al efecto.

## 1. Respuestas a las tres preguntas concretas

### 1.1 Codificadores zstd en Rust puro a día de hoy

| crate (versión, fecha) | codificador | `unsafe` en `src`¹ | licencia | estado real |
|---|---|---|---|---|
| `ruzstd` 0.9.1 (2026-10-11) | sólo `Uncompressed` y `Fastest` (≈nivel 1); `Default`/`Better`/`Best` están en el enum como `UNIMPLEMENTED`; sin diccionarios al comprimir | 39 líneas / 11 270 LOC | MIT | El más usado (24,2 M descargas/90 d, sobre todo por el descodificador). El README admite que no llega ni en velocidad ni en ratio |
| `structured-zstd` 0.4.4 (2026-11-24) | niveles -131072..22, diccionarios COVER/FastCOVER, streaming, *seekable* opcional | **1439 líneas / 115 195 LOC** | Apache-2.0 | Fork de ruzstd; 16 estrellas, en la práctica un autor; *dashboard* público contra C zstd (sus valores no se pudieron leer: `UNVERIFIED`); MSRV 1.92 |
| `zstd-rs` (Avarok) 0.1.0 (2026-09-28) | niveles -7..22, diccionarios ZDICT y *raw* | **0; `#![forbid(unsafe_code)]`** / 5781 LOC | MIT OR Apache-2.0 | Repo de 2 meses, 0 estrellas. API de una sola llamada (entrada y salida completas), que es justo lo que necesita un bloque `.llog` |
| `oxiarc-zstd` 0.4.2 (2026-09-12) | "niveles" 1-22; sólo diccionarios *raw*; rechaza los entrenados | 0 / 15 182 LOC (sin `forbid` en `lib.rs`) | Apache-2.0 | No documenta la correspondencia de niveles con C |
| `libzstd-rs-sys` 0.0.1-prerelease.2 (2026-06-01) | traducción c2rust completa | 1134 líneas / 75 761 LOC | BSD-3-Clause en crates.io (GitHub: `NOASSERTION`) | El README dice que el descodificador está limpio y el **codificador es "raw c2rust", lleno de `unsafe`** |
| `zstd` 0.13.6 / `zstd-safe` (referencia) | libzstd C por FFI | n/a | BSD-3-Clause | No es Rust puro: exige compilador de C (la toolchain GNU local lo tiene, pero complica MSI/cross) |

¹ Recuento propio de líneas con `unsafe {`, `unsafe fn` o `unsafe impl` fuera de `tests/` sobre la rama principal; orden de
magnitud, no auditoría.

Cifras de Avarok/zstd-rs, `VENDOR`, Apple M-series arm64, corpus propio, formato *ratio / µs comp / µs desc* por *frame*:
`ws-json` nivel 3: 0,196 / 23,5 / 7,59 frente a C 1.5.7 0,196 / 15,8 / 4,91; `ruzstd` Fastest 0,249 / 68,0 / 22,87;
`chat` (mensajes cortos) sin diccionario 0,851, con diccionario de 32 KB 0,357. Declara 45-70 % de la velocidad de C en
entradas grandes. `ruzstd` Fastest **expande** `chat` (1,036). Cifras de zstd upstream (`VENDOR`, i7-9700K, Silesia,
lzbench): zstd -1 ratio 2,896 a 510/1550 MB/s; zlib -1 2,743 a 105/390; lz4 2,101 a 675/3850.

**Conclusión.** Existe por primera vez un codificador sin `unsafe` y con niveles reales (Avarok), pero con dos meses de vida y
cero adopción: no debe entrar en la ruta de escritura de datos no regenerables. Vía sensata: `ADOPT` descodificador ruzstd
(aceptar segmentos zstd) sólo si se decide el formato; `EXPERIMENT` codificador detrás de una *feature*, con verificación por
redescompresión y CRC antes de *commit* (LatticeLog ya lo hace en compactación, spec §10). **Antes de eso hay que justificar
zstd**: en el *baseline* propio `jsonl+zstd-3` ocupa *más* que gzip-optimal en `http-api` (5 682 667 vs 5 502 628 B) e
`inventory` (4 997 270 vs 4 958 762 B); lo que gana zstd-3 es tiempo de descompresión (24,6 vs 38,7 ms) y de compresión
(58 vs 208 ms). zstd-19 reduce un 22 % pero cuesta 12,6 s por 100 000 registros. Nótese además que `llog-structural+deflate`
tarda ~218 ms en descodificar frente a ~39 ms de un `gunzip` de todo el JSONL (motor .NET): **el cuello era el parseo por filas
y la materialización, no DEFLATE**. Repetir esa medida en Rust es previo a cambiar de códec.

Fuentes: https://github.com/KillingSpark/zstd-rs (Readme, Changelog, `ruzstd/src/encoding/mod.rs`);
https://github.com/structured-world/structured-zstd (README, BENCHMARKS.md); https://github.com/Avarok-Cybersecurity/zstd-rs
(README, `lib.rs`); https://github.com/cool-japan/oxiarc (`oxiarc-zstd/README.md`);
https://github.com/trifectatechfoundation/libzstd-rs-sys; API https://crates.io/api/v1/crates/…;
https://github.com/facebook/zstd (README).

### 1.2 `FlushFileBuffers` frente a `fsync`/`fdatasync`: concurrencia y preasignación

**Windows**
- `File::sync_data` y `File::sync_all` de Rust llaman **ambas** a `FlushFileBuffers` (`datasync` invoca `fsync`). No hay
  *fdatasync* en la std en Windows.
- `FlushFileBuffers` escribe todo lo pendiente *del fichero*, también lo escrito por otros *handles* o procesos (Raymond Chen),
  y Microsoft advierte de que es ineficiente tras cada escritura; recomienda `FILE_FLAG_NO_BUFFERING|FILE_FLAG_WRITE_THROUGH`
  para muchas escrituras con durabilidad.
- Equivale a `NtFlushBuffersFileEx` con *flags* 0 (datos + metadatos + sincronizar la caché del disco). El *flag*
  `FLUSH_FLAGS_FILE_DATA_SYNC_ONLY` (sólo NTFS según la documentación) es el *fdatasync* real: escribe sólo los metadatos
  necesarios y sí sincroniza el disco. `FILE_DATA_ONLY` y `NO_SYNC` **no** vacían la caché del disco: no sirven para
  durabilidad. PostgreSQL ≥16 lo ofrece como `wal_sync_method=fdatasync` (no por defecto); MariaDB lo usa con repliegue a
  `FlushFileBuffers` si falla. Requiere FFI (`unsafe`). Ganancia numérica: `UNVERIFIED` (no se encontró medida publicada).
- **Cualquier escritura que extiende el fichero es síncrona** aunque se pida E/S solapada (KB 156932). Para un log *append* eso
  significa que IOCP/overlapped no aporta nada sin extender antes el EOF.
- Preasignar: `SetEndOfFile` deja el contenido "no definido" según la API; NTFS mantiene *valid data length* y
  `SetFileValidData` evita el relleno con ceros, pero exige `SE_MANAGE_VOLUME_NAME` y puede exponer datos de otros usuarios:
  **REJECT**. `FILE_ALLOCATION_INFO` reserva espacio sin mover el EOF.
- ¿`FlushFileBuffers` bloquea a los `WriteFile` concurrentes del mismo fichero? Ningún documento de Microsoft abierto lo
  especifica: `UNVERIFIED`. Lo único encontrado es un hilo de 2004 de desarrolladores de filtros con un *flush* esperando en
  exclusiva un recurso compartido con el *mapped page writer* (W2k/2003); anecdótico. **Hay que medirlo.**

**Linux** (leído en `torvalds/linux` master)
- `ext4_buffered_write_iter` toma `inode_lock`; `ext4_sync_file` **no** lo toma: llama a `file_write_and_wait_range` y luego
  espera el commit de jbd2 o emite `blkdev_issue_flush`. XFS igual: escribe y espera, fuerza el log hasta el LSN del inodo y, si
  no había nada que forzar, vacía la caché del disco. Un `fsync` en curso no excluye al escritor por el *lock* del inodo.
- Aun así hay acoplamiento: si el dispositivo exige *stable writes* (p. ej. checksums), `folio_wait_stable` hace esperar a quien
  reescribe un *folio* en *writeback*; el *append* sobre la última página parcial es exactamente ese caso. Y en ext4 el commit de
  jbd2 es global al sistema de ficheros (un solo journal), así que otro `fsync` ajeno puede alargar el nuestro (inferencia).
- `fdatasync` omite mtime/atime, pero **debe** persistir un cambio de `st_size` (man): en un log *append* cada `fdatasync`
  implica metadatos. `fsync` de un fichero nuevo no persiste su entrada de directorio (LatticeLog ya sincroniza el directorio).
- Errores: desde 4.13 el EIO de *writeback* se notifica a todos los *fd* que pudieran haber escrito. Tras un `fsync` fallido no
  se debe reintentar como si los datos siguieran sucios (política a verificar en nuestro código; `UNVERIFIED` aquí).

**Preasignación.** Con `fallocate` los *extents* quedan *unwritten*; la primera escritura + `fdatasync` ha de convertirlos y
confirmar el journal (Theodore Ts'o). Medida de usuario (no vendor): NVMe, kernel 5.3.18, fio io_uring 4 KiB *direct*,
`-fdatasync=1`, 2 GiB: `fallocate` 188k IOPS / 732 MiB/s; fichero ya escrito 420k IOPS / 1640 MiB/s. RocksDB lo dice igual:
`fallocate` no evita la E/S de metadatos; **reciclar** ficheros WAL sí. PostgreSQL rellena con ceros (`wal_init_zero`) y recicla
(`wal_recycle`), y avisa de que en *copy-on-write* puede no compensar. SQLite sólo ofrece crecer por trozos
(`SQLITE_FCNTL_CHUNK_SIZE`) contra la fragmentación.

**Aplicación.** `.llog` *no* es un WAL reciclable: el segmento activo es el fichero final. Preasignar con EOF visible rompería a
los lectores v0.3 (§3: una cabecera de ceros es corrupción a resincronizar, no fin de datos). Opciones compatibles:
`FALLOC_FL_KEEP_SIZE` / `FILE_ALLOCATION_INFO` (menos fragmentación, pero **no** elimina el commit de metadatos).
- **ADOPT**: en Linux, `sync_data` en la ruta de ingesta; un solo hilo de fsync por segmento activo y *group commit* por
  "epoch" (patrón líder/seguidores), sin retardo artificial.
- **EXPERIMENT**: (a) `NtFlushBuffersFileEx(DATA_SYNC_ONLY)` en NTFS en un módulo FFI mínimo; (b) medir p50/p99 de `write_all`
  mientras otro hilo hace *flush* del mismo fichero, NTFS y ext4, NVMe y HDD; (c) alinear los bloques al final de página para no
  reescribir la página en *writeback*.
- **DEFER**: WAL reciclado separado; duplica la escritura y sólo compensa con muchos commits pequeños.

Fuentes: https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-flushfilebuffers ;
https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/nf-ntifs-ntflushbuffersfileex ;
https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-setfilevaliddata (y `nf-fileapi-setendoffile`,
`ns-winbase-file_allocation_info`, `fileio/file-caching`);
https://learn.microsoft.com/en-us/previous-versions/troubleshoot/windows/win32/asynchronous-disk-io-synchronous ;
https://devblogs.microsoft.com/oldnewthing/20170524-00/?p=96215 ;
https://raw.githubusercontent.com/rust-lang/rust/master/library/std/src/sys/fs/windows.rs ;
https://raw.githubusercontent.com/postgres/postgres/master/src/port/win32fdatasync.c ;
https://www.postgresql.org/docs/release/16.0/ ; https://www.postgresql.org/docs/current/runtime-config-wal.html ;
https://raw.githubusercontent.com/MariaDB/server/main/storage/innobase/os/os0file.cc ;
https://community.osr.com/t/deadlock-during-flushfilebuffers-2nd/17833 ; https://man7.org/linux/man-pages/man2/fsync.2.html ;
https://man7.org/linux/man-pages/man2/fallocate.2.html ; `fs/ext4/fsync.c`, `fs/ext4/file.c`, `fs/xfs/xfs_file.c`,
`mm/page-writeback.c` en https://github.com/torvalds/linux ; https://lists.openwall.net/linux-ext4/2022/06/17/13 y `/18` ;
https://github.com/facebook/rocksdb/wiki/WAL-Performance .

### 1.3 Coste en bits por clave al 1 % de FPR

| filtro | fórmula / fuente | bits/clave a 1 % | observación |
|---|---|---:|---|
| cota teórica | log2(1/ε) | 6,64 (`CÁLCULO`) | |
| Bloom clásico (el de LatticeLog) | 1,44·log2(1/ε) (paper fuse) | 9,57 (`CÁLCULO`) | RocksDB publica 9,9 a 1 %; 15,5 a 0,1 %; 4,9 a 10 % |
| Bloom partido Parquet (SBBF, 1 línea de caché) | tabla de la spec | **10,5** | 16,9 a 0,1 %; 6,0 a 10 %; 41 a 0,001 % |
| cuckoo | (log2(1/ε)+3)/0,955 | 10,1 (`CÁLCULO`) | peor que Bloom en este rango |
| xor | 1,23·log2(1/ε) | 8,17 (`CÁLCULO`, sólo si la huella fuera fraccionaria) | xor8 real: 9,84 bits a 0,39 % |
| binary fuse 3-wise | 1,125·log2(1/ε) | 7,47 (`CÁLCULO`, ídem) | fuse8 real: 9,0 bits a 0,39 %, **≥1 M claves** |
| binary fuse 4-wise | 1,075·log2(1/ε) | 7,14 (`CÁLCULO`, ídem) | real: 8,6 bits a 0,39 %, ≥1 M claves |
| ribbon (128 bits, RocksDB) | wiki | **≈7** | construcción ~3-4x CPU; ~231 bits/clave temporales |
| token bloom VictoriaLogs | código: 16 bits/token, 6 hashes | 16 fijos → FPR ≈0,09 % (`CÁLCULO`: (1-e^(-6/16))^6) | por token único de cada columna y bloque |

**Los filtros "compactos" no compensan por bloque.** El paper de binary fuse avisa de que con menos de 20 000 claves el xor puede
ser incluso menor. Con su fórmula de tamaño 3-wise, 0,875+0,25·max(1, ln 10⁶/ln n) bytes/clave (huella de 8 bits), para n=4096
salen **10,3 bits/clave** (0,39 %) y para n=100, 13 bits (`CÁLCULO`): no mejora de verdad a un Bloom de 9,6 bits al 1 % (o
11,5 bits al 0,39 %). Ribbon sí gana ~30 % a cualquier tamaño, pero resuelve un sistema lineal y es un formato nuevo que todo
lector externo debe implementar.

**Coste total.** Un Bloom por bloque cuesta lo mismo *por par (clave, bloque)*: si una traza toca b̄ bloques, el total es b̄ veces
el del Bloom de segmento. El índice completo de `http-api` son 119 837 B por 100 000 registros (≈9,6 bits/registro, Bloom
incluido), un 2,6 % del fichero estructural+deflate; con b̄≈2 el peor caso razonable es añadir otro tanto. Con 340 bloques por
segmento, 1 % de FPR deja 3,4 bloques falsos por consulta; 0,1 % (14,4 bits) deja 0,34 (`CÁLCULO`).
**ADOPT**: primero consultar el Bloom existente; después, extensión de pie (tag nuevo, los lectores 0.3 la ignoran) con Bloom
clásico por bloque para t:/o:/c:, misma función hash, FPR objetivo 0,1-1 % a fijar midiendo.

Fuentes: https://arxiv.org/abs/2201.01174 (PDF, tabla 1 y §5); https://arxiv.org/abs/1912.08258;
https://arxiv.org/abs/2103.02515; https://github.com/facebook/rocksdb/wiki/RocksDB-Bloom-Filter;
https://rocksdb.org/blog/2021/12/29/ribbon-filter.html;
https://github.com/apache/parquet-format/blob/master/BloomFilter.md;
https://github.com/VictoriaMetrics/VictoriaLogs/blob/master/lib/logstorage/bloomfilter.go;
https://github.com/FastFilter/fastfilter_cpp (README).

## 2. Motores y sistemas de logs

### 2.1 ClickHouse (MergeTree, índice disperso, *skip indexes*, *granules*, *text index*)
- **Problema**: escanear miles de millones de filas leyendo sólo lo que puede casar.
- **Algoritmo**: partes inmutables ordenadas por clave; una marca por *granule* de 8192 filas; búsqueda binaria en la primera
  columna y *generic exclusion* en el resto. *Skip indexes* por grupos de granules: minmax, set(n), bloom_filter (0,025 por
  defecto), tokenbf/ngrambf (**obsoletos** en favor de `text`). *Text index* (GA desde 26.2): diccionario ordenado de tokens en
  bloques de 8192 con índice disperso y *postings* Roaring a nivel de fila, por parte; se **fusiona**, no se recalcula, al compactar.
- **Ventajas**: índice primario diminuto (96,9 KiB para 8,87 M filas); índices acoplados a la vida de la parte; *text index*
  exacto que puede responder sin leer la columna.
- **Limitaciones**: la clave de orden decide casi todo: filtrar por la 2.ª columna seleccionó 1076 de 1083 marcas (8,81 M filas).
  Un minmax en columna de alta cardinalidad no ayudó. La documentación advierte que un *skip index* sin correlación con el orden
  sólo añade coste.
- **Coste computacional**: O(log marcas) o lineal en marcas; *text index*: tokenización en ingesta y "decenas a cientos de MB por
  parte" frente a "pocos KB-MB" de un Bloom.
- **Aplicabilidad**: **ADOPT** la lección, no el código. El directorio de bloques ya es un índice disperso por tiempo/secuencia
  (4096 registros, medio granule) y §7.4 de la spec equivale a `set`. Falta: (a) *minmax/set* por bloque para **atributos
  esquematizados**, **EXPERIMENT**; (b) reordenar en compactación por (servicio, tiempo), **EXPERIMENT**: la secuencia viaja en el
  registro, pero choca con `first_seq/last_seq` monótonos, cursores y deltas. *Text index*: **DEFER** (§2.4).
- **Riesgos**: índices que nadie consulta (ya ocurrió: §0.1); reordenar rompe hipótesis de lectores externos.
- **Licencia**: Apache-2.0.
- **Evidencia**: `VENDOR`, ClickHouse 22.2.1, M1 Pro 16 GB, 8,87 M filas: 0,022 s → 0,005 s por clave primaria; ordenar columnas
  de baja a alta cardinalidad llevó `UserID.bin` de 11,24 MiB a 877 KiB. `VENDOR`, blog 2026, m6i.8xlarge, 50 000 M de filas OTel:
  1,92 TiB de columnas e índice de texto sobre `Body` de 515,78 GiB (≈26 % adicional, `CÁLCULO`). No mide contra Bloom.
- **Fuentes**: https://clickhouse.com/docs/optimize/sparse-primary-indexes ; https://clickhouse.com/docs/optimize/skipping-indexes ;
  https://clickhouse.com/docs/engines/table-engines/mergetree-family/textindexes ;
  https://clickhouse.com/blog/clickhouse-full-text-search ; https://clickhouse.com/blog/elasticsearch-log-analytics-clickhouse

### 2.2 DuckDB (vectorizado, *zonemaps*, *morsels*, compresión ligera)
- **Problema**: OLAP embebido, un proceso, sin servidor: lo más parecido a LatticeLog en despliegue.
- **Algoritmo**: *row groups* de 122 880 filas; *zonemaps* min-max automáticos; vectores de 2048 valores; paralelismo por *morsels*
  (Leis et al.); cada segmento de columna elige entre constante, RLE, bit-packing, FOR, diccionario, FSST, Chimp.
- **Ventajas**: ejecución interpretada (sin JIT) con coste por fila amortizado; paralelismo elástico sin plan fijo.
- **Limitaciones**: los *zonemaps* no sirven para UUID desordenados (lo dice su documentación): nuestras trazas. El paralelismo
  empieza en *row group*.
- **Coste computacional**: O(1) por grupo para podar; análisis previo de cada compresión candidata al escribir.
- **Aplicabilidad**: *morsels*, **ADOPT** en forma mínima: cola compartida de bloques y `std::thread::scope`, sin rayon; el bloque
  de 4096 registros es un *morsel* natural y la spec permite descodificarlo aislado. Conservar orden, cursor, `LIMIT` y
  presupuesto de memoria. Motor embebido: **REJECT** (C++, formato propio).
- **Riesgos**: más hilos empeoran el p99 de ingesta; la máquina de referencia corrompe memoria con todos los núcleos cargados.
- **Licencia**: MIT.
- **Evidencia**: `VENDOR`, *lineitem* 0,85 → 0,17 GB y Taxi 15,3 → 4,8 GB entre v0.2.8 y finales de 2022 (Parquet-zstd: 0,15 y 2,6).
  Su tabla de ratio por tamaño de bloque: gzip 1,70 (1 kB), 2,28 (16 kB), 2,62 (256 kB), 2,67 (1 MB); recomienda ≥256 kB por bloque.
  *Morsels* (académico): aceleración media >30 con 32 núcleos en TPC-H y SSB.
- **Fuentes**: https://duckdb.org/2022/10/28/lightweight-compression ; https://duckdb.org/docs/2.0/guides/performance/indexing.html ;
  https://duckdb.org/docs/2.0/internals/vector.html ; https://duckdb.org/docs/2.0/guides/performance/how_to_tune_workloads.html ;
  https://duckdb.org/why_duckdb ; https://db.in.tum.de/~leis/papers/morsels.pdf

### 2.3 VictoriaLogs (bloques por *stream*, columnas, Bloom por token)
- **Problema**: logs de cualquier forma, alta cardinalidad, un binario. Es el comparable directo.
- **Algoritmo** (leído en el código): bloque ≤2 MiB sin comprimir; cada campo es una columna; columnas constantes (≤256 B) en la
  cabecera; tipo detectado por bloque: diccionario (≤8 valores y ≤256 B), uint8..64, int64, float64, IPv4, timestamp ISO8601; si no,
  cadena. Por columna y bloque, **Bloom de tokens únicos: 16 bits/token, 6 hashes**. Particiones por día; *streams* contiguos;
  índice disperso de tiempo.
- **Ventajas**: busca palabras en cualquier campo sin configuración; lee sólo las columnas necesarias; todo se descarta por bloque.
- **Limitaciones**: el filtro es por *palabra*, no por subcadena arbitraria; ≤2000 campos por entrada, nombre ≤128 B (si no, **se
  ignora la entrada**), línea ≤2 MiB; normaliza a JSON plano. LatticeLog no puede aceptar esa pérdida (tipos, claves duplicadas, orden).
- **Coste computacional**: tokenizar cada valor (omite repetidos consecutivos), 7 xxhash y 2 bytes por token único.
- **Aplicabilidad**: **EXPERIMENT prioritario**: Bloom de tokens **por bloque** sobre cuerpo y valores de texto, construido en
  compactación (no en ingesta), como extensión de pie. El diccionario de bloque de Lattice-S ya lista parte de las cadenas
  repetidas. Medir tokens únicos/bloque en loghub-2.0, tamaño a 9,6 y 16 bits y % de bloques podados. Codificación por columnas con
  tipo detectado: §3.2 y §6.1.
- **Riesgos**: con 4096 registros por bloque hay muchos tokens únicos (UUID, números): el filtro puede pasar del 5 % del fichero
  (hipótesis, a medir); no ayuda con términos frecuentes ni con `contains` de subcadena, salvo tokens interiores completos.
- **Licencia**: Apache-2.0.
- **Evidencia**: `VENDOR` sin condiciones: hasta 30x menos RAM y 15x menos disco que Elasticsearch, "hasta 1000x" frente a Loki. No
  reproducible tal como se publica. FPR teórica del Bloom ≈0,09 % (`CÁLCULO`).
- **Fuentes**: https://docs.victoriametrics.com/victorialogs/faq/ ;
  https://github.com/VictoriaMetrics/VictoriaLogs/tree/master/lib/logstorage (`bloomfilter.go`, `consts.go`, `values_encoder.go`,
  `tokenizer.go`) ; `docs/victorialogs/keyConcepts.md` del mismo repositorio

### 2.4 Tantivy
- **Problema**: búsqueda de texto completo tipo Lucene como biblioteca Rust.
- **Algoritmo**: segmentos inmutables con diccionario de términos, *postings* comprimidos, *fast fields* columnares y *doc store*;
  BM25; *merge* en segundo plano.
- **Ventajas**: Rust, maduro, Windows soportado, arranque <10 ms (`VENDOR`).
- **Limitaciones**: esquema estricto previo; 42 dependencias directas no opcionales; persistencia propia (otro *commit*, otro *merge*,
  otro modelo de fallo).
- **Coste computacional**: tokenizar, ordenar términos y *merges* (amplificación de escritura); su *doc store* duplicaría los datos.
- **Aplicabilidad**: **REJECT** como dependencia del núcleo (dependencias mínimas; segunda fuente de verdad). **DEFER** como idea: un
  índice término→bloques (no término→fila) por segmento sellado, regenerable y descartable.
- **Riesgos**: índice desincronizado con segmentos tras borrado o retención; `unsafe` transitivo.
- **Licencia**: MIT.
- **Evidencia**: indexa la Wikipedia inglesa en <3 min "en mi escritorio" (`VENDOR`). Coste de referencia de un índice invertido en
  logs: ≈26 % sobre las columnas (§2.1); Elasticsearch ocupa el 57 % y Splunk el 35 % del log bruto (§2.7).
- **Fuentes**: https://github.com/quickwit-oss/tantivy (README, ARCHITECTURE.md, Cargo.toml) ; API de dependencias de crates.io

### 2.5 Quickwit
- **Problema**: búsqueda de logs sobre almacenamiento de objetos con cómputo desacoplado.
- **Algoritmo**: *splits* (índices Tantivy) podados por min/max de tiempo; `hotcache` junto al *split* para abrirlo en <60 ms;
  *metastore* (PostgreSQL o fichero); *merge* por número de documentos; *checkpoints* por fuente publicados atómicamente con el
  *split* (exactamente una vez).
- **Ventajas**: abrir un segmento con muy poca E/S; idempotencia por *checkpoint*.
- **Limitaciones**: distribuido; su propio sitio anuncia la integración en Datadog (continuidad del proyecto: a vigilar).
- **Coste computacional**: 6,6 MB/s por vCPU de media en indexación (hasta 11 en un *topic*), `VENDOR`.
- **Aplicabilidad**: el producto, **REJECT**. Idea: **EXPERIMENT** una caché de pies en un único fichero regenerable (evita abrir y
  parsear N pies al arrancar; medir primero el arranque con 1000 segmentos). *Checkpoint* atómico: LatticeLog ya deduplica por
  secuencia de lote.
- **Riesgos**: otra caché que invalidar; debe poder borrarse sin pérdida.
- **Licencia**: Apache-2.0.
- **Evidencia**: `VENDOR`, Binance: 100 PB → 20 PB en S3, 1,6 PB/día, 2800 vCPU de indexación, cómputo 5x menor que con
  Elasticsearch; el blog reconoce haber corregido cifras iniciales erróneas.
- **Fuentes**: https://github.com/quickwit-oss/quickwit/blob/main/docs/overview/architecture.md ; `concepts/indexing.md` ;
  https://quickwit.io/blog/quickwit-binance-story

### 2.6 Grafana Loki (chunks, TSDB, *structured metadata*, desenlace de los Bloom)
- **Problema**: logs baratos indexando sólo etiquetas.
- **Algoritmo**: *chunk* por conjunto de etiquetas con objetivo de 1,5 MB **comprimidos**; bloques con checksum y min/max de tiempo;
  índice TSDB de etiquetas; *structured metadata* (chunk V4) para alta cardinalidad sin indexar. Blooms en componentes aparte.
- **Ventajas**: ingesta barata, índice pequeño.
- **Limitaciones**: cada etiqueta de alta cardinalidad crea *streams* y *chunks* pequeños.
- **Coste computacional**: ≈4 MB/s por núcleo al construir Blooms (estimación de Grafana); sin Bloom, buscar una traza descarga todos
  los *chunks* del selector.
- **Aplicabilidad**: lección negativa **muy relevante**. En 3.3 hubo un "major shift": de texto libre a *structured metadata* (clave y
  clave=valor); la documentación los reserva a >75 TB/mes y dice que no se soportan en binario único; **el 2026-10-22 se marcaron como
  obsoletos** (PR #25480, "will be removed in a future release"). No refuta los Blooms en sí: el coste era construirlos *a posteriori*
  desde almacenamiento remoto con tres servicios; en local, dentro del bloque que el compactador ya descodificó, ese coste desaparece.
  **ADOPT** la conclusión: claves exactas sí; **n-gramas de texto, REJECT** hasta demostrar lo contrario.
- **Riesgos**: AGPL: usar la documentación, no copiar código.
- **Licencia**: AGPL-3.0-only (con carpetas Apache-2.0 enumeradas en LICENSING.md).
- **Evidencia**: estado y fechas verificados; no se encontró retrospectiva con números (motivo de la retirada: `UNVERIFIED`).
- **Fuentes**: https://grafana.com/docs/loki/next/operations/bloom-filters/ ; https://grafana.com/docs/loki/latest/operations/bloom-filters/ ;
  https://grafana.com/docs/loki/latest/release-notes/v3-3/ ; https://grafana.com/docs/loki/latest/get-started/architecture/ ;
  https://grafana.com/docs/loki/latest/get-started/labels/structured-metadata/ ; https://github.com/grafana/loki (commits,
  LICENSING.md, `bp-configure.md`)

### 2.7 CLP y μSlope (Compressed Log Processor)
- **Problema**: compresión sin pérdida de logs que siga siendo buscable.
- **Algoritmo**: CLP parte cada mensaje en (timestamp, id de *log type*, variables); tipos y variables no numéricas van a dos
  diccionarios por archivo; las numéricas caben en 64 bits; columnas comprimidas con zstd-3 por segmentos. μSlope (clp-s, JSON): árbol
  de esquemas fusionado y **tablas por esquema** (ERT) en columnas; refina la consulta contra el mapa de esquemas antes de tocar datos.
- **Ventajas**: los diccionarios deduplican *y* filtran: 0,03 % (tipos) y 1,07 % (variables) del tamaño comprimido. En μSlope casi **un
  tercio de las consultas de Uber terminan sin escanear** porque no casan con ningún esquema.
- **Limitaciones**: el texto no estructurado necesita heurística de plantilla; peor con mucha variable (Apache-6TB); μSlope admite ser
  más lento que los índices en aguja-en-pajar y se degrada con un esquema por registro; usa **un *stream* zstd por tabla**.
- **Coste computacional**: CLP ingiere >13x más rápido que Elasticsearch en un nodo; búsqueda = diccionario + escaneo de columnas.
- **Aplicabilidad**: LatticeLog ya tiene lo difícil *por construcción* (plantillas y esquemas de primera clase, §5). **ADOPT**: terminar
  consultas en el catálogo (si ningún esquema/atributo del segmento puede contener el campo, saltarlo; resolver evento/plantilla antes
  de abrir bloques). **EXPERIMENT (máxima palanca de compresión)**: agrupar por `schema_ref` dentro del bloque y transponer los
  atributos esquematizados (PAX por bloque): es el ERT con frontera de bloque.
- **Riesgos**: transponer exige codec nuevo (`required_features`), permutación reversible y vectores *golden*; los registros sin esquema
  siguen por filas. Dependencia directa: **REJECT** (C++).
- **Licencia**: Apache-2.0 (`y-scope/clp`).
- **Evidencia**: autores = YScope (`VENDOR`, con revisión por pares). CLP OSDI'21: ratio medio 32; 2x gzip; búsqueda en frío sobre 258 GB
  Hadoop: Elasticsearch 1,3x y Splunk 4,2x más lentos. μSlope OSDI'24: 21 conjuntos, ratio medio 68,1; 2,34x zstd-3, 1,70x LZMA, 1,50x
  CLP; 2,47x la velocidad de búsqueda de ClickHouse; 434 TB de producción: 30,5.
- **Fuentes**: https://www.usenix.org/system/files/osdi21-rodrigues.pdf ; https://www.usenix.org/system/files/osdi24-wang-rui.pdf

## 3. Formatos columnares y ejecución sobre ellos

### 3.1 Apache Arrow (formato en memoria e IPC)
- **Problema**: representación columnar común, sin copia entre procesos y lenguajes.
- **Algoritmo**: búferes contiguos (validez, *offsets*, datos); diccionario, *run-end encoding*, *string view*; IPC con Flatbuffers.
- **Ventajas**: acceso aleatorio O(1) (O(log n) en REE), apto para SIMD, reubicable; interoperabilidad.
- **Limitaciones**: formato en memoria, no de archivo; mutación cara; no representa claves duplicadas/orden de mapas ni nuestros tipos
  (decimal .NET, UTF-16 no emparejado) sin extensiones.
- **Coste computacional**: los arrays descodificados ocupan de media 4x los datos Parquet (blog DataFusion).
- **Aplicabilidad**: **REJECT** como representación interna; **DEFER** como exportación opcional (`arrow-ipc`, 6 dependencias directas
  no opcionales) para DuckDB/pandas. Adoptar sólo la idea de *offsets + bytes* al descodificar para evitar una `String` por campo.
- **Riesgos**: versiones mayores frecuentes (60.x); exportación con pérdida si no se documenta el mapeo.
- **Licencia**: Apache-2.0.
- **Evidencia**: sin cifras propias comparables; coste 4x citado arriba (autor externo, ClickBench).
- **Fuentes**: https://github.com/apache/arrow/blob/main/docs/source/format/Columnar.rst ; crates.io ;
  https://datafusion.apache.org/blog/2025/03/21/parquet-pushdown/

### 3.2 Apache Parquet (*page index*, Bloom, diccionario)
- **Problema**: archivo columnar analítico con salto de páginas.
- **Algoritmo**: *row group* → *column chunk* → página; `ColumnIndex` (min/max **truncables**) y `OffsetIndex` junto al pie; SBBF por
  *column chunk*; diccionario con repliegue a PLAIN si crece demasiado; RLE/bit-pack híbrido, DELTA_BINARY_PACKED,
  DELTA_BYTE_ARRAY, BYTE_STREAM_SPLIT y ya ALP.
- **Ventajas**: índices separados de los datos: quien no los usa no los paga; una fila por clave ordenada = una página por columna.
- **Limitaciones**: el propio documento declara *no-goal* los índices secundarios sobre valores no ordenados; diccionario por *chunk*.
- **Coste computacional**: SBBF 10,5 bits/clave al 1 %; recomienda páginas de 8 KB.
- **Aplicabilidad**: como formato, **REJECT** (37 dependencias normales en el crate, 11 obligatorias; sin esquema por registro; pérdida de
  semántica). **ADOPT** tres ideas: cotas truncadas en zonas min/max; índices en extensión de pie leída bajo demanda (hoy el pie se
  lee entero); repliegue automático diccionario→literal según beneficio. **EXPERIMENT**: DELTA_BINARY_PACKED para timestamps/secuencias
  si se transpone el bloque (§2.7). DEFER exportación a Parquet.
- **Riesgos**: cotas truncadas mal redondeadas ⇒ **falsos negativos**; exige prueba de propiedades contra escaneo completo.
- **Licencia**: Apache-2.0.
- **Evidencia**: especificación normativa (no benchmark): 26 214 claves en 1024 bloques de 256 bits ⇒ FPR 1,26 %.
- **Fuentes**: https://github.com/apache/parquet-format (`PageIndex.md`, `BloomFilter.md`, `Encodings.md`, `README.md`) ;
  https://github.com/apache/arrow-rs/blob/main/parquet/Cargo.toml

### 3.3 DataFusion (*pruning*, materialización tardía, *pushdown*)
- **Problema**: motor de consultas embebible en Rust.
- **Algoritmo**: `PruningPredicate` reescribe el filtro sobre estadísticas con lógica trivalente (demuestra "nunca verdadero");
  jerarquía fichero → *row group* → página → fila; *late materialization*: descodificar primero columnas del filtro, luego el resto.
- **Ventajas**: la poda es segura por construcción; las estadísticas pueden venir de índices externos.
- **Limitaciones**: la materialización tardía ingenua **empeora** consultas (doble descompresión y descodificación de la columna filtro);
  `pushdown_filters` **sigue siendo `false` por defecto** en `main` (noviembre de 2026).
- **Coste computacional**: ClickBench Q22: 206 ms descomprimir, 117 ms descodificar, **22 ms filtrar**, 48 ms resto.
- **Aplicabilidad**: dependencia, **REJECT** (36 directas no opcionales; MSRV 1.95). **ADOPT**: (1) rigor trivalente en
  `may_match` (campos ausentes y negaciones nunca podan mal); (2) **descodificación en dos fases con presencia**: en el bloque por filas,
  saltar campos por longitud y materializar atributos/cuerpo sólo si el predicado pasa. Como DEFLATE es por bloque, no hay doble
  descompresión, pero tampoco se ahorra: sólo se evita el parseo y las reservas. Con §1.1 (parseo ≫ inflado) es la mejor palanca
  **sin cambiar formato**.
- **Riesgos**: la validación "ningún bloque parcial" (spec §3.4) obliga a recorrer el bloque entero de todos modos: se ahorra
  materializar, no validar longitudes, UTF-8 ni dominios.
- **Licencia**: Apache-2.0.
- **Evidencia**: PR <700 LOC, AMD 9900X, ClickBench: -15 % total, hasta 2,24x (Q23), algún 1,08x peor (autor = autor del PR).
- **Fuentes**: https://datafusion.apache.org/blog/2025/03/21/parquet-pushdown/ ;
  https://datafusion.apache.org/blog/2025/08/15/external-parquet-indexes/ ;
  https://github.com/apache/datafusion (`datafusion/pruning/src/pruning_predicate.rs`, `datafusion/common/src/config.rs`)

### 3.4 OpenTelemetry (modelo de datos de logs y OTel-Arrow)
- **Problema**: semántica común y transporte eficiente de telemetría.
- **Algoritmo**: registro con Timestamp, ObservedTimestamp, TraceId/SpanId/Flags, Severity, Body, Resource, Scope, Attributes, EventName;
  OTAP = lotes Arrow relacionados (registros, atributos, recursos) por Arrow IPC/gRPC, con diccionarios que persisten en el *stream*.
- **Ventajas**: modelo estable; OTAP declara ida y vuelta OTLP sin pérdida.
- **Limitaciones**: el beneficio exige *streaming* y lotes grandes: con 10 logs y RPC unario OTAP+zstd ocupa **2,4x más** que OTLP+zstd.
  El *dataflow engine* está "incubating"; estabilización prevista abril-mayo de 2027.
- **Coste computacional**: 200K logs/s de ~300 B con un núcleo: 6,4 % CPU (OTAP nativo, 1 *rename*) y 92,5 % en el Collector OTLP (4).
- **Aplicabilidad**: modelo, **ADOPT** (ya es el de la spec §8; revisar `EventName` como campo de primer nivel en el mapeo). Receptor
  OTAP, **DEFER** hasta estabilización. Idea transferible: Resource/Scope normalizados ya es nuestro catálogo de contextos.
- **Riesgos**: deriva de convenciones; arrastrar Arrow+gRPC al servidor local.
- **Licencia**: Apache-2.0 (spec, proto y otel-arrow).
- **Evidencia**: `VENDOR` (autores), logs comprimidos, lotes de 1000: OTLP-zstd 54 669 B; OTAP *streaming* 28 694 B (1,91x); OTAP unario
  41 658 B (1,31x). CPU: Xeon 8581C, un núcleo fijado.
- **Fuentes**: https://github.com/open-telemetry/opentelemetry-specification/blob/main/specification/logs/data-model.md ;
  https://github.com/open-telemetry/otel-arrow (README, `docs/benchmarks-phase1.md`) ;
  https://opentelemetry.io/blog/2026/otel-arrow-phase-2/ ; https://opentelemetry.io/blog/2023/otel-arrow/

## 4. Durabilidad y almacenes embebidos

### 4.1 RocksDB (*group commit*, WAL, Bloom/Ribbon)
- **Problema**: escritura concurrente durable y lectura puntual barata en LSM.
- **Algoritmo**: cola de escritores; el líder agrupa lo pendiente (máx. 1 MB), **sin retardo deliberado**, una escritura WAL y un fsync;
  *pipelined write* solapa WAL y memtable; WAL reciclables; filtros por SST con sondas en una línea de caché; Ribbon (≥6.15).
- **Ventajas**: el lote crece solo con la latencia del fsync; filtros opcionales por nivel.
- **Limitaciones**: cada append+fsync implica ≥2 E/S (datos y metadatos) salvo WAL reciclado; con registros de 40 B la amplificación de
  escritura ronda 200 (su ejemplo).
- **Coste computacional**: Bloom 9,9 bits al 1 %; Ribbon ≈7 bits con 3-4x CPU y ~231 bits/clave temporales (Bloom ~74).
- **Aplicabilidad**: líder/seguidores sin *linger*, **ADOPT** como modelo a medir contra el *group commit* actual (§0.4). Pipelining
  (validar/codificar el lote N+1 mientras N espera fsync), **EXPERIMENT**. Ribbon, **REJECT** (ver §1.3). Motor: **REJECT** (C++).
- **Riesgos**: visibilidad antes de durabilidad: definir si una consulta puede ver datos no confirmados.
- **Licencia**: doble GPL-2.0 / Apache-2.0, a elegir.
- **Evidencia**: `VENDOR`: *pipelined write* +20 % (ramfs) y ~+30 % (tmpfs, 8 hilos): en memoria, **no en disco**. Ribbon: -27..30 %.
- **Fuentes**: https://github.com/facebook/rocksdb/wiki (WAL-Performance, Pipelined-Write, RocksDB-Bloom-Filter) ;
  https://rocksdb.org/blog/2021/12/29/ribbon-filter.html ; README de https://github.com/facebook/rocksdb ;
  https://github.com/cockroachdb/pebble/blob/master/docs/rocksdb.md

### 4.2 SQLite (WAL y comportamiento de fsync)
- **Problema**: transacciones ACID embebidas.
- **Algoritmo**: WAL secuencial con *checkpoint*; `synchronous` FULL sincroniza en cada commit, NORMAL sólo en *checkpoint*.
- **Ventajas**: lectores no bloquean al escritor; contrato de durabilidad escrito con una precisión ejemplar.
- **Limitaciones**: NORMAL en WAL es consistente pero **puede perder commits** tras corte de corriente; un solo escritor.
- **Coste computacional**: un `fdatasync`/`FlushFileBuffers` por commit en FULL. Usa `fdatasync` sólo si se compila con soporte: por
  defecto lo redefine a `fsync` porque "no confía" en todos los sistemas.
- **Aplicabilidad**: **ADOPT** la forma del contrato: documentar cada modo (`Fast/Balanced/Durable`, ack `os|fsync`) como
  consistencia / pérdida posible ante caída de proceso / SO / corriente, y probarlo por inyección de fallos. SQLite advierte además
  de que `FlushFileBuffers` puede estar desactivado por configuración y de `fsync` que no hacen nada: citarlo como límite.
  **REJECT** como almacén o índice lateral (dependencia C). Alternativa Rust `redb`: no evaluada.
- **Riesgos**: prometer "durable" sin matizar hardware.
- **Licencia**: dominio público.
- **Evidencia**: documentación normativa; "1-2 % más lento" el WAL en cargas casi sólo de lectura (`VENDOR`, sin condiciones).
- **Fuentes**: https://www.sqlite.org/wal.html ; https://www.sqlite.org/atomiccommit.html ; https://www.sqlite.org/pragma.html ;
  https://www.sqlite.org/copyright.html ; `src/os_win.c` y `src/os_unix.c` en https://github.com/sqlite/sqlite

## 5. Compresión

### 5.1 Zstandard (diccionarios, *seekable*, Rust puro)
- **Problema**: mejor compromiso ratio/velocidad que DEFLATE.
- **Algoritmo**: LZ77 con ventana grande + Huffman/FSE; diccionarios entrenados (COVER/FastCOVER); *seekable* = *frames* independientes
  con tabla de salto en un *skippable frame*.
- **Ventajas**: descompresión casi constante por nivel; diccionario crucial en datos pequeños (ganancia "en los primeros KB").
- **Limitaciones**: el *seekable* es `contrib` v0.1.0 (2017) y no aporta nada: **los bloques `.llog` ya son frames independientes con
  directorio** (REJECT). Con bloques de ~190 KB comprimidos (47 B/registro × 4096, `CÁLCULO`) el diccionario aportará poco.
- **Coste computacional**: §1.1. Diccionario: entrenar + guardar (decenas de KB por segmento) + cargar por consulta.
- **Aplicabilidad**: códec zstd en frío, **EXPERIMENT** tras medir dónde se va el tiempo; diccionario, **EXPERIMENT** sólo para los
  **bloques calientes pequeños** (*linger* corto) y como sustituto de bloques grandes en búsquedas puntuales: permite bloques de
  512-1024 registros con ratio parecido, que es lo que abarata una búsqueda por traza.
- **Riesgos**: el diccionario es un punto único de fallo: si se corrompe, se pierden todos sus bloques (repetiría P04-R1); exigiría copia
  en el pie y CRC. Códec inmaduro en ruta de escritura.
- **Licencia**: BSD o GPLv2, a elegir (C); crates en §1.1.
- **Evidencia**: `VENDOR`, github-users ~1 KB/registro, dict builder de ruzstd: sin diccionario 34,99 %; con él queda el 16,16 % (referencia) o 16,28 % (ruzstd) *de ese tamaño*;
  la referencia tabula sólo el corpus, no nuestros bloques. *Baseline* propio: §1.1.
- **Fuentes**: https://github.com/facebook/zstd (README, `contrib/seekable_format/`) y las de §1.1

### 5.2 LZ4 (`lz4_flex`)
- **Problema**: compresión casi gratis.
- **Algoritmo**: LZ77 sin entropía; formatos bloque y *frame*.
- **Ventajas**: Rust puro; **sin `unsafe` por defecto** (`safe-encode`/`safe-decode`); 0 dependencias obligatorias; formato trivial de
  reimplementar por lectores externos.
- **Limitaciones**: ratio bastante peor: *baseline* propio `http-api` 97,7 B/registro frente a 55,0 de gzip.
- **Coste computacional**: modo seguro 1272 MiB/s comp, 4540 MiB/s desc (JSON 66 KB).
- **Aplicabilidad**: **EXPERIMENT** para bloques **calientes** (hoy sin compresión en el diseño §10, aunque el servidor usa DEFLATE
  *fast*): reduce bytes sincronizados por fsync. En frío, **REJECT**.
- **Riesgos**: tercer códec que mantener para siempre en lectores; si la descompresión no es el cuello, no acelera consultas.
- **Licencia**: MIT (`lz4_flex`); LZ4 C: `lib/` BSD-2-Clause, resto GPL-2.0-or-later.
- **Evidencia**: `VENDOR` (autor), Ryzen 7 5900HX, rustc 1.69: ratio 0,2284; liblz4 1.9.3 1469/5313 MiB/s.
- **Fuentes**: https://github.com/PSeitz/lz4_flex ; https://github.com/lz4/lz4/blob/dev/LICENSE ; crates.io

### 5.3 Gorilla (XOR / delta de delta)
- **Problema**: compresión de series temporales en memoria.
- **Algoritmo**: timestamps delta-of-delta con códigos de longitud variable; doubles XOR con el anterior y ventana de bits.
- **Ventajas**: *streaming*, sin pérdida bit a bit, trivial en Rust sin `unsafe`.
- **Limitaciones**: diseñado para intervalos regulares de una misma serie; los logs llegan a ráfagas y mezclados; acceso secuencial.
- **Coste computacional**: O(1) por punto; bit a bit (poco SIMD).
- **Aplicabilidad**: **DEFER**. Los timestamps ya son delta svarint y luego DEFLATE; el ahorro potencial es pequeño frente a trazas e
  ids aleatorios. XOR sólo para atributos float64 esquematizados *si* se transpone (§2.7); ALP, usado ya por Parquet, sería el rival.
- **Riesgos**: más superficie de formato para poco beneficio.
- **Licencia**: artículo académico; implementaciones Rust (p. ej. `tsz-rs`, MIT, sin actividad desde 2023).
- **Evidencia**: `VENDOR` (Facebook, VLDB'15): 16 → 1,37 bytes/punto (12x) en **métricas**; 96 % de timestamps en 1 bit; 51 % de valores
  idénticos al anterior. No extrapolable a logs.
- **Fuentes**: https://www.vldb.org/pvldb/vol8/p1816-teller.pdf

### 5.4 Compresión consciente de la carga (BtrBlocks, Hyrise, FSST)
- **Problema**: elegir códec por bloque/columna según datos y consultas.
- **Algoritmo**: BtrBlocks: por bloque de 64K valores, muestrea 10×64 tuplas (1 %), prueba esquemas y cascada recursiva. Boissier:
  heurística voraz / programación lineal con presupuesto de memoria y cota de tiempo por consulta. FSST: tabla de 255 símbolos,
  cadenas descomprimibles **individualmente**.
- **Ventajas**: decisiones locales y deterministas; FSST permite saltar a un valor sin descomprimir el bloque.
- **Limitaciones**: orientado a columnas; FSST en JSON/XML grande es 2-2,5x **peor** que LZ4 (autores).
- **Coste computacional**: muestreo 1,2 % de la CPU de compresión.
- **Aplicabilidad**: **EXPERIMENT**: en compactación, muestrear y elegir por bloque entre {Raw, Structural, Contextual}×{none, deflate
  nivel}; el planificador existe y la verificación exacta ya protege. El *baseline* muestra que importa: Contextual ocupa **más** que
  Structural en `http-api` (4 696 575 vs 4 694 966 B con DEFLATE) y menos en `inventory` (3 870 048 vs 3 972 773). Estadísticas de
  consulta como entrada: **DEFER** (no determinista entre nodos, privacidad).
- **Riesgos**: salida no reproducible si el muestreo no usa semilla fija.
- **Licencia**: FSST C++ MIT; `fsst-rs` Apache-2.0; Boissier publica artefactos (licencia `UNVERIFIED`).
- **Evidencia**: BtrBlocks: 77 % de elecciones correctas y 3,3 % peor que el óptimo. FSST: 34 % mejor factor y 60 % más rápido
  comprimiendo que LZ4 en cadenas de BD. Boissier: menos memoria sin pérdida de rendimiento en TPC-H/TPC-DS/JOB (cifra no extraída).
- **Fuentes**: https://www.cs.cit.tum.de/fileadmin/w00cfj/dis/papers/btrblocks.pdf ; https://www.vldb.org/pvldb/vol15/p780-boissier.pdf ;
  https://www.vldb.org/pvldb/vol13/p2649-boncz.pdf

## 6. Estructuras y ejecución

### 6.1 Ejecución vectorizada
- **Problema**: coste de interpretación por tupla.
- **Algoritmo**: primitivas sobre vectores (1-2K valores) y *selection vectors*; alternativa: generación de código.
- **Ventajas**: oculta fallos de caché, sin JIT, perfilable.
- **Limitaciones**: necesita datos columnares; sobre registros por filas sólo se vectoriza el filtro ya descodificado.
- **Coste computacional**: amortiza el despacho en ~2048 valores.
- **Aplicabilidad**: **DEFER** hasta que exista codec columnar; **ADOPT** ya dos trozos: evaluar predicados por bloque con
  *selection vector* tras descodificar sólo columnas fijas (tiempo, nivel, esquema), y búsqueda de subcadena con `memchr`/regex
  sobre el búfer descomprimido completo *antes* de parsear registros.
- **Riesgos**: la búsqueda sobre búfer crudo da falsos negativos si la cadena está en el diccionario de bloque o en UTF-16: hay que
  buscar también en diccionario y catálogos, o no podar.
- **Licencia**: n/a (técnica).
- **Evidencia**: académica (Kersten et al., VLDB'18, mismo sistema): vectorizado mejor con fallos de caché, compilado menos instrucciones;
  ninguno domina. Cifras por consulta no extraídas.
- **Fuentes**: https://www.vldb.org/pvldb/vol11/p2209-kersten.pdf ; https://duckdb.org/docs/2.0/internals/vector.html

### 6.2 Roaring Bitmap
- **Problema**: conjuntos de enteros comprimidos con álgebra rápida.
- **Algoritmo**: particiona en trozos de 2^16; contenedor array (≤4096), bitset (8 kB) o *run*.
- **Ventajas**: formato especificado e interoperable; intersecciones rápidas.
- **Limitaciones**: pensado para universos grandes.
- **Coste computacional**: O(log contenedores) por acceso.
- **Aplicabilidad**: **REJECT** ahora: el universo de bloques por segmento son cientos y el de registros por bloque 4096; `set`
  (lista o bitmap) de la spec §7.4 ya es el caso "array/bitset" con menos bytes. Reconsiderar con *postings* término→fila.
- **Riesgos**: `roaring` 0.12 depende de `fearless_simd` y su política admite sólo el Rust estable vigente (MSRV 1.90).
- **Licencia**: `roaring-rs` MIT OR Apache-2.0; spec Apache-2.0.
- **Evidencia**: académica (autores de la técnica), CRoaring: hasta 10x menos memoria que el bitset sin comprimir; en
  CENSUSINC/WEATHER el **bitset plano es más rápido**.
- **Fuentes**: https://arxiv.org/abs/1709.07821 ; https://github.com/RoaringBitmap/RoaringFormatSpec ;
  https://github.com/RoaringBitmap/roaring-rs

### 6.3 Indexado adaptativo (*database cracking*)
- **Problema**: crear índices sólo donde las consultas los necesitan.
- **Algoritmo**: cada consulta de rango particiona físicamente una copia de la columna; un índice de piezas crece con el uso.
- **Ventajas**: sin coste inicial de ordenación; se adapta a cargas cambiantes.
- **Limitaciones**: la lectura se vuelve escritura; asume columna en memoria.
- **Coste computacional**: primera consulta O(N).
- **Aplicabilidad**: reorganizar segmentos por consultas, **REJECT** (segmentos inmutables, CRC, concurrencia lectora, auditoría). La
  variante **EXPERIMENT**: *sidecar* de índice por segmento sellado (Bloom de tokens, zonas de atributo), construido en segundo plano
  **sólo tras N consultas** sobre ese campo, descartable y con hash del segmento. Compatible: nada en el `.llog`.
- **Riesgos**: latencia no determinista, disco sin cota (fijar presupuesto), tentación de telemetría de consultas.
- **Licencia**: técnica; artículo CIDR'07 CC-BY 2.5.
- **Evidencia**: académica (autores, MonetDB, 10 M valores): primer *crack* 0,38 s frente a 0,27 s de escaneo y 3 s extra de ordenar; tras
  8-10 consultas, 10x más rápido que escanear; equilibrio con ordenar en "105" consultas según el texto extraído (posible 10^5: el
  superíndice pudo perderse, `UNVERIFIED`).
- **Fuentes**: https://www.cidrdb.org/cidr2007/papers/cidr07p07.pdf

## 7. Prioridades que se derivan

| # | acción | veredicto | formato | por qué / criterio de éxito |
|---:|---|---|---|---|
| 1 | Consultar el Bloom existente en el lector y servidor Rust; corregir documentación que hoy lo da por hecho | ADOPT | no | §0.1; prueba: `segments_pruned` > 0 y cero diferencias frente a escaneo |
| 2 | Bloom t:/o:/c: por bloque (tag de extensión nuevo) | ADOPT tras 1 | 0.4 compatible | §0.2, §1.3; bloques descodificados por traza ≤ 1 + b̄ |
| 3 | Poda por catálogo (campo/evento/plantilla imposible) | ADOPT | no | §2.7 |
| 4 | Dos fases: filtrar sobre campos fijos y materializar después; perfil previo parseo vs inflado | ADOPT | no | §3.3, §1.1 |
| 5 | Escaneo paralelo por bloques con presupuesto | ADOPT | no | §2.2; p99 de ingesta no peor |
| 6 | fsync: `sync_data` en Linux, líder/seguidores; repetir bench con ≥10 repeticiones | ADOPT/EXPERIMENT | no | §0.4, §1.2 |
| 7 | PAX por esquema dentro del bloque (codec 3) | EXPERIMENT | `required_features` | §2.7; ≥15 % menos bytes o ≥2x escaneo, round-trip exacto |
| 8 | Bloom de tokens por bloque en compactación | EXPERIMENT | extensión | §2.3; ≤5 % de bytes y ≥80 % de bloques podados en términos raros |
| 9 | zstd Rust (Avarok/structured) tras *feature*, sólo en frío | EXPERIMENT | compresión 2 | §1.1 |
| 10 | Ribbon/xor/fuse, Roaring, Tantivy, DataFusion, Arrow interno, n-gramas, *seekable* zstd | REJECT | - | §1.3, §2, §3, §6 |

Los umbrales de la tabla son criterios propuestos, no resultados. **Huecos declarados**: contención NTFS entre *flush* y escritura;
ganancia real de `DATA_SYNC_ONLY`; tokens únicos por bloque; b̄ (bloques por traza) en datos reales; calidad de los codificadores
zstd nuevos en nuestros bloques; motivo oficial de la retirada de los Bloom de Loki.
