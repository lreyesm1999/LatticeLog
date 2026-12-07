"""Investigation benchmark (MCP-04): what an investigation costs and what it finds, per incident with known truth.

    python mcp_bench.py --binary /target/release/latticelog --work /tmp/bench [--records 100000] [--seed 7]
        [--warn-rate 0.02] [--rare-rate 3] [--strategies a,b] [--compact] [--out results/mcp-bench.json]

Each scenario is a deterministic background workload (four services, ~0.5 % failing requests) with one injected
incident. Its truth is a list of items; an item is found when one of its events was delivered with its content (a
log line for the text strategies; a timeline, events or event entry for LatticeLog, not a group's first/last ref).

The strategies are fixed scripts, not a language model: each sees only what the question gives (an id, an approximate
time, "just now") and makes the same calls every time. They measure retrieval (bytes read by the agent, calls, items
found), not reasoning. Text strategies read a plain-text rendering of the same events (one line per event, the format
an application would write); LatticeLog strategies call the MCP server over stdio. Tokens are approximated as UTF-8
bytes / 4 for both; JSON may tokenize differently from plain text, which this does not measure.
"""

import argparse
import datetime
import json
import os
from pathlib import Path
import random
import re
import shutil
import subprocess
import sys

SERVICES = ["gateway", "orders", "inventory", "payments"]
STEPS = [("request.received", 9), ("order.validated", 5), ("inventory.reserved", 9), ("payment.authorized", 9),
         ("order.persisted", 9), ("cache.lookup", 5), ("event.published", 9), ("request.completed", 9)]
ENDPOINTS = ["/orders", "/orders/{id}", "/cart", "/checkout", "/inventory/{sku}", "/health"]
START = 1_767_258_000_000_000_000  # 2026-01-01T09:00:00Z
LEVELS = {5: "DEBUG", 9: "INFO", 13: "WARN", 17: "ERROR", 21: "FATAL"}
SECOND = 1_000_000_000


