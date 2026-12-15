"""Run every compiler test in its own process, report every moved pin and apply the re-pin.

`repin.py report` builds the compiler-tests binaries once, runs each test alone with `RILL_REPIN_REPORT` set
(`crates/compiler-tests/tests/support/limit.rs` then records pins instead of asserting them) and writes
`target/repin/report.json`: every moved pin (test, key, site, family, old and new triple), every pin whose run
stopped at ResourceLimit (`cap_now_short`, and `old_caps_giving_resource_limit` for an old or parent cap that still gives it) with no new value, every
pin whose completion is not a variant name of the completion enums (`unknown_completion`, apart from the moved pins), every failure
that is not a pin (an outcome, blocker or digest assertion, a signal or a timeout, an old or parent cap that is
below the measured cost on some axis), every old or parent cap passed to an analysis that is at or above the measured cost on all three axes
without giving ResourceLimit (`old_caps_above_cost`: information, not a failure, printed with its test and key), and a cluster table of the moved pins by their (new - old) triple. A test that failed after recording a pin is marked
`more_pins_may_follow`. `count` runs the same pass, writes the same report and prints the counts. `apply` rewrites
the numeric literals of the moved pins that `--cluster dw,de,dd` or `--residual <bin>::<test>#<ordinal>` name, from
the report, and leaves the tree uncommitted for review; with neither it applies nothing and prints the cluster
table. It refuses a pin of a test that also failed on something else, a cap now short, a pin of unknown completion,
a literal named as an old cap, a `legacy-caps.tsv` row, a literal it cannot find uniquely and a source that changed since the report.
"""
import argparse
import collections
import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import signal
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = "compiler-tests"
CHILD_TIMEOUT = 900
SIGNAL_RETRIES = 2
PROGRESS_EVERY = 50
FAMILIES = ("typed", "graph", "body", "root", "limit", "legacy-caps", "unknown")
RESOURCE_LIMIT = "ResourceLimit"
KNOWN_COMPLETIONS = ("Checked", "SourceRejected", "Incomplete", RESOURCE_LIMIT)
EQUALITY_KINDS = ("stats", "triple")
OLD_CAP_MOVED = "old-cap-moved"
OLD_CAP_REFUSAL = "the literal is named as an old cap"
NUMBER = r"\d[\d_]*"
OLD_CAP = re.compile(r"(?i)(?<![a-z0-9])(?:old|parent|pre_equality_graph)(?![a-z0-9])")
STRING = re.compile(r'"(?:[^"\\]|\\.)*"')
DECLARATION = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const|static|fn|let|mod|impl|type|struct)\b")
FUNCTION = re.compile(r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s")
PANIC = re.compile(r"panicked at ([^\s:]+):(\d+):\d+:\n(.*?)(?=\nnote: |\n\n|\Z)", re.S)
LEFT_RIGHT = re.compile(r"\n\s*left: (.*)\n\s*right: (.*)")
PAIR = re.compile(rf"(?<![\w.])({NUMBER})(\s*,\s*)({NUMBER})(?![\w.,])")
FOLLOWS_PIN = re.compile(r"ResourceLimit|Statistics \{|max_work|max_entries")
LITERAL_FORMS = (
    ("tuple", re.compile(rf"(?<![\w.])({NUMBER})(\s*,\s*)({NUMBER})(\s*,\s*)({NUMBER})(?![\w.])"), (0, 2, 4)),
    ("fields", re.compile(rf"(\bwork:\s*)({NUMBER})(,\s*entries:\s*)({NUMBER})(,\s*max_depth:\s*)({NUMBER})(?![\w.])"), (1, 3, 5)),
    ("limits", re.compile(rf"(\bmax_work:\s*)({NUMBER})(,\s*max_entries:\s*)({NUMBER})(,\s*max_depth:\s*)({NUMBER})(?![\w.])"), (1, 3, 5)),
)


class Failure(Exception):
    pass


def triple(text):
    return tuple(int(part) for part in text.split(","))


def number(text):
    return int(text.replace("_", ""))


def format_number(value, like):
    return f"{value:_}" if "_" in like else str(value)


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def sanitize(name):
    return re.sub(r"[^A-Za-z0-9_.-]", "_", name)


def test_executables(messages):
    """The (target name, executable, package directory) of each test binary in `cargo --message-format=json` output."""
    found = []
    for line in messages.splitlines():
        try:
            message = json.loads(line)
        except ValueError:
            continue
        if message.get("reason") != "compiler-artifact" or not message.get("executable"):
            continue
        if not message.get("profile", {}).get("test") or "test" not in message["target"]["kind"]:
            continue
        found.append((message["target"]["name"], message["executable"], str(Path(message["manifest_path"]).parent)))
    return sorted(found)


def build(root, env, package=PACKAGE):
    command = ["cargo", "test", "--locked", "--no-default-features", "-p", package, "--no-run", "--message-format=json"]
    result = subprocess.run(command, cwd=root, env=env, stdout=subprocess.PIPE, text=True)
    if result.returncode != 0:
        raise Failure(f"building the {package} test binaries failed ({shlex.join(command)} exited {result.returncode})")
    return test_executables(result.stdout)


def listed(executable, cwd, env, *flags):
    result = subprocess.run([executable, "--list", "--format", "terse", *flags], cwd=cwd, env=env, stdout=subprocess.PIPE, text=True)
    if result.returncode != 0:
        raise Failure(f"{executable} --list exited {result.returncode}")
    return {line[: -len(": test")] for line in result.stdout.splitlines() if line.endswith(": test")}


def tests_of(executable, cwd, env):
    """The tests `executable` runs: every listed test but the ignored ones."""
    return sorted(listed(executable, cwd, env) - listed(executable, cwd, env, "--ignored"))


def known_completion(outcome):
    return isinstance(outcome, str) and outcome in KNOWN_COMPLETIONS


def parse_records(text):
    """The records of a test's report; a line without the outcome column (seven fields) has outcome None."""
    records = []
    for line in text.splitlines():
        fields = line.split("\t")
        if len(fields) == 7:
            fields.append(None)
        if len(fields) != 8:
            continue
        _thread, ordinal, site, kind, context, pinned, measured, outcome = fields
        records.append({
            "ordinal": int(ordinal), "site": site, "kind": kind, "context": context,
            "pinned": None if pinned == "-" else triple(pinned), "measured": triple(measured), "outcome": outcome,
        })
    return records


def describe_exit(code):
    if code is not None and code < 0:
        try:
            return signal.Signals(-code).name
        except ValueError:
            return f"signal {-code}"
    return None


def parse_panic(text):
    """The location, message and `left`/`right` of the last panic in a test's output."""
    panics = list(PANIC.finditer(text))
    if not panics:
        return None, "", None, None
    last = panics[-1]
    message = last.group(3).strip()
    sides = LEFT_RIGHT.search("\n" + last.group(3))
    return f"{last.group(1)}:{last.group(2)}", message, *(sides.groups() if sides else (None, None))


def run_once(executable, name, cwd, env, report_file, timeout):
    report_file.parent.mkdir(parents=True, exist_ok=True)
    report_file.unlink(missing_ok=True)
    started = time.monotonic()
    child_env = {**env, "RILL_REPIN_REPORT": str(report_file)}
    process = subprocess.Popen(
        [executable, "--exact", name, "--test-threads=1"], cwd=cwd, env=child_env,
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True)
    timed_out = False
    try:
        output, _ = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        timed_out = True
        os.killpg(process.pid, signal.SIGKILL)
        output, _ = process.communicate()
    elapsed = time.monotonic() - started
    records = parse_records(report_file.read_text()) if report_file.exists() else []
    site, message, left, right = parse_panic(output)
    if timed_out:
        status = "timeout"
    elif describe_exit(process.returncode):
        status = "signal"
    elif process.returncode != 0:
        status = "failed"
    else:
        status = "ok"
    return {
        "test": name, "status": status, "exit_code": process.returncode, "signal": describe_exit(process.returncode),
        "elapsed_s": round(elapsed, 2), "site": site, "message": message, "left": left, "right": right,
        "tail": "" if status == "ok" else output[-1500:], "records": records,
    }


def run_test(executable, name, cwd, env, report_file, timeout):
    """Run one test alone; a test killed by a signal is run again, up to twice, since the host kills a launch under load."""
    attempts = []
    for _ in range(1 + SIGNAL_RETRIES):
        result = run_once(executable, name, cwd, env, report_file, timeout)
        attempts.append(result["signal"] or result["status"])
        if result["status"] != "signal":
            break
    return {**result, "attempts": attempts}


def run_all(binaries, out_dir, env, jobs, timeout, name_filter=None, progress=None):
    """Run each test of each binary alone, `jobs` at a time. `binaries` holds (name, executable, directory)."""
    work = []
    for binary, executable, directory in binaries:
        names = [name for name in tests_of(executable, directory, env) if not name_filter or name_filter in name]
        scratch = out_dir / "tmp" / sanitize(binary)
        scratch.mkdir(parents=True, exist_ok=True)
        work += [(binary, executable, directory, name, {**env, "TMPDIR": str(scratch)}) for name in names]
    results = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
        futures = {}
        for binary, executable, directory, name, child_env in work:
            report_file = out_dir / "runs" / sanitize(binary) / (sanitize(name) + ".tsv")
            future = pool.submit(run_test, executable, name, directory, child_env, report_file, timeout)
            futures[future] = binary
        for future in concurrent.futures.as_completed(futures):
            results.append({"bin": futures[future], **future.result()})
            if progress and len(results) % PROGRESS_EVERY == 0:
                progress(len(results), len(futures))
    return sorted(results, key=lambda result: (result["bin"], result["test"]))


def call_text(lines, site_line):
    """The lines of the call that starts at (1-based) `site_line`, through its closing parenthesis."""
    depth, seen = 0, False
    for index in range(site_line - 1, min(len(lines), site_line + 40)):
        for character in lines[index]:
            if character in "([{":
                depth += 1
                seen = True
            elif character in ")]}":
                depth -= 1
        if seen and depth <= 0:
            return site_line, index + 1
    return site_line, min(len(lines), site_line + 12)


def family_of(record, source):
    """typed, graph, body, root, limit or legacy-caps; `unknown` when the source at the site does not say."""
    kind = record["kind"]
    if kind.endswith("-limit"):
        return "limit"
    if kind == "legacy-caps" or Path(site_file(record["site"])).name == "legacy_caps.rs":
        return "legacy-caps"
    for family, words in (("typed", ("typed",)), ("graph", ("graph", "ownership")), ("root", ("root",)), ("body", ("body", "lower_body"))):
        if any(word in kind for word in words):
            return family
    lines = source.splitlines()
    line = record["site"].rpartition(":")[2]
    first, last = call_text(lines, int(line))
    window = "\n".join(lines[first - 1:last])
    before = "\n".join(lines[max(0, first - 13):first - 1])
    for name in set(re.findall(r"[A-Za-z_][A-Za-z0-9_]*", window)):
        for binding in re.finditer(rf"\blet\s+(?:mut\s+)?{name}\s*=\s*([^;]*?)\.statistics\(\)", before):
            window += "\n" + binding.group(1)
    for family, words in (
        ("typed", ("analyze_typed", "typed", "receipt.statistics")),
        ("graph", ("analyze_ownership", "graph", "whole", "ownership")),
        ("root", ("lower_root", "root")),
        ("body", ("lower_body", "body")),
    ):
        if any(word in window for word in words):
            return family
    before = "\n".join(lines[max(0, first - 41):first - 1])
    latest = {}
    for family, word in (("typed", "analyze_typed("), ("graph", "analyze_ownership("), ("root", "lower_root("), ("body", "lower_body(")):
        index = before.rfind(word)
        if index >= 0:
            latest[family] = index
    return max(latest, key=latest.get) if latest else "unknown"


def site_file(site):
    return site.rpartition(":")[0]


def delta_of(pin):
    return tuple(new - old for new, old in zip(pin["new"], pin["old"]))


def pin_key(bin_name, test, ordinal):
    return f"{bin_name}::{test}#{ordinal}"


def classify(results, root):
    """Split run results into moved pins, failures that are not pins and counts. Reads sources only for the family.

    A moved pin whose run stopped at ResourceLimit has no usable new value: it is `cap now short`, or, when its
    nearest literal is an old or parent cap, an `old cap that still gives ResourceLimit`. A pin whose completion is not a variant name
    of the completion enums is `unknown completion`. An old or parent cap that is below the measured cost on some axis is a failure.
    None of these is a moved pin."""
    sources = {}
    tests_tree = {}

    def source(site):
        path = site_file(site)
        if path not in sources:
            sources[path] = (root / path).read_text() if (root / path).is_file() else ""
        return sources[path]

    def old_cap_reason(entry, measured):
        directory = site_file(entry["site"]).split("/tests/")[0] + "/tests"
        if directory not in tests_tree:
            tests_tree[directory] = {str(path.relative_to(root)): path.read_text() for path in (root / directory).glob("**/*.rs")}
        texts = tests_tree[directory]
        if site_file(entry["site"]) not in texts:
            return None
        _found, reason = nearest_in_file(texts, {**entry, "new": list(measured)})
        return reason if reason and reason.startswith(OLD_CAP_REFUSAL) else None

    def entry_of(result, record):
        return {
            "bin": result["bin"], "test": result["test"], "ordinal": record["ordinal"],
            "key": pin_key(result["bin"], result["test"], record["ordinal"]), "site": record["site"],
            "family": family_of(record, source(record["site"])), "kind": record["kind"], "context": record["context"],
            "old": list(record["pinned"]), "outcome": record["outcome"],
        }

    moved, cap_now_short, old_caps_giving_resource_limit, unknown_completion, failures, pins, unchanged = [], [], [], [], [], 0, set()
    old_caps_above_cost = []
    for result in results:
        pinned = [record for record in result["records"] if record["pinned"] is not None]
        pins += len(pinned)
        changes = [record for record in pinned if record["pinned"] != record["measured"]]
        unchanged |= {record["pinned"] for record in pinned if record["pinned"] == record["measured"]}
        for record in pinned:
            capped = record["kind"] not in EQUALITY_KINDS
            holding = known_completion(record["outcome"]) and record["outcome"] != RESOURCE_LIMIT
            if record["pinned"] == record["measured"]:
                if not known_completion(record["outcome"]):
                    unknown_completion.append({**entry_of(result, record), "measured": list(record["measured"])})
                elif capped and holding and old_cap_reason({"site": record["site"], "old": list(record["pinned"])}, record["measured"]):
                    old_caps_above_cost.append({**entry_of(result, record), "measured": list(record["measured"])})
                continue
            entry = entry_of(result, record)
            if not known_completion(record["outcome"]):
                unknown_completion.append({**entry, "measured": list(record["measured"])})
                continue
            old_cap = old_cap_reason(entry, record["measured"])
            if record["outcome"] == RESOURCE_LIMIT:
                (old_caps_giving_resource_limit if old_cap else cap_now_short).append(entry)
            elif capped and old_cap and all(cap >= cost for cap, cost in zip(record["pinned"], record["measured"])):
                old_caps_above_cost.append({**entry, "measured": list(record["measured"])})
            elif old_cap:
                failures.append({
                    **entry, "new": list(record["measured"]), "status": OLD_CAP_MOVED, "signal": None, "exit_code": None,
                    "elapsed_s": result["elapsed_s"], "message": old_cap_moved_message(record, old_cap), "left": None, "right": None,
                    "moved_pins": 0, "tail": "", "attempts": [], "follows_pin": True, "more_pins_may_follow": False})
            else:
                moved.append({**entry, "new": list(record["measured"])})
        if result["status"] != "ok":
            failures.append({
                "bin": result["bin"], "test": result["test"], "status": result["status"], "signal": result["signal"],
                "exit_code": result["exit_code"], "elapsed_s": result["elapsed_s"], "site": result["site"],
                "message": result["message"], "left": result["left"], "right": result["right"],
                "moved_pins": len(changes), "tail": result["tail"], "attempts": result["attempts"],
                "follows_pin": bool(changes) and result["status"] == "failed" and bool(FOLLOWS_PIN.search(result["message"])),
                "more_pins_may_follow": bool(pinned),
            })
    steady = sorted(unchanged & {tuple(pin["old"]) for pin in moved})
    return moved, failures, pins, steady, cap_now_short, old_caps_giving_resource_limit, unknown_completion, old_caps_above_cost


def old_cap_moved_message(record, old_cap):
    measured, outcome = tuple(record["measured"]), record["outcome"]
    if any(cap < cost for cap, cost in zip(record["pinned"], record["measured"])):
        return f"the old cap is below the measured cost on some axis, so it gives {RESOURCE_LIMIT}: the run measures {measured} and ends at {outcome}: {old_cap}"
    return f"the old pin {tuple(record['pinned'])} differs from the measured cost {measured} at {outcome}: {old_cap}"


def clusters_of(moved):
    """One row per distinct (new - old) triple of the moved pins: {"rows": n, "delta": [work, entries, depth]}, most rows first."""
    deltas = collections.Counter(delta_of(pin) for pin in moved)
    ordered = sorted(deltas.items(), key=lambda item: (-item[1], tuple(-part for part in item[0])))
    return [{"rows": rows, "delta": list(delta)} for delta, rows in ordered]


def format_clusters(clusters):
    return "\n".join(
        f"{cluster['rows']} rows moved by exactly ({', '.join(f'{part:+}' for part in cluster['delta'])})" for cluster in clusters)


def statistics_of(moved):
    by_family = collections.OrderedDict((family, []) for family in FAMILIES)
    for pin in moved:
        by_family[pin["family"]].append(pin)
    rows = collections.OrderedDict()
    for family, pins in by_family.items():
        if not pins:
            continue
        deltas = [pin["new"][0] - pin["old"][0] for pin in pins]
        rows[family] = {
            "moved": len(pins), "rising": sum(delta > 0 for delta in deltas), "falling": sum(delta < 0 for delta in deltas),
            "min_work_change": min(deltas), "max_work_change": max(deltas),
            "entries_changes": sum(pin["new"][1] != pin["old"][1] for pin in pins),
            "depth_changes": sum(pin["new"][2] != pin["old"][2] for pin in pins),
        }
    return rows


def format_counts(moved, failures, tests, pins, report=None):
    lines = [f"{tests} tests run, {pins} pins checked, {len(moved)} moved, {len(failures)} failures that are not pins"]
    for family, row in statistics_of(moved).items():
        lines.append(
            f"  {family}: moved {row['moved']}, rising {row['rising']}, falling {row['falling']}, "
            f"work change {row['min_work_change']:+} to {row['max_work_change']:+}, "
            f"entries changes {row['entries_changes']}, depth changes {row['depth_changes']}")
    if report:
        for label, key in (("cap now short", "cap_now_short"), ("old caps that still give ResourceLimit", "old_caps_giving_resource_limit"),
                           ("unknown completion", "unknown_completion"),
                           ("old caps above the new cost that still hold", "old_caps_above_cost")):
            if report.get(key):
                lines.append(f"{label}: {len(report[key])}")
        stopped = sum(failure["more_pins_may_follow"] for failure in failures)
        if stopped:
            lines.append(f"{stopped} tests stopped early: more pins may follow")
        if report["clusters"]:
            lines.append(format_clusters(report["clusters"]))
    return "\n".join(lines)


def head(root):
    result = subprocess.run(["git", "rev-parse", "HEAD"], cwd=root, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    return result.stdout.strip() if result.returncode == 0 else ""


def test_sources(root, moved):
    """Every Rust file under the `tests` directories that hold the moved pins, as paths below `root`."""
    directories = {site_file(pin["site"]).split("/tests/")[0] + "/tests" for pin in moved}
    return sorted(str(path.relative_to(root)) for directory in directories for path in (root / directory).glob("**/*.rs"))


def make_report(root, results, started, jobs):
    moved, failures, pins, steady, cap_now_short, old_caps_giving_resource_limit, unknown_completion, old_caps_above_cost = classify(results, root)
    stopped = {(failure["bin"], failure["test"]) for failure in failures if failure["more_pins_may_follow"]}
    return {
        "version": 1, "head": head(root), "jobs": jobs, "elapsed_s": round(time.monotonic() - started, 1),
        "tests": len(results), "pins": pins,
        "counts": statistics_of(moved), "clusters": clusters_of(moved), "moved": moved,
        "cap_now_short": cap_now_short, "old_caps_giving_resource_limit": old_caps_giving_resource_limit, "unknown_completion": unknown_completion,
        "old_caps_above_cost": old_caps_above_cost, "failures": failures, "steady": steady,
        "sources": {path: sha256(root / path) for path in test_sources(root, moved + cap_now_short + old_caps_giving_resource_limit + unknown_completion + old_caps_above_cost)},
        "runs": [{
            **{k: result[k] for k in ("bin", "test", "status", "exit_code", "signal", "elapsed_s", "attempts")},
            "more_pins_may_follow": (result["bin"], result["test"]) in stopped,
            "pins": [{k: record[k] for k in ("ordinal", "site", "kind", "outcome")} | {
                "old": list(record["pinned"]), "measured": list(record["measured"])}
                for record in result["records"] if record["pinned"] is not None],
        } for result in results],
    }


def occurrences(text, old, pairs=False):
    """Spans of the literal forms of `old` in `text`: (start, end, offsets of the numbers to rewrite).

    With `pairs`, a bare `(work, entries)` pair also counts, for tables that pin no depth."""
    found = []
    for _form, pattern, slots in LITERAL_FORMS:
        for match in pattern.finditer(text):
            if tuple(number(match.group(slot + 1)) for slot in slots) == tuple(old):
                found.append((match.start(), match.end(), [(match.start(slot + 1), match.end(slot + 1)) for slot in slots]))
    if pairs and not found:
        for match in PAIR.finditer(text):
            if (number(match.group(1)), number(match.group(3))) == tuple(old[:2]):
                found.append((match.start(), match.end(), [(match.start(1), match.end(1)), (match.start(3), match.end(3))]))
    return found


def line_of(text, offset):
    return text.count("\n", 0, offset) + 1


def old_cap_name(text, offset):
    """The old-cap identifier that names the literal at `offset`, found on its line or the lines that enclose it."""
    lines = text.splitlines()
    index = line_of(text, offset) - 1
    line_start = text.rfind("\n", 0, offset) + 1
    names = [text[line_start:offset]]
    indent = len(lines[index]) - len(lines[index].lstrip())
    for above in range(index - 1, -1, -1):
        line = lines[above]
        if not line.strip():
            continue
        width = len(line) - len(line.lstrip())
        if width < indent:
            if FUNCTION.match(line):
                break
            names.append(line)
            indent = width
            if DECLARATION.match(line) or indent == 0:
                break
    for name in names:
        for word in re.findall(r"[A-Za-z_][A-Za-z0-9_]*", STRING.sub('""', name)):
            if OLD_CAP.search(word):
                return word
    return None


def enclosing_function(lines, line):
    """The (first, last) 1-based lines of the function that holds `line`, or None."""
    for index in range(line - 1, -1, -1):
        match = FUNCTION.match(lines[index])
        if match:
            for end in range(index + 1, len(lines)):
                if lines[end] == f"{match.group(1)}}}":
                    return (index + 1, end + 1) if end + 1 >= line else None
            return None
    return None


def nearest_in_file(texts, pin, steady=()):
    """The literal of `pin` in the file of its site: (candidates as (path, span), None), (None, the reason it cannot
    be used), or (None, None) when the file holds no literal of the pin that is not named as an old cap.

    The literal nearest the site wins: in the assertion call, then in its function, then the only one in its file.
    A literal named as an old cap is never a candidate; one that is the nearest match refuses the pin."""
    path = site_file(pin["site"])
    line = int(pin["site"].rpartition(":")[2])
    text = texts[path]
    lines = text.splitlines()
    spans = [(path, span) for span in occurrences(text, pin["old"])]
    first, last = call_text(lines, line)
    function = enclosing_function(lines, line)
    tiers = [("call", [item for item in spans if first <= line_of(text, item[1][0]) <= last], False)]
    if function:
        tiers.append(("function", [item for item in spans if function[0] <= line_of(text, item[1][0]) <= function[1]], False))
    tiers.append(("file", spans, True))
    for tier, found, single in tiers:
        named = [(item, old_cap_name(texts[item[0]], item[1][0])) for item in found]
        usable = [item for item, name in named if not name]
        olds = [name for _item, name in named if name]
        if usable and not (single and len(usable) > 1 and tuple(pin["old"]) in steady):
            return usable, None
        if usable:
            return None, f"{len(usable)} literals {pin['old']} in {path}; none is next to the assertion, and a pin that holds the same triple stays"
        if olds:
            return None, f"{OLD_CAP_REFUSAL} ({olds[0]}); old caps stay"
    return None, None


def locate(texts, pin, steady=()):
    """Where the literal of `pin` is: (candidates as (path, span), None) or (None, the reason it cannot be found).

    The literal nearest the site in its file wins (`nearest_in_file`); failing that, the only one in the tests tree
    (tables are read by a helper far from the site). A literal named as an old cap is never a candidate."""
    found, reason = nearest_in_file(texts, pin, steady)
    if found or reason:
        return found, reason
    pairs = pin["old"][2] == pin["new"][2] and pin["old"][0] >= 1000
    for with_pairs in (False, True):
        if with_pairs and not pairs:
            break
        found = []
        for other, other_text in texts.items():
            found += [(other, span) for span in occurrences(other_text, pin["old"], with_pairs)
                      if not old_cap_name(other_text, span[0])]
        if found and (len(found) == 1 or tuple(pin["old"]) not in steady):
            return found, None
        if found:
            return None, f"{len(found)} literals {pin['old']} in the tests tree and a pin that holds the same triple stays"
    return None, f"no unique literal for {pin['old']} at {pin['site']}, in its function, its file or the tests tree"


def apply_report(root, report, clusters, residual):
    """Rewrite the pins of `report` in the sources. Returns (changed, refused); nothing is committed.

    A moved pin is a candidate only when its (new - old) triple is one of `clusters` or its key is in `residual`."""
    changed, refused = [], []
    named = {tuple(cluster) for cluster in clusters}
    residual = set(residual)
    unsettled = {(failure["bin"], failure["test"]) for failure in report["failures"] if not failure.get("follows_pin")}

    def refuse(pin, reason):
        refused.append({"test": pin["test"], "site": pin["site"], "old": pin["old"], "new": pin.get("new"), "reason": reason})

    for pin in report.get("cap_now_short", []):
        refuse(pin, "cap now short: the run stopped at ResourceLimit, so no new value was measured; raise the cap by hand")
    for pin in report.get("old_caps_giving_resource_limit", []):
        refuse(pin, "old cap that still gives ResourceLimit: it is not a pin, and old caps stay")
    for pin in report.get("old_caps_above_cost", []):
        refuse(pin, "old cap above the new cost that still holds: it is not a pin, and old caps stay")
    for pin in report.get("unknown_completion", []):
        refuse(pin, f"{pin['key']} is a pin of unknown completion: the run does not say how it stopped, so it is not a measurement; record its completion first")
    for failure in report["failures"]:
        if failure["status"] == OLD_CAP_MOVED:
            refuse(failure, f"{failure['key']} is an old cap that moved: old caps stay, and it is a failure to look at by hand")

    texts = {}
    stale = set()
    for path, digest in report["sources"].items():
        if (root / path).is_file():
            texts[path] = (root / path).read_text()
            if sha256(root / path) != digest:
                stale.add(path)
    edits = collections.defaultdict(set)
    owners = collections.defaultdict(list)
    for pin in report["moved"]:
        path = site_file(pin["site"])
        delta = delta_of(pin)
        if pin.get("outcome") == RESOURCE_LIMIT:
            refuse(pin, f"{pin['key']} has completion {RESOURCE_LIMIT}: the run stopped at its cap, so no new value was measured; raise the cap by hand")
        elif not known_completion(pin.get("outcome")):
            refuse(pin, f"{pin['key']} has unknown completion: the run does not say how it stopped, so it is not a measurement")
        elif delta not in named and pin["key"] not in residual:
            refuse(pin, f"{pin['key']} is in no named cluster and not residual (it moved by exactly {delta})")
        elif pin["family"] == "legacy-caps":
            refuse(pin, "a legacy-caps.tsv row is edited by hand in the manifest; apply does not rewrite it")
        elif pin["old"][0] == 0:
            refuse(pin, "a pin of zero work is a fixture that feeds the check a wrong pin on purpose, not a measurement")
        elif (pin["bin"], pin["test"]) in unsettled:
            refuse(pin, "the test also failed on something that is not a pin (outcome, blocker, digest, signal or timeout); fix that first")
        elif path not in texts:
            refuse(pin, f"{path} is not in the report's sources")
        elif path in stale:
            refuse(pin, f"{path} changed since the report; run the report again")
        else:
            found, reason = locate(texts, pin, {tuple(item) for item in report.get("steady", [])})
            if reason:
                refuse(pin, reason)
            elif any(item[0] in stale for item in found):
                refuse(pin, f"{found[0][0]} changed since the report; run the report again")
            else:
                for item in found:
                    key = (item[0], item[1][0], item[1][1])
                    edits[key].add(tuple(pin["new"]))
                    owners[key].append((pin, item[1]))
    rewrites = collections.defaultdict(list)
    for key, values in edits.items():
        if len(values) > 1:
            for pin, _span in owners[key]:
                refuse(pin, f"the literal at {key[0]}:{line_of(texts[key[0]], key[1])} measures {sorted(values)} in different tests")
            continue
        pin, span = owners[key][0]
        rewrites[key[0]].append((span, pin))
    for path, items in sorted(rewrites.items()):
        text = texts[path]
        for span, pin in sorted(items, key=lambda item: item[0][0], reverse=True):
            start, end, slots = span
            literal = text[start:end]
            for (low, high), value in reversed(list(zip(slots, pin["new"]))):
                literal = literal[: low - start] + format_number(value, text[low:high]) + literal[high - start:]
            changed.append({"test": pin["test"], "site": f"{path}:{line_of(text, start)}", "old": pin["old"], "new": pin["new"]})
            text = text[:start] + literal + text[end:]
        (root / path).write_text(text)
    return sorted(changed, key=lambda item: item["site"]), refused


def format_apply(changed, refused):
    lines = [f"changed {len(changed)} literals, refused {len(refused)} pins"]
    lines += [f"  changed {item['site']}: {item['old']} -> {item['new']} ({item['test']})" for item in changed]
    lines += [f"  refused {item['site']}: {item['old']} -> {item['new'] or 'no new value'} ({item['test']}): {item['reason']}" for item in refused]
    return "\n".join(lines)


def format_failures(failures):
    lines = []
    for failure in failures:
        why = failure["status"] if failure["status"] != "signal" else f"signal {failure['signal']} (attempts: {', '.join(failure['attempts'])})"
        sides = f" (left {failure['left']}, right {failure['right']})" if failure["left"] is not None else ""
        lines.append(f"  {failure['bin']}::{failure['test']}: {why} after {failure['elapsed_s']}s at {failure['site']}: "
                     f"{failure['message'].splitlines()[0] if failure['message'] else ''}{sides}")
    return "\n".join(lines)


def format_old_caps_above_cost(entries):
    return "\n".join(
        f"  {pin['bin']}::{pin['test']}: cap {tuple(pin['old'])} above the measured {tuple(pin['measured'])} at {pin['outcome']}, "
        f"at {pin['site']} (key {pin['key']})" for pin in entries)


def environment():
    env = dict(os.environ)
    if env.get("CI"):
        raise Failure("CI is set: report mode records pins instead of asserting them, so a CI run must not use it")
    env.pop("RILL_REPIN_REPORT", None)
    return env


def run_pass(args, root):
    env = environment()
    out_dir = Path(args.out) if args.out else Path(env.get("CARGO_TARGET_DIR", root / "target")) / "repin"
    binaries = [binary for binary in build(root, env) if not args.bin or binary[0] in args.bin]
    if not binaries:
        raise Failure("no test binary matches --bin")
    if out_dir.exists():
        for stale in (out_dir / "runs").glob("**/*.tsv"):
            stale.unlink()
    started = time.monotonic()
    results = run_all(
        binaries, out_dir, env, args.jobs, args.timeout, args.filter,
        lambda done, total: print(f"repin: {done} of {total} tests run", file=sys.stderr, flush=True))
    return out_dir, make_report(root, results, started, args.jobs)


def main(argv=None, root=ROOT):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0], formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("mode", choices=["report", "apply", "count"])
    parser.add_argument("--bin", action="append", help="a compiler-tests test binary, for example m5 (default: all)")
    parser.add_argument("--filter", help="run the tests whose name contains this text")
    parser.add_argument("--jobs", type=int, default=2, help="tests run at once (default 2)")
    parser.add_argument("--timeout", type=int, default=CHILD_TIMEOUT, help="seconds a test may run before it is killed")
    parser.add_argument("--out", help="directory for the report (default target/repin)")
    parser.add_argument("--report", help="apply: the report to apply (default target/repin/report.json)")
    parser.add_argument("--cluster", action="append", default=[], metavar="DW,DE,DD",
                        help="apply: apply the moved pins that moved by exactly this (work, entries, depth); repeatable; write a negative triple as --cluster=-8,-4,0")
    parser.add_argument("--residual", action="append", default=[], metavar="BIN::TEST#ORDINAL",
                        help="apply: apply this moved pin, named as the report lists it; repeatable")
    args = parser.parse_args(argv)
    try:
        if args.mode == "apply":
            path = Path(args.report or (Path(os.environ.get("CARGO_TARGET_DIR", root / "target")) / "repin/report.json"))
            if not path.is_file():
                raise Failure(f"{path} does not exist; run `mise run repin:report` first")
            report = json.loads(path.read_text())
            clusters = []
            for text in args.cluster:
                try:
                    cluster = triple(text)
                except ValueError:
                    cluster = ()
                if len(cluster) != 3:
                    raise Failure(f"--cluster takes work,entries,depth as three integers, not {text!r}")
                clusters.append(cluster)
            if not clusters and not args.residual:
                print(format_clusters(clusters_of(report["moved"])))
                print("applied nothing: name a cluster (--cluster=<work>,<entries>,<depth>) or a pin (--residual <bin>::<test>#<ordinal>) to apply")
                return 0
            changed, refused = apply_report(root, report, clusters, args.residual)
            print(format_apply(changed, refused))
            print(format_clusters(clusters_of(report["moved"])))
            return 0
        out_dir, report = run_pass(args, root)
        out_dir.mkdir(parents=True, exist_ok=True)
        (out_dir / "report.json").write_text(json.dumps(report, indent=1) + "\n")
        print(format_counts(report["moved"], report["failures"], report["tests"], report["pins"], report))
        print(f"wall time {report['elapsed_s']}s at {args.jobs} jobs; report in {out_dir / 'report.json'}")
        if report["failures"]:
            if args.mode == "report":
                print("failures that are not pins (apply never touches the pins of these tests):")
            print(format_failures(report["failures"]))
        if report["old_caps_above_cost"]:
            print("old caps above the new cost that still hold (information, not failures; apply never touches them):")
            print(format_old_caps_above_cost(report["old_caps_above_cost"]))
        return 0
    except Failure as failure:
        print(f"repin: {failure}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
