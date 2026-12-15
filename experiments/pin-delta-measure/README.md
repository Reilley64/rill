# pin-delta-measure: the four slice 1 re-pins, replayed under baseline-delta pins (city bead ci-hihyt, rill ri-qlh.133 step 2)

Question: for the re-pin commits 5fea4852, c41c97b0, 78690dae and 009e0163, how many whole-graph and typed pin rows would move if those pins
were (work, entries) deltas over a measured baseline per load set (same imports, same module path `main.rill`), with depth absolute?
Answer and tables: `~/.t3/evidence/rill/ci-hihyt/report.md`. Throwaway; never merged. Nothing outside `experiments/pin-delta-measure/` changed.

Two things the brief's recipe needed adjusting (details in the report): each commit's parent already contains the cost change (the commit
only re-pins), so the "before" revision P is the revision where the old pins last held, found by probing; and `replay.py`'s extraction
mixed unrelated labels and read the word `before` in fixture code as an old cap, so `rows.py` and `assign.py` replace those parts.

| Step | Command (from this directory; needs python3 and the rill checkout's git history) |
|---|---|
| 1. Moved rows with context (git only) | `python3 rows.py 5fea4852 c41c97b0 78690dae 009e0163` |
| 2. Classify rows, read each fixture's imports | `python3 assign.py <commit>...`, then `python3 pick.py <commit>...` |
| 3. Probe sources: one baseline per load set, plus spot-check fixtures | `python3 mksources.py <commit>...` (writes `sources-<commit>.txt`, `meta-<commit>.json`) |
| 4. Find the revision where the old pins held | `python3 mkvalid.py <commit>...; python3 findpre.py <commit> <candidate rev>...` |
| 5. Probe at P and at C (typed statistics patched in, both load modes, shared target dir) | `./probe.sh <P> sources-<commit>.txt logs/probe-B-<commit>.txt` and `./probe.sh <C> ... logs/probe-C-<commit>.txt` |
| 6. Table, per-row verdicts | `python3 final.py` (`table.md` figures, `rows-final-<commit>.tsv`, `summary.json`) |
| 7. Additivity spot-check (fixture minus baseline at P and C) | `python3 spotcheck.py <commit>` |
| 8. Do residuals grow with uses? | `./probe.sh <rev> sources-var.txt ...` at P and C, then `python3 variants.py` (`sources-var2.txt` for the graph case) |
| 9. Pins to migrate on origin/integration/m6-upkeep-2 | `python3 migration.py` |

P and C per commit: 5fea4852: 34773bc8 and 5fea4852; c41c97b0: effd975e and c41c97b0; 78690dae: 58ee255e and 78690dae; 009e0163: 482c65ea and 009e0163.
`probe.sh` adds `typed-stats` to `pipeline.rs` in a detached worktree under `tmp/` (removed after the run), sets `RILL_M5_PROBE_VERBOSE=1`
(the probe prints nothing otherwise) and keeps one `target-probe/` for all revisions.
