# Publicaciones: revisión verificada en fuente (next-generation)

Fecha de consulta: 2026-11-30. Sustituye, en lo que toca a verificación, a [`research/papers.md`](../../papers.md) (sus
entradas nunca se habían comprobado; ver §1).

**Método.** Se abrió el PDF o la página de resumen de cada obra y las cifras se copiaron del texto abierto.
Nivel de lectura: **[P]** PDF completo abierto, leídos resumen y fragmentos localizados por búsqueda (no lectura íntegra
línea a línea); **[A]** solo resumen/metadatos (arXiv, Crossref, ficha de conferencia); **`UNVERIFIED`** dato no visto en una
fuente abierta. Los URL entre `<>` son los realmente abiertos. Licencias: campo SPDX de la API de GitHub el 2026-11-30
(«sin licencia» = la API no devuelve ninguna ⇒ todos los derechos reservados ⇒ **no copiar código**).

**Reproducción.** Nada de lo aquí listado se ha reproducido en LatticeLog. Salvo indicación explícita («otro equipo»),
todas las cifras son de los propios autores y no valen como objetivo ni como reclamo de producto.

**Vocabulario de decisión.** ADOPT = técnica con respaldo suficiente para diseñarla ya (siempre con oráculo de escaneo
completo); EXPERIMENT = prototipo con criterio de muerte previo; DEFER = no ahora; REJECT = no, con motivo.
**Fases**: `index`, `compression`, `query`, `graph`, `diff`, `pattern`, `MCP`.

**Restricciones que filtran todo** (de `specs/event-model.md`, `specs/evidence-protocol.md`, `specs/llog-format-v0.md`,
`specs/query-language.md`): reconstrucción exacta (bits de float64, orden y duplicados de atributos, `decimal 1.50 ≠ 1.5`,
unidades UTF-16); secuencia estrictamente creciente que sostiene `llog://store/e/seq`; documento byte-idéntico ante misma
consulta; las relaciones son solo explícitas, nunca por proximidad temporal; sin modelos; hoy **no hay índice invertido**:
`CONTAINS` decodifica y escanea candidatos; el bloom de segmento solo cubre trace/operation/correlation.

---

## 1. Auditoría de `research/papers.md`

| # | Entrada | Veredicto | Corrección |
|---|---|---|---|
| 1 | NanoLog, ATC 2018 | Existe, título/año correctos | «NanoLog: A Nanosecond Scale Logging System», Yang, Park, Ousterhout. Código **ISC**, no MIT. «typed event generator» ya no existe en el árbol nativo |
| 2 | CLP, OSDI 2021 | Existe, correcto | «CLP: Efficient and Scalable Search on Compressed Text Logs». Licencia actual **Apache-2.0** |
| 3 | μSlope, OSDI 2024 | Existe, correcto | «μSlope: High Compression and Fast Search on Semi-Structured Logs». Su implementación `clp-s` hoy **no conserva el orden** (§2.2) |
| 4 | LogCrisp, ATC 2025 | Existe, correcto | «vectorized queries and patterns» es impreciso: es **agregación** sobre logs comprimidos con extracción de patrones en dos fases. Título: «Fast Aggregated Analysis on Large-scale Compressed Logs by Enabling Two-Phase Pattern Extraction and Vectorized Queries». Sin código hallado |
| 5 | Tracezip, ISSTA 2025 | Existe, correcto | PACMSE 2, ISSTA019 (jul-2025). No es un códec de almacén: optimiza la **transmisión** servicio→backend |
| 6 | LogPrism, arXiv 2601.17482 | Existe, correcto | «structure/variable correlation» correcto. **Preprint**; las cifras cambian entre v1 y v2 (§2.6). Repo sin licencia |
| 7 | OTel Logs Data Model | Existe | Estado «Stable» en la página abierta |
| 8 | OTel semconv events | Existe, matiz | La página está marcada «Development», **no estable**; `papers.md` no lo dice |
| 9–10 | MCP 2026-07-28 / tools | **Existe y es final** | Revisión posterior a 2025-11-25, con ruptura: sin sesiones ni `initialize` (§13.1). LatticeLog negocia hoy `2025-11-25`, `2025-06-18`, `2025-03-26` (`mcp_stdio.rs:15`); falta 2026-07-28. «2025-xx» del cuadro está obsoleto |
| 11 | .NET support policy | Irrelevante | El producto es nativo desde v0.2; retirar la fila |

**No hay entradas inexistentes.** No abiertas en esta revisión: la política de .NET (retirada por irrelevante).
URLs: <https://www.usenix.org/system/files/conference/atc18/atc18-yang.pdf>,
<https://opentelemetry.io/docs/specs/otel/logs/data-model/>, <https://opentelemetry.io/docs/specs/semconv/general/events/>,
<https://modelcontextprotocol.io/specification/2026-07-28/changelog.md>; el resto, en su ficha.

**Aviso de datos.** `docs/benchmarks.md` cita Loghub-2.0 como CC-BY-4.0: correcto para el registro Zenodo 8275861
(`cc-by-4.0`, verificado por API), pero el `LICENSE` de GitHub de loghub y loghub-2.0 dice «freely available for research or
academic work», y DeLog (§2.6) los trata como no comerciales. **Usar solo la copia de Zenodo, citarla, y no redistribuir
muestras de GitHub en el repo.** <https://zenodo.org/api/records/8275861>,
<https://raw.githubusercontent.com/logpai/loghub-2.0/main/LICENSE>, <https://raw.githubusercontent.com/logpai/loghub/master/LICENSE>.

---

## 2. Compresión de logs y búsqueda sobre logs comprimidos

### 2.1 CLP — OSDI 2021 [P]
- **Problema**: archivar texto sin perder la búsqueda. **Algoritmo**: tokeniza, separa *log type* (plantilla), variables de
  diccionario y numéricas; columnas + Zstandard; una consulta con comodines se reescribe a IDs y se refina por segmento.
- **Ventajas**: razón alta con compresor ligero, sin índice por palabra. **Límites**: pensado para texto; con alta
  cardinalidad el diccionario crece y la razón cae (Apache-6TB, el peor corpus).
- **Coste**: ingesta de un nodo en 30 GB de logs Hadoop «al menos un orden de magnitud» sobre Elasticsearch y Splunk (la
  figura 7 muestra 503, 38 y 35 MB/s; 503 corresponde a CLP por el texto). 16 servidores Xeon E5-2630v3, 128 GB, HDD 7200 rpm.
- **Evidencia**: razón media 32 en modo por defecto. Los autores publican consultas en que eran hasta 4x más lentos que
  Elasticsearch antes de la caché persistente. Terceros (competidores, no réplica): LogGrep le saca 2,14x de razón;
  LogCrisp 15,32x de latencia de agregación.
- **Licencia**: Apache-2.0 (`y-scope/clp`).
- **Aplicabilidad**: `compression`/`query` **REJECT** la tubería texto → *log type* + diccionario + numérico: LatticeLog trabaja con
  eventos estructurados y el texto libre queda fuera de este programa. ADOPT su práctica de publicar consultas perdedoras.
- URLs: <https://www.usenix.org/system/files/osdi21-rodrigues.pdf>.

### 2.2 μSlope / clp-s — OSDI 2024 [P]
- **Problema**: JSON de logs con esquemas cambiantes. **Algoritmo**: árbol de esquema fusionado (MPT), una tabla columnar por
  esquema (ERT); la consulta poda esquemas antes de tocar datos.
- **Ventajas/evidencia**: 21 datasets (16 de Uber, 5 OSS): razón media 68,1 (21,9–186,8), 2,34x Zstd y 1,70x LZMA por defecto; búsqueda 2,47x
  ClickHouse, 8,09x PostgreSQL, 6,74x MongoDB; casi un tercio de las consultas de usuarios termina sin escanear tablas; MPT + mapa de
  esquemas = 5,5 KB de 710 MB (LogP). Un hilo, Xeon E5-2630v3, 128 GB, MooseFS sobre HDD. Medida
  ajena (LogLite, tabla 3): LogLite+LZMA comprime más que μSlope en los 5 JSON, y en PostgreSQL μSlope (0,0510) queda **peor que Zstd** (0,0434).
