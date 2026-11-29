"""Cross-language SDK checks against the native (Rust) server and CLI. Usage:

    python -I tests/sdk/interop.py --server <latticelog-server> --cli <latticelog> [--require] [CHECK ...]

Checks (all by default): python, rust, typescript, php, php-burst, python-local, rust-local, typescript-local.

Each server check writes records with an SDK while no server runs (they are spooled), then starts a server and ships
them; the server store must hold every record exactly once with its exact value types. The store is read back with
`latticelog export --format llog-jsonl`, which keeps the types. Each local check writes a service's logs in local mode
from two writers and asks the MCP server (`latticelog mcp --no-service`) for them by name.

A check whose interpreter or toolchain is missing is skipped with a note, or fails with --require (CI) unless it is
listed in --allow-skip."""
import argparse
import base64
import hashlib
import json
import math
import os
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.request

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WINDOWS = os.name == "nt"
TOKEN = "sdk-secret"


class Skip(Exception):
    pass


def find(*names):
    for name in names:
        path = shutil.which(name)
        if path:
            return path
    return None


def run(args, env=None, cwd=None, timeout=900, check=True):
    merged = dict(os.environ, **(env or {}))
    result = subprocess.run(args, env=merged, cwd=cwd, capture_output=True, text=True, encoding="utf-8",
                            errors="replace", timeout=timeout)
    output = result.stdout + result.stderr
    if check and result.returncode != 0:
        raise AssertionError(f"{' '.join(map(str, args))} exited with {result.returncode}\n{output}")
    return result.returncode, output


# ------------------------------------------------------------------ typed values of the latticelog.jsonl exchange

class U64(int):
    pass


class Uuid(str):
    pass


class Dec(str):
    pass


class Ts(int):
    pass


def value(v):
    if isinstance(v, list):
        return [value(x) for x in v]
    if not isinstance(v, dict):
        return v
    (key, inner), = v.items()
    if key == "$u64":
        return U64(int(inner))
    if key == "$f64bits":
        return struct.unpack(">d", bytes.fromhex(inner))[0]
    if key == "$f64":
        return float(inner)
    if key == "$bytes":
        return base64.b64decode(inner)
    if key == "$uuid":
        return Uuid(inner)
    if key == "$dec":
        return Dec(inner)
    if key == "$utf16le":
        return base64.b64decode(inner).decode("utf-16-le", "surrogatepass")
    if key == "$ts":
        return Ts(rfc3339_nanos(inner))
    if key == "$map":
        return {k: value(x) for k, x in inner}
    return v


def rfc3339_nanos(text):
    import datetime
    date, fraction = text.rstrip("Z").split(".") if "." in text else (text.rstrip("Z"), "0")
    seconds = datetime.datetime.fromisoformat(date).replace(tzinfo=datetime.timezone.utc).timestamp()
    return int(seconds) * 1_000_000_000 + int(fraction.ljust(9, "0")[:9])


def export(cli, store):
    """Records of a store, with attributes as a dict of typed values and the service name from the context chain."""
    _, text = run([cli, "export", store, "--format", "llog-jsonl", "--stdout"])
    contexts, schemas, records = {}, {}, []
    for line in text.splitlines():
        if not line.startswith("{"):
            continue
        doc = json.loads(line)
        if doc["type"] == "context":
            contexts[doc["ref"]] = doc
        elif doc["type"] == "schema":
            schemas[doc["ref"]] = doc
        elif doc["type"] == "record":
            doc["attrs"] = {k: value(v) for k, v in doc.get("attributes", [])}
            doc["service"] = service_of(contexts, doc.get("context"))
            if "body" not in doc and doc.get("schema") in schemas:
                doc["body"] = schemas[doc["schema"]].get("template")
            records.append(doc)
    return records


def service_of(contexts, ref):
    while ref is not None:
        context = contexts[ref]
        for key, v in context.get("attributes", []):
            if key == "service.name":
                return v
        ref = context.get("parent")
    return None


# ------------------------------------------------------------------ server

