"""Compare every corpus program at a base revision with the head and fail on regressions.

`compare:programs -- <base>` takes the base revision as its argument and compares it with the
head (the current checkout, or --head <rev>): every program of the committed corpus plus the
generated set runs through `rill check`, `rill run` and `rill test` at each side, one program at
a time, and the task fails when a program that ran at the base is refused, crashes, times out or
changes exit status or output at the head. A program whose base result is a refusal and that the
head accepts is reported as newly accepted and does not fail the task, and neither does a head
crash after a base refusal or limit stop, which is listed under its own heading with the head's
real status. A timeout kills the whole process group, is reported, and is never counted as equal;
a program with no answer on the base side is listed and does not fail; check is compared
separately, and a program refused by check at both sides whose base run or test gave no answer is
listed under its own heading, since nothing else would show a new refusal there. The report carries no timings and no temporary paths, so the same two commits give the
same report twice; the base is the only oracle and nothing is stored. Progress goes to standard
error, one line every 100 programs with the count and the elapsed time; rows are written as they
are measured to report.partial.tsv, renamed to report.tsv on completion, so an interrupted run
leaves a partial report marked by its name.

The corpus is taken from the invoking checkout: the prototypes listed by prototype-status.tsv,
the programs of tests/cost/, the committed reviewer probes of tests/compare/programs/ and the
generated set of tools/compare_gen.py over tests/compare/seeds.tsv. --corpus <dir> replaces the
whole enumeration with one directory, which the tests use with stub prefixes.

    mise run compare:programs -- <base> [--head <rev>] [--base-prefix <dir>] [--head-prefix <dir>]
                                       [--allow <file>] [--timeout <secs>] [--out <dir>] [--cache <dir>]

An installation prefix is a staged layout with bin/rill beside lib/rill. --base-prefix and
--head-prefix take one as is; without them the tool builds the revision through that revision's
own `mise run build:prototypes` in a temporary worktree and caches the prefix under <cache>/<sha>.
Builds run one at a time and need LLVM_SYS_231_PREFIX (mise run setup:llvm). A side measures the
comparison only when its answers are about programs: R0602, R0604 and R9000 are toolchain
failures and answer nothing, so a side whose runs all carry such a code, or that timed out
everywhere with nothing running, fails the task; a scoped corpus whose programs are refused by
source errors at both sides is legitimate. --allow names an
allowlist of decided differences: a row is program, command, verdict, bead and reason and covers
exactly that difference — a row decided for a changed output (regression-changed) covers no crash,
refusal or timeout, and the verdict is the one the report prints. Decided rows belong to the
comparison they were decided for, so --allow passes them and the committed
tools/compare-exceptions.tsv stays empty; a row that matches no difference fails the task.
"""
import argparse
import hashlib
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))

import cost  # noqa: E402  (the corpus enumeration of cost:measure)

COMMANDS = ("check", "run", "test")
OUTPUT_CAP = 1 << 20  # bytes per stream; a program that prints past it is killed
KILL_GRACE = 2.0  # seconds between SIGTERM and SIGKILL of a timed-out group
BUILD_TIMEOUT = 3600.0
GIT_TIMEOUT = 120.0
ERROR_RE = re.compile(r"error\[R\d+\]")
INCOMPLETE = "rill: analysis is incomplete"
DIFFERENCE_VERDICTS = ("newly-accepted", "changed-refused", "crashed")


def _differs(verdict):
    return verdict.startswith("regression") or verdict in DIFFERENCE_VERDICTS


Failure = cost.Failure


class Run:
    """The outcome of one rill invocation: no answer, or a status with its two streams."""

    def __init__(self, status=None, stdout=b"", stderr=b"", timed_out=False, killed_for_output=False):
        # A process that died of a signal reports negative in Python; the driver contract names it
        # 128 plus the signal number, and the report prints that form.
        self.status = status if status is None or status >= 0 else 128 - status
        self.stdout = stdout
        self.stderr = stderr
        self.timed_out = timed_out
        self.killed_for_output = killed_for_output

    @property
    def no_answer(self):
        return self.timed_out or self.killed_for_output


