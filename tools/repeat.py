"""Run one cargo test target many times at a high thread count.

`repeat.py <package>:<test binary> <runs> <threads>` builds the target once, then runs it <runs> times with
`--test-threads=<threads>`, for example `repeat.py rill-runtime:harness 150 27`. It prints one line per failed run, naming
the log that keeps that run's output, then `runs=<n> threads=<t> failed=<f>`, and exits with the number of failed runs,
at most 255. A usage error or a failed build exits 2 and prints no summary line.
"""
import re
import subprocess
import sys
from pathlib import Path

USAGE = "usage: repeat.py <package>:<test binary> <runs> <threads>"
TARGET = re.compile(r"([^:\s]+):([^:\s]+)")
MAX_STATUS = 255


def capture(command):
    return subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)


def parse(argv):
    if len(argv) != 3 or not TARGET.fullmatch(argv[0]) or not all(re.fullmatch(r"[1-9][0-9]*", value) for value in argv[1:]):
        return None
    package, binary = TARGET.fullmatch(argv[0]).groups()
    return package, binary, int(argv[1]), int(argv[2])


def main(argv, run=capture, logs=Path("target/repeat"), out=sys.stdout, err=sys.stderr):
    parsed = parse(argv)
    if parsed is None:
        print(USAGE, file=err)
        return 2
    package, binary, runs, threads = parsed
    test = ["cargo", "test", "--locked", "-p", package, "--test", binary]
    build = run([*test, "--no-run"])
    if build.returncode != 0:
        print(build.stdout, file=err)
        print(f"repeat: building {package}:{binary} failed (status {build.returncode})", file=err)
        return 2
    logs.mkdir(parents=True, exist_ok=True)
    failed = 0
    for number in range(1, runs + 1):
        result = run([*test, "--", f"--test-threads={threads}"])
        if result.returncode != 0:
            failed += 1
            log = logs / f"{package}-{binary}-run-{number}.log"
            log.write_text(result.stdout)
            print(f"run {number} FAILED (status {result.returncode}) {log}", file=out, flush=True)
    print(f"runs={runs} threads={threads} failed={failed}", file=out, flush=True)
    return min(failed, MAX_STATUS)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
