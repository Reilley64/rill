#!/usr/bin/env python3
"""Run a command in its own process group and stop it when the host needs it.

Samples load and free disk once a minute, and kills the whole process group
on the limits, the timeout, a stall (no output for the stall bound) or a
signal to the watcher itself. The kill follows a TERM and a grace, so Packer
can cancel cleanly and delete its VM first, and it waits for the group to
empty, not just its leader. Used by build-base-image.sh so a macOS image
build cannot take the shared Mac down with it."""
import argparse
import os
import signal
import subprocess
import sys
import time

TERM_GRACE_S = 120.0


def disk_free_gb():
    stats = os.statvfs("/System/Volumes/Data")
    return stats.f_bavail * stats.f_frsize / 1e9


def group_is_empty(pid):
    """True when no process of the group is left to signal. A member that is
    dead but not yet reaped answers EPERM, which means the same here: every
    member is the watcher's own descendant."""
    try:
        os.killpg(pid, 0)
        return False
    except (ProcessLookupError, PermissionError):
        return True


def stop_group(process, grace):
    """TERM the group and wait for it to empty; KILL whatever is left."""
    try:
        os.killpg(process.pid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        pass
    else:
        deadline = time.monotonic() + grace
        while time.monotonic() < deadline and not group_is_empty(process.pid):
            time.sleep(1)
        if not group_is_empty(process.pid):
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline and not group_is_empty(process.pid):
                time.sleep(0.5)
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        pass


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Run a command in its own process group and stop it when the host needs it.")
    parser.add_argument("--timeout", type=float, required=True, help="hard timeout in seconds")
    parser.add_argument("--max-load", type=float, default=12.0)
    parser.add_argument("--min-disk-gb", type=float, default=37.0)
    parser.add_argument("--max-stall-s", type=float, default=1200.0,
                        help="stop the command when its output has not grown for this long")
    parser.add_argument("--term-grace-s", type=float, default=TERM_GRACE_S,
                        help="seconds between TERM and KILL of the process group")
    parser.add_argument("--log", help="append the command's output to this file")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    command = args.command[1:] if args.command[:1] == ["--"] else args.command
    if not command:
        parser.error("no command given")

    log = open(args.log, "ab") if args.log else subprocess.DEVNULL
    signalled = {"hit": False}

    def on_signal(_signum, _frame):
        signalled["hit"] = True

    saved_handlers = {sig: signal.signal(sig, on_signal)
                      for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)}
    process = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT,
                               stdin=subprocess.DEVNULL, start_new_session=True)
    begin = time.monotonic()
    next_sample = begin
    last_progress = begin
    log_size = os.fstat(log.fileno()).st_size if args.log else 0
    stopped = None
    try:
        while process.poll() is None:
            now = time.monotonic()
            if now - begin >= args.timeout:
                stopped = f"the {args.timeout:g} s timeout passed"
                break
            if signalled["hit"]:
                stopped = "the watcher received a signal"
                break
            if now >= next_sample:
                next_sample = now + 60
                load = os.getloadavg()[0]
                if load > args.max_load:
                    stopped = f"host load {load:.2f} passed {args.max_load:g}"
                    break
                disk = disk_free_gb()
                if disk < args.min_disk_gb:
                    stopped = f"host free disk {disk:.1f} GB passed under {args.min_disk_gb:g}"
                    break
            if args.log:
                size = os.fstat(log.fileno()).st_size
                if size != log_size:
                    log_size = size
                    last_progress = now
                elif now - last_progress >= args.max_stall_s:
                    stopped = f"the command produced no output for {args.max_stall_s:g} s"
                    break
            time.sleep(1)
    finally:
        # An exception while watching must not orphan the group either.
        if stopped or process.poll() is None:
            stop_group(process, args.term_grace_s)
        if log is not subprocess.DEVNULL:
            log.close()
        for sig, handler in saved_handlers.items():
            signal.signal(sig, handler)

    if stopped:
        print(f"stopped: {stopped}", file=sys.stderr)
        return 70
    return process.returncode or 0


if __name__ == "__main__":
    sys.exit(main())
