# Resultados negativos y no concluyentes

| id | hipótesis | resultado | decisión |
|---|---|---|---|
| E-004 | Un bloque columnar por campo ocupa menos que el códec Contextual | Falso en la carga sintética: 34,6 frente a 32,0 B/evento a nivel 6, y peor a todos los niveles (`experiments/columnar_estimate.py`, `results/columnar-estimate-100k.json`) | no se prototipa; criterio de reapertura en NG-0002 |
| E-005 | Ordenar el diccionario por frecuencia reduce el tamaño frente al orden de aparición | Indiferente: 4,042 frente a 4,028 MB (ejecución única, 100.000 eventos) | se mantiene frecuencia (referencias más cortas); sin efecto medible |
| E-006a | El flush fuera del mutex mejora rendimiento y p99 en un disco con `fsync` de ~0,2 s | No concluyente (5 ensayos, orden fijo, `results/flush-docker/`): 25 % menos flushes, p99 dentro del ruido y mediana de eventos/s menor | aceptado por el resultado en Ubuntu WSL2 (NG-0004); repetir en disco lento con ≥ 10 ensayos alternados |
| E-007 | Hay que ensanchar los rangos numéricos por encima de 2^53 para no perder coincidencias | Falso: redondear a f64 es monótono y las cotas son inclusivas. Lo señaló una mutación que sobrevivía | código eliminado |
| E-009 | Dejar abierto un segmento mayor (1 o 4 MiB) entre pasadas ahorra más | Falso: cada pasada y cada lector lo releen. Con 500 eventos por pasada, 14 y 25 ms por pasada frente a 6,9 con 256 KiB (`results/trickle-thresholds-500.json`) | 256 KiB |
| E-010 | Las herramientas MCP reducen 80–95 % los tokens de una investigación | Falso frente a una shell cuidadosa (`grep` del id o de la ventana y nombres raros): encuentra 8/8 con 1 a 3 veces menos tokens que el mejor guion de LatticeLog (7/8). Cierto solo frente a `tail`/`grep` de avisos, y en un 26–56 % (`experiments/mcp_bench.py`, `results/mcp-bench-*.json`) | eventos raros (MCP-06) y respuestas compactas (MCP-05), medidos: 8/8 y 41 % menos que la shell con avisos de fondo; sin ellos, 1,8 veces más. El −80/−95 % sigue sin alcanzarse |
| E-008 | El CRC del footer identifica un segmento | Falso: dos segmentos con valores distintos pueden tener el mismo footer, y un índice ajeno ocultaba un evento | el índice se liga también a la hora de creación (`specs/block-index-v1.md`) |

## Lattice-P

El estudio preliminar del motor .NET retirado estimó un ahorro optimista de hasta 0,6 % respecto a Lattice-S + DEFLATE
en ocho cargas sintéticas. Los residuos numéricos y los datos reales quedaron fuera de la prueba. Se descartó el
predictor: el margen no justificaba el coste de CPU, estado ni puntos de control. Se conservan los códecs S y C.
[Revisión histórica P09](https://github.com/lreyesm1999/LatticeLog/blob/6aaaab0/docs/decisions/PHASE-09-REVIEW.md).
