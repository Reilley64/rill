"""Measure every corpus program's cost outside the tests and write one machine-readable table.

`cost:measure` enumerates the programs `prototype-status.tsv` lists (read from `prototypes/` in place, under
their listed names) plus the extracted fixture programs of a corpus directory (default `tests/cost/`), measures
each in both load modes through the M5 probe worker (`crates/compiler-tests/tests/m5/cost.rs`), and writes
`target/cost/cost.tsv`: one row per program, mode, analysis (`load` when the load is refused, else `typed` and
`graph`, plus the compilability rule's `compilable` on run rows and `testable` on run and test rows of every
program whose typed run finishes and whose graph run, if any, finishes (a typed report with no receipt has no
graph run)), with the seven columns program, mode, analysis, outcome, work, entries, depth in that order. A program
the harness has no answer for (a missing or unreadable file, a crash, a timeout) is listed in the sibling
`target/cost/unanswered.tsv` with its reason, does not hide the programs after it, and makes the task fail; a
load refusal is a measured outcome and passes. The corpus directory, the prototypes directory and the output path
are arguments with defaults, so a later report step can measure another revision with the head's corpus; program
names do not depend on those paths, so two revisions join on them. Shards run in their own processes under
their own `TMPDIR`, so one crash or hang costs one program and the rest still run.

    mise run cost:measure -- [--corpus <dir>] [--out <file>] [--prototypes <dir>] [--status <file>] [--jobs <n>] [--timeout <secs>]
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
WORKER_TEST = "cost::cost_measure"
COLUMNS = ("program", "mode", "analysis", "outcome", "work", "entries", "depth")
MODE_ORDER = {"run": 0, "test": 1}
ANALYSIS_ORDER = {"load": 0, "typed": 1, "graph": 2, "compilable": 3, "testable": 4}
EMBEDDED = ("hello-world", "string-append", "string-append-growth")
STATUS_TSV = Path("crates/compiler-tests/tests/m5/prototype-status.tsv")
HELLO_WORLD = re.compile(r'const HELLO_WORLD: &str = "((?:[^"\\]|\\.)*)";')
KILL_GRACE = 2


class Failure(Exception):
    pass


def unescape_rust(text):
    return text.encode("utf-8").decode("unicode_escape") if "\\" in text else text


def listed_programs(status_tsv):
    names = []
    for line in status_tsv.read_text().splitlines():
        if not line.startswith("#") and not line.startswith("program\t"):
            name = line.split("\t")[0]
            if name not in names:
                names.append(name)
    return names


def prototype_programs(status_tsv, prototypes, workdir):
    """One staging spec per program of the status table: (name, kind, path, entry)."""
    status_rs = status_tsv.parent / "prototype_status.rs"
    specs = []
    for name in listed_programs(status_tsv):
        if name == "hello-world":
            found = HELLO_WORLD.search(status_rs.read_text())
            if found is None:
                raise Failure(f"{status_rs} has no HELLO_WORLD constant")
            staged = workdir / "programs" / "hello-world.rill"
            staged.parent.mkdir(parents=True, exist_ok=True)
            staged.write_bytes(unescape_rust(found.group(1)).encode("utf-8"))
            specs.append((name, "file", staged.as_posix(), ""))
        elif name in EMBEDDED:
            specs.append((name, "file", (prototypes.parent / "tests" / "prototypes" / f"{name}.rill").as_posix(), ""))
        elif name.startswith("prototypes/"):
            path = prototypes / Path(name).relative_to("prototypes")
            if path.is_file():
                if path.parent == prototypes:
                    specs.append((name, "file", path.as_posix(), ""))
                else:
                    specs.append((name, "dir", path.parent.as_posix(), path.name))
            else:
                specs.append((name, "missing", path.as_posix(), "missing file"))
        else:
            raise Failure(f"{name} is neither a prototypes/ program nor one of {EMBEDDED}")
    return specs


def corpus_programs(corpus):
    """One staging spec per program of the corpus directory. A first-level directory without a
    main.rill groups families and is walked into; inside a family a .rill file or a directory with
    a main.rill is a program and any other directory is reported as a program without an answer."""
    specs = []

    def walk(directory, depth):
        for entry in sorted(directory.iterdir(), key=lambda path: path.name):
            name = entry.relative_to(corpus).as_posix()
            if entry.is_dir():
                if (entry / "main.rill").is_file():
                    specs.append((name + "/main.rill", "dir", entry.as_posix(), "main.rill"))
                elif depth == 1:
                    walk(entry, depth + 1)
                else:
                    specs.append((name, "missing", entry.as_posix(), "no main.rill"))
            elif entry.suffix == ".rill":
                specs.append((name, "file", entry.as_posix(), ""))

    if not corpus.is_dir():
        raise Failure(f"the corpus directory {corpus} does not exist")
    walk(corpus, 1)
    return specs


def worker_binary(root):
    result = subprocess.run(
        ["cargo", "test", "--locked", "--no-default-features", "-p", "compiler-tests", "--test", "m5",
         "--no-run", "--message-format=json"],
        cwd=root, stdout=subprocess.PIPE, text=True,
    )
    if result.returncode != 0:
        raise Failure(f"cargo test --no-run exited {result.returncode}")
    for line in result.stdout.splitlines():
        if not line.startswith("{"):
            continue
        message = json.loads(line)
        target = message.get("target") or {}
        if message.get("reason") == "compiler-artifact" and message.get("executable") and target.get("name") == "m5":
            return Path(message["executable"])
    raise Failure("cargo test --no-run listed no m5 executable")


def crash_detail(code):
    if code is None:
        return "killed"
    return f"crashed: signal {-code}" if code < 0 else f"crashed: exit {code}"


def monitor(process, out, timeout):
    """Wait for the worker; return the blame text when it hangs past the per-program timeout, else None."""
    started = None
    seen = 0
    began = time.monotonic()
    while True:
        text = out.read_text() if out.exists() else ""
        if text.count("STARTED\t") > seen:
            seen = text.count("STARTED\t")
            started = time.monotonic()
        if text.endswith("DONE\n") or process.poll() is not None:
            try:
                process.wait(timeout=KILL_GRACE)
            except subprocess.TimeoutExpired:
                kill(process)
            return None
        if started is not None and time.monotonic() - started > timeout:
            kill(process)
            return "timeout"
        if started is None and time.monotonic() - began > timeout:
            kill(process)
            return "timeout"
        time.sleep(0.25)


def kill(process):
    try:
        os.killpg(process.pid, signal.SIGTERM)
        process.wait(timeout=KILL_GRACE)
    except (subprocess.TimeoutExpired, ProcessLookupError):
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    process.wait()


def clean_root(directory, pid):
    shutil.rmtree(directory / f"rill-m5-{WORKER_TEST}-{pid}", ignore_errors=True)


def parse_rows(out):
    rows = []
    for line in out.read_text().splitlines():
        if line.startswith("STARTED\t") or line == "DONE":
            continue
        rows.append(line.split("\t"))
    return rows


def blamed_program(out):
    """The program the worker was measuring when the shard died: the last started one with no answer rows."""
    names, answered = [], set()
    for line in out.read_text().splitlines():
        fields = line.split("\t")
        if fields[0] == "STARTED":
            names.append(fields[1])
        elif len(fields) == 7:
            answered.add(fields[0])
    return next((name for name in reversed(names) if name not in answered), None)


def run_shard(binary, programs, workdir, index, timeout):
    """Measure `programs` in one process; returns (rows, unanswered). Blames and restarts around crashes and hangs."""
    listing = workdir / f"shard-{index}.list"
    directory = workdir / "tmp" / f"shard-{index}"
    remaining = list(programs)
    rows, unanswered = [], []
    attempt = 0
    while remaining:
        attempt += 1
        if attempt > len(programs) + 1:
            raise Failure(f"shard {index} did not finish after {attempt} attempts")
        listing.write_text("".join("\t".join(program) + "\n" for program in remaining))
        out = workdir / f"shard-{index}.{attempt}.out"
        log = workdir / f"shard-{index}.{attempt}.log"
        directory.mkdir(parents=True, exist_ok=True)
        env = {
            **os.environ,
            "TMPDIR": directory.as_posix(),
            "RILL_M5_COST_LIST": listing.as_posix(),
            "RILL_M5_COST_OUT": out.as_posix(),
        }
        with log.open("w") as log_file:
            process = subprocess.Popen(
                [str(binary), "--exact", WORKER_TEST, "--include-ignored", "--test-threads=1"],
                cwd=workdir, env=env, stdout=log_file, stderr=subprocess.STDOUT, start_new_session=True,
            )
            blame = monitor(process, out, timeout)
        clean_root(directory, process.pid)
        text = out.read_text() if out.exists() else ""
        if text.endswith("DONE\n"):
            rows += parse_rows(out)
            break
        attempt_rows = parse_rows(out) if out.exists() else []
        name = blamed_program(out) if out.exists() else None
        if name is None:
            raise Failure(f"shard {index} ended ({blame or crash_detail(process.returncode)}) before measuring anything:\n{log.read_text()}")
        answered = {row[0] for row in attempt_rows} - {name}
        rows += [row for row in attempt_rows if row[0] in answered]
        unanswered.append((name, blame or crash_detail(process.returncode)))
        position = next(i for i, program in enumerate(remaining) if program[0] == name)
        remaining = remaining[position + 1 :]
    return rows, unanswered


def split(rows):
    """No-answer rows (analysis -) separate from the table's own rows."""
    cost_rows, unanswered = [], []
    for row in rows:
        if len(row) != 7:
            raise Failure(f"a worker row is not seven columns: {row!r}")
        if row[2] == "-":
            unanswered.append((row[0], row[3]))
        else:
            cost_rows.append(row)
    return cost_rows, unanswered


