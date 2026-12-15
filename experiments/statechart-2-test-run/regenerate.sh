#!/bin/sh
# Runs every config and writes chart.mmd, report.md and tlc.out for each.
# Usage: STATECHART=/path/to/city/.agents/skills/statechart/scripts/statechart ./regenerate.sh OUT
# The command exits with status 1 for a config in which a rule breaks: every
# fault config and both as-written configs.
set -u
OUT=${1:?give a new output folder}
cd "$(dirname "$0")"
run() { "$STATECHART" TestRun.tla --config "configs/$1.cfg" --view "$2" --out "$OUT/$3"; }
run run view-run.ts run
run cleanup view-cleanup.ts cleanup
run exits view-exits.ts exits
run empty view-run.ts empty
run empty view-exits.ts empty-exits
run three view-both.ts three
for config in configs/fault-*.cfg configs/as-written-*.cfg; do
  name=$(basename "$config" .cfg)
  run "$name" view-both.ts "$name"
done
exit 0
