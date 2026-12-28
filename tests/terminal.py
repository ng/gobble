"""Run the CLI in a fixed-size PTY and return its transcript to the Rust tests."""
import fcntl
import os
import pty
import select
import struct
import subprocess
import sys
import termios
import time

binary, width, *args = sys.argv[1:]
master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 30, int(width), 0, 0))
with subprocess.Popen([binary, *args], stdin=slave, stdout=slave, stderr=slave) as child:
    os.write(master, b"\n")
    transcript = bytearray()
    deadline = time.monotonic() + 30
    while child.poll() is None or select.select([master], [], [], 0)[0]:
        if time.monotonic() > deadline:
            child.kill()
            raise TimeoutError(args)
        if select.select([master], [], [], 0.05)[0]:
            transcript.extend(os.read(master, 65536))
    sys.stdout.buffer.write(transcript.removeprefix(b"\r\n"))
    sys.exit(child.returncode)