class Server:
    def __init__(self, server, data):
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        self.url = f"http://127.0.0.1:{port}"
        tokens = os.path.join(data, "..", "tokens.json")
        with open(tokens, "w", encoding="utf-8") as f:
            json.dump({"tokens": [{"id": "sdk", "sha256": hashlib.sha256(TOKEN.encode()).hexdigest(),
                                   "scopes": ["ingest"], "namespaces": ["acme/prod"]}]}, f)
        self.log = open(os.path.join(data, "..", "server.log"), "w", encoding="utf-8")
        self.process = subprocess.Popen([server, "serve", "--data", data, "--tokens", tokens, "--listen", self.url],
                                        env=dict(os.environ, LATTICELOG_ALLOW_INSECURE_HTTP="1"),
                                        stdout=self.log, stderr=subprocess.STDOUT)
        deadline = time.monotonic() + 60
        while True:
            try:
                with urllib.request.urlopen(self.url + "/v1/health", timeout=2) as r:
                    if r.status == 200:
                        return
            except OSError:
                pass  # Not listening yet: retry until the deadline.
            if self.process.poll() is not None or time.monotonic() > deadline:
                self.stop()
                with open(self.log.name, encoding="utf-8") as f:
                    raise AssertionError("the server did not start:\n" + f.read())
            time.sleep(0.1)

    def stop(self):
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(30)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        self.log.close()


def ship(args, offline, ship_with):
    """Spool offline, start a server, ship, stop it. Returns the server's records in acme/prod."""
    work = tempfile.mkdtemp(prefix="latticelog-sdk-")
    data = os.path.join(work, "data")
    os.makedirs(data)
    spool = os.path.join(work, "spool")
    run(offline(spool))
    server = Server(args.server, data)
    try:
        run(ship_with(spool, server.url))
    finally:
        server.stop()
    return work, spool, export(args.cli, os.path.join(data, "ns", "acme~prod"))


def assert_shipped(records, service, python_types):
    assert len(records) == 500, len(records)
    assert [r["attrs"]["i"] for r in records] == list(range(500))
    assert all(r["service"] == service for r in records), {r["service"] for r in records}
    special = records[300]
    a = special["attrs"]
    assert special["severity_number"] == 17, special
    assert special["body"] == "special {i}", special.get("body")
    assert special.get("operation_id") == "op-300", special
    assert special.get("trace_id") == "4bf92f3577b34da6a3ce929d0e0e4736", special
    exception = special.get("exception")
    assert exception and "payment failed" in exception.get("message", ""), exception
    assert len(exception.get("inner", [])) == 1, exception
    assert type(a["ratio"]) is float and a["ratio"] == 1.0, repr(a["ratio"])  # 1.0 stays a float
    assert math.isnan(a["nan"])
    assert a["raw"] == b"\x00\xff", a["raw"]  # PHP: invalid UTF-8 travels as bytes
    assert isinstance(a["when"], Ts) and a["when"] == 1_767_323_045_123_456_000, a["when"]
    assert isinstance(a["nested"], dict), a["nested"]
    assert a["unicode"] == "héllo 世界 🎉", a["unicode"]
    if not python_types:
        return
    assert isinstance(a["big"], U64), a["big"]
    assert isinstance(a["id"], Uuid), a["id"]
    assert isinstance(a["price"], Dec) and a["price"] == "19.990", a["price"]  # scale kept
    assert a["odd"] == "a\ud800b", ascii(a["odd"])  # lone surrogate preserved exactly


# ------------------------------------------------------------------ SDK toolchains

def python():
    exe = sys.executable or find("python3", "python")
    if not exe:
        raise Skip("python not found")
    return exe


def php():
    exe = find("php")
    if not exe:
        raise Skip("php not found")
    return exe


_rust_smoke = None


def rust_smoke():
    global _rust_smoke
    if _rust_smoke:
        return _rust_smoke
    cargo = find("cargo")
    if not cargo:
        raise Skip("cargo not found")
    manifest = os.path.join(REPO, "sdks", "rust", "Cargo.toml")
    _, text = run([cargo, "build", "--example", "smoke", "--no-default-features", "--features", "server",
                   "--manifest-path", manifest, "--message-format=json"])
    for line in text.splitlines():
        if '"compiler-artifact"' in line:
            doc = json.loads(line)
            if doc["target"]["name"] == "smoke" and doc.get("executable"):
                _rust_smoke = doc["executable"]
                return _rust_smoke
    raise AssertionError("cargo build produced no smoke executable")


_ts_smoke = None


def typescript_smoke():
    global _ts_smoke
    if _ts_smoke:
        return _ts_smoke
    node = find("node")
    if not node:
        raise Skip("node not found")
    sdk = os.path.join(REPO, "sdks", "typescript")
    tsc = os.path.join(sdk, "node_modules", "typescript", "bin", "tsc")
    if not os.path.exists(tsc):
        npm = find("npm.cmd", "npm") if WINDOWS else find("npm")
        if not npm:
            raise AssertionError("npm not found next to node: cannot install the TypeScript compiler")
        run([npm, "ci", "--no-audit", "--no-fund"], cwd=sdk)
    run([node, tsc, "-p", "tsconfig.json"], cwd=sdk)
    _ts_smoke = (node, os.path.join(sdk, "examples", "smoke.mjs"))
    return _ts_smoke


