# Pin design: where should exact metering pins live? (bead ci-8u47e)

Feasibility spike plus a replay of history. Branch `prototype/pin-design`, `experiments/pin-design/` (README has every command). Base `a0f110e2`. Nothing outside `experiments/` changed.

**Answer: (b), the baseline delta, is worth adopting for whole-graph and typed pins, but it is not "one row". It collapses re-pins whose cause is a fixed load cost (a standard-library or root addition) from hundreds of rows to about ten. It does almost nothing for re-pins whose cause is a per-use charge. (a) alone changes where rows live, not how many move. Recommend (b) with a pinned baseline row per load set, plus a cluster summary in `repin:apply`.**

## The 19 commits

No retro script holds the list. I rebuilt it: 12 in the build (5fea4852, c41c97b0, 72184191, 009e0163, 1f5f6b87, 37567914, 7e4f8eea, 39dcd55e, d135ba57, 78690dae, b2f64238, 86f824d9) and 7 in the fix pass from 2026-12-08 11:20 (5351956d, 81f0e011, a7722703, 54b32bbc, d7a5cf1b, c7760a1d, a0f110e2). On the retro's unit (deleted test lines) its six big commits sum to 4,192 here (retro: 4,195), and my 19 to 4,762, not 4,986 (-4.5%, in the small commits). Treat the list as reconstructed. M6.0 commits (ri-qlh.3.x) are excluded.

## Replay

`replay.py` reads each commit's test files before and after, aligns the pin triples and keeps those that moved (`logs/replay-table.md`). The retro's six big commits, plus 81f0e011 from the fix pass:

| commit | cause | deleted lines | rows | files | delta clusters | (b), baseline = empty only | (b), one baseline per load set |
|---|---|--:|--:|--:|--:|--:|--:|
| 5fea4852 | std::log, std::panic code | 371 | 371 | 25 | 23 | 181 | 50 |
| c41c97b0 | F2 and append | 363 | 359 | 23 | 23 | 172 | 48 |
| 009e0163 | M6.0 3.6 merge | 376 | 366 | 25 | 79 | 343 | 243 |
| 7e4f8eea | load-on-use | 1,957 | 1,808 | 52 | 129 | 983 | ~1,520 (measured) |
| d135ba57 | std get, first roots | 535 | 450 | 38 | 11 | 219 | ~80 (measured) |
| 78690dae | std error root | 586 | 320 | 25 | 9 | 198 | 10 |
| 81f0e011 (fix pass) | optional-module index | 370 | 363 | 26 | 8 | 77 | ~64 (measured; 9 if two more load classes are baselines) |

The other 12 commits move at most 30 rows each.

**Per design, over the six big commits (3,674 rows, 4,188 deleted lines):**

- **Today.** 3,674 rows over 25 to 52 files per commit; about 2 diff lines per row.
- **(a) snapshot.** Rows to rewrite: 3,674, written by a tool. Hand edits: 0, which `repin:apply` already gives for the pins it reaches. Files: 1 per family (the Rust files stop changing). A reviewer still reads 3,674 rows; they do not shrink.
- **(b) baseline delta.** Rows that move: the baseline rows plus every row the shift does not explain. "Baseline = empty only" and "one baseline per load set" are cluster bounds. The three "(measured)" cells come from probes (next section). Measured: d135ba57 and 81f0e011 fall by a factor of 5 to 6 or more; 7e4f8eea moves 1,808 rows to about 1,520. The cluster bounds suggest the same order of magnitude for 5fea4852, c41c97b0 and 78690dae, and little for 009e0163.
- **Cluster summary (d).** `repin:apply` prints "N rows moved by exactly (dw, de, dd)": 11 clusters for d135ba57, 8 for 81f0e011, 129 for 7e4f8eea, 79 for 009e0163. No storage change needed.

## Is cost additive over a baseline? Measured, not assumed

Eleven real fixtures (from `o15_arithmetic`, `declared_shared`, `o05_field_arithmetic`, `o16_join_order`, `guards/option`, `list_contents`) ran through `probe:m5`, with typed statistics added in a temporary worktree, before and after each change. Baseline = the empty program with the same imports. Logs: `logs/additivity-*.txt`.

| change | family | fixtures whose (fixture - baseline) is unchanged |
|---|---|---|
| d135ba57 (4eca7aa5 to d135ba57) | graph | 10 of 11; `list-escapes` moves +6. Raw rows moved 2,721 / 2,727 / 2,745 by import set. |
| 81f0e011 (baf30b03 to 81f0e011) | typed | 11 of 11. Raw rows moved -94 to -98. |
| 7e4f8eea (d57b7600 to 7e4f8eea) | graph | 9 of 11 (`list-escapes` +10; two fixtures import `std::panic` or `std::routine`, each its own baseline) |
| 7e4f8eea | typed | **1 of 11.** The delta moves +3, +21, +4, +28, +30, +46 with fixture size. |

