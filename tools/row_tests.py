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

A `.rill` program counts where the runner would run it: `tests/ui/<family>/<name>.rill` or
`tests/ui/<family>/<name>/main.rill`, with `<family>` and `<name>` valid names (lower case letters,
digits and underscores) and a directive on the program's first line (`//@ check-pass`,
`//@ check-fail`, `//@ run-pass`, `//@ run-fail status=<n>`, `//@ test-pass` or `//@ test-fail`).
A program counts by its name, as a function does; a module beside `main.rill`, a saved output and
a stray file are not programs.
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
        {},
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


def valid_name(name):
    return bool(name) and all(c.isascii() and (c.islower() or c.isdigit() or c == "_") for c in name)


DIRECTIVES = frozenset(
    {
        "//@ check-pass",
        "//@ check-fail",
        "//@ run-pass",
        "//@ test-pass",
        "//@ test-fail",
    }
)

INT = re.compile(r"[+-]?[0-9]+")


def has_directive(path):
    """True when the file's first line is a directive the runner accepts."""
    try:
        with path.open() as source:
            first = source.readline()
    except OSError:
        return False
    line = first.rstrip("\n")
    if line in DIRECTIVES:
        return True
    status = line.removeprefix("//@ run-fail status=")
    if status == line or not INT.fullmatch(status):
        return False
    number = int(status)
    return number != 0 and -(2**31) <= number < 2**31


def ui_programs(ui_dir):
    """Every `.rill` program under `ui_dir` the runner would run, as (path, [], name) pairs."""
    found = []
    if not ui_dir.is_dir():
        return found
    for family in sorted(p for p in ui_dir.iterdir() if not p.name.startswith(".")):
        if not family.is_dir() or not valid_name(family.name):
            continue
        for entry in sorted(p for p in family.iterdir() if not p.name.startswith(".")):
            if entry.is_dir():
                main = entry / "main.rill"
                if valid_name(entry.name) and main.is_file() and has_directive(main):
                    found.append((main.relative_to(ROOT), [], entry.name))
            elif entry.suffix == ".rill":
                name = entry.stem
                if valid_name(name) and has_directive(entry):
                    found.append((entry.relative_to(ROOT), [], name))
    return found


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
        mapping = row_tests(rows, [*source_tests(tests_dir), *ui_programs(ROOT / "tests" / "ui")])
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
