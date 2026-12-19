"""Map each acceptance-matrix row to the tests whose names carry its id, and fail on a row with none.

A matrix is a Markdown table whose first cell is a row id: a capital letter or two and a number,
such as `O1`, `K3` or `C12`. A test belongs to a row when its fn name, or a directory or file name
on its path under the tests directory, is the row's prefix (`o01`, `k03`, `c12`) or starts with the
prefix and an underscore (`o01_shifted_point_checks`, `c12_pre.rs`). The prefix is the id in lower
case with its number padded to two digits. A test with `#[ignore]` does not count.

A row id counts once, where its first cell is the id alone: a later table that repeats the id, a cell
that names several ids (`T16, T17`) and a table whose first cell is not an id add no row.

A row that cannot yet have an honest test is marked pending, with its reason, in `MATRICES`. `check`
passes a pending row that has no test and fails one that has a test, so the mark goes when a test comes.
`check` also fails when `MATRICES` is empty.
"""
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
# (matrix, tests directory, pending rows) triples that `check` runs in CI. A milestone adds its matrix here.
# The pending rows map a row id to the reason it has no test yet.
MATRICES = (
    (
        "experiments/statechart-2-test-run/README.md",
        "crates/cli",
        {
            "T5": "every admitted value has an empty cleanup, so no run can show that a panic leaves temporaries live",
            "T6": "every admitted value has an empty cleanup, so no run can show cleanup finishing before the result is sent",
        },
    ),
    (
        "docs/prototypes/01-basics.md",
        "crates/cli",
        {
            "AR1": "`+` runs only on locals, literals and fields; calls and nested expressions as operands are not yet admitted",
            "AR2": "subtraction is not yet admitted",
            "AR3": "multiplication is not yet admitted",
            "AR4": "division is not yet admitted",
            "AR5": "remainder is not yet admitted",
            "AR6": "negation is not yet admitted",
            "CM1": "i32 `==` runs, but no test named after the row is written yet",
            "CM2": "i32 `!=` is not yet admitted",
            "CM3": "i32 `<` is not yet admitted",
            "CM4": "i32 `<=` is not yet admitted",
            "CM5": "i32 `>` is not yet admitted",
            "CM6": "i32 `>=` is not yet admitted",
            "CM7": "bool `==` is not yet admitted",
            "CM8": "bool `!=` is not yet admitted",
            "BL1": "`!` is not yet admitted",
            "BL2": "`&&` is not yet admitted",
            "BL3": "`&&` is not yet admitted",
            "BL4": "`||` is not yet admitted",
            "BL5": "`||` is not yet admitted",
            "LC1": "immutable i32 and bool locals run, but no test named after the row is written yet",
            "LC2": "assignment is not yet admitted",
            "LC3": "assignment is not yet admitted",
            "LC4": "compound assignment is not yet admitted",
            "LC5": "compound assignment is not yet admitted",
            "LC6": "compound assignment is not yet admitted",
            "LC7": "compound assignment is not yet admitted",
            "LC8": "compound assignment is not yet admitted",
            "TP1": "the add-overflow trap works, but no test named after the row is written yet",
            "TP2": "the `-` overflow trap is not yet admitted",
            "TP3": "the `*` overflow trap is not yet admitted",
            "TP4": "the `/` by zero trap is not yet admitted",
            "TP5": "the `%` by zero trap is not yet admitted",
            "TP6": "the MIN `/` -1 trap is not yet admitted",
            "TP7": "the MIN `%` -1 trap is not yet admitted",
            "TP8": "the negation-of-MIN trap is not yet admitted",
            "TP9": "compound assignment is not yet admitted",
            "TP10": "a skipped operand or an untaken branch is not yet admitted",
            "TP11": "no run yet shows a trap whose value is unused firing after earlier effects",
            "TP12": "the add-overflow trap works under rill test, but no test named after the row is written yet",
            "LT1": "a negated literal is not yet admitted",
            "LT2": "a negated literal is not yet admitted",
            "LT3": "negation is not yet admitted",
            "IF1": "an `if` condition is not yet admitted",
            "IF2": "an `if` condition is not yet admitted",
            "IF3": "an `if` condition is not yet admitted",
            "IF4": "an `if` condition is not yet admitted",
            "IF5": "an `if` condition is not yet admitted",
            "IF6": "an `if` expression is not yet admitted",
            "IF7": "an `if` expression is not yet admitted",
            "IF8": "a condition is not yet admitted",
            "MT1": "match on scalars is not yet admitted",
            "MT2": "match on scalars is not yet admitted",
            "MT3": "match on scalars is not yet admitted",
            "MT4": "match on scalars is not yet admitted",
            "MT5": "match on scalars is not yet admitted",
            "MT6": "match on scalars is not yet admitted",
            "MT7": "match on scalars is not yet admitted",
            "MT8": "match on scalars is not yet admitted",
            "LP1": "a loop condition is not yet admitted",
            "LP2": "`while (true)` with `break` runs, but no test named after the row is written yet",
            "LP3": "a loop condition is not yet admitted",
            "LP4": "a loop condition is not yet admitted",
            "LP5": "a loop condition is not yet admitted",
            "RC1": "recursion is refused as a call cycle",
            "RC2": "recursion is refused as a call cycle",
            "RC3": "recursion is refused as a call cycle",
            "PL1": "the slice's forms are not yet all admitted",
            "PL2": "the slice's forms are not yet all admitted",
            "PL3": "the slice's forms are not yet all admitted",
            "FD1": "the comparisons are not yet admitted",
            "FD2": "the comparisons are not yet admitted",
            "FD3": "the comparisons are not yet admitted",
            "FD4": "the comparisons are not yet admitted",
            "FD5": "the comparisons are not yet admitted",
            "FD6": "the comparisons are not yet admitted",
            "FD7": "the comparisons are not yet admitted",
            "FD8": "the comparisons are not yet admitted",
            "FD9": "the comparisons are not yet admitted",
            "FD10": "a non-comparison prints no operands, but no test named after the row is written yet",
            "FD11": "the comparisons are not yet admitted",
            "PR1": "the run case already works, but no test named after the row is written yet",
            "PR2": "the slice's scope is not yet admitted",
        },
    ),
)

