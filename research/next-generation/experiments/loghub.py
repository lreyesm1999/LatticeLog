"""E-010: sizes of the native engine on Loghub-2.0, with the method documented in reports/loghub2-native.md.

    python loghub.py --zips research/data/loghub-2.0/zip --binary latticelog --work /dev/shm/loghub --output out.csv
                     [--lines 200000] [--only Apache --only HDFS] [--reference research/next-generation/results/loghub2-native-main.csv]

Needs the `zstd` command. The zips are read, never extracted: untrusted data. Per dataset, the first N lines:

  text    every raw line, byte exact (`import --format text --preserve-raw`), checked by exporting and comparing bytes
  typed   every row of Loghub's structured CSV as a typed event; its template is the event and the values of its
          wildcards are the attributes. The templates are the ones Loghub annotates; nothing is inferred from text.
          Every Content is rebuilt from template and values and compared, and the import is exported and compared.

Sizes of `.llog`: as written by the import, and after `compact` with the balanced and compact policies (two imports of
half the records each, because compaction takes adjacent segments). The optional block index is reported apart.
--reference checks that the input bytes are the ones of an earlier run.
"""

import argparse
import csv
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile
import zlib


def run(command, **kwargs):
    done = subprocess.run([str(part) for part in command], capture_output=True, **kwargs)
    if done.returncode != 0:
        raise SystemExit("failed: %s\n%s" % (command, done.stderr.decode(errors="replace")[-2000:]))
    return done.stdout


def zstd(data, level):
    return len(run(["zstd", "-q", "-c", "-%d" % level], input=data))


def gzip6(data):
    worker = zlib.compressobj(6, zlib.DEFLATED, -15)
    return len(worker.compress(data) + worker.flush()) + 18


def stored(store, part):
    return sum(path.stat().st_size for path in (Path(store) / part).glob("*") if path.is_file())


def read_csv_record(reader):
    """The reader of the original experiment: RFC 4180, carriage returns outside quotes dropped."""
    fields, value, quoted, any_char = [], [], False, False
    while True:
        c = reader.read(1)
        if not c:
            if not any_char:
                return None
            fields.append("".join(value))
            return fields
        any_char = True
        if quoted:
            if c == '"':
                following = reader.read(1)
                if following == '"':
                    value.append('"')
                    continue
                quoted = False
                c = following
                if not c:
                    fields.append("".join(value))
                    return fields
            else:
                value.append(c)
                continue
        if c == '"':
            quoted = True
        elif c == ",":
            fields.append("".join(value))
            value = []
        elif c == "\r":
            pass
        elif c == "\n":
            fields.append("".join(value))
            return fields
        else:
            value.append(c)


class Chars:
    """One character at a time over a text stream, with a large buffer."""

    def __init__(self, stream):
        self.stream, self.buffer, self.at = stream, "", 0

    def read(self, _):
        if self.at == len(self.buffer):
            self.buffer, self.at = self.stream.read(1 << 20), 0
            if not self.buffer:
                return ""
        self.at += 1
        return self.buffer[self.at - 1]


def write_csv_record(fields):
    return ",".join('"' + f.replace('"', '""') + '"' if any(c in f for c in ',"\n\r') else f for f in fields) + "\n"


def match(content, literals):
    if not content.startswith(literals[0]):
        return None
    position, values = len(literals[0]), []
    for i, literal in enumerate(literals[1:], 1):
        if i == len(literals) - 1:
            if not content.endswith(literal) or len(content) - len(literal) < position:
                return None
            at = len(content) - len(literal)
        else:
            at = content.find(literal, position) if literal else position
            if at < 0:
                return None
        values.append(content[position:at])
        position = at + len(literal)
    return values if rebuild(literals, values) == content else None


def rebuild(literals, values):
    return literals[0] + "".join(v + l for v, l in zip(values, literals[1:]))


def typed(text):
    plain = 0 < len(text) <= 18 and (text == "0" or text[0] in "123456789") and text.isascii() and text.isdigit()
    return int(text) if plain else text


def dumps(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False)


