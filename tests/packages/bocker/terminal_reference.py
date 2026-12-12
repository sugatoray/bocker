"""Compare one installed CLI against the Docker attach contract using local Alpine.

Run with python terminal_reference.py docker or python terminal_reference.py bocker.
The selected engine must already have alpine:3.22 and support interactive terminals.
"""
import os
import pty
import select
import subprocess
import sys
import termios
import time
import uuid


def attach(cli, name, prefix, escape, *flags):
    master, slave = pty.openpty()
    try:
        original = termios.tcgetattr(slave)
        with subprocess.Popen(
            [cli, "attach", *flags, name], stdin=slave, stdout=slave, stderr=slave
        ) as client:
            try:
                deadline = time.monotonic() + 10
                while termios.tcgetattr(slave)[3] & termios.ICANON:
                    if client.poll() is not None or time.monotonic() >= deadline:
                        raise AssertionError("client never entered raw mode")
                    time.sleep(0.02)
                os.write(master, prefix)
                # Wait for terminal echo before sending the escape sequence.
                output = b""
                while prefix not in output:
                    if not select.select([master], [], [], 5)[0] or time.monotonic() >= deadline:
                        raise AssertionError(f"missing echo in {output!r}")
                    output += os.read(master, 4096)
                os.write(master, escape)
                code = client.wait(timeout=10)
                assert code == (0 if escape == b"\n" else 1), code
                assert termios.tcgetattr(slave) == original, "terminal settings changed"
            finally:
                if client.poll() is None:
                    client.kill()
    finally:
        os.close(slave)
        os.close(master)


def main(cli):
    name = "tty-" + uuid.uuid4().hex

    def run(*args):
        return subprocess.check_output([cli, *args], timeout=25)

    run("run", "--pull=never", "-dit", "--name", name, "alpine:3.22",
        "sh", "-c", 'test -t 0 && test -t 1 || exit 17; read -r msg; echo "reply $msg"')
    try:
        attach(cli, name, b"one-", b"\x10\x11")
        attach(cli, name, b"two-", b"\x01\x02", "--detach-keys", "ctrl-a,ctrl-b")
        attach(cli, name, b"three", b"\n")
        assert run("wait", name).strip() == b"0"
        logs = run("logs", name)
        assert b"reply one-two-three" in logs, logs
        print(cli, "passed the three-client terminal check")
    finally:
        run("rm", "-f", name)


if __name__ == "__main__":
    main(sys.argv[1])