ROW = re.compile(r"^\|\s*`?([A-Z]{1,2})(\d{1,3})`?\s*\|")
TEST = re.compile(r"((?:[ \t]*#\[[^\]\n]*\][ \t]*\n)+)[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)")


def row_prefix(letters, number):
    return f"{letters.lower()}{int(number):02d}"


def matrix_rows(text):
    """The row prefixes of a matrix, keyed by the row id as written, in order."""
    rows = {}
    for line in text.splitlines():
        row = ROW.match(line)
        if row:
            rows[row[1] + row[2]] = row_prefix(row[1], row[2])
    return rows


def source_tests(tests_dir):
    """Every non-ignored `#[test]` fn under `tests_dir`, as (path segments, fn name) pairs."""
    found = []
    for file in sorted(Path(tests_dir).rglob("*.rs")):
        relative = file.relative_to(tests_dir)
        parts = list(relative.parts[:-1])
        if relative.stem != "mod":
            parts.append(relative.stem)
        for attributes, name in TEST.findall(file.read_text()):
            if "#[test]" in attributes and "#[ignore" not in attributes:
                found.append((relative, parts, name))
    return found


def belongs(prefix, parts, name):
    return any(segment == prefix or segment.startswith(prefix + "_") for segment in [*parts, name])


def row_tests(rows, tests):
    """Each row id mapped to the `file::fn` names of its tests."""
    return {
        row: [f"{relative.as_posix()}::{name}" for relative, parts, name in tests if belongs(prefix, parts, name)]
        for row, prefix in rows.items()
    }


def missing_rows(rows, mapping):
    """The (row id, prefix) pairs of the rows with no test."""
    return [(row, prefix) for row, prefix in rows.items() if not mapping[row]]


def render(mapping, pending):
    lines = ["| Row | Tests |", "| --- | --- |"]
    for row, found in mapping.items():
        shown = ", ".join(f"`{test}`" for test in found) or (f"pending: {pending[row]}" if row in pending else "none")
        lines.append(f"| {row} | {shown} |")
    return "\n".join(lines)


def main(argv):
    command = argv[0] if argv else ""
    if command not in {"check", "map"} or len(argv) not in {1, 3}:
        raise SystemExit("usage: row_tests.py check|map [MATRIX TESTS_DIR]")
    if len(argv) == 3:
        triples = [(argv[1], argv[2], {})]
    elif MATRICES:
        triples = [(ROOT / m, ROOT / t, pending) for m, t, pending in MATRICES]
    else:
        print("no matrix is registered in MATRICES: register the milestone's matrix", file=sys.stderr)
        return 1
    failed = False
    for matrix, tests_dir, pending in triples:
        rows = matrix_rows(Path(matrix).read_text())
        if not rows:
            raise SystemExit(f"{matrix}: no matrix row found (a table row whose first cell is an id such as O1)")
        mapping = row_tests(rows, source_tests(tests_dir))
        if command == "map":
            print(render(mapping, pending))
        if command == "map":
            continue
        for row in pending:
            if row not in rows:
                print(f"{matrix}: pending row {row} is not a row of the matrix", file=sys.stderr)
                failed = True
        for row in pending:
            if mapping.get(row):
                print(f"{matrix}: row {row} is marked pending but has a test: remove the mark", file=sys.stderr)
                failed = True
        for row, prefix in missing_rows(rows, mapping):
            if row not in pending:
                print(f"{matrix}: row {row} has no test: name one `{prefix}_...`", file=sys.stderr)
                failed = True
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