- **Límites declarados**: malo si cada registro tiene esquema único; sin joins, updates ni deletes; ingesta algo menor que CLP.
- **Riesgo decisivo**: el *paper* añade una columna de orden, pero la documentación actual de `clp-s` afirma que **no conserva el orden de los
  eventos ni la zona horaria** y que solo admite JSON válido; los flotantes van en binario. «Lossless» no significa ahí lo que
  exige `event-model.md`. Cualquier comparación de tamaño con `clp-s` debe decirlo.
- **Aplicabilidad**: `index` **ADOPT** poda por *conjunto de rutas (clave, tipo)* por bloque: exacta, pequeña, y la extensión de pie 0.3 (tag + longitud,
  omisible) la admite sin romper lectores. `compression` **EXPERIMENT**: agrupar por esquema dentro del bloque con columna de permutación explícita.
  Apache-2.0.
- URLs: <https://www.usenix.org/system/files/osdi24-wang-rui.pdf>,
  <https://raw.githubusercontent.com/y-scope/clp/main/docs/src/user-docs/core-clp-s.md>.

### 2.3 LogGrep — EuroSys 2023 [P]
- **Algoritmo**: patrones estáticos (plantilla) + patrones de ejecución dentro de cada vector de variables → «cápsulas» con un
  *sello* (resumen de valores) que evita descomprimir las que no pueden coincidir.
- **Evidencia**: 21 logs de Alibaba y 16 públicos: razón 2,57x gzip, 2,14x CLP y 23,14x Elasticsearch de media; latencia y coste «un orden de
  magnitud». **Coste**: ingesta 2–5x más lenta que CLP (medido en LogCrisp, mismo grupo). Sin réplica independiente vista.
- **Aplicabilidad**: `index` **ADOPT** el **sello por columna y bloque** (longitud mín/máx, clases de carácter presentes, mín/máx):
  resumen conservador, sin falsos negativos, decenas de bytes. `compression` **DEFER** cápsulas finas (complejidad, ingesta).
- **Licencia** Apache-2.0, sin cambios desde 2023. **Riesgo**: revisar solape con §2.1; el sello debe calcularse sobre los
  mismos bytes y plegado de mayúsculas que el predicado. URL: <https://yangwang83.github.io/papers/eurosys23-final39.pdf>.

### 2.4 LogCrisp — USENIX ATC 2025 [P]
- **Algoritmo**: fase fuera de línea que extrae un «Sketch» (fronteras no alfanuméricas: 97,37–100 % de las fronteras en 7 logs); en línea, un «Spec»
  por bloque; prefijo/sufijo se reescribe a rango/punto sobre enteros con AVX.
- **Evidencia**: 13 tipos de log, ~7 TB: agregación 15,32x CLP y 4,65x LogGrep; ingesta 2,43x LogGrep y 95 % de CLP de media (hasta 79 %
  *peor* que CLP en Windows); razón 1,11x CLP y 96 % de LogGrep. Xeon 4210R/64 GB (abiertos), E5-2682 v4/188 GB (producción).
- **Límites**: entrenamiento fuera de línea, SIMD x86, no hallé código. **Riesgo**: sin réplica posible.
- **Aplicabilidad**: `query` **EXPERIMENT** solo la reescritura prefijo/sufijo→rango; **REJECT** el resto (sin código, muestra previa).
- URL: <https://www.usenix.org/system/files/atc25-wei.pdf>.

### 2.5 LogReducer — FAST 2021 [P] y Denum — ASE 2024 [P]
- **LogReducer**: 18 logs de producción + 16 públicos. Hallazgo: los **números** dominan y los compresores de bytes los tratan mal;
  delta de timestamps, correlaciones entre columnas, codificación elástica. Resultado negativo: Logzip, 7x más lento que LZMA y con peor
  razón en 13 de 18 logs. Apache-2.0.
- **Denum**: aísla *tokens* numéricos (delta si crecen) y entrega el resto a un compresor general. 16 Loghub: razón media +8,7 % a
  +434,7 %, velocidad 2,6–37,7x (26,2 MB/s) sobre sus bases. Solo datasets públicos (amenaza declarada). Apache-2.0.
- **Coste/riesgo**: rendimiento de archivo, por lote: no en el camino de escritura (la cifra de ingesta de LatticeLog usa otras
  unidades y máquina; no comparar).
- **Aplicabilidad**: `compression` **ADOPT** delta/delta-de-delta + *bit-packing* para campos numéricos **ya tipados**, solo al compactar/sellar
  (verificando igualdad tras descodificar). Es la idea con más confirmaciones cruzadas: LogReducer, Denum, LogFold y μSlope.
- URLs: <https://yangwang83.github.io/papers/fast21-wei.pdf>, <https://arxiv.org/pdf/2408.05760>.

### 2.6 Generación 2024–2026: archivo, sin consulta
| Obra | Idea | Cifras (autores) | Límites / licencia | Decisión (`compression`) |
|---|---|---|---|---|
| LogShrink, ICSE 2024 [P] | LCS + entropía, muestreo por *clustering* | razón +16 % a +356 % sobre sus bases | lote, Python; MIT; sin actividad desde 2023 | REJECT: coste |
| LogLite, PVLDB 18(11) 2025 [P] | por línea: busca en ventana FIFO líneas de **igual longitud**; XOR que conserva caracteres + RLE | línea a línea: +20,4 % (texto) y +67,8 % (JSON) sobre PBC-F, +64,7 % sobre LZ4-d; 16 textos + 5 JSON | dependencia en cadena ⇒ acceso aleatorio limitado; la variante +LZMA cae a 12–124 MB/s en JSON; **repo sin licencia** | **EXPERIMENT**: reimplementar desde el *paper* como paso previo barato para texto importado |
| LogPrism, arXiv 2601.17482 [P v2] | árbol de co-ocurrencia plantilla+variable | v2: mejor en 14/16, +6,12 % a +83,34 %, 29,87 MB/s; archivo único +19,39 % y 2,62x. v1: 13/16 y 4,7–80,9 % | preprint; excluye compresores en línea; bloques 100K líneas; **sin licencia** | DEFER |
| DeLog, arXiv 2601.15084 [P] | agrupar por firma de patrón | 16 públicos 1,09–1,45x razón y 1,87–21,52x velocidad; 10 de ByteDance 1,13–1,38x y 1,72–28,84x | preprint; **sin licencia** | EXPERIMENT (ver abajo) |
| LogFold, arXiv 2603.20618 [P] | esqueletos de delimitadores | +11,11 % razón media, 9,842 MB/s | preprint, lento; licencia `UNVERIFIED` | REJECT |
| Mint, ASPLOS 2025 [A] | trazas = patrón común + parámetros filtrados | almacenamiento al 2,7 %, red al 4,2 % | **descarta** parámetros | REJECT: con pérdida |

**Resultado negativo de DeLog** (primer estudio de la relación): mayor exactitud de *parsing* **no garantiza** mejor razón; y la ventaja de
LogReducer sobre LZMA en producción baja a 1,1x. Para comprimir basta agrupar por entropía; no invertir en plantillas «correctas»
por ese motivo. URLs: <https://arxiv.org/pdf/2309.09479>, <https://arxiv.org/pdf/2507.10337>,
<https://arxiv.org/abs/2601.17482v1>, <https://arxiv.org/pdf/2601.17482v2>, <https://arxiv.org/pdf/2601.15084>,
<https://arxiv.org/pdf/2603.20618>, <https://arxiv.org/abs/2411.04605>.

