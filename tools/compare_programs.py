"""Compare every corpus program at a base revision with the head and fail on regressions.

`compare:programs -- <base>` takes the base revision as its argument and compares it with the
head (the current checkout, or --head <rev>): every program of the committed corpus plus the
generated set runs through `rill check`, `rill run` and `rill test` at each side, one program at
a time, and the task fails when a program that ran at the base is refused, crashes, times out or
changes exit status or output at the head. Comparing a base from before warning[R0702] with a
head after it reports each new warning as a changed output of check. A program whose base result
is a refusal and that the head accepts is reported as newly accepted and does not fail the task,
and neither does a head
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
the programs of tests/cost/, the probe programs of tests/compare/programs/ from earlier reviews
and tasks and the generated set of tools/compare_gen.py over tests/compare/seeds.tsv. --corpus
<dir> replaces the whole enumeration with one directory, which the tests use with stub prefixes.

    mise run compare:programs -- <base> [--head <rev>] [--base-prefix <dir>] [--head-prefix <dir>]
                                       [--allow <file>] [--timeout <secs>] [--out <dir>] [--cache <dir>]

An installation prefix is a staged layout with bin/rill beside lib/rill. --base-prefix and
--head-prefix take one as is; without them the tool builds the revision through that revision's
own `mise run build:prototypes` in a temporary worktree and caches the prefix under <cache>/<sha>.
Builds run one at a time and need LLVM_SYS_231_PREFIX (mise run setup:llvm).

The endings this tool tells apart, read from crates/cli/src/check.rs, compile.rs, driver.rs, report.rs,
main.rs and the runtime rather than from ADR 0035, which leaves out rill test:

    check 0 silent or warning[R0702] from cb7ff385 on  ran
    check 1 error[R0605] or a source code              refused
    check 2 error[R0603], 1 error[R0602]/[R0604],
          3 error[R9000]                               toolchain failure
    check 3 rill: analysis is incomplete               limit
    check 101 thread 'main' panicked, or >=128         rill died
    run 0 the program's own streams                    ran
    run 101 "panic: <message>"                         ran      the program's own panic, ADR 0035
    run >=128 a signal, or a signal to rill            crashed  128+number; nowhere told apart
    run 101 thread 'main' panicked, no panic line      rill died
    run error[R0602]/[R0603]/[R0604]/[R9000]           toolchain failure: cc, archive, backend
    run 1 error[R0605] or a source code                refused
    run 3 rill: analysis is incomplete                 limit
    test 0 every expectation passed                    ran
    test 1 the discovered line, an expectation failed  ran
    test 1 the discovered line, ended early: panicked  ran      the program's own panic
    test 1 the discovered line, ended early: a signal  crashed  the line sits directly below
    test 3 rill: analysis is incomplete                limit
    test 3 error[R9000] records cannot be correct      toolchain failure: impossible record
    test 101 thread 'main' panicked                    rill died
    test >=128 interrupted, the report first if the    rill died
          test program had started; a rill killed by
          another signal prints none
    test source codes and R0605 refused at 1; R0602,   refused or toolchain failure
          R0603, R0604 and R9000 as under check
    any command, a timeout or the output cap            no answer

A rill death is a crash at the head (regression-crashed, or crashed after a base refusal,
limit or toolchain failure) and a toolchain failure at the base, where a head that runs is
newly accepted and not a failure; a head crash after a base refusal, limit, toolchain failure
or rill death is listed under crashes at the head and likewise does not fail. A side is measured
when a check ran, hit a limit or was
refused by a source error and some run ran a program; a rill death never counts as a run
that ran. A signal death of rill under run is not told from the program's own and counts as
a run that ran. If both sides die of the same signal without output, the verdict is same,
although the head's rill may have died before it started the program. With no program run
under run, any toolchain failure — R0602, R0603, R0604 or
R9000 — any error or any no answer fails the side, so a scoped corpus whose programs are
refused by source errors at both sides is legitimate while a broken cc, an R0602
installation or a base whose run times out everywhere fails the task. An error[R0602] of a
side that is a toolchain failure fails the task per program and command, names the side and
the program, and no allowlist row covers it; R0602 comes only from the installation, cc or
a build without LLVM. --allow names an allowlist of decided differences: a row is program,
command, verdict, bead and reason and covers exactly that difference — a row decided for a
changed output (regression-changed) covers no crash, refusal or timeout, and the verdict is
the one the report prints. Decided rows belong to the comparison they were decided for, so
--allow passes them and the committed tools/compare-exceptions.tsv stays empty; a row that
matches no difference fails the task.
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
ERROR_RE = re.compile(r"^error\[R\d+\]", re.M)
INCOMPLETE = "rill: analysis is incomplete"
DIFFERENCE_VERDICTS = ("regression", "newly-accepted", "changed-refused", "crashed")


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


_SIGNALED = None


def _interrupt(signum, _frame):
    """Record the first stop signal; checkpoints in the run consume it, so no kill, copy or
    worktree removal is interrupted half-way."""
    global _SIGNALED
    if _SIGNALED is None:
        _SIGNALED = signum


def _check_signalled():
    """Consume a recorded signal and stop the run; _run's exception path kills the group."""
    global _SIGNALED
    if _SIGNALED is not None:
        signum, _SIGNALED = _SIGNALED, None
        raise _Interrupted(signum)


