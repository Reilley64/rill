# Compiler metering standard

Apply this page to every diff under `crates/compiler/src/analysis/` and every test that measures work, entries or depth. Authors follow it while writing; Standards reviewers walk the rules against the diff and cite the rule number. Each rule states what it asks, why, and how it is held: a named test, type or lint that refuses the code, or the word **guidance**, where nothing fails automatically and review carries it.

Vocabulary: a **cap** is one `(work, entries, depth)` limit in `AnalysisLimits`; the default budget is 4,000,000 work, 200,000 entries and depth 64. **Exact** is the cap equal to the measured statistics; **one short** lowers one axis by one.

From M6 on the tests are the evidence: a ticket writes no evidence file, no ledger note and no prose list of tests or caps — what a test cannot hold goes in one `Not established` comment on the ticket's bead ([development guide](development.md) item 4). The probes and the cost report measure both installed load modes; they measure analysis, not Rill execution.

## What measures cost

- **The cost report.** `mise run cost:measure` measures every corpus program — the prototypes and the fixture programs of `tests/cost/` — in both load modes through the probe, outside any test, and writes `target/cost/cost.tsv`. `mise run cost:report` compares a revision with the head and prints one row per program and analysis — `load`, `typed` and `graph`, plus the compilability rule's `compilable` and `testable` — whose outcome or figures moved, with old and new. It runs in CI (`check.yml`) and writes its report to the job summary and an artifact of the run. It fails the step when an unlisted head row is over 75% of the default budget on any axis or has the outcome `ResourceLimit`, or when a program has no answer at the head; a cost change alone and a load refused for the source do not fail. `tools/cost-exceptions.tsv` lists, each with a reason, the rows that may sit above the margin; a listed row back within the limit is reported so the list can shrink. [development.md](development.md) item 3 states the tasks' full interface.
- **The boundary tests.** They store no number: each measures a cost at run time, then runs the exact cap and one-short caps. `crates/compiler-tests/tests/m5/boundaries.rs` holds one test for each of the nine analysis entry points it reaches — the exact cap finishes with the same report as the default run, and one short on an axis gives the limited variant; its two compilability tests cover work and entries. Beside them, unit tests hold the limits of a plain `load` and of `validate_inputs` (`crates/compiler/src/loader/filesystem.rs`) and of the compilability rule on a typed report with no receipt — work and entries on both `ProgramAnalysis::compilability` and `ProgramAnalysis::test_compilability` (`crates/compiler/src/analysis/compilable.rs`) — and `m2` holds the parse limits: `a_failed_lookahead_keeps_the_work_it_spent` at the work cap and `a_nested_source_parses_at_its_nesting_cap_and_one_short_is_a_limit` at the nesting cap.
- **The sweep.** `m5/limit_sweep.rs::at_every_cap_a_source_gives_the_limited_variant_or_the_exact_caps_report` runs every work cap, every entries cap and every depth cap from 0 to the exact cost — the other two axes held exact — at each of the fourteen analysis entry points over a fixed set of sources, including the ones no boundary test reaches: `ConversionReport::bodies`, `analyze_declaration_types`, `check_declarations`, `check_scalars` and `check_data`. It asserts that every cap below the exact cost on an axis gives the limited variant, and that a run that finishes fits its cap on all three axes and equals the exact cap's report.

## What these checks cannot see

- The cost report names the program, not the function. Two functions of one program moving by opposite amounts cancel; a cost only a single-function query pays does not show; and a program's total can move by less than the sum of its functions when the graph query stops doing work for one of them, the report then showing the true figure. An unexplained fall needs an explanation as much as a rise, since a check that stops running looks like a saving.
- A boundary test cannot see a charge paid to another budget (rule 12): it measures the statistics the run returns and runs one short of that, so a charge that goes elsewhere is missing from both figures. A growth test for the walk it covers catches such a charge; the cost report can show a fall in a corpus program but does not fail on one.

## 1. Screen before you charge

A new proof path decides eligibility from facts already paid for, before its first `budget.step`, `budget.reserve`, `charge_key` or allocation: a rejection that pays first spends budget on work no program keeps. A single read of a fact M4 published, per node (`NodeId`) or per declaration (ordinal), is prepaid and costs nothing; a loop over a fact's contents is still charged per element.

