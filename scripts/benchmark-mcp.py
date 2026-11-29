"""Measure MCP evidence latency and UTF-8 payload sizes against the same demo stores."""

import argparse
import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


def call(process, request_id, method, params):
    request = {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
    started = time.perf_counter()
    process.stdin.write((json.dumps(request) + "\n").encode("utf-8"))
    process.stdin.flush()
    line = process.stdout.readline()
    elapsed_ms = (time.perf_counter() - started) * 1000
    if not line:
        raise RuntimeError("MCP process ended before sending its reply")
    reply = json.loads(line)
    if reply.get("id") != request_id or "error" in reply or reply["result"].get("isError"):
        raise RuntimeError(f"unexpected tool reply: {reply}")
    return reply["result"], len(line), elapsed_ms


def measure(binary, folder, environment, repeats, continuation=False):
    scenarios = {
        "context": ("get_context_pack", {"source": "*", "budget_bytes": 32_000}),
        "small_context": ("get_context_pack", {"source": "*", "budget_bytes": 2_000}),
        "group_errors": ("get_error_groups", {"source": "*", "top": 10}),
        "search": ("search_events", {"source": "*", "where": "level >= WARN", "limit": 50}),
    }
    if continuation:
        scenarios["continuation"] = ("get_context_pack", {"source": "*", "budget_bytes": 32_000})
    with subprocess.Popen(
        [str(binary), "mcp", "--no-service"],
        cwd=folder, env=environment, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as process:
        try:
            call(process, 0, "initialize", {"protocolVersion": "2025-06-18"})
            results = {}
            for scenario, (name, arguments) in scenarios.items():
                samples = []
                wire_bytes = None
                payload_bytes = None
                token = None
                matched = None
                severity = None
                for i in range(repeats + 1):
                    request = arguments
                    if scenario == "continuation":
                        if token is None:
                            seed, _, _ = call(process, "seed", "tools/call", {"name": name, "arguments": arguments})
                            document = seed["structuredContent"]
                            coverage = document["coverage"]
                            token = coverage.get("continuation_token")
                            if not token:
                                raise RuntimeError("continuation requires a v2 baseline and larger demo stores")
                            matched = coverage["matched_events"]
                            assert isinstance(matched, int)
                            severity = document["summary"]["by_severity"]
                        request = {**arguments, "continuation_token": token}
                    result, received, elapsed = call(
                        process, i + 1, "tools/call", {"name": name, "arguments": request}
                    )
                    document = result["structuredContent"]
                    structured = len(result["content"][0]["text"].encode("utf-8"))
                    coverage = document.get("coverage", {})
                    if document.get("context_version") == "2":
                        assert structured == coverage["structured_bytes"]
                        assert structured <= arguments["budget_bytes"]
                    if scenario == "continuation":
                        assert coverage["candidate_page_continued"] and coverage["matched_events"] == matched
                        assert document["summary"]["by_severity"] == severity
                        token = coverage.get("continuation_token")
                    if i:
                        samples.append(elapsed)
                    wire_bytes = received
                    payload_bytes = structured
                results[scenario] = {
                    "p50_ms": round(statistics.median(samples), 3),
                    "p95_ms": round(sorted(samples)[math.ceil(len(samples) * 0.95) - 1], 3),
                    "mcp_wire_bytes": wire_bytes,
                    "structured_bytes": payload_bytes,
                }
            return results
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda path: Path(path).resolve())
    parser.add_argument("--baseline", type=lambda path: Path(path).resolve())
    parser.add_argument("--orders", type=int, default=12_500, help="orders per source")
    parser.add_argument("--repeats", type=int, default=10)
    parser.add_argument("--continuation", action="store_true", help="also time resumed context pages")
    args = parser.parse_args()
    if args.orders < 1 or args.repeats < 1:
        parser.error("orders and repeats must be positive")
    with tempfile.TemporaryDirectory(prefix="llog-mcp-benchmark-") as work:
        folder = Path(work)
        environment = dict(
            os.environ,
            LATTICELOG_CONFIG_DIR=str(folder / "config"),
            LATTICELOG_DATA_DIR=str(folder / "data"),
            LATTICELOG_NO_SERVICE="1",
        )
        sources = folder / "sources"
        for name in ("a", "b"):
            subprocess.run(
                [str(args.binary), "demo", str(sources / name), "--orders", str(args.orders)],
                cwd=folder, env=environment, stdout=subprocess.DEVNULL, check=True,
            )
        subprocess.run(
            [str(args.binary), "roots", "add", str(sources)],
            cwd=folder, env=environment, stdout=subprocess.DEVNULL, check=True,
        )
        results = {"orders_per_source": args.orders, "repeats": args.repeats}
        if args.baseline:
            results["baseline"] = measure(args.baseline, folder, environment, args.repeats, args.continuation)
        results["native"] = measure(args.binary, folder, environment, args.repeats, args.continuation)
        print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
