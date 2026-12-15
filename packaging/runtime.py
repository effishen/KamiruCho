"""Read aggregate status from the local service or check legacy rollback safety."""
import json
import os
from pathlib import Path
import socket
import sqlite3
import sys
import time


def activity(root):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(2)
        sock.connect(str(root / "launcher.sock"))
        data = sock.makefile("rb").read(4096)
    result = json.loads(data)
    fields = ["uptime", "users", "sessions", "cameras", "subscriptions", "recordings", "plugins", "jobs", "faults"]
    if "games" in result:
        fields.insert(5, "games")
    if any(type(result.get(k)) is not int or result[k] < 0 for k in fields):
        raise ValueError("invalid status")
    print(f"[{int(time.time())}] activity", *(f"{k}={result[k]}" for k in fields))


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
        {"activity": activity, "legacy": legacy, "extensions": extensions, "camera": camera, "windows": windows}[sys.argv[1]](Path(os.environ["KAMIRU_STATE"]))
    except Exception:
        sys.exit(1)
