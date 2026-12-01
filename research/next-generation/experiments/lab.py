"""Black-box laboratory: the same measurements against two or more builds of latticelog / latticelog-server.

    python lab.py queries --build base=/lab/bin/latticelog-base --build new=... --data w1m.jsonl --work /lab/q
    python lab.py refresh --build ... --data w1m.jsonl --work /lab/r
    python lab.py append  --server base=/lab/bin/server-base ... --work /lab/a --batches 20000
    python lab.py open    --server ... --work /lab/o --data w100k.jsonl

Each build imports its own store from the same file, so the files it reads are the files it writes. Builds are
interleaved (A B A B ...) inside every repetition. Wall times include process start; `engine_ms` is the time the engine
itself reports. Every query result is hashed without its volatile fields and compared across builds and, with
--no-index, against the exhaustive scan: a difference is a failure, not a measurement. Warm cache unless --cold
(Linux, root: drops the page cache before every run).
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
import gzip
import hashlib
import http.client
import json
import os
from pathlib import Path
import platform
import shutil
import socket
import statistics
import struct
import subprocess
import sys
import time
import zlib


def builds(values):
    return dict(value.split("=", 1) for value in values or [])


def run(command, **kwargs):
    started = time.perf_counter()
    done = subprocess.run([str(part) for part in command], capture_output=True, **kwargs)
    return done, (time.perf_counter() - started) * 1000


def need(done):
    if done.returncode != 0:
        raise SystemExit("failed: %s\n%s" % (done.args, done.stderr.decode(errors="replace")))
    return done


def summary(samples):
    ordered = sorted(samples)

    def pick(permille):
        return ordered[min(len(ordered) - 1, max(0, -(-len(ordered) * permille // 1000) - 1))]

    return {"n": len(ordered), "min": round(ordered[0], 3), "p50": round(pick(500), 3), "p95": round(pick(950), 3),
            "p99": round(pick(990), 3), "max": round(ordered[-1], 3), "mean": round(statistics.fmean(ordered), 3)}


def environment(extra=None):
    info = {"platform": platform.platform(), "python": platform.python_version(), "cpus": os.cpu_count(),
            "affinity": len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else None,
            "time": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
    try:
        info["cpu"] = next(line.split(":", 1)[1].strip() for line in open("/proc/cpuinfo")
                           if line.startswith("model name"))
    except (OSError, StopIteration):
        pass
    return info | (extra or {})


def folder_bytes(path):
    return sum(item.stat().st_size for item in Path(path).rglob("*") if item.is_file())


def drop_caches():
    os.sync()
    with open("/proc/sys/vm/drop_caches", "w") as control:
        control.write("3")


def stable_digest(text):
    document = json.loads(text)
    for key in ("stats", "plan", "from_index_only", "elapsed_ms", "store_id", "provenance", "explain"):
        document.pop(key, None)
    if isinstance(document.get("coverage"), dict):
        document["coverage"].pop("next_cursor", None)  # carries the time the query started
    if isinstance(document.get("summary"), dict):
        document["summary"].pop("counts_from_index_only", None)
    # Two stores have different ids; references keep their sequence.
    parts = json.dumps(document, sort_keys=True).split("llog://")
    body = parts[0] + "".join(part[32:] for part in parts[1:])
    return hashlib.sha256(body.encode()).hexdigest()[:16]


def queries(args):
    work = Path(args.work)
    work.mkdir(parents=True, exist_ok=True)
    truth = json.load(open(args.data + ".truth.json"))
    trace, order = truth["traces"][len(truth["traces"]) // 2], truth["orders"][len(truth["orders"]) // 2]

    def where(text, *rest):
        return ["query", "{store}", "--where", text, "--limit", "200", "--format", "json", *rest]

    cases = {
        "trace_hit": where("trace_id = '%s'" % trace),
        "trace_miss": where("trace_id = 'ffffffffffffffffffffffffffffff01'"),
        "correlation_miss": where("correlation_id = 'req-does-not-exist'"),
        "attr_int_hit": where("attr.orderId = %d" % order),
        "attr_int_miss": where("attr.orderId = 99"),
        "attr_string_miss": where("attr.customer = 'cus_none'"),
        "event_miss": where("event = 'no.such.event'"),
        "service_miss": where("service = 'no-such-service'"),
        "event_in_miss": where("event IN ('no.such.event', 'nor.this')"),
        "event_rare": where("event = 'request.failed'"),
        "errors_recent": where("level >= ERROR", "--desc"),
        "text_contains_miss": where("text CONTAINS 'zzzz-not-there'"),
        "seq_point": where("seq = %d" % (truth["trace_count"])),
        "trace_report": ["trace", "{store}", "--trace-id", trace, "--format", "json"],
        "stats_level": ["stats", "{store}", "--by", "level", "--format", "json"],
        "stats_service": ["stats", "{store}", "--by", "service", "--format", "json"],
        "stats_event": ["stats", "{store}", "--by", "event", "--format", "json"],
        "stats_event_errors": ["stats", "{store}", "--by", "event", "--where", "level >= ERROR", "--format", "json"],
        "overview": ["overview", "{store}", "--format", "json"],
    }
    if args.case:
        cases = {name: cases[name] for name in args.case}
    result = {"experiment": "queries", "data": os.path.basename(args.data), "input_bytes": os.path.getsize(args.data),
              "environment": environment({"cold": args.cold}), "builds": {}, "cases": {}}
    stores = {}
    for name, binary in builds(args.build).items():
        store = work / ("store-" + name)
        elapsed = None
        if not store.exists():
            done, elapsed = run([binary, "import", store, args.data, "--format", "llog-jsonl"])
            need(done)
        stores[name] = (binary, store)
        result["builds"][name] = {"import_ms": elapsed and round(elapsed, 1),
                                  "store_bytes": folder_bytes(store / "segments"),
                                  "segments": len(list((store / "segments").glob("*.llog")))}
    for case, template in cases.items():
        wall, engine, digests, stats = {}, {}, {}, {}
        for _ in range(args.repeat + 1):
            for name, (binary, store) in stores.items():
                command = [binary] + [store if part == "{store}" else part for part in template]
                if args.cold:
                    drop_caches()
                done, elapsed = run(command)
                if done.returncode not in (0, 4):
                    need(done)
                document = json.loads(done.stdout)
                wall.setdefault(name, []).append(elapsed)
                if "elapsed_ms" in document.get("stats", {}):
                    engine.setdefault(name, []).append(document["stats"]["elapsed_ms"])
                    stats[name] = {k: v for k, v in document["stats"].items() if k != "elapsed_ms"}
                digests[name] = stable_digest(done.stdout)
        if template[0] == "query":
            binary, store = next(reversed(stores.values()))
            done, _ = run([binary] + [store if part == "{store}" else part for part in template] + ["--no-index"])
            digests["oracle(no-index)"] = stable_digest(need(done).stdout)
        if len(set(digests.values())) != 1:
            raise SystemExit("RESULTS DIFFER in %s: %s" % (case, digests))
        result["cases"][case] = {name: {"wall_ms": summary(values[1:]),  # the first run warms the cache
                                        **({"engine_ms": summary(engine[name][1:])} if name in engine else {}),
                                        **({"stats": stats[name]} if name in stats else {})}
                                 for name, values in wall.items()}
        line = "  ".join("%s %.1f/%s ms" % (name, values["wall_ms"]["p50"],
                                            "%.2f" % values["engine_ms"]["p50"] if "engine_ms" in values else "-")
                         for name, values in result["cases"][case].items())
        print("%-20s %s" % (case, line), file=sys.stderr)
    return result


def refresh(args):
    """SDK folder of N records already indexed: cost of a pass that finds nothing new, and of one new record."""
    result = {"experiment": "refresh", "data": os.path.basename(args.data), "environment": environment(), "builds": {}}
    for name, binary in builds(args.build).items():
        work = Path(args.work) / name
        shutil.rmtree(work, ignore_errors=True)
        log, env = source(work)
        shutil.copyfile(args.data, log)
        need(run([binary, "roots", "add", work / "logs"], env=env)[0])
        listing = [binary, "sources", "--format", "json"]
        done, first = run(listing, env=env)
        need(done)
        idle, added = [], []
        for _ in range(args.repeat):
            done, elapsed = run(listing, env=env)
            need(done)
            idle.append(elapsed)
        records = sum(1 for _ in open(log)) - 5
        for i in range(args.repeat):
            with open(log, "a", newline="\n") as out:
                out.write(json.dumps({"type": "record", "seq": str(records + i + 1), "time": "2026-01-02T00:00:00Z",
                                      "severity_number": 9, "context": 1, "event": "late"}) + "\n")
            done, elapsed = run(listing, env=env)
            need(done)
            added.append(elapsed)
        result["builds"][name] = {"first_index_ms": round(first, 1), "idle_pass_ms": summary(idle),
                                  "one_new_record_pass_ms": summary(added), "records": records,
                                  "segments": len(list((work / "data").rglob("*.llog")))}
        print(name, json.dumps(result["builds"][name]), file=sys.stderr)
    return result


def trickle(args):
    """A live SDK folder: `batches` passes that each find `size` new records (what the service does every few seconds)."""
    result = {"experiment": "trickle", "passes": args.batches, "records_per_pass": args.size,
              "environment": environment(), "builds": {}}
    for name, binary in builds(args.build).items():
        work = Path(args.work) / name
        shutil.rmtree(work, ignore_errors=True)
        log, env = source(work)
        with open(log, "w", newline="\n") as out:
            out.write('{"type":"header","format":"latticelog.jsonl","version":1}\n'
                      '{"type":"context","ref":1,"kind":"Resource","attributes":[["service.name","orders"]]}\n')
        need(run([binary, "roots", "add", work / "logs"], env=env)[0])
        samples, written = [], 0
        for _ in range(args.batches):
            with open(log, "a", newline="\n") as out:
                for _ in range(args.size):
                    written += 1
                    out.write(json.dumps({"type": "record", "seq": str(written), "severity_number": 9, "context": 1,
                                          "time": "2026-01-01T09:00:00.%09dZ" % (written % 10**9),
                                          "event": "order.received", "trace_id": "%032x" % (written // 4 + 1),
                                          "body": "order %d received" % written,
                                          "attributes": [["orderId", written], ["elapsedMs", written % 97 / 4]]}) + "\n")
            done, elapsed = run([binary, "sources", "--format", "json"], env=env)
            need(done)
            samples.append(elapsed)
        segments = list((work / "data").rglob("*.llog"))
        store = segments[0].parent.parent
        queries_ms = {}
        for label, where in (("all", "seq >= 1"), ("point", "attr.orderId = %d" % (written // 2))):
            times = []
            for _ in range(args.repeat + 1):
                done, elapsed = run([binary, "query", store, "--where", where, "--limit", "5", "--format", "json"])
                need(done)
                times.append(elapsed)
            queries_ms[label] = summary(times[1:])
        done, _ = run([binary, "stats", store, "--by", "level", "--format", "json"])
        if json.loads(need(done).stdout)["total"] != written:
            raise SystemExit("%s: records lost or repeated" % name)
        tenth = max(1, len(samples) // 10)
        result["builds"][name] = {
            "records": written, "segments": len(segments), "segment_bytes": sum(path.stat().st_size for path in segments),
            "pass_ms": summary(samples), "first_tenth_ms": summary(samples[:tenth]),
            "last_tenth_ms": summary(samples[-tenth:]), "query_ms": queries_ms}
        print(name, json.dumps(result["builds"][name]), file=sys.stderr)
    return result


def source(work):
    """An SDK folder that the catalog of `env` finds by name: its log file and the environment."""
    folder = work / "logs" / "orders" / "p-1"
    folder.mkdir(parents=True)
    (folder.parent / "latticelog.source.json").write_text(json.dumps(
        {"format": "latticelog.source", "version": 1, "service": "orders", "environment": None,
         "data_format": "latticelog.jsonl", "data_version": 1, "producer_id": "df5f02e9dec0463e9dda050237d3325e",
         "layout": "process-folders", "created": "2026-01-01T00:00:00Z"}))
    (folder / "process.json").write_text('{"producer_id": "cd94758d894d42938ade22cd1931b679"}')
    return folder / "latticelog-00000000000000000001.jsonl", dict(
        os.environ, LATTICELOG_CONFIG_DIR=str(work / "config"), LATTICELOG_DATA_DIR=str(work / "data"),
        LATTICELOG_NO_SERVICE="1")


def blocks(store):
    """Records per Records block of every segment, read from the frames."""
    counts = []
    for path in sorted((Path(store) / "segments").glob("*.llog")):
        data = path.read_bytes()
        at = 40
        while at + 24 <= len(data) - 20:
            kind, length, count = data[at], *struct.unpack("<I", data[at + 4:at + 8]), *struct.unpack("<I", data[at + 12:at + 16])
            if kind == 3:
                counts.append(count)
            at += 24 + length
    return counts


def resolved_digest(text):
    """Hash of exported records with definitions in place of references, whose numbers depend on the segments."""
    definitions, digest = {}, hashlib.sha256()
    for line in text.decode().splitlines():
        value = json.loads(line)
        kind = value["type"]
        for field, table in (("schema", "schema"), ("context", "context"), ("parent", "context")):
            if isinstance(value.get(field), int):
                value[field] = definitions[table, value[field]]
        if kind == "record":
            digest.update(json.dumps(value).encode() + b"\n")
        elif kind != "header":
            definitions[kind, value.pop("ref")] = value
    return digest.hexdigest()


def compact(args):
    """A store written by small ingest batches (two runs of the collector), compacted by each build on its own copy."""
    work = Path(args.work)
    shutil.rmtree(work, ignore_errors=True)
    head = ['{"type":"header","format":"latticelog.jsonl","version":1}',
            '{"type":"context","ref":1,"kind":"Resource","attributes":[["service.name","orders"]]}']
    server = next(iter(builds(args.server).values()))
    first = 1
    for _ in range(2):
        collector = Collector(server, work / "source")
        for _ in range(args.batches):
            lines = head + [json.dumps({
                "type": "record", "seq": str(n), "time": "2026-01-01T09:%02d:%02d.%09dZ" % (n // 60000 % 60, n // 1000 % 60, n % 1000 * 10**6),
                "severity_number": 17 if n % 500 == 0 else 9, "context": 1, "event": "order.%d" % (n % 7),
                "trace_id": "%032x" % (n // 6 + 1), "body": "order %d received from cart %d" % (n, n * 7919 % 100003),
                "attributes": [["orderId", n], ["elapsedMs", n % 97 / 4], ["endpoint", "/orders/%d" % (n % 12)]]},
                separators=(",", ":")) for n in range(first, first + args.size)]
            collector.post(envelope(PRODUCER, first, lines), "os")
            first += args.size
        collector.close()
    origin = next((work / "source" / "data" / "ns").iterdir())
    records = first - 1
    result = {"experiment": "compact", "records": records, "records_per_batch": args.size, "environment": environment(),
              "before": {"blocks": len(blocks(origin)), "bytes": folder_bytes(origin / "segments")}, "builds": {}}
    exports = {}
    for name, binary in builds(args.build).items():
        store = work / name
        shutil.copytree(origin, store)
        (store / "LOCK").unlink(missing_ok=True)
        done, elapsed = run([binary, "compact", store, "--policy", "balanced"])
        need(done)
        need(run([binary, "verify", store])[0])
        counts = blocks(store)
        done, _ = run([binary, "export", store, "--format", "llog-jsonl", "--stdout"])
        exports[name] = resolved_digest(need(done).stdout)
        queries_ms = {}
        for label, where in (("scan", "text CONTAINS 'zzz-none'"), ("trace", "trace_id = '%032x'" % (records // 12)),
                             ("attribute", "attr.orderId = %d" % (records // 2)), ("errors", "level >= ERROR")):
            times = []
            for _ in range(args.repeat + 1):
                done, spent = run([binary, "query", store, "--where", where, "--limit", "50", "--format", "json"])
                need(done)
                times.append(spent)
            queries_ms[label] = summary(times[1:])["p50"]
        result["builds"][name] = {
            "compact_ms": round(elapsed, 1), "blocks": len(counts), "records": sum(counts),
            "median_records_per_block": statistics.median(counts), "min_records_per_block": min(counts),
            "segments": len(list((store / "segments").glob("*.llog"))), "bytes": folder_bytes(store / "segments"),
            "index_bytes": folder_bytes(store / "index"), "query_p50_ms": queries_ms}
        print(name, json.dumps(result["builds"][name]), file=sys.stderr)
    done, _ = run([binary, "export", origin, "--format", "llog-jsonl", "--stdout"])
    exports["origin"] = resolved_digest(need(done).stdout)
    if len(set(exports.values())) != 1:
        raise SystemExit("EXPORTS DIFFER: %s" % exports)
    result["resolved_export_sha256"] = exports["origin"]
    print("origin", json.dumps(result["before"]), file=sys.stderr)
    return result


TOKEN = "lab-token"


class Collector:
    def __init__(self, binary, folder):
        folder = Path(folder)
        folder.mkdir(parents=True, exist_ok=True)
        tokens = folder / "tokens.json"
        tokens.write_text(json.dumps({"tokens": [{
            "id": "lab", "sha256": hashlib.sha256(TOKEN.encode()).hexdigest(),
            "namespaces": ["lab"], "scopes": ["ingest", "read", "admin"]}]}))
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            self.port = listener.getsockname()[1]
        self.process = subprocess.Popen([str(binary), "serve", "--data", str(folder / "data"), "--tokens", str(tokens),
                                         "--listen", "http://127.0.0.1:%d" % self.port, "--stdin-shutdown"],
                                        stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        deadline = time.monotonic() + 120
        while True:
            try:
                self.connection = self.connect()
                self.get("/v1/health")
                return
            except OSError:
                if self.process.poll() is not None or time.monotonic() > deadline:
                    raise SystemExit("collector did not start")
                time.sleep(0.01)

    def connect(self):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=120)
        connection.connect()
        connection.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        return connection

    def get(self, path):
        self.connection.request("GET", path, headers={"Authorization": "Bearer " + TOKEN})
        reply = self.connection.getresponse()
        return reply.status, reply.read()

    def flushes(self):
        for line in self.get("/metrics")[1].decode().splitlines():
            if line.startswith("latticelog_ingest_flushes_total"):
                return int(float(line.rsplit(" ", 1)[1]))

    def post(self, body, ack, connection=None):
        connection = connection or self.connection
        connection.request("POST", "/v1/ingest", body, {
            "Authorization": "Bearer " + TOKEN, "Content-Type": "application/vnd.latticelog.batch",
            "LatticeLog-Namespace": "lab", "LatticeLog-Ack": ack})
        reply = connection.getresponse()
        text = reply.read()
        if reply.status != 200:
            raise SystemExit("ingest failed: %s %s" % (reply.status, text))

    def cpu_seconds(self):
        fields = open("/proc/%d/stat" % self.process.pid).read().rsplit(")", 1)[1].split()
        return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")

    def rss_bytes(self):
        for line in open("/proc/%d/status" % self.process.pid):
            if line.startswith("VmRSS:"):
                return int(line.split()[1]) * 1024

    def close(self):
        self.process.stdin.close()
        self.process.wait(120)


PRODUCER = "cd94758d894d42938ade22cd1931b679"


def envelope(producer, first, lines):
    payload = gzip.compress(("\n".join(lines) + "\n").encode(), compresslevel=1)
    count = sum(1 for line in lines if '"type":"record"' in line)
    return (b"LLIB" + bytes([1, 1, 1, 0]) + bytes.fromhex(producer)
            + struct.pack("<QQII", first, first + count - 1, count, zlib.crc32(payload) & 0xFFFFFFFF) + payload)


def append(args):
    """Sequential small batches from each producer: latency by position inside the active segment."""
    result = {"experiment": "append", "records_per_batch": args.size, "ack": args.ack, "environment": environment(),
              "builds": {}}
    head = ['{"type":"header","format":"latticelog.jsonl","version":1}',
            '{"type":"context","ref":1,"kind":"Resource","attributes":[["service.name","orders"]]}']
    for name, binary in builds(args.server).items():
        folder = Path(args.work) / name
        shutil.rmtree(folder, ignore_errors=True)
        collector = Collector(binary, folder)
        cpu = collector.cpu_seconds()

        def produce(number):
            samples, first = [], 1
            connection = collector.connect()
            for _ in range(args.batches):
                lines = head + [
                    '{"type":"record","seq":"%d","time":"2026-01-01T09:00:00.%09dZ","severity_number":9,"context":1,'
                    '"event":"order.received","trace_id":"%032x","attributes":[["orderId",%d]]}'
                    % (first + i, (first + i) % 10**9, first + i, first + i) for i in range(args.size)]
                body = envelope("%032x" % (number + 1), first, lines)
                sent = time.perf_counter()
                collector.post(body, args.ack, connection)
                samples.append((time.perf_counter() - sent) * 1000)
                first += args.size
            return samples

        started = time.perf_counter()
        with ThreadPoolExecutor(args.producers) as pool:
            samples = [sample for part in zip(*pool.map(produce, range(args.producers))) for sample in part]
        elapsed = time.perf_counter() - started
        tenth = max(1, len(samples) // 10)
        result["builds"][name] = {
            "producers": args.producers, "batches": args.batches, "seconds": round(elapsed, 2),
            "events_per_s": round(len(samples) * args.size / elapsed), "flushes": collector.flushes(),
            "cpu_s": round(collector.cpu_seconds() - cpu, 2), "rss_bytes": collector.rss_bytes(),
            "latency_ms": summary(samples), "first_tenth_ms": summary(samples[:tenth]),
            "last_tenth_ms": summary(samples[-tenth:])}
        collector.close()
        print(name, json.dumps(result["builds"][name]), file=sys.stderr)
    return result


def open_store(args):
    """Server restart on a store written by its own ingest path: time until the namespace answers."""
    result = {"experiment": "open", "environment": environment(), "builds": {}}
    lines = open(args.data).read().splitlines()
    head, records = lines[:5], lines[5:]
    for name, binary in builds(args.server).items():
        folder = Path(args.work) / name
        shutil.rmtree(folder, ignore_errors=True)
        collector = Collector(binary, folder)
        started = time.perf_counter()
        for at in range(0, len(records), 5000):
            collector.post(envelope(PRODUCER, at + 1, head + records[at:at + 5000]), "fsync")
        ingest = time.perf_counter() - started
        cpu = collector.cpu_seconds()
        collector.close()
        samples, rss = [], None
        for _ in range(args.repeat):
            collector = Collector(binary, folder)
            started = time.perf_counter()
            status, body = collector.get("/v1/search?ns=lab&limit=1&order=desc")
            samples.append((time.perf_counter() - started) * 1000)
            if status != 200:
                raise SystemExit("query failed: %s %s" % (status, body))
            rss = collector.rss_bytes()
            collector.close()
        result["builds"][name] = {"records": len(records), "ingest_s": round(ingest, 2), "ingest_cpu_s": round(cpu, 2),
                                  "events_per_s": round(len(records) / ingest), "first_query_ms": summary(samples),
                                  "rss_bytes": rss, "store_bytes": folder_bytes(folder / "data")}
        print(name, json.dumps(result["builds"][name]), file=sys.stderr)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("experiment", choices=["queries", "refresh", "trickle", "compact", "append", "open"])
    parser.add_argument("--build", action="append")
    parser.add_argument("--server", action="append")
    parser.add_argument("--data")
    parser.add_argument("--work", required=True)
    parser.add_argument("--repeat", type=int, default=9)
    parser.add_argument("--case", action="append")
    parser.add_argument("--cold", action="store_true")
    parser.add_argument("--batches", type=int, default=10_000)
    parser.add_argument("--size", type=int, default=1)
    parser.add_argument("--producers", type=int, default=1)
    parser.add_argument("--ack", choices=["os", "fsync"], default="os")
    parser.add_argument("--output")
    options = parser.parse_args()
    run_experiment = {"queries": queries, "refresh": refresh, "trickle": trickle, "compact": compact, "append": append,
                      "open": open_store}
    text = json.dumps(run_experiment[options.experiment](options), indent=1)
    if options.output:
        Path(options.output).write_text(text + "\n", encoding="utf-8")
    else:
        print(text)
