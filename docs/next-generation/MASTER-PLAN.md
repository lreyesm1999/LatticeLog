# Plan maestro — motor de inteligencia de eventos

Objetivo: un motor local, abierto y verificable que permita a una persona o a un agente averiguar **qué hizo un sistema, qué
cambió y con qué evidencia**, leyendo lo mínimo. No compite en ser un almacén distribuido ni un SQL general.

La autoridad sobre el estado de las fases P00–P28 sigue siendo [`ROADMAP.md`](../../ROADMAP.md). Este programa tiene sus propias
tareas en [IMPLEMENTATION-STATUS.md](IMPLEMENTATION-STATUS.md).

## Reglas

1. Nada entra en el motor sin: hipótesis, línea base, oráculo exhaustivo, coste medido y decisión escrita.
2. Los índices y las cachés solo ahorran trabajo. Borrarlos o dañarlos no puede cambiar un resultado.
3. El formato cambia lo último. Antes: usar lo que ya define, después ficheros derivados, después una extensión compatible.
4. Los resultados negativos se conservan en `research/next-generation/failed-experiments/`.
5. Ninguna cifra sin su carga, máquina y condiciones; ninguna comparación entre garantías distintas.
6. Una correlación no se presenta como causa. No hay diagnóstico automático.

## Orden revisado, y por qué difiere del propuesto

| orden | trabajo | razón |
|---:|---|---|
| 1 | **Recuperar lo que el motor ya prometía** (I, III, IV parcial) | La auditoría encontró índices escritos y no leídos, un códec definido y no emitido y tres costes proporcionales al historial. Más ganancia y menos riesgo que cualquier función nueva |
| 2 | **Índice por bloque** (III) | Sin él, grafo, diff y MCP incremental son escaneos |
| 3 | **Durabilidad y camino de escritura** (I, II) | `fsync` fuera del mutex, `fdatasync`, agrupación de pasadas; después decidir si el binario nativo compensa |
| 4 | **Consulta**: dos fases, escaneo paralelo, `CONTAINS` (V) | Es lo que queda lento tras el índice |
| 5 | **MCP 2026-07-28 y entrega incremental** (IX) | Norma nueva e incompatible; el diferencial de producto llega por aquí |
| 6 | **LatticeGraph** (VI) | Necesita el índice por traza y operación del punto 2 |
| 7 | **LatticeDiff** (VII) | Usa secuencias y aristas del punto 6 |
| 8 | **LatticePattern** (VIII) | Usa las secuencias normalizadas del punto 7 |
| 9 | **Compresión por tipos** (IV) | El diseño columnar no mejoró al Contextual (E-004); queda el delta/bit-packing de numéricos y las políticas por temperatura |
| 10 | **Publicación de paquetes** (X) | Depende de decisiones del propietario |

La fase II (escritura binaria) baja: hoy la ingesta está limitada por `fsync` (3,5 s de CPU en 33 s de reloj), no por JSONL. Se
decidirá con un perfil, no por principio.

## Criterios de paso

Una fase pasa cuando (a) sus pruebas diferenciales están en CI, (b) las mutaciones relevantes mueren, (c) no hay regresión
mayor del 10 % en ingesta o tamaño sin decisión escrita, (d) los lectores 0.1–0.3 y el lector independiente en Python siguen
leyendo, y (e) la especificación describe lo que hace el código.
