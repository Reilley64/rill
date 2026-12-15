#!/usr/bin/env bash
set -euo pipefail

usage="usage: tools/probe_at.sh <rev> <sources file>
       tools/probe_at.sh --test <filter> <rev> <test file>"
tests=crates/compiler-tests/tests
mode=probe
if [ "${1:-}" = "--test" ]; then
  mode=test
  [ "$#" -eq 4 ] || { echo "$usage" >&2; exit 2; }
  filter=$2
  rev=$3
  file=$(cd "$(dirname "$4")" && pwd)/$(basename "$4")
  [ -f "$file" ] || { echo "no test file: $4" >&2; exit 2; }
  top=$(git rev-parse --show-toplevel)
  top=$(cd "$top" && pwd)
  rel=${file#"$top"/}
  case "$rel" in
    "$tests"/*) ;;
    *) echo "$4 is not under $tests/" >&2; exit 2 ;;
  esac
  under=${rel#"$tests"/}
  case "$under" in
    */*) binary=${under%%/*} ;;
    *) binary=${under%.rs} ;;
  esac
else
  [ "$#" -eq 2 ] || { echo "$usage" >&2; exit 2; }
  rev=$1
  sources=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
  [ -f "$sources" ] || { echo "no sources file: $2" >&2; exit 2; }
fi
git rev-parse --verify --quiet "$rev^{commit}" >/dev/null || { echo "no such revision: $rev" >&2; exit 2; }
if [ "$mode" = test ]; then
  git show "$rev:$tests/support/limit.rs" 2>/dev/null | grep -q RILL_REPIN_REPORT \
    || { echo "$rev has no re-pin report mode (RILL_REPIN_REPORT landed after it)" >&2; exit 2; }
else
  { git cat-file -e "$rev:crates/compiler-tests/tests/m5/probe.rs" 2>/dev/null \
    || git cat-file -e "$rev:crates/compiler/tests/m5/probe.rs" 2>/dev/null; } \
    || { echo "$rev has no probe (mise run probe:m5 landed after it)" >&2; exit 2; }
fi

main=$(git worktree list --porcelain | sed -n '1s/^worktree //p')
mkdir -p "$main/worktrees"
dir=$(mktemp -d "$main/worktrees/probe-at.XXXXXX")
cleanup() {
  cd "$main"
  git worktree remove --force "$dir" 2>/dev/null || rm -rf "$dir"
  git worktree prune
}
trap cleanup EXIT

git worktree add --detach --quiet "$dir" "$rev"
cd "$dir"
if [ "$mode" = probe ]; then
  CARGO_TARGET_DIR="$dir/target" mise run probe:m5 -- "$sources"
  exit
fi

mkdir -p "$dir/target/tmp" "$(dirname "$dir/$rel")"
cp "$file" "$dir/$rel"
report="$dir/target/report.tsv"
status=0
env -u CI CARGO_TARGET_DIR="$dir/target" TMPDIR="$dir/target/tmp" RILL_REPIN_REPORT="$report" \
  mise exec -- cargo test --locked --no-default-features -p compiler-tests --test "$binary" -- "$filter" --test-threads=1 >&2 \
  || status=$?
if [ ! -s "$report" ]; then
  echo "$rev: the run recorded no measurement (status $status)" >&2
  exit "$(( status == 0 ? 1 : status ))"
fi
printf 'test\tordinal\tmeasured\toutcome\n'
awk -F '\t' '{ print $1 "\t" $2 "\t" $7 "\t" $8 }' "$report"
exit "$status"
