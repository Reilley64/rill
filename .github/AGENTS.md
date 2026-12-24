# GitHub automation

This guide owns CI/CD terminology and YAML layout under `.github/`.
The root `AGENTS.md` still applies.

## CDF naming and grouping

Use the CD Foundation's [Pipeline Terminology](https://github.com/cdfoundation/sig-interoperability/blob/main/docs/pipelines-terminology.md) as reference terminology.
It is unfinished guidance, not a normative standard.
The prefixes and formatting below are project conventions.

Workflow and job display names use `Stage: Description`.
Choose stages by the work performed.

| Stage | Meaning |
| --- | --- |
| Build | Compile or assemble software, documentation or generated configuration. |
| Test | Test, scan or verify software and project rules. |
| Release | Package, version, sign or publish artifacts and release records. |
| Deploy | Change an external environment and verify deployment. |
| Operations | Monitor deployed assets. |

Step display names use `Type: Description`.
Use these distinctions:

- Source retrieves repository contents.
- Setup prepares tools, dependencies, caches, credentials or workspace inputs.
- Build compiles software or renders configuration.
- Test runs a test suite. Scan performs non-test verification, including linting.
- Policy enforces project rules.
- Package creates a distributable artifact. Tag applies a version label. Computing a tag string alone is Setup.
- Publish uploads artifacts or records.
- Deploy applies infrastructure or updates service configuration. Verify Deployment checks the rollout.
- Run covers automation spanning several types. Release is a stage, not a step type.

Use combined prefixes when one action spans categories.
Examples include `Build and release` for a job and `Build, package and publish` for an image action.
Separate jobs when execution gates or permissions differ.
Separate Setup and Deploy commands into steps when they share a runner and working directory.
Keep dependency order driven by execution needs, not the stage list.
Consult the linked CDF definitions for additional step types.

## YAML layout

- Use two-space indentation and double-quote display names containing `:`.
- Order workflow blocks as name, triggers (`on`), permissions, concurrency, `env` and jobs. Separate top-level blocks and jobs with one blank line.
- Group job name, dependencies (`needs`), condition (`if`), runner and timeout first. Follow with strategy, permissions, outputs, environment, `env`/`defaults`, then steps. Separate these groups with one blank line. Omit absent groups.
- Begin steps with name, then optional `id` and condition (`if`). Keep action `uses` beside its `with` inputs.
- Put shell, working directory and environment before a shell step's `run`. Preserve other keys beside the behavior they configure.
- Separate steps with one blank line. Keep explanatory comments directly above their step or setting.
- Expand multiple job dependencies as a block sequence. Short trigger filters may use inline lists, such as `branches: [main]`.
- Use `|` for multi-command scripts and `>-` for a single folded command. Preserve command order, expressions and quoting semantics.

## Rill tools and gates

Use mise for tools and task execution, Cargo for Rust dependencies and uv for Python dependencies.
Keep tool versions and action revisions pinned.
Use explicit runner-local Cargo and Rustup homes before mise installs tools.
These homes keep nested mise commands on the same Rustup provider.

Keep scaffold checks LLVM-free.
Preserve unavailable product gates and their nonzero exits until real implementations replace them.
A scaffold build or LLVM smoke does not establish Rill execution or target support.
Use the [development guide](../docs/development.md) for task scope and prerequisites.

## Pull request titles

A pull request is squash-merged under its title, so `pr-title.yml` (`Test: Pull request title`) refuses a title that is not a conventional commit, `type(scope)!: description`. The scope and the `!` are optional, and the description is non-empty with no leading or trailing space. Run `python3 tools/check_pr_title.py` with the title in `TITLE`; it reads the title from the environment, and the workflow passes it through `env:`, never `${{ }}` in `run:`.

Accepted types: `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`.

These are the Conventional Commits types this repository uses, by the owner's delegated ruling; `merge` is not one, because `main` is squash-only and no pull request title is a merge. Add a type to `TYPES` in `tools/check_pr_title.py` and to this list together.

## The macOS labels

`ci:macos` runs the four `Test: macOS verification` jobs on hosted runners;
it is the only label that starts the workflow, and only a maintainer applies
it to a pull request; no agent does. When a hosted arm64 job is not acquired,
the fallback re-runs the failed jobs of that run with the repository variable
`MACOS_ARM64_FALLBACK` set to `local`: each re-run arm64 job then asks for
the `rill-vm-arm64` self-hosted label — a throwaway macOS VM on the owner's
Mac, run by hand with the unmodified upstream
[tart-gh-runner](https://github.com/aremesco/tart-gh-runner/tree/4e3fa417e9fdcbc75af0b4366e2fad1b46440018)
tool — and its result is expected to replace the cancelled one in the same
run (predicted: not yet observed with this routing). The VM rows also require
the pull request's head repository to be this repository, but the runner
itself takes any queued job in this repository asking for its labels — a
branch's workflow can ask for the label with no approval, an approved fork
run releases the fork's own workflow files, queued jobs are taken in arrival
order, and the runner also carries the default labels `self-hosted`, `macOS`
and `ARM64` (predicted from the tool's source) — so start it only when the
intended jobs are the only ones queued for the label, and approve no fork run
while it is up. See the macOS VM fallback
section of [development.md](../docs/agents/development.md). The workflow's
own expressions are covered by `MacosVmFallbackTests` in
`tools/test_infrastructure.py`.

## Changes and verification

Check required GitHub status contexts before changing job display names.
Keep every required context: the jobs of `check.yml` and `native.yml` on Ubuntu x64 and ARM64 for PR updates, those of a separate `macos.yml` on Apple Silicon and Intel for a fresh `ci:macos` label, and the title check `Test: Pull request title`, a required context beside them. Both paths use the suites in `.github/actions/`. Keep the label event out of the automatic workflows. Integration branches get one automatic matrix through the PR, never a duplicate push run. Only main pushes write and prune caches. Verify the event contract with `WorkflowTriggerTests` and `WorkflowMatrixTests` in `tools/test_infrastructure.py`.
Report unavailable configuration checks rather than assuming they are clear.

For formatting-only edits, compare parsed YAML before and after.
Use a parser that preserves GitHub's `on` key and expression strings.
Completion requires identical values and sequence order.
Verify every intentional value change separately, including names.
For structural edits, verify dependencies, output references, event conditions, permissions and execution gates.

Run `mise run check:ci` for workflow changes. Full suites and gates run only in CI; follow step 3 of the [toolchain development guide](../docs/agents/development.md) for local scope.
Run `git diff --check` before completion.
Use the pinned Actionlint task instead of installing a separate copy.
Verify runner-label or action-metadata diagnostics against their definitions before applying narrow filters.
Report filtered diagnostics, disabled shell checks and commands that failed or were unavailable.
