# Loghub-2.0 with the native engine (COMP-04)

Date: 2026-12-01 · [`loghub.py`](../research/next-generation/experiments/loghub.py) with `--lines 200000` · raw data:
[`loghub2-native-footer.csv`](../research/next-generation/results/loghub2-native-footer.csv) (this report) and
[`loghub2-native-main.csv`](../research/next-generation/results/loghub2-native-main.csv) (the same before the footer
change of §4). It repeats a [historical Loghub-2.0 run](https://github.com/lreyesm1999/LatticeLog/blob/6aaaab0/reports/loghub2-v1.md)
with the retired .NET engine.

**Data**: Loghub-2.0 (Zenodo 8275861, CC-BY-4.0; Jiang et al., ISSTA 2024), 14 datasets, the first 200,000 lines of each
(2,051,799 lines, 290 MB), read from the zips. The line counts, text bytes, CSV bytes and template counts are **identical**
to the earlier report's on the 14 datasets.

**Machine**: Linux (Ubuntu 24.04 container on WSL2), 2 CPUs of an i9-14900KF, engine built in Debian 12 with Rust 1.100.0,
zstd CLI 1.5.5 (the earlier report used another zstd build; CSV + zstd-3 differs by at most 0.7 %). Size only: no times
were measured. The machine is unstable: one run stopped with an internal Python error and was resumed. Every size that does
not depend on the engine is equal in the two complete runs.

## 1. What is compared

1. **Typed**: every row of Loghub's structured CSV is a typed event; its template is the event and the values of its
   wildcards are the attributes. The templates are the ones Loghub annotates, so this approximates an application that
   logs typed events, not a log parser. Every `Content` is rebuilt from template and values (0 mismatches, 0 rows that do
   not fit), and the store is exported and compared record by record, as written and compacted (**14/14 exact**).
   Compared with the same CSV, and with the same events as plain JSON lines (level, service, event id and attributes;
   **without** the template text).
2. **Byte-exact text**: every raw line, exported and compared byte by byte (**14/14 identical**), against zstd.

`.llog` is measured as the import writes it and after `compact --policy balanced`, what the service's maintenance uses.
The optional block index (0.34 MB in total, 3.5 %) is not included.

## 2. Typed events (MB = 10⁶ bytes)

| dataset | lines | CSV+zstd-3 | CSV+zstd-19 | JSONL+zstd-3 | written | compacted | vs CSV zstd-3 | vs CSV zstd-19 | vs JSONL zstd-3 | text vs zstd-3 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Apache | 51,978 | 0.30 | 0.20 | 0.16 | 0.15 | 0.11 | −62 % | −44 % | −27 % | +42 % |
| BGL | 200,000 | 0.90 | 0.57 | 0.39 | 0.36 | 0.34 | −62 % | −41 % | −14 % | −15 % |
| HDFS | 200,000 | 2.67 | 1.77 | 2.10 | 2.17 | 1.75 | −34 % | −1 % | −17 % | +9 % |
| HPC | 200,000 | 0.53 | 0.42 | 0.23 | 0.22 | 0.15 | −72 % | −65 % | −34 % | +1 % |
| Hadoop | 179,993 | 1.34 | 0.80 | 0.64 | 0.95 | 0.78 | −42 % | −3 % | **+22 %** | +64 % |
| HealthApp | 200,000 | 1.69 | 0.93 | 0.97 | 1.02 | 0.85 | −49 % | −8 % | −12 % | +7 % |
| Linux | 23,921 | 0.15 | 0.10 | 0.07 | 0.10 | 0.09 | −40 % | −13 % | **+32 %** | +48 % |
| Mac | 100,314 | 0.96 | 0.63 | 0.53 | 0.74 | 0.59 | −38 % | −6 % | **+12 %** | +82 % |
| OpenSSH | 200,000 | 1.00 | 0.64 | 0.44 | 0.37 | 0.31 | −69 % | −52 % | −29 % | +0 % |
| OpenStack | 200,000 | 2.02 | 1.34 | 1.28 | 1.33 | 1.03 | −49 % | −23 % | −19 % | +11 % |
| Proxifier | 21,320 | 0.21 | 0.14 | 0.16 | 0.14 | 0.11 | −47 % | −22 % | −29 % | +5 % |
| Spark | 200,000 | 1.73 | 1.06 | 1.04 | 1.18 | 0.97 | −44 % | −9 % | −7 % | +8 % |
| Thunderbird | 200,000 | 1.13 | 0.81 | 0.57 | 0.73 | 0.55 | −51 % | −32 % | −4 % | +37 % |
| Zookeeper | 74,273 | 0.31 | 0.22 | 0.14 | 0.17 | 0.12 | −61 % | −44 % | −15 % | +23 % |
| **total** | 2,051,799 | 14.95 | 9.64 | 8.70 | 9.62 | 7.76 | **−48 %** | **−20 %** | **−11 %** | **+15 %** |

Totals of `.llog` against each baseline:

| | CSV+zstd-3 | CSV+zstd-19 | JSONL+gzip-6 | JSONL+zstd-3 | JSONL+zstd-19 | text: zstd-3 | text: zstd-19 |
|---|---:|---:|---:|---:|---:|---:|---:|
| as written | −36 % | −0.2 % | +1 % | **+11 %** | +81 % | +72 % | +173 % |
| compacted | −48 % | −20 % | −19 % | −11 % | **+46 %** | +15 % | +83 % |

## 3. An honest reading

- **Compacted typed events are smaller than JSONL + zstd-3 on 11 of 14 datasets (−11 % in total).** The target of the
  next-generation brief, 30–60 % less, is **not met**: only HPC passes 30 %, and Hadoop, Linux and Mac are larger.
- **As written, before any compaction, they are 11 % larger than JSONL + zstd-3.**
- The CSV comparison is the easy one: each row repeats the content and its template. It is kept because the earlier
  report used it. Against JSONL, the fair one, `.llog` also stores the template texts once, which the JSON lines leave out.
- zstd-19 is out of reach on JSONL (+46 %). It compresses whole files; `.llog` blocks hold 4,096 records, so that a query
  can read one, and use DEFLATE.
- Text is still larger than zstd-3 (+15 %), much less than in the .NET report (+83 %). Blocks of 4,096 lines and a
  block dictionary are the likely reasons; they were not separated. Text sizes vary by about 0.1 % between runs, because
  an imported line carries its import time.
- The structured CSVs of Loghub-2.0 have no timestamps, so every event has the same time, which favours any format that
  stores time deltas. Real events will need a few more bytes each.
- The first lines of each file, one run per dataset (the output is deterministic for typed events), no times.

## 4. What it changed

The worst datasets are those with many templates (Linux: 338 in 23,921 lines). The footer holds a copy of the catalog, and
the native engine wrote it uncompressed although the format allows DEFLATE. It is compressed now: Linux −13 % as written
and −15 % compacted, Thunderbird −4 % and −6 %, −1.6 % and −1.9 % in total. Every reader since format 0.2 reads it.

## 5. Not done

Repeating the eight synthetic workloads would require the generator in the retired .NET lab (see the [research index](../research/README.md)).
