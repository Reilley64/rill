# How compiler projects keep CI time down, and what fits Rill

Inspected 2026-11-30 and 2026-12-01 UTC for city bead `ci-qzk1`. Rill state is `origin/integration/m6-1-hello` at `f340e4f7`. This is research input, not a decision: several recommendations need a ruling from the chief of staff or the owner, and each says so.

Each upstream file is cited at the commit that last changed it, with that commit's date. Local measurements were taken on an 8-core Apple M3, not on a hosted runner, and are marked as such. Raw files, logs and scripts are in `~/.t3/evidence/rill/ci-qzk1/`.

## Answer

1. Every large project surveyed splits its tests by cost: a short set per pull request, the full platform matrix once per merge (Rust, Go) or once per day (Roc). None of them gets a full four-platform native run on every push for free. The small projects that do run every platform per push (Zig, Inko) own their runners.
2. Caching does not help Rill's slow job, and upstream sources say why: `Swatinem/rust-cache` deliberately does not cache workspace crates, and Rust uses sccache only for LLVM's C++. Rill's cost is its own `compiler` crate, which changes on most commits.
3. The largest saving found needs no change to what is required on `main`. The 75,000 lines of M5 test code are compiled at `opt-level = 1` because they belong to the `compiler` package. Compiled at level 0 the M5 test binary built in 10 s here, against 141 s at level 1. On the `macos-15-intel` Scaffold job that build is about 8 of 13.7 minutes.

## Rill today

Two workflows, `check.yml` (Scaffold) and `native.yml` (Native), each run four jobs on `ubuntu-24.04`, `ubuntu-24.04-arm`, `macos-15` and `macos-15-intel`, on every pull request and on pushes to `main` and `integration/**`. Neither has a `concurrency` block. The ruleset `main: linear history and required checks active` requires all eight job contexts and does not require branches to be up to date (`gh api repos/Reilley64/rill/rulesets/28050263`, read 2026-12-01). The repository is public and owned by a user account, not an organization (`gh api repos/Reilley64/rill`: `owner.type` is `User`).

Measured times are from beads `ri-qlh.22.16` and `ri-qlh.22.28`. The Intel Scaffold job takes 713 to 888 s with the cache (11.9 to 14.8 minutes); its `mise run check` step takes 631 to 825 s. The Intel Native job takes 368 s warm and 744 s cold after `ri-qlh.22.28`.

### What the Intel Scaffold log shows

The brief says the compiler crate is compiled three times, by clippy, `test` and `check:m5`. The warm log that `ci-snet` saved (`~/.t3/evidence/rill/ci-snet/intel-check-warm-binaries.txt`; its check step took 824 s, which matches warm run 46440235591 in the bead) does not show three compilations. The three Cargo tasks start together and queue on the build-directory lock:

| Clock (UTC) | Event | Elapsed |
| --- | --- | ---: |
| 14:34:17 | `check:m5` starts compiling `compiler` and the `m5` test binary | |
| 14:42:43 | `check:m5` finishes: `Finished test profile in 8m 26s` | 506 s |
| 14:42:43 | `test` gets the lock and compiles the other test binaries | |
| 14:44:54 | `test` finishes compiling | 131 s |
| 14:44:54 | `check:rust` (clippy) gets the lock and starts `compiler` | |
| 14:45:32 | clippy finishes; its `11m 04s` is mostly waiting for the lock | 38 s |
| 14:44:54 to 14:48:00 | tests run; `m5` takes 119 s of this | 186 s |

So the step is one 506 s build of the library plus the `m5` test binary, 131 s for the remaining test binaries, 38 s of clippy and about 3 minutes of test execution. `test` reuses what `check:m5` built. Clippy is a check build and is cheap. Sharing one build between clippy and tests can save at most about 40 s on Intel.

### Local measurements of the build

`cargo test --locked --no-default-features -p compiler --no-run --timings`, `CARGO_INCREMENTAL=0`, clean target directory, 8-core M3, Rust 1.98.0:

| Configuration | Wall | Sum of unit times | `m5` test binary | `target` size |
| --- | ---: | ---: | ---: | ---: |
| As committed (`compiler` at `opt-level = 1`, full debug info) | 217 s | 431 s | 141 s | 721 MB |
| `profile.dev.package.compiler.opt-level=0` | 51 s | 114 s | 28 s | not measured |
| As committed plus `debug = "line-tables-only"` | 173 s | 324 s | 133 s | 480 MB |

A probe package outside the workspace, with the library at `opt-level = 1` and `tests/m5.rs` built as its own test target at level 0, compiled the `m5` test binary in 10.1 s. Both the probe binary and the committed-configuration binary ran at the same rate here (157 tests in 300 s against 190 in 400 s, both cut off by a timer). The local run is dominated by system time in spawned processes (347 s system against 102 s user), so it says little about run time on a hosted runner. The probe was deleted and nothing from it is committed.

Not measured: any of these on `macos-15-intel`. The Intel figures below are estimates scaled from the log above.

## What other projects do

### Rust (`rust-lang/rust`)

- **Per pull request**: a subset "that should catch common issues", about 40 minutes, all on Linux. **Per merge**: the full `auto` set, "tens of CI jobs", "~2 hours for a full run", run by bors on a merge commit before `main` moves. **On request**: `@bors try` with `try-job:` patterns runs chosen `auto` or `optional` jobs. [rustc-dev-guide `tests/ci.md` at `ed64975edf`, 2026-10-31](https://github.com/rust-lang/rust/blob/ed64975edf/src/doc/rustc-dev-guide/src/tests/ci.md)
- The `pr` list has eleven jobs, on `ubuntu-24.04` and `ubuntu-24.04-arm`. No macOS or Windows job runs per pull request. [`jobs.yml` at `65f2c77910`, 2026-11-10](https://github.com/rust-lang/rust/blob/65f2c77910/src/ci/github-actions/jobs.yml)
- **Merge queue**: bors tests one merge commit at a time, so "the maximum number of PRs we can merge in a day is around ~10". **Batching**: a team member builds a "rollup" of low-risk pull requests by hand, tested as one. [`tests/ci.md`](https://github.com/rust-lang/rust/blob/ed64975edf/src/doc/rustc-dev-guide/src/tests/ci.md)
- **Tiering**: tier 1 means "automated testing ensures that each tier 1 target builds and passes tests after each change"; tier 2 means "guaranteed to build", "automated tests are not always run". [`platform-support.md` at `b4b3518e53`, 2026-11-17](https://github.com/rust-lang/rust/blob/b4b3518e53/src/doc/rustc/src/platform-support.md)
- **Intel macOS is tier 2**. `x86_64-apple-darwin` is listed under "Tier 2 with Host Tools" ([`platform-support/apple-darwin.md`](https://github.com/rust-lang/rust/blob/b4b3518e53/src/doc/rustc/src/platform-support/apple-darwin.md)). [RFC 3841](https://github.com/rust-lang/rfcs/blob/master/text/3841-demote-x86_64-apple-darwin.md) (opened 2025-07-23) demoted it because free Intel macOS runners were being discontinued and "there is no known long-term replacement". In `jobs.yml` the only Intel macOS job is `dist-x86_64-apple`, a cross-build on the arm64 `macos-15` runner with no test run.
- **Caching**: sccache with an S3 bucket caches "the intermediate LLVM artifacts", that is C and C++; Docker images are cached in a registry. Neither caches the compiler's own Rust crates. [`tests/ci.md`, "Caching"](https://github.com/rust-lang/rust/blob/ed64975edf/src/doc/rustc-dev-guide/src/tests/ci.md)
- **Sharding**: the aarch64 and Apple suites are split into two jobs (`test-aarch64-gnu-llvm-22-1` and `-2`, `test-aarch64-apple-1` and `-2`). [`jobs.yml`](https://github.com/rust-lang/rust/blob/65f2c77910/src/ci/github-actions/jobs.yml)
- **Runners**: hosted `ubuntu-24.04` and `macos-15` for most jobs, a paid `windows-2025-8core-32gb` larger runner, and self-managed EC2 runners for dist jobs, with prices listed in the bors configuration ($0.39 to $2.59 per hour). [`rust-bors.toml` at `af2d4bc7bd`, 2026-08-31](https://github.com/rust-lang/rust/blob/af2d4bc7bd/rust-bors.toml)
- **Cancellation**: a push to a branch cancels that branch's running workflow. [`ci.yml` at `33e724d989`, 2026-11-30](https://github.com/rust-lang/rust/blob/33e724d989/.github/workflows/ci.yml)

### Go

- "TryBots only run things that are fast and elastically provisioned", "sharding out test execution widely so the TryBots complete in 5-10 minutes". Slow or scarce builders are opt-in "SlowBots", chosen per change, blocking or advisory. [Go wiki `SlowBots.md` at `397c9ce48c`, 2026-07-02](https://github.com/golang/wiki/blob/397c9ce48c/SlowBots.md)
- The builder configuration computes presubmit membership: a builder runs before submit only if its host is not capacity-constrained, not slow, and the port is first class. Every macOS host, `darwin-amd64` and `darwin-arm64`, is in `GOOGLE_LOW_CAPACITY_HOSTS`, so macOS runs after submit by default although both are first-class ports. [`main.star` on branch `luci-config` of `golang/build` at `f0b810bd51`, 2026-11-26, lines 249 to 263 and 2164 to 2169](https://github.com/golang/build/blob/f0b810bd51/main.star)
- The guarantee for first-class ports is about what happens after a break, not a pre-merge gate: "A change that breaks a first class port must be fixed or rolled back", and "broken builds block releases". [Go wiki `PortingPolicy.md` at `b4e5bc30e9`, 2026-04-22](https://github.com/golang/wiki/blob/b4e5bc30e9/PortingPolicy.md)

### Swift

- Testing is started by a comment from someone with commit access (`@swift-ci Please test`), not by every push. The macOS check is "Swift Test macOS Platform (arm64)". Intel macOS has a separate opt-in trigger that cross-compiles: "macOS platform (Cross-Compile Intel) | @swift-ci Please test macOS cross-compile x86_64". The project runs its own Jenkins at ci.swift.org. [`docs/ContinuousIntegration.md` at `ffb507bea5`, 2026-11-07](https://github.com/swiftlang/swift/blob/ffb507bea5/docs/ContinuousIntegration.md)
- Not read: the Jenkins job definitions, which are not in the repository. The file's "ci.swift.org bots" section is "FIXME: FILL ME IN!".

### Zig

- Zig moved to Codeberg; the GitHub repository's description is "Moved to Codeberg". One Forgejo workflow runs 32 jobs, a debug and a release job for each of 16 targets, on every pull request and push to `master`, all on `self-hosted` runners, with timeouts from 120 to 480 minutes. A new push to a pull request cancels the older run. There is no `x86_64-macos` job; macOS is `aarch64-macos` only. [`.forgejo/workflows/ci.yaml` at `50b0bef728`, 2026-11-29](https://codeberg.org/ziglang/zig/src/commit/50b0bef728/.forgejo/workflows/ci.yaml)
- LLVM is a prebuilt tarball downloaded once to the runner (`zig+llvm+lld+clang-<target>-<version>`), and the scripts point the Zig caches at the workspace "because they won't actually help other CI runs". [`ci/x86_64-linux-debug.sh` and `ci/aarch64-macos-release.sh` on `master`, fetched 2026-11-30](https://codeberg.org/ziglang/zig/src/branch/master/ci)

### Roc

- **Changed paths**: a `check-changes` job classifies the pull request's files against an allowlist of docs-only paths. "An allowlist of what is safe to skip fails safe: a new code path, script, or config file runs the lanes until someone decides it doesn't need them." The heavy lanes are skipped with job-level `if:`, and one `finish` job, "the only required check", fails unless every lane ended with exactly the expected result. [`ci_manager.yml` at `0aef4c7ed3`, 2026-11-20](https://github.com/roc-lang/roc/blob/0aef4c7ed3/.github/workflows/ci_manager.yml)
- **Scarce runners last**: "macOS and Windows runners are the scarce ones: their lanes wait for the quick `static-checks` to pass and are skipped on draft PRs". [same file](https://github.com/roc-lang/roc/blob/0aef4c7ed3/.github/workflows/ci_manager.yml)
- **Build once, shard the tests**: one build job per OS uploads artifacts; 5 Linux, 4 macOS and 6 Windows shard jobs download them and run a named part of the suite. [same file, and `.github/actions/minici-build/action.yml`](https://github.com/roc-lang/roc/blob/0aef4c7ed3/.github/workflows/ci_manager.yml)
- **Intel macOS is nightly only**. `macos-15-intel` appears in `ci_zig.yml`, which `nightly_gate.yml` runs once a day on `main`; on success it fast-forwards a `nightly` branch to the tested commit. Per pull request, macOS is `macos-15` (arm64) only. [`ci_zig.yml` at `b118345c71`, 2026-11-20](https://github.com/roc-lang/roc/blob/b118345c71/.github/workflows/ci_zig.yml), [`nightly_gate.yml` at `6925fab841`, 2026-09-24](https://github.com/roc-lang/roc/blob/6925fab841/.github/workflows/nightly_gate.yml)
- The nightly comment records "~900 macOS runner-minutes" and that "macOS concurrency is the scarce shared resource". [`nightly_gate.yml`](https://github.com/roc-lang/roc/blob/6925fab841/.github/workflows/nightly_gate.yml)

### Gleam (Rust)

- One workflow tests seven targets on every pull request, including `macos-15-intel` natively, with a 30-minute timeout. Linux musl and aarch64 are cross-compiled with `cross`; the aarch64 Linux jobs build but skip integration tests ("Cannot run aarch64 binaries on x86_64"). [`ci.yaml` at `57cdd77037`, 2026-11-03](https://github.com/gleam-lang/gleam/blob/57cdd77037/.github/workflows/ci.yaml)
- The workflow sets `CARGO_INCREMENTAL: 0`, `CARGO_PROFILE_DEV_DEBUG: 0` and `CARGO_PROFILE_TEST_DEBUG: 0`, uses `Swatinem/rust-cache` keyed by target, ignores `CHANGELOG.md` and `docs/**` on pull requests, and cancels the older run of a branch. Clippy runs once, on Linux only, in a job that also builds the binary and uploads it for a downstream job. [same file](https://github.com/gleam-lang/gleam/blob/57cdd77037/.github/workflows/ci.yaml)
- Gleam has no LLVM dependency, so its Intel job does not carry Rill's link and smoke costs.

### Smaller Rust compilers on LLVM

- **Inko** (Rust, LLVM through inkwell) runs on its own Forgejo runners (`home-linux-amd64`, `netcup-linux-amd64`, `home-macos-arm64`, FreeBSD hosts), with LLVM baked into container images. Each job caches `~/.cargo` and `target` under a key of the target name plus `hashFiles('Cargo.lock', 'rust-toolchain.toml')`, the same shape as Rill's key. Jobs have 15-minute timeouts. There is no Intel macOS job. [`.forgejo/workflows/tests.yml` at `d4797cda6d`, 2026-11-16](https://github.com/inko-lang/inko/blob/d4797cda6d/.forgejo/workflows/tests.yml)
- **Solang** (Rust, LLVM through inkwell) tests per pull request on Linux only, inside a container image that holds LLVM (`ghcr.io/hyperledger/solang-llvm:ci-7`), on a custom runner label (`solang-ubuntu-latest`). macOS and Windows binaries are built only on pushes to `main`, with LLVM downloaded from the project's own release assets, as Rill does. The file still names `macos-13` runners, which GitHub has retired; I did not check whether that workflow still passes. [`test.yml` and `build_binaries.yml` at `5582fb7b48`, 2026-05-10](https://github.com/hyperledger-solang/solang/blob/5582fb7b48/.github/workflows/test.yml)

### rust-analyzer (Rust, no LLVM)

Read as a reference for a large Rust workspace on hosted runners. It triggers on `merge_group`, uses `cargo nextest run`, runs clippy once on Linux, filters TypeScript jobs by path with `dorny/paths-filter`, and has its `Swatinem/rust-cache` steps commented out. Its `Cargo.toml` sets `debug = 1` for the dev profile and raises `opt-level` to 3 for seven named dependencies with the comment "These speed up local tests". [`ci.yaml` at `039c1985e0`, 2026-11-23](https://github.com/rust-lang/rust-analyzer/blob/039c1985e0/.github/workflows/ci.yaml), [`Cargo.toml` at `04aba1f6c4`, 2026-11-23](https://github.com/rust-lang/rust-analyzer/blob/04aba1f6c4/Cargo.toml)

## GitHub's rules that bound the options

All from docs.github.com, fetched 2026-11-30.

- **Standard runners** are "free and unlimited on public repositories". For public repositories `macos-15-intel` has 4 CPUs and 14 GB; `macos-15` has 3 (M1) CPUs and 7 GB; both Ubuntu labels have 4 CPUs and 16 GB. The beads call the Intel runner a 3-core machine; GitHub's table says 4. [GitHub-hosted runners reference](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
- **Concurrency**: the Free and Pro plans allow 20 and 40 concurrent jobs but only 5 concurrent macOS jobs. One Rill commit starts 4 macOS jobs, so two commits in flight queue. [Actions limits](https://docs.github.com/en/actions/reference/limits)
- **Intel runners end**: `macos-15-intel` "will be available from now until August 2027. This will be the last available x86_64 image from Actions, and after that date the x86_64 architecture will not be supported on GitHub Actions." [actions/runner-images issue 13045, 2025-09-19](https://github.com/actions/runner-images/issues/13045)
- **Larger runners** "are not free for public repositories" and "are only available for organizations and enterprises using the GitHub Team or GitHub Enterprise Cloud plans". The Intel one is `macos-15-large`, 12 cores and 30 GB, at $0.077 per minute; the arm64 one is `macos-15-xlarge`, 5 cores (M2), at $0.102 per minute. Linux 8-core is $0.022 (x64) or $0.014 (arm64) per minute. [Actions runner pricing](https://docs.github.com/en/billing/reference/actions-runner-pricing), [Larger runners reference](https://docs.github.com/en/actions/reference/runners/larger-runners)
- **Self-hosted runners** "should almost never be used for public repositories on GitHub, because any user can open pull requests against the repository and compromise the environment". [Secure use reference](https://docs.github.com/en/actions/reference/security/secure-use)
- **Merge queues** "are available in any public repository owned by an organization". Workflows must add the `merge_group` trigger. "Merge limits do not combine `merge_group` builds": each queued pull request still gets its own run, on top of the base and the entries ahead of it. [Managing a merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue)
- **Skipping a required check**: a workflow skipped by a path filter leaves its checks "Pending" and blocks merging; a job skipped by a conditional "reports Success". [Troubleshooting required status checks](https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/collaborating-on-repositories-with-code-quality-features/troubleshooting-required-status-checks)
- **Cache**: 10 GB per repository by default, entries unused for 7 days are removed, eviction is by last access. A run can restore caches from its own branch, the default branch and, on a pull request, the base branch. A cache saved by a pull request run is scoped to that pull request. The limit can be raised in settings and usage above 10 GB is billed. [Dependency caching reference](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching)

## Tools

- **`Swatinem/rust-cache`** "only caches the dependencies of a crate". "The workspace crates themselves are not cached since doing so is generally not effective", and it sets `CARGO_INCREMENTAL=0`. It has `save-if` to save only from chosen branches. [README at `c8037a86dd`, 2026-10-23](https://github.com/Swatinem/rust-cache/blob/c8037a86dd/README.md) Rill's hand-written scheme already does what this action does, and caches workspace crates too; `ci-kyqm` measured that a stale entry is no faster than a cold run on Intel.
- **sccache** cannot cache "crates that invoke the system linker", which includes every `bin` and every test executable, and a changed source file changes the key of its crate and of every crate that depends on it. Its GitHub Actions backend stores into the same 10 GB cache. [`docs/Rust.md` at `6f6e3905cd`, 2026-11-20](https://github.com/mozilla/sccache/blob/6f6e3905cd/docs/Rust.md), [`docs/GHA.md` at `bdbab18e87`, 2026-06-18](https://github.com/mozilla/sccache/blob/bdbab18e87/docs/GHA.md)
- **cargo-nextest** can build once and run elsewhere (`cargo nextest archive`, then run from the archive on a machine with the same source checked out) and can split a run with `--partition slice:m/n`. It does not run doctests; those need `cargo test --doc`. [`archiving.md` at `674f8a2713`, 2026-08-17](https://github.com/nextest-rs/nextest/blob/674f8a2713/site/src/docs/ci-features/archiving.md), [`partitioning.md` at `6125e19df9`, 2026-02-13](https://github.com/nextest-rs/nextest/blob/6125e19df9/site/src/docs/ci-features/partitioning.md), [`running.md`](https://github.com/nextest-rs/nextest/blob/main/site/src/docs/running.md)
- **Cargo profiles**: `cargo test` uses the `test` profile, which inherits `dev`. "The selected profile applies to all Cargo targets, including library, binary, example, test, and benchmark", and an override is per package (`[profile.dev.package.foo]`). So a package's integration tests always get the package's `opt-level`; only a separate package can differ. `debug = "line-tables-only"` "generates the minimal amount of debug info for backtraces with filename/line number info". [Cargo book `profiles.md` at `90f71f21d3`, 2026-11-25](https://github.com/rust-lang/cargo/blob/90f71f21d3/doc/book/src/reference/profiles.md)
- **Rosetta**: the arm64 macOS 15 runner image installs Rosetta (`install-rosetta.sh` is in the build list of `macOS-15.arm64.anka.pkr.hcl` at `8b8c516342`, 2026-10-30, [actions/runner-images](https://github.com/actions/runner-images/blob/8b8c516342/images/macos/templates/macOS-15.arm64.anka.pkr.hcl)). An x86-64 toolchain and its tests can therefore run on `macos-15`. RFC 3841's timeline says Rosetta 2 "will be mostly removed" in 2027.

## The topics in the brief, one by one

| Topic | What the sources do | Fit for Rill now |
| --- | --- | --- |
| Tiering platforms | Rust, Go and Roc run macOS, or Intel macOS, only at merge, after submit or nightly | Fits, but changes what is required on `main`: recommendation 5 |
| Merge queue and batching | Rust's bors queue and rollups; GitHub's queue | Not available: the repository is user-owned. Recommendation 6 |
| Build caching | Dependencies only (rust-cache); C++ only (Rust's sccache) | Already done. No further saving: the cost is the workspace's own crate |
| One build for clippy and tests | Gleam and rust-analyzer run clippy once, on Linux | Saves at most 40 s on Intel. Not worth a change by itself |
| Archive and reuse test binaries | Roc builds once per OS and shards; nextest archives | Costs more macOS jobs against a limit of 5, and execution is 3 of 13.7 minutes. Not now |
| Test partitioning | Rust splits suites in two; Go and Roc shard widely | Same as above. Revisit when test execution, not compilation, dominates |
| Skipping by changed paths | Roc's fail-safe allowlist with one required `finish` job; Gleam's `paths-ignore` | Fits Scaffold in the form `native.yml` already uses: recommendation 4 |
| Cross-compile or emulate | Rust and Swift cross-build Intel macOS and do not test it per change | `build.rs` refuses a cross target. Rosetta on `macos-15` is possible and unmeasured: recommendation 7 |
| Self-hosted or larger runners | Rust pays for both; Zig and Inko own all runners | Larger runners need an organization and a paid plan; self-hosted is unsafe on a public repository: recommendation 8 |
| Dev-profile optimisation | rust-analyzer optimises seven hot dependencies; Gleam turns debug info off in CI | Recommendations 1 and 2 |

## Recommendations, ranked

Savings are against the Intel Scaffold job (713 to 888 s) unless stated. None is measured on a hosted runner.

### 1. Compile the compiler's integration tests at `opt-level` 0

- **What changes**: move `crates/compiler/tests/` into its own workspace package (for example `crates/compiler-tests`) that depends on `compiler`. `[profile.dev.package.compiler] opt-level = 1` then covers the library only, which is what makes the analysis fast; the test code compiles unoptimized. The tests read `RILL_ANALYSIS_TARGET` and `RILL_OWNERSHIP_ARCHIVE` with `env!`, which `crates/compiler/build.rs` sets for the `compiler` package only, so the library must export them or the new package needs its own build script. `mise.toml` tasks, `tools/row_tests.py` paths and `docs/agents/development.md` name the old paths.
- **Expected saving**: the `m5` test binary went from 141 s to 10 s locally, and the other 29 test binaries from 7 to 14 s each to about 2 s. On Intel the `check:m5` build is 506 s, of which the library is perhaps 150 s; the rest of the test build is 131 s. Estimate: 5 to 7 minutes off the 13.7-minute step, on every platform in proportion, and the same on developer machines.
- **Cost and risk**: a source move touching every test path. Test execution might slow down if hot code is generic and instantiated in the test crate; the local run showed the same rate, but that run was not CPU-bound. Verify with one dispatched Scaffold run before merging. Does not weaken the gate: the same tests run on the same four platforms.
- **Owner decision**: none. It is a source change, so it needs a ticket; this research is read-only.

### 2. Reduce debug info in CI builds

- **What changes**: set `CARGO_PROFILE_DEV_DEBUG` and `CARGO_PROFILE_TEST_DEBUG` to `line-tables-only` in both workflows' `env`. Gleam sets both to `0`; rust-analyzer uses `debug = 1`.
- **Expected saving**: locally 217 s to 173 s wall (20%) and 431 s to 324 s of compile work (25%) for the test build, and 721 MB to 480 MB of target directory. On Intel, about 2 minutes before recommendation 1 and less after it. The cache entry also shrinks, which shortens restore and save.
- **Cost and risk**: backtraces keep file and line but debuggers lose variables, in CI only. `ci-snet` rejected this for the 70 MB it saved in the cache; it did not measure build time. Does not weaken the gate.
- **Owner decision**: none.

### 3. Cancel the superseded run of a pull request

- **What changes**: add a `concurrency` group keyed by workflow and pull request number, with `cancel-in-progress` true only for `pull_request` events (Zig's expression does exactly this). Pushes to `main` and `integration/**` are never cancelled.
- **Expected saving**: no run gets faster. A pushed fix stops the previous commit's 4 macOS jobs, which matters against the limit of 5 concurrent macOS jobs. The beads record a `macos-15` job that never got a runner.
- **Cost and risk**: Rill's rule is that a cancelled run is no result and is rerun. A run cancelled because a newer commit replaced it needs no rerun; `docs/agents/development.md` should say so. Does not weaken the gate: the head commit still needs all eight contexts.
- **Owner decision**: none; the chief may want to rule on the wording of the cancelled-run rule.

### 4. Skip the Cargo steps of Scaffold when no code path changed

- **What changes**: give `check.yml` the scope step `native.yml` already has. The job always runs and always reports; on a pull request that touches only an allowlist of documentation paths it runs `check:docs`, `check:comments`, `check:tools`, `check:fixtures` and `check:ci` and skips clippy, `test`, `check:m5` and the scaffold build. Follow Roc: list what is safe to skip, so an unknown path runs everything.
- **Expected saving**: the whole 12 to 15 minutes on Intel, and 4 hosted jobs' build time, for such pull requests. Of the last 300 non-merge commits on `integration/m6-1-hello`, 57 change only Markdown outside `crates/` and `tests/`.
- **Cost and risk**: this reverses condition 2 of the chief's ruling of 2026-11-26 on `ri-qlh.22.16` ("with no paths filter, so the suite cannot be skipped where native runs"). Green on a docs-only pull request would mean "no code changed since a commit that passed", not "the suite passed on this commit". Markdown under `crates/compiler/tests/` is test input and must stay out of the allowlist. A push to `main` or `integration/**` should still run everything.
- **Owner decision**: yes, the chief's: it changes what the required contexts prove.

### 5. Decide now what replaces `macos-15-intel`, and whether it runs per pull request

- **What changes**: two separate decisions. (a) GitHub removes the Intel image in August 2027; after that the fourth required platform cannot run on hosted runners at all. (b) Until then, Intel could run on pushes to `integration/**` and `main` only, as Rust, Go and Roc do with their scarce platforms, and not on every pull request.
- **Expected saving**: (b) removes the slowest job from every ticket pull request; the time to a result becomes that of `macos-15` (about 7 minutes for Scaffold in the beads).
- **Cost and risk**: (b) directly weakens "all four platforms green before main" unless Intel stays required on the pull request from `integration/**` to `main`, which the present triggers allow: the integration push run would be the Intel evidence. An Intel-only break would then be found after a ticket merges into integration, not before. Rust accepted exactly this when it demoted the target to tier 2.
- **Owner decision**: yes, the owner's, for both: (a) is a support decision, (b) changes what is required.

### 6. Merge queue: not available without moving the repository

GitHub's merge queue needs an organization-owned repository; Rill is under a user account. A queue would let pull requests run a short set and the queue run all four platforms on the merged result, which is Rust's model, and it closes the gap left by `strict: false` in the ruleset. It does not batch builds: each entry gets its own run. Owner decision: moving the repository to an organization. Not recommended for CI time alone.

### 7. Intel tests under Rosetta on `macos-15`: only as the 2027 fallback

The arm64 image has Rosetta, so an `x86_64-apple-darwin` toolchain can build and test there, and `build.rs` would see a supported target. It would run on 3 M1 cores under translation; I did not measure it, and it tests Rosetta's x86-64, not an Intel processor. Keep it as the candidate answer to decision 5(a). Owner decision: yes, it replaces a native platform with an emulated one.

### 8. Larger or self-hosted runners: not now

`macos-15-large` (12 Intel cores, $0.077 per minute) requires an organization on the Team plan. If the two Intel jobs of a commit took 6 minutes each there, a commit would cost about $0.92; I did not measure how fast they would be. A self-hosted Intel Mac on a public repository is what GitHub's security guide says not to do. Recommendations 1 and 2 should be tried first because they remove the work, as the chief ruled on 2026-11-26. Owner decision: spending and repository ownership.

### Not recommended

- **sccache, or `Swatinem/rust-cache` in place of the current steps**: neither caches what is slow here.
- **nextest archive and sharding**: would add macOS jobs to save part of 3 minutes of execution. Reconsider when execution dominates.
- **A separate clippy job, or clippy on Linux only**: saves about 40 s on Intel; Linux-only clippy would also drop lint coverage of `cfg(target_os = "macos")` code.
- **Dropping `opt-level = 1` for the library**: `ri-qlh.22.16` measured the unoptimized unit tests at 363 s on Intel. Recommendation 1 keeps the fast library and removes the cost.

## What I read and what I could not verify

Read in full or in the cited parts: the Rill files and beads named in the brief with all comments; the `ci-snet` Intel log extracts; every upstream file linked above; the nine GitHub documentation pages linked above.

Not verified:

- Any saving on a hosted runner. All Intel estimates are scaled from one warm log and local builds on different hardware.
- Whether unoptimized test code slows M5 execution on a hosted runner.
- The cause of the high system time in the local M5 run.
- Swift's actual Jenkins configuration, and Go's builder behaviour beyond what `main.star` and the wiki state.
- Whether Solang's and Inko's workflows currently pass; I read configuration, not run history.
- The run durations of any upstream project. Figures such as Rust's "~2 hours" are the projects' own statements.
- The share of Rill's ticket pull requests that are docs-only; the 57 of 300 figure counts commits on the integration branch.
- Speed or correctness of an x86-64 toolchain under Rosetta on `macos-15`.
- The beads' description of the Intel runner as 3-core against GitHub's table saying 4; I did not read a runner's reported core count.