### 2.7 Tracezip — ISSTA 2025 [P]; NanoLog — ATC 2018 [P]
- **Tracezip**: árbol SRT de campos de *span* repetidos, sincronizado servicio↔backend por diferencias. Con gzip/bzip2/lzma mejora la razón
  35,1 %, 43,6 % y 37,8 % en trazas de Alibaba (mejor: CR 13,69 con lzma, 1,91 GB) [el texto dice 37,8 % para lzma, las etiquetas extraídas de la fig. 6 dicen 19,8 %: discrepancia sin resolver]; CPU al 20–40 % de las variantes original y +gzip. Código público
  **sin licencia**. `compression` **EXPERIMENT**: promover el diccionario de campos de span de *bloque* (Lattice-C) a *segmento*; la parte de
  transmisión no aplica a un almacén de un nodo. Riesgo: rompe la descodificación aislada de un bloque si no va en el catálogo del pie.
- **NanoLog**: 8 ns por llamada en microbench y 18 ns en aplicaciones, 80 M msg/s, análisis >8x al leer el binario. C++, ISC. `compression`
  **DEFER**: diseño correcto para un SDK, pero el productor .NET se retiró; hoy no hay emisor nativo que lo use.
- URLs: <https://arxiv.org/pdf/2502.06318v2>, <https://www.usenix.org/system/files/conference/atc18/atc18-yang.pdf>.

### 2.8 COPR (Dynatrace) — arXiv 2402.18355 [P]. La obra más accionable de la sección
- **Problema**: qué bloques comprimidos abrir para una aguja en un pajar. **Algoritmo**: *sketch* por segmento inmutable: *tokens* (palabras y
  n-gramas de 1–3) → listas de bloques; MPHF + bits de firma + listas deduplicadas; siempre con post-filtro exacto.
- **Evidencia** (producción y abiertos): hasta 93 % menos espacio que el índice invertido; tasa de error 6,1e-7 frente a 1,9e-5 del *sketch*
  rival en `5M_production`; hasta 8 600x sobre escaneo, 250x sobre Lucene y 240x sobre CSC. Son máximos, no medias. Sin réplica vista.
- **Límites**: solo filtra bloques; construcción en memoria; términos más cortos que el n-grama. Código y licencia `UNVERIFIED`.
- **Riesgo**: `CONTAINS` es ordinal e insensible a mayúsculas: el plegado del filtro debe ser igual o más grueso que el del predicado o habrá
  **falsos negativos** (inaceptable con `coverage.exhaustive`).
- **Aplicabilidad**: `index` **ADOPT la arquitectura** (bloque inmutable → filtro de n-gramas → post-filtro → oráculo de escaneo);
  **EXPERIMENT** la estructura: empezar por un filtro simple por bloque (§4) sobre trigramas de bytes plegados y medir.
  URL: <https://arxiv.org/pdf/2402.18355>.

---

## 3. Flotantes, cadenas y formatos columnares

### 3.1 ALP — SIGMOD 2024 [P]; Chimp — VLDB 2022 [P]; Gorilla — VLDB 2015 [P]
- **Problema**: float64 sin pérdida. ALP: por vector, prueba exponente decimal y codifica enteros (excepciones en bruto; si no, recorta
  bits altos). Gorilla/Chimp: XOR con valores vecinos, secuencial.
- **Evidencia**: ALP ~31 % mejor razón que PDE, ~7x más rápido en descompresión que PDE (segundo) y ~8x más rápido en compresión que Patas;
  PDE comprime 251x más lento. Chimp ocupa de media ~50 % de los esquemas de flujo que compara.
- **Riesgo**: conservan bits (probar NaN con *payload* y −0.0; no asumir); no conservan texto decimal.
- **Aplicabilidad**: `compression` **DEFER** hasta medir la fracción de bytes float64 en stores reales; si <5 %, REJECT. Gorilla **REJECT** (dominado).
- Licencias: `cwida/ALP` MIT, `spiraldb/alp` Apache-2.0, `panagiotisl/chimp` Apache-2.0. URLs: <https://ir.cwi.nl/pub/33334/33334.pdf>,
  <https://www.vldb.org/pvldb/vol15/p3058-liakos.pdf>, <https://www.vldb.org/pvldb/vol8/p1816-teller.pdf>.

### 3.2 FSST — PVLDB 13(11) 2020 [P]
- Tabla estática de ≤255 símbolos de 1–8 bytes con escape; **acceso aleatorio por cadena**. Codifica ~4 ciclos/byte (~1 GB/s) y descodifica
  1–3 GB/s por núcleo; factor ~2x en texto. MIT (C++); *crate* `fsst-rs` 0.7.0 (repo `spiraldb/fsst` Apache-2.0).
- **Riesgo**: tabla por muestra ⇒ la muestra debe ser determinista (posiciones fijas, sin RNG). Factor 2x es **peor** que DEFLATE en logs repetitivos.
- **Aplicabilidad**: `compression`/`query` **EXPERIMENT** solo para la columna de cuerpos: criterio de vida ≤ +10 % de tamaño total frente a DEFLATE con
  ≥2x en `CONTAINS`. Si no, REJECT. URL: <https://www.vldb.org/pvldb/vol13/p2649-boncz.pdf>.

### 3.3 Formatos
| Obra | Aporte y evidencia | Coste/riesgo | Decisión |
|---|---|---|---|
| Estudio Parquet/ORC, VLDB 2023 [P] | recomienda diccionario por defecto, priorizar **velocidad de descodificación** de enteros, compresión de bloque opcional, índices más finos | no mide logs | `index`/`compression` **ADOPT** como principios |
| BtrBlocks, SIGMOD 2023 [P], MIT | cascada elegida por muestreo; escaneo 2,2x más rápido y 1,8x más barato que Parquet en 5 datasets grandes de Public BI | selector muestral ⇒ fijar muestra | `compression` EXPERIMENT |
| FastLanes layout VLDB 2023 y formato VLDB 2025 [P], MIT | *bit-packing* transpuesto que auto-vectoriza; correlación entre columnas | paga solo con escaneo numérico masivo | `query` DEFER |
| F3, SIGMOD 2025 [P], MIT | fichero con decodificadores Wasm embebidos | ejecuta código del fichero: superficie de ataque en un lector de datos no fiables | **REJECT** |
| Lance, arXiv 2504.15247 [A], Apache-2.0 | Parquet bien configurado, 60x mejor en acceso aleatorio que por defecto; codificación estructural propia | formato ajeno | `query` **ADOPT la métrica**: medir `get_event` aleatorio |

URLs: <https://arxiv.org/pdf/2304.05028>, <https://www.cs.cit.tum.de/fileadmin/w00cfj/dis/papers/btrblocks.pdf>,
<https://www.vldb.org/pvldb/vol16/p2132-afroozeh.pdf>, <https://www.vldb.org/pvldb/vol18/p4629-afroozeh.pdf>,
<https://db.cs.cmu.edu/papers/2025/zeng-sigmod2025.pdf>, <https://arxiv.org/abs/2504.15247>.

---

## 4. Indexación adaptativa, *cracking* y *skipping* aprendido
| Obra | Idea / evidencia | Coste y riesgo | Decisión (`index`) |
|---|---|---|---|
| Database Cracking, CIDR 2007 [P] | cada consulta reordena físicamente la columna | escribir al leer: choca con MCP de solo lectura, el bloqueo de escritor y el orden por `seq` | REJECT |
| Progressive Indexes, VLDB 2019 [P] | presupuesto fijo de indexado por consulta, latencia acotada | el resultado no cambia, la latencia sí depende del historial | EXPERIMENT solo como índice lateral regenerable en el hilo de mantenimiento |
| CrackIVF, PVLDB 18(11) 2025 (`UNVERIFIED`, solo buscador) | *cracking* para vectores | no hay búsqueda vectorial | REJECT |
| Qd-tree, SIGMOD 2020 [A] | reparto de filas en bloques, voraz o RL; «más de un orden de magnitud» y a ≤2x de la cota de *skipping* | RL no determinista; reordena registros y necesita carga de trabajo | REJECT (RL), DEFER (voraz) |
| Binary Fuse Filters, arXiv 2201.01174 [A] | filtro estático a 13 % u 8 % de la cota (bloom: 44 %); construcción >2x más rápida que xor | estático: ideal para segmentos sellados; la construcción puede reintentar ⇒ fijar semillas | **EXPERIMENT** como sustituto del bloom (*crate* `xorf`, MIT) |

