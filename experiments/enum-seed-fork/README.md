# Enum seed fork (ci-uysta, ri-qlh.191.7). Throwaway: never merge.

Question: can typed Result-use analysis leave out the per-variant parameter seed fork where
an enum carries nothing, with no program changing its verdict, and does the fact sheet's
table then finish?

Run (from the worktree root; prints verdicts, work and entries):

    mise run probe:m5 -- experiments/enum-seed-fork/item3.txt

`limits.txt` holds other sequence shapes; nested patterns in it still reach the limit.

Commits above 97b50512: A (no fork), R (infer the last variant), B (join after a match),
then the reference exclusion in A's predicate. The patch is in
`crates/compiler/src/analysis/typed/result_use*`.

Verdict sweep over generated programs: `python3 gen.py` in an empty directory, then
`python3 run.py <rill prefix> <out.tsv> p` per build and `python3 diff.py a.tsv b.tsv`.

Report and figures: bead ci-uysta and ~/.t3/evidence/rill/ci-uysta/.