def stamp(ns):
    whole = datetime.datetime.fromtimestamp(ns // SECOND, datetime.timezone.utc)
    return whole.strftime("%Y-%m-%dT%H:%M:%S") + ".%09dZ" % (ns % SECOND)


def minute(ns):
    """What a person reports: the time to the minute (the strategies get only this)."""
    return datetime.datetime.fromtimestamp(ns // SECOND, datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:00Z")


def parse(text):
    whole = datetime.datetime.strptime(text[:19], "%Y-%m-%dT%H:%M:%S").replace(tzinfo=datetime.timezone.utc)
    return int(whole.timestamp()) * SECOND


class Events:
    """Background traffic: interleaved requests of 4 to 12 events, ~12 events a second."""

    def __init__(self, records, seed, warn_rate=0.0, rare_rate=0.0):
        self.rng = random.Random(seed)
        self.warn_rate = warn_rate
        self.items = []  # (ns, order of insertion, record, tag)
        self.orders = 100_000
        rng, now, opened = self.rng, START, 0
        while len(self.items) < records:
            opened += 1
            self.request(now, failed=rng.random() < 0.005)
            now += int(rng.expovariate(1 / (0.6 * SECOND))) + 1
        self.items.sort(key=lambda item: (item[0], item[1]))
        del self.items[records:]
        self.end = self.items[-1][0]
        # A long tail of unrelated one-off events (each name once), as real logs have: rare is not relevant.
        at, job = START, 0
        while rare_rate and at < self.end:
            at += int(rng.expovariate(rare_rate / (60 * SECOND))) + 1
            job += 1
            self.single(at, rng.choice(SERVICES), 9, "job.%d.done" % job, "background job %d finished" % job,
                        [["job", job]])

    def add(self, ns, record, tag=None):
        self.items.append((ns, len(self.items), record, tag))

    def request(self, at, failed=False, failure=None, length=None, tag=None, service=None):
        rng = self.rng
        self.orders += 1
        order = self.orders
        trace = "%032x" % (rng.getrandbits(128) | 1)
        customer = "cus_%08x" % rng.getrandbits(28)
        endpoint = rng.choice(ENDPOINTS)
        length = length or rng.randint(4, 12)
        for step in range(length):
            at += int(rng.expovariate(1 / (0.08 * SECOND))) + 1
            last = step == length - 1
            event, level = STEPS[0] if step == 0 else STEPS[-1] if last else STEPS[1 + (step - 1) % 6]
            if not last and self.warn_rate and rng.random() < self.warn_rate:
                event, level = rng.choice(["cache.slow", "retry.scheduled", "queue.backlog"]), 13
            record = {"severity_number": level, "service": service or SERVICES[(step + order) % 4], "event": event,
                      "trace_id": trace, "attributes": [["orderId", order], ["customer", customer],
                                                        ["endpoint", endpoint],
                                                        ["elapsedMs", round(rng.expovariate(1 / 12), 3)]]}
            item_tag = None
            if last and (failed or failure):
                kind, message = failure or (rng.choice(["TimeoutError", "StockError"]),
                                            "upstream %s did not answer for order %d" % (SERVICES[order % 4], order))
                record.update(severity_number=17, event="request.failed",
                              exception={"type": kind, "message": message})
                item_tag = tag
            record["body"] = "%s for order %d on %s" % (record["event"], order, endpoint)
            self.add(at, record, item_tag)
        return order, trace, at

    def single(self, at, service, level, event, body, attributes, exception=None, tag=None):
        record = {"severity_number": level, "service": service, "event": event, "trace_id": None,
                  "attributes": attributes, "body": body}
        if exception:
            record["exception"] = exception
        self.add(at, record, tag)

    def finish(self):
        """Events in time order with their sequence numbers; tag -> sequences."""
        self.items.sort(key=lambda item: (item[0], item[1]))
        tags = {}
        for seq, (_, _, _, tag) in enumerate(self.items, 1):
            if tag:
                tags.setdefault(tag, set()).add(seq)
        return tags


def at_fraction(events, fraction):
    return events.items[int(len(events.items) * fraction)][0]


def scenario_order(events):
    at = at_fraction(events, 0.42)
    order, trace, _ = events.request(at, length=6, failure=(
        "PaymentDeclinedError", "card issuer did not answer after 3 attempts"), tag="error", service="payments")
    events.single(at + 300_000_000, "payments", 13, "payment.retry",
                  "payment retry 3 of 3 for order %d" % order, [["orderId", order], ["attempt", 3]], tag="retry")
    events.items[-1][2]["trace_id"] = trace
    return {"question": "A customer says order %d failed around %s. Why?" % (order, minute(at)),
            "id": order, "time": parse(minute(at)), "items": ["retry", "error"]}


def scenario_burst(events):
    at = at_fraction(events, 0.55)
    events.single(at, "inventory", 13, "db.pool.exhausted", "connection pool orders-db exhausted (20 of 20 in use, "
                  "57 waiting)", [["pool", "orders-db"], ["size", 20], ["waiting", 57]], tag="cause")
    t = at + 2 * SECOND
    for _ in range(70):
        events.request(t, length=3, failure=("DbTimeoutError", "query on orders-db timed out after 5000 ms"),
                       tag="burst", service="inventory")
        t += int(events.rng.uniform(0.5, 2.0) * SECOND)
    return {"question": "Alert: checkout error rate above 5 %% at %s. What is the cause?" % minute(at + 40 * SECOND),
            "time": parse(minute(at + 40 * SECOND)), "items": ["cause", "burst"]}


def scenario_config(events):
    at = at_fraction(events, 0.30)
    events.single(at, "payments", 9, "config.changed", "payments.timeout_ms changed from 30000 to 300 by deploy "
                  "2026.01.4", [["key", "payments.timeout_ms"], ["old", "30000"], ["new", "300"]], tag="cause")
    t = at + 5 * 60 * SECOND
    while t < events.end:
        order = events.orders + 1
        events.request(t, length=4, failure=("TimeoutError", "upstream payments did not answer for order %d" % order),
                       tag="effect", service="payments")
        t += int(events.rng.expovariate(1 / (25 * SECOND)))
    return {"question": "Since about %s payments time out more often than usual. What changed?"
            % minute(at + 10 * 60 * SECOND), "time": parse(minute(at + 10 * 60 * SECOND)), "items": ["cause", "effect"]}


def scenario_crash(events):
    at = events.end + SECOND
    events.single(at, "orders", 13, "memory.high", "heap at 95 % of 4096 MB after 41 GC pauses",
                  [["heap_mb", 3891], ["gc_pauses", 41]], tag="warning")
    events.single(at + 4 * SECOND, "orders", 21, "process.crash", "orders process exited",
                  [["exit_code", 137]], exception={"type": "OutOfMemoryError", "message": "Java heap space"},
                  tag="crash")
    return {"question": "The orders service just crashed. Why?", "recent": True, "items": ["warning", "crash"]}


SCENARIOS = {"order_failed": scenario_order, "error_burst": scenario_burst, "config_change": scenario_config,
             "recent_crash": scenario_crash}


def write(events, folder):
    """The same events as latticelog.jsonl (for the store) and as a plain-text application log."""
    contexts = {service: ref for ref, service in enumerate(SERVICES, 1)}
    with open(folder / "events.jsonl", "w", encoding="utf-8") as exchange, \
            open(folder / "app.log", "w", encoding="utf-8") as text:
        line = lambda value: exchange.write(json.dumps(value, separators=(",", ":")) + "\n")
        line({"type": "header", "format": "latticelog.jsonl", "version": 1})
        for service, ref in contexts.items():
            line({"type": "context", "ref": ref, "kind": "Resource", "attributes": [["service.name", service]]})
        for seq, (ns, _, record, _) in enumerate(events.items, 1):
            out = {"type": "record", "seq": str(seq), "time": stamp(ns), "severity_number": record["severity_number"],
                   "context": contexts[record["service"]], "event": record["event"], "body": record["body"],
                   "attributes": record["attributes"]}
            if record["trace_id"]:
                out["trace_id"] = record["trace_id"]
            if "exception" in record:
                out["exception"] = record["exception"]
            line(out)
            fields = " ".join("%s=%s" % (key, value) for key, value in record["attributes"])
            trace = " trace=%s" % record["trace_id"] if record["trace_id"] else ""
            error = " exception=%s: %s" % (record["exception"]["type"], record["exception"]["message"]) \
                if "exception" in record else ""
            text.write("%s %-5s [%s] %s: %s%s %s%s\n" % (stamp(ns)[:23] + "Z", LEVELS[record["severity_number"]],
                                                         record["service"], record["event"], record["body"], trace,
                                                         fields, error))


# Text strategies: a shell over app.log. Line n is the event with sequence n.

class Text:
    def __init__(self, path):
        self.lines = path.read_text(encoding="utf-8").splitlines(keepends=True)
        self.calls, self.bytes, self.seen = 0, 0, set()

    def show(self, numbers):
        self.calls += 1
        for n in numbers:
            self.bytes += len(self.lines[n - 1].encode())
            self.seen.add(n)

    def numbered(self):
        return range(1, len(self.lines) + 1)

    def time(self, n):
        return parse(self.lines[n - 1])

    def level(self, n):
        return self.lines[n - 1][25:30].strip()

    def event(self, n):
        line = self.lines[n - 1]
        start = line.index("] ") + 2
        return line[start:line.index(":", start)]


def text_tail(log, case):
    log.show(list(log.numbered())[-200:])


def text_grep_errors(log, case):
    """grep -E ' (WARN|ERROR|FATAL) ' app.log | tail -n 200"""
    log.show([n for n in log.numbered() if log.level(n) in ("WARN", "ERROR", "FATAL")][-200:])


def text_router(log, case):
    """What a careful shell user does with the question's hints."""
    if "id" in case:
        # grep the id, then the trace it belongs to.
        hits = [n for n in log.numbered() if str(case["id"]) in log.lines[n - 1]][:200]
        log.show(hits)
        traces = {m.group(1) for n in hits for m in [re.search(r"trace=(\w+)", log.lines[n - 1])] if m}
        log.show([n for n in log.numbered() if any(t in log.lines[n - 1] for t in traces) and n not in hits][:200])
    elif "time" in case:
        # The window from 10 minutes before to 2 after: warnings and errors, then the rarest event names.
        window = [n for n in log.numbered() if case["time"] - 600 * SECOND <= log.time(n) <= case["time"] + 120 * SECOND]
        log.show([n for n in window if log.level(n) in ("WARN", "ERROR", "FATAL")][:200])
        counts = {}
        for n in window:
            counts.setdefault(log.event(n), []).append(n)
        rare = sorted(counts.items(), key=lambda item: len(item[1]))[:5]
        log.calls += 1
        log.bytes += sum(len("%7d %s\n" % (len(ns), name)) for name, ns in counts.items())
        log.show([n for _, ns in rare if len(ns) <= 3 for n in ns])
    else:
        log.show([n for n in list(log.numbered())[-2000:] if log.level(n) in ("WARN", "ERROR", "FATAL")][-100:])


# LatticeLog strategies: a session with the MCP server.

class Mcp:
    def __init__(self, binary, store, compact=False):
        self.compact = compact
        self.process = subprocess.Popen([binary, "mcp", store, "--no-service"], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, text=True, encoding="utf-8")
        self.next = 0
        self.calls, self.bytes, self.seen, self.log = 0, 0, set(), []
        self.request("initialize", {"protocolVersion": "2025-11-25"})

    def request(self, method, params):
        self.next += 1
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.next, "method": method,
                                             "params": params}) + "\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())

    def call(self, name, **arguments):
        if self.compact:
            arguments["compact"] = True
        reply = self.request("tools/call", {"name": name, "arguments": arguments})["result"]
        text = reply["content"][0]["text"]
        self.calls += 1
        self.bytes += len(text.encode())
        self.log.append((name, arguments, len(text.encode())))
        if reply.get("isError"):
            raise RuntimeError("%s %s: %s" % (name, arguments, text))
        document = reply["structuredContent"]
        for row in (document.get("timeline") or []) + (document.get("events") or []) + [document.get("event") or {}]:
            reference = row.get("ref") or row.get("evidence_ref") if isinstance(row, dict) else None
            if reference:
                # A compact reply (MCP-05) keeps only the sequence; its prefix is in ref_prefix.
                self.seen.add(int(str(reference).rsplit("/e/", 1)[-1]))
        return document

    def close(self):
        self.process.stdin.close()
        self.process.wait()


