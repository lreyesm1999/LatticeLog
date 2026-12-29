# Mediciones del programa

Solo resultados medidos. «Base» es `29794ef`; «final» es esta rama con los cambios de las tareas CORE-01..05, INDEX-01..03 y
COMP-01. Cada motor importa su propio almacén a partir del mismo fichero y lee lo que él escribió. JSON completos en
[`research/next-generation/results/`](../../research/next-generation/results).

## 1. Condiciones

- i9-14900KF (inestable con todos los núcleos), 4 CPU lógicas fijadas, Rust 1.100.0, `--release`, compilado en Debian 12.
- Consultas, apertura y pasadas: contenedor Debian 12 sobre WSL2, ext4 en un volumen Docker cuyo `fsync` tarda ~0,2 s.
- Flush: además, Ubuntu 22.04 en WSL2 (ext4 de la distro, `fsync` de milisegundos).
- Caché **caliente**; no se midió en frío. Otros contenedores del equipo estaban activos, con poca carga.
- Carga: [`workload.py`](../../research/next-generation/experiments/workload.py), microservicios sintéticos, semilla 1,
  421 B/evento en JSONL. **Una sola carga y sintética**: los porcentajes no se trasladan a otras.
- Tiempos de pared de un proceso CLI nuevo por consulta (arranque incluido, ~1,8 ms). Mediana de 9 repeticiones (1 M) o 3
  (10 M), motores intercalados. Cada resultado se compara con el del otro motor y, en las consultas, con `--no-index`.

## 2. Consultas (ms, mediana)

| consulta | base 1 M | final 1 M | base 10 M | final 10 M |
|---|---:|---:|---:|---:|
| traza que existe (4–12 eventos) | 404 | 10,2 | 4.044 | 11,6 |
| traza que no existe | 408 | 1,9 | 4.056 | 4,0 |
| correlación que no existe | 382 | 1,8 | 3.826 | 3,8 |
| `attr.orderId = N`, existe | 497 | 4,1 | 4.914 | 7,4 |
| `attr.orderId = N`, no existe | 496 | 2,2 | 4.862 | 5,6 |
| `attr.customer = '…'`, no existe | 519 | 5,7 | 5.188 | 38,4 |
| `event = '…'`, no existe | 383 | 1,9 | 3.853 | 4,3 |
| `event IN (…)`, no existe | 393 | 1,8 | — | — |
| informe de traza | 405 | 9,9 | 4.009 | 12,2 |
| `stats --by level` / `--by event` | 390 / 394 | 1,9 / 1,9 | 3.842 / 4.073 | 4,1 / 4,3 |
| evento raro (200 primeros) | 138 | 86,9 | 136 | 86,1 |
| errores recientes (200) | 124 | 86,6 | 119 | 83,9 |
| `stats --by service` | 394 | 273 | — | — |
| `overview` | 437 | 320 | 4.363 | 3.205 |
| `text CONTAINS`, no existe | 782 | 568 | 7.841 | 5.680 |

Las cinco últimas no usan el índice nuevo: mejoran ~27–37 % porque los bloques Contextual son menores y más baratos de leer.
`attr.customer` crece más porque los falsos positivos del filtro (~1 %) obligan a leer algunos bloques de más.
Los casos «no existe» son los más favorables al índice.

## 3. Escritura

| medida | base | final |
|---|---:|---:|
| 8.000 lotes de 1 evento, ACK `os`, p50 del primer 10 % | 0,39 ms | 0,31 ms |
| … p50 del último 10 % | 6,68 ms | 0,37 ms |
| … CPU del servidor | 24,0 s | 2,0 s |
| … memoria residente | 46 MB | 22 MB |
| 1 M en lotes de 5.000, ACK `fsync`: CPU del servidor | 3,80 s | 4,37 s (**+15 %**) |
| … primera consulta tras reiniciar (n = 9) | 452 ms | 1,5 ms |
| pasada del servicio sin datos nuevos, 1 M (n = 5) | 403 ms | 1,6 ms |
| pasada con un registro nuevo, 1 M (n = 5) | 1.717 ms | 1.311 ms (dominada por `fsync`) |

