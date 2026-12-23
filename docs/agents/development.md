# Toolchain development

1. Read the [development guide](../development.md) for source ownership and the current scaffold limits. Locate task definitions and tool pins in `mise.toml`; use `mise tasks ls` to discover entry points.
2. Use mise for tool selection and task execution, Cargo for Rust dependencies and uv for Python dependencies. Treat lock updates as intentional changes. Keep the compiler and IDE analysis independent of native LLVM installation.
3. Full test suites and full validation gates run only in CI. On a development machine, run targeted checks: the repository's normal commands, scoped to the files you implement, test or review. Targeted is a scope, not a list of tasks. Run the same tasks and tools that CI runs, but narrow what they cover:

   - One test by name: `mise exec -- cargo test --locked --no-default-features -p compiler -p compiler-tests <test_name>`.
   - One test file: `mise exec -- cargo test --locked --no-default-features -p compiler-tests --test m1`. Add `-- <test_name>` to select a test in it.
   - One M5 test or module: `mise run test:m5 -- <filter>`, for example `mise run test:m5 -- scoped_jobs`; it runs the M5 binary without LLVM at two test threads, and a filter after `--` selects tests by name. The same run by hand: `mise exec -- cargo test --locked --no-default-features -p compiler-tests --test m5 -- <filter> --test-threads=2`. `mise run test:m5:caps` replays the published fixed caps (the `legacy_caps` filter).
   - One test binary many times: `mise run test:repeat -- <package>:<test binary> <runs> <threads>`, for example `mise run test:repeat -- rill-runtime:harness 150 27`. The target is the cargo package and the file under its `tests/`. It builds the binary once, runs it `<runs>` times at `--test-threads <threads>` with `TMPDIR` inside `target/`, prints a line per failed run (naming the log under `target/repeat/` that keeps its output) and a final count, and exits with the number of failed runs, at most 255. A ticket that adds a shared fixture to a test binary (a build, a lock, a `OnceLock`) reports one repeat run of that target at a high thread count.
   - The MIR digest guard: `mise run test:m5 -- legacy_mir` compares the ownership output over the `legacy-caps` fixtures with `crates/compiler-tests/tests/m5/legacy-mir.tsv` and names the fixture, mode and root that changed. A refactor ticket passes it unedited; a ticket that means to change the emitted MIR regenerates the file with `RILL_BLESS_MIR=1 mise run test:m5 -- legacy_mir` and commits it. The digests embed standard-library byte spans, so any stdlib edit, a comment included, re-blesses application digest rows as well as `standard` rows (chief of staff's ruling of 2026-12-02 on `ri-ot3pb.5`; `ri-qlh.80`).
   - Measure source in both load modes: `mise run probe:m5 -- <sources file>` reads `=== name` sections (the `IMPORTS` block of `tests/m5.rs` is prepended) and prints typed and graph completion, the typed and the graph work/entries/depth, each root's completion and blocker, findings and the Copy or Move of each whole-value use.
   - The same probe at another revision, in a detached worktree with its own `CARGO_TARGET_DIR`, removed on exit: `tools/probe_at.sh <rev> <sources file>` (the revision must contain the probe); `tools/probe_at.sh --test <filter> <rev> <test file>` runs a test file from your working tree at that revision in re-pin report mode and prints each recorded measurement (test, ordinal, measured triple, outcome), so a parent cap is read from the parent.
   - One crate: `-p <crate>` on `cargo test`, `cargo clippy` and `cargo fmt`, for example `mise exec -- cargo clippy --locked --no-default-features -p compiler --all-targets -- -D warnings` and `mise exec -- cargo fmt -p compiler -- --check`; the compiler's integration tests are the package `compiler-tests`, so a compiler change is linted with `-p compiler -p compiler-tests`.
   - The cli crate's unit tests with the `llvm` feature: `mise run test:cli-unit` runs `cargo test -p cli --bins`, the unit tests under `src/` and none of the files under `tests/`, and needs `LLVM_SYS_231_PREFIX` (`mise run setup:llvm`). `mise run test` builds the cli crate without that feature, so a `#[test]` in a module gated on it (`compile`, `native_libs`, `sink`, `standard_streams`) runs only in this task, which the Native job runs right after the LLVM backend smoke. `mise run test:cli-integration` runs the files under `tests/` with the same feature, every target of the cli crate except `prototypes` (that is `mise run test:prototypes`) as `--test <name>`; it reads the targets from `cargo metadata`, so a new `tests/<name>.rs` is picked up with no edit to the task, and the Native job runs it right after the cli unit tests.
   - One Rust file's formatting: `mise exec -- rustfmt --check --edition 2024 <file>`.
   - One Python test class or case: from `tools/`, `mise exec -- uv run --project python --locked --no-sync python -m unittest test_infrastructure -k <name>`. `--no-sync` installs nothing, so in a new worktree run `mise exec -- uv sync --project tools/python --locked` once from the repository root first (from `tools/` the project is `python`); without it `test_infrastructure` fails to import `yaml`. `mise run setup` runs the same sync (its `uv sync --project tools/python --locked` step).
   - Re-pins: `mise run repin:report` runs every compiler test in its own process, two at a time (`-- --bin m5 --filter <text> --jobs <n>` narrows and widens it), and writes every moved pin and every failure that is not a pin to `target/repin/report.json`; `mise run repin:count` runs the same pass, writes the same `target/repin/report.json` and prints the counts per family (the `legacy-caps` rows are a family of their own; `unknown` is only what the source does not say), for use before a ticket is briefed. Each stats pin in the report carries the outcome of the run that measured it. A moved pin whose run stopped at `ResourceLimit` is not moved: it is listed as `cap_now_short` with no new value, and an old or parent cap that still gives `ResourceLimit` as `old_caps_giving_resource_limit` (count line `old caps that still give ResourceLimit: N`); the count lines give both. A pin whose completion is not one of `Checked`, `SourceRejected`, `Incomplete` (variant names of the completion enums) or `ResourceLimit` (the outcome `limit.rs` writes for a limited run, which no completion enum has), spelt exactly (a record line without the outcome column counts too), is not moved either, and an unchanged pin of that kind is not dropped: it is listed under the `unknown_completion` key, the count lines give `unknown completion: N`, and apply refuses it. An old or parent cap that is below the measured cost on some axis is a failure with status `old-cap-moved`, listed with the failures that are not pins, and apply refuses it, unless it is a cap passed to the analysis (the record of `limit::measured`; the records of `assert_stats` and `assert_triple` are exact pins, and a changed one named old or parent stays a failure, an unchanged one is not inspected) at or above the measured cost on all three axes: that cap still holds and is information, listed under the `old_caps_above_cost` key, with the count line `old caps above the new cost that still hold: N` and each test and key named (apply refuses it too). A test that failed after recording a pin is marked `more_pins_may_follow` and counted, because its later pins were not measured. Report and count print a cluster table, one line `N rows moved by exactly (work, entries, depth)` per distinct (new - old) triple of the moved pins, and each moved pin has a key `<bin>::<test>#<ordinal>`. `mise run repin:apply` rewrites the numeric pins of that report and commits nothing; with neither option it applies nothing and prints the cluster table, and it applies a moved pin only when it is named: `-- --cluster=<dw>,<de>,<dd>` (a cluster of the table; repeatable) or `-- --residual <bin>::<test>#<ordinal>` (a key of the report; repeatable). It refuses an unnamed pin, a cap now short, outcome changes, old caps, `legacy-caps.tsv` rows (edit them by hand) and any literal it cannot find uniquely, and lists them. The rules for a re-pin are in the [compiler metering standard](compiler-metering.md#re-pin-report-mode-chief-ruling-2-2026-11-25-ri-qlh23).
   - Documentation: `mise run check:docs` takes about a second and has no narrower scope. Run it for any change to Markdown, and on each branch you rewrite. The tracked pre-push hook runs it before every push once `mise run setup` has run. When the push carries a merge commit, the hook also builds every target of the pushed commit (`cargo check --locked --no-default-features --workspace --all-targets`; about a second warm, about a minute cold), in place when that commit is `HEAD` and the working tree is clean and otherwise in a detached worktree under `target/`, with `TMPDIR` under `target/` and `CARGO_TARGET_DIR` as the caller set it.
   - Hosted CI for a commit: `mise run ci:head -- <sha>` (default: the current branch head on origin) prints one line per job of `Test: Scaffold checks` and `Test: Native acceptance` (latest attempt, plus earlier attempts that did not succeed): conclusion, duration, steps run, tests passed, FAILED and panicked counts, the cap, digest, `check:comments` and `check:docs` results and the Native totals, with a job that ran no step marked `not acquired`, then a verdict line (green for that run, red with the step, no result, running); logs are cached under `target/ci-head/<sha>/`, and `-- <sha> --compare <other>` lists the passed test names added and removed against another commit.
   - Probe a source through the real `rill` of `main` or of a pull request head, without building it: a push to `main` uploads the prefix that `mise run build:prototypes` stages, and so does a pull request run whose head is a branch `integration/**` of this repository (a fork, or any other head, uploads none), one artifact per platform named `rill-prefix-<os>` (`ubuntu-24.04`, `ubuntu-24.04-arm`; the `ci:macos` run of `macos.yml` is a pull request event on the same composite and uploads `rill-prefix-macos-15` and `rill-prefix-macos-15-intel` when its head qualifies), a tarball that keeps `bin/rill` executable, kept 3 days. Dispatched runs upload none, and a prefix runs only on its own platform. The upload comes before the prototype acceptance, so a red head still has its prefix. An empty run list or a download that finds no artifact means the run has not reached the step, the head does not qualify or the 3 days passed: run `mise run build:prototypes` yourself, which stages the same prefix in `target/prototypes/prefix`, and use `target/prototypes/prefix/bin/rill` below. A reviewer gets a built `rill` for an integration head from the artifact of the pull request's newest `native.yml` run on that head, or from a local `mise run build:prototypes` at the reviewed head.

     ```sh
     sha=$(git rev-parse origin/main)
     run=$(gh run list --workflow native.yml --event push --commit "$sha" --json databaseId --jq '.[0].databaseId')
     gh run download "$run" -n rill-prefix-<os> -D target/rill-artifact
     mkdir -p target/rill-prefix && tar -xzf target/rill-artifact/rill-prefix.tar.gz -C target/rill-prefix
     target/rill-prefix/bin/rill check <source file>
     target/rill-prefix/bin/rill run <source file> [<argument>...]
     ```

     For a pull request head, take its head commit and the pull request event: `sha=$(git rev-parse origin/<head branch>)` and `gh run list --workflow native.yml --event pull_request --commit "$sha" ...` (`--workflow macos.yml` for the `ci:macos` run; the newest run is first), then the same `gh run download`, unpack and run.

     `check` on a clean source prints nothing and exits 0, and prints diagnostics on a finding; `run` builds, runs and deletes the program, then exits with its status; both read the standard library and runtime beside the binary, so a source outside the repository works too. `mise run probe:m5` measures the compiler in the tree instead and does not use the artifact.
   - Prototype status table: `mise run status:prototypes` regenerates `crates/compiler-tests/tests/m5/prototype-status.tsv` through the public pipeline; commit it with the change that moved it, because `prototype_status::committed_table_matches_the_pipeline` fails when it differs.

   Run `mise run check:ci` when you change workflows, and select other product checks by the changed component; for compiler analysis that spends work, entries or depth, follow the [compiler metering standard](compiler-metering.md). Run heavy provisioning or experiments only through their explicit profiles after reviewing the prerequisites. Implementers hand back after targeted checks. The merger tracks integration PR jobs; the planner owns baseline and promotion. Resolve a PR conflict before relying on hosted checks. A dispatch cannot replace a missing PR result.

4. Report each check's actual scope and result. Write gate logs to `~/.t3/evidence/rill/<bead-id>/`, not `/tmp`. A source that reproduces a review finding is a committed test, not evidence. Keep unavailable product checks nonzero until real implementations and suites replace them. Scaffold compilation, Python/model checks and an LLVM C-API smoke do not establish Rill execution or complete client acceptance.

   From M6 on the tests are the evidence. Write no per-ticket evidence file, no ledger note and no prose list of tests or caps. Keep only what a test cannot hold:

   - A cap that moves has its new pin and, beside it, an assertion that the old cap gives `ResourceLimit`; the old numbers, new numbers and reason go in the commit message ([metering rule 11](compiler-metering.md#11-cap-changes)).
   - What the ticket did not establish, an exception and its reason go in one comment on the ticket's bead headed `Not established`, and in the handoff. A later milestone finds them there. Nothing goes in a milestone record for this.
   - A milestone's row-to-test map is generated, not written by hand. A matrix is a Markdown table whose first cell is a row id such as `O1`, `K3` or `C12`. Name a test, or the file or directory that holds it, after its row: the id in lower case with its number padded to two digits, then an underscore (`o01_shifted_point_checks`, `k03_forms.rs`). `python tools/row_tests.py map` prints the map; `python tools/row_tests.py check` fails on a row with no test, and `mise run check:docs` runs it. A milestone adds its matrix to `MATRICES` in `tools/row_tests.py`, and `check` fails when `MATRICES` is empty. A row that cannot yet have an honest test is listed beside its matrix in `MATRICES` as pending, with its reason: `check` passes it with no test, `map` prints the reason, and `check` fails it once a test exists, so the mark goes with the test. The unit tests are `tools/test_row_tests.py`.
5. Give each worker that runs Cargo in parallel its own `CARGO_TARGET_DIR` inside its worktree, so removing the worktree reclaims the build. Workers sharing one target directory block each other on its lock, and a full disk (2026-11-20) stopped every M5 worker at once.

   At close, run `mise run clean:merged-targets`: it removes `target/` from the linked worktrees whose HEAD is merged into `origin/main` or an `origin/integration/*` branch, skips a `target/` written in the last 60 minutes and prints each path removed with the bytes freed.

6. Know these traps:

   - Run Cargo with `TMPDIR` set to a directory inside your worktree (`mise run test:m5` and `mise run repin:*` do, under `target/`), not the system temp directory. The loader reads every ancestor directory of each path it probes in full, so a system temp directory with thousands of entries (6,860 on 2026-12-02) turned one M5 test from 90 s into 560 s, 410 s of it system time (`ri-qlh.29`).
   - `crates/compiler/build.rs` builds the ownership archive for the target the compiler is built for (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `aarch64-apple-darwin` or `x86_64-apple-darwin`) and fails on any other target. The installed analysis profile is that target only; there is no cross-compilation. `crates/compiler-tests/build.rs` re-exports the values from that build script (the `links = "rill_ownership"` metadata), so the integration tests read the archive and target the library embeds. A test names it with `env!("RILL_ANALYSIS_TARGET")`, never a literal triple, and a test that needs a target with no profile uses `x86_64-pc-windows-msvc`. No suite is gated by platform, and `mise run check:m5` fails a platform whose M5 binary lists no tests. Check the candidate with `gh pr checks <n>`; a single workflow run covers only one platform pair.
   - A digest or pin blessed on macOS can fail on Linux, and a local macOS run does not show it. On 2026-11-24 sixteen scoped-join `legacy_mir` rows differed on both Linux jobs because the rendering held the macOS `/private` temp prefix (`ri-qlh.5.1`, fixed by city bead `ci-7yus`). Reproduce on Linux before you bless or push a digest: `ci-7yus` ran a Linux aarch64 container under OrbStack (start it with `orbctl start`), built from `ubuntu:24.04` with `build-essential`, `git`, `python3`, `curl`, `pkg-config` and rustup at the pinned toolchain, and reproduced the failure in about 15 seconds after the first build. Its Dockerfile is `~/.t3/evidence/rill/ci-7yus/docker/Dockerfile`; the `docker run` command was not recorded.
   - Open one draft PR from `integration/<slug>` to `main` before dispatching tickets. Integration CI runs on the PR, not a second push event. The merger registers both automatic Linux runs for the PR head. Ignore superseded runs; a cancelled job is not success.
   - Before promotion, verify the exact reviewed tip and all four Linux jobs. Mark ready, then apply `ci:macos` to run the four jobs in `Test: macOS verification`. A label left on the PR does not re-trigger after a push. Revalidate the new revision before removing and reapplying the label. Wait for all eight checks and the owner's merge.
   - Pushes to `main` and manual workflow dispatches run Linux only. Dispatched `native.yml` also checks the unavailable product gates.
   - A test that stages a copy of its own binary or of `CARGO_BIN_EXE_*` and spawns it uses `rill-test-support` (`crates/test-support`): `stage_executable`, `stage_current_exe`, `spawn_staged`, `run_staged`. `stage_executable` clones or copies on macOS and hard-links elsewhere, and a child that the host kills is not run again. A raw `fs::copy`, `fs::hard_link` or `symlink` of an executable fails `mise run check:staged-executables`.
   - `gc bd create --body-file` needs an absolute path.
   - `gc bd ready` hides the children of a blocked parent.

7. Name an owner for each layer a feature ticket crosses: loader, typed, ownership, monomorphization, backend layout and lowering, runtime, CLI and the acceptance test. A planner's coverage table names the test behind every done cell, so no cell is filled by inference (chief on `ri-qlh.22.35`, 2026-12-02; the table on `ri-qlh.22` is the example).

Completion requires passing applicable implemented checks and an explicit list of unavailable or unrun acceptance gates. Release/support claims require every supported profile, not a successful skip or a configured CI matrix. Preserve prototype sources and recorded experiment evidence unless the task expressly changes them.

## The macOS VM fallback

The two arm64 jobs of `Test: macOS verification` run on hosted `macos-15`
runners. When one of them is not acquired by a hosted runner — the job ends
cancelled with no steps and GitHub annotates a runner-capacity problem — the
owner's Mac can cover it as a manual fallback. Use it only after that: a
maintainer applies the `ci:macos-local` label, which routes the two arm64
jobs to the `rill-vm-arm64` self-hosted label with a matrix of `macos-15`
only, and then start one host-script run per job:

```sh
python3 tools/macos_vm.py --run <run-id> --job <job-id>
```

The script refuses to start unless the queued job is this repository's, still
queued and labelled for the runner; the host is within its limits — load,
free memory, free disk and no other running VM; the numbers live in
`tools/macos_vm.py`; and the repository's fork-approval policy requires approval for all outside
collaborators — the strictest setting, which makes a fork's jobs wait for a
maintainer's approval before they run. It clones the `rill-macos-base`
image, mints a just-in-time runner named after the VM and passes the job's
configuration to the guest on stdin. Afterwards it cleans up whatever the
outcome: no report can skip a step — a closed terminal mutes the warnings
and the exit status stays the one the outcome earned — and a failed stop,
delete or deregistration is reported with its detail and makes the run
fail; the deregistration report names the runner id and the command that
removes it. The runner
decodes the configuration and writes its entries — the credential included —
into its directory in the guest; they last until the VM is deleted. It reads
the admin credential from `~/.config/rill/macos-vm-fallback.token` (chmod
600; never inside the repository, never passed into the guest and never
printed).

The pull request records which runner produced each arm64 result: the
`ci:macos-local` run is expected to list `rill-vm-arm64` for both jobs and
the `ci:macos` run `macos-15`, on the run page — predicted from the
workflow's own expressions, which their tests cover; no labelled run has
happened yet, so neither listing has been observed. The maintainer also
writes it into the pull request description. `ci:macos-local` covers the
arm64 rows only — the Intel job still needs `ci:macos`.

What the script cannot prevent: a job queued after its last scan can still
reach the runner; jobs behind `needs` that are not listed yet cannot be
scanned; an approved fork run can still target the runner label — the policy
makes a fork's jobs wait for approval, it does not bind the runner to the
verified job; and after SIGKILL or a host crash no cleanup runs at all: the
VM and the registration survive, and a stale clone stays on disk until it is
deleted by hand. While a busy runner holds work it does not attribute, an
unattributed job may run in the VM for the 30 s grace plus one 5 s poll and
any requests in flight; each request gives up after the 10 s socket timeout,
which bounds what is in flight, not a request's total, and the stop and
delete that follow a verdict take as long as the VM answers, up to their
timeouts. The grace runs on the clock, so a GitHub that stops answering
cannot hold the VM past it. Separately, when GitHub answers nothing about
the run or the runner for 60 s, the attempt ends and the VM is deleted. The
watch loop reads the run's jobs and the runner every 5 s. A job concluded
before any runner took it — cancelled, say — ends the attempt at once, and
a runner online and idle past 120 s without taking anything of the run ends
it too.

A registration GitHub refuses to drop outlives the script: on a deadline
stop, a limit stop or an interrupt the busy-runner report leaves it behind.
The owner then waits for the runner's job to end, checks whether the runner
is still listed — `gh api repos/Reilley64/rill/actions/runners` — and
removes it with the `gh api -X DELETE repos/Reilley64/rill/actions/runners/<id>`
command the script printed. GitHub also removes such runners by itself, per
its documentation: a just-in-time runner is single-use — it may run one job
and is then automatically removed from the repository, and one that never
runs a job is automatically removed
(https://github.blog/changelog/2023-06-02-github-actions-just-in-time-self-hosted-runners,
https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/remove-runners);
a runner that has connected is removed after 14 days without connecting
again, an ephemeral one after 1 day (the same page). A runner whose VM was
deleted therefore does not stay registered for good — but the exact point
at which GitHub removes one whose job was cut short is not spelled out,
and the 422 answering a DELETE of a busy runner has only been seen against
faked GitHub, not observed on a real run.

Cost per use, measured by the prototype that decided this fallback, for both
jobs one after the other inside a Tart VM capped at 4 cores and 8 GB on the
owner's Mac: about 7.5 minutes of wall time per use and 8 GiB of host memory
held from boot to shutdown, plus the base image's disk once — about 25 GB as
built here. The measurement went through `tart exec` on the prototype's own
image, not through this fallback. The guest runs `cargo fetch --locked`
before the checks until the cold-download defect is fixed, because a cold
check fails when cargo downloads crates in the same run.

The base image is built once on the owner's Mac from Apple's own restore
file, by a documented command:

```sh
tools/macos-image/build-base-image.sh
```

It verifies the pinned UniversalMac_15.6.1 restore IPSW (sha256 recorded in
the script), then builds `rill-macos-base` with Packer and the Tart plugin:
macOS 15.6.1, the Command Line Tools 16.4 line hosted macOS carries, the
Tart guest agent v0.16.0 and the GitHub Actions runner v2.339.1, with SIP on
and nothing registered at build time. Command Line Tools are the one artifact
pinned by label and version rather than by digest, because Apple's
`softwareupdate` supplies them; the build records the installed package
version and fails unless it is 16.4. The hosted runner the prototype
measured ran 15.8.3; the guest is 15.6.1. The script refuses to start above
host load 6, under 25% free memory, or under the free disk this build adds
(37 GB, plus 17 when the IPSW must be downloaded and 25 when the image is
absent — 79 GB for a first build on a fresh host), or with another VM
running, and the watcher stops the build at load 12, 37 GB free, no output
for 20 minutes, or the 240-minute `BUILD_TIMEOUT`. It deletes the IPSW
when the build succeeds and verifies any re-download against the recorded
sha256. Running it again replaces the image; a failed or stopped build
deletes the half-built VM, so a failure leaves no image and the next run
rebuilds from scratch. A signal to the build script (INT, TERM or HUP) is
forwarded to the watcher and ends Packer and the half-built VM with it;
`kill -9` cannot be trapped and leaves the watcher, Packer and any
half-built VM running — that path is untested. Remove what it leaves:

```sh
pkill -f watch-run.py
~/.cache/rill-macos-vm-fallback/tart.app/Contents/MacOS/tart stop rill-macos-base
~/.cache/rill-macos-vm-fallback/tart.app/Contents/MacOS/tart delete rill-macos-base
```

## Comment check

[Comments in Rust and Rill code](comments.md) holds the policy. `mise run check:comments` enforces it, and `mise run check` and CI run it. It runs `python tools/check_comments.py --tree`: it reads every tracked `.rs` file in the repository and every `stdlib/**/*.rill` file, and every untracked one of either that git does not ignore, and refuses each comment, new or old, unless it fits one of the forms in the policy. There is no baseline and no allow-list. `python tools/check_comments.py` without `--tree` checks only the comments added or changed since the merge base with `origin/main`, or with `--base <commit>`.

The check reads a doc comment as a contract only when it sits on a `pub` item, on a variant of a `pub enum` or on a member of a `pub trait`, or when it is a `//!` on a crate root or a `pub mod`. It does not know whether a `pub` item is reachable from outside the crate.