So a fixed load cost is additive and a per-use charge is not. 7e4f8eea charges per optional-module lookup, so typed pins grow with the number of uses. 009e0163's 79 clusters have the same shape. There a delta pin moves as a plain pin does.

Two traps the measurement found:

1. **Depth is a maximum.** `o16-joined` has graph depth 10 against a baseline depth of 5. Depth pins stay absolute.
2. **The baseline must have the same module path.** A baseline written as `baseline.rill` cost 28 work more than `main.rill` (module paths are charged by length). My first spike run failed on it. A baseline under a different path shifts every row silently.

**Per-root derivation (d) is false.** For `counter`, graph minus baseline is (2,901, 405). `lower_body(counter)` plus `lower_root(expect)` is (7,109, 754). The root query includes the body, so per-root pins do not sum to the graph.

## What each design can no longer detect

- **(a).**
  - Nothing by itself; `shorts()` already derives one-short.
  - If it also derives or rewrites old caps, it loses rules 2 and 11: those are historical absolutes, "measured at the parent". Mutation: an admission spends +40 work before its screen rejects an unsupported sibling; the parent cap is regenerated to the new cost and the guard passes. `repin:apply` refuses old and parent literals today; the generator must too.
  - Blind blessing of a +1 regression inside a 1,800-row rewrite: the same hole `repin:apply` has today.
- **(b).**
  - A shared-path charge moves one baseline row, not N fixture rows; the "reaches every program" signal is gone.
  - **Slip-through, concrete:** a load set with no pinned baseline row. If `guards/*` measured their `std::panic` baseline only at run time, a +24 regression on the `std::panic` load path shifts fixture and baseline together, the delta is unchanged and nothing fails. Every load set needs an absolute pinned row.
  - A change that makes a fixture's own cost depend on std size still moves its delta (the 7e4f8eea case), so it is caught.
- **Today's pins** miss a cost moved from a baseline path to a fixture path with an unchanged total; delta plus a pinned baseline catches it.

## Spike (design b)

Three real tests, rewritten as delta pins (`spike/delta_spike.rs`, pins in `spike/delta-spike-pins.tsv`). They cover the empty-program pin (`load_on_use`), the graph pin and two parent caps (`o15_arithmetic::rfc_counter_caps_include_the_charged_local_reads`) and the typed pin (`declared_shared`). Each asserts measured minus runtime baseline equals the pinned delta and derives exact and one-short caps from it. Runs (`logs/spike-*.txt`):

1. **Tip, unmodified:** 3 passed.
2. **+1 in the fixture's own code** (`SPIKE_O15_EDIT='10i32=100i32'`): `o15-counter typed` fails with `left: (3757, 577, 12)`, `right: (3756, 576, 12)`. That is +1 work and +1 entry, in a fixture whose graph pin does not move, so only the typed delta row sees it.
3. **A real change to shared cost.** Pins taken at 4eca7aa5, run there: 3 passed. Same pins run at d135ba57: only `baseline_rows_are_exact` fails (graph baseline 189,670 / 4,911 against 186,949 / 4,249, which is +2,721 / +662); both fixture tests pass. Today the same change moved 10 rows in those three files.

## Not established

- The (b) numbers for 5fea4852, c41c97b0, 009e0163 and 78690dae are cluster-count estimates. Only d135ba57, 81f0e011 and 7e4f8eea were probed, on 11 fixtures, none with a second app module. `legacy-caps` fixtures (with `checks.rill`) moved -104 / -107 / -113 apart from the main cluster in 81f0e011; I did not probe them.
- 1,143 of 7e4f8eea's 1,808 rows are targeted (`lower_body`, `lower_root`) or digest-like rows that (b) does not touch. 826 of them moved by exactly 16 (122 by 32, 59 by 48), which looks like a per-use charge; I did not find the code.
- The spike covers 3 tests, not the 28 `o15_arithmetic.rs` rows of 7e4f8eea. No full suite, no macOS/Linux comparison, no timing: "30% of time" is the retro's estimate, and I did not measure whether delta pins shorten `repin:report`.

## Recommendation (the owner can accept or refuse)

1. **Accept (b) for whole-graph and typed pins:** a signed delta over the measured baseline, depth absolute, plus one absolute baseline row per load set and module-path shape. Targeted pins and old and parent caps stay as they are.
2. **Keep each delta literal beside its fixture** (rule 11's "one cap, one place", Q2). (a)'s data file is optional and adds nothing to detection.
3. **First, in `repin:apply`:** print the cluster table and refuse rows that are neither a named baseline shift nor listed as residual. It works on today's pins.
4. **Expect little on per-use charges** (7e4f8eea, 009e0163): the reviewer reads the same rows.
5. **Do not** derive whole-graph pins as a sum of per-root pins.

Rerun: `experiments/pin-design/README.md`. Logs: `experiments/pin-design/logs/`.
