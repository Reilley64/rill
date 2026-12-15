# repin-old-cap-rows (ci-m29gq, ri-qlh.148)

Question: why does `mise run repin:report` list 24 rows of `m4_8_match_boolean_snapshots::installed_boolean_matches` as `old-cap-moved` failures?

Throwaway scripts, no product change:

- `python experiments/repin-old-cap-rows/sweep_m5.py <abs out dir>`: runs `tools/repin.py report` over bin `m5` in chunks (needs `CARGO_TARGET_DIR`, `TMPDIR`, a built `compiler-tests`) and lists every `old-cap-moved` failure; run on main 5631532d it found none.
- `python experiments/repin-old-cap-rows/reclassify.py target/repin/report.json`: splits the `old-cap-moved` failures of a `mise run repin:report -- --bin m4_8_match_boolean_snapshots` report by direction.
