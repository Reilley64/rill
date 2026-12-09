#!/usr/bin/env bash
# Run the spike at another revision, in a detached worktree with its own target directory, removed on exit.
# usage: run_at.sh <rev> [pins file]   (default: delta-spike-pins.tsv next to this script)
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd); rev=$1; pins=${2:-$here/delta-spike-pins.tsv}; pins=$(cd "$(dirname "$pins")" && pwd)/$(basename "$pins")
main=$(git worktree list --porcelain | sed -n '1s/^worktree //p')
dir=$(mktemp -d "$main/worktrees/spike-at.XXXXXX")
cleanup() { cd "$main"; git worktree remove --force "$dir" 2>/dev/null || rm -rf "$dir"; git worktree prune; }
trap cleanup EXIT
git worktree add --detach --quiet "$dir" "$rev"
cd "$dir"; export TMPDIR=$dir/target/tmp CARGO_TARGET_DIR=$dir/target; mkdir -p "$TMPDIR"
t=crates/compiler-tests/tests
cp "$here/delta_spike.rs" "$t/m5/"; cp "$pins" "$t/m5/delta-spike-pins.tsv"
printf '#[path = "m5/delta_spike.rs"]\nmod delta_spike;\n' >> "$t/m5.rs"
mise exec -- cargo test --locked --no-default-features -p compiler-tests --test m5 -- delta_spike --test-threads=2
