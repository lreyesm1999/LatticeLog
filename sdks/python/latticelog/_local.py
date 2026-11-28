"""Local mode (no server): a service writes official ``latticelog.jsonl`` v1 documents into its own folder.

Layout (specs/local-sources.md)::

    <folder>/latticelog.source.json          manifest: service, environment, format version, producer id
    <folder>/p-1/LOCK                         held by the process that writes p-1 (one subfolder per live process)
    <folder>/p-1/process.json                 {"producer_id": ...} of this process folder
    <folder>/p-1/latticelog-<first seq>.jsonl self-contained latticelog.jsonl documents (header, contexts, records)

Every record carries a dense ``seq`` per process folder. A process reuses the first unlocked process folder (so the
number of folders stays at the number of concurrent processes) and continues its sequence. Standard library only."""
from __future__ import annotations

import datetime as _dt
import json
import os
import threading
import time
import uuid

from ._jsonl import dumps

MANIFEST = "latticelog.source.json"
SOURCE_FORMAT = "latticelog.source"
SOURCE_VERSION = 1
_PREFIX, _SUFFIX = "latticelog-", ".jsonl"


class _ProcessLock:
    """Exclusive, non-blocking lock on <dir>/LOCK held for the life of the process (released by the OS on exit)."""

    def __init__(self, directory: str):
        self.path = os.path.join(directory, "LOCK")
        self._f = open(self.path, "a+b")
        try:
            if os.name == "nt":
                import msvcrt
                self._f.seek(0)
                msvcrt.locking(self._f.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(self._f.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            self._f.close()
            raise

    def release(self):
        try:
            if os.name == "nt":
                import msvcrt
                self._f.seek(0)
                msvcrt.locking(self._f.fileno(), msvcrt.LK_UNLCK, 1)
            else:
                import fcntl
                fcntl.flock(self._f.fileno(), fcntl.LOCK_UN)
        except OSError:
            # Already unlocked, or the handle is gone: closing the file below releases the lock either way.
            pass
        self._f.close()


def _seconds(v) -> float | None:
    if v is None:
        return None
    if isinstance(v, _dt.timedelta):
        return v.total_seconds()
    return float(v)


class LocalStore:
    """Duck-types the server spool (append/flush/close/next_seq/dropped) so ``Logger`` works unchanged."""

    def __init__(self, folder: str, service: str, environment: str | None = None, durability: str = "balanced",
                 max_age=None, max_bytes: int | None = None, file_max_bytes: int = 16 * 1024 * 1024):
        if durability not in ("fast", "balanced", "durable"):
            raise ValueError("durability must be fast, balanced or durable")
        if not service or not isinstance(service, str):
            raise ValueError("service is required")
        self.folder = os.path.abspath(folder)
        self.service = service
        self.environment = environment
        self.durability = durability
        self.max_age = _seconds(max_age)
        self.max_bytes = max_bytes
        self.file_max_bytes = file_max_bytes
        self.dropped = 0
        self._lock = threading.Lock()
        os.makedirs(self.folder, exist_ok=True)
        self.manifest = self._ensure_manifest()
        self._file = None
        self._acquire_process_folder()
        if hasattr(os, "register_at_fork"):
            # A forked child must not share the parent's folder, file or sequence: it takes its own process folder.
            os.register_at_fork(after_in_child=self._after_fork)

    # ------------------------------------------------------------------ manifest and process folders

    def _ensure_manifest(self) -> dict:
        """Reads the folder's manifest, creating it if absent. Processes starting together all end up with one manifest
        (one producer id): it is written whole to a private temp file and then linked into place, so its name never
        points at an empty or half-written file."""
        path = os.path.join(self.folder, MANIFEST)
        while True:
            m = _read_manifest(path)
            if m is not None:
                break
            if _create_manifest(path, self._new_manifest()):
                return self._read_back(path)
            # Lost the race: another process created it between our read and our create. Read theirs.
        if m.get("format") != SOURCE_FORMAT or m.get("version") != SOURCE_VERSION:
            raise ValueError(f"{path}: not a {SOURCE_FORMAT} v{SOURCE_VERSION} manifest")
        if m.get("service") != self.service:
            raise ValueError(f"{self.folder} belongs to service {m.get('service')!r}, not {self.service!r}; use one folder per service")
        if self.environment is not None and m.get("environment") != self.environment:
            m["environment"] = self.environment
            _atomic_write(path, json.dumps(m, indent=2))
        return m

    def _read_back(self, path: str) -> dict:
        m = _read_manifest(path)
        if m is None:  # created a moment ago and already gone: someone deleted the folder under us
            raise OSError(f"{path}: manifest disappeared right after it was created")
        return m

    def _new_manifest(self) -> dict:
        return {
            "format": SOURCE_FORMAT,
            "version": SOURCE_VERSION,
            "service": self.service,
            "environment": self.environment,
            "data_format": "latticelog.jsonl",
            "data_version": 1,
            "producer_id": uuid.uuid4().hex,
            "layout": "process-folders",
            "created": _dt.datetime.now(_dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        }

    def _process_folders(self) -> list[tuple[int, str]]:
        out = []
        for name in os.listdir(self.folder):
            if name.startswith("p-") and name[2:].isdigit() and os.path.isdir(os.path.join(self.folder, name)):
                out.append((int(name[2:]), os.path.join(self.folder, name)))
        return sorted(out)

    def _acquire_process_folder(self):
        for _ in range(1000):
            existing = self._process_folders()
            for _, path in existing:
                try:
                    self._plock = _ProcessLock(path)
                except OSError:
                    continue  # another live process writes there
                self._open_process_folder(path)
                return
            n = (existing[-1][0] + 1) if existing else 1
            try:
                os.mkdir(os.path.join(self.folder, f"p-{n}"))
            except FileExistsError:
                pass  # raced with another process: rescan
        raise OSError(f"could not acquire a process folder in {self.folder}")

    def _open_process_folder(self, path: str):
        self.process_dir = path
        meta = os.path.join(path, "process.json")
        if os.path.exists(meta):
            with open(meta, encoding="utf-8") as f:
                self.producer_id = json.load(f)["producer_id"]
        else:
            self.producer_id = uuid.uuid4().hex
            _atomic_write(meta, json.dumps({"producer_id": self.producer_id}))
        self.next_seq = self._recover_next_seq()
        self._apply_retention()

    def _after_fork(self):
        self._lock = threading.Lock()
        self._file = None  # the parent keeps writing its own file; never touch it from the child
        try:
            self._plock._f.close()
        except OSError:
            # The child's inherited copy of the parent's lock handle may already be closed; there is nothing to release.
            pass
        self._acquire_process_folder()

    # ------------------------------------------------------------------ files

    def _files(self, directory: str | None = None) -> list[tuple[int, str]]:
        directory = directory or self.process_dir
        out = []
        for name in os.listdir(directory):
            if name.startswith(_PREFIX) and name.endswith(_SUFFIX):
                try:
                    out.append((int(name[len(_PREFIX):-len(_SUFFIX)]), os.path.join(directory, name)))
                except ValueError:
                    # Same prefix and suffix but no sequence number: not one of our files, so it is left alone.
                    pass
        return sorted(out)

    def _recover_next_seq(self) -> int:
        """Continues the dense sequence after the last complete record; a torn last line (crash mid-write) is cut off."""
        for first, path in reversed(self._files()):
            with open(path, "rb+") as f:
                data = f.read()
                good = data.rfind(b"\n") + 1
                if good != len(data):
                    f.truncate(good)
                    f.flush()
                    os.fsync(f.fileno())
            last = None
            for line in data[:good].splitlines():
                if line.startswith(b'{"type":"record"'):
                    last = int(json.loads(line)["seq"])
            if last is not None:
                return last + 1
            return first  # a file is named after the first sequence it was opened for
        return 1

    def _open_new_file(self):
        if self._file is not None:
            self._file.flush()
            os.fsync(self._file.fileno())  # a rotated (closed) file is always durable: retention may delete it later
            self._file.close()
        path = os.path.join(self.process_dir, f"{_PREFIX}{self.next_seq:020d}{_SUFFIX}")
        self._file = open(path, "ab")
        self._file_bytes = self._file.tell()
        self._contexts: dict[str, int] = {}
        self._write_line({"type": "header", "format": "latticelog.jsonl", "version": 1, "store_id": self.producer_id})
        self._apply_retention()

    def _write_line(self, obj: dict):
        data = (dumps(obj) + "\n").encode("ascii")
        self._file.write(data)
        self._file_bytes += len(data)

    def _context_ref(self, ctx) -> int:
        if ctx is None:
            return 0
        key = dumps(ctx)
        ref = self._contexts.get(key)
        if ref is not None:
            return ref
        parent = self._context_ref(ctx.get("parent"))
        ref = len(self._contexts) + 1
        self._contexts[key] = ref
        line = {"type": "context", "ref": ref}
        if parent:
            line["parent"] = parent
        line["kind"] = ctx.get("kind", "Custom")
        if ctx.get("name") is not None:
            line["name"] = ctx["name"]
        line["attributes"] = ctx.get("attributes", [])
        self._write_line(line)
        return ref

    # ------------------------------------------------------------------ append (spool interface)

    def append(self, record: dict) -> int | None:
        """Assigns the next sequence and writes one latticelog.jsonl record line. Returns the sequence."""
        with self._lock:
            if self._file is None or self._file_bytes >= self.file_max_bytes:
                self._open_new_file()
            seq = self.next_seq
            ref = self._context_ref(record.get("ctx"))
            line = {"type": "record", "seq": str(seq)}
            for k, v in record.items():
                if k not in ("ctx", "type", "seq", "seq_n"):
                    line[k] = v
            if ref:
                line["context"] = ref
            self._write_line(line)
            if self.durability != "fast":
                self._file.flush()
            if self.durability == "durable":
                os.fsync(self._file.fileno())
            self.next_seq = seq + 1
            return seq

    def flush(self, fsync: bool = False):
        with self._lock:
            if self._file is not None:
                self._file.flush()
                if fsync:
                    os.fsync(self._file.fileno())

    def size(self) -> int:
        total = 0
        for _, d in self._process_folders():
            total += sum(os.path.getsize(p) for _, p in self._files(d))
        return total

    # ------------------------------------------------------------------ retention

    def _apply_retention(self):
        """Deletes whole closed files, oldest first, by age and/or total size of the source folder.

        Only files that were closed (and fsynced when rotated) are candidates: the newest file of each process folder
        may still be written by a live process and is never deleted, so nothing unconfirmed is ever removed."""
        if self.max_age is None and self.max_bytes is None:
            return
        closed = []
        total = 0
        for _, d in self._process_folders():
            files = self._files(d)
            for i, (first, path) in enumerate(files):
                try:
                    st = os.stat(path)
                except FileNotFoundError:
                    continue
                total += st.st_size
                if i + 1 < len(files):
                    closed.append((st.st_mtime, path, st.st_size))
        closed.sort()
        now = time.time()
        for mtime, path, size in closed:
            too_old = self.max_age is not None and now - mtime > self.max_age
            too_big = self.max_bytes is not None and total > self.max_bytes
            if not (too_old or too_big):
                continue
            try:
                os.remove(path)
                total -= size
            except OSError:
                pass  # in use or already removed: retried at the next rotation

    def close(self):
        with self._lock:
            if self._file is not None:
                self._file.flush()
                os.fsync(self._file.fileno())
                self._file.close()
                self._file = None
            plock = getattr(self, "_plock", None)
            if plock is not None:
                plock.release()
                self._plock = None


# How long a reader waits for a manifest that exists but is empty or unparsable. With this SDK the manifest appears
# whole, but an older SDK (or another one) may still create it in two steps: create the file, then write it.
MANIFEST_WAIT_SECONDS = 5.0


def _read_manifest(path: str) -> dict | None:
    """The parsed manifest, or None if there is none. Waits while it is empty or not yet complete JSON (another process
    is still writing it); if it stays that way, raises ValueError naming the file."""
    deadline = time.monotonic() + MANIFEST_WAIT_SECONDS
    delay = 0.005
    while True:
        try:
            with open(path, encoding="utf-8") as f:
                text = f.read()
        except FileNotFoundError:
            return None
        except PermissionError:
            # Windows: the file is being replaced (environment update) at this very moment.
            text = None
        if text is not None:
            try:
                m = json.loads(text)
                if isinstance(m, dict):
                    return m
            except ValueError:
                pass  # empty or half-written: another process is still creating it; wait below
        if time.monotonic() >= deadline:
            what = "empty" if text is not None and not text.strip() else "not valid JSON"
            raise ValueError(f"{path}: manifest is {what} after {MANIFEST_WAIT_SECONDS:g} s; if no process is creating "
                             f"it, it was left by a crash: delete it and start again")
        time.sleep(delay)
        delay = min(delay * 2, 0.1)


def _create_manifest(path: str, manifest: dict) -> bool:
    """Puts ``manifest`` at ``path`` only if nothing is there yet. True if this call created it, False if one existed.

    The content is written and fsynced to a temp file in the same folder first, then given the final name with an
    operation that never replaces an existing file: a hard link (POSIX, NTFS), or a rename on Windows (which refuses
    to overwrite). Readers therefore never see a partial manifest, and exactly one of several racing processes wins."""
    tmp = _temp_path(path)
    try:
        with open(tmp, "x", encoding="utf-8") as f:
            f.write(json.dumps(manifest, indent=2))
            f.flush()
            os.fsync(f.fileno())
        try:
            os.link(tmp, path)
        except FileExistsError:
            return False
        except OSError:
            # File system without hard links (FAT, some network shares).
            if os.name == "nt":
                try:
                    os.rename(tmp, path)  # fails with FileExistsError instead of overwriting
                except FileExistsError:
                    return False
            else:
                return _create_exclusive(path, manifest)
        _sync_dir(os.path.dirname(path))
        return True
    finally:
        try:
            os.remove(tmp)
        except FileNotFoundError:
            pass  # renamed into place


def _create_exclusive(path: str, manifest: dict) -> bool:
    """Fallback without hard links on POSIX: O_EXCL create, then write. Readers wait out the short empty moment."""
    try:
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL)
    except FileExistsError:
        return False
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(json.dumps(manifest, indent=2))
        f.flush()
        os.fsync(f.fileno())
    return True


def _temp_path(path: str) -> str:
    # Unique per call: processes writing at the same time must never share a temp file.
    return f"{path}.{os.getpid()}.{uuid.uuid4().hex[:8]}.tmp"


def _sync_dir(directory: str):
    if os.name == "nt":
        return  # directories cannot be opened for fsync on Windows; NTFS journals the link itself
    try:
        fd = os.open(directory, os.O_RDONLY)
    except OSError:
        return
    try:
        os.fsync(fd)
    except OSError:
        pass  # some file systems do not support fsync on a directory
    finally:
        os.close(fd)


def _atomic_write(path: str, text: str):
    tmp = _temp_path(path)
    try:
        with open(tmp, "w", encoding="utf-8") as f:
            f.write(text)
            f.flush()
            os.fsync(f.fileno())
        for attempt in range(50):
            try:
                os.replace(tmp, path)
                return
            except PermissionError:
                # Windows: another process has the target open for reading for a moment.
                if attempt == 49:
                    raise
                time.sleep(0.01)
    finally:
        try:
            os.remove(tmp)
        except FileNotFoundError:
            pass  # os.replace moved it into place: nothing left to clean up