def _group_gone(pid):
    """True when the group of `pid` is gone or no longer signallable: ESRCH, or EPERM, which on
    macOS a group holding only zombies returns — and after the leader is reaped its pid can be
    reused, so EPERM means the handle no longer names a group of ours either way."""
    try:
        os.killpg(pid, 0)
    except (ProcessLookupError, PermissionError):
        return True
    return False


def kill_group(process):
    """SIGTERM, a grace period, then SIGKILL: every member of the group dies, and it is verified empty."""
    pid = process.pid
    try:
        os.killpg(pid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        pass
    try:
        process.wait(timeout=KILL_GRACE)
    except subprocess.TimeoutExpired:
        pass
    for _ in range(2):
        try:
            os.killpg(pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            break
        try:
            process.wait(timeout=KILL_GRACE)
        except subprocess.TimeoutExpired:
            pass
    deadline = time.monotonic() + KILL_GRACE * 2
    while not _group_gone(pid):
        if time.monotonic() > deadline:
            raise Failure(f"process group {pid} survived the kill")
        time.sleep(0.1)


def kill_leftovers(process):
    """After a normal exit, kill any group member that outlived the leader: nothing leaks."""
    if _group_gone(process.pid):
        return
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        return
    deadline = time.monotonic() + KILL_GRACE
    while not _group_gone(process.pid):
        if time.monotonic() > deadline:
            raise Failure(f"process group {process.pid} survived the leftover kill")
        time.sleep(0.05)


class _Interrupted(BaseException):
    def __init__(self, signum):
        super().__init__(signum)
        self.signum = signum


_SPAWNING = False
_SIGNALED = None


def _interrupt(signum, _frame):
    """Record or raise: while a child is being spawned the signal is only recorded, because
    there is no handle to kill yet; otherwise it stops everything now. The three stop signals
    are set to ignore first, so a second signal cannot interrupt the cleanup itself."""
    global _SIGNALED
    if _SPAWNING:
        _SIGNALED = signum
        return
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, signal.SIG_IGN)
    raise _Interrupted(signum)


def _run(argv, cwd, env, timeout, cap, out_path, err_path=None):
    """Run argv in its own session with both streams in files, never pipes: a survivor holding
    a pipe would hang the wait. The whole group dies on the time limit, a cap breach, an
    exception or a signal, and the exit is verified. Returns (status, timed_out, killed)."""
    global _SPAWNING, _SIGNALED
    streams = [out_path] if err_path is None else [out_path, err_path]
    with out_path.open("wb") as out_file:
        err_file = out_file if err_path is None else err_path.open("wb")
        _SPAWNING = True
        try:
            process = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=out_file, stderr=err_file,
                                       cwd=str(cwd), env=env, start_new_session=True)
        except BaseException:
            _SPAWNING = False
            if _SIGNALED is not None:
                signum, _SIGNALED = _SIGNALED, None
                raise _Interrupted(signum)
            raise
        try:
            _SPAWNING = False
            if _SIGNALED is not None:
                signum, _SIGNALED = _SIGNALED, None
                kill_group(process)
                raise _Interrupted(signum)
            deadline = time.monotonic() + timeout
            timed_out = killed_for_output = False
            while True:
                try:
                    process.wait(timeout=0.05)
                    break
                except subprocess.TimeoutExpired:
                    pass
                if cap is not None and any(path.stat().st_size > cap for path in streams):
                    kill_group(process)
                    killed_for_output = True
                    break
                if time.monotonic() > deadline:
                    kill_group(process)
                    timed_out = True
                    break
            status = process.returncode
            if not timed_out and not killed_for_output:
                kill_leftovers(process)
                # An exit racing the cap poll must not change the verdict: the final size counts too.
                if cap is not None and any(path.stat().st_size > cap for path in streams):
                    killed_for_output = True
            return status, timed_out, killed_for_output
        except BaseException:
            kill_group(process)
            raise
        finally:
            if err_file is not out_file:
                err_file.close()