- **Enforced by:** guidance. Avoid obviously wasted work; nothing enforces unit-level equality. Review reads the diff for a charge before the last early return that rejects an unsupported shape.

## 2. Every new admission keeps its neighbours' outcomes

Admitting a shape adds work to the shapes next to it. The diff asserts the outcome and blocker of the nearest unsupported siblings — the grouped, scoped and loop-wrapped forms of the admitted shape — so a new path that moves a sibling into a different outcome or blocker fails them.

- **Enforced by:** guidance. The cost report shows a sibling's cost only when a corpus program carries that shape.

## 3. Charge keyed lookups

A `BTreeMap` probe costs one comparison per halving and each comparison can read the whole key. A key that contains a `ModuleKey.path` is charged by path length times probes through `charge_key` (`ownership/graph.rs`); a fixed-width key needs `budget.step(1)`.

- **Enforced by:** the type system and a lint. The wrappers (`PathMap`, `PathSet` in `loader/keyed.rs`) are the only way to probe a map whose key holds a `ModuleKey.path`; `ModuleKey` and `DeclarationId` implement no `Ord`, so rustc refuses a raw `BTreeMap` or `BTreeSet` keyed by a path, and `clippy.toml` disallows `compare_declarations`, so an `Ord` newtype cannot rebuild one; each call site that must reproduce the derived order across modules carries `#[expect(clippy::disallowed_methods, reason = ...)]`. Growth tests hold that a longer module path costs more work: `m4_8_scoped_join_caps::a_serial_pair_join_pays_for_the_module_path` and `m4_8_callable_once::a_once_wrapper_body_pays_for_the_module_path`.
- **Guidance:** the `step(1)` for a fixed-width key. `crates/compiler/src/loader/keyed.rs` holds what a single map probe and insert charge; what has no test is that the named analysis sites make those charges — the env bridges are charged by key, a field read through a reference pays its local probe, a list reference parameter pays its insert and the counter's local reads are charged — and the cost report shows one of them only when a corpus program's total moves, and it does not say which charge moved.

## 4. Reserve before you allocate

Storage is spent twice: as entries and as work. A vector, state clone or temporary reserves its size before it is built, so a limit stops the query before memory grows.

- **Enforced by:** `state_cache_failed_reservation_does_not_insert_pc` (`crates/compiler/src/analysis/ownership/flow.rs`), which fails when the state cache inserts a PC whose reserve failed. The rest of the rule is guidance: review reads the diff for a `budget.reserve(n)` before each new allocation, with `n` covering it. Two reserves of this kind have no test of their own — the reference pair's per-slot reserve and the call-result equality's scratch reserve: the cost report shows a change to one only when a corpus program's total moves, and does not say which charge moved. A record split across parallel vectors that grow only together, through one function, is covered by one reserve per record: the ownership slot table's `Slots::push` is the only way to add a slot's local and its type entry, so the caller's reserve covers both. As guidance: a record whose parts can allocate on their own needs its own reserve; the one-reserve ruling for parallel vectors does not cover it.

## 5. Transparent groups are transparent

`((x))`, `(item)` and `((gate))?` mean what `x`, `item` and `gate?` mean. Grouped forms keep the receipt, add no uses and no operations, and charge written depth once per layer: grouping adds no meaning, though it does add work.

- **Enforced by:** the grouped variants in `crates/compiler-tests/tests/m5/grouped_operands.rs`, such as `a_grouped_propagated_operand_is_deeper_than_its_bare_form_and_adds_no_uses`: each groups its operand at 0 to 2 layers and asserts that every row keeps the bare form's completion, blocker (compared with parentheses stripped) and operations, and that the rows marked `ladder: true` add exactly one depth per layer.
- **Guidance:** every new rule that matches an expression or a pattern has a grouped variant in its tests; the depth is checked before descent, which no test shows.

## 6. Dead or infeasible code grants nothing

Ownership does not analyse structurally unreachable code — after `panic`, after `return`, after `break` or `continue`, after an `if`/`else` whose branches all return, and after a literal `while (true)` with no break targeting it: its findings are not reported, the region is not lowered, and it stamps no source, opens no storage and supplies no evidence. A branch dead only by a constant condition is analysed: its findings are reported and its moves count against later code, so live code gets only what holds on every edge. Typed and result-use analysis check both kinds, which stay infeasible for them: they supply no evidence and hide no `R0103`. Ownership never skips a region that typed flow considers reachable. Only a feasible edge counts.

