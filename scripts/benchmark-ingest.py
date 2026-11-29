"""Measure SDK emission, collector ingestion and query visibility on loopback."""

import argparse
from contextlib import ExitStack, contextmanager
import ctypes
import datetime
import hashlib
import json
import math
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import urlencode
from urllib.request import Request, urlopen


NAMESPACE = "bench/ingest"
PROBE_EVERY = 64
POLL_SECONDS = 0.010
MCP_SECONDS = 0.050
CASES = {
    "solo-burst": (1, False, False, "fsync", 100),
    "four-burst": (4, False, False, "fsync", 100),
    "four-burst-mcp": (4, True, False, "fsync", 100),
    "paced-mcp": (4, True, True, "fsync", 100),
    "paced-mcp-os": (4, True, True, "os", 100),
    "paced-mcp-no-linger": (4, True, True, "fsync", 0),
}


def percentiles(samples):
    if not samples:
        return None
    ordered = sorted(samples)
    return {f"p{p}": round(ordered[math.ceil(len(ordered) * p / 100) - 1], 3) for p in (50, 95, 99)}


def nanos(timestamp):
    whole, _, fraction = timestamp.removesuffix("Z").partition(".")
    seconds = datetime.datetime.fromisoformat(whole).replace(tzinfo=datetime.timezone.utc).timestamp()
    return int(seconds) * 1_000_000_000 + int(fraction.ljust(9, "0"))


def http(endpoint, path, token, **parameters):
    url = endpoint + path + ("?" + urlencode(parameters) if parameters else "")
    with urlopen(Request(url, headers={"Authorization": f"Bearer {token}"}), timeout=10) as reply:
        return json.load(reply)


