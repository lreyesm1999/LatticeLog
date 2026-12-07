# Estado de implementación

Estados: `NOT_STARTED`, `RESEARCHING`, `EXPERIMENTAL`, `IMPLEMENTING`, `VALIDATING`, `PASSED`, `FAILED`, `DEFERRED`.
Prioridad P0–P3; complejidad S/M/L. Las cifras y sus condiciones están en [BENCHMARKS.md](BENCHMARKS.md).

## Hecho en esta rama

| id | tarea | prio · compl. | depende | riesgo principal | criterio y prueba | estado | resultado |
|---|---|---|---|---|---|---|---|
| CORE-01 | Publicación O(1) del segmento activo (`Log<T>`) | P0 · M | — | concurrencia | coste por lote constante; pruebas de copias y de hilos | PASSED | p50 final 6,68 → 0,37 ms; CPU 24 → 2 s |
| CORE-02 | Abrir desde los footers; checkpoint al sellar | P0 · M | — | R-04, R-05 | reinicio con y sin checkpoint, con segmento activo | PASSED | 452 → 1,5 ms por millón |
| CORE-03 | Pasada de indexación sin novedades | P0 · S | — | perder datos nuevos | línea incompleta, rotación y datos nuevos | PASSED | 403 → 1,6 ms por millón |
| CORE-04 | Backup con cursores no más nuevos que sus datos | P0 · S | CORE-02 | R-04 | orden de lectura; **sin prueba automática de la carrera** | VALIDATING | corregido |
| CORE-05 | Flush durable fuera del mutex, `fdatasync` | P0 · M | CORE-01 | confirmar o publicar de más | prueba de flush solapado, sellado y fallo; 2 mutaciones | VALIDATING | WSL2: +61 % y p99 24 → 10 ms; Docker no concluyente; falta Windows |
| INDEX-01 | Usar footer: bloom de segmento, eventos, servicios, copia de catálogo | P0 · S | — | R-01 | oráculo | PASSED | 383 → 1,9 ms |
| INDEX-02 | Índice por bloque `.lidx` v1 y planificador por presupuesto | P0 · L | INDEX-01 | R-01..03, R-13 | oráculo aleatorio, daño, ajenos, golden, mutaciones | VALIDATING | 10 M: traza 4.044 → 11,6 ms; 1,7 % de espacio. Falta 100 M |
| INDEX-03 | `pruned_by`, bytes leídos y `--explain` por condición | P1 · S | INDEX-02 | — | pruebas de motivos | PASSED | en la respuesta JSON |
| QUERY-01 | `stats` por evento y nivel desde metadatos | P1 · S | INDEX-01 | cuentas distintas | igual que el escaneo | PASSED | 394 → 1,9 ms |
| COMP-01 | Escritor Contextual nativo | P0 · M | — | pérdida de datos | exportación idéntica, golden, compactación, lector Python, 3 mutaciones | PASSED | −25 % (−29 % demo); lecturas completas ~27–37 % más rápidas; **+15 % de CPU de ingesta** (NG-0003) |
| COMP-02 | La compactación fusiona bloques y compara cada registro antes de confirmar | P1 · M | COMP-01 | copia infiel; rastro de lo borrado; recompactar sin fin | todos los tipos y códecs, varios segmentos, borrado sin rastro, deduplicación; 10 mutaciones | PASSED | lotes de 1: 402 → 113 B/evento; sin pasar por JSON |
| COMP-04 | Loghub-2.0 con el motor nativo | P0 · M | COMP-02 | comparar contenidos distintos | entrada idéntica al informe .NET, reconstrucción exacta 14/14 | PASSED | compactado: −11 % frente a JSONL + zstd-3, −48 % frente a CSV + zstd-3. Las 8 cargas sintéticas **no** se repiten: su generador se fue con .NET |
| COMP-07 | Copia del catálogo del pie comprimida | P1 · S | COMP-04 | lectores antiguos | el formato 0.2 ya la define; mutación | PASSED (Linux) | hasta −15 % con muchas plantillas |
| LAB-01 | Laboratorio de caja negra y carga determinista | P0 · M | — | — | compara resultados antes que tiempos | PASSED | `lab.py`, `workload.py`, `flush_trials.sh`, `mutants.sh` |
| CORE-07 | Las pasadas de indexación continúan un segmento en vez de sellar uno cada vez | P1 · M | CORE-03, 08 | ocultar eventos al sellar; leer un segmento a medias | continuar, cortar en cada byte, sellar después, footer perdido; 8 mutaciones | PASSED | 300 pasadas: 300 → 1 segmentos (6 con 500 eventos por pasada) |
| CORE-08 | Caídas: procesos muertos de verdad y cortes simulados | P0 · M | CORE-02, 05 | datos confirmados que no vuelven | 0 confirmados perdidos, 0 duplicados; cortes en cada byte, ceros, basura, sellado interrumpido; mutaciones | PASSED | encontró y corrigió CORE-09 |
| CORE-09 | Abrir tras un corte de luz con cabecera o cola a medias | P0 · M | CORE-08 | tomar corrupción por cola rota | no se aparta nada si después hay un bloque completo | PASSED | antes el almacén no abría |
| RES-01 | Estado del arte con fuentes | P0 · L | — | — | fuentes abiertas, `UNVERIFIED` marcado | PASSED | `engines.md`, `publications.md` |

