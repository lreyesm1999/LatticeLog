# Laboratorio del programa de nueva generación

| carpeta | contenido |
|---|---|
| `papers/` | investigación con fuentes: `engines.md`, `publications.md` |
| `experiments/` | `workload.py` (carga determinista), `lab.py` (comparación de binarios), `flush_trials.sh`, `columnar_estimate.py`, `mutants.sh`, `mcp_bench.py` (banco de investigación por MCP) |
| `results/` | JSON de cada ejecución citada en `docs/next-generation/BENCHMARKS.md` |
| `failed-experiments/` | resultados negativos, con su motivo |

Las decisiones están en `docs/next-generation/decisions/`. Los datos de trabajo se generan; no se guardan en el repositorio.
Un experimento necesita hipótesis, referencia, candidato, datos, máquina, método, resultado, límites y decisión.
