"""Deterministic microservice workload in the canonical latticelog.jsonl exchange format.

    python workload.py OUTPUT.jsonl --records 1000000 [--seed 1]

Four services handle interleaved requests. Each request is one trace of 4 to 12 records with spans, an orderId
(int, high cardinality), a customer (uuid-like string), an endpoint (low cardinality), a duration (float) and a
correlation id. About 0.5 % of the requests fail with an exception. The output depends only on the arguments.
"""

import argparse
import datetime
import heapq
import json
import random

SERVICES = ["gateway", "orders", "inventory", "payments"]
STEPS = [("request.received", 9), ("order.validated", 5), ("inventory.reserved", 9), ("payment.authorized", 9),
         ("order.persisted", 9), ("cache.lookup", 5), ("event.published", 9), ("request.completed", 9)]
ENDPOINTS = ["/orders", "/orders/{id}", "/cart", "/checkout", "/inventory/{sku}", "/health"]
START = 1_767_258_000_000_000_000  # 2026-01-01T09:00:00Z


def stamp(ns):
    whole = datetime.datetime.fromtimestamp(ns // 1_000_000_000, datetime.timezone.utc)
    return whole.strftime("%Y-%m-%dT%H:%M:%S") + ".%09dZ" % (ns % 1_000_000_000)


def generate(records, seed, out):
    rng = random.Random(seed)
    line = lambda value: out.write(json.dumps(value, separators=(",", ":")) + "\n")
    line({"type": "header", "format": "latticelog.jsonl", "version": 1})
    for ref, service in enumerate(SERVICES, 1):
        line({"type": "context", "ref": ref, "kind": "Resource", "attributes": [
            ["service.name", service], ["service.version", "2.4.1"], ["host.name", "node-%d" % ref]]})
    queue, trace_count, written, clock = [], 0, 0, START
    truth = {"traces": [], "orders": [], "failed": 0}

    def open_trace(now):
        nonlocal trace_count
        trace_count += 1
        failed = rng.random() < 0.005
        truth["failed"] += failed
        trace = "%032x" % (rng.getrandbits(128) | 1)
        order = 100_000 + trace_count
        if trace_count % 1000 == 500:
            truth["traces"].append(trace)
            truth["orders"].append(order)
        customer = "cus_%08x" % rng.getrandbits(28)
        correlation = "req-%012x" % rng.getrandbits(48)
        endpoint = rng.choice(ENDPOINTS)
        at, length = now, rng.randint(4, 12)
        for step in range(length):
            at += int(rng.expovariate(1 / 8e6)) + 1
            heapq.heappush(queue, (at, trace_count, step, length, trace, order, customer, correlation, endpoint, failed))

    next_open = START
    while written < records:
        while len(queue) < 400 or queue[0][0] >= next_open:
            open_trace(next_open)
            next_open += int(rng.expovariate(1 / 2e6)) + 1
        at, number, step, length, trace, order, customer, correlation, endpoint, failed = heapq.heappop(queue)
        clock = max(clock, at)
        written += 1
        last = step == length - 1
        event, level = STEPS[0] if step == 0 else STEPS[-1] if last else STEPS[1 + (step - 1) % 6]
        attributes = [["orderId", order], ["customer", customer], ["endpoint", endpoint],
                      ["elapsedMs", round(rng.expovariate(1 / 12), 3)], ["attempt", 1 + (rng.random() < 0.02)]]
        record = {"type": "record", "seq": str(written), "time": stamp(at), "severity_number": level,
                  "context": 1 + (step + number) % 4, "event": event, "trace_id": trace,
                  "span_id": "%016x" % (rng.getrandbits(64) | 1), "correlation_id": correlation}
        if failed and last:
            record["severity_number"], record["event"] = 17, "request.failed"
            record["exception"] = {"type": rng.choice(["TimeoutError", "StockError"]),
                                   "message": "upstream %s did not answer for order %d" % (SERVICES[number % 4], order)}
        record["body"] = "%s for order %d on %s" % (record["event"], order, endpoint)
        record["attributes"] = attributes
        line(record)
    truth["trace_count"] = trace_count
    return truth


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("output")
    parser.add_argument("--records", type=int, default=100_000)
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()
    with open(args.output, "w", encoding="utf-8", newline="\n") as out:
        truth = generate(args.records, args.seed, out)
    with open(args.output + ".truth.json", "w", encoding="utf-8") as out:
        json.dump(truth, out)
    print(json.dumps({"records": args.records, "traces": truth["trace_count"], "failed_traces": truth["failed"]}))
