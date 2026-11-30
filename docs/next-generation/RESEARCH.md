# Investigación — síntesis

Fichas completas, con fuentes abiertas, licencias, evidencia y lo no verificado:
[engines.md](../../research/next-generation/papers/engines.md) (motores, formatos, durabilidad) y
[publications.md](../../research/next-generation/papers/publications.md) (publicaciones 2021–2026).
Nada de esas fuentes se ha reproducido aquí; las cifras de terceros no son objetivos de LatticeLog.

## Lo que cambió el plan

| conclusión | consecuencia |
|---|---|
| El bloom por segmento era demasiado grueso incluso en .NET (25 bloques decodificados por traza) | índice por bloque (hecho) |
| Los filtros compactos (fuse, ribbon) no compensan con ~4.000 claves por bloque | bloom clásico |
| Grafana retiró los bloom de Loki; ClickHouse paga ~26 % por su índice invertido | claves exactas; texto libre solo con filtro acotado y medido |
| COPR (arXiv 2402.18355): filtro de n-gramas por bloque al sellar, con postfiltro exacto | INDEX-05; el plegado debe ser igual o más grueso que el del predicado |
| DataFusion mantiene apagado el filtrado tardío por defecto | QUERY-02 exige perfil previo |
| En nuestra línea base, zstd-3 no gana siempre a gzip; los codificadores zstd en Rust puro son inmaduros o muy `unsafe` | no cambiar de códec de compresión ahora |
| DeLog: más precisión de plantillas no da mejor ratio | no comprar plantillas para ahorrar espacio |
| `sync_data` equivale a `sync_all` en Windows; en NTFS extender un fichero es síncrono | CORE-06 solo en Linux; nada de I/O solapado en Windows para el append |
| Preasignar visible rompe los lectores 0.3 y no siempre acelera | descartado |
| La prueba propia de group commit no es concluyente (el mismo binario varía de 52 a 3.576 ms de p95) | repetir con ≥ 10 repeticiones (CORE-05) |
| MCP 2026-07-28 elimina sesiones e `initialize` | el estado va en el token (MCP-01) |
| Reglas simples igualan o superan a la RCA automática en bancos públicos; 11 métodos medios en 0,21 Top@1 en uno más difícil | ninguna causa raíz automática |
| ACT y trabajos de *log differencing*: comparar por pares da falsas alarmas | diff por conjuntos |
| LogDx-CI: un grep determinista con cola rinde casi como un resumen LLM | evaluar llamadas de recuperación y errores con confianza, no solo tokens |

## Rechazado por ahora

Tantivy, DataFusion o Arrow como dependencias; Roaring (conjuntos de ≤ miles de bloques caben en mapas simples); zstd *seekable*;
*database cracking*; índices aprendidos; t-digest (depende del orden); grafos dinámicos (3–11× la memoria de CSR); aristas
inferidas estadísticamente como si fueran relaciones; detección de anomalías por modelos de secuencia; PM4Py (AGPL).

Las correcciones a `research/papers.md` (nunca verificado) están en publications.md §1.
