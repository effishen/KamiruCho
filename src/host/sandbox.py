"""Linux API 1 bootstrap. Only Core supplies this code and the numeric limits."""
import ctypes
import errno
import json
import os
from pathlib import Path
import resource
import runpy
import signal
import sys
import time


def restrict():
    # Open files only in the read-only system tree or disposable package.
    # No process creation, sockets, new namespaces, devices or signalling.
    lib = ctypes.CDLL("libseccomp.so.2")
    lib.seccomp_init.restype = ctypes.c_void_p
    lib.seccomp_rule_add.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_int, ctypes.c_uint]
    lib.seccomp_load.argtypes = [ctypes.c_void_p]
    ctx = lib.seccomp_init(0x00050000 | errno.EPERM)
    if not ctx:
        raise RuntimeError("filter")
    allowed = """
        read write readv writev pread64 lseek close openat stat fstat newfstatat
        statx access faccessat faccessat2 getcwd readlink readlinkat getdents64
        mmap mprotect munmap mremap madvise brk fcntl ioctl dup dup2 dup3
        getpid getppid gettid getuid geteuid getgid getegid getgroups
        getrandom clock_gettime clock_getres gettimeofday time times
        nanosleep clock_nanosleep sched_yield sched_getaffinity getcpu
        futex futex_time64 rseq set_robust_list rt_sigreturn rt_sigprocmask
        rt_sigaction sigaltstack getrusage getrlimit prlimit64 uname sysinfo
        poll ppoll select pselect6 exit exit_group restart_syscall
    """
    for name in allowed.split():
        number = lib.seccomp_syscall_resolve_name(name.encode("ascii"))
        if number >= 0 and lib.seccomp_rule_add(ctx, 0x7fff0000, number, 0):
            raise RuntimeError("rule")
    if lib.seccomp_load(ctx):
        raise RuntimeError("filter")


def supervise(child, percent):
    # Linux process CPU clock. Cap each 100 ms interval independently.
    # The namespace exits when its supervisor exits, also on a failed check.
    clock = (~child << 3) | 2
    start = time.monotonic_ns()
    used = time.clock_gettime_ns(clock)
    while True:
        if os.waitpid(child, os.WNOHANG)[0]:
            return
        now = time.monotonic_ns()
        elapsed = time.clock_gettime_ns(clock)
        if now - start >= 100_000_000:
            start, used = now, elapsed
        if elapsed - used >= percent * 1_000_000:
            os.kill(child, signal.SIGSTOP)
            time.sleep(max(0, (start + 100_000_000 - time.monotonic_ns()) / 1e9))
            os.kill(child, signal.SIGCONT)
        else:
            time.sleep(0.005 if percent < 100 else 0.05)


os.umask(0o077)
percent = int(sys.argv[1])
for name, text in json.loads(sys.stdin.buffer.readline()).items():
    Path(name).write_text(text, encoding="utf-8")
resource.setrlimit(resource.RLIMIT_FSIZE, (0, 0))
sys.argv = ["worker.py"]
child = os.fork()
if child:
    os.close(0)
    os.close(1)
    supervise(child, percent)
else:
    restrict()
    sys.path.insert(0, "/package")
    runpy.run_path("worker.py", run_name="__main__")