def run_one(rill, command, program, timeout, stage_dir):
    """Run `rill <command> <program>` once. The working and temp directories are one fixed path
    under the stage, cleared before every run: a program that prints its cwd or TMPDIR gives both
    sides the same text, no state carries between runs, and an interrupted run cannot break the
    next one. The streams sit outside the working directory; the staged program path is the same
    for both sides, so outputs join on it."""
    run_dir = stage_dir / ".run"
    if run_dir.exists():
        shutil.rmtree(run_dir, ignore_errors=True)
    cwd = run_dir / "cwd"
    tmp = run_dir / "tmp"
    cwd.mkdir(parents=True)
    tmp.mkdir()
    env = dict(os.environ)
    env["TMPDIR"] = str(tmp)
    out_path, err_path = run_dir / "stdout", run_dir / "stderr"
    try:
        status, timed_out, killed_for_output = _run([str(rill), command, str(program)],
                                                    cwd, env, timeout, OUTPUT_CAP, out_path, err_path)
        return Run(status, out_path.read_bytes(), err_path.read_bytes(), timed_out, killed_for_output)
    finally:
        shutil.rmtree(run_dir, ignore_errors=True)


DISCOVERED = re.compile(r"^rill: \d+ discovered, ", re.M)


def classify(command, run):
    """The outcome a driver contract names: ran with its status, refused, a limit stop, or an error.

    Exit 0 is never a refusal: `run` passes the program's own status through and the streams are
    the program's own. ADR 0035 and the driver status table make 1, 2 and 3 the driver's statuses:
    a program ends with 0, 101 or 128 plus a signal. So under run and test a refusal is status 1,
    2 or 3 carrying the error form, and a test that ran prints `rill: N discovered, ...`; under a
    driver status the error form without that line is an error, never a program's own exit.
    Check keeps its rule: 0 ran, 1 with the error form refused, 3 with INCOMPLETE a limit stop.
    A refusal whose code differs from another side's is a changed refusal, compared by code and
    not by message text.
    """
    if run.no_answer:
        return "no-answer"
    text = run.stderr.decode(errors="replace")
    if command == "check":
        if run.status == 0:
            return "ran"
        if run.status == 1 and ERROR_RE.search(text):
            return "refused"
        if run.status == 3 and INCOMPLETE in text:
            return "limit"
        return "error"
    if run.status == 0:
        return "ran"
    if run.status == 3 and INCOMPLETE in text:
        return "limit"
    if run.status in (1, 2, 3):
        ran_test = command == "test" and DISCOVERED.search(text) is not None
        if ERROR_RE.search(text):
            return "ran" if ran_test else "refused"
        return "ran" if ran_test else "error"
    return "ran"


def refusal_codes(run):
    return tuple(sorted(set(ERROR_RE.findall(run.stderr.decode(errors="replace")))))


TOOLCHAIN_CODES = {"error[R0602]", "error[R0604]", "error[R9000]"}


def toolchain_failure(run):
    return any(code in TOOLCHAIN_CODES for code in refusal_codes(run))


def crashed(command, run):
    # 101 is a panic the program chose under run and test; under check no program runs, so it
    # can only be rill panicking itself.
    return run.status is not None and (run.status >= 128 or (command == "check" and run.status == 101))

def fingerprint(run):
    return hashlib.sha256(run.stdout + b"\n---\n" + run.stderr).hexdigest()[:12]


def no_answer_text(run):
    return "timed out" if run.timed_out else "hit the output cap"


