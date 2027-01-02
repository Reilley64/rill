# Generated code allocates only through three runtime functions

**Status:** accepted, 2026-11-25 (owner decision). Drafted from Hello World grilling decisions Q33 and Q20, 2026-11-25; the owner decided Q10 that each ABI decision is recorded as an ADR. The standard-library contracts make allocation failure fatal and the RFCs mention an allocator protocol, but nothing named the allocator or how generated code reaches it. The first program that runs builds an owned string with `append`, so slice 1 needs one interface.

## Decision

- Generated code allocates only through three runtime functions: allocate, grow and release. Each takes a size and an alignment (Q33).
- In M6 the runtime backs them with the system allocator (Q33).
- An allocation failure is a panic (Q33). It ends the program as [ADR 0035](0035-panic-ends-the-program-with-status-101.md) says; the standard-library contract that allocation failure is fatal and not a `Result` stands ([ADR 0014](0014-bounded-stacks-proper-tail-calls-and-backend-gates.md) says the same of reservation failure).
- The runtime has a checking allocator behind a hidden, test-only build flag (Q20). At exit it reports live allocations on standard error. Tests assert zero live allocations after a normal exit and a non-zero count after a panic. These are statechart 1's rules R1, R2c and R8 (`experiments/statechart-1-owned-value/`): a value is disposed at most once, each startup value is disposed once when startup completes, and a panic disposes nothing.

## Consequences

- Generated code never calls `malloc`, `free` or any other allocator by name. Swapping the system allocator for the checking one changes the runtime, not the generated code.
- Cleanup becomes observable: a leaked string or a double release is a count the test can read.
- The checking allocator ships in no product build, because the flag is hidden and test-only.
- The runtime is the one place that decides what an allocation failure does.

## Considered options

The ri-qlh record names no rejected alternative for Q33 or Q20. These are what the wording excludes; no source gives the owner's reasons.

- **Generated code calls `malloc`, `realloc` and `free` directly.** A checking allocator would then need interposition, which differs by platform.
- **One allocation entry point with no grow.** Growing an owned string would copy every time.
- **A user-replaceable allocator in M6.** Q33 limits M6 to the system allocator.
- **Live-allocation counts reported only by an external tool such as a platform leak checker.** Q20 puts the check in the runtime, so the same test runs on all four platforms.

## Built in slice 1

Ri-qlh.22.9 chose, as planner rulings and not owner decisions: the hidden build-time option `--check-allocations` of `rill build` and `rill run`, written before the entry and listed in no help text; generated code always defines the one-byte constant `rill_check_allocations` (1 with the option, 0 without), which the runtime reads, so nothing reads an environment variable at run time; and the report, exactly `live allocations: <N>` and a newline on standard error after startup cleanup, or after the panic line. Allocations the runtime makes before startup are not counted. Without the option nothing is counted or written. See [`runtime/README.md`](../../runtime/README.md).

**Note, 2026-11-26 (ri-qlh.22.21).** The checking allocator no longer ships in the product archive, as this ADR's consequence "ships in no product build" requires. `rill-runtime` has a cargo feature `checking` that adds the counting `#[global_allocator]`, the report at exit and the test-support symbol `rill_rt_entry_stack_region`. The installation holds two archives under `lib/rill/runtime/<target>/`, `librill_runtime.a` (no `checking`) and `librill_runtime_checking.a`, and `--check-allocations` selects the second at link time. Generated code no longer defines `rill_check_allocations`: the archive is the only switch, so nothing can disagree with it. The option is parsed like `-o`: `build` takes it before or after the entry, and `run` before the entry, because every argument after the entry belongs to the program. See [`runtime/README.md`](../../runtime/README.md).

## Open

The owner did not decide these. Nothing above decides them.

- The exact parameters of each function, such as whether grow takes the old size, and the C names of all three. The runtime documents its symbols.
- What a zero size does, which alignments are valid, and what size limit counts as failure.
- Whether grow may extend in place, and what release may assume about the pointer's origin.
- Whether the list backing in `runtime/collection` passes through the three functions. Q24 links that crate unchanged, and it allocates through Rust's own allocator. If it does not pass through them, the checking allocator cannot see list allocations, and "zero live allocations" would hold for strings only. Ri-qlh.22.9 answers it for the count: `rill-runtime` installs a global allocator that forwards to the system allocator and counts through the same counter as the three functions.
- Whether a later milestone lets a program choose its allocator.

## Note (2026-12-28): the command line moves to bpaf

The hand-written parser gave way to bpaf (ri-qlh.185.1). `--check-allocations` stays hidden on `rill build` and `rill run` and appears in no help, usage or suggestion text (an error may echo the word the user typed); bpaf parses it before or after the entry for `build`, and for `run` anywhere before the first `--`, because every word after that separator belongs to the program. The Decision text's "written before the entry" states the old parser's form for `run`; it is superseded for that command.

## Note (2027-01-03): per-expectation counts under `rill test`

`rill test --check-allocations` links `librill_runtime_test_checking.a`, built with both `checking` and `test-entry`. The other archives and their link choices are unchanged. Immediately before each expectation, counting starts at zero; when it returns, the runtime sends `live <index> <count>` on descriptor 3 before the result. The count is the net number of blocks allocated during that expectation and still alive. A double release is not identified and can hide a leak. A panic writes the usual panic line and then the live record without a result; if descriptor 3 is unwritable, it ends with status 101 without a second panic. The combined archive does not write the run/build count to standard error. The human report prints the count, including zero; JSONL and exit statuses are unchanged. The option is hidden from help and suggestions, may precede or follow the entry, and may be repeated.