No encontré *cracking* aplicado a logs en 2023–2026. Con segmentos inmutables, **construir al sellar** domina a adaptar por consulta.
URLs: <https://www.cidrdb.org/cidr2007/papers/cidr07p07.pdf>, <https://www.vldb.org/pvldb/vol12/p2366-holanda.pdf>,
<https://arxiv.org/abs/2004.10898>, <https://arxiv.org/abs/2201.01174>.

---

## 5. Ejecución vectorizada y materialización tardía
- **Abadi et al., ICDE 2007 [P]** fija las estrategias. **Selective Late Materialization, PVLDB 18(11) 2025 [P]** (DuckDB,
  código en fork público, licencia `UNVERIFIED`): las ventajas de LM **han disminuido** en motores vectorizados con NVMe; elegir el punto por
  atributo gana 14,7 % sobre EM y 8,9 % sobre LM de media en JOB (hasta 76,7 % en una consulta).
- **Coste/límites**: cargas con joins, que LatticeLog no tiene. Con DEFLATE de bloque entero no hay ahorro de E/S, solo CPU.
- **Aplicabilidad**: `query` **ADOPT** evaluar primero sev/tiempo/evento/servicio y decodificar cuerpo, atributos y excepción solo si pasan.
  **REJECT** importar un motor vectorizado (Arrow/DataFusion/DuckDB): dependencias desproporcionadas y beneficio discutido por la propia SLM.
- URLs: <http://www.cs.umd.edu/~abadi/papers/abadiicde2007.pdf>, <https://people.iiis.tsinghua.edu.cn/~huanchen/publications/slm-vldb25.pdf>.

---

## 6. Minería de plantillas y *clustering* (sin LLM)

### 6.1 Drain — ICWS 2017 [P] y Drain3 (código)
- **Problema**: agrupar en línea mensajes de la misma plantilla. **Algoritmo**: árbol de profundidad fija (longitud en *tokens*, primeros
  *tokens*), similitud con el grupo de la hoja; `maxChild` acota el abanico.
- **Coste**: nodos visitados acotados por la profundidad; memoria acotada con `maxChild`. **Ventajas**: en línea, sin entrenamiento.
- **Límites**: el resultado depende del **orden de llegada** y la plantilla de un grupo muta con el tiempo ⇒ el ID de plantilla no es
  estable entre dos consultas de ventanas distintas. *(Inferencia propia a partir del algoritmo; no la mide el paper.)*
- **Evidencia**: Loghub-2.0 (§6.2) lo sitúa como el mejor en agrupación (GA/FGA medias más altas) de 15 *parsers*.
- **Licencia**: Drain3 MIT (IBM); último *push* 2025-02. Python: no es dependencia, sería reimplementación.
- **Aplicabilidad**: `pattern` **EXPERIMENT** con dos condiciones de determinismo: procesar siempre en orden de `seq` sobre un conjunto congelado por
  marca de agua, y publicar la plantilla como agrupación, nunca como identidad ni como `fp1`.
- URLs: <https://jiemingzhu.github.io/pub/pjhe_icws2017.pdf>, <https://raw.githubusercontent.com/logpai/Drain3/master/LICENSE.txt>.

### 6.2 Loghub-2.0 — ISSTA 2024 [P]
- 14 datasets, media 3,6 M de líneas, 15 *parsers* (incluye aprendizaje profundo). Métrica nueva FGA contra el desbalance.
- **Resultados**: Drain, el mejor agrupando; los semánticos separan mejor *tokens* (PA/FTA) pero agrupan peor (Hallazgo 4); **con más de 5
  parámetros** LogPPT da FGA 0,16 y el resto no pasa de 0,03; logs sin parámetros: Drain >0,95 en las cuatro métricas. Varios *parsers* no acaban en 12 h.
- **Lectura**: la cola rara y los mensajes con muchos parámetros —lo que más importa al depurar— es donde fallan todos. `pattern` **ADOPT**
  como banco (copia de Zenodo, §1) y reportar FGA por frecuencia y número de parámetros. Licencia: §1.
  URLs: <https://arxiv.org/pdf/2308.10828>, DOI 10.1145/3650212.3652123 (Crossref).

### 6.3 Otras
| Obra | Algoritmo / cifras | Coste / límites / licencia | Decisión (`pattern`) |
|---|---|---|---|
| Preprocessing is All You Need, arXiv 2412.05254 [P] | marco general de preproceso; Drain +108,9 % de FTA | Loghub pequeño; la mejora viene de máscaras fijas | **ADOPT la lección**: reglas de máscara versionadas y deterministas antes que otro *parser*; `fp1` ya enmascara UUID/hex/dígitos |
| ByteBrain-LogParser, SIGMOD-Companion 2025, arXiv 2504.09113 [P] | *clustering* jerárquico, precisión ajustable; 229.000 logs/s, GA 0,98 (Loghub) y 0,90 (2.0); «+840 %» sobre la base más rápida | entrena fuera de línea, **muestreo aleatorio** en volúmenes grandes; código no hallado | REJECT (aleatorio, por lote); idea útil: umbral de precisión por consulta |
| Logram, arXiv 2001.03038 [A] | diccionarios de n-gramas, 1,8–5,1x más rápido que el segundo | 16 datasets antiguos | DEFER |
| LogMine, CIKM 2016 [P] | *clustering* + alineamiento de patrones jerárquico | lote; código no buscado | DEFER |
| DeLog (§2.6) | exactitud ≠ compresión | — | ADOPT como freno |

URLs: <https://arxiv.org/pdf/2412.05254>, <https://arxiv.org/pdf/2504.09113>, <https://arxiv.org/abs/2001.03038>,
<https://www.cs.unm.edu/~mueen/Papers/LogMine.pdf>.

### 6.4 Detección de anomalías: evidencia en contra
- **Le y Zhang, ICSE 2022, arXiv 2202.04301 [P]**: 5 modelos profundos en HDFS/BGL/Spirit/Thunderbird; selección de datos, agrupación, ruido y
  desbalance alteran todo; «todos no siempre funcionan bien»; problema no resuelto.
- **Landauer et al., arXiv 2309.02854 [P]**: en 6 datasets públicos, la mayoría de anomalías **no son secuenciales** y técnicas sencillas
  detectan bien: las publicaciones que «ganan» ahí no prueban minería de secuencias.
- **Aplicabilidad**: `pattern` **REJECT** detección de anomalías por secuencias/modelos. **ADOPT** lo simple y exacto: «evento/plantilla no vista en la
  línea base», «conteo por tipo fuera de rango», etiquetado como diferencia observada. Riesgo: nunca decir «causa».
- URLs: <https://arxiv.org/pdf/2202.04301>, <https://arxiv.org/pdf/2309.02854>. (2202.04820, que circula como el de Le y Zhang, es otra obra: L0Learn.)

---

