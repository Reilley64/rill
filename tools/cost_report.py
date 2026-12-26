"""Compare two cost measurements and render the report `cost:report` prints.

`cost:measure` writes one table per revision (`target/cost/cost.tsv` and `unanswered.tsv` beside it). This
tool joins the base's table with the head's on the program names both sides measured, renders one row per
program and analysis whose outcome or figures moved with old and new, states the limit in force and each
axis's highest program on the first line, names the committed exception list on every run, and fails the
step - after writing the whole report - when a program outside the list is over 75% of the default budget
or has the outcome ResourceLimit on any head row, or when any
program, listed or not, has no answer at the head. A cost change alone does not fail; a load refused for the source does not
fail; a listed row back within the limit is reported so the list can shrink. The rule analyses `compilable` and
`testable` are measured and compared like the others; when the base measured no row of one of them, the report
says so in one line for that analysis with its number of new rows instead of one row per program, and a program
the base has no row of is listed as new.

    mise run cost:report -- [--base <rev>] [--out <file>] [--summary] [--comment-file <file>]
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

import cost

ROOT = Path(__file__).resolve().parents[1]
OVERLAY_FILES = (
    "tools/cost.py",
    "crates/compiler-tests/tests/m5/cost.rs",
    "crates/compiler-tests/tests/support/pipeline.rs",
)
COST_MODULE = '#[path = "m5/cost.rs"]\nmod cost;\n'
SUMMARY_LIMIT = 950_000
COMMENT_LIMIT = 65_000
BUDGET = {"work": 4_000_000, "entries": 200_000, "depth": 64}
LIMIT_SHARE = 75
RULE_ANALYSES = ("compilable", "testable")
WORK_LIMIT = BUDGET["work"] * LIMIT_SHARE // 100
ENTRIES_LIMIT = BUDGET["entries"] * LIMIT_SHARE // 100
DEPTH_LIMIT = BUDGET["depth"] * LIMIT_SHARE // 100
LIMITS = (("work", 4, WORK_LIMIT), ("entries", 5, ENTRIES_LIMIT), ("depth", 6, DEPTH_LIMIT))
MODES = ("run", "test")
FIGURE_COLUMNS = (4, 5, 6)


def index_rows(rows):
    """{(program, mode): {analysis: row}}, keeping first-seen order."""
    index = {}
    for entry in rows:
        index.setdefault((entry[0], entry[1]), {})[entry[2]] = entry
    return index


def programs_per_mode(rows):
    """{program: {mode: [rows]}} in first-seen order."""
    per_program = {}
    for entry in rows:
        per_program.setdefault(entry[0], {}).setdefault(entry[1], []).append(entry)
    return per_program


def new_analyses(base_rows, head_rows):
    """The rule analyses the base measured no row of and the head measured rows of."""
    base_analyses = {entry[2] for entry in base_rows}
    head_analyses = {entry[2] for entry in head_rows}
    return [
        analysis
        for analysis in RULE_ANALYSES
        if analysis not in base_analyses and analysis in head_analyses
    ]


def without_new_analyses(rows, new):
    """The rows whose analysis is not one the base measured no row of."""
    return [entry for entry in rows if entry[2] not in new]


def new_analysis_lines(head_rows, new):
    """One line per newly introduced analysis, with its number of new rows."""
    counts = {analysis: 0 for analysis in new}
    for entry in head_rows:
        if entry[2] in counts:
            counts[entry[2]] += 1
    return [
        f"New analysis {analysis}: {count} new rows; the base measured no row of this analysis."
        for analysis, count in counts.items()
    ]


def highest_outside_list(rows, exceptions):
    """Per axis the largest figure of a head row no exception names."""
    highest = {}
    for entry in rows:
        if (entry[0], entry[2]) in exceptions:
            continue
        for axis, position, _ in LIMITS:
            value = entry[position]
            if value == "-":
                continue
            if axis not in highest or int(value) > int(highest[axis][1]):
                highest[axis] = (entry[0], value)
    return highest


def outcome_kind(outcome):
    """The outcome without a load failure's code: ResourceLimit is an outcome, SourceRejected:R0400 is a refusal."""
    return outcome.split(":")[0]


