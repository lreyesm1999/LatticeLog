# LatticeLog lab (P02)

Goal: be able to refute or confirm any claimed improvement with reproducible experiments.

The lab (`research/LatticeLog.Lab`, a .NET program) was removed with the .NET implementation; it remains in git
history up to commit `c59fa10`. What stays here is the record of what it measured:

| piece | location |
|---|---|
| Results of the baseline, latency and Loghub-2.0 runs (CSV + Markdown per run) | `results/`, analysis in `../reports/baseline-v1.md`, `../reports/latency-v1.md` and `../reports/loghub2-v1.md` |
| Public dataset manifest (Loghub-2.0; local copies go in `data/`) | `dataset-manifest.yaml` |
| Related work | `papers.md` |

The lab had a deterministic generator of 8 workloads (HTTP/API, inventory, batch, IoT, queues, microservices, high
cardinality, adversarial) with incident *ground truth*; baselines (text, JSONL, JSONL+gzip, JSONL+zstd-3/19, JSONL+LZ4;
`.llog` raw/S/C ± DEFLATE) with round-trip verification by SHA-256 of the canonical JSONL; fixed queries (trace, errors,
event, 1 % window: indexed vs full scan vs JSONL+zstd); and a preliminary Lattice-P study (adaptive code lengths). To
rerun it, check out `c59fa10` and follow this file there.

Open: real anonymized datasets; 10M/100M sizes; a variable-rate replayer with producer latency; thermal control,
confidence intervals and cold cache; external AI-friendly evaluation (P02-T17, P12-T17), which needs an external model
and human review outside this repository.