def _run(argv, cwd, env, timeout, cap, out_path, err_path=None):
    """Run argv in its own session with both streams in files, never pipes: a survivor holding
    a pipe would hang the wait. The whole group dies on the time limit, a cap breach, an
    exception or a signal, and the exit is verified. Returns (status, timed_out, killed)."""
    streams = [out_path] if err_path is None else [out_path, err_path]
    with out_path.open("wb") as out_file:
        err_file = out_file if err_path is None else err_path.open("wb")
        process = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=out_file, stderr=err_file,
                                   cwd=str(cwd), env=env, start_new_session=True)
        try:
            _check_signalled()
            deadline = time.monotonic() + timeout
            timed_out = killed_for_output = False
            while True:
                try:
                    process.wait(timeout=0.05)
                    break
                except subprocess.TimeoutExpired:
                    pass
                _check_signalled()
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
TEST_SIGNAL_END = "rill: ended early: a signal ended the test program ("


def _test_signal_end(text):
    """True when the driver's ended-early signal line sits directly below its last counts
    line: the report is written after the program's own output, so a program cannot imitate
    the pair from behind it."""
    last = None
    for match in re.finditer(r"^rill: \d+ discovered, [^\n]*", text, re.M):
        last = match
    return last is not None and text[last.end():].startswith("\n" + TEST_SIGNAL_END)


def classify(command, run):
    """The outcome a driver contract names: ran, a crash of the program, the death of rill
    itself, a limit stop, a refusal by a source code or a toolchain code, an error, or no
    answer. The module docstring's table lists the endings this tool tells apart, read from the
    driver's source. A refusal whose code differs from another side's is a changed refusal,
    compared by code and not by message text."""
    if run.no_answer:
        return "no-answer"
    text = run.stderr.decode(errors="replace")
    if run.status == 0:
        return "ran"
    if run.status == 3 and INCOMPLETE in text:
        return "limit"
    if command == "check":
        # check runs no program: 101 and a signal are rill itself, never the program's.
        if run.status == 101 or run.status >= 128:
            return "rill-died"
        if ERROR_RE.search(text):
            return "refused"
        return "error"
    if command == "test":
        # The driver maps a panic and a signal of the test program to status 1 with its own
        # ended-early line; a signal is the crash, told from the program's own panic by
        # the driver's text. 101 and >=128 under test are rill itself.
        if run.status == 1 and _test_signal_end(text):
            return "crashed"
        if run.status == 101 or run.status >= 128:
            return "rill-died"
        if run.status == 1:
            # Only status 1 carries the driver's report of a test that ran; a counts line at
            # another status is the program's own text over a driver outcome below.
            if DISCOVERED.search(text):
                return "ran"
            if ERROR_RE.search(text):
                return "refused"
        if run.status in (2, 3) and ERROR_RE.search(text):
            return "refused"
        return "error"
    # run: the program's own statuses pass through (ADR 0035). A panic carries its "panic: "
    # line; 101 without it is rill panicking itself, and a signal death of the program or of
    # rill is told apart nowhere below 128 plus the number.
    if run.status == 101:
        return "ran" if re.search(r"^panic: ", text, re.M) else "rill-died"
    if run.status >= 128:
        return "crashed"
    if run.status in (1, 2, 3):
        if ERROR_RE.search(text):
            return "refused"
        return "error"
    return "ran"


def refusal_codes(run):
    return tuple(sorted(set(ERROR_RE.findall(run.stderr.decode(errors="replace")))))


TOOLCHAIN_CODES = {"error[R0602]", "error[R0603]", "error[R0604]", "error[R9000]"}


