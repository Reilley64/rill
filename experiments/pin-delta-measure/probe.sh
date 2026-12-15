#!/usr/bin/env bash
# usage: probe.sh <rev> <sources file> <out file>
# tools/probe_at.sh, plus typed statistics (probe_typed_at.sh's patch) and both pre- and post-move layouts of the compiler tests; one shared target dir.
set -euo pipefail
rev=$1; sources=$(cd "$(dirname "$2")" && pwd)/$(basename "$2"); out=$(cd "$(dirname "$3")" && pwd)/$(basename "$3")
cp "$sources" "$out.sources"
WT=$(git rev-parse --show-toplevel)
dir="$WT/tmp/probe-$(git rev-parse --short "$rev")"
mkdir -p "$WT/tmp" "$WT/tmp/tmpdir"
cleanup() { cd "$WT"; git worktree remove --force "$dir" 2>/dev/null || rm -rf "$dir"; git worktree prune; }
trap cleanup EXIT
git worktree add --detach --quiet "$dir" "$rev"
cd "$dir"
if [ -d crates/compiler-tests ]; then pkg=compiler-tests; p=crates/compiler-tests/tests/support/pipeline.rs; else pkg=compiler; p=crates/compiler/tests/support/pipeline.rs; fi
python3 - "$p" <<'PY'
import sys
p = sys.argv[1]; s = open(p).read()
old = 'typed: format!("{:?}", typed.completion()),'
new = 'typed: format!("{:?} typed-stats {} {} {}", typed.completion(), typed.statistics().work, typed.statistics().entries, typed.statistics().max_depth),'
assert old in s, "pipeline.rs has no typed completion line to patch"
open(p, "w").write(s.replace(old, new))
PY
export CARGO_TARGET_DIR="$WT/target-probe" TMPDIR="$WT/tmp/tmpdir"
RILL_M5_PROBE_VERBOSE=1 RILL_M5_PROBE_SOURCES=$sources cargo test --locked --no-default-features -p "$pkg" --test m5 -- --ignored probe_sources --nocapture --test-threads=1 > "$out" 2> "$out.stderr"