- **Enforced by:** in `crates/compiler-tests/tests/m5/dead_regions.rs` and `crates/compiler-tests/tests/m5/constant_branches.rs`:
  - the structural kind: `dead_regions::ownership_does_not_analyse_a_region_no_feasible_edge_reaches` (no findings, every root Checked, no MIR in the region) and `constant_branches::only_the_token_true_with_no_break_makes_the_code_after_a_loop_unanalysed` (the literal `while (true)` case);
  - the constant-dead kind: `constant_branches::ownership_reports_a_use_after_move_in_a_branch_only_a_constant_condition_makes_dead`, `constant_branches::a_move_in_a_constant_dead_branch_counts_against_a_later_use_on_the_live_path` (its moves count against later code) and `constant_branches::a_constant_dead_branch_grants_nothing_to_live_code` (a re-initialisation inside one does not revive a moved value);
  - typed and result-use analysis: `dead_regions::dead_code_after_a_panic_hides_no_unused_result` and `dead_regions::dead_code_in_a_constant_dead_branch_hides_no_unused_result` (neither hides an `R0103`), `dead_regions::a_typed_error_in_a_region_no_edge_reaches_still_rejects` (a typed error after `panic` still rejects) and `constant_branches::ownership_never_skips_a_region_typed_flow_considers_reachable`, which fails when ownership skips a region typed flow considers reachable. No cited test holds the evidence clause on its own.
- **Guidance:** a test of dead code has a dead variant and a feasible control of the same shape.

## 7. A cached determination is keyed by its premises

A determination reused across revisits is valid only while every premise it used still matches: inputs, capture origins, assumptions, intermediate groups and output agreement. When one changes, drop the entry.

- **Enforced by:** guidance for the general rule — a diff lists each touched cache's premises and its key or invalidation names every one. Tests change a premise between two uses and fail on a stale reuse: `rfc_cases::list_contents::r1_the_storing_call_is_a_premise_of_the_state` rejects when the state a slot holds changes between two stores through it, and `tuples::tuple_call_invalidation_does_not_reuse_a_stale_boolean_for_result_use` rejects when a call writes the element a later condition reads. Each holds one premise, not the rule.
- **Guidance:** each premise of a new or touched cache has a test that changes it between two uses.

## 8. Incomplete, ResourceLimit and SourceRejected are three outcomes

`Incomplete` means a supported analysis reached an unsupported shape. `ResourceLimit` means a cap ran out. `SourceRejected` means the source carries a finding. An assertion that accepts "not `Checked`" hides a swap between them.

- **Enforced by:** the type and the sweep. A run that ran out of budget returns `Run::ResourceLimit`, a variant that publishes no finding, no verdict that cites one, no MIR and no receipt ([ADR 0029](../adr/0029-limited-analysis-values-are-a-separate-variant.md)); the sweep above fails when a cap below the exact cost finishes or a finished run differs from the exact cap's report.
- **Guidance:** every assertion names the expected outcome — an `Incomplete` names its `blocked_at`, a `SourceRejected` names its finding, and a `ResourceLimit` assertion matches `Run::ResourceLimit` through the `assert_*_limit` helpers of `crates/compiler-tests/tests/support/limit.rs`, or by matching the variant directly where no helper exists.

## 9. Tests assert the whole sequence

"A drop exists" or "at least one" establishes neither order nor exactly-once. A cleanup, delivery or ordering test asserts the full ordered list of actions, with each action and its place in one list.

- **Enforced by:** guidance. The example is `assert_whole_cleanup` of `crates/compiler-tests/tests/m5.rs`, which compares one ordered vector of `(kind, place)` pairs.

## 10. A review finding closes with a committed test

A reviewer's finding is closed only by a test in the repository that fails without the fix; a probe in `/tmp` or a worker's summary does not close it. A finding about a family of forms closes with a test over the family, and a sentence about all forms names the test that sweeps them.

- **Enforced by:** guidance, checked on the diff: each fix commit adds or edits a test, reverting only the source change fails that test, and the commit message names the finding or its bead.

