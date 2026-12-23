#!/usr/bin/env python3
"""Run a command in its own process group and stop it when the host needs it.

Adapted from the ci-6lqa4 prototype's watched(): samples load and free disk
once a minute, kills the process group on the limits or the timeout, and
propagates the command's exit status. Used by build-base-image.sh so a image
build cannot take the shared Mac down with it.
"""
import argparse
import os
import signal
import subprocess
import sys
import time


def disk_free_gb():
    stats = os.statvfs("/System/Volumes/Data")
    return stats.f_bavail * stats.f_frsize / 1e9


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--timeout", type=float, required=True, help="hard timeout in seconds")
    parser.add_argument("--max-load", type=float, default=12.0)
    parser.add_argument("--min-disk-gb", type=float, default=37.0)
    parser.add_argument("--log", help="append the command's output to this file")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    command = args.command[1:] if args.command[:1] == ["--"] else args.command
    if not command:
        parser.error("no command given")

    log = open(args.log, "ab") if args.log else subprocess.DEVNULL
    process = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT,
                               stdin=subprocess.DEVNULL, start_new_session=True)
    begin = time.monotonic()
    stopped = None
    try:
        while process.poll() is None:
            now = time.monotonic()
            if now - begin >= args.timeout:
                stopped = f"the {args.timeout:g} s timeout passed"
                break
            load = os.getloadavg()[0]
            if load > args.max_load:
                stopped = f"host load {load:.2f} passed {args.max_load:g}"
                break
            disk = disk_free_gb()
            if disk < args.min_disk_gb:
                stopped = f"host free disk {disk:.1f} GB passed under {args.min_disk_gb:g}"
                break
            time.sleep(60)
    finally:
        if process.poll() is None or stopped:
            for sig in (signal.SIGTERM, signal.SIGKILL):
                try:
                    os.killpg(process.pid, sig)
                except ProcessLookupError:
                    break
                try:
                    process.wait(timeout=15)
                    break
                except subprocess.TimeoutExpired:
                    pass
        if log is not subprocess.DEVNULL:
            log.close()

    if stopped:
        print(f"stopped: {stopped}", file=sys.stderr)
        return 70
    return process.returncode or 0


if __name__ == "__main__":
    sys.exit(main())