def structured(stream, name, limit):
    """The CSV of the first rows, the canonical JSONL of their events, a plain JSONL of them, and counts."""
    reader = Chars(stream)
    header = read_csv_record(reader)
    at = {column: header.index(column) for column in ("LineId", "Content", "EventId", "EventTemplate")}
    others = [i for i in range(len(header)) if i not in at.values() and header[i] != "LineId"]
    table, rows, plain = [write_csv_record(header)], [], []
    schemas, versions, fallbacks, mismatches = {}, {}, 0, 0
    service = name.lower()
    while len(rows) < limit:
        row = read_csv_record(reader)
        if row is None:
            break
        table.append(write_csv_record(row))
        content, event, template = row[at["Content"]], row[at["EventId"]], row[at["EventTemplate"]]
        literals = template.split("<*>")
        values = match(content, literals)
        attributes = [[header[i], typed(row[i])] for i in others]
        record = {"type": "record", "seq": str(len(rows) + 1), "time": "1970-01-01T00:00:00Z", "severity_number": 9,
                  "context": 1}
        if values is None:
            fallbacks += 1
            record["event"] = "loghub.%s.%s.unmatched" % (service, event)
            record["body"] = content
        else:
            key = (event, template)
            if key not in schemas:
                versions[event] = versions.get(event, 0) + 1
                number = event.lstrip("E")
                fields = [{"name": header[i], "kind": "String"} for i in others] + [
                    {"name": "p%d" % p, "kind": "String"} for p in range(len(literals) - 1)]
                schemas[key] = (len(schemas) + 1, {
                    "type": "schema", "ref": len(schemas) + 1, "id": int(number) if number.isdigit() else 100000 + len(schemas),
                    "name": "loghub.%s.%s" % (service, event), "version": versions[event], "severity_number": 9,
                    "description": template, "fields": fields})
            record["schema"] = schemas[key][0]
            attributes += [["p%d" % p, typed(v)] for p, v in enumerate(values)]
            mismatches += rebuild(literals, values) != content
        record["attributes"] = attributes
        rows.append(record)
        plain.append(dumps({"level": "INFO", "service": name, "event": event, **dict(map(tuple, attributes)),
                            **({"message": content} if values is None else {})}))
    definitions = [{"type": "header", "format": "latticelog.jsonl", "version": 1},
                   {"type": "context", "ref": 1, "kind": "Resource", "attributes": [["service.name", name]]}]
    definitions += [definition for _, definition in schemas.values()]
    return ("".join(table).encode(), definitions, rows, ("\n".join(plain) + "\n").encode(), len(schemas), fallbacks,
            mismatches)


def write_jsonl(path, definitions, rows):
    with open(path, "w", encoding="utf-8", newline="\n") as out:
        for value in definitions:
            out.write(dumps(value) + "\n")
        for value in rows:
            out.write(dumps(value) + "\n")


def exported(binary, store):
    """Attributes, event and body of every record, by definition."""
    definitions, out = {}, []
    for line in run([binary, "export", store, "--format", "llog-jsonl", "--stdout"]).decode().splitlines():
        value = json.loads(line)
        if value["type"] == "schema":
            definitions[value["ref"]] = (value["id"], value["name"], value["version"], value.get("description"))
        elif value["type"] == "record":
            out.append((definitions.get(value.get("schema")), value.get("event"), value.get("body"),
                        value.get("attributes", [])))
    return out


def sizes(binary, work, parts):
    """Imports the parts into a new store. Returns the segment bytes as written, and after each compaction policy."""
    result = {}
    store = work / "store"
    shutil.rmtree(store, ignore_errors=True)
    run([binary, "import", store, *parts[0]])
    result["written"], result["index"] = stored(store, "segments"), stored(store, "index")
    for policy in ("balanced", "compact"):
        halves = work / ("store-" + policy)
        shutil.rmtree(halves, ignore_errors=True)
        for part in parts[1:]:
            run([binary, "import", halves, *part])
        run([binary, "compact", halves, "--policy", policy])
        if len(list((halves / "segments").glob("*.llog"))) != 1:
            raise SystemExit("compaction left several segments")
        run([binary, "verify", halves])
        result[policy] = stored(halves, "segments")
    return store, work / "store-compact", result


