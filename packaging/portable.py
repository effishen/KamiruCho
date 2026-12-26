"""Local operator side of the portable data folder handover."""
import fcntl
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import re
import shutil
import socket
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time

HOME = Path.home().resolve()
DEFAULT = HOME / "KamiruChoData"
HOST = HOME / ".local/share/kamirucho"
KEY = "storage.pending.v1"
PARTS = ("secrets", "certificates", "config", "data", "drivers", "plugins", "updates", "releases",
         "cache/models", "media/recordings", "media/archive")
MEDIA = ("media/recordings", "media/archive", "data/recordings")
MARKER = "config/portable.json"


def log(message):
    print(f"[{int(time.time())}] {message}", file=sys.stderr, flush=True)


def require(ok, problem):
    if not ok:
        raise ValueError(problem)


def checked_root(root):
    require(root.is_dir() and root.resolve() == root and root.stat().st_uid == os.getuid(),
            f"Use a real folder owned by this operator at {root}")
    for part in (*PARTS, "data/recordings"):
        path = root / part
        require(path.resolve() == path and (not path.exists() or path.is_dir()),
                f"Unexpected link or file at {path}")
    for part in ("data/core.sqlite", "secrets/admin.hash", "secrets/vault.key",
                 "secrets/tls.key", "certificates/tls.crt", "config/address"):
        path = root / part
        require(not path.is_symlink() and path.is_file() and path.stat().st_size,
                f"Restore the missing or invalid file {path} before starting")
    require((root / "secrets/vault.key").stat().st_size == 32, "Restore the original vault key")
    for part in ("config/archive", "config/service.env", "config/kamirucho.service", "data/instance.lock",
                 "config/portable.json"):
        path = root / part
        require(not path.is_symlink() and (not path.exists() or path.is_file()), f"Unexpected file at {path}")
    link = root / "secrets/tls.crt"
    require(not link.is_symlink() or link.readlink() == Path("../certificates/tls.crt"),
            f"Unexpected certificate link at {link}")


def request(root):
    db = root / "data/core.sqlite"
    with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as con:
        row = con.execute("SELECT v FROM settings WHERE k=?", (KEY,)).fetchone()
    require(row, "Select the data folder after signing in as admin")
    return json.loads(row[0])


def plan(root, checkout, *, local_default=False):
    checked_root(root)
    # The local operator can choose only the fixed default here. Browser
    # requests still need the administrator's saved path and media consent.
    if local_default:
        require(not os.environ.get("KAMIRU_AUTO_MOVE"), "Confirm the move at the server terminal")
        selection = {"path": "~/KamiruChoData", "media": True}
    else:
        selection = request(root)
    name = selection["path"]
    require(re.fullmatch(r"(?:~)?/(?:[A-Za-z0-9_-][A-Za-z0-9._-]*/)*[A-Za-z0-9_-][A-Za-z0-9._-]*", name),
            "Use ~/folder or an absolute server path without spaces or hidden components")
    dest = Path(name).expanduser()
    require(dest.resolve() == dest and dest.parent.is_dir(), f"Check the parent folder of {dest}")
    if root == DEFAULT:
        require((root / "config/data.pending").is_file(), "This folder is already configured")
        if dest == DEFAULT:
            return dest
        allowed = {p.split("/")[0] for p in PARTS}
        require(all(p.name in allowed for p in root.iterdir()), f"Check unrelated files in {root}")
    require(not DEFAULT.is_symlink() and (root == DEFAULT or not DEFAULT.exists() or
            (dest == DEFAULT and DEFAULT.is_dir() and not any(DEFAULT.iterdir()))),
            f"Check the existing data folder at {DEFAULT}. Nothing was overwritten.")
    require(not dest.exists() or (dest.is_dir() and dest.stat().st_uid == os.getuid()
            and not any(dest.iterdir())), f"Choose a new or empty folder at {dest}")
    for other in (checkout, root, HOST):
        require(not (dest.is_relative_to(other) or other.is_relative_to(dest)),
                "Choose a folder outside the checkout and installed service")
    if os.environ.get("KAMIRU_AUTO_MOVE"):
        require(name.startswith("~/") and dest.is_relative_to(HOME), "Confirm this path on the server")
        require(dest.parent.stat().st_uid == os.getuid() and not dest.parent.stat().st_mode & 0o022,
                f"Use a private parent directory for {dest}")
    require(os.access(dest if dest.exists() else dest.parent, os.W_OK | os.X_OK),
            f"No write access to {dest}")
    for part in MEDIA:
        folder = root / part
        require(not folder.is_mount(), f"Keep the external mount at {folder} separate from this transfer")
        if not selection.get("media"):
            require(not folder.is_dir() or not any(p.is_file() and p.name != ".kamirucho-volume"
                    for p in folder.rglob("*")), "Local recordings appeared. Review the move in the browser again.")
    return dest


