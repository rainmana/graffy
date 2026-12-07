#!/usr/bin/env python3
"""Drive a command inside a pseudo-terminal, the way a human at a keyboard would.

graffy only reads approvals from stdin when stdin is a terminal, so a pipe
cannot reach that path. This runs the command with a real (pseudo) terminal on
stdin/stdout/stderr and plays a script against it.

    pty_drive.py [--check-exit] <timeout-seconds> <command> [args...] --- <step>...

Steps, in order:
    expect=TEXT   wait until TEXT appears in the output after the last match
    send=TEXT     type TEXT (include the newline yourself)
    secret=TEXT   type a test credential once terminal echo is off, then Enter
    approve       wait for the next displayed approval code and enter it
    interrupt     press Ctrl-C

With --check-exit the command must also exit successfully.
Exit status: 0 when every step ran and the command then exited; 1 when a step
timed out (the missing text is named on stderr). The terminal transcript is
written to stdout either way. Standard library only; Unix only.
"""

import errno
import fcntl
import os
import pty
import re
import select
import signal
import struct
import sys
import termios
import time


def main() -> int:
    args = sys.argv[1:]
    check_exit = args[0] == "--check-exit"
    if check_exit:
        args = args[1:]
    timeout = float(args[0])
    split = args.index("---")
    command, steps = args[1:split], args[split + 1 :]

    pid, terminal = pty.fork()
    if pid == 0:
        # A new pseudo-terminal may start with no rows or columns in CI.
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 32, 120, 0, 0))
        os.execvp(command[0], command)

    seen = b""
    cursor = 0  # output before this was already matched by an earlier expect

    hung_up = False

    def read_some(deadline: float) -> bool:
        """Append available output to `seen`. False at timeout or hang-up."""
        nonlocal seen, hung_up
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return False
        ready, _, _ = select.select([terminal], [], [], remaining)
        if not ready:
            return False
        try:
            chunk = os.read(terminal, 4096)
        except OSError as error:  # Linux reports a PTY hangup as EIO.
            if error.errno != errno.EIO:
                raise
            chunk = b""
        hung_up = not chunk
        seen += chunk
        return bool(chunk)

    failure = None
    exit_code = 0
    for step in steps:
        kind, _, text = step.partition("=")
        if kind == "send":
            os.write(terminal, text.encode())
        elif kind == "secret":
            deadline = time.monotonic() + timeout
            while termios.tcgetattr(terminal)[3] & termios.ECHO:
                if time.monotonic() >= deadline:
                    failure = "terminal echo still enabled at credential prompt"
                    break
                time.sleep(0.01)
            if failure:
                break
            os.write(terminal, text.encode() + b"\r")
        elif kind == "approve":
            prompt = rb"To approve, type ([0-9A-HJKMNP-TV-Z]{6}) and press Enter\."
            deadline = time.monotonic() + timeout
            while (match := re.search(prompt, seen[cursor:])) is None:
                if not read_some(deadline):
                    failure = "timed out waiting for the approval code"
                    break
            if failure:
                break
            cursor += match.end()
            os.write(terminal, match.group(1) + b"\n")
        elif kind == "interrupt":
            os.write(terminal, b"\x03")
        elif kind == "expect":
            wanted = text.encode()
            deadline = time.monotonic() + timeout
            while wanted not in seen[cursor:]:
                if not read_some(deadline):
                    reason = "terminal closed" if hung_up else f"timed out after {timeout:g}s"
                    failure = f"{reason} waiting for {text!r}"
                    break
            if failure:
                break
            cursor = seen.index(wanted, cursor) + len(wanted)
        else:
            failure = f"unknown step {step!r}"
            break

    if failure is None:
        deadline = time.monotonic() + timeout
        while read_some(deadline):
            pass
        # The terminal hangs up a moment before the exit status is ready.
        finished, status = os.waitpid(pid, os.WNOHANG)
        while finished == 0 and time.monotonic() < deadline:
            time.sleep(0.01)
            finished, status = os.waitpid(pid, os.WNOHANG)
        if finished == 0:
            failure = f"command still running {timeout:g}s after the last step"
        elif check_exit:
            exit_code = os.waitstatus_to_exitcode(status)
    if failure is not None:
        try:
            finished, status = os.waitpid(pid, os.WNOHANG)
            if not finished:
                os.kill(pid, signal.SIGKILL)
                _, status = os.waitpid(pid, 0)
            elif hung_up:
                failure += f" (child exit status {os.waitstatus_to_exitcode(status)})"
        except (ProcessLookupError, ChildProcessError):
            pass

    sys.stdout.write(seen.decode(errors="replace"))
    sys.stdout.flush()
    if failure is not None:
        sys.stderr.write(f"pty_drive: {failure}\n")
        return 1
    if exit_code:
        sys.stderr.write(f"pty_drive: command exited with status {exit_code}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
