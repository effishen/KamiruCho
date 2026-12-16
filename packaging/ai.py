"""Install pinned official CLIs. Each manages its own private KamiruCho sign-in."""
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time


def log(message):
    print(f"[{int(time.time())}] {message}", flush=True)


def require(condition):
    if not condition:
        raise ValueError("Invalid CLI installation")


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def fetch(url, path, limit):
    with path.open("xb") as output:
        subprocess.run(
            [
                "/usr/bin/curl", "-qfsSL", "--proto", "=https", "--proto-redir", "=https",
                "--max-redirs", "5", "--max-time", "300", "--retry", "2",
                "--max-filesize", str(limit), url,
            ],
            env={}, stdout=output, stderr=subprocess.DEVNULL, timeout=970, check=True,
        )
    require(0 < path.stat().st_size <= limit)


def download(staging, program, version, arch, hashes):
    binary = staging / program
    if program == "codex":
        name = f"codex-{arch}-unknown-linux-musl"
        archive = staging / "download.tar.gz"
        fetch(
            f"https://github.com/openai/codex/releases/download/rust-v{version}/{name}.tar.gz",
            archive, 160_000_000,
        )
        require(digest(archive) == hashes["archive"])
        with tarfile.open(archive, "r:gz") as package:
            entry = package.getmember(name)
            require(entry.isfile() and 0 < entry.size <= 480_000_000)
            with package.extractfile(entry) as source, binary.open("xb") as output:
                shutil.copyfileobj(source, output)
    else:
        suffix = "linux-x64" if arch == "x86_64" else "linux-arm64"
        fetch(
            f"https://downloads.claude.ai/claude-code-releases/{version}/{suffix}/claude",
            binary, 390_000_000,
        )
    require(digest(binary) == hashes["sha256"])
    return binary


def check_path(path, directory):
    info = path.lstat()
    require(info.st_uid == os.geteuid())
    if directory:
        require(stat.S_ISDIR(info.st_mode))
    else:
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1)


def access(path, managed, rights="rx", directory=True):
    check_path(path, directory)
    # Limit service access to the specific account roots. Binaries are read-only.
    args = ["/usr/bin/setfacl", "-b"]
    if directory:
        args.append("-k")
    subprocess.run([*args, path], check=True, stderr=subprocess.DEVNULL)
    path.chmod(0o700 if directory else 0o500)
    if managed:
        subprocess.run(
            ["/usr/bin/setfacl", "-m", "u:kamirucho:" + rights, path],
            check=True, stderr=subprocess.DEVNULL,
        )


def prepare(target, managed):
    require(os.geteuid() != 0)
    os.umask(0o077)
    state = Path(os.environ["KAMIRU_STATE"])
    require(state.is_absolute() and state.resolve(strict=True) == state)
    require(target in ("ai", "codex", "claude", "permissions"))
    base = state / "ai"
    if target == "permissions":
        if not base.exists():
            return
    else:
        help_text = subprocess.check_output(
            ["/usr/bin/bwrap", "--help"], env={}, stderr=subprocess.DEVNULL, timeout=5,
        )
        if not all(x in help_text for x in (b"--as-pid-1", b"--ro-bind-fd", b"--bind-fd")):
            log("Use bubblewrap with support for binding file descriptors.")
            raise ValueError("bubblewrap")
    arch = platform.machine()
    require(arch in ("x86_64", "aarch64"))
    supported = json.loads(Path(__file__).with_name("ai.json").read_text())
    for folder in (base, base / "bin"):
        folder.mkdir(exist_ok=True, mode=0o700)
        access(folder, managed)
    for program in ("codex", "claude"):
        directory = base / program
        path = base / "bin" / program
        if target == "permissions":
            if directory.exists():
                access(directory, managed, "rwx")
            if path.exists():
                access(path, managed, directory=False)
            continue
        if target not in (program, "ai"):
            continue
        version = supported[program]["version"]
        hashes = supported[program][arch]
        require(not path.is_symlink())
        if path.exists():
            check_path(path, False)
        directory.mkdir(mode=0o700, exist_ok=True)
        access(directory, managed, "rwx")
        if not path.exists() or digest(path) != hashes["sha256"]:
            log(f"downloading official {program} {version} for {arch}")
            with tempfile.TemporaryDirectory(dir=base / "bin") as temp:
                binary = download(Path(temp), program, version, arch, hashes)
                access(binary, managed, directory=False)
                os.replace(binary, path)
        else:
            access(path, managed, directory=False)
        require(digest(path) == hashes["sha256"])
        log(f"verified {program} {version} SHA-256")


if __name__ == "__main__":
    try:
        require(len(sys.argv) == 3 and sys.argv[2] in ("manual", "managed"))
        prepare(sys.argv[1], sys.argv[2] == "managed")
    except Exception:
        log("CLI setup stopped. Check free space, permissions, network and the signed release version.")
        sys.exit(1)