def window(case, before=600, after=120):
    return {"since": stamp(case["time"] - before * SECOND)[:19] + "Z",
            "until": stamp(case["time"] + after * SECOND)[:19] + "Z"}


def last_minutes(mcp, minutes):
    end = parse(mcp.call("search_events", newest_first=True, limit=1)["events"][0]["time"])
    return {"since": stamp(end - minutes * 60 * SECOND)[:19] + "Z"}


def scope(mcp, case):
    if "id" in case:
        return {"where": "orderId = %d" % case["id"]}
    if "time" in case:
        return window(case)
    return last_minutes(mcp, 10)


def lattice_pack(mcp, case):
    """One context pack over the question's scope, default budget."""
    mcp.call("get_context_pack", **scope(mcp, case))


def lattice_scripted(mcp, case):
    """The tools in the order the guide suggests: find, then follow the relations."""
    if "id" in case:
        found = mcp.call("search_events", where="orderId = %d" % case["id"], limit=20)
        traces = {row.get("trace_id") or row.get("trace") for row in found.get("events") or []} - {None}
        for trace in sorted(traces)[:2]:
            mcp.call("get_trace", trace_id=trace)
        return
    where = scope(mcp, case)
    groups = mcp.call("get_error_groups", top=3, **where)["groups"] or []
    if groups:
        first = min(groups, key=lambda group: group["first_time"])["first_time"]
        before = {"since": stamp(parse(first) - 600 * SECOND)[:19] + "Z", "until": first}
        mcp.call("get_context_pack", where="severity >= 13", budget_bytes=16_384, **before)
    mcp.call("get_context_pack", budget_bytes=16_384, **where)