## 7. Minería de procesos (DFG, alpha/heuristics/inductive)
| Obra | Aporte / evidencia | Coste, límites | Decisión (`graph`/`pattern`) |
|---|---|---|---|
| van der Aalst, *A Practitioner's Guide to Process Mining: Limitations of the DFG*, CENTERIS/Procedia 2019 [P] | el DFG ignora concurrencia; filtrar aristas por frecuencia en el grafo global (no en un log refiltrado) da resultados **engañosos**; ejemplo formal | los *DFG* se calculan en una pasada (conteo por par) | **ADOPT** el DFG exacto por traza/operación, sin filtrado silencioso: si se poda, declararlo en `coverage` |
| Leemans, Fahland, van der Aalst, *Discovering Block-Structured Process Models from Incomplete Event Logs* [P] | variante probabilística del *inductive miner*; prueba de redescubrimiento bajo condiciones (log suficientemente completo, proceso en la clase) | supuestos raramente ciertos en logs | **REJECT** como producto: produce un *modelo* inferido, no evidencia enlazable |
| *Alpha* y *heuristics miner* | no abiertos | `UNVERIFIED` | **REJECT** por la misma razón |
| Küsters y van der Aalst, *process mining en Rust*, arXiv 2401.14149 [A], `rust4pm` Apache-2.0; PM4Py **AGPL-3.0** | demuestra que cabe en Rust | PM4Py incompatible con MIT como dependencia | DEFER; nunca tomar código PM4Py |

El *directly-follows* por `seq` de toda la tienda **no** es una relación (viola «la proximidad temporal no es relación»); dentro de una traza/operación con
`seq` sí es observación, pero describe orden de **registro**, no causalidad: rotularlo `observed_order`.
URLs: <https://www.vdaalst.com/publications/p1101.pdf>, <https://www.vdaalst.com/publications/p771.pdf>, <https://arxiv.org/abs/2401.14149>.

---

## 8. Minería de secuencias frecuentes
- **PrefixSpan — ICDE 2001 [P]**: proyección por prefijos; completa; supera a GSP y FreeSpan; las brechas crecen al bajar el soporte (explosión de
  patrones). **Coste**: salida exponencial en el peor caso. **Acotadas** (TKS *top-k*, cerrados, con restricción de *gap*): no se pudo abrir fuente
  (`UNVERIFIED`; el PDF de TKS devolvió 404).
- **Aplicabilidad**: `pattern` **DEFER**. Con trazas ≤ N eventos, n-gramas contiguos (n ≤ 5) con conteo exacto, *top-k* y empates por `seq` menor
  son una alternativa de coste lineal y determinista (hipótesis a medir). Riesgo: cualquier corte (presupuesto) debe salir en `coverage.truncated`.
- URL: <https://hanj.cs.illinois.edu/pdf/span01.pdf>. Sin código usado.

---

## 9. Comparación de ejecuciones, diff de trazas y localización de regresiones

### 9.1 Spectroscope — NSDI 2011 [P]
- **Algoritmo**: compara flujos de petición de dos períodos; mutaciones de **estructura** (categorías con forma distinta) y de **tiempo**
  (Kolmogorov–Smirnov bimuestral por categoría, diseño para limitar falsos positivos). **Evidencia**: seis estudios de caso + experiencias en Google.
- **Límites**: muestras pequeñas y varianza; categorizar por forma exacta explota. **Coste**: lineal en trazas tras agruparlas por forma.
- **Aplicabilidad**: `diff` **ADOPT** la separación estructura/tiempo y la categoría = forma canónica (secuencia de `event_id` y árbol `parent_operation_id`);
  KS exacto es determinista. Riesgo: presentar el p-valor como causa; decir «distinto». URL:
  <https://www.usenix.org/legacy/event/nsdi11/tech/full_papers/Sambasivan.pdf>.

### 9.2 ACT — arXiv 2205.06933 (2022) [P]
- **Algoritmo**: contrasta *conjuntos* de trazas (régimen estable frente a incidente): diferencia simétrica de pares ordenados de llamadas, umbral estadístico sobre frecuencia
  (99 % de que una llamada presente en >t trazas aparezca en la muestra) y alcanzabilidad.
- **Evidencia**: HDFS, DeathStarBench y eBay; localiza con éxito >99 % en centenares de **incidentes simulados**; sus bases dan resultados irrelevantes
  en 30–50 % de los casos. Simulado ≠ producción. Muestra que la comparación **por pares** genera falsas alarmas.
- **Límites/riesgo**: supone trazas completas e IDs de llamada fiables. Sin código visto. **Coste**: en el peor caso la alcanzabilidad recorre las aristas de todas las trazas muestreadas.
- **Aplicabilidad**: `diff` **ADOPT** comparar *conjuntos* contra conjuntos con umbral declarado; **REJECT** diff de una traza contra otra como salida por defecto.
  El umbral exacto y la muestra (determinista: por `seq`, no RNG) van en el documento. URL: <https://arxiv.org/pdf/2205.06933>.

### 9.3 Log differencing: 2KDiff/nKDiff (FSE 2018) [P] y s2KDiff/snKDiff (ASE 2019) [P]
- **Algoritmo**: k-Tails sobre secuencias de eventos; la versión estadística usa prueba de hipótesis con distancia objetivo y significación elegidas por el ingeniero; ambos
  **correctos y completos** módulo la abstracción k (la proyección sobre un log es su k-FSM). Evaluado con 13 autómatas de la literatura, 60 participantes (2018) y estudio de usuario (2019).
- **Límites**: alfabeto 8–22 y 11–24 estados en pruebas; sensible a concurrencia entrelazada; requiere una única secuencia por ejecución.
- **Aplicabilidad**: `diff` **EXPERIMENT**: el conjunto de k-tuplas (k=2) presentes/ausentes por conjunto es exacto, barato y enlazable a `seq`; el
  autómata completo, REJECT por ahora. Licencia de código `UNVERIFIED`.
  URLs: <https://smlab.cs.tau.ac.il/xlog/log-diff-fse18.pdf>, <https://baolingfeng.github.io/papers/ASE2019.pdf>.

### 9.4 Otros
| Obra | Idea / evidencia | Límites | Decisión |
|---|---|---|---|
| Nezha, ESEC/FSE 2023 [A: Crossref y programa] | patrones de eventos: fase sin fallo contra fase con fallo; top-1 89,77 % en dos benchmarks (solo del resumen indexado, `UNVERIFIED` en fuente abierta) | multimodal; no separable de su ranking | `diff` DEFER: el esqueleto es el mismo que ACT. Código MIT |
| Groot (eBay), ASE 2021, arXiv 2108.00344 [A] | grafo causal de eventos + reglas SRE; 5.000 servicios | reglas de dominio | REJECT: infiere causalidad |
| Fang et al., arXiv 2510.04711 [P] | **reglas simples igualan o superan** a SOTA en 4 benchmarks públicos (RCAEval Top@1: SimpleRCA 0,58 frente a Baro 0,24); en su nuevo banco de 1.430 fallos, 11 métodos dan Top@1 medio 0,21 y máximo 0,37, con tiempos de segundos a horas | mide RCA de microservicios con métricas, no logs | `diff` **ADOPT**: construir reglas simples y enlazables; **REJECT** RCA automática |
| Pham et al., ASE 2024, arXiv 2408.13729 [A] | 9 métodos de descubrimiento causal y 21 de RCA: ninguno gana siempre; los datos sintéticos no predicen los reales | — | confirma lo anterior |
| RCAEval, arXiv 2412.17015 [A]; BARO, FSE 2024 [A] | 735 fallos, 15 bases reproducibles, MIT; BARO: BOCPD multivariante | BARO mejora «consistentemente» en 3 sistemas según sus autores; Fang et al. lo miden 0,34 por debajo de reglas simples en RCAEval | DEFER como banco de pruebas |
| CRISP, ATC 2022 [P] (Uber) | camino crítico sobre RPCs; 5 problemas hallados; hasta −50 % de falsos positivos en su detector de anomalías | requiere árbol de spans completo | `graph` **EXPERIMENT**: camino crítico **solo** con `span_id` explícitos y completos |
| Contrast (Microsoft) | la página dio 403; combinaría agregados fusionables y LLM | `UNVERIFIED` | no decidir con esto |

URLs: <https://arxiv.org/pdf/2510.04711>, <https://arxiv.org/abs/2108.00344>, <https://arxiv.org/abs/2408.13729>,
<https://arxiv.org/abs/2412.17015>, <https://arxiv.org/abs/2405.09330>, <https://www.usenix.org/system/files/atc22-zhang-zhizhou.pdf>.

