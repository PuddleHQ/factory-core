#!/usr/bin/env python3
"""Copies a growing file to stdout until the process that writes it has gone.

usage: follow.py <pid> <file>
       follow.py --self-test

Exits 0 once the process is gone and all it wrote is copied, and 141 when the
reader of stdout has gone. `tail -f --pid` does neither on every machine: that
of the CI runner (uutils) stops without a last read, which loses the end of the
output, and exits 0 when its reader leaves.
"""

import os
import select
import signal
import subprocess
import sys
import tempfile
import time

READER_GONE = 141


def running(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


def reader_gone(out):
    poll = select.poll()
    poll.register(out, 0)
    return any(event & (select.POLLERR | select.POLLHUP) for _, event in poll.poll(0))


def follow(alive, log, out, pause=0.1):
    while True:
        # Before the read: what the process wrote until its end is then read.
        last = not alive()
        while data := os.read(log, 65536):
            try:
                while data:
                    data = data[os.write(out, data) :]
            except BrokenPipeError:
                return READER_GONE
        if last:
            return 0
        if reader_gone(out):
            return READER_GONE
        time.sleep(pause)


def is_full(pipe):
    poll = select.poll()
    poll.register(pipe, select.POLLOUT)
    return not poll.poll(0)


def self_test():
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "log")
        with open(path, "ab", buffering=0) as writer, open(path, "rb", buffering=0) as log:
            # The process writes its last line and ends just as it is looked at.
            def ends_now():
                writer.write(b"last\n")
                return False

            writer.write(b"first\n")
            read_end, write_end = os.pipe()
            assert follow(ends_now, log.fileno(), write_end) == 0
            os.close(write_end)
            with os.fdopen(read_end, "rb") as copied:
                assert copied.read() == b"first\nlast\n", "the end of the output is lost"

            # A reader that leaves ends the copy, of a silent process too.
            looks = iter([True, True])
            read_end, write_end = os.pipe()
            os.close(read_end)
            code = follow(lambda: next(looks), log.fileno(), write_end, pause=0)
            assert code == READER_GONE, "a silent process was followed without a reader"
            writer.write(b"more\n")
            assert follow(lambda: True, log.fileno(), write_end) == READER_GONE
            os.close(write_end)

        # The reader's pipe does not block, and is full before the reader reads.
        text = b"x" * 300_000
        with open(path, "wb") as log:
            log.write(text)
        gone = subprocess.Popen(["true"])
        gone.wait()
        read_end, write_end = os.pipe()
        os.set_blocking(write_end, False)
        copy = subprocess.Popen([sys.executable, "-I", __file__, str(gone.pid), path], stdout=write_end)
        with os.fdopen(read_end, "rb") as slow:
            while copy.poll() is None and not is_full(write_end):
                time.sleep(0.01)
            os.close(write_end)
            assert slow.read() == text, "a slow reader lost the end of the output"
        assert copy.wait() == 0, "a slow reader failed the copy"
    print("follow self-test: ok")


def main(args):
    if args == ["--self-test"]:
        self_test()
        return 0
    if len(args) != 2 or not args[0].isdigit():
        sys.exit(__doc__)
    # Ctrl-C ends it by the signal, without a traceback, so bash ends too.
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    pid = int(args[0])
    # The caller's pipe can be one that does not block. A slow reader fills it,
    # and the write would then fail.
    os.set_blocking(sys.stdout.fileno(), True)
    with open(args[1], "rb", buffering=0) as log:
        return follow(lambda: running(pid), log.fileno(), sys.stdout.fileno())


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
