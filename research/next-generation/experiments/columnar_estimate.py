"""E-004: how much space the record layout alone is worth, before any format work.

    python columnar_estimate.py DATA.jsonl [--block 4096]

Re-encodes the records of a canonical JSONL file per block of 4096 in three layouts and compresses each block with
DEFLATE at levels 1, 6 and 9 (the codec the format already has, so the layout is the only variable):

    raw      the Raw codec (what every native writer emits today: ingest, import and compaction)
    context  Lattice-S/C ideas: block dictionary, sequence/time deltas, trace table
    columns  one stream per field and per attribute, each with its own block dictionary or delta, compressed together

Only an estimate: it does not decode, frames and catalogs are left out, and stream headers are counted but not
optimised. It decides whether a columnar block is worth a prototype, not what the prototype achieves.
"""

import argparse
import datetime
import json
import struct
import sys
import zlib


def varint(n):
    out = bytearray()
    while n >= 128:
        out.append(n & 127 | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def signed(n):
    return varint((n << 1 ^ n >> 63) & (1 << 64) - 1)


def string(s):
    data = s.encode()
    return varint(len(data)) + data


def nanos(text):
    whole, _, fraction = text.removesuffix("Z").partition(".")
    seconds = datetime.datetime.fromisoformat(whole).replace(tzinfo=datetime.timezone.utc).timestamp()
    return int(seconds) * 10**9 + int(fraction.ljust(9, "0") or 0)


def tagged(value):
    if isinstance(value, bool):
        return bytes([2 if value else 1])
    if isinstance(value, int):
        return b"\x03" + signed(value)
    if isinstance(value, float):
        return b"\x05" + struct.pack("<d", value)
    return b"\x06" + string(value if isinstance(value, str) else json.dumps(value))


def exception(value, text):
    return text(value["type"]) + b"\x01" + b"\x06" + string(value["message"]) + b"\x00"


def raw(records):
    out = bytearray()
    for r in records:
        bits = 1 << 4 | 1 << 5 | 1 << 6 | 1 << 7 | 1 << 11 | 1 << 13 | (1 << 12 if "exception" in r else 0)
        out += varint(bits) + varint(int(r["seq"])) + signed(nanos(r["time"])) + bytes([r["severity_number"]])
        out += string(r["event"]) + tagged(r["body"]) + bytes.fromhex(r["trace_id"])
        out += bytes.fromhex(r["span_id"])[::-1] + string(r["correlation_id"])
        if "exception" in r:
            out += exception(r["exception"], string)
        out += varint(r["context"]) + varint(len(r["attributes"]))
        for key, value in r["attributes"]:
            out += string(key) + tagged(value)
    return bytes(out)


def context(records):
    counts = {}
    for r in records:
        for text in [r["event"], r["correlation_id"], *(k for k, _ in r["attributes"]),
                     *(v for _, v in r["attributes"] if isinstance(v, str))]:
            counts[text] = counts.get(text, 0) + 1
    table = {text: i for i, text in enumerate(text for text, n in counts.items() if n > 1)}
    out = bytearray(varint(len(table)) + b"".join(string(text) for text in table))

    def text(s):
        return varint(table[s] + 1) if s in table else b"\x00" + string(s)

    traces, sequence, clock = {}, 0, 0
    for r in records:
        bits = 1 << 4 | 1 << 5 | 1 << 6 | 1 << 7 | 1 << 11 | 1 << 13 | (1 << 12 if "exception" in r else 0)
        at = nanos(r["time"])
        out += varint(bits) + signed(int(r["seq"]) - sequence) + signed(at - clock) + bytes([r["severity_number"]])
        sequence, clock = int(r["seq"]), at
        out += text(r["event"]) + tagged(r["body"])
        trace = r["trace_id"]
        if trace in traces:
            out += varint(traces[trace])
        else:
            traces[trace] = len(traces) + 1
            out += b"\x00" + bytes.fromhex(trace)
        out += bytes.fromhex(r["span_id"])[::-1] + text(r["correlation_id"])
        if "exception" in r:
            out += exception(r["exception"], text)
        out += varint(r["context"]) + varint(len(r["attributes"]))
        for key, value in r["attributes"]:
            out += text(key)
            out += b"\x0f" + varint(table[value]) if isinstance(value, str) and value in table else tagged(value)
    return bytes(out)


def dictionary(values):
    table = {}
    references = b"".join(varint(table.setdefault(value, len(table))) for value in values)
    return varint(len(table)) + b"".join(table) + references


def columns(records):
    streams = []
    times = [nanos(r["time"]) for r in records]
    streams.append(b"".join(signed(b - a) for a, b in zip([0] + times, times)))
    for field in ("severity_number", "context"):
        streams.append(dictionary([varint(r[field]) for r in records]))
    for field in ("event", "correlation_id", "body"):
        streams.append(dictionary([string(r[field]) for r in records]))
    streams.append(dictionary([bytes.fromhex(r["trace_id"]) for r in records]))
    streams.append(b"".join(bytes.fromhex(r["span_id"]) for r in records))
    streams.append(b"".join(varint(i) + exception(r["exception"], string)
                            for i, r in enumerate(records) if "exception" in r))
    by_name = {}
    for i, r in enumerate(records):
        for key, value in r["attributes"]:
            by_name.setdefault(key, []).append((i, value))
    for key, cells in by_name.items():
        values = [value for _, value in cells]
        head = string(key) + varint(len(cells))
        if len(cells) != len(records):
            head += b"".join(varint(i) for i, _ in cells)
        if all(isinstance(v, int) and not isinstance(v, bool) for v in values):
            streams.append(head + b"".join(signed(b - a) for a, b in zip([0] + values, values)))
        elif all(isinstance(v, float) for v in values):
            packed = struct.pack("<%dd" % len(values), *values)
            streams.append(head + b"".join(packed[i::8] for i in range(8)))  # byte planes
        else:
            streams.append(head + dictionary([tagged(v) for v in values]))
    return b"".join(varint(len(s)) + s for s in streams), streams


def deflate(data, level):
    worker = zlib.compressobj(level, zlib.DEFLATED, -15)
    return len(worker.compress(data) + worker.flush())


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("data")
    parser.add_argument("--block", type=int, default=4096)
    args = parser.parse_args()
    records = [r for r in map(json.loads, open(args.data, encoding="utf-8")) if r["type"] == "record"]
    totals = {}
    by_stream = {}
    for at in range(0, len(records), args.block):
        block = records[at:at + args.block]
        merged, streams = columns(block)
        for name, data in (("raw", raw(block)), ("context", context(block)), ("columns", merged)):
            for level in (0, 1, 6, 9):
                key = (name, level)
                totals[key] = totals.get(key, 0) + (deflate(data, level) if level else len(data))
        for name, stream in zip(["time", "severity", "context", "event", "correlation_id", "body", "trace_id", "span_id",
                                 "exception"] + [key for key, _ in block[0]["attributes"]], streams):
            by_stream[name] = by_stream.get(name, 0) + deflate(stream, 6)
    jsonl = open(args.data, "rb").read()
    result = {"records": len(records), "jsonl_bytes_per_event": round(len(jsonl) / len(records), 2),
              "gzip6_jsonl_bytes_per_event": round(deflate(jsonl, 6) / len(records), 2),
              "bytes_per_event": {"%s/deflate-%d" % key: round(value / len(records), 2)
                                  for key, value in totals.items()},
              "columns_by_stream_deflate6": {k: round(v / len(records), 2) for k, v in by_stream.items()}}
    json.dump(result, sys.stdout, indent=1)
    print()