def violations_of(base_rows, head_rows, head_unanswered, exceptions):
    """The head rows outside the exception list that fail the step, each naming its program."""
    exception_set = {(program, analysis) for program, analysis, _ in exceptions}
    violations = []
    for entry in head_rows:
        program, mode, analysis = entry[0], entry[1], entry[2]
        if (program, analysis) in exception_set:
            continue
        if outcome_kind(entry[3]) == "ResourceLimit":
            violations.append(f"{program} {mode} {analysis}: outcome ResourceLimit")
        for axis, position, limit in LIMITS:
            value = entry[position]
            if value != "-" and int(value) > limit:
                violations.append(f"{program} {mode} {analysis}: {axis} {value} exceeds {limit:,}")
    base_answered = {entry[0] for entry in base_rows}
    for name, reason in head_unanswered:
        state = "it had an answer at the base" if name in base_answered else "the base had no answer either"
        violations.append(f"{name}: no answer at the head ({reason}); {state}")
    return violations


def changed_programs(base_rows, head_rows):
    """The programs whose measured rows differ between the two tables."""
    base, head = programs_per_mode(base_rows), programs_per_mode(head_rows)
    return {
        name
        for name in set(base) | set(head)
        if any(
            sorted(map(tuple, base.get(name, {}).get(mode, [])))
            != sorted(map(tuple, head.get(name, {}).get(mode, [])))
            for mode in MODES
        )
    }


def diff_cells(old, new):
    """The rendered cells of one analysis on the two sides (either may be None), or None when nothing moved."""
    old_outcome = "new" if old is None else old[3]
    new_outcome = "-" if new is None else new[3]
    outcome_changed = old_outcome != new_outcome
    cells = [old_outcome] if not outcome_changed else [f"{old_outcome} \u2192 {new_outcome}"]
    for position in FIGURE_COLUMNS:
        old_value = "-" if old is None else old[position]
        new_value = "-" if new is None else new[position]
        if old_value == new_value:
            cells.append(old_value)
        elif old_value == "-" or new_value == "-":
            cells.append(f"{old_value} \u2192 {new_value}")
        else:
            delta = int(new_value) - int(old_value)
            cells.append(f"{old_value} \u2192 {new_value} ({delta:+d})")
    if not outcome_changed and all(old[p] == new[p] for p in FIGURE_COLUMNS):
        return None
    return cells, outcome_changed


def work_rise(old, new):
    """The relative rise in work used to order changed rows; a zero or absent base is the highest rise."""
    if old == new:
        return 0.0
    if old == "-" or new == "-":
        return float("inf")
    base, head = int(old), int(new)
    if base == 0:
        return float("inf") if head > 0 else 0.0
    return (head - base) / base


def shape_entry(program, mode, base_analyses, head_analyses):
    """One changed-outcome row for a mode whose shape changed between the sides: figures to a load refusal or back."""
    old_names, new_names = list(base_analyses), list(head_analyses)
    old_outcome = ",".join(base_analyses[a][3] for a in old_names) or "-"
    new_outcome = ",".join(head_analyses[a][3] for a in new_names) or "-"
    old_fig = next((base_analyses[a] for a in old_names if base_analyses[a][4] != "-"), None)
    new_fig = next((head_analyses[a] for a in new_names if head_analyses[a][4] != "-"), None)
    cells = [f"{old_outcome} \u2192 {new_outcome}"]
    for position in FIGURE_COLUMNS:
        old_value = old_fig[position] if old_fig else "-"
        new_value = new_fig[position] if new_fig else "-"
        if old_value == new_value:
            cells.append(old_value)
        elif old_value == "-" or new_value == "-":
            cells.append(f"{old_value} \u2192 {new_value}")
        else:
            delta = int(new_value) - int(old_value)
            cells.append(f"{old_value} \u2192 {new_value} ({delta:+d})")
    return {
        "program": program,
        "mode": mode,
        "analysis": ",".join(old_names) + " \u2192 " + ",".join(new_names),
        "cells": cells,
        "outcome_changed": True,
        "shape_changed": True,
        "rise": work_rise(old_fig[4] if old_fig else "-", new_fig[4] if new_fig else "-"),
    }


def changed_table(base_rows, head_rows):
    """One entry per changed program, mode and analysis; collapse_agreeing_modes orders them."""
    base_index, head_index = index_rows(base_rows), index_rows(head_rows)
    entries = []
    for program in sorted({entry[0] for entry in base_rows} | {entry[0] for entry in head_rows}):
        for mode in MODES:
            base_analyses = base_index.get((program, mode), {})
            head_analyses = head_index.get((program, mode), {})
            shape_changed = ("load" in base_analyses) != ("load" in head_analyses)
            if shape_changed:
                entries.append(shape_entry(program, mode, base_analyses, head_analyses))
                continue
            for analysis in list(base_analyses) + [a for a in head_analyses if a not in base_analyses]:
                old = base_analyses.get(analysis)
                new = head_analyses.get(analysis)
                diff = diff_cells(old, new)
                if diff is None:
                    continue
                cells, outcome_changed = diff
                entries.append(
                    {
                        "program": program,
                        "mode": mode,
                        "analysis": analysis,
                        "cells": cells,
                        "outcome_changed": outcome_changed,
                        "shape_changed": shape_changed,
                        "rise": work_rise("-" if old is None else old[4], "-" if new is None else new[4]),
                    }
                )
    return collapse_agreeing_modes(entries)