def lattice_rare(mcp, case):
    """The rare kinds of event of the scope (MCP-06), then a context pack of it. Needs a binary with get_rare_events."""
    where = scope(mcp, case)
    if "id" not in case:
        mcp.call("get_rare_events", top=10, **where)
    mcp.call("get_context_pack", budget_bytes=16_384, **where)


def lattice_delta(mcp, case):
    """A chain that narrows first and widens after, never paying twice for an event."""
    token = None

    def step(**arguments):
        nonlocal token
        if token:
            arguments["delivered_token"] = token
        document = mcp.call("get_evidence_delta", budget_bytes=16_384, **arguments)
        token = document["delivery"]["delivered_token"]
        return document

    if "id" in case:
        first = step(where="orderId = %d" % case["id"])
        for trace in sorted({row["trace"] for row in first["timeline"] if row.get("trace")})[:2]:
            step(trace_id=trace)
        return
    where = scope(mcp, case)
    step(where="severity >= 13", **where)
    step(**where)
    if "time" in case:
        step(**window(case, before=1800))


TEXT = {"tail-200": text_tail, "grep-warn-error": text_grep_errors, "shell-router": text_router}
LATTICE = {"context-pack": lattice_pack, "scripted-tools": lattice_scripted, "evidence-delta": lattice_delta,
           "rare-then-pack": lattice_rare}


