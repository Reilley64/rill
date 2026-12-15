"""Refuse a pull request title that is not a conventional commit of a type this repository uses.

A pull request is squash-merged under its title, so the title becomes the subject on main.
The title is read from the TITLE environment variable, never from the command line, so a title
that holds shell syntax is only ever text.
"""
import argparse
import os
import re
import sys

TYPES = ("feat", "fix", "docs", "style", "refactor", "perf", "test", "build", "ci", "chore", "revert")
TITLE = re.compile(rf"(?:{'|'.join(TYPES)})(?:\([A-Za-z0-9][A-Za-z0-9._/-]*\))?!?: \S(?:.*\S)?")


def problem(title):
    """Return why `title` is refused, or None when it is accepted."""
    if TITLE.fullmatch(title):
        return None
    return "it is not `type(scope)!: description`, with an optional scope and breaking marker, one space after the colon, a non-empty description and no leading or trailing space"


def main(argv=None):
    argparse.ArgumentParser(description=__doc__).parse_args(argv)
    title = os.environ.get("TITLE")
    if title is None:
        print("check_pr_title: the TITLE environment variable is not set", file=sys.stderr)
        return 1
    reason = problem(title)
    if reason:
        print(f"check_pr_title: refused {title!r}: {reason}.\nAccepted types: {', '.join(TYPES)}.", file=sys.stderr)
        return 1
    print(f"check_pr_title: accepted {title!r}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
