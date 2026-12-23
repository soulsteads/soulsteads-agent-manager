"""Test-only PTY wrapper for a synthetic local owner-enrollment code."""
import errno
import os
import pty
import re
import select
import sys
import time

binary, root = sys.argv[1:]
pid, fd = pty.fork()
if pid == 0:
    os.execv(binary, [binary, "account-enrollment", root])
output = b""
reaped = False
try:
    deadline = time.monotonic() + 10
    while True:
        remaining = deadline - time.monotonic()
        assert remaining > 0 and select.select([fd], [], [], remaining)[0], "enrollment CLI timeout"
        try:
            data = os.read(fd, 4096)
        except OSError as exc:
            if exc.errno != errno.EIO:
                raise
            break
        if not data:
            break
        output += data
    status = os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])
    reaped = True
    assert status == 0, "enrollment CLI failed"
    match = re.search(rb"One-time enrollment code \(valid for 30 minutes\): ([0-9a-f]{32})", output)
    assert match, "enrollment code not printed"
    # Consumed only by the isolated browser fixture, not logged.
    print(match[1].decode("ascii"))
finally:
    os.close(fd)
    if not reaped:
        try:
            os.kill(pid, 9)
        except ProcessLookupError:
            pass
        os.waitpid(pid, 0)
