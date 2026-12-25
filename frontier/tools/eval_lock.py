"""The same advisory lock as the engine's standalone verification scripts."""
import fcntl
import os
from pathlib import Path


def acquire():
    path = Path(__file__).resolve().parents[1] / "output/engine/serial.lock"
    path.parent.mkdir(parents=True, exist_ok=True)
    # Reuse the parent's open file description for nested checks.
    inherited = Path("/proc/self/fd/9")
    if inherited.exists() and inherited.samefile(path):
        fd = 9
    else:
        fd = os.open(path, os.O_CREAT | os.O_WRONLY, 0o666)
        if fd != 9:
            os.dup2(fd, 9)
            os.close(fd)
    try:
        fcntl.flock(9, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        print("Another evaluation is running. Waiting for the engine lock.", flush=True)
        fcntl.flock(9, fcntl.LOCK_EX)