def write_table(out, rows, unanswered):
    unique = {}
    for row in rows:
        unique.setdefault((row[0], row[1], row[2]), row)
    ordered = sorted(
        unique.values(),
        key=lambda row: (row[0], MODE_ORDER.get(row[1], 9), ANALYSIS_ORDER.get(row[2], 9)),
    )
    out.write_text("\t".join(COLUMNS) + "\n" + "".join("\t".join(row) + "\n" for row in ordered))
    answers = out.parent / "unanswered.tsv"
    unique_unanswered = sorted(set(unanswered))
    answers.write_text("".join(f"{name}\t{reason}\n" for name, reason in unique_unanswered))
    return len(ordered), len(unique_unanswered)


def main(argv=None, root=ROOT):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--prototypes", type=Path, default=root / "prototypes")
    parser.add_argument("--status", type=Path, default=root / STATUS_TSV)
    parser.add_argument("--corpus", type=Path, default=root / "tests" / "cost")
    parser.add_argument("--out", type=Path, default=root / "target" / "cost" / "cost.tsv")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--bin", type=Path)
    args = parser.parse_args(argv)
    jobs = max(1, args.jobs)
    args.prototypes = args.prototypes.resolve()
    args.status = args.status.resolve()
    args.corpus = args.corpus.resolve()
    args.out = args.out.resolve()
    started = time.monotonic()
    try:
        workdir = args.out.parent
        for path in (args.out, workdir / "unanswered.tsv"):
            path.unlink(missing_ok=True)
        for stale in workdir.glob("shard-*"):
            stale.unlink()
        shutil.rmtree(workdir / "tmp", ignore_errors=True)
        workdir.mkdir(parents=True, exist_ok=True)
        binary = args.bin or worker_binary(root)
        specs = prototype_programs(args.status, args.prototypes, workdir)
        specs += corpus_programs(args.corpus)
        programs, unanswered = [], []
        for spec in specs:
            if spec[1] == "missing":
                unanswered.append((spec[0], spec[3]))
            else:
                programs.append(spec)
        programs.sort()
        rows = []
        shards = [programs[index::jobs] for index in range(jobs)]
        with ThreadPoolExecutor(max_workers=jobs) as pool:
            results = list(pool.map(
                lambda pair: run_shard(binary, pair[1], workdir, pair[0], args.timeout),
                ((index, shard) for index, shard in enumerate(shards) if shard),
            ))
        for cost_rows, shard_unanswered in results:
            good, bad = split(cost_rows)
            rows += good
            unanswered += shard_unanswered + bad
    except Failure as failure:
        print(f"cost:measure: {failure}", file=sys.stderr)
        return 2
    measured, missing = write_table(args.out, rows, unanswered)
    for name, reason in sorted(set(unanswered)):
        print(f"cost:measure: no answer for {name}: {reason}", file=sys.stderr)
    print(
        f"cost:measure: {measured} rows for the measured programs, {missing} without an answer, "
        f"written to {args.out} in {time.monotonic() - started:.1f} s"
    )
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main())