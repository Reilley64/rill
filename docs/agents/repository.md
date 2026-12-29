# Repository maintenance

Use the [documentation index](../README.md) to find a document's owner before changing it. Apply `writing-for-agents` to agent instructions and `unslop` to reader-facing prose. Editorial cleanup preserves approved semantics, RFC metadata/checklists and the distinction between expected and observed behavior.

## Artifact locations

- Keep compiler/IDE/LSP/CLI implementation in `crates/`, standard-library source in `stdlib/` and target support in `runtime/`. Follow the [development guide](../development.md) for ownership and status.
- Keep design-example Rill sources and their input/output fixtures in `prototypes/`.
- Put their explanations and case inventories in `docs/prototypes/`.
- Keep runnable backend/provider experiments, local runbooks and recorded artifacts in `experiments/`.
- Keep the corpus programs the cost report measures in `tests/cost/`; they keep their measured bytes, and the directory's `.gitattributes` records the whitespace exemption.
- Keep the base-vs-head comparison corpus in `tests/compare/`: the probe programs under `programs/` from earlier reviews and tasks and the fixed seed rows of `seeds.tsv`, which `tools/compare_gen.py` turns into programs.
- Keep the file-based ui test programs and their saved reports in `tests/ui/`; `mise run test:ui` runs them through the real rill binary.
- Keep the deep-recursion programs the cli tail-call tests build and run at a small stack in `tests/deep/`.
- Put primary-source investigations and experiment summaries in `docs/research/`.
- Keep contracts in `docs/`, decision rationale in `docs/adr/` and proposals in `docs/rfcs/`.

Use full filenames in references. Historical ADR numbers repeat; a number alone is not artifact identity. When adding or consolidating prototypes, follow the [index's chronological numbering rule](../prototypes/README.md#numbering). Keep published identities unless a separate change explicitly renames them.

## Moving artifacts

1. Check the working tree and other worktree/branch ownership. Leave another session's uncommitted files untouched.
2. Record an old-to-new path map. Move complete source/fixture groups without changing their bytes.
3. Repair Markdown links, current reproduction commands, script paths and generated-report templates.
4. Preserve recorded evidence JSON, original command transcripts, source/tool hashes and byte-sensitive fixtures. Historical commands may retain old paths; explain that distinction in the runbook. (2026-11-25: acceptance records were deleted by owner decision; git history at main `6514dcc6` holds them.)
5. Run affected structural/model tests and check links and whitespace. Report which checks ran and which native/Rill checks did not.

A move is complete when every old path is accounted for, current references resolve and preserved artifacts match their recorded bytes. Moving a report does not rerun or upgrade its evidence.

## Branch cleanup

Check merge ancestry and worktree use before deleting local branches. Keep checked-out or unpublished work. Pre-rewrite research histories may have no merge base with main; import the useful report-only commits rather than merging obsolete snapshots. Retain original refs until their history can be retired safely. List remote deletion candidates separately.