def rebase(root, previous, new):
    """Only the built-in archive travels. Never rewrite an external mount."""
    db = root / "data/core.sqlite"
    with sqlite3.connect(db.as_uri() + "?mode=rw", uri=True) as con:
        row = con.execute("SELECT v FROM settings WHERE k='plugin.archive.v1'").fetchone()
        if row and row[0]:
            loc = json.loads(row[0])
            if loc and loc.get("kind") == "local":
                path = Path(loc.get("path", ""))
                old = previous / "media/archive"
                if path.is_relative_to(old):
                    loc["path"] = str(new / "media/archive" / path.relative_to(old))
                    con.execute("UPDATE settings SET v=? WHERE k='plugin.archive.v1'", (json.dumps(loc),))
        con.execute("DELETE FROM settings WHERE k=?", (KEY,))
        require(con.execute("PRAGMA quick_check(1)").fetchone() == ("ok",), "Database check failed")
    con.close()


def check_binary(root, binary):
    log(f"Verify {root}/data/core.sqlite and its keys with {binary}")
    env = dict(os.environ, KAMIRU_STATE=str(root / "data"), KAMIRU_CONFIG=str(root / "secrets"))
    subprocess.run([binary, "--check-state"], check=True, env=env, timeout=90, stdout=sys.stderr)


def digest(path):
    with path.open("rb") as data:
        hasher = hashlib.sha256()
        for chunk in iter(lambda: data.read(1024 * 1024), b""):
            hasher.update(chunk)
        return hasher.digest()


def atomic_text(path, text):
    with tempfile.NamedTemporaryFile(dir=path.parent, mode="w", delete=False) as f:
        f.write(text)
        f.flush()
        os.fsync(f.fileno())
    os.replace(f.name, path)


def mark_ready(root, dest):
    atomic_text(root / MARKER, json.dumps({"schema": 1, "root": str(dest),
                "vault": digest(root / "secrets/vault.key").hex()}) + "\n")
    (root / "config/data.pending").unlink(missing_ok=True)


def move_program(root, binary, releases):
    restore(root)
    check_binary(root, binary)
    target = root / "releases"
    if releases == target:
        return
    require(releases == HOST / "releases" and releases.resolve() == releases and
            not os.path.lexists(target), f"Check both {releases} and {target}. Nothing overwritten.")
    for path in releases.rglob("*"):
        if path.is_symlink():
            require(path.parent == releases and path.name in ("current", "previous") and
                    re.fullmatch("[a-f0-9]{64}", str(path.readlink())), f"Check release link {path}")
        else:
            require(path.is_file() or (path.is_dir() and not path.is_mount()), f"Check {path}")
    log(f"Move installed releases from {releases} to {target}")
    try:
        releases.rename(target)
    except OSError as e:
        import errno
        if e.errno != errno.EXDEV:
            raise
        with tempfile.TemporaryDirectory(dir=root) as tmp:
            stage = Path(tmp) / "releases"
            shutil.copytree(releases, stage, symlinks=True)
            for path in releases.rglob("*"):
                if path.is_file():
                    require(digest(path) == digest(stage / path.relative_to(releases)), f"Check {path}")
            require(not os.path.lexists(target), f"Destination changed at {target}")
            stage.rename(target)
        log(f"Verified {target}. Kept the original on the other disk at {releases}.")