def toolchain_failure(run):
    return any(code in TOOLCHAIN_CODES for code in refusal_codes(run))


def fingerprint(run):
    return hashlib.sha256(run.stdout + b"\n---\n" + run.stderr).hexdigest()[:12]


def no_answer_text(run):
    return "timed out" if run.timed_out else "hit the output cap"


def compare_command(command, base, head):
    """One verdict for one (program, command): same, a regression-* naming what the head did,
    newly-accepted, crashed, changed-refused or no-answer. Only a base that ran or crashed can
    regress, and the regression is split by the head's outcome — a crash of rill or of the
    program, a changed output or status, refused, a limit stop or no answer — so an allowlist
    row decided for one covers none of the others. A base refusal, limit, toolchain failure or
    rill death that the head accepts is an improvement and is listed, not failed, and so is a
    head crash after them. A real status is always printed."""
    bc, hc = classify(command, base), classify(command, head)
    if bc in ("no-answer", "error"):
        detail = no_answer_text(base) if bc == "no-answer" else f"{bc}({base.status})"
        return "no-answer", f"base {detail}"
    if bc in ("ran", "crashed"):
        if hc in ("ran", "crashed") and (base.status, fingerprint(base)) == (head.status, fingerprint(head)):
            return "same", ""
        if not head.no_answer and hc in ("crashed", "rill-died"):
            return "regression-crashed", f"base {bc}({base.status}) -> head crashed({head.status})"
        if hc == "refused":
            return "regression-refused", f"base {bc}({base.status}) -> head refused({head.status})"
        if hc == "limit":
            return "regression-limit", f"base {bc}({base.status}) -> head limit({head.status})"
        if hc in ("no-answer", "error"):
            detail = no_answer_text(head) if hc == "no-answer" else f"error({head.status})"
            return "regression-no-answer", f"base {bc}({base.status}) -> head {detail}"
        return "regression-changed", f"base {bc}({base.status}) output {fingerprint(base)} -> head {head.status} output {fingerprint(head)}"
    # A base refusal, limit, toolchain failure or rill death: the head's crash is listed under
    # its own heading, an acceptance is an improvement, and a refusal compares by code.
    if not head.no_answer and hc in ("crashed", "rill-died"):
        return "crashed", f"base {bc}({base.status}) -> head crashed({head.status})"
    if hc == "ran":
        return "newly-accepted", f"base {bc}({base.status}) -> head ran({head.status})"
    if hc in ("no-answer", "error"):
        detail = no_answer_text(head) if hc == "no-answer" else f"{hc}({head.status})"
        return "no-answer", f"head {detail}"
    if bc in ("refused", "limit") and hc in ("refused", "limit"):
        base_codes, head_codes = refusal_codes(base), refusal_codes(head)
        if base_codes == head_codes and base.status == head.status:
            return "same-refused", ""
        if base_codes and head_codes:
            return "changed-refused", f"base {','.join(base_codes)} -> head {','.join(head_codes)}"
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
        shutil.rmtree(workdir, ignore_errors=True)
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
        specs += cost.corpus_programs(probes)
        seeds = root / "tests" / "compare" / "seeds.tsv"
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
    out = None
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
        _check_signalled()
        head_prefix, head_label = resolve_prefix(head_rev or "", args.head_prefix, args.cache, "head")
        _check_signalled()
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
        r0602 = []
        with (out / "report.partial.tsv").open("w") as report_file:
            report_file.write("program\tcommand\tverdict\tdetail\n")
            for count, spec in enumerate(specs, 1):
                _check_signalled()
                program_judged, program_facts, program_r0602 = judge_program(
                    compare_program(spec, base_rill, head_rill, args.timeout, stage_dir))
                judged.extend(program_judged)
                r0602.extend(program_r0602)
                for row in program_judged:
                    report_file.write("\t".join(row) + "\n")
                report_file.flush()
                for side in ("base", "head"):
                    for index in range(3):
                        facts[side][index] |= program_facts[side][index]
                if count % 100 == 0:
                    print(f"compare:programs: {count} programs measured, "
                          f"{time.monotonic() - started:.1f} s elapsed", file=sys.stderr)
        answered = {side: measured[0] and (measured[1] or not measured[2]) for side, measured in facts.items()}
        rc = write_summary(judged, allowlist, base_label, head_label, out, started, answered, r0602)
        os.replace(out / "report.partial.tsv", out / "report.tsv")
    except _Interrupted as interruption:
        if out is not None:
            (out / "summary.txt").unlink(missing_ok=True)
        return 128 + interruption.signum
    except Exception as failure:
        if out is not None:
            (out / "summary.txt").unlink(missing_ok=True)
        print(f"compare:programs: {failure}", file=sys.stderr)
        return 2
    return rc


