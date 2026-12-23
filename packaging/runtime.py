"""Read aggregate status from the local service or check legacy rollback safety."""
import json
import os
from pathlib import Path
import socket
import sqlite3
import stat
import sys
import time


def read_status(root):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(2)
        sock.connect(str(root / "launcher.sock"))
        data = sock.makefile("rb").read(4096)
    result = json.loads(data)
    fields = ["uptime", "users", "sessions", "cameras", "subscriptions", "recordings", "plugins", "jobs", "faults"]
    if "apps" in result:
        fields.insert(5, "apps")
    counters = ["continuous", "confirmed", "overdue"]
    if any(k in result for k in counters):
        fields.extend(counters)
    if any(type(result.get(k)) is not int or result[k] < 0 for k in fields):
        raise ValueError("invalid status")
    if "confirmed" in result and result["confirmed"] > min(result["continuous"], result["recordings"]):
        raise ValueError("invalid confirmations")
    return result, fields


def activity(root):
    result, fields = read_status(root)
    print(f"[{int(time.time())}] activity", *(f"{k}={result[k]}" for k in fields))


def continuous(root):
    result, _ = read_status(root)
    print(result.get("continuous", "unknown"))


def confirm(root):
    """Wait for worker commits, independently of HTTP readiness."""
    before = None if sys.argv[2] == "unknown" else int(sys.argv[2])
    deadline = time.monotonic() + 60
    last = None

    def report(message):
        print(f"[{int(time.time())}] {message}", flush=True)

    while True:
        result, _ = read_status(root)
        expected = result.get("continuous")
        if expected is None:
            if before or result["recordings"]:
                report("this release cannot confirm completed clips")
                sys.exit(2)
            return
        if before is None:
            before = expected
        if expected != before:
            report(f"continuous recording count changed before={before} now={expected}")
            sys.exit(2)
        if not expected:
            return
        saved = result["confirmed"]
        if saved == expected:
            report(f"new clips saved on all continuous cameras confirmed={saved}")
            return
        if saved != last:
            report(f"waiting for completed clips confirmed={saved} continuous={expected}")
            last = saved
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            report(f"recording check timed out confirmed={saved} continuous={expected}")
            sys.exit(2)
        time.sleep(min(1, remaining))


def initial_login(root):
    """Display only on the operator's terminal. Never return a password to the shell."""
    if not all(os.isatty(fd) for fd in (0, 1, 2)):
        return
    initial = Path(os.environ["KAMIRU_CONFIG"]) / "admin.initial"
    if not initial.is_file() or initial.is_symlink():
        return
    # Password changes supersede the original hash and leave this file in place.
    path = root / "core.sqlite"
    with sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True, timeout=0.5) as db:
        if db.execute("SELECT 1 FROM settings WHERE k='auth.admin.v2'").fetchone():
            return
    with os.fdopen(os.open(initial, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        info = os.fstat(stream.fileno())
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.geteuid()
                or info.st_nlink != 1 or info.st_mode & 0o077):
            return
        value = stream.read(33)
    # Core generates a UUID in compact lowercase hex. Reject any other text.
    if len(value) != 32 or any(b not in b"0123456789abcdef" for b in value):
        return
    now = int(time.time())
    print(f"[{now}] Initial login from {initial}")
    print(f"[{now}] Username  admin")
    print(f"[{now}] Password  {value.decode('ascii')}")


def extensions(root):
    path = root / "core.sqlite"
    if not path.is_file():
        return
    with sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True) as db:
        if db.execute("SELECT 1 FROM vault WHERE k GLOB 'extension.*' LIMIT 1").fetchone():
            print("required")


def camera(root):
    path = root / "core.sqlite"
    if not path.is_file():
        return
    with sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True) as db:
        if db.execute("SELECT 1 FROM settings WHERE k GLOB 'camera.local.*' LIMIT 1").fetchone():
            print("required")


def windows(root):
    path = root / "core.sqlite"
    if not path.is_file():
        return
    with sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True) as db:
        rows = db.execute("SELECT v FROM settings WHERE k = 'layout' OR k GLOB 'layout.*'")
        def needs_fields(rows):
            return any('"open":' in raw or '"minimised":' in raw for raw, in rows)
        if needs_fields(rows) or (
            db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='views'").fetchone()
            and needs_fields(db.execute("SELECT data FROM views"))
        ):
            print("required")


def legacy(root):
    path = root / "core.sqlite"
    if not path.is_file():
        raise ValueError("no state")
    with sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True) as db:
        if db.execute("SELECT 1 FROM settings WHERE k IN ('auth.admin.v2','camera.standard.v2') OR k LIKE 'extension.%' OR k GLOB 'camera.local.*' LIMIT 1").fetchone():
            raise ValueError("new state")
        if db.execute("SELECT 1 FROM viewers WHERE grants LIKE '%preset_ids%' OR grants LIKE '%pan_until%' LIMIT 1").fetchone():
            raise ValueError("permission model")
        if db.execute("SELECT 1 FROM vault WHERE k LIKE 'former.%' OR k GLOB 'extension.*' LIMIT 1").fetchone():
            raise ValueError("history")


if __name__ == "__main__":
    try:
        commands = {
            "activity": activity, "continuous": continuous, "confirm": confirm,
            "legacy": legacy, "extensions": extensions, "camera": camera, "windows": windows,
            "initial-login": initial_login,
        }
        commands[sys.argv[1]](Path(os.environ["KAMIRU_STATE"]))
    except Exception:
        sys.exit(1)