def compare_command(command, base, head):
    """One verdict for one (program, command): same, a regression-* naming what the head did,
    newly-accepted, crashed, changed-refused or no-answer. Only a base that ran can regress, and
    the regression is split by the head's outcome — changed output or status, refused, a limit
    stop, a crash or no answer — so an allowlist row decided for one covers none of the others.
    A base refusal the head accepts is an improvement and is listed, not failed, and so is a
    head crash after a base refusal or limit stop. A real status is always printed."""
    bc, hc = classify(command, base), classify(command, head)
    if bc in ("no-answer", "error"):
        detail = no_answer_text(base) if bc == "no-answer" else f"{bc}({base.status})"
        return "no-answer", f"base {detail}"
    if bc == "ran":
        if hc == "ran" and (base.status, fingerprint(base)) == (head.status, fingerprint(head)):
            return "same", ""
        if not head.no_answer and crashed(command, head):
            return "regression-crashed", f"base ran({base.status}) -> head ran({head.status})"
        if hc == "refused":
            return "regression-refused", f"base ran({base.status}) -> head refused({head.status})"
        if hc == "limit":
            return "regression-limit", f"base ran({base.status}) -> head limit({head.status})"
        if hc in ("no-answer", "error"):
            detail = no_answer_text(head) if hc == "no-answer" else f"error({head.status})"
            return "regression-no-answer", f"base ran({base.status}) -> head {detail}"
        return "regression-changed", f"base ran({base.status}) output {fingerprint(base)} -> head {head.status} output {fingerprint(head)}"
    if bc in ("refused", "limit") and not head.no_answer and crashed(command, head):
        return "crashed", f"base {bc}({base.status}) -> head ran({head.status})"
    if hc == "ran":
        return "newly-accepted", f"base {bc}({base.status}) -> head ran({head.status})"
    if hc in ("no-answer", "error"):
        detail = no_answer_text(head) if hc == "no-answer" else f"{hc}({head.status})"
        return "no-answer", f"head {detail}"
    if bc == hc == "refused":
        if refusal_codes(base) != refusal_codes(head):
            return "changed-refused", f"base {','.join(refusal_codes(base))} -> head {','.join(refusal_codes(head))}"
        return "same-refused", ""
    if bc == hc and base.status == head.status:
        return "same-refused", ""
    return "changed-refused", f"base {bc}({base.status}) -> head {hc}({head.status})"


def normalize(text, replacements):
    for needle, placeholder in replacements:
        text = text.replace(needle, placeholder)
    return text


def compare_program(spec, base_rill, head_rill, timeout, stage_dir):
    """Stage one program at one fixed path under its corpus name and run all three commands at
    both sides, in order. The same staged path serves both sides, so outputs join on it, while
    every run gets its own working and temp directory.

    Returns (name, command, base_run, head_run, replacements) rows; the caller classifies and
    compares so the verdict logic stays in one place.
    """
    name, kind, path, entry = spec
    target = stage_dir / name
    if target.is_dir():
        shutil.rmtree(target)
    elif target.exists():
        target.unlink()
    stage_dir.mkdir(parents=True, exist_ok=True)
    if kind == "dir":
        shutil.copytree(path, target)
        program = target / entry
    else:
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, target)
        program = target
    replacements = ((str(stage_dir), "<stage>"),)
    rows = []
    try:
        for command in COMMANDS:
            base = run_one(base_rill, command, program, timeout, stage_dir)
            head = run_one(head_rill, command, program, timeout, stage_dir)
            rows.append((name, command, base, head, replacements))
    finally:
        # Leave no sibling behind for the next program.
        if target.is_dir():
            shutil.rmtree(target, ignore_errors=True)
        elif target.exists():
            target.unlink(missing_ok=True)
    return rows