def transfer(root, checkout, binary, planned, *, local_default=False):
    dest = plan(root, checkout, local_default=local_default)
    require(dest == planned, "Selection changed. Review the request again.")
    lock = root / "data/instance.lock"
    with os.fdopen(os.open(lock, os.O_RDWR | os.O_NOFOLLOW | os.O_CREAT, 0o600), "r+") as held:
        fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        check_binary(root, binary)
        if dest == root:
            rebase(root, root, root)
            mark_ready(root, dest)
            log(f"Verified data and program in {dest}. No files need to move.")
            return
        log(f"Prepare private data folder {dest}")
        dest.mkdir(mode=0o700, exist_ok=True)
        dest.chmod(0o700)
        original = []
        count = total = 0
        # Source stays intact until all content checks and the publication succeed.
        original_root = root
        with tempfile.TemporaryDirectory(dir=dest) as tmp:
            stage = Path(tmp)
            for part in PARTS:
                source = root / part
                if not source.exists():
                    continue
                log(f"Transfer and verify {source} to {dest / part}")
                (stage / part).mkdir(parents=True)
                for folder, dirs, files in os.walk(source, onerror=fail_walk):
                    parent = Path(folder)
                    for name in dirs + files:
                        path = parent / name
                        rel = path.relative_to(root)
                        if str(rel) in ("data/instance.lock", "data/launcher.sock", "config/kamirucho.service"):
                            continue
                        target = stage / rel
                        info = path.lstat()
                        if stat.S_ISLNK(info.st_mode):
                            link = path.readlink()
                            require(not rel.is_relative_to("data/recordings")
                                    and not link.is_absolute() and path.resolve().is_relative_to(root)
                                    and (stage / rel.parent / link).resolve().is_relative_to(stage),
                                    f"Cannot transfer external link {path}")
                            target.symlink_to(link)
                        elif stat.S_ISDIR(info.st_mode):
                            require(not path.is_mount(), f"External mount at {path}. Keep it separate.")
                            target.mkdir()
                            continue
                        else:
                            require(stat.S_ISREG(info.st_mode), f"Unsupported file {path}")
                            # Hard-link closed local segments on the same disk. This saves
                            # a second copy and does not change the recording contents.
                            if (part in MEDIA or rel.is_relative_to("data/recordings")) and info.st_nlink == 1:
                                try:
                                    os.link(path, target, follow_symlinks=False)
                                except OSError:
                                    pass
                            if not target.exists():
                                shutil.copyfile(path, target)
                                target.chmod(0o700 if info.st_mode & 0o100 else 0o600)
                                require(digest(path) == digest(target), f"Verification failed for {path}")
                            require(target.stat().st_size == info.st_size, f"Size changed for {path}")
                            total += info.st_size
                            count += 1
                            if count % 500 == 0:
                                log(f"Verified {count} files and {total} bytes")
                        original.append((path, info))
            # Older direct Core launches used the state directory as a media root.
            previous = stage / "data/recordings"
            if previous.exists():
                current = stage / "media/recordings"
                current.mkdir(exist_ok=True, parents=True)
                for item in previous.iterdir():
                    target = current / item.name
                    require(not target.exists() and not target.is_symlink(),
                            f"Recording name conflict at {item.name}. Both libraries remain in place.")
                    item.rename(target)
                previous.rmdir()
            checked_root(stage)
            rebase(stage, root, dest)
            check_binary(stage, binary)
            if not local_default:
                require(Path(request(root)["path"]).expanduser() == planned, "Selection changed. Try again.")
            require(all(child == stage for child in dest.iterdir()), "Destination changed. Try again.")
            mark_ready(stage, dest)
            # Publish the manifest last so a partial destination cannot pass restore checks.
            published = []
            try:
                for child in sorted(stage.iterdir(), key=lambda p: p.name == "config"):
                    path = dest / child.name
                    require(not path.exists() and not path.is_symlink(), "Destination changed during transfer")
                    child.rename(path)
                    published.append(path)
                if dest != DEFAULT:
                    if root == DEFAULT:
                        original_root = Path(tempfile.mkdtemp(dir=HOME, prefix=".kamirucho-move-"))
                        root.rename(original_root)
                    try:
                        DEFAULT.symlink_to(dest, target_is_directory=True)
                    except OSError:
                        if original_root != root:
                            original_root.rename(root)
                        raise
            except (OSError, ValueError):
                for path in reversed(published):
                    path.rename(stage / path.name)
                raise
        log(f"Verified {count} files and {total} bytes in {dest}")
        # Remove only the exact transferred originals. Leave unknown or changed
        # files alone. Do not traverse or remove the source directory itself.
        for path, before in original:
            path = original_root / path.relative_to(root)
            try:
                now = path.lstat()
                if os.path.samestat(before, now) and before.st_size == now.st_size and before.st_mtime_ns == now.st_mtime_ns:
                    path.unlink()
                else:
                    log(f"Source changed. Kept {path}")
            except OSError:
                log(f"Kept original at {path}. Check its permissions.")
        # Only empty directories and known generated files can be removed.
        # Unknown files always stay in place.
        if original_root != root:
            for part in ("data/instance.lock", "data/launcher.sock", "config/kamirucho.service"):
                (original_root / part).unlink(missing_ok=True)
        cleanup = original_root if original_root != root else original_root / "releases"
        for folder, _, _ in os.walk(cleanup, topdown=False):
            try:
                Path(folder).rmdir()
            except OSError:
                log(f"Kept remaining files at {folder}")
        log(f"Data folder ready at {dest}")


def fail_walk(error):
    raise error