def judge_program(program_rows):
    """Normalise, classify and compare one program's rows. Returns (judged_rows, facts,
    r0602): per side, [check answered, some run ran, some run unanswered]; and the rows whose
    toolchain failure carries R0602, which fails the task per program and command. A
    check answers when it ran, hit a limit or was refused with a non-toolchain code; a run
    answers by running the program — toolchain failures, rill deaths and no-answers answer
    nothing about it."""
    judged = []
    facts = {"base": [False, False, False], "head": [False, False, False]}
    r0602 = []
    for name, command, base, head, replacements in program_rows:
        for run in (base, head):
            run.stdout = normalize(run.stdout.decode(errors="replace"), replacements).encode()
            run.stderr = normalize(run.stderr.decode(errors="replace"), replacements).encode()
        verdict, detail = compare_command(command, base, head)
        judged.append((name, command, verdict, detail))
        for side, run in (("base", base), ("head", head)):
            outcome = classify(command, run)
            if command == "check":
                answered = outcome in ("ran", "limit") or (outcome == "refused" and not toolchain_failure(run))
                facts[side][0] |= answered
            elif command == "run":
                facts[side][1] |= outcome in ("ran", "crashed")
                facts[side][2] |= not (outcome in ("ran", "crashed") or outcome == "limit"
                                       or (outcome == "refused" and not toolchain_failure(run)))
            if outcome == "refused" and "error[R0602]" in refusal_codes(run):
                r0602.append((side, name, command))
    return judged, facts, r0602


def exit_status(judged, covered, stale_rows, answered, r0602=()):
    """The task's exit status from judged rows: 1 when an uncovered regression, a stale
    allowlist row, an unanswered side or an R0602 toolchain failure decides it, else 0. The one
    decision path: write_summary prints the same rows and returns this."""
    uncovered_regressions = sum(1 for name, command, verdict, _ in judged
                                if verdict.startswith("regression") and (name, command, verdict) not in covered)
    failed = uncovered_regressions > 0 or bool(stale_rows) or not answered["base"] or not answered["head"] or bool(r0602)
    return 1 if failed else 0


def write_summary(judged, allowlist, base_label, head_label, out, started, answered, r0602=()):
    differences = {}
    for name, command, verdict, detail in judged:
        if verdict.startswith(DIFFERENCE_VERDICTS):
            differences.setdefault(name, []).append((command, verdict, detail))
    diff_keys = {(name, command, verdict) for name, entries in differences.items() for command, verdict, _ in entries}
    allowed_rows = [row for row in allowlist if (row[0], row[1], row[2]) in diff_keys]
    stale_rows = [row for row in allowlist if (row[0], row[1], row[2]) not in diff_keys]
    covered = {(row[0], row[1], row[2]): row for row in allowed_rows}

    counts = {}
    for _, _, verdict, _ in judged:
        counts[verdict] = counts.get(verdict, 0) + 1
    summary = [f"compare:programs: base {base_label} vs head {head_label}",
               f"{len({name for name, _, _, _ in judged})} programs, {len(judged)} invocations per side",
               ""]
    rc = exit_status(judged, covered, stale_rows, answered, r0602)
    for side in ("base", "head"):
        if not answered[side]:
            summary.append(f"the {side} side answered no program; nothing was measured on it")
            summary.append("")
    if r0602:
        summary.append(f"R0602 toolchain failures: {len(r0602)}")
        for side, name, command in r0602:
            summary.append(f"  {side} {name} {command}: error[R0602]")
        summary.append("")
    for title, prefix in (("regressions", "regression"),
                          ("newly accepted", "newly-accepted"),
                          ("crashes at the head", "crashed"),
                          ("timeouts and no answers", "no-answer"),
                          ("changed refusals", "changed-refused")):
        section = [(name, command, v, detail) for name, command, v, detail in judged if v.startswith(prefix)]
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
    text = "\n".join(summary) + "\n"
    print(text, end="")
    print(f"compare:programs: report goes to {out} in {time.monotonic() - started:.1f} s")
    sys.stdout.flush()
    (out / "summary.txt").write_text(text)
    _check_signalled()
    return rc


if __name__ == "__main__":
    sys.exit(main())