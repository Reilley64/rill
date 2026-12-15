# Limit-variant probe (ri-qlh.9.3 step 1, city bead ci-gtx50)

Question: before ADR 0029 is implemented, (1) does a loader `ResourceLimit` failure carry findings, and (2) can a finished report hold a part that reads `ResourceLimit`? Read-only probes of `origin/integration/m6-upkeep-2` (`bde86268`). Nothing here is product code.

Run (copy, run, delete; the tests live outside the product build on purpose):

```sh
cp experiments/limit-variant-probe/tests/limit_probe_{loader,reports,goals}.rs experiments/limit-variant-probe/tests/limit_probe_corpus.txt crates/compiler-tests/tests/
cp experiments/limit-variant-probe/tests/limit_probe_graph.rs experiments/limit-variant-probe/tests/limit_probe_s?.txt crates/compiler-tests/tests/
git apply experiments/limit-variant-probe/m5-hook.patch      # adds `mod limit_probe_graph;` to m5.rs
mise exec -- cargo test --locked --no-default-features -p compiler-tests --test limit_probe_loader -- --nocapture
mise exec -- cargo test --locked --no-default-features -p compiler-tests --test limit_probe_reports -- --nocapture
mise exec -- cargo test --locked --no-default-features -p compiler-tests --test limit_probe_goals -- --nocapture   # goal states over 361 scraped test sources
PROBE_OUT=/abs/path/graph.out mise exec -- cargo test --locked --no-default-features -p compiler-tests --test m5 -- limit_probe_graph --nocapture --test-threads=1   # ~3.5 minutes; the child process writes PROBE_OUT, not stdout
```

`evidence/` holds the recorded output of each run.