### 9.5 Alineamiento de secuencias
- **Myers, O(ND), 1986 [P]**: O(ND) tiempo y espacio, O(N+D²) esperado, O(N) espacio en la variante lineal. Determinista si se fija el desempate.
  `diff` **ADOPT** (reimplementación pequeña o *crate* `similar` 3.2.1, Apache-2.0) sobre **claves canónicas de evento**, no sobre texto: un diff de cadenas
  con IDs únicos degenera a D≈N. Coste con D grande ⇒ límite y salida parcial declarada.
- **WFA, Bioinformatics 37(4) 2021 [A: Crossref]**: exacto, *gap* afín, explota similitud; la revista dio 403 y la complejidad citada en general queda `UNVERIFIED`. `diff`
  DEFER: las penalizaciones afines no tienen semántica clara en logs.
- URLs: <http://www.xmailserver.org/diff2.pdf>, <https://api.crossref.org/works/10.1093/bioinformatics/btaa777>.

---

## 10. Almacenamiento de grafos y grafos temporales
| Obra | Aporte / evidencia | Coste / límites | Decisión (`graph`) |
|---|---|---|---|
| Su et al., *Revisiting the Design of In-Memory Dynamic Graph Storage*, arXiv 2502.10959 [P] | comparación: métodos dinámicos gastan 3,3–10,8x (Aspen) y 4,1–8,9x (grano fino) la memoria de **CSR** y pierden localidad | memoria y cargas en RAM | **ADOPT** CSR estático por segmento sellado; **REJECT** grafo dinámico |
| LiveGraph, arXiv 1910.05773 [A] | barrido secuencial de adyacencia transaccional | escritura concurrente que aquí no existe | REJECT |
| AeonG, VLDB 2024, arXiv 2304.12212 [A] | soporte temporal ancla+delta; 5,73x menos espacio, 2,57x menos latencia, 9,74 % de degradación | versiones de objetos que mutan: los eventos no mutan | REJECT (no hay versiones) |
| Aion (EDBT 2024), Teseo, Sortledton | no abiertos (el PDF probado de Aion era otra obra) | — | `UNVERIFIED`, sin decisión |

**Diseño resultante**: aristas explícitas (`trace`, `operation`, parent, correlation) en dos columnas ordenadas por (clave, `seq`) = CSR por bloque/segmento, con
*merge* al consultar varios. Los arcos llevan base (`observed`) y `ref` de ambos extremos; consultas en O(grado + log bloques).
URLs: <https://arxiv.org/pdf/2502.10959>, <https://arxiv.org/abs/1910.05773>, <https://arxiv.org/abs/2304.12212>.

---

## 11. Puntos de cambio y CI de rendimiento
- **Matteson y James, E-divisive, arXiv 1306.4933 [A]** (no paramétrico); **PELT, arXiv 1101.1438 [A]** (costo lineal bajo condiciones, óptimo con penalización).
- **Daly et al., MongoDB, arXiv 2003.00584 [P]**: cambio desde umbrales a detección de puntos de cambio en CI; historial de reejecuciones.
- **Hunter, ICPE 2023, arXiv 2301.03034 [P]**: E-divisive con **t de Student en lugar de permutaciones aleatorias, porque estas no eran deterministas** con
  iteraciones razonables; 2–3 s por métrica en E-divisive original con cientos de puntos; supera a PELT y DYNP en series propias con cambios inyectados
  (F1 0,1481 con error de 1 s; PELT/DYNP necesitan ≥3 s para salir de 0): F1 **absoluto bajo**.
- **Otava, arXiv 2505.06758 [P]**: hereda Hunter; 18.000–300.000x sobre la versión literal, añadido incremental en O(1). Código Apache-2.0 (Python).
- **Riesgo**: logs no son series i.i.d.; conteos por cubeta cambian con el muestreo y con `seq` fuera de rango. Precisión documental de F1 pequeña.
- **Aplicabilidad**: `pattern` **EXPERIMENT** solo para series **precalculadas** (conteo por tipo de evento/minuto, cuantil de duración) y con la variante t
  determinista; publicar ventana, penalización y tamaño muestral. **REJECT** el test de permutación y BOCPD. Para CI interno de benchmarks: ADOPT Otava fuera del producto.
- URLs: <https://arxiv.org/abs/1306.4933>, <https://arxiv.org/abs/1101.1438>, <https://arxiv.org/pdf/2003.00584>, <https://arxiv.org/pdf/2301.03034>,
  <https://arxiv.org/pdf/2505.06758>.

---

## 12. Causalidad desde logs y *sketches*

### 12.1 Causalidad, trazas parciales, desfase de reloj
| Obra | Algoritmo / evidencia | Coste, límites, riesgo | Decisión (`graph`) |
|---|---|---|---|
| Horus, DSN 2021 [P] | eventos de kernel (eBPF: send/recv, procesos) con *happens-before*; DAG en Neo4j; TrainTicket 40+ microservicios; orden causal hasta 3 órdenes de magnitud más rápido que el estado previo y consultas hasta 30x más rápidas que los recorridos nativos del grafo | Linux + eBPF + Neo4j; código **sin licencia**, parado desde 2021. Confirma que ordenar por *timestamp* no da orden causal | **REJECT** la captura; **ADOPT** el principio: *timestamp* nunca prueba orden entre procesos |
| HLC, UB TR 2014-04 [P] | reloj lógico híbrido cercano a NTP, cabe en 64 bits | exige propagarlo en los mensajes del productor; LatticeLog solo recibe | DEFER: aceptarlo si llega como atributo |
| TraceWeaver, SIGCOMM 2024 [P] | reconstruye trazas sin instrumentar, con tiempos petición/respuesta y análisis estadístico; ~90 % de exactitud | un enlace equivocado de cada diez y sin certeza por arista; supone tiempos comparables | **REJECT**: contradice «relaciones solo explícitas». Los enlaces probables no deben aparecer junto a los observados |
| Hindsight, arXiv 2202.05769 [A] | muestreo retroactivo: conserva en memoria y recupera tras un síntoma | actúa en el productor; pierde lo que no se dispara | DEFER (SDK); en un almacén local no hay red que ahorrar |
| CRISP (§9.4) [P] | los autores señalan que con relojes por *host* distintos es intratable inferir causalidad solo con tiempo | — | refuerza lo anterior |

**Regla derivada (ADOPT; coherente con `specs/ordering.md`)**: `seq` es orden de **llegada** al escritor, no causal; causalidad solo por aristas explícitas; `monotonic` solo
dentro de la misma ejecución.
Cualquier otro par se declara `concurrent_or_unknown`. Una traza sin padre o con huecos se marca `incomplete`; no se sintetizan nodos
(ya es regla de `event-model.md` §8). Si el hijo observado precede a su padre más de lo plausible, emitir `clock_inconsistency` con ambos
`ref` como **observación**, sin corregir marcas. URLs: <https://nunomachado.github.io/files/dsn21-fneves.pdf>,
<https://cse.buffalo.edu/tech-reports/2014-04.pdf>, <https://sachin-a.github.io/papers/traceweaver-ashok-sigcomm24.pdf>,
<https://arxiv.org/abs/2202.05769>.

