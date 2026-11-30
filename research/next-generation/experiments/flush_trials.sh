#!/bin/sh
# E-006: durable small batches from 8 producers, builds in alternating order (A B B A ...), one JSON per trial.
#   flush_trials.sh <lab.py> <work dir> <output dir> <trials> <name=server binary> <name=server binary>
set -eu
lab="$1"; work="$2"; out="$3"; trials="$4"; a="$5"; b="$6"
mkdir -p "$work" "$out"
i=1
while [ "$i" -le "$trials" ]; do
  if [ $((i % 2)) = 1 ]; then first="$a"; second="$b"; else first="$b"; second="$a"; fi
  python3 "$lab" append --server "$first" --server "$second" --work "$work" --batches 150 --size 50 --producers 8 \
    --ack fsync --output "$out/flush-$i.json" 2>/dev/null
  i=$((i + 1))
done
rm -rf "$work"
python3 - "$out" <<'P'
import glob, json, statistics, sys
rows = {}
for path in sorted(glob.glob(sys.argv[1] + "/flush-*.json")):
    for name, build in json.load(open(path))["builds"].items():
        rows.setdefault(name, []).append(build)
for name, builds in rows.items():
    line = [name, "n=%d" % len(builds)]
    for label, pick in (("events/s", lambda b: b["events_per_s"]), ("flushes", lambda b: b["flushes"]),
                        ("p50", lambda b: b["latency_ms"]["p50"]), ("p99", lambda b: b["latency_ms"]["p99"])):
        values = sorted(map(pick, builds))
        line.append("%s median %.1f [%.1f..%.1f]" % (label, statistics.median(values), values[0], values[-1]))
    print("  ".join(line))
P