LAN = tuple(map(ipaddress.IPv4Network, ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")))
SHARED = ipaddress.IPv4Network("100.64.0.0/10")


def web_ips(primary):
    """Return usable interface addresses, in the order shown by the launcher."""
    ip = ipaddress.IPv4Address(primary)
    if ip.is_loopback:
        return [primary]
    require(any(ip in net for net in LAN), "Set a private LAN address or use loopback")
    found = set()
    try:
        rows = subprocess.check_output(["ip", "-j", "-4", "addr", "show", "up", "scope", "global"],
                                       timeout=2, stderr=subprocess.DEVNULL)
        for interface in json.loads(rows):
            for addr in interface.get("addr_info", []):
                if addr.get("deprecated") or addr.get("tentative"):
                    continue
                value = ipaddress.IPv4Address(addr["local"])
                if value in SHARED or any(value in net for net in LAN):
                    found.add(value)
    except (OSError, KeyError, ValueError, subprocess.SubprocessError):
        log("Cannot list IPv4 addresses. Check iproute2. Keep the saved address.")
        return [primary]
    return [str(v) for v in sorted(found, key=lambda v: (v != ip, v not in SHARED, v))] or [primary]


def web_urls(address):
    primary, port = address.split(":")
    require(port.isdecimal() and 1 <= int(port) <= 65535, "Check the HTTPS port")
    # The launcher can be newer than the running build. Only advertise extra
    # URLs when this port actually has an IPv4 wildcard listener.
    ips = [primary]
    try:
        with open("/proc/net/tcp") as sockets:
            wildcard = f"00000000:{int(port):04X}"
            if any(row[1] == wildcard and row[3] == "0A" for row in map(str.split, sockets) if len(row) >= 4):
                ips = web_ips(primary)
    except OSError:
        pass
    print("  ".join(f"https://{ipaddress.IPv4Address(ip)}:{port}" for ip in ips))


def web_certificate(root, primary, *, moving=False):
    """Refresh only launcher-issued certificates. Leave the private key in place."""
    crt = root / "certificates/tls.crt"
    config = root / "secrets" if moving else Path(os.environ["KAMIRU_CONFIG"])
    key = config / "tls.key"
    if not moving and (config / "tls.crt").resolve() != crt.resolve():
        log(f"Keep custom certificate at {config / 'tls.crt'}. Check its addresses.")
        return
    require(not crt.is_symlink() and not key.is_symlink(), f"Check {crt} and {key}")
    ips = list(dict.fromkeys([primary, *web_ips(primary)]))
    if crt.exists():
        log(f"Check HTTPS addresses in {crt}")

        def inspect(*args):
            return subprocess.check_output(["openssl", "x509", "-in", crt, "-noout", *args], text=True).strip()

        names = inspect("-ext", "subjectAltName")
        present = set(re.findall(r"IP Address:([0-9.]+)", names))
        if set(ips) <= present and subprocess.run(
                ["openssl", "x509", "-in", crt, "-noout", "-checkend", "86400"],
                stdout=subprocess.DEVNULL).returncode == 0:
            return
        generated = (inspect("-nameopt", "RFC2253", "-subject", "-issuer").splitlines() ==
                     ["subject=CN=KamiruCho", "issuer=CN=KamiruCho"] and
                     "CA:FALSE" in inspect("-ext", "basicConstraints") and
                     present and names.count(",") + 1 == len(present) and
                     subprocess.run(["openssl", "verify", "-trusted", crt, "-no_check_time",
                                     "-check_ss_sig", crt], stdout=subprocess.DEVNULL).returncode == 0)
        if not generated:
            require(not moving, f"Check the custom certificate at {crt}")
            log(f"Keep custom certificate at {crt}. Check its addresses and expiry.")
            return
        log(f"Check the existing HTTPS key at {key}")
        public = subprocess.check_output(["openssl", "pkey", "-in", key, "-passin", "pass:",
                                          "-pubout"], text=True).strip()
        require(public == inspect("-pubkey"), f"The key at {key} does not match {crt}")
    elif not key.exists():
        log(f"Create the local HTTPS key at {key}")
        with key.open("xb") as dest:
            subprocess.run(["openssl", "genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256"],
                           stdout=dest, check=True)

    log(f"Create {crt} with the key at {key} for {len(ips)} IPv4 address(es)")
    san = ",".join(f"IP:{ip}" for ip in ips)
    pem = subprocess.check_output(["openssl", "req", "-new", "-x509", "-key", key, "-passin", "pass:",
                                   "-days", "365", "-subj", "/CN=KamiruCho", "-addext",
                                   f"subjectAltName={san}", "-addext", "basicConstraints=critical,CA:FALSE"])
    with tempfile.NamedTemporaryFile(dir=crt.parent, delete=False) as temp:
        staged = Path(temp.name)
        try:
            temp.write(pem)
            temp.flush()
            os.fsync(temp.fileno())
            # Preserve the read ACL for the service user across an atomic rename.
            if crt.exists():
                subprocess.run(["cp", "--attributes-only", "--preserve=mode", "--", crt, staged], check=True)
            require(staged.read_bytes() == pem, f"Check the staged certificate in {crt.parent}")
            os.replace(staged, crt)
        finally:
            staged.unlink(missing_ok=True)
    fingerprint = subprocess.check_output(["openssl", "x509", "-in", crt, "-noout", "-fingerprint",
                                           "-sha256"], text=True).strip()
    log(f"Verify {crt} on each client. {fingerprint}")


def host_address(root):
    """Reconcile a copied install with the receiving host before the first bind."""
    address = root / "config/address"
    prior = address.read_text().strip()
    if os.environ.get("KAMIRU_ADDR") == prior:
        requested = None
    else:
        requested = os.environ.get("KAMIRU_ADDR")
    old_ip, port = prior.split(":")
    require(port.isdecimal() and 1 <= int(port) <= 65535, f"Check {address}")

    def local(ip):
        ip = ipaddress.IPv4Address(ip)
        if not any(ip in ipaddress.ip_network(net) for net in
                   ("127.0.0.0/8", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")):
            return False
        try:
            with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
                sock.bind((str(ip), 0))
            return True
        except OSError:
            return False

    if requested:
        ip, port = requested.split(":")
        require(local(ip) and port.isdecimal() and 1 <= int(port) <= 65535,
                "Choose a private address on this server and a valid port")
    elif local(old_ip):
        return
    else:
        candidates = set()
        try:
            rows = subprocess.check_output(["ip", "-j", "-4", "addr", "show", "up"],
                                           timeout=3, stderr=subprocess.DEVNULL)
            for interface in json.loads(rows):
                if "BROADCAST" not in interface["flags"]:
                    continue
                for addr in interface["addr_info"]:
                    if not any(addr.get(k) for k in ("secondary", "deprecated", "tentative")) and local(addr["local"]):
                        candidates.add(addr["local"])
        except (OSError, KeyError, ValueError, subprocess.SubprocessError):
            pass
        ip = candidates.pop() if len(candidates) == 1 else "127.0.0.1"
        log(f"Saved address unavailable. Use {ip}:{port} or set KAMIRU_ADDR on the server.")
    if ip != old_ip:
        web_certificate(root, ip, moving=True)
    log(f"Save {ip}:{port} in {address}")
    atomic_text(address, f"{ip}:{port}\n")
    env = root / "config/service.env"
    if env.exists():
        atomic_text(env, re.sub("^KAMIRU_ADDR=.*$", f"KAMIRU_ADDR={ip}:{port}", env.read_text(), flags=re.M))


def restore(root):
    checked_root(root)
    marker = root / MARKER
    require(marker.is_file() and not marker.is_symlink(), f"Missing portable data manifest at {marker}")
    saved = json.loads(marker.read_text())
    require(saved["schema"] == 1, "This data folder requires a different version")
    require(saved.get("vault") == digest(root / "secrets/vault.key").hex(),
            "The vault key does not belong to this data folder. Restore the matching key.")
    previous = Path(saved["root"])
    if previous != root:
        log(f"Update local archive paths from {previous} to {root}")
        rebase(root, previous, root)
        saved["root"] = str(root)
        atomic_text(marker, json.dumps(saved) + "\n")


if __name__ == "__main__":
    os.umask(0o077)
    try:
        cmd, root, *arguments = sys.argv[1:]
        if cmd == "address":
            host_address(Path(root))
        elif cmd == "urls":
            web_urls(root)
        elif cmd == "certificate":
            web_certificate(Path(root), os.environ["KAMIRU_ADDR"].split(":")[0])
        elif cmd in ("plan", "plan-default"):
            print(plan(Path(root), Path(arguments[0]), local_default=cmd == "plan-default"))
        elif cmd in ("move", "move-default"):
            transfer(Path(root), *map(Path, arguments[:3]), local_default=cmd == "move-default")
        elif cmd == "move-program":
            move_program(Path(root), Path(arguments[1]), Path(arguments[3]))
        elif cmd == "restore":
            restore(Path(root))
        else:
            raise ValueError("Unknown storage action")
    except (OSError, ValueError, sqlite3.Error, KeyError, TypeError, subprocess.SubprocessError) as e:
        log(f"Data folder operation stopped. {e}")
        sys.exit(1)
