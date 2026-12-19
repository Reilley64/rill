"""Validate rill report JSONL against docs/diagnostic-report.schema.json.

Each line of a file is one record, and a file with no line is a valid report: a run that stops
without records leaves it empty. A file with a record ends in its summary. The schema allows
unknown optional fields so that the contract can grow; this tool does not: it refuses any property
the schema does not declare for the object that holds it. The schema file itself is read as
published and is never closed.

    python tools/validate_report_jsonl.py [--schema <file>] <report.jsonl>...
"""
import argparse
import copy
import json
import re
import sys
from pathlib import Path

from jsonschema import Draft202012Validator, FormatChecker
from jsonschema.exceptions import best_match

SCHEMA_PATH = Path(__file__).resolve().parent.parent / "docs" / "diagnostic-report.schema.json"
ABSOLUTE_URI = re.compile(r"[A-Za-z][A-Za-z0-9+.\-]*:[A-Za-z0-9\-._~:/?#\[\]@!$&'()*+,;=%]*")
DECLARING = ("properties", "allOf", "$ref")
ALTERNATIVES = ("anyOf", "oneOf")

FORMATS = FormatChecker(formats=[])


@FORMATS.checks("uri")
def is_uri(value):
    return not isinstance(value, str) or ABSOLUTE_URI.fullmatch(value) is not None


def load_schema(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def close(node, closed):
    """Add `unevaluatedProperties: false` where an object value is described.

    A value position is the root, a `properties` value or an `items` schema. An `allOf` member
    and a `$defs` entry only contribute declared properties to the value that uses it, and a
    conditional (`if`, `then`, `else`, `not`) constrains without declaring, so none of those is
    closed itself. The members of an `anyOf` or `oneOf` that declares nothing beside it are whole
    alternatives for the value, so each of them is closed instead, which keeps a refusal under
    the alternative that matched.
    """
    if not isinstance(node, dict):
        return
    declares = any(key in node for key in DECLARING)
    alternatives = any(key in node for key in ALTERNATIVES)
    if closed and declares:
        node["unevaluatedProperties"] = False
    for key, value in node.items():
        if key == "properties":
            for child in value.values():
                close(child, True)
        elif key == "items":
            close(value, True)
        elif key == "$defs":
            for child in value.values():
                close(child, False)
        elif key == "allOf":
            for child in value:
                close(child, False)
        elif key in ALTERNATIVES:
            for child in value:
                close(child, closed and alternatives and not declares)


def strict_validator(schema):
    Draft202012Validator.check_schema(schema)
    strict = copy.deepcopy(schema)
    close(strict, True)
    return Draft202012Validator(strict, format_checker=FORMATS)


def leaves(error):
    """Return the errors under `error`, following the alternative whose `kind` matched."""
    if not error.context:
        return [error]
    branches = {}
    for inner in error.context:
        branches.setdefault(inner.schema_path[0], []).append(inner)
    matching = [
        inner
        for inner in branches.values()
        if not any(item.validator == "const" and list(item.absolute_path) == ["kind"] for item in inner)
    ]
    return [leaf for inner in (matching or branches.values()) for item in inner for leaf in leaves(item)]


def describe(errors):
    """Name the most relevant of `errors`.

    An object that holds a refused child fails as a whole, so the schema reports the child's
    siblings as unevaluated there too; that report is dropped in favour of the child's own.
    """
    found = [leaf for error in errors for leaf in leaves(error)]
    paths = [list(error.absolute_path) for error in found]
    kept = [
        error
        for error, path in zip(found, paths)
        if error.validator != "unevaluatedProperties"
        or not any(other[: len(path)] == path and len(other) > len(path) for other in paths)
    ]
    reported = best_match(kept)
    path = "/".join(str(part) for part in reported.absolute_path) or "(record)"
    return f"{reported.message} at {path}"


def problems(lines, schema):
    """Return one message per refused line of `lines`, each starting `line <n>: `."""
    validator = strict_validator(schema)
    found = []
    for number, text in enumerate(lines, 1):
        try:
            item = json.loads(text)
        except json.JSONDecodeError as error:
            found.append(f"line {number}: not JSON: {error}")
            continue
        errors = list(validator.iter_errors(item))
        if errors:
            found.append(f"line {number}: {describe(errors)}")
    return found


def report_problems(lines, schema):
    """Return the problems of `lines` as a whole report: those of `problems`, then, for a report that holds a
    record, one `line <n>: ` message when its last record is not a summary."""
    found = problems(lines, schema)
    if lines:
        try:
            last = json.loads(lines[-1])
        except json.JSONDecodeError:
            return found
        if not isinstance(last, dict) or last.get("kind") != "summary":
            found.append(f"line {len(lines)}: the last record is not a summary")
    return found


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--schema", default=SCHEMA_PATH, help="schema file (default: docs/diagnostic-report.schema.json)")
    parser.add_argument("reports", nargs="+", metavar="report.jsonl")
    arguments = parser.parse_args(argv)
    schema = load_schema(arguments.schema)
    status = 0
    for report in arguments.reports:
        try:
            text = Path(report).read_text(encoding="utf-8")
        except OSError as error:
            print(f"{report}: cannot read: {error}", file=sys.stderr)
            status = 1
            continue
        for message in report_problems(text.splitlines(), schema):
            location, _, reason = message.partition(": ")
            print(f"{report}:{location.removeprefix('line ')}: {reason}", file=sys.stderr)
            status = 1
    return status


if __name__ == "__main__":
    sys.exit(main())