## Siguiente (orden propuesto)

| id | tarea | prio · compl. | depende | criterio de aceptación | estado |
|---|---|---|---|---|---|
| CORE-06 | Repetir las medidas en Windows y 10+ ensayos del group commit | P0 · S | CORE-05 | sin regresión > 10 % o decisión escrita | NOT_STARTED — bloqueada: el equipo no puede enlazar el servidor de Windows y el CI solo publica el CLI |
| CORE-10 | Tras un append fallido (disco lleno), que ya corta el bloque a medias, el escritor puede continuar sin reiniciar | P1 · M | CORE-08 | disco lleno simulado; el escritor vuelve al liberar espacio | PASSED (Linux) | Un append que falla al escribir se deshace: entradas de catálogo, referencias, índice de bloques y bytes del archivo. El escritor sigue y el mismo lote entra al reintentarlo, sin huecos ni duplicados. La prueba corta la escritura en 11 puntos (catálogo, bloque, entre bloques), verifica los segmentos y compara cada registro y su atributo. Quitar la vuelta atrás del catálogo la hace fallar. Un `fsync` fallido sigue deteniendo al escritor: tras él no se sabe qué guarda el archivo |
| CORE-11 | Reparación asistida cuando hay daño seguido de bloques completos | P1 · M | CORE-09 | `repair` muestra qué se pierde y pide confirmación | PASSED (Linux) | `repair` sin `--confirm` no cambia nada: lista los bloques que se quedan y los tramos que se pierden, las secuencias que faltan y los registros perdidos (exactos, o «al menos» cuando un tramo ilegible no lo dice), y sale con 3. Con `--confirm` se quedan los bloques legibles tal cual, con su número de secuencia, y el original va a `recovered/`. Un bloque posterior a entradas de catálogo perdidas solo se queda si no las necesita: quitar esa regla hace que se quede uno con el servicio equivocado, y la prueba falla. Un lote perdido más antiguo que uno conservado del mismo productor no vuelve al reenviarlo |
| COMP-05 | Compactación por niveles: hoy el mantenimiento reescribe hasta 256 MB para absorber segmentos pequeños | P1 · M | COMP-02 | amplificación de escritura medida y acotada | NOT_STARTED |
| COMP-06 | Contextos `ingest`: uno por lote, también tras compactar | P1 · M | COMP-02 | ≤ 10 B por lote en el catálogo; cursores idénticos | NOT_STARTED |
| COMP-03 | Nivel o implementación de DEFLATE por temperatura | P1 · S | COMP-01 | curva CPU/tamaño; sin dependencia `unsafe` nueva | PASSED (Linux) | Curva de los niveles 1–9 de `miniz_oxide` sobre Loghub y la carga sintética. Escritura en nivel 2: −11 % de tamaño por +4,2 % de CPU de importación; compactación sin cambios (nivel de su política). Sin dependencia nueva |
| COMP-08 | Tamaño recién escrito: +11 % frente a JSONL + zstd-3 | P1 · M | COMP-04, COMP-03 | ≤ 0 % sin más de un 10 % de CPU | PASSED (Linux) | Con COMP-03: Loghub recién escrito pasa de +10,6 % a **−1,7 %** frente a JSONL + zstd-3 (menor en 9 de 14) con +4,2 % de CPU de importación. Sigue mayor en Hadoop, Linux, Mac, Spark y Thunderbird. Falta medirlo en Windows y en la ingesta por red con lotes pequeños |
| QUERY-02 | Perfil de lectura y dos fases (campos fijos, después materializar) | P1 · L | — | ≥ 1,5× en escaneos densos, oráculo | NOT_STARTED |
| QUERY-03 | Escaneo paralelo con presupuesto de CPU | P1 · M | — | orden y cursores idénticos; ingesta p99 sin regresión | NOT_STARTED |
| INDEX-04 | Planificador con historial de consultas | P2 · L | INDEX-02 | gana al presupuesto fijo en una carga real | NOT_STARTED |
| INDEX-05 | `CONTAINS`: filtro de n-gramas por bloque | P1 · L | INDEX-02 | ≤ 5 % de espacio y ≥ 80 % de bloques descartados en términos raros; plegado no más fino que el predicado | RESEARCHING |
| INDEX-06 | Índice del segmento activo | P2 · M | INDEX-02 | consultas recientes sin escanear | NOT_STARTED |
| QA-01 | cargo-fuzz sobre footer, bloque, `.lidx`, LLIB y lenguaje de consulta | P0 · M | — | 1 h por objetivo sin fallos; corpus en el repositorio | NOT_STARTED |
| QA-02 | Comparar la copia del catálogo con sus bloques en `verify` (formato §3.6) | P2 · S | — | golden con bit cambiado | PASSED (Linux) | `CatalogMismatch` (bloque Context cambiado con sus CRC rehechos) y `CorruptCatalogBlock` (CRC roto), sin registros perdidos, en el almacén y en un fichero suelto (`tests/catalog_copy.rs`). Encontró dos fallos: un escaneo completo de un segmento sellado no usaba la copia, y un bloque de catálogo dañado ocultaba el segmento entero a `verify`; y los avisos escribían el nombre del fichero como `{"Unix": [bytes]}` |
| MCP-01 | MCP 2026-07-28 sin sesión, con compatibilidad anterior | P0 · M | — | prueba de ambas versiones | PASSED (Linux) | las dos eras en un proceso; `server/discover`, `resultType`, `ttlMs`/`cacheScope`, −32022. Sin suite oficial de conformidad; sin suscripciones (`listChanged` es falso) |
| MCP-02 | `explain_query_cost` y `get_evidence_delta` (estado en el token) | P1 · M | MCP-01 | nunca reenvía un `ref`; presupuesto acumulado | PASSED (Linux) | una cadena entrega los 600 eventos una vez cada uno sin pasar del total; el coste coincide bloque a bloque con lo que lee la consulta en 6 filtros. Los grupos pueden volver a citar un `ref` entregado; ventana de 10 000 candidatos por alcance |
| MCP-03 | Corpus de inyección (LogJack) como regresión | P1 · S | — | ningún texto de log fuera de campos no confiables | PASSED (Linux) | corpus propio de 26 textos por los tipos de LogJack y AIOpsDoom, en todos los campos y por todas las herramientas MCP. Encontró 18 rutas con texto de log sin declarar y dos desempates por huella que dejaban a un mensaje sacar a otro de los grupos principales o quitarle el presupuesto del paquete de contexto; corregidos, y la prueba falla sin el arreglo |
| MCP-04 | Banco de investigación: tokens, llamadas y aciertos por incidente | P0 · L | — | verdad conocida de la carga sintética | PASSED (Linux) | 4 incidentes, 6 estrategias, 100 k y 1 M eventos, con y sin avisos de fondo (BENCHMARKS §6). Un paquete encuentra 7/8 con 26–56 % menos tokens que `tail`/`grep`; una shell cuidadosa encuentra 8/8 con 1 a 3 veces menos. **El objetivo −80/−95 % no se alcanza.** Guiones, no un modelo |
| MCP-05 | Respuestas compactas: sin `ref` duplicado, `trust` una vez por sesión o por referencia, filas cortas | P1 · M | MCP-04 | menos bytes por elemento encontrado en el banco, mismos aciertos | PASSED (Linux) | `compact: true`, opcional (sin él, las respuestas no cambian): prefijo de referencia una vez, sin campos repetidos, `trust` con las rutas presentes. En el banco, −6 a −22 % de tokens con los mismos o más aciertos (5/8 → 7/8 en un caso). `trust` sigue en cada respuesta: quitarlo exigiría que el cliente lo recuerde |
| MCP-06 | Eventos raros de una ventana (nombres o formas poco frecuentes, deterministas) | P1 · M | MCP-04 | `config_change` del banco encontrado sin azar | PASSED (Linux) | `get_rare_events`; en el banco, `rare-then-pack` encuentra 8/8 con 15,8–17,2 k tokens en todas las cargas salvo 30 eventos únicos por minuto (7/8, como la shell); con avisos de fondo, 31–40 % menos que la shell cuidadosa. Desempate: más grave, después más antiguo; no distingue raro de relevante |
| GRAPH-01 | Aristas observadas por segmento (CSR derivado) y recorrido acotado | P1 · L | INDEX-02 | clases de relación explícitas, evidencia por arista | NOT_STARTED |
| DIFF-01 | Normalización versionada y primera divergencia entre dos trazas | P1 · L | GRAPH-01 | determinista; casos con relojes y trazas incompletas | NOT_STARTED |
| PAT-01 | Grafo de sucesión directa por operación y su comparación | P2 · L | DIFF-01 | cambio A→F detectado y cuantificado con ejemplos | NOT_STARTED |
| BIN-01 | Perfil de la ingesta JSONL y prueba de LLIB binario | P1 · M | — | ≥ 2× menos CPU por evento o se descarta | RESEARCHING |
| PKG-01 | Paquetes en registros | P2 · M | decisión del propietario | | DEFERRED |

## Pendiente del propietario

- Alcance de LatticePattern: por ahora solo eventos estructurados, sin minería de plantillas de texto.
- Publicación de paquetes (PKG-01) y medidas en una máquina estable.