def found(seen, case, tags):
    return [item for item in case["items"] if seen & tags[item]]


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--binary", required=True)
    parser.add_argument("--work", required=True, type=Path)
    parser.add_argument("--records", type=int, default=100_000)
    parser.add_argument("--seed", type=int, default=7)
    parser.add_argument("--warn-rate", type=float, default=0.0,
                        help="share of ordinary request steps logged as unrelated warnings (background noise)")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--rare-rate", type=float, default=0.0,
                        help="unrelated one-off events (each a new event name) per minute of log (background noise)")
    parser.add_argument("--compact", action="store_true", help="LatticeLog calls ask for compact replies (MCP-05)")
    parser.add_argument("--strategies", help="comma-separated subset of the strategies (default: all)")
    args = parser.parse_args()
    if args.strategies:
        chosen = set(args.strategies.split(","))
        for table in (TEXT, LATTICE):
            for name in list(table):
                if name not in chosen:
                    del table[name]
    results = []
    for number, (name, inject) in enumerate(SCENARIOS.items()):
        folder = args.work / ("%s-%d-%g-%g" % (name, args.records, args.warn_rate, args.rare_rate))
        folder.mkdir(parents=True, exist_ok=True)
        events = Events(args.records, args.seed + number, args.warn_rate, args.rare_rate)
        case = inject(events)
        tags = events.finish()
        write(events, folder)
        store = folder / "store"
        if store.exists():
            shutil.rmtree(store)
        subprocess.run([args.binary, "import", store, folder / "events.jsonl", "--format", "llog-jsonl"],
                       check=True, capture_output=True)
        (folder / "events.jsonl").unlink()
        log_bytes = (folder / "app.log").stat().st_size
        print("%s: %d events, %d MB of text; %s" % (name, len(events.items), log_bytes >> 20, case["question"]),
              file=sys.stderr)
        for strategy, run in TEXT.items():
            log = Text(folder / "app.log")
            run(log, case)
            results.append(row(name, case, "text", strategy, log.calls, log.bytes, found(log.seen, case, tags),
                               log_bytes))
        for strategy, run in LATTICE.items():
            mcp = Mcp(args.binary, str(store), args.compact)
            try:
                run(mcp, case)
            finally:
                mcp.close()
            results.append(row(name, case, "latticelog", strategy, mcp.calls, mcp.bytes,
                               found(mcp.seen, case, tags), log_bytes, mcp.log))
        shutil.rmtree(folder)
    for result in results:
        print("%-14s %-10s %-16s calls %2d  tokens %7d  found %d/%d %s" % (
            result["scenario"], result["family"], result["strategy"], result["calls"], result["approx_tokens"],
            len(result["found"]), len(result["items"]), ",".join(result["found"])))
    if args.out:
        args.out.write_text(json.dumps({"records": args.records, "seed": args.seed, "warn_rate": args.warn_rate,
                                        "rare_rate": args.rare_rate,
                                        "compact": args.compact,
                                        "binary": args.binary,
                                        "method": __doc__.strip(), "results": results}, indent=1) + "\n")


def row(scenario, case, family, strategy, calls, read, items, log_bytes, log=None):
    result = {"scenario": scenario, "question": case["question"], "family": family, "strategy": strategy,
              "calls": calls, "bytes": read, "approx_tokens": (read + 3) // 4, "items": case["items"],
              "found": items, "log_bytes": log_bytes}
    if log:
        result["tool_calls"] = [{"tool": name, "arguments": arguments, "bytes": size} for name, arguments, size in log]
    return result


if __name__ == "__main__":
    main()