def collapse_agreeing_modes(entries):
    """One row says both when the run and test rows of a program and analysis moved identically;
    entries are ordered shape changes first, then outcome changes, then the relative work rise."""
    by_key = {}
    for entry in entries:
        by_key.setdefault((entry["program"], entry["analysis"]), {})[entry["mode"]] = entry
    collapsed = []
    for modes in by_key.values():
        if "run" in modes and "test" in modes and modes["run"]["cells"] == modes["test"]["cells"]:
            merged = dict(modes["run"])
            merged["mode"] = "both"
            collapsed.append(merged)
        else:
            collapsed.extend(modes.values())
    collapsed.sort(
        key=lambda e: (
            not e["shape_changed"],
            not e["outcome_changed"],
            -e["rise"],
            e["program"],
            e["mode"],
            e["analysis"],
        )
    )
    return collapsed


def closest_to_limit(rows, exceptions):
    """The line naming the unlisted head row nearest the limit, as a share of the default budget."""
    closest = None
    for entry in rows:
        if (entry[0], entry[2]) in exceptions:
            continue
        for axis, position, _ in LIMITS:
            value = entry[position]
            if value == "-":
                continue
            share = int(value) / BUDGET[axis]
            if closest is None or share > closest[0]:
                closest = (share, entry[0], axis)
    if closest is None:
        return []
    share, program, axis = closest
    return [f"Closest to the limit: {program}, {share * 100:.1f}% of the {axis} budget (fails above {LIMIT_SHARE}%)."]


def render_table(entries):
    lines = ["| Program | Mode | Analysis | Outcome | Work | Entries | Depth |", "| --- | --- | --- | --- | --- | --- | --- |"]
    for entry in entries:
        lines.append("| " + " | ".join([entry["program"], entry["mode"], entry["analysis"]] + entry["cells"]) + " |")
    return lines


def listed_lines(head_rows, exceptions):
    """Name every exception on the report: its head figures, back within the limit, or not measured."""
    measured = {}
    for entry in head_rows:
        measured.setdefault((entry[0], entry[2]), []).append(entry)
    lines = []
    for program, analysis, reason in exceptions:
        rows = measured.get((program, analysis), [])
        if not rows:
            lines.append(f"Listed but not measured: {program} {analysis} ({reason})")
            continue
        distinct = []
        for entry in rows:
            figures = (entry[3], *entry[4:])
            if figures not in distinct:
                distinct.append(figures)
        within = all(
            outcome_kind(d[0]) != "ResourceLimit"
            and all(value == "-" or int(value) <= limit for value, (_, _, limit) in zip(d[1:], LIMITS))
            for d in distinct
        )
        if within:
            lines.append(f"Listed: {program} {analysis}: back within the limit ({reason})")
        else:
            for outcome, work, entries, depth in distinct:
                lines.append(
                    f"Listed: {program} {analysis}: {outcome}, {work} work, {entries} entries, depth {depth} ({reason})"
                )
    return lines


def truncate(text, limit):
    """Keep every line of a report but table rows when they do not fit under limit UTF-8 bytes,
    and say how many table rows were left out; the complete report is an artifact of the run."""
    if len(text.encode()) <= limit:
        return text, 0
    reserve = 120
    lines = text.splitlines()

    def is_row(line):
        return line.startswith("| ") and not line.startswith(("| Program", "| ---"))

    fixed_size = sum(len(line.encode()) + 1 for line in lines if not is_row(line))
    budget = limit - reserve - fixed_size
    keep, used, omitted = set(), 0, 0
    for position, line in enumerate(lines):
        if not is_row(line):
            continue
        cost = len(line.encode()) + 1
        if used + cost > budget:
            omitted = sum(1 for line in lines[position:] if is_row(line))
            break
        keep.add(position)
        used += cost
    out = [line for position, line in enumerate(lines) if not is_row(line) or position in keep]
    if omitted:
        out.append(f"\u2026 {omitted} rows omitted; the full report is an artifact of the run.")
    result = "\n".join(out) + "\n"
    if len(result.encode()) > limit:
        cut, size = [], 0
        for line in out:
            cost = len(line.encode()) + 1
            if size + cost > limit - reserve:
                break
            cut.append(line)
            size += cost
        result = "\n".join(cut) + "\n"
    return result, omitted