# ------------------------------------------------------------------ server checks

def check_python(args):
    py, script, sdk = python(), os.path.join(REPO, "tests", "sdk", "python_smoke.py"), os.path.join(REPO, "sdks", "python")
    _, spool, records = ship(args, lambda s: [py, "-I", script, sdk, "offline", s],
                             lambda s, url: [py, "-I", script, sdk, "ship", s, url + "/", TOKEN])
    assert_shipped(records, "py-orders", python_types=True)
    # The first process's file (records 1..300) is fully acknowledged and deleted; the second was still open.
    files = sorted(f for f in os.listdir(spool) if f.startswith("spool-") and f.endswith(".jsonl"))
    assert files == ["spool-00000000000000000301.jsonl"], files


def check_local_folder(spool):
    folder = os.path.join(spool, "p-1")
    files = sorted(f for f in os.listdir(folder) if f.startswith("latticelog-") and f.endswith(".jsonl"))
    assert files == ["latticelog-00000000000000000301.jsonl"], files
    with open(os.path.join(folder, "cursor.json"), encoding="utf-8") as f:
        assert f.read() == '{"committed_through":500}'
    return folder


def check_rust(args):
    smoke = rust_smoke()
    _, spool, records = ship(args, lambda s: [smoke, "offline", s], lambda s, url: [smoke, "ship", s, url, TOKEN])
    assert_shipped(records, "rs-orders", python_types=True)
    check_local_folder(spool)


def check_typescript(args):
    node, smoke = typescript_smoke()
    _, spool, records = ship(args, lambda s: [node, smoke, "offline", s],
                             lambda s, url: [node, smoke, "ship", s, url, TOKEN])
    assert_shipped(records, "ts-orders", python_types=True)
    folder = check_local_folder(spool)
    assert not os.path.exists(os.path.join(folder, "LOCK"))  # released at close


def check_php(args):
    exe, script, sdk = php(), os.path.join(REPO, "tests", "sdk", "php_smoke.php"), os.path.join(REPO, "sdks", "php", "src")
    _, _, records = ship(args, lambda s: [exe, script, sdk, "offline", s],
                         lambda s, url: [exe, script, sdk, "ship", s, url + "/", TOKEN])
    assert_shipped(records, "php-shop", python_types=False)


def check_php_burst(args):
    exe, script, sdk = php(), os.path.join(REPO, "tests", "sdk", "php_smoke.php"), os.path.join(REPO, "sdks", "php", "src")
    work = tempfile.mkdtemp(prefix="latticelog-sdk-")
    spool = os.path.join(work, "spool")
    workers = [subprocess.Popen([exe, script, sdk, "burst", spool, str(w)], stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT) for w in range(6)]
    for w in workers:
        out, _ = w.communicate(120)
        assert w.returncode == 0, out
    seqs = []
    for name in sorted(os.listdir(spool)):
        if name.startswith("spool-") and name.endswith(".jsonl"):
            with open(os.path.join(spool, name), encoding="utf-8") as f:
                seqs += [json.loads(line)["seq_n"] for line in f if line.strip()]
    assert seqs == list(range(1, 601)), seqs[:10]  # each sequence exactly once, appended in order under the lock
    data = os.path.join(work, "data")
    os.makedirs(data)
    server = Server(args.server, data)
    try:
        _, out = run([exe, os.path.join(REPO, "sdks", "php", "bin", "latticelog-ship.php"), spool, server.url + "/",
                      "acme/prod", "30"], env={"LATTICELOG_TOKEN": TOKEN})
    finally:
        server.stop()
    assert "committed through 600" in out, out
    records = export(args.cli, os.path.join(data, "ns", "acme~prod"))
    assert len(records) == 600, len(records)
    assert len({(r["attrs"]["worker"], r["attrs"]["n"]) for r in records}) == 600


# ------------------------------------------------------------------ local checks (MCP by source name)