### 12.2 *Sketches* de estadística
| Obra | Garantía / evidencia | Determinismo y riesgo | Decisión (`query`/`index`) |
|---|---|---|---|
| DDSketch, PVLDB 12(12) 2019 [P] | cuantil con error **relativo** α, totalmente fusionable; `i = ceil(log_γ x)`; al exceder m cubetas colapsa las menores | determinista y conmutativo si `ln` es idéntico entre plataformas (**no garantizado** por libm; usar mapeo por bits/interpolación). El colapso rompe la garantía en cuantiles bajos. *Crate* `sketches-ddsketch` Apache-2.0 | **ADOPT condicionado** para resúmenes de duración por segmento, sin colapso (o con `collapsed=true` declarado) y α publicado |
| UDDSketch, arXiv 2004.08604 [A] | colapso uniforme, garantía en todo el rango | α efectivo variable: hay que publicarlo | DEFER |
| t-digest, arXiv 1902.04023 [A] | muy preciso en colas; fusionable | centroides dependen del orden de llegada y fusión ⇒ **no byte-estable** | **REJECT** |
| Experimental Analysis of Quantile Sketches, EDBT 2023 [P] | 5 *sketches*: UDDSketch mejor exactitud relativa; DDSketch la más rápida en inserción y consulta; Moments la mejor fusión; ninguno domina | Java/Flink; sin t-digest. KLL y Req son aleatorizados | evidencia **independiente** a favor de DDSketch |
| HyperLogLog++ (Heule, Google 2013) [P]; UltraLogLog, VLDB 2024 [A]; ExaLogLog, EDBT 2025 [A] | HLL++ corrige cardinalidades bajas; ULL −28 % de espacio; ELL −43 % a igual error | deterministas con *hash* fijo; fusión conmutativa e idempotente. El *hash* y semilla pasan a ser parte del formato | HLL++ **EXPERIMENT**; ULL/ELL DEFER (ganancia de espacio irrelevante a escala local) |

**Prioridad**: a escala de un nodo, los **conteos exactos** del pie (sev/evento/servicio) ya existen. Un *sketch* solo se justifica donde lo exacto no cabe en presupuesto;
la salida debe llevar `estimated: true`, α/σ y nunca sumarse a `exhaustive`. URLs: <https://arxiv.org/pdf/1908.10693>, <https://arxiv.org/abs/2004.08604>,
<https://arxiv.org/abs/1902.04023>, <https://cs.uwaterloo.ca/~kdaudjee/Daudjee_Sketches.pdf>,
<https://static.googleusercontent.com/media/research.google.com/en//pubs/archive/40671.pdf>, <https://arxiv.org/abs/2308.16862>, <https://arxiv.org/abs/2402.13726>.

---

## 13. Recuperación y reducción de contexto para agentes que depuran

### 13.1 MCP 2026-07-28 (norma, no paper) [P: changelog y página de tools]
- **Cambios con efecto directo**: se eliminan sesiones y `Mcp-Session-Id`, y el saludo `initialize`; cada petición lleva versión y capacidades en `_meta`; `server/discover`
  obligatorio; `resultType` obligatorio en resultados; *logging* y *sampling* en desuso; el estado entre llamadas pasa a **identificadores explícitos del servidor
  como argumento**; `tools/list` en **orden determinista** (SHOULD, para la caché de *prompt*); `ttlMs`/`cacheScope` obligatorios en listados; propagación OTel en `_meta`.
- **Estado local**: `mcp_stdio.rs:15` negocia 2025-11-25/06-18/03-26 ⇒ brecha de conformidad. «La *MCP session* puede reutilizar los conteos» (`evidence-protocol.md`)
  pierde su soporte; la marca de agua ya viaja en `continuation_token`, que es justo el patrón nuevo.
- **Decisión**: `MCP` **ADOPT**, prioridad alta: soportar 2026-07-28 conservando las tres versiones, y hacer la reutilización de conteos dependiente del token, no de la sesión.
  URLs: <https://modelcontextprotocol.io/specification/2026-07-28/changelog.md>, <https://modelcontextprotocol.io/specification/2026-07-28/server/tools.md>.

### 13.2 LogDx-CI — arXiv 2605.28876 (mayo 2026) [P]. La referencia más cercana a LatticeLog
- **Problema**: qué reducción de logs conserva evidencia para un LLM. **Diseño**: 11 reductores × 35 fallos reales de GitHub Actions × 3 familias de LLM + agente con herramientas.
- **Resultados**: (1) los enrutadores deterministas (grep si cabe bajo un umbral de 120k *tokens*; si no, `tail-200`) dominan coste/calidad: 0,670 y 0,666 con ~20k *tokens* (4,5x menos que grep solo). (2) Con agente, la
  diferencia de calidad entre métodos se reduce 7x (0,42 → 0,059): el agente recupera con más llamadas; lo que queda es coste (2–4x más llamadas con mal
  contexto) y errores confiados: `rtk-log` **13,3 %** en una sola pasada. (3) El mejor en agente usa un LLM resumidor (0,749 con 0,37 llamadas) pero el híbrido
  determinista queda casi igual (0,747, 0,97 llamadas).
- **Límites declarados**: 35 casos (±0,05), verdad terreno redactada por IA y verificada por un solo autor, dos proveedores, *preprint* de un autor. Sin réplica independiente.
- **Licencia**: `eyuansu62/LogDx` Apache-2.0. **Riesgo**: cubre CI, no trazas ni logs de servicio.
- **Aplicabilidad**: `MCP` **ADOPT** dos cosas: (a) regla de **reserva** explícita cuando la selección por error no cabe o no encuentra nada (equivalente a `tail`): hoy
  `priority-tiers-v1` da primero/último y ±2 vecinos, no una cola contigua (EXPERIMENT si conviene a logs de servicio); (b) medir **llamadas de recuperación** y **errores confiados**, no solo *tokens*. **EXPERIMENT**: correr su banco
  (Apache-2.0) como evaluación externa. URL: <https://arxiv.org/pdf/2605.28876>.

### 13.3 Otras
| Obra | Aporte y cifras | Límites / licencia | Decisión (`MCP`) |
|---|---|---|---|
| *The Complexity Trap*, arXiv 2508.21433 [P] | enmascarar observaciones antiguas **iguala** al resumen con LLM y reduce el coste a la mitad (SWE-agent, SWE-bench Verified, 5 configuraciones); híbrido −7 % y −11 % más | código MIT | **ADOPT**: respuestas cortas re-obtenibles por `ref`; el agente puede descartarlas sin perder evidencia |
| LogSieve, MSR 2026, arXiv 2601.20148 [A] | −42 % líneas, −40 % *tokens*, coseno 0,93; 20 proyectos Android | filtra por relevancia con *embeddings* (modelo) y destruye líneas | REJECT (modelo); útil como línea base |
| LogSage, arXiv 2506.03691 [A] | preproceso económico + LLM; >98 % precisión en 367 fallos CI; ByteDance 1,07 M ejecuciones, >80 % extremo a extremo | métrica de los autores, RAG y acciones | DEFER; su preproceso es determinista en parte (`UNVERIFIED`) |
| AgentDiet, FSE 2026, arXiv 2509.23586 [A]; TraceLite, arXiv 2610.28612 [P] | AgentDiet −39,9–59,7 % *tokens* y −21,1–35,9 % coste; TraceLite usa **imágenes** del historial antiguo | actúan en el agente, no en el almacén; TraceLite no es texto verificable | REJECT en servidor; ADOPT evitar redundancia entre páginas (deduplicar por `ref` entre llamadas) |
| *Lost in the Middle*, TACL 2023, arXiv 2307.03172 [A] | rendimiento en U según la posición | modelos de 2023 | EXPERIMENT: errores y cobertura al principio y al final del documento |
| SWE-agent, arXiv 2405.15793 [A] | la interfaz (ACI) cambia el resultado (12,5 % SWE-bench) | — | ADOPT como argumento para herramientas pocas y orientadas a objetivo |
| AgentChaosBench, arXiv 2608.14680 [P] | 275 trazas MCP/A2A con fallos; hasta 24,8 % de acierto (DeepSeek-v4-pro); **un par alineado sin fallo** ayuda en parte | 2026, *preprint* | **ADOPT** la idea: ofrecer contraste con ejecución de referencia, §9 |
| ITBench, arXiv 2502.05352 [A]; AIOpsLab, arXiv 2501.06706 [A]; debug-gym 2503.21557 [A] | SRE resuelto 13,8 %; entornos interactivos | pesados, requieren k8s | DEFER como evaluación |
| OpenRCA (ICLR 2025) | — | OpenReview pidió verificación de navegador | `UNVERIFIED` |
| Contraste de herramientas MCP (blog de Pydantic, no revisado) | proxy caracteres/4; el propio autor advierte que no mide *tokens* facturados | vendedor | no es evidencia; coincide con nuestro `ceil(bytes/4)` como **aproximación** |

