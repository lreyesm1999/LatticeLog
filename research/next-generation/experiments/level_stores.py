"""Stores for the DEFLATE level curve (COMP-03): typed Loghub-2.0 events and the synthetic workload, imported as written.

    python level_stores.py --zips …/loghub-2.0/zip --binary …/latticelog --work /dev/shm/levels [--lines 200000]

Writes one store per dataset under WORK (WORK/<dataset>) and prints their paths separated by commas, the value of
LATTICELOG_LEVEL_CURVE for the `level_curve` measurement in the engine. The typed events are the ones `loghub.py`
builds; the workload is `workload.py --records 1000000`.
"""

import argparse
import io
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile

sys.path.insert(0, str(Path(__file__).parent))
import loghub  # noqa: E402
import workload  # noqa: E402


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--zips", required=True)
    parser.add_argument("--binary", required=True)
    parser.add_argument("--work", required=True)
    parser.add_argument("--lines", type=int, default=200_000)
    parser.add_argument("--workload", type=int, default=1_000_000)
    args = parser.parse_args()
    work = Path(args.work)
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    stores = []
    for zip_path in sorted(Path(args.zips).glob("*.zip")):
        name = zip_path.stem
        with zipfile.ZipFile(zip_path) as archive:
            with archive.open("%s/%s_full.log_structured.csv" % (name, name)) as stream:
                _, definitions, rows, *_ = loghub.structured(
                    io.TextIOWrapper(stream, encoding="utf-8", errors="replace", newline=""), name, args.lines)
        source = work / (name + ".jsonl")
        loghub.write_jsonl(source, definitions, rows)
        store = work / name
        subprocess.run([args.binary, "import", str(store), str(source), "--format", "llog-jsonl"], check=True,
                       capture_output=True)
        source.unlink()
        stores.append(str(store))
    source = work / "workload.jsonl"
    with open(source, "w", encoding="utf-8", newline="\n") as out:
        workload.generate(args.workload, 1, out)
    store = work / "workload"
    subprocess.run([args.binary, "import", str(store), str(source), "--format", "llog-jsonl"], check=True,
                   capture_output=True)
    source.unlink()
    stores.append(str(store))
    print(",".join(stores))


if __name__ == "__main__":
    main()
