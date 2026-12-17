"""Open a storage grant in a killable process before entering the worker namespace."""
import json
import os
import re
import stat
import sys


def mount_type(fd):
    with open(f"/proc/self/fdinfo/{fd}", encoding="ascii") as f:
        mount = next(line.split()[1] for line in f if line.startswith("mnt_id:"))
    with open("/proc/self/mountinfo", encoding="utf-8", errors="replace") as f:
        for line in f:
            if line.startswith(mount + " "):
                return line.split(" - ", 1)[1].split()[0]
    raise ValueError


def directory(path, kind):
    if not path.startswith("/") or any(p in ("", ".", "..") for p in path.split("/")[1:]):
        raise ValueError
    fd = os.open("/", os.O_PATH | os.O_DIRECTORY)
    for part in path.split("/")[1:]:
        child = os.open(part, os.O_NOFOLLOW | os.O_PATH | os.O_DIRECTORY, dir_fd=fd)
        os.close(fd)
        fd = child
    types = {
        "local": {"ext2", "ext3", "ext4", "xfs", "btrfs", "zfs", "f2fs", "vfat",
                  "exfat", "ntfs", "ntfs3", "tmpfs", "overlay", "bcachefs"},
        "smb": {"smb3", "cifs"},
        "nfs": {"nfs", "nfs4"},
        "other": {"fuse.sshfs", "fuse.rclone", "fuse.davfs", "ceph", "fuse.glusterfs"},
    }
    if kind != "grant" and mount_type(fd) not in types[kind]:
        raise ValueError
    return fd


def main():
    # Read exactly one private line. The installed worker source follows on stdin.
    data = bytearray()
    while len(data) < 8192:
        c = os.read(0, 1)
        if not c:
            raise ValueError
        if c == b"\n":
            break
        data.extend(c)
    request = json.loads(data)
    fd = directory(request["path"], request["kind"])
    if sys.argv[1] == "read":
        name = request["file"]
        if not re.fullmatch("[a-f0-9]{64}[.]mp4", name):
            raise ValueError
        src = os.open(name, os.O_NOFOLLOW | os.O_NONBLOCK | os.O_RDONLY, dir_fd=fd)
        info = os.fstat(src)
        if not stat.S_ISREG(info.st_mode) or info.st_size != request["bytes"]:
            raise ValueError
        remaining = info.st_size
        while remaining:
            buf = os.read(src, min(1024**2, remaining))
            if not buf:
                raise ValueError
            remaining -= len(buf)
            sys.stdout.buffer.write(buf)
        return
    os.set_inheritable(fd, True)
    os.execv("/usr/bin/bwrap", ["bwrap", "--bind-fd", str(fd), "/archive", *sys.argv[1:]])


try:
    main()
except Exception:
    sys.exit(1)