class Mcp:
    def __init__(self, cli, root):
        self.env = dict(os.environ, LATTICELOG_CONFIG_DIR=os.path.join(root, "config"),
                        LATTICELOG_DATA_DIR=os.path.join(root, "data"))
        subprocess.run([cli, "roots", "add", os.path.join(root, "services")], env=self.env, check=True,
                       capture_output=True)
        self.process = subprocess.Popen([cli, "mcp", "--no-service", "--no-project"], env=self.env, cwd=root,
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
        self.next = 0
        self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                    "clientInfo": {"name": "interop", "version": "1"}})

    def request(self, method, params):
        self.next += 1
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params}) + "\n")
        self.process.stdin.flush()
        while True:
            line = self.process.stdout.readline()
            if not line:
                raise AssertionError("the MCP server closed its output")
            doc = json.loads(line)
            if doc.get("id") == self.next:
                assert "error" not in doc, doc
                return doc["result"]

    def tool(self, name, arguments):
        result = self.request("tools/call", {"name": name, "arguments": arguments})
        assert not result.get("isError"), result
        return result.get("structuredContent") or json.loads(result["content"][0]["text"])

    def close(self):
        self.process.stdin.close()
        self.process.wait(30)


def check_local(args, name, kind, write, quota_type, parse_type):
    root = tempfile.mkdtemp(prefix="latticelog-local-")
    os.makedirs(os.path.join(root, "services"))
    code, text = run(write(os.path.join(root, "services", name)), check=False)
    if code == 3:
        raise Skip("structlog not installed")
    assert code == 0, text
    mcp = Mcp(args.cli, root)
    try:
        sources = mcp.tool("list_sources", {})["sources"]
        assert len(sources) == 1, sources
        s = sources[0]
        assert (s["name"], s["kind"], s["processes"]) == (name, kind, 2), s
        assert s.get("environment") == "test", s
        assert s["records"] == 44, s  # 33 from the first writer, 11 from the second
        groups = mcp.tool("get_error_groups", {"source": name})["groups"]
        assert any(parse_type(g.get("exception_type") or "") and g.get("event") == "parse_failed" for g in groups), groups
        assert sum(g["count"] for g in groups if g.get("exception_type") == quota_type) == 2, groups  # one per process
        ev = mcp.tool("search_events", {"source": name, "where": "event = 'order_placed'", "limit": 1})["events"][0]
        assert ev["attributes"]["items"] == 7 and ev["attributes"]["total"] == 19.5, ev
    finally:
        mcp.close()


def check_python_local(args):
    py = python()
    script, sdk = os.path.join(REPO, "tests", "sdk", "python_local.py"), os.path.join(REPO, "sdks", "python")
    check_local(args, "py-svc", "python-local", lambda folder: [py, "-I", script, sdk, folder],
                "__main__.QuotaExceeded", lambda t: t == "json.decoder.JSONDecodeError")


def check_rust_local(args):
    smoke = rust_smoke()
    check_local(args, "rs-svc", "rust-local", lambda folder: [smoke, "local", folder],
                "smoke::QuotaExceeded", lambda t: t.endswith("ParseIntError"))


def check_typescript_local(args):
    node, smoke = typescript_smoke()
    check_local(args, "ts-svc", "typescript-local", lambda folder: [node, smoke, "local", folder],
                "QuotaExceeded", lambda t: t == "SyntaxError")


CHECKS = {
    "python": check_python,
    "rust": check_rust,
    "typescript": check_typescript,
    "php": check_php,
    "php-burst": check_php_burst,
    "python-local": check_python_local,
    "rust-local": check_rust_local,
    "typescript-local": check_typescript_local,
}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--server", required=True, help="path to latticelog-server")
    parser.add_argument("--cli", required=True, help="path to latticelog")
    parser.add_argument("--require", action="store_true", help="fail instead of skipping a missing toolchain")
    parser.add_argument("--allow-skip", default="", metavar="CHECKS",
                        help="comma-separated checks that may still be skipped with --require (e.g. php,php-burst)")
    parser.add_argument("checks", nargs="*", metavar="CHECK", help=", ".join(CHECKS))
    args = parser.parse_args()
    unknown = [c for c in args.checks if c not in CHECKS]
    if unknown:
        parser.error(f"unknown check(s) {', '.join(unknown)}; known: {', '.join(CHECKS)}")
    args.server, args.cli = os.path.abspath(args.server), os.path.abspath(args.cli)
    failed = 0
    for name in args.checks or CHECKS:
        started = time.monotonic()
        try:
            CHECKS[name](args)
            print(f"ok    {name} ({time.monotonic() - started:.1f}s)", flush=True)
        except Skip as skip:
            print(f"skip  {name}: {skip}", flush=True)
            failed += args.require and name not in args.allow_skip.split(",")
        except Exception as error:  # noqa: BLE001 - report every check
            print(f"FAIL  {name}: {type(error).__name__}: {error}", flush=True)
            failed += 1
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
