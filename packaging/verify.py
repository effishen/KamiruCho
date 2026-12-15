"""Check both release signatures, then match the complete signed Git tree."""
import base64
import gzip
import hashlib
import io
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib

PACKAGING = Path(__file__).resolve().parent
VERSION = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?")
LIMIT = 16 * 1024**2


def run(*args, **kwargs):
    return subprocess.check_output(args, timeout=45, stderr=subprocess.DEVNULL, **kwargs)


def git(*args):
    return run("git", *args, cwd=PACKAGING.parent)


def official():
    origin = git("remote", "get-url", "origin").decode().strip()
    return origin.removesuffix(".git").lower() in {
        "https://github.com/effishen/kamirucho", "git@github.com:effishen/kamirucho",
        "ssh://git@github.com/effishen/kamirucho"
    }


def verify(source, work, commit=None):
    if not source.is_file() or source.stat().st_size > LIMIT:
        raise ValueError("source")
    data = source.read_bytes()
    payload = work / "payload"
    payload.write_bytes(data)
    for alg in ["ed25519", "mldsa65"]:
        key = work / "key"
        key.write_bytes(base64.b64decode((PACKAGING / f"publisher-{alg}.pub").read_bytes().strip(), validate=True))
        sig = Path(f"{source}.{alg}.sig")
        if not sig.is_file() or sig.stat().st_size > 8192:
            raise ValueError("signature")
        run("openssl", "pkeyutl", "-verify", "-rawin", "-inkey", key, "-pubin",
            "-keyform", "DER", "-in", payload, "-sigfile", sig)
    if not commit:
        return
    with gzip.GzipFile(fileobj=io.BytesIO(data)) as archive:
        raw = archive.read(64 * 1024**2)
    if run("git", "get-tar-commit-id", input=raw[:1024]).decode().strip() != commit:
        raise ValueError("different revision")
    tree = {}
    for entry in git("ls-tree", "-rz", commit).split(b"\0"):
        if not entry:
            continue
        info, name = entry.split(b"\t", 1)
        mode, kind, blob = info.split()
        if kind != b"blob" or mode not in {b"100644", b"100755"}:
            raise ValueError("unexpected entry")
        tree[name.decode()] = (blob.decode(), mode == b"100755")
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as tar:
        for entry in tar:
            if entry.isdir():
                continue
            if not entry.isfile():
                raise ValueError("unexpected archive entry")
            path = entry.name.split("/", 1)[1]
            blob, executable = tree.pop(path)
            content = tar.extractfile(entry).read()
            digest = hashlib.new("sha1" if len(blob) == 40 else "sha256")
            digest.update(f"blob {len(content)}\0".encode())
            digest.update(content)
            if digest.hexdigest() != blob or executable != bool(entry.mode & 0o111):
                raise ValueError("different file")
    if tree:
        raise ValueError("incomplete archive")


def fetch(commit, work):
    if not re.fullmatch(r"[a-f0-9]{40}(?:[a-f0-9]{24})?", commit):
        raise ValueError("commit")
    version = tomllib.loads(git("show", f"{commit}:Cargo.toml").decode())["package"]["version"]
    if not VERSION.fullmatch(version):
        raise ValueError("version")
    name = f"KamiruCho-{version}.tar.gz"
    base = f"https://github.com/effishen/KamiruCho/releases/download/v{version}/"
    for suffix in ["", ".ed25519.sig", ".mldsa65.sig"]:
        run("/usr/bin/curl", "-q", "--silent", "--fail", "--location",
            "--proto", "=https", "--proto-redir", "=https", "--max-redirs", "3",
            "--max-time", "40", "--max-filesize", str(8192 if suffix else LIMIT),
            "--output", work / (name + suffix), base + name + suffix, env={})
    verify(work / name, work, commit)


def main():
    with tempfile.TemporaryDirectory(dir=os.environ.get("KAMIRU_TMP")) as folder:
        work = Path(folder)
        if sys.argv[1] == "source":
            commit = sys.argv[2]
            origin = git("remote", "get-url", "origin").decode().strip()
            if official():
                fetch(commit, work)
            elif origin.startswith("/") and Path(origin).is_dir():
                # Local development mirrors use the operator's existing trust.
                print("Local source remote. Publisher verification is unavailable.")
            else:
                raise ValueError("unsupported source")
        elif sys.argv[1] == "archive":
            verify(Path(sys.argv[2]), work)
        else:
            raise ValueError("action")


if __name__ == "__main__":
    try:
        main()
    except Exception:
        sys.exit(1)