@contextmanager
def collector(binary, data, token, env):
    tokens = data.parent / "tokens.json"
    tokens.write_text(json.dumps({"tokens": [{
        "id": "benchmark", "sha256": hashlib.sha256(token.encode()).hexdigest(),
        "namespaces": [NAMESPACE], "scopes": ["ingest", "read", "admin"],
    }]}), encoding="utf-8")
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        endpoint = f"http://127.0.0.1:{listener.getsockname()[1]}"
    log_path = data.parent / "server.log"
    with log_path.open("wb") as log, subprocess.Popen([
        binary, "serve", "--data", data, "--tokens", tokens, "--listen", endpoint, "--stdin-shutdown",
    ], stdin=subprocess.PIPE, stdout=log, stderr=subprocess.STDOUT, env=env) as process:
        try:
            deadline = time.monotonic() + 15
            while True:
                try:
                    http(endpoint, "/v1/health", token)
                    break
                except OSError:
                    if process.poll() is not None or time.monotonic() >= deadline:
                        raise RuntimeError(f"collector startup failed\n{log_path.read_text(errors='replace')}")
                    time.sleep(0.025)
            yield process, endpoint
        finally:
            if process.poll() is None:
                process.stdin.close()
                try:
                    process.wait(10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def peak_sampler():
    if os.name != "nt":
        def read(pid):
            try:
                for line in Path(f"/proc/{pid}/status").read_bytes().splitlines():
                    if line.startswith(b"VmHWM:"):
                        return int(line.split()[1]) * 1024
            except FileNotFoundError:
                pass  # The process already exited; its peak is no longer readable.
            return 0
        return read

    import ctypes.wintypes as wintypes

    class Counters(ctypes.Structure):
        _fields_ = [
            ("size", wintypes.DWORD), ("faults", wintypes.DWORD),
            ("peak", ctypes.c_size_t), ("working", ctypes.c_size_t),
            ("peak_paged", ctypes.c_size_t), ("paged", ctypes.c_size_t),
            ("peak_nonpaged", ctypes.c_size_t), ("nonpaged", ctypes.c_size_t),
            ("pagefile", ctypes.c_size_t), ("peak_pagefile", ctypes.c_size_t),
        ]

    kernel = ctypes.WinDLL("kernel32")
    open_process = kernel.OpenProcess
    open_process.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    open_process.restype = wintypes.HANDLE
    close = kernel.CloseHandle
    close.argtypes = [wintypes.HANDLE]
    read_counters = ctypes.WinDLL("psapi").GetProcessMemoryInfo
    read_counters.argtypes = [wintypes.HANDLE, ctypes.POINTER(Counters), wintypes.DWORD]
    read_counters.restype = wintypes.BOOL

    def read(pid):
        handle = open_process(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
        if not handle:
            return 0
        try:
            stats = Counters()
            stats.size = ctypes.sizeof(stats)
            return stats.peak if read_counters(handle, ctypes.byref(stats), stats.size) else 0
        finally:
            close(handle)
    return read


def background_reader(process, stop, samples, errors):
    try:
        request_id = 0
        while not stop.is_set():
            request_id += 1
            request = {"jsonrpc": "2.0", "id": request_id, "method": "tools/call", "params": {
                "name": "get_context_pack", "arguments": {
                    "where": "level >= ERROR", "budget_bytes": 8_000, "max_events": 12,
                },
            }}
            started = time.perf_counter_ns()
            process.stdin.write((json.dumps(request) + "\n").encode())
            process.stdin.flush()
            line = process.stdout.readline()
            elapsed = (time.perf_counter_ns() - started) / 1_000_000
            result = json.loads(line)["result"]
            if result["isError"] or result["structuredContent"]["coverage"]["partial_results"]:
                errors.append(str(result["content"][0]["text"])[:400])
            else:
                samples.append(elapsed)
            stop.wait(MCP_SECONDS)
    except (OSError, ValueError, KeyError) as error:
        if not stop.is_set():
            errors.append(str(error))


def benchmark(args, name):
    producers, with_mcp, paced, ack, linger = CASES[name]
    rate = args.rate if paced else 0
    expected_probes = producers * ((args.records + PROBE_EVERY - 1) // PROBE_EVERY)
    with tempfile.TemporaryDirectory(prefix="latticelog-ingest-") as temporary, ExitStack() as stack:
        folder = Path(temporary)
        data = folder / "data"
        store = data / "ns" / NAMESPACE.replace("/", "~")
        token = secrets.token_hex(24)
        env = dict(os.environ, LATTICELOG_DATA_DIR=str(folder / "local-data"),
                   LATTICELOG_CONFIG_DIR=str(folder / "config"), LATTICELOG_NO_SERVICE="1",
                   LATTICE_BENCH_TOKEN=token)
        subprocess.run([args.cli, "init", store], env=env, stdout=subprocess.DEVNULL, check=True, timeout=10)
        server, endpoint = stack.enter_context(collector(args.server, data, token, env))
        processes = []
        start_ns = time.time_ns() + 1_000_000_000
        for producer in range(producers):
            cmd = [args.producer, folder / f"spool-{producer}", endpoint, str(producer), str(args.records),
                   str(rate), str(start_ns), ack, str(linger)]
            processes.append(stack.enter_context(subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE,
                                                                   stderr=subprocess.PIPE)))
        mcp = stack.enter_context(subprocess.Popen([args.cli, "mcp", "--no-service", store], env=env,
                                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                                  stderr=subprocess.DEVNULL)) if with_mcp else None
        stop = threading.Event()
        reads, mcp_errors = [], []
        reader = threading.Thread(target=background_reader, args=(mcp, stop, reads, mcp_errors)) if mcp else None
        peak = peak_sampler()
        tracked = [server, *processes] + ([mcp] if mcp else [])
        peaks = {process.pid: 0 for process in tracked}

        def monitor():
            while not stop.is_set():
                for process in tracked:
                    peaks[process.pid] = max(peaks[process.pid], peak(process.pid))
                stop.wait(0.025)

        monitor_thread = threading.Thread(target=monitor)
        monitor_thread.start()
        last = 0
        probe_ids = set()
        visibility, before_receive, after_receive, scheduled = [], [], [], []
        time.sleep(max(0, (start_ns - time.time_ns()) / 1_000_000_000))
        if reader:
            reader.start()
        finished_at = None
        deadline = time.monotonic() + (args.records / rate if rate else 0) + 65
        try:
            while time.monotonic() < deadline:
                if all(process.poll() is not None for process in processes) and finished_at is None:
                    finished_at = time.monotonic()
                result = http(endpoint, "/v1/search", token, ns=NAMESPACE, order="asc", limit=512,
                              where=f"seq > {last} AND event = 'bench_probe'")
                seen = time.time_ns()
                if result["coverage"]["partial_results"]:
                    raise RuntimeError(f"probe query was partial: {result['coverage']}")
                for event in result["events"]:
                    last = int(event["ref"].rsplit("/", 1)[1])
                    emitted = nanos(event["time"])
                    received = nanos(event["observed_time"])
                    attributes = event["attributes"]
                    probe_ids.add((attributes["producer"], attributes["order_id"]))
                    visibility.append((seen - emitted) / 1_000_000)
                    before_receive.append((received - emitted) / 1_000_000)
                    after_receive.append((seen - received) / 1_000_000)
                    if paced:
                        scheduled.append((seen - attributes["scheduled_ns"]) / 1_000_000)
                if finished_at is not None and (len(probe_ids) >= expected_probes or time.monotonic() - finished_at > 1):
                    break
                if not result["coverage"]["truncated"]:
                    time.sleep(POLL_SECONDS)
            else:
                raise RuntimeError("producers or visibility probe exceeded the run deadline")
        finally:
            stop.set()
            monitor_thread.join()
            if reader:
                reader.join(5)
                if reader.is_alive():
                    mcp.terminate()
                    reader.join()
                if mcp.poll() is None:
                    mcp.stdin.close()
                    mcp.wait(5)
            for process in processes:
                if process.poll() is None:
                    process.kill()
        summaries = []
        for process in processes:
            stdout, stderr = process.communicate(timeout=5)
            if process.returncode != 0:
                raise RuntimeError(f"producer exited with {process.returncode}: {stderr.decode(errors='replace')}")
            summaries.append(json.loads(stdout))
        if mcp_errors:
            raise RuntimeError(f"MCP reader errors: {mcp_errors[:3]}")
        status = http(endpoint, "/v1/health", token)["namespaces"][NAMESPACE]
        emitted = sum(item["records"] for item in summaries)
        committed = sum(item["committed"] for item in summaries)
        dropped = {key: sum(item[key] for item in summaries) for key in (
            "dropped_saturation", "dropped_write_error", "dropped_spool_full", "dropped_after_close",
        )}
        if committed != status["records_stored"] or committed + sum(dropped.values()) != emitted:
            raise RuntimeError(f"record accounting mismatch: {summaries}, {status}")
        if len(visibility) != len(probe_ids) or (not sum(dropped.values()) and len(probe_ids) != expected_probes):
            raise RuntimeError(f"saw {len(visibility)} samples, {len(probe_ids)} unique, expected {expected_probes}")
        if (not visibility or not all(item["shipped"] for item in summaries)
                or min(min(before_receive), min(after_receive)) < 0):
            raise RuntimeError("incomplete delivery or stepped wall clock during latency sampling")
        elapsed = (max(item["confirmed_ns"] for item in summaries) - min(item["first_emit_ns"] for item in summaries)) / 1e9
        return {
            "case": name, "records": emitted, "stored": committed, "losses": dropped,
            "producers": producers, "offered_rate_per_producer": rate, "ack": ack, "linger_ms": linger,
            "delivered_per_second": round(committed / elapsed), "visibility_samples": len(probe_ids),
            "latency_ms": {"emit_to_visible": percentiles(visibility), "emit_to_received": percentiles(before_receive),
                           "received_to_visible": percentiles(after_receive), "scheduled_to_visible": percentiles(scheduled),
                           "mcp": percentiles(reads)},
            "mcp_queries": len(reads), "collector_batches": status["batches_stored"],
            "collector_fsyncs": status["flushes"], "collector_duplicates": status["batches_duplicate"],
            "ship_retries": sum(item["retries"] for item in summaries),
            "max_drain_ms": round(max((item["confirmed_ns"] - item["last_emit_ns"]) / 1e6 for item in summaries), 3),
            "worst_producer_schedule_p99_ms": round(max((item["schedule_p99_ns"] or 0) / 1e6 for item in summaries), 3),
            "peak_rss_mib": {"collector": round(peaks[server.pid] / 2**20, 2),
                             "producer_max": round(max(peaks[process.pid] for process in processes) / 2**20, 2),
                             "mcp": round(peaks[mcp.pid] / 2**20, 2) if mcp else None},
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("cli", "server", "producer"):
        parser.add_argument(f"--{name}", required=True, type=lambda path: Path(path).resolve())
    parser.add_argument("--records", type=int, default=50_000, help="records for each producer")
    parser.add_argument("--rate", type=int, default=10_000, help="scheduled records/s for each paced producer")
    parser.add_argument("--repeats", type=int, default=2)
    parser.add_argument("--case", action="append", choices=CASES)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if min(args.records, args.rate, args.repeats) < 1:
        parser.error("records, rate and repeats must be positive")
    results = []
    for case in args.case or CASES:
        for repeat in range(1, args.repeats + 1):
            print(f"{case}, trial {repeat}", file=sys.stderr, flush=True)
            results.append(dict(benchmark(args, case), trial=repeat))
    document = json.dumps({"platform": sys.platform, "results": results}, indent=2) + "\n"
    if args.output:
        args.output.write_text(document, encoding="utf-8")
    else:
        print(document, end="")


if __name__ == "__main__":
    main()