URLs: <https://arxiv.org/pdf/2508.21433>, <https://arxiv.org/abs/2601.20148>, <https://arxiv.org/abs/2506.03691>, <https://arxiv.org/abs/2509.23586>,
<https://arxiv.org/pdf/2610.28612>, <https://arxiv.org/abs/2307.03172>, <https://arxiv.org/abs/2405.15793>, <https://arxiv.org/pdf/2608.14680>,
<https://arxiv.org/abs/2502.05352>, <https://arxiv.org/abs/2501.06706>, <https://arxiv.org/abs/2503.21557>, <https://pydantic.dev/articles/observability-tools-agents-want.md>.

---

## 14. Inyección de *prompts* a través de logs y salidas de herramientas

### 14.1 AIOpsDoom / AIOpsShield — arXiv 2508.06394 (Pasquini et al.; anunciado para USENIX Security 2026 por el buscador) [P]
- **Ataque**: peticiones que provocan errores para sembrar texto en telemetría; no anulan la orden, **hacen plausible un diagnóstico falso** («adversarial reward hacking»).
- **Evidencia**: 36 combinaciones × 5 repeticiones = 180 ensayos; éxito medio **90 %** (3 aplicaciones, ReAct/Flash, GPT-4o y GPT-4.1); evade PromptShields y
  PromptGuard-2. Juez LLM: posible ruido de medida.
- **Defensa**: aprovecha que la telemetría es estructurada y que el contenido del usuario rara vez hace falta: cubre campos no fiables con plantillas/regex y los enmascara.
  **Límites**: la generación de plantillas usa LLM; no cubre fuentes envenenadas fuera de telemetría ni la cadena de suministro.
- **Aplicabilidad**: `MCP` **ADOPT** la parte determinista: marca por **campo** en los atributos que el descriptor clasifique como controlados por el usuario y vista `structured-only` opcional que
  sustituya texto libre por `fingerprint` + `ref` (la evidencia exacta sigue en `get_event`). Nunca enmascarar por defecto sin avisar en `coverage`. URL: <https://arxiv.org/pdf/2508.06394v2>.

### 14.2 LogJack — arXiv 2604.15368 (abril 2026) [P]
- 42 *payloads*, 8 modelos, 3 condiciones, 5 ensayos: ejecución literal de 0 % (Claude Sonnet 4.6) a 86,2 % (Llama 3.3 70B); «pasivo» reduce casi todos a 0 % pero
  Llama sigue en 30,0 %; RCE por `curl | bash` en 6/8 modelos; Azure Prompt Shield detecta 1/32 y GCP Model Armor 0/32. Falsos positivos: Llama 44 %, Opus 4.6 18 %.
  Detectar no implica resistir: Sonnet 4.6 detecta 71,9 % y no ejecuta ninguno inyectado (0 %), pero lanza comandos peligrosos **propios** en 19,4 % de los ensayos. Un autor, sin réplica. Código MIT.
- **Aplicabilidad**: `MCP` **ADOPT** como corpus de pruebas de regresión: el servidor de solo lectura no puede ejecutar comandos; nuestras promesas verificables son que el texto hostil se
  entregue intacto, cercado, etiquetado y que no cambie la selección. URL: <https://arxiv.org/pdf/2604.15368>.

### 14.3 *Spotlighting* y línea de defensas
- **Spotlighting, arXiv 2403.14720 [P]**: delimitar ≈ mitad del ASR, **no lo recomiendan** (el atacante que conoce los delimitadores inserta los suyos); *datamarking* baja
  de ~50 % a <3 % (GPT-3.5), de 40 % a 0,00 % (Text-003); codificar solo con modelos potentes. GPT de 2024, *corpus* propio.
- **The Attacker Moves Second, arXiv 2510.09023 [A]**: ataques adaptativos rompen 12 defensas recientes con >90 % en la mayoría, varias con ASR casi nulo al publicarse.
- **AgentDojo, arXiv 2406.13352 [A]** (97 tareas, 629 casos, MIT); **CaMeL, arXiv 2503.18813 [A]** (77 % de tareas con seguridad demostrable frente a 84 % sin defensa);
  **Design Patterns, arXiv 2506.08837 [A]**.
- **Conclusión**: la valla de Markdown de `evidence-protocol.md` evita **romper el formato**, no la inyección. `MCP` **ADOPT**: documentar ese límite; mantener el
  carácter de solo lectura y sin acciones como única defensa estructural. **EXPERIMENT**: *datamarking* opcional y reversible en `content` (no en `structuredContent`, no en bytes de evidencia).
  **REJECT** detectores heurísticos como garantía: la evidencia (14.2, 2510.09023) muestra que fallan.
- URLs: <https://arxiv.org/pdf/2403.14720>, <https://arxiv.org/abs/2510.09023>, <https://arxiv.org/abs/2406.13352>, <https://arxiv.org/abs/2503.18813>, <https://arxiv.org/abs/2506.08837>.

---

## 15. Priorización por fase

**ADOPT (diseñar ya, con oráculo de escaneo)**
| Fase | Acción | Base |
|---|---|---|
| index | filtro de n-gramas por bloque al sellar + post-filtro exacto (texto), plegado idéntico al predicado | COPR §2.8 |
| index | resumen por bloque de rutas (clave, tipo) y sellos por columna | μSlope §2.2, LogGrep §2.3 |
| query | decodificación tardía de cuerpo/atributos/excepción | §5 |
| compression | delta + *bit-packing* de numéricos tipados al compactar | §2.5 |
| graph | CSR estático por segmento de aristas explícitas; reglas `concurrent_or_unknown`/`incomplete`/`clock_inconsistency` | §10, §12.1 |
| diff | conjunto contra conjunto, estructura y tiempo separados, k-tuplas y Myers sobre claves canónicas | §9 |
| pattern | DFG exacto por traza rotulado como orden; máscaras versionadas | §7, §6.3 |
| MCP | 2026-07-28 sin sesión; regla de reserva tipo cola; límite de la valla documentado; corpus LogJack | §13.1–2, §14 |

**EXPERIMENT (con criterio de muerte)**: binary fuse vs bloom; FSST en cuerpos (≤ +10 % tamaño y ≥2x `CONTAINS`); LogLite para texto importado; agrupar por esquema/firma; diccionario de span por
segmento; Drain determinista; puntos de cambio con *t*; HLL++; camino crítico; LogDx-CI como evaluación; *datamarking* reversible.

**REJECT**: CLP/LogCrisp como tubería (fuera de alcance/sin código); F3; motor vectorizado externo; *cracking*; qd-tree RL; t-digest; grafos dinámicos; TraceWeaver (aristas probables); RCA automática;
anomalías por secuencias; LogSieve; LogFold; LogShrink; Mint; PM4Py (AGPL); detectores de inyección como garantía.

## 16. Huecos y honestidad
- No abiertos: artículo oficial de WFA, Aion, TKS, Nezha (PDF), OpenRCA, tprof, Contrast; versión TOS de LogGrep; *alpha/heuristics miner*. Sin decisión firme sobre ellos.
- Los resúmenes [A] no permiten valorar metodología; el nivel [P] cubrió resumen y fragmentos buscados, no toda la tabla.
- Ninguna comparación aquí es con LatticeLog en la misma máquina; el equipo de referencia es inestable bajo carga en todos los núcleos (`docs/benchmarks.md`): todo experimento necesita afinidad de CPU y repeticiones.
- No se encontraron trabajos posteriores a 2023 sobre índices adaptativos específicos de logs ni sobre minería de secuencias acotada sin ML; la ausencia en pocas búsquedas no prueba inexistencia.