def compare(base_rows, head_rows, head_unanswered,
            exceptions=(), removed=(), base_rev="", head_rev=""):
    """Render the report for two measurements; returns (text, violations)."""
    exception_set = {(program, analysis) for program, analysis, _ in exceptions}
    programs = sorted({entry[0] for entry in head_rows} | {name for name, _ in head_unanswered})
    new = new_analyses(base_rows, head_rows)
    measured_head = without_new_analyses(head_rows, new)
    changed = changed_programs(base_rows, measured_head)
    highest = highest_outside_list(head_rows, exception_set)
    limit = (
        f"Compiler cost: limit {LIMIT_SHARE}% of the default budget ({WORK_LIMIT:,} work, {ENTRIES_LIMIT:,} entries,"
        f" depth {DEPTH_LIMIT}); highest outside the list: "
        + ", ".join(f"{axis} {name} ({value})" for axis, (name, value) in highest.items())
    )
    lines = [limit, ""]
    if changed:
        lines.append(
            f"Compiler cost: {len(changed)} of {len(programs)} programs changed (base {base_rev}, head {head_rev})."
        )
    else:
        lines.append(
            f"Compiler cost: no change in {len(programs)} programs (base {base_rev}, head {head_rev})."
        )
    entries = changed_table(base_rows, measured_head)
    if entries:
        lines.append("")
        lines.extend(render_table(entries))
    bullets = [f"- {line}" for line in new_analysis_lines(head_rows, new)]
    bullets.extend(f"- {line}" for line in listed_lines(head_rows, exceptions))
    if removed:
        bullets.append("- Removed from the corpus: " + ", ".join(sorted(removed)))
    bullets.extend(f"- {line}" for line in closest_to_limit(head_rows, exception_set))
    if bullets:
        lines.append("")
        lines.extend(bullets)
    violations = violations_of(base_rows, head_rows, head_unanswered, exceptions)
    if violations:
        lines.append("")
        lines.append("Failing:")
        lines.extend(f"- {violation}" for violation in violations)
    return "\n".join(lines) + "\n", violations


def read_table(path):
    """The rows of a cost table; its header line is not a row. A missing file has no rows."""
    if not path.is_file():
        return []
    lines = [line for line in path.read_text().splitlines() if line]
    if lines and lines[0].startswith("program\t"):
        lines = lines[1:]
    return [line.split("\t") for line in lines]


def read_unanswered(path):
    """A table's sibling file of (program, reason) pairs with no answer."""
    if not path.is_file():
        return []
    return [tuple(line.split("\t", 1)) for line in path.read_text().splitlines() if line]


def read_exceptions(path):
    """The committed exception list: one program, analysis and reason per row."""
    if not path.is_file():
        return []
    rows = []
    for line in path.read_text().splitlines():
        if not line or line.startswith("#") or line.startswith("program\t"):
            continue
        program, analysis, reason = line.split("\t", 2)
        rows.append((program, analysis, reason))
    return rows


def git(root, *args, check=True):
    result = subprocess.run(["git", "-C", str(root), *args], capture_output=True, text=True)
    if check and result.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} exited {result.returncode}: {result.stderr.strip()}")
    return result.stdout


def needs_overlay(base_dir):
    """True when the base's own cost:measure cannot name the head's prototypes: no script, or one without --status."""
    script = base_dir / "tools" / "cost.py"
    if not script.is_file():
        return True
    result = subprocess.run([sys.executable, str(script), "--help"], capture_output=True, text=True)
    return "--status" not in result.stdout


def declare_cost_module(base_dir):
    """Append the head's cost module to a base test root that does not declare it, keeping the base's own declarations. A base with no test root is left alone; its measurement fails loudly."""
    m5 = base_dir / "crates" / "compiler-tests" / "tests" / "m5.rs"
    if not m5.is_file():
        return
    text = m5.read_text()
    if re.search(r"^[ \t]*mod cost;", text, re.M):
        return
    m5.write_text(text.rstrip("\n") + "\n" + COST_MODULE)


def program_names(tree):
    """The prototype names the tree's status table lists and the programs its corpus directory holds."""
    names = set(cost.listed_programs(tree / cost.STATUS_TSV))
    corpus = tree / "tests" / "cost"
    if corpus.is_dir():
        names.update(spec[0] for spec in cost.corpus_programs(corpus))
    return names


