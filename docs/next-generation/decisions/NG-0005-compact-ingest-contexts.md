# NG-0005 — Contextos `ingest` compactos, formato 0.4 · aceptada (2026-12-06)

Cada lote ingerido lleva un contexto `ingest` (productor de 16 bytes y primer número de secuencia del lote) del que salen los
cursores de deduplicación (A-10). En su forma clásica es un contexto Custom con dos campos de texto: unos 92 B por lote antes de
comprimir el bloque de catálogo. Con lotes de un registro, ese contexto pesa más que el propio evento.

**Forma nueva** (entrada de contexto de tipo 5, `specs/llog-format-v0.md` §5): una referencia a un contexto `ingest` anterior del
mismo segmento y la diferencia de su primer número de secuencia; si no hay anterior, el productor en binario y el número completo.
En memoria se expande al contexto clásico, así que cursores, exportación, consultas y reescrituras no cambian. Los lectores
comprueban que la referencia apunta a un contexto `ingest` válido y anterior; si no, el catálogo es corrupto.

**Medido** (`ingest_context_sizes`, prueba ignorada; 8.000 eventos, Linux en Docker; `research/next-generation/results/ingest-contexts.jsonl`):

| registros por lote | 1 | 5 | 20 | 100 |
|---|---:|---:|---:|---:|
| contexto por lote, escrito (B) | 91,7 → 30,0 | 91,7 → 30,0 | 91,7 → 29,9 | 91,8 → 31,0 |
| B/evento en segmentos sellados | 218,5 → 155,6 (−29 %) | 53,2 → 40,6 (−24 %) | 16,6 → 13,5 (−19 %) | 6,9 → 6,3 (−9 %) |
| contexto por lote tras compactar (B) | 2,6 → 1,4 | 2,9 → 1,6 | 3,5 → 1,9 | 6,5 → 3,0 |
| B/evento tras compactar | 9,19 → 6,88 (−25 %) | 5,04 → 4,54 (−10 %) | 4,27 → 4,13 (−3 %) | 4,33 → 4,27 (−1 %) |

**Hallazgo que acota la decisión:** el criterio de COMP-06 (≤ 10 B por lote en el catálogo) ya lo cumplía el formato clásico tras
compactar (2,6–6,5 B), porque DEFLATE comprime bien contextos casi iguales. La ganancia real está en los segmentos calientes, sin
compactar, y en lotes pequeños (el caso de los SDK con espera corta).

**Compatibilidad:** es el primer bit de `required_features` (cabecera, bytes 12–16) y sube `format_minor` a 4 solo en los segmentos
que lo usan. Los lectores anteriores ya rechazaban bits desconocidos, así que fallan limpiamente en lugar de leer mal; los segmentos
0.3 se siguen leyendo y escribiendo igual. Un almacén con segmentos 0.4 no se puede abrir con una versión anterior: va en el
CHANGELOG. Lector de referencia en Python y golden `tests/GoldenFiles/v0.4/` actualizados.

**Se acepta** porque reduce un 19–29 % el espacio en caliente con lotes de hasta 20 registros sin cambiar lo que ve ningún cliente.
No se midió la CPU de ingesta: el escritor hace una búsqueda en un `HashMap` por lote y escribe menos bytes, pero queda por
confirmar en la próxima medición de BIN-01.
