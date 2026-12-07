# Hoja de ruta del programa

Estado por tarea: [IMPLEMENTATION-STATUS.md](IMPLEMENTATION-STATUS.md). Solo una fase está activa a la vez.

| fase | título | estado | qué falta para pasar |
|---|---|---|---|
| 0 | Auditoría, línea base, investigación y plan | PASSED | — |
| I | LatticeCore | IMPLEMENTING | CORE-06 (bloqueada); medidas en Windows y en máquina estable. Hechas: CORE-01 a 05, 07 a 11 |
| III | LatticeIndex | VALIDATING | 100 M de eventos (10 M ya medido); texto (INDEX-05); planificador por carga (INDEX-04). Hecho: segmento activo (INDEX-06) |
| IV | LatticeCompress | VALIDATING | medidas en Windows; COMP-05 con un servicio real. Hechas: COMP-01 a 08 (recién escrito −1,7 % frente a JSONL + zstd-3; amplificación de compactación 15 → 3,6 en simulación; contextos `ingest` −29 % en caliente con lotes de 1, formato 0.4) |
| V | LatticeQuery | NOT_STARTED | perfil; dos fases; paralelismo |
| II | Escritura binaria nativa | RESEARCHING | perfil que demuestre que JSONL es el límite |
| IX | MCP de nueva generación | VALIDATING | medir con un modelo de lenguaje real (el banco usa guiones). Hechas: MCP-01 a 06 |
| VI | LatticeGraph | NOT_STARTED | |
| VII | LatticeDiff | NOT_STARTED | |
| VIII | LatticePattern | NOT_STARTED | solo eventos estructurados; sin plantillas de texto |
| X | Integraciones y paquetes | DEFERRED | decisiones del propietario |

## Objetivos experimentales

| objetivo propuesto | situación medida | juicio |
|---|---|---|
| Búsqueda puntual indexada < 5 ms | 1 M: atributo entero 3–6 ms, inexistente 2 ms, traza 13 ms | cerca; falta leer solo los bloques necesarios y aislar el arranque del proceso |
| Selectiva sobre 100 M < 100 ms | no medida | plausible: coste dominado por leer ~0,7 MB de índice por millón |
| 1 M eventos/s por nodo | ~260 k/s por núcleo de CPU de servidor (JSONL) | exige cambiar la entrada (fase II) y más de un núcleo |
| Tokens MCP −80 a −95 % | banco con guiones (MCP-04): −26 a −56 % frente a `tail`/`grep` de avisos, encontrando más; de igual a 3× **más** que una shell cuidadosa, que encuentra todo | **no se alcanza**. Con eventos raros (MCP-06): 8/8 con −63 % frente a `tail` y −31 a −40 % frente a la shell cuidadosa cuando hay avisos de fondo; sin ellos, la shell gasta la mitad. Con respuestas compactas (MCP-05): 8/8 con −41 % frente a la shell con avisos de fondo, 1,8× más sin ellos. Falta medir con un modelo real |
| 30–60 % menos que JSONL + zstd-3 | Loghub-2.0, compactado: **−11 %** en total, menor en 11 de 14 (de −34 % a +32 %); recién escrito, −1,7 % con nivel 2 (antes +11 %) | **no se alcanza**: solo HPC pasa del 30 %. Objetivo realista con DEFLATE y bloques de 4096: −15 a −20 % en total. Ver COMP-03 y COMP-08 |
| Reconstrucción exacta | idéntica byte a byte en las pruebas | mantener |
| Cero pérdida de confirmados | 0 perdidos y 0 repetidos al matar el servidor y la indexación (Linux), y en cortes simulados en cada byte | falta corte de luz real y Windows |