El tiempo de pared de la ingesta durable no se compara: en ese volumen mide el disco (los mismos binarios variaron de 24 a 48 s).

### Ingesta durable: regresión de #76 y su recuperación (CORE-06)

[`benchmark-ingest.py`](../../scripts/benchmark-ingest.py), 50.000 eventos por productor (SDK de Rust de alpha.10, JSONL con gzip en
lotes de 5.000), ACK `fsync`, 10 rondas con los binarios alternados. i9-14900KF estable (BIOS F12), contenedor Debian 12 con 4 CPU
fijadas y **datos en tmpfs**: mide el trabajo del servidor, no el disco. 2026-12-29, con otros programas abiertos. Cada binario usa su
propio CLI para `init` y para el lector MCP. Cero pérdidas en todos los ensayos. La razón es la mediana de las razones por ronda
frente a alpha.5; la CPU es la del proceso servidor, con las consultas de la sonda incluidas. Datos por ensayo:
[`results/durable-ingest-core06.csv`](../../research/next-generation/results/durable-ingest-core06.csv).

Bisección, `solo-burst` (un productor):

| versión | eventos/s | frente a alpha.5 | rondas más lentas | CPU del servidor |
|---|---:|---:|---:|---:|
| v0.2.0-alpha.5 | 351.586 | 1 | — | 121 ms |
| `4f99571`, justo antes de #76 | 347.134 | 1,000 | 5/10 | 123 ms |
| **`5b5595c`, #76** (índice por bloque y códec Contextual) | 284.574 | **0,830** | 10/10 | 155 ms |
| `78a790b`, #90 (tras #91, DEFLATE nivel 2) | 287.321 | 0,818 | 10/10 | 155 ms |
| `b7cfe12`, #96 (tras #93, índice del segmento activo) | 294.980 | 0,857 | 10/10 | 145 ms |
| `002f7f8`, #104 (plano de control) | 279.406 | 0,806 | 10/10 | 156 ms |
| v0.3.0-alpha.10 (tras #112) | 288.850 | 0,812 | 10/10 | 145 ms |

Con `four-burst-mcp` (cuatro productores y un lector MCP): `4f99571` 0,982; #76 0,875; alpha.10 0,849. **La caída entera es de #76**;
desde ahí la razón se queda entre 0,81 y 0,86 sin tendencia, así que ni #91, ni #104, ni #112 añaden nada que se distinga del ruido.

Tiempo por etapa de los mismos 50.000 eventos, un hilo, sin `fsync`, mejor de 40 pasadas (prueba ignorada `ingest_stages`):

| etapa | alpha.10 | ahora |
|---|---:|---:|
| gzip y JSONL → bloque Raw | 82,6 ms | 22,1 ms |
| leer y validar el bloque Raw | 4,5 ms | 3,9 ms |
| códec Contextual (de #76) | 15,7 ms | 6,7 ms |
| DEFLATE nivel 2 y sumas | 4,4 ms | 4,2 ms |
| índice por bloque (de #76) | 8,9 ms | 4,0 ms |

Qué cambió, con **los mismos bytes** en disco (bloques, catálogo e índices idénticos a los de alpha.10 al importar 100.000 eventos de
`workload.py` y el conjunto golden 0.3):

- el índice deja de reunir los valores de un atributo cuando ya no caben en el filtro del bloque (antes los reunía todos para
  descartarlos después) y no repite el trabajo si un registro repite el valor del anterior;
- el códec busca cada texto en la tabla una vez, no dos, y valida UTF-8 una vez por lectura;
- los registros JSONL corrientes se codifican sin construir un `serde_json::Value`; los que tienen algo poco común (exponentes,
  excepciones, miembros repetidos o desconocidos) siguen el camino de siempre. Una prueba y el objetivo de fuzzing `jsonl` exigen que
  los dos caminos den los mismos bytes o el mismo error.

Antes y después (mediana de 10 rondas; entre paréntesis, la razón frente a alpha.5). En las 20 rondas alpha.10 fue el más lento de los
tres y la versión nueva la más rápida:

| | alpha.5 | alpha.10 | ahora |
|---|---:|---:|---:|
| `solo-burst`, eventos/s | 354.038 | 295.901 (0,835) | **543.685 (1,581)** |
| … CPU del servidor | 117 ms | 140 ms | 60 ms |
| `four-burst-mcp`, eventos/s | 868.149 | 761.634 (0,865) | **1.210.368 (1,391)** |
| … CPU del servidor | 482 ms | 572 ms | 249 ms |

Otros programas del equipo reducían a ratos la CPU disponible a la mitad. Por eso una ronda de esta tabla solo cuenta si un bucle fijo
en las 4 CPU va, antes y después de ella, a menos de un 15 % de su velocidad normal; el criterio no mira los resultados (se
descartaron 5 de 25 rondas). Sin ese filtro las razones fueron 1,57 con un productor y 1,50 y 1,26 con cuatro; esos ensayos están
también en los datos (`ungated-*`).

No medido: Windows (no hay binario publicado del servidor antiguo y este equipo no puede enlazarlo), disco real, y registros con
excepción, que no toman el camino corto.

### Flush fuera del mutex (E-006)

8 productores, 150 lotes de 50 eventos cada uno, ACK `fsync`, 12 ensayos con el orden de los binarios alternado. Mediana y rango:

| Ubuntu WSL2 | eventos/s | flushes | p50 ms | p99 ms |
|---|---:|---:|---:|---:|
| base | 41.519 [30.147–43.893] | 397 | 7,5 | 24,4 [18,9–38,1] |
| final | 66.782 [62.120–67.910] | 301 | 5,2 | 9,9 [7,6–13,1] |
| final **sin** este cambio | 41.948 [28.980–44.547] | 429 | 7,5 | 21,4 [18,2–76,8] |
| final | 66.513 [64.584–68.265] | 301 | 5,3 | 10,3 [8,1–13,8] |

La mejora viene del flush fuera del mutex, no del resto de la rama. En el volumen Docker (5 ensayos, 8 × 40 lotes, orden fijo) hay
menos flushes (79–80 frente a 99–114), pero el rendimiento (1.066 frente a 878 de mediana) y el p99 **no son concluyentes**: el
disco varía más que el efecto. Falta Windows.

### Pasadas de indexación con pocos datos (CORE-07)

Lo que hace el servicio cada pocos segundos con un registro que crece. Mediana de cada pasada, 300 pasadas, Ubuntu WSL2 (ext4,
`fsync` de milisegundos). «Antes» sella un segmento por pasada; «después» continúa el anterior mientras no llegue a 256 KiB o 1 h.

| | 1 evento por pasada: antes | después | 500 eventos por pasada: antes | después |
|---|---:|---:|---:|---:|
| segmentos tras 300 pasadas | 300 | 1 | 300 | 6 |
| bytes en segmentos | 115.354 | 34.952 | 1.619.191 | 1.543.390 |
| pasada (p50) | 24,7 ms | 17,4 ms | 27,7 ms | 23,0 ms |
| pasada, último 10 % (p50) | 26,4 ms | 18,3 ms | 31,9 ms | 22,6 ms |
| consulta que lee el principio | 2,5 ms | 1,8 ms | 3,6 ms | 3,1 ms |
| consulta puntual por atributo | 3,0 ms | 2,8 ms | 4,1 ms | **5,7 ms** |

La consulta puntual empeora 1,6 ms con 500 eventos por pasada, porque el segmento abierto no tiene índice. Umbral elegido midiendo
(tmpfs, 500 eventos por pasada): 256 KiB, pasada de 6,9 ms y consulta de 5,5 ms; 1 MiB, 14,2 y 11,5 ms; 4 MiB, 25,4 y 35,1 ms. Los
bloques de una pasada siguen siendo pequeños hasta que la compactación los fusione (COMP-02).

## 4. Tamaño e índice

| | base | final |
|---|---:|---:|
| segmentos, 1 M | 54,18 B/evento | 40,38 B/evento (−25 %) |
| segmentos, 10 M | 54,25 B/evento | 40,41 B/evento |
| demo (8.042 eventos, con esquemas) | 304.159 B | 216.668 B (−29 %) |
| índice por bloque, 1 M / 10 M | — | 0,68 B/evento (1,7 % del segmento) |
| reconstruir el índice de 10 M | — | 4,9 s, un hilo |

Referencias con los mismos datos (100.000 eventos): JSONL 420 B/evento; JSONL + gzip-6, 47,3. zstd no estaba disponible. La misma
carga útil Contextual comprimida con zlib ocupa 35,1 (nivel 1) o 32,6 (nivel 6) B/evento frente a 40,1 con el nivel rápido de
`miniz_oxide`: hay un 12–19 % por ganar sin tocar el formato (COMP-03).

### Índice del segmento activo (INDEX-06)

El escritor ya construía el índice por bloque del segmento activo en memoria y solo lo escribía al sellar; hasta entonces cada
consulta leía todos sus bloques. Ahora los lectores lo comparten: la primera consulta lo analiza entero y las siguientes solo los
bloques añadidos desde la anterior. Un append deshecho (CORE-10) invalida la copia de los lectores.

`active_index_latency` (prueba ignorada), Linux en Docker, 2 CPU, `/dev/shm`, tres ejecuciones
([resultados](../../research/next-generation/results/active-index.jsonl)): 1 M de registros en 20.000 lotes de 50, todos en el
segmento activo (5,6 MB); una traza de 10 registros, el mejor de cinco intentos.

| | sin índice | con índice |
|---|---:|---:|
| tiempo | 134,6–136,9 ms | 3,37–3,48 ms (≈ 40×) |
| bloques leídos | 20.000 | 154 |
| bytes descomprimidos | 25,7 MB | 0,20 MB |

Mantenerlo al día cuesta 0,07 ms de mediana (máximo 0,16) por cada 1.000 appends. Si otro lector aún tiene la copia anterior, la
siguiente se clona primero: 0,94–1,19 ms con 20.000 bloques. Los 153 bloques de más son falsos positivos de los filtros mínimos de
bloques de 50 registros. No medido: ingesta con consultas concurrentes (el escritor solo toma un mutex sin contención por bloque).

### Nivel de DEFLATE en escritura (COMP-03, COMP-08)

Cada bloque de los almacenes recién importados, comprimido otra vez a cada nivel con `miniz_oxide` (el que ya usa el motor; sin
dependencia nueva), un hilo, mejor de tres pasadas; Loghub-2.0 tipado (14 conjuntos, 200.000 líneas cada uno) y la carga sintética de
1 M ([`level_stores.py`](../../research/next-generation/experiments/level_stores.py), prueba `level_curve`; datos en
[`results/deflate-levels.jsonl`](../../research/next-generation/results/deflate-levels.jsonl)):

| nivel | Loghub: tamaño frente a nivel 1 | tiempo de compresión | carga 1 M: tamaño | tiempo |
|---|---:|---:|---:|---:|
| 1 (antes, escritura) | — | 1× (362 MB/s) | — | 1× (280 MB/s) |
| **2 (ahora, escritura)** | **−11,3 %** | 1,49× | **−11,1 %** | 1,65× |
| 3 | −15,5 % | 2,09× | −16,3 % | 2,56× |
| 4 | −17,7 % | 2,31× | −17,3 % | 2,49× |
| 6 (compactación `balanced`) | −20,0 % | 5,19× | −18,3 % | 5,96× |
| 9 | −20,6 % | 13,7× | −18,4 % | 9,87× |

De punta a punta, con el mismo script y el mismo binario salvo el nivel (`import` de la carga de 1 M, cinco veces, 2 CPU):

| | nivel 1 | nivel 2 |
|---|---:|---:|
| CPU de usuario de `import` (mediana) | 3,57 s | 3,72 s (**+4,2 %**) |
| segmentos de la carga 1 M | 40,38 MB | 35,94 MB (−11,0 %) |
| Loghub recién escrito, total | 9,62 MB | 8,56 MB (−11,1 %) |
| Loghub recién escrito frente a JSONL + zstd-3 | **+10,6 %** | **−1,7 %** (menor en 9 de 14) |

El nivel 1 reproduce byte a byte los tamaños del informe de COMP-04. La compactación no cambia (ya usa el nivel de su política). El
nivel 3 ahorraría otro 5 % por unos 11 puntos más de CPU de importación: no compensa en caliente.

### Compactación de bloques pequeños (COMP-02)

Almacén de ingesta con lotes pequeños en dos ejecuciones del servidor, `compact --policy balanced`, tmpfs, 2 CPU, Debian 12. «Antes»
es `main` tras CORE-07. La exportación con las referencias resueltas es idéntica en el original y en los dos motores.

| | lotes de 1 (8.000 ev.): antes | después | lotes de 20 (160.000): antes | después | lotes de 500 (400.000): antes | después |
|---|---:|---:|---:|---:|---:|---:|
| bloques | 8.000 | 2 | 8.000 | 40 | 800 | 98 |
| B/evento en segmentos | 402,0 | 112,8 | 41,4 | 21,1 | 16,1 | 15,0 |
| índice por bloque, bytes | 376.082 | 1.869 | 709.414 | 35.865 | 131.014 | 89.424 |
| compactar | 378 ms | 100 ms | 1.364 ms | 1.055 ms | 2.068 ms | 2.149 ms |
| escaneo completo (p50) | 24,6 ms | 7,5 ms | 108,7 ms | 59,6 ms | 144,1 ms | 136,4 ms |
| búsqueda por traza (p50) | 9,7 ms | 4,8 ms | 9,9 ms | 5,0 ms | 2,7 ms | **3,3 ms** |
| búsqueda por atributo (p50) | 9,2 ms | 4,9 ms | 9,1 ms | 4,8 ms | 2,1 ms | **2,8 ms** |

El tiempo nuevo incluye releer y comparar cada registro antes de borrar los originales, que antes no se hacía. Con lotes de 500 las
búsquedas puntuales empeoran ~0,6 ms, porque decodifican un bloque mayor. En los lotes de 1 queda el coste de un contexto `ingest`
por lote (A-10), que la compactación conserva porque de él salen los cursores de deduplicación.

### Contextos `ingest` compactos (COMP-06)

Prueba ignorada `ingest_context_sizes`: 8.000 eventos con un productor, Linux en Docker, una ejecución (los tamaños son
deterministas). Formato 0.3 clásico → 0.4 compacto ([NG-0005](decisions/NG-0005-compact-ingest-contexts.md)).

| registros por lote | 1 | 5 | 20 | 100 |
|---|---:|---:|---:|---:|
| contexto por lote, escrito (B) | 91,7 → 30,0 | 91,7 → 30,0 | 91,7 → 29,9 | 91,8 → 31,0 |
| B/evento en segmentos sellados | 218,5 → 155,6 (−29 %) | 53,2 → 40,6 (−24 %) | 16,6 → 13,5 (−19 %) | 6,9 → 6,3 (−9 %) |
| contexto por lote tras compactar (B) | 2,6 → 1,4 | 2,9 → 1,6 | 3,5 → 1,9 | 6,5 → 3,0 |
| B/evento tras compactar | 9,19 → 6,88 (−25 %) | 5,04 → 4,54 (−10 %) | 4,27 → 4,13 (−3 %) | 4,33 → 4,27 (−1 %) |

El formato clásico ya quedaba por debajo de 10 B por lote tras compactar, porque DEFLATE comprime bien contextos casi iguales: la
mejora está en los segmentos sin compactar. Datos en `research/next-generation/results/ingest-contexts.jsonl`.

## 5. Corrección

- 8 pruebas diferenciales y de daño en `tests/block_index.rs`; 4 de ingesta y flush; 3 del directorio. Total del crate:
  ver IMPLEMENTATION-STATUS.
- Mutaciones de esta primera tanda: 16 de 16 detectadas; las de caída y reanudación elevan el total a 31 de 31, ejecutadas juntas; las 10 de compactación se detectan sobre su propio cambio ([`mutants.sh`](../../research/next-generation/experiments/mutants.sh)). En el camino
  sobrevivieron 6: cuatro eran huecos de las pruebas (cerrados), una era código innecesario (eliminado) y una descubrió un fallo
  real — el CRC del footer no identifica a un segmento, porque dos con distinto contenido pueden tener el mismo footer.
- Exportación JSONL idéntica byte a byte entre motores; lector independiente en Python sin incidencias sobre ficheros nuevos.

### Fuzzing (QA-01)

Seis objetivos de cargo-fuzz ([guía](../../tools/llog-scan-rust/fuzz/README.md)): segmento, bloque de registros, índice por
bloque, lote LLIB, documento JSONL y consulta. Las semillas pasan, con copias dañadas, en la CI de cada cambio.

En el equipo de referencia (Docker, ASan, un objetivo por CPU, 2–3 CPU ocupadas) hubo cinco caídas en 15–20 minutos, en cinco
objetivos y en tres CPU distintas: dos escrituras salvajes dentro de `fuzzer::MallocHook` de libFuzzer y tres saltos a direcciones
casi nulas. Ninguna se reproduce al repetir su entrada (tres veces cada una), el motor no tiene código `unsafe` en esos caminos y
la máquina se reinició sola durante la tanda. Se atribuyen a la inestabilidad conocida del equipo, no al motor, pero no cuentan
como horas limpias: la hora por objetivo se corre en GitHub Actions (`.github/workflows/fuzz.yml`, `workflow_dispatch`).

## 6. Investigación por MCP (MCP-04)

[`mcp_bench.py`](../../research/next-generation/experiments/mcp_bench.py): cuatro incidentes inyectados en una carga de fondo
determinista (cuatro servicios, ~0,5 % de peticiones fallidas), cada uno con su verdad conocida de dos elementos:

| incidente | pregunta (lo único que recibe la estrategia) | elementos |
|---|---|---|
| `order_failed` | el pedido N falló hacia las HH:MM | aviso de reintento; error con la excepción |
| `error_burst` | alerta de errores a las HH:MM | aviso `db.pool.exhausted` (la causa); un error de la ráfaga |
| `config_change` | desde las HH:MM hay más timeouts | evento INFO `config.changed` (la causa); un timeout posterior |
| `recent_crash` | el servicio acaba de caer | aviso de memoria; la caída |

Las estrategias son **guiones fijos, no un modelo de lenguaje**: miden lo que se lee (tokens ≈ bytes UTF-8 / 4, igual para
texto y JSON), cuántas llamadas y qué elementos llegan con su contenido. No miden el razonamiento. Las de texto leen el mismo
contenido escrito como log de aplicación (una línea por evento):

- `tail-200`; `grep-warn-error` (`grep -E ' (WARN|ERROR|FATAL) ' | tail -n 200`);
- `shell-router`, un usuario cuidadoso: `grep` del id y luego de su traza; o la ventana de −10 a +2 minutos, sus avisos y
  errores, y los nombres de evento más raros de la ventana (`uniq -c`); o los últimos 2.000 con avisos y errores.
- LatticeLog: `context-pack` (un paquete con el alcance de la pregunta); `scripted-tools` (buscar y seguir la traza, o grupos
  de error y un paquete con avisos antes del primero); `evidence-delta` (una cadena que estrecha y luego amplía, 16 KiB por
  llamada).

Totales de los cuatro incidentes (8 elementos). `avisos` es la fracción de pasos normales escritos como avisos ajenos
(ruido de fondo):

| eventos · avisos | tail-200 | grep-warn-error | shell-router | context-pack | scripted-tools | evidence-delta |
|---|---|---|---|---|---|---|
| 100 k · 0 | 2/8 · 43,7 k | 7/8 · 34,3 k | **8/8 · 8,0 k** | 7/8 · 25,4 k | 7/8 · 22,1 k | 8/8 · 34,7 k |
| 100 k · 2 % | 2/8 · 43,7 k | 3/8 · 43,5 k | **8/8 · 23,5 k** | 7/8 · 25,3 k | 6/8 · 28,8 k | 7/8 · 36,6 k |
| 1 M · 0 | 3/8 · 43,7 k | 3/8 · 57,4 k | **8/8 · 8,0 k** | 7/8 · 25,5 k | 7/8 · 21,9 k | 7/8 · 34,1 k |
| 1 M · 2 % | 3/8 · 43,9 k | 3/8 · 43,1 k | **8/8 · 24,7 k** | 7/8 · 25,3 k | 5/8 · 28,7 k | 7/8 · 36,8 k |

(elementos encontrados · tokens aproximados; por incidente y llamada en
[`results/mcp-bench-*.json`](../../research/next-generation/results))

- Frente a `tail` y `grep` de avisos, un paquete de contexto encuentra más (7/8 frente a 2–3/8; el `grep` iguala con 100 k
  sin avisos de fondo) con **26–56 % menos** tokens.
- Frente a un usuario cuidadoso de la shell **no gana**: este encuentra 8/8 siempre; con pocos avisos de fondo gasta un
  tercio (8,0 k frente a 25,4 k) y con ruido, lo mismo (24,7 k frente a 25,3 k).
- La causa INFO (`config.changed`) solo la encuentra la shell, por los nombres raros de la ventana; LatticeLog la entrega
  en 1 de 12 intentos, por azar del muestreo. No hay herramienta de eventos raros.
- Coste fijo de cada respuesta: 829 B del bloque `trust` en cada documento de evidencia, ~1,2 KB de `summary` y `coverage`
  en un paquete, y cada fila de la línea temporal repite la misma referencia en `ref` y `evidence_ref` (~55 B). Una fila
  ocupa unas tres veces su línea de texto.
- La cadena `evidence-delta` no repite eventos, pero llena su presupuesto en cada llamada: es la más cara.
- Límites: guiones y no agentes reales; una sola semilla; una carga sintética cuyo texto es fácil de filtrar con `grep`
  (ids únicos, nombres de evento estables). Con un modelo real, las llamadas extra y su contexto cambian las cuentas.

### Eventos raros (MCP-06)

`get_rare_events` (tipos de evento vistos como mucho 3 veces en el alcance, el primero de cada uno) seguido de un paquete
de 16 KiB: estrategia `rare-then-pack`, mismas cargas, binario con MCP-06
([`results/mcp-bench-rare-*.json`](../../research/next-generation/results)):

| eventos · avisos · únicos/min | shell-router | context-pack | rare-then-pack |
|---|---|---|---|
| 100 k · 0 · 0 | 8/8 · 8,0 k | 7/8 · 25,4 k | 8/8 · 16,1 k |
| 100 k · 2 % · 0 | 8/8 · 23,5 k | 7/8 · 25,3 k | 8/8 · 16,3 k |
| 1 M · 0 · 0 | 8/8 · 8,0 k | 7/8 · 25,5 k | 8/8 · 15,8 k |
| 1 M · 2 % · 0 | 8/8 · 24,7 k | 7/8 · 25,3 k | **8/8 · 16,0 k** |
| 1 M · 2 % · 3 | 8/8 · 25,3 k | 7/8 · 25,4 k | **8/8 · 17,2 k** |
| 1 M · 2 % · 30 | 7/8 · 28,5 k | 7/8 · 25,5 k | 7/8 · 17,2 k |

`únicos/min` añade eventos de fondo ajenos con un nombre nuevo cada uno (la cola larga de los logs reales).

- Encuentra la causa INFO que antes se perdía, y con avisos de fondo gasta **31–40 % menos** que la shell cuidadosa con
  los mismos aciertos. Sin ruido, la shell sigue gastando la mitad.
- Con 3 únicos por minuto (~36 en la ventana, más que los 10 que se piden) la causa sigue entrando porque, entre los de
  una sola aparición, va primero lo más grave y después lo más antiguo, y la causa está al principio de la ventana. Con
  30 por minuto se pierde, igual que en la shell: contar no distingue lo raro de lo relevante.
- Límites de §6, más uno: los nombres de evento de esta carga son estables; con mensajes libres sin nombre de evento, la
  rareza depende de la normalización del mensaje.

### Respuestas compactas (MCP-05)

Mismas estrategias con `compact: true` en todas las llamadas de LatticeLog
([`results/mcp-bench-compact-*.json`](../../research/next-generation/results)):

| eventos · avisos | context-pack | scripted-tools | evidence-delta | rare-then-pack | shell-router |
|---|---|---|---|---|---|
| 100 k · 0 | 7/8 · 20,2 k (−21 %) | 7/8 · 19,4 k (−13 %) | 8/8 · 31,5 k (−9 %) | 8/8 · 14,6 k (−9 %) | 8/8 · 8,0 k |
| 1 M · 0 | 7/8 · 20,2 k (−21 %) | 7/8 · 19,3 k (−12 %) | 7/8 · 32,0 k (−6 %) | 8/8 · 14,5 k (−8 %) | 8/8 · 8,0 k |
| 1 M · 2 % | 7/8 · 19,8 k (−22 %) | **7/8** · 25,9 k (−10 %) | 7/8 · 34,0 k (−8 %) | **8/8 · 14,4 k** (−10 %) | 8/8 · 24,7 k |

- Un paquete que no llena su presupuesto ocupa ~21 % menos; uno que lo llena ocupa casi lo mismo pero lleva más
  eventos (en `scripted-tools` con avisos de fondo, 7/8 en lugar de 5/8).
- `rare-then-pack` compacto: 8/8 con **41 % menos** tokens que la shell cuidadosa cuando hay avisos de fondo; sin ellos,
  la shell sigue gastando algo más de la mitad (8,0 k frente a 14,5 k).

## 7. Reproducir

```sh
python3 workload.py w1m.jsonl --records 1000000
python3 lab.py queries --build base=… --build final=… --data w1m.jsonl --work q
python3 lab.py append --server base=… --server final=… --work a --batches 8000
python3 lab.py open --server base=… --server final=… --data w1m.jsonl --work o
python3 lab.py refresh --build base=… --build final=… --data w1m.jsonl --work r
sh flush_trials.sh lab.py work out 12 base=… final=…
sh mutants.sh <repositorio> <temporal>
python3 ../../../scripts/benchmark-ingest.py --cli …/latticelog --server …/latticelog-server --producer …/ingest_bench --case solo-burst
python3 mcp_bench.py --binary …/latticelog --work b --records 1000000 --warn-rate 0.02 --out r.json
python3 mcp_bench.py --binary …/latticelog --work b --records 1000000 --warn-rate 0.02 --rare-rate 3 --strategies shell-router,rare-then-pack
python3 mcp_bench.py --binary …/latticelog --work b --records 1000000 --warn-rate 0.02 --compact --strategies context-pack,rare-then-pack
cargo test --release --features server-pilot --lib active_index_latency -- --ignored --nocapture
LATTICELOG_LEVEL_CURVE=$(python3 level_stores.py --zips …/loghub-2.0/zip --binary …/latticelog --work /dev/shm/levels) \n  cargo test --release --features server-pilot --lib level_curve -- --ignored --nocapture
```

## 8. Lo que falta medir

Windows; caché fría; 100 M; datos reales propios (Loghub-2.0 ya está: `reports/loghub2-native.md`); tiempos con zstd; memoria bajo
carga sostenida; comparación con otros sistemas (ninguna hecha); investigación por MCP con un modelo de lenguaje real (el banco usa guiones).
