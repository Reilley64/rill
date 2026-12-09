# pin-design: where should exact metering pins live? (city bead ci-8u47e)

Question: for the 19 re-pin commits of M6 slice 1, how many rows, files and review lines does each pin design cost, what can each no
longer detect, and does a baseline-delta spike still fail on a +1 work change? Answer and recommendation:
`~/.t3/evidence/rill/ci-8u47e/pin-design.md`. Throwaway; never merged. Nothing outside `experiments/pin-design/` is changed.

| What | Command (from the worktree root) |
|---|---|
| Replay the 19 commits against git history (reads git only) | `python3 experiments/pin-design/replay.py && python3 experiments/pin-design/table.py` |
| Measure fixtures at a revision, with typed statistics | `experiments/pin-design/probe_typed_at.sh <rev> experiments/pin-design/probe-sources.txt` |
| Compare two probe outputs: fixture minus baseline | `python3 experiments/pin-design/additivity.py <old probe> <new probe> typed\|graph` |
| Classify moved rows against measured baselines | `python3 experiments/pin-design/absorb.py` |
| Delta-pin spike at the working tree (3 tests) | `experiments/pin-design/spike/run.sh` |
| Spike with a +1 typed work edit in the fixture | `SPIKE_O15_EDIT='10i32=100i32' experiments/pin-design/spike/run.sh` |
| Spike at another revision, with its baseline rows | `experiments/pin-design/spike/run_at.sh d135ba57 experiments/pin-design/spike/pins-at-4eca7aa5.tsv` |
| Per-root sum against the whole-graph delta | `RILL_M5_PROBE_VERBOSE=1 experiments/pin-design/spike/run.sh per_root_sum_vs_graph_delta --nocapture` |

`spike/run.sh` copies `delta_spike.rs` and its pins next to `m5.rs`, adds one `mod` line, runs the filtered tests and restores the
tree, so no committed test changes. `find_repins.py` is the objective candidate scan used to reconstruct the commit list; `logs/` holds the run output.