def read_allowlist(path):
    """Rows of `program<TAB>command<TAB>verdict<TAB>bead<TAB>reason`; a comment header is allowed.
    Every row must name the program, command and verdict it decides, and the bead that decided it."""
    rows = []
    for number, line in enumerate(Path(path).read_text().splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        fields = line.split("\t")
        if len(fields) != 5 or not all(field.strip() for field in fields[:4]):
            raise Failure(f"{path}:{number}: a row is program, command, verdict, bead and reason, tab separated, with a bead named")
        rows.append(tuple(field.strip() for field in fields))
    return rows


def _quiet(argv, cwd):
    try:
        result = subprocess.run(argv, cwd=str(cwd), capture_output=True, text=True, timeout=GIT_TIMEOUT)
    except subprocess.TimeoutExpired:
        raise Failure(f"{' '.join(argv)} timed out after {GIT_TIMEOUT:.0f}s")
    if result.returncode != 0:
        raise Failure(f"{' '.join(argv)} exited {result.returncode}: {result.stderr.strip()}")
    return result.stdout


def git(args, cwd):
    return _quiet(["git", *args], cwd)


def resolve_prefix(rev, prefix, cache, side):
    """The staged layout of one side: the flag as is, the cache by full SHA, or a build."""
    if prefix:
        path = Path(prefix).resolve()
        if not (path / "bin" / "rill").is_file():
            raise Failure(f"the {side} prefix {path} has no bin/rill")
        return path, rev or str(path)
    if not rev:
        raise Failure(f"the {side} side names no revision and no --{side}-prefix")
    sha = git(["rev-parse", "--verify", f"{rev}^{{commit}}"], cwd=ROOT).strip()
    cached = Path(cache) / sha / "prefix"
    if (cached / "bin" / "rill").is_file() and (cached / "lib" / "rill").is_dir():
        return cached, sha
    return build_prefix(sha, Path(cache)), sha


def build_prefix(sha, cache):
    """Build one revision through its own build:prototypes in a temporary worktree and cache the
    prefix by an atomic rename, so an interrupted copy is never trusted. The build runs in its own
    session with its output in a log file: a survivor cannot hold a pipe, and the group dies on a
    signal, an exception or the limit before the worktree is removed."""
    llvm = os.environ.get("LLVM_SYS_231_PREFIX")
    if not llvm:
        raise Failure("building a side needs LLVM_SYS_231_PREFIX (mise run setup:llvm)")
    main = Path(git(["worktree", "list", "--porcelain"], cwd=ROOT).splitlines()[0].split(" ", 1)[1])
    worktrees = main / "worktrees"
    worktrees.mkdir(parents=True, exist_ok=True)
    workdir = Path(tempfile.mkdtemp(prefix="compare-build.", dir=str(worktrees)))
    try:
        git(["worktree", "add", "--detach", "--quiet", str(workdir), sha], cwd=ROOT)
        environment = dict(os.environ)
        environment["CARGO_TARGET_DIR"] = str(workdir / "target")
        environment["TMPDIR"] = str(workdir / "target" / "tmp")
        (workdir / "target" / "tmp").mkdir(parents=True, exist_ok=True)
        _quiet(["mise", "trust"], workdir)
        (cache / sha).mkdir(parents=True, exist_ok=True)
        log = cache / sha / "build.log"
        status, timed_out, _ = _run(["mise", "run", "build:prototypes"], workdir, environment,
                                    BUILD_TIMEOUT, None, log)
        if timed_out:
            raise Failure(f"build:prototypes at {sha[:8]} timed out after {BUILD_TIMEOUT:.0f}s; log in {log}")
        if status != 0:
            raise Failure(f"build:prototypes at {sha[:8]} exited {status}; log in {log}")
        staged = workdir / "target" / "prototypes" / "prefix"
        if not (staged / "bin" / "rill").is_file():
            raise Failure(f"build:prototypes at {sha[:8]} staged no prefix")
        destination = cache / sha / "prefix"
        if destination.exists():
            shutil.rmtree(destination)
        destination.parent.mkdir(parents=True, exist_ok=True)
        partial = destination.parent / f"prefix.partial.{os.getpid()}"
        try:
            shutil.copytree(staged, partial)
            os.rename(partial, destination)
        finally:
            shutil.rmtree(partial, ignore_errors=True)
        return destination
    finally:
        subprocess.run(["git", "worktree", "remove", "--force", str(workdir)], cwd=str(ROOT),
                       capture_output=True, timeout=GIT_TIMEOUT)
        git(["worktree", "prune"], cwd=ROOT)


def enumerate_programs(root, corpus_override=None):
    """The programs to compare, named relative to their source, sorted and unique by name."""
    root = Path(root)
    if corpus_override:
        specs = cost.corpus_programs(Path(corpus_override).resolve())
    else:
        workdir = root / "target" / "compare"
        workdir.mkdir(parents=True, exist_ok=True)
        specs = cost.prototype_programs(root / cost.STATUS_TSV, root / "prototypes", workdir)
        specs += cost.corpus_programs(root / "tests" / "cost")
        probes = root / "tests" / "compare" / "programs"
        if probes.is_dir():
            specs += cost.corpus_programs(probes)
        seeds = root / "tests" / "compare" / "seeds.tsv"
        if seeds.is_file():
            import compare_gen
            specs += compare_gen.programs(seeds, workdir / "generated")
    unique = {}
    for spec in specs:
        if spec[0] in unique and unique[spec[0]] is not spec:
            raise Failure(f"two corpus programs are named {spec[0]!r}; rename one")
        unique[spec[0]] = spec
    return [unique[name] for name in sorted(unique)]


def main(argv=None):
    signal.signal(signal.SIGINT, _interrupt)
    signal.signal(signal.SIGTERM, _interrupt)
    signal.signal(signal.SIGHUP, _interrupt)
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("base", help="the base revision, or a label when --base-prefix is given")
    parser.add_argument("--head", default=None, help="the head revision (default: the current checkout)")
    parser.add_argument("--base-prefix", default=None)
    parser.add_argument("--head-prefix", default=None)
    parser.add_argument("--allow", default=None,
                        help="an allowlist of decided differences; defaults to tools/compare-exceptions.tsv")
    parser.add_argument("--timeout", type=float, default=120.0)
    parser.add_argument("--out", default=None)
    parser.add_argument("--cache", default=str(ROOT / "target" / "compare-cache"))
    parser.add_argument("--corpus", default=None)
    args = parser.parse_args(argv)
    started = time.monotonic()
    try:
        if args.allow:
            if not Path(args.allow).is_file():
                raise Failure(f"no allowlist at {args.allow}")
            allowlist = read_allowlist(args.allow)
        else:
            committed = ROOT / "tools" / "compare-exceptions.tsv"
            allowlist = read_allowlist(committed) if committed.is_file() else []
        head_rev = args.head
        if head_rev is None and not args.head_prefix:
            head_rev = git(["rev-parse", "HEAD"], cwd=ROOT).strip()
            if git(["status", "--porcelain"], cwd=ROOT).strip():
                raise Failure("the head is the current checkout and it is dirty; commit, or pass --head-prefix")
        base_prefix, base_label = resolve_prefix(args.base, args.base_prefix, args.cache, "base")
        head_prefix, head_label = resolve_prefix(head_rev or "", args.head_prefix, args.cache, "head")
        base_rill, head_rill = base_prefix / "bin" / "rill", head_prefix / "bin" / "rill"
        out = (Path(args.out).resolve() if args.out
               else ROOT / "target" / "compare" / re.sub(r"[^A-Za-z0-9._-]", "-", f"{args.base}-vs-{head_label or 'head'}"))
        out.mkdir(parents=True, exist_ok=True)
        for stale_file in ("report.tsv", "summary.txt", "report.partial.tsv"):
            (out / stale_file).unlink(missing_ok=True)
        specs = enumerate_programs(ROOT, args.corpus)
        if not specs:
            raise Failure("the corpus holds no programs")
        for name, kind, _, _ in specs:
            if kind == "missing":
                raise Failure(f"corpus program {name} is listed but has no file")
        stage_dir = out / "stage"
        judged = []
        facts = {"base": [False, False, False], "head": [False, False, False]}
        with (out / "report.partial.tsv").open("w") as report_file:
            report_file.write("program\tcommand\tverdict\tdetail\n")
            for count, spec in enumerate(specs, 1):
                program_judged, program_facts = judge_program(
                    compare_program(spec, base_rill, head_rill, args.timeout, stage_dir))
                judged.extend(program_judged)
                for row in program_judged:
                    report_file.write("\t".join(row) + "\n")
                report_file.flush()
                for side in ("base", "head"):
                    for index in range(3):
                        facts[side][index] |= program_facts[side][index]
                if count % 100 == 0:
                    print(f"compare:programs: {count} programs measured, "
                          f"{time.monotonic() - started:.1f} s elapsed", file=sys.stderr)
        os.replace(out / "report.partial.tsv", out / "report.tsv")
    except _Interrupted as interruption:
        return 128 + interruption.signum
    except (Failure, OSError, subprocess.SubprocessError) as failure:
        print(f"compare:programs: {failure}", file=sys.stderr)
        return 2
    except Exception as failure:
        print(f"compare:programs: {failure}", file=sys.stderr)
        return 2
    answered = {side: measured[0] and (measured[1] or not measured[2]) for side, measured in facts.items()}
    return write_summary(judged, allowlist, base_label, head_label, out, started, answered)


def judge_program(program_rows):
    """Normalise, classify and compare one program's rows. Returns (judged_rows, facts): per
    side, [check answered, some run ran, some run unanswered]. A check answers when it ran, hit
    a limit or was refused with a non-toolchain code; a run answers by running the program —
    toolchain failures and no-answers answer nothing about it."""
    judged = []
    facts = {"base": [False, False, False], "head": [False, False, False]}
    for name, command, base, head, replacements in program_rows:
        for run in (base, head):
            run.stdout = normalize(run.stdout.decode(errors="replace"), replacements).encode()
            run.stderr = normalize(run.stderr.decode(errors="replace"), replacements).encode()
        verdict, detail = compare_command(command, base, head)
        judged.append((name, command, verdict, detail))
        for side, run in (("base", base), ("head", head)):
            if command == "check":
                outcome = classify("check", run)
                answered = outcome in ("ran", "limit") or (outcome == "refused" and not toolchain_failure(run))
                facts[side][0] |= answered
            elif command == "run":
                outcome = classify("run", run)
                facts[side][1] |= outcome == "ran"
                facts[side][2] |= not (outcome == "ran" or outcome == "limit"
                                       or (outcome == "refused" and not toolchain_failure(run)))
    return judged, facts


def write_summary(judged, allowlist, base_label, head_label, out, started, answered):
    differences = {}
    for name, command, verdict, detail in judged:
        if _differs(verdict):
            differences.setdefault(name, []).append((command, verdict, detail))
    diff_keys = {(name, command, verdict) for name, entries in differences.items() for command, verdict, _ in entries}
    allowed_rows = [row for row in allowlist if (row[0], row[1], row[2]) in diff_keys]
    stale_rows = [row for row in allowlist if (row[0], row[1], row[2]) not in diff_keys]
    covered = {(row[0], row[1], row[2]): row for row in allowed_rows}

    counts = {}
    for _, _, verdict, _ in judged:
        counts[verdict] = counts.get(verdict, 0) + 1
    uncovered_regressions = sum(1 for name, command, verdict, _ in judged
                                if verdict.startswith("regression") and (name, command, verdict) not in covered)
    summary = [f"compare:programs: base {base_label} vs head {head_label}",
               f"{len({name for name, _, _, _ in judged})} programs, {len(judged)} invocations per side",
               ""]
    failed = uncovered_regressions > 0 or bool(stale_rows) or not answered["base"] or not answered["head"]
    for side in ("base", "head"):
        if not answered[side]:
            summary.append(f"the {side} side answered no program; nothing was measured on it")
            summary.append("")
    for title, matches in (("regressions", lambda v: v.startswith("regression")),
                           ("newly accepted", lambda v: v == "newly-accepted"),
                           ("crashes at the head", lambda v: v == "crashed"),
                           ("timeouts and no answers", lambda v: v == "no-answer"),
                           ("changed refusals", lambda v: v == "changed-refused")):
        section = [(name, command, v, detail) for name, command, v, detail in judged if matches(v)]
        summary.append(f"{title}: {len(section)}")
        for name, command, verdict, detail in section:
            mark = " [allowed]" if (name, command, verdict) in covered else ""
            summary.append(f"  {name} {command}: {detail}{mark}")
        summary.append("")
    check_verdicts = {name: verdict for name, command, verdict, _ in judged if command == "check"}
    hidden = []
    for name, command, verdict, detail in judged:
        if (command != "check" and verdict == "no-answer" and detail.startswith("base")
                and check_verdicts.get(name) in ("same-refused", "changed-refused") and name not in hidden):
            hidden.append(name)
    if hidden:
        summary.append(f"refused at both with an unanswered side: {len(hidden)}")
        for name in hidden:
            summary.append(f"  {name}: check refuses at both sides while a base run or test answered nothing")
        summary.append("")
    summary.append(f"allowed differences: {len(covered)}")
    for key in sorted(covered):
        program, command, verdict, bead, reason = covered[key]
        summary.append(f"  {program} {command} {verdict}: {bead} ({reason})")
    if stale_rows:
        summary.append(f"stale allowlist rows: {len(stale_rows)}")
        for program, command, verdict, bead, reason in stale_rows:
            summary.append(f"  {program} {command} {verdict}: {bead} ({reason}) names a difference that is not present")
    summary.append(f"unchanged: {counts.get('same', 0)} same, {counts.get('same-refused', 0)} refused at both")
    (out / "summary.txt").write_text("\n".join(summary) + "\n")
    print("\n".join(summary))
    print(f"compare:programs: report in {out} in {time.monotonic() - started:.1f} s")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())