def measure_base(base_dir, head, args):
    """Run the base tree's cost:measure over the head's corpus and prototypes; returns its exit status."""
    out = base_dir / "target" / "cost" / "cost.tsv"
    tmp = base_dir / "target" / "tmp"
    tmp.mkdir(parents=True, exist_ok=True)
    argv = [
        sys.executable, str(base_dir / "tools" / "cost.py"),
        "--corpus", str(head / "tests" / "cost"),
        "--prototypes", str(head / "prototypes"),
        "--status", str(head / cost.STATUS_TSV),
        "--out", str(out),
        "--jobs", str(args.jobs),
        "--timeout", str(args.timeout),
    ]
    if args.bin:
        argv += ["--bin", str(args.bin)]
    env = {**os.environ, "CARGO_TARGET_DIR": str(base_dir / "target"), "TMPDIR": str(tmp)}
    return subprocess.run(argv, cwd=base_dir, env=env).returncode


def build_report(root, args, base_rev, head_rows, head_unanswered):
    """Measure the base revision in a detached worktree over the head's corpus and compare with the head."""
    base_dir = root / "target" / "cost" / "base"
    shutil.rmtree(base_dir, ignore_errors=True)
    git(root, "worktree", "add", "--force", "--force", "--detach", str(base_dir), base_rev)
    try:
        removed = sorted(program_names(base_dir) - program_names(root))
        if needs_overlay(base_dir):
            for relative in OVERLAY_FILES:
                target = base_dir / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(root / relative, target)
            declare_cost_module(base_dir)
        status = measure_base(base_dir, root, args)
        base_table = base_dir / "target" / "cost" / "cost.tsv"
        if status not in (0, 1) or not base_table.is_file():
            raise RuntimeError(
                f"the base revision {base_rev} has no usable measurement (cost:measure exited {status})"
            )
        base_rows = read_table(base_table)
        for source, name in (
            (base_dir / "target" / "cost" / "cost.tsv", "base-cost.tsv"),
            (base_dir / "target" / "cost" / "unanswered.tsv", "base-unanswered.tsv"),
        ):
            if source.is_file():
                shutil.copyfile(source, args.head_table.resolve().parent / name)
        return compare(
            base_rows, head_rows, head_unanswered,
            exceptions=read_exceptions(args.exceptions), removed=removed,
            base_rev=git(root, "rev-parse", "--short", base_rev).strip(),
            head_rev=git(root, "rev-parse", "--short", "HEAD").strip(),
        )
    finally:
        git(root, "worktree", "remove", "--force", str(base_dir), check=False)
        shutil.rmtree(base_dir, ignore_errors=True)


def write_outputs(args, text):
    """Print the report and write every requested form of it; a failing or broken step leaves them all behind."""
    print(text, end="")
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(text)
    if args.summary:
        summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary:
            with open(summary, "a") as handle:
                handle.write(truncate(text, SUMMARY_LIMIT)[0])
    if args.comment_file:
        args.comment_file.parent.mkdir(parents=True, exist_ok=True)
        args.comment_file.write_text(truncate(text, COMMENT_LIMIT)[0])


def main(argv=None, root=ROOT):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--base", help="the revision to compare against (default: the merge base with origin/main)")
    parser.add_argument("--head-table", type=Path, default=root / "target" / "cost" / "cost.tsv")
    parser.add_argument("--head-unanswered", type=Path, default=root / "target" / "cost" / "unanswered.tsv")
    parser.add_argument("--exceptions", type=Path, default=root / "tools" / "cost-exceptions.tsv")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--summary", action="store_true")
    parser.add_argument("--comment-file", type=Path)
    parser.add_argument("--bin", type=Path)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--timeout", type=float, default=120)
    args = parser.parse_args(argv)
    if not args.head_table.is_file():
        write_outputs(
            args,
            f"Compiler cost: no comparison: {args.head_table} does not exist; run cost:measure first.\n",
        )
        return 2
    head_rows = read_table(args.head_table)
    head_unanswered = read_unanswered(args.head_unanswered)
    try:
        base_rev = args.base or git(root, "merge-base", "origin/main", "HEAD").strip()
        text, violations = build_report(root, args, base_rev, head_rows, head_unanswered)
    except (RuntimeError, cost.Failure, OSError) as failure:
        write_outputs(args, f"Compiler cost: no comparison: {failure}\n")
        return 2
    write_outputs(args, text)
    return 1 if violations else 0


if __name__ == "__main__":
    sys.exit(main())