def measure(args, zip_path, work):
    name = zip_path.stem
    row = {"dataset": name}
    with zipfile.ZipFile(zip_path) as archive:
        with archive.open("%s/%s_full.log" % (name, name)) as stream:
            lines = []
            for line in stream:
                lines.append(line)
                if len(lines) == args.lines:
                    break
        raw = b"".join(lines)
        row |= {"lines": len(lines), "raw_bytes": len(raw), "gzip6_bytes": gzip6(raw), "zstd3_bytes": zstd(raw, 3),
                "zstd19_bytes": zstd(raw, 19)}
        # ---- text, byte exact
        files = []
        for label, part in (("all", lines), ("first", lines[:len(lines) // 2]), ("second", lines[len(lines) // 2:])):
            path = work / (label + ".log")
            path.write_bytes(b"".join(part))
            files.append([path, "--format", "text", "--preserve-raw"])
        store, compacted, size = sizes(args.binary, work, files)
        row |= {"llog_text_" + k: v for k, v in size.items()}
        row["text_round_trip"] = "ok" if all(
            run([args.binary, "export", s, "--format", "raw", "--stdout"]) == raw for s in (store, compacted)) else "MISMATCH"
        # ---- typed
        with archive.open("%s/%s_full.log_structured.csv" % (name, name)) as stream:
            table, definitions, rows, plain, templates, fallbacks, mismatches = structured(
                io.TextIOWrapper(stream, encoding="utf-8", errors="replace", newline=""), name, args.lines)
    row |= {"structured_csv_bytes": len(table), "csv_zstd3_bytes": zstd(table, 3), "csv_zstd19_bytes": zstd(table, 19),
            "jsonl_bytes": len(plain), "jsonl_gzip6_bytes": gzip6(plain), "jsonl_zstd3_bytes": zstd(plain, 3),
            "jsonl_zstd19_bytes": zstd(plain, 19)}
    files = []
    for label, part in (("all", rows), ("first", rows[:len(rows) // 2]), ("second", rows[len(rows) // 2:])):
        path = work / (label + ".jsonl")
        write_jsonl(path, definitions, part)
        files.append([path, "--format", "llog-jsonl"])
    store, compacted, size = sizes(args.binary, work, files)
    row |= {"llog_typed_" + k: v for k, v in size.items()}
    named = {d["ref"]: (d["id"], d["name"], d["version"], d["description"]) for d in definitions if d["type"] == "schema"}
    expected = [(named.get(r.get("schema")), r.get("event"), r.get("body"), r["attributes"]) for r in rows]
    row["typed_round_trip"] = "ok" if all(exported(args.binary, s) == expected for s in (store, compacted)) else "MISMATCH"
    row |= {"templates": templates, "template_fallbacks": fallbacks, "content_mismatches": mismatches}
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--zips", required=True)
    parser.add_argument("--binary", required=True)
    parser.add_argument("--work", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--lines", type=int, default=200_000)
    parser.add_argument("--only", action="append")
    parser.add_argument("--reference")
    args = parser.parse_args()
    reference = {}
    if args.reference:
        reference = {row["dataset"]: row for row in csv.DictReader(open(args.reference))}
    # A run that stopped continues after the datasets it finished.
    rows, bad = [], False
    if os.path.exists(args.output):
        rows = list(csv.DictReader(open(args.output)))
    finished = {row["dataset"] for row in rows}
    for zip_path in sorted(Path(args.zips).glob("*.zip")):
        if zip_path.stem in finished or args.only and zip_path.stem not in args.only:
            continue
        work = Path(args.work)
        shutil.rmtree(work, ignore_errors=True)
        work.mkdir(parents=True)
        row = measure(args, zip_path, work)
        known = reference.get(row["dataset"])
        row["same_input"] = "" if not known else "ok" if all(
            int(known[k]) == row[k] for k in ("lines", "raw_bytes", "structured_csv_bytes", "templates")) else "DIFFERENT"
        bad |= "MISMATCH" in (row["text_round_trip"], row["typed_round_trip"]) or row["content_mismatches"] > 0
        rows.append(row)
        print(dumps(row), file=sys.stderr, flush=True)
        with open(args.output, "w", newline="") as out:
            writer = csv.DictWriter(out, fieldnames=list(row))
            writer.writeheader()
            writer.writerows(rows)
        shutil.rmtree(work, ignore_errors=True)
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    os.environ.setdefault("LATTICELOG_NO_SERVICE", "1")
    main()
