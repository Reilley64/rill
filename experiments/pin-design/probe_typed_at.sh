#!/usr/bin/env bash
# Like tools/probe_at.sh, but the probe also prints the typed report's statistics (work/entries/depth), which the stock probe omits.
set -euo pipefail
rev=$1; sources=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
main=$(git worktree list --porcelain | sed -n '1s/^worktree //p')
dir=$(mktemp -d "$main/worktrees/probe-at.XXXXXX")
cleanup() { cd "$main"; git worktree remove --force "$dir" 2>/dev/null || rm -rf "$dir"; git worktree prune; }
trap cleanup EXIT
git worktree add --detach --quiet "$dir" "$rev"
cd "$dir"
python3 - <<'PY'
p = "crates/compiler-tests/tests/support/pipeline.rs"
s = open(p).read()
old = 'typed: format!("{:?}", typed.completion()),'
new = 'typed: format!("{:?} typed-stats {} {} {}", typed.completion(), typed.statistics().work, typed.statistics().entries, typed.statistics().max_depth),'
assert old in s
open(p, "w").write(s.replace(old, new))
PY
CARGO_TARGET_DIR="$dir/target" mise run probe:m5 -- "$sources"
