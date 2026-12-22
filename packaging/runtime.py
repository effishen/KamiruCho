"""Read aggregate status from the local service or check legacy rollback safety."""
from ipaddress import IPv4Address, IPv4Network
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sqlite3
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


# The service can bind a replacement IP before an operator logs in. Only
# accept a single public leaf with the same key as the installed certificate.
def web_endpoint(web):
    if web is None:  # Older Cores use the configured URL and certificate.
        return
    if not web.get("address"):
        reasons = {
            "settling": "Waiting for the LAN address to settle.",
            "unavailable": "Waiting for a private address on the saved LAN.",
            "ambiguous": "Multiple LAN addresses match. Check the configured address.",
            "inventory": "Cannot list LAN addresses. Check iproute2.",
            "busy": "The HTTPS port is in use. Check the listening services.",
            "bind": "Cannot open the HTTPS port. Check the address and port.",
            "certificate": "Check the TLS certificate, its dates and its IP addresses.",
            "settings": "Cannot save the web settings. Check the database and free space.",
        }
        print("!" + reasons.get(web.get("issue"), "Waiting for the web server."))
        return
    address, port = web["address"].split(":")
    preferred, original_port = os.environ["KAMIRU_ADDR"].split(":")
    ip = IPv4Address(address)
    if port != original_port or not port.isdecimal() or not 1 <= int(port) <= 65535:
        raise ValueError("port")
    if address != preferred and (IPv4Address(preferred).is_loopback or
            not any(ip in IPv4Network(net) for net in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"))):
        raise ValueError("address")
    pem = web.get("pem")
    if pem:
        if not re.fullmatch(r"-----BEGIN CERTIFICATE-----\n[A-Za-z0-9+/=\n]+-----END CERTIFICATE-----\n?", pem):
            raise ValueError("public certificate")
        def public_key(data):
            return subprocess.check_output(
                ["/usr/bin/openssl", "x509", "-noout", "-pubkey"],
                input=data, stderr=subprocess.DEVNULL, timeout=2,
            )
        original = Path(os.environ["KAMIRU_CONFIG"]) / "tls.crt"
        if public_key(pem.encode("ascii")) != public_key(original.read_bytes()):
            raise ValueError("TLS key")
    print(f"{ip}:{port}")
    if pem:
        print(pem.rstrip())


def web(root):
    status, _ = read_status(root)
    web_endpoint(status.get("web"))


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
            "web": web, "activity": activity, "continuous": continuous, "confirm": confirm,
            "legacy": legacy, "extensions": extensions, "camera": camera, "windows": windows,
        }
        commands[sys.argv[1]](Path(os.environ["KAMIRU_STATE"]))
    except Exception:
        sys.exit(1)