## 11. Cap changes

Dropped: tests store no caps, so there is no cap change to record. The number stays so citations to it resolve.

## 12. Who pays

Work is charged to the caller's budget: work that no limit pays for is a way past the budget, which is what the limits are for. A new sub-budget takes the caller's limits and what is already spent, and writes back before any return — including the error paths. A walk whose states can multiply gets a growth test.

- **Enforced by:** `cancellation::each_live_condition_multiplies_the_path_walk_cost_the_caller_pays` (`crates/compiler-tests/tests/m5/cancellation.rs`), which measures the same function at 8, 9 and 10 live conditions and fails when the second step does not multiply the first, in work and entries: the path walk's states can double per live condition, so a charge paid to a fresh budget flattens the growth. No general check refuses a second budget; the sub-budget rule is guidance, and a boundary test cannot see the fault (see above).

## Dated exemptions

### Tail-call eligibility walk (chief ruling on `ri-qlh.185`, 2026-12-29)

The tail-call eligibility rule (`is_self_tail_call` in
`crates/compiler/src/analysis/ownership/tail_calls.rs`) walks the MIR blocks
after each unbridged call to decide whether the call can become a tail call.
`tail_call_blocks` (`crates/codegen-llvm/src/lower.rs`) runs the rule for
every reachable call without a bridge, in any function.

The rule's clauses run in order from the cheapest, and each later input is
taken only when every earlier clause held:

1. The owed-nothing walk starts at the call and moves forward through `Goto`
   and `Return` terminators, accepting only `Copy`, `Move`, `Export` of the
   call's own result, `Cleanup` that only ends storage and a block with no
   operation. It is the only clause every unbridged call reaches. Cost:
   proportional to the number of blocks after the call until a `Return` or a
   refused operation.
2. A call that owes nothing has its target resolved: the target reads each
   argument's type through the slot index, one lookup per argument, builds
   the call's substitution, and compares the resolved instance with the
   current one. A call to another instance stops there.
3. A call to the same instance has its arguments looked at: each argument's
   slot type is read once, and an argument whose type can hold a reference
   (a reference, a nominal, a tuple holding one, a type the slot index does
   not carry, or a type that does not resolve) is traced into the borrow
   walk; the others are dropped.
4. The borrow walk answers each traced place from the function's definition
   index: a place borrows storage of this activation when a recorded
   definition borrows or is an unlisted producer, when a definition leads to
   such a place, or when nothing defines it and it is not one of the
   function's parameters. The index (`Definitions::collect` in the same
   file) scans every block of the function once and records each definition:
   a copy, move or reborrow source, a borrow, a static borrow, a value the
   operation builds (an initialization, scalar arithmetic or comparison, a
   variant built without a payload), an install's incoming value, a variant's
   payload (a taken payload follows its operand), or a call or dereference
   result, which borrows only when the read type can hold a reference, answered
   structurally from the layout with a visited set of whole types for recursive
   types. A `TestVariant` reads a tag through its path and defines no place. It
   seeds the borrowing
   roots — every definition that borrows, and every source that is neither
   defined nor a parameter — and propagates along the copy edges with a
   worklist. The index is built on the first call site that reaches this
   clause and shared over the function's call sites; answering an argument is
   a lookup.
   `the_definitions_index_is_scanned_once_per_function`
   (`crates/compiler/src/analysis/ownership/tail_calls/tests.rs`) fails when
   the scan grows with the traced shapes or a query rescans, and
   `a_function_with_several_self_calls_builds_one_index`
   (`crates/codegen-llvm/tests/tail_index.rs`) fails when the call sites of
   one function build more than one index.

`tail_call_blocks` builds the slot index (`mir.slot_index()`) once per
function and hands it to the target resolution and the argument filter; the
cost is one `BTreeMap` build over the function's slot types. This is the
index of this walk; `callees` builds its own, separately. The definition
index is separate and lazy, as clause 4 says.

The rule decides no admission: it returns `true` or `false`, or the error of
the target's resolution, and the lowering acts on the answer. The analysis
limits bound the size of the function, so the walk's cost is bounded by the
function's block count and slot count.

No other code under `crates/compiler/src/analysis/` is covered by this
exemption.
