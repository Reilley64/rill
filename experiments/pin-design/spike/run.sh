#!/usr/bin/env bash
# Run the delta-pin spike: overlay it on the working tree's m5 test binary, run only its tests, restore the tree.
# usage: experiments/pin-design/spike/run.sh [cargo test filter args]   (default filter: delta_spike)
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd); root=$(cd "$here/../../.." && pwd); tests=$root/crates/compiler-tests/tests
cd "$root"; export TMPDIR=$root/target/tmp; mkdir -p "$TMPDIR"
cp "$here/delta_spike.rs" "$here/delta-spike-pins.tsv" "$tests/m5/"
printf '#[path = "m5/delta_spike.rs"]\nmod delta_spike;\n' >> "$tests/m5.rs"
restore() { git checkout -- crates/compiler-tests/tests/m5.rs; rm -f "$tests/m5/delta_spike.rs" "$tests/m5/delta-spike-pins.tsv"; }
trap restore EXIT
mise exec -- cargo test --locked --no-default-features -p compiler-tests --test m5 -- "${@:-delta_spike}" --test-threads=2
