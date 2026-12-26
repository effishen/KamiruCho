"""Match a release archive to a local Git commit without extracting files."""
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


def version_of(commit):
    if not re.fullmatch(r"[a-f0-9]{40}(?:[a-f0-9]{24})?", commit):
        raise ValueError("commit")
    version = tomllib.loads(git("show", f"{commit}:Cargo.toml").decode())["package"]["version"]
    if not VERSION.fullmatch(version):
        raise ValueError("version")
    return version


def verify(source, expected=None):
    if not source.is_file() or source.stat().st_size > LIMIT:
        raise ValueError("source")
    with source.open("rb") as file:
        data = file.read(LIMIT + 1)
    if len(data) > LIMIT:
        raise ValueError("source")
    expanded = 64 * 1024**2
    with gzip.GzipFile(fileobj=io.BytesIO(data)) as archive:
        raw = archive.read(expanded + 1)
    if len(raw) > expanded or len(raw) % 512 or not raw.endswith(bytes(1024)):
        raise ValueError("archive")
    commit = run("git", "get-tar-commit-id", input=raw[:1024]).decode().strip()
    version = version_of(commit)
    if expected is None:
        # A standalone archive cannot choose an arbitrary fetched object.
        git("merge-base", "--is-ancestor", commit, "HEAD")
    elif commit != expected:
        raise ValueError("different revision")
    prefix = f"KamiruCho-{version}/"
    tree = {}
    for entry in git("ls-tree", "-rz", commit).split(b"\0"):
        if not entry:
            continue
        info, name = entry.split(b"\t", 1)
        mode, kind, blob = info.split()
        if kind != b"blob" or mode not in {b"100644", b"100755"}:
            raise ValueError("unexpected entry")
        tree[name.decode()] = (blob.decode(), mode == b"100755")
    directories = {prefix[:-1]}
    for name in tree:
        directories.update(prefix + str(p) for p in Path(name).parents if p != Path("."))
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as tar:
        for entry in tar:
            if (entry.mode & 0o7000 or entry.issparse() or entry.size < 0
                    or entry.size > len(raw) or entry.linkname):
                raise ValueError("unexpected member metadata")
            if entry.isdir():
                if entry.size:
                    raise ValueError("directory with data")
                directories.remove(entry.name)
                continue
            if entry.type != tarfile.REGTYPE or not entry.name.startswith(prefix):
                raise ValueError("unexpected archive entry")
            path = entry.name[len(prefix):]
            blob, executable = tree.pop(path)
            content = tar.extractfile(entry).read()
            digest = hashlib.new("sha1" if len(blob) == 40 else "sha256")
            digest.update(f"blob {len(content)}\0".encode())
            digest.update(content)
            if digest.hexdigest() != blob or executable != bool(entry.mode & 0o100):
                raise ValueError("different file")
        if any(raw[tar.offset:]):
            raise ValueError("unexpected trailing content")
    if tree or directories:
        raise ValueError("incomplete archive")
    return commit, hashlib.sha256(data).hexdigest()


def fetch(commit, work):
    version = version_of(commit)
    name = f"KamiruCho-{version}.tar.gz"
    base = f"https://github.com/effishen/KamiruCho/releases/download/v{version}/"
    run("/usr/bin/curl", "-q", "--silent", "--fail", "--location",
        "--proto", "=https", "--proto-redir", "=https", "--max-redirs", "3",
        "--max-time", "40", "--max-filesize", str(LIMIT),
        "--output", work / name, base + name, env={})
    return verify(work / name, commit)


def web_source(commit, expected_version, expected_digest, work):
    if not official() or version_of(commit) != expected_version:
        raise ValueError("changed release")
    revision, digest = fetch(commit, work)
    if revision != commit or digest != expected_digest:
        raise ValueError("changed package")
    return revision, digest


def main():
    if sys.argv[1] == "official":
        if not official():
            raise ValueError("unsupported source")
        return
    with tempfile.TemporaryDirectory(dir=os.environ.get("KAMIRU_TMP")) as folder:
        work = Path(folder)
        if sys.argv[1] == "source":
            commit = sys.argv[2]
            origin = git("remote", "get-url", "origin").decode().strip()
            if official():
                revision, digest = fetch(commit, work)
            elif origin.startswith("/") and Path(origin).is_dir():
                # Local development mirrors use the operator's existing trust.
                print("Local development mirror. Review the changes before continuing.")
                return
            else:
                raise ValueError("unsupported source")
        elif sys.argv[1] == "web":
            revision, digest = web_source(*sys.argv[2:], work)
        elif sys.argv[1] == "archive":
            revision, digest = verify(Path(sys.argv[2]))
        else:
            raise ValueError("action")
        print(f"Source matches Git commit {revision}. Archive SHA-256 {digest}")


if __name__ == "__main__":
    try:
        main()
    except Exception:
        sys.exit(1)
