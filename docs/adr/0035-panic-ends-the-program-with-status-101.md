# A panic writes one line to standard error and ends the program with status 101

**Status:** accepted, 2026-11-25 (owner decision). Drafted from charting decisions Q11 and Q12, 2026-11-24; Hello World grilling decisions Q10 and Q22, 2026-11-25; the owner decided Q10 that each ABI decision is recorded as an ADR. [ADR 0005](0005-panics-end-the-program-without-unwinding.md) says a panic ends the whole program with its message and trace and unwinds nothing. It names no output stream, no exit status and no format. Slice 1 runs a real program, so those become observable.

## Decision

- **Normal completion.** `log` writes to standard output. When startup completes normally the program exits 0, and `rill run` returns the program's status as its own (charting Q11; grilling Q19).
- **Cleanup on normal completion.** When startup completes normally, the startup scope's owned values are cleaned up before exit (charting Q12; statechart 1 rule R2c).
- **Panic.** A panic writes exactly `panic: <message>` and a newline to standard error, with no trace in slice 1, and ends the program with status 101 (grilling Q22 and Q10). A panic runs no cleanup (ADR 0005; charting Q12; rule R8).
- **Distinct from the driver.** The panic status differs from the driver's statuses (charting Q11). The [driver status table](../diagnostic-contracts.md#driver-status), which [ADR 0016](0016-structured-diagnostics.md) records, lists them as 0, 1, 2, 3 and 130, so 101 is free. A program the compiler cannot yet compile fails with driver status 1 and no executable (Q8).
- **Failing writes.** A failed `log` write, such as standard output closed, is a panic (Q10). A non-UTF-8 argument is a panic raised by the program's own `guard`, not by the runtime (grilling Q14), and ends with the same status.
- **Closed pipe.** The runtime sets `SIGPIPE` to ignored before startup. A write to a pipe with no reader therefore fails instead of killing the program by signal, and `log` panics: `panic: standard output is not writable`, status 101. This is the chief of staff's ruling of 2026-11-25, which overruled the planner's "`SIGPIPE` disposition unchanged". It follows the owner's grilling Q10, which names a closed pipe as an example of a failed write that ends the program as a panic. With the default disposition the program would die silently by `SIGPIPE` and Q10 could not hold.
- **Ended by a signal.** When a signal ends the program, `rill run` exits with 128 plus the signal number and prints nothing of its own. This is the chief of staff's ruling of 2026-11-25, not an owner decision. A signal death has no program status, 128 plus the number is the shell convention, and it collides with neither 101 nor the driver statuses. It is behaviour, not a guaranteed driver status: the [driver status table](../diagnostic-contracts.md#driver-status) says raw application exits and signals are not normalized into guaranteed driver statuses.
- **Panics in cleanup.** A panic inside a `dispose` overload, or during exit cleanup, ends the program like any other panic (statechart decision S9).

## Consequences

- A test can tell a Rill panic (101, one `panic: ` line on standard error) from a driver failure (1, 2, 3) and from a normal exit (0) by status alone.
- ADR 0005's "trace" is not produced in slice 1. This ADR does not repeal it; it records that slice 1 omits it.
- The [diagnostic contract](../diagnostic-contracts.md#driver-status) says raw application exits are not normalized into driver statuses. Passing the program's status through `rill run` agrees: the driver reports what the program returned and does not map it.
- Acceptance runs the real `rill` binary on four platforms for: a name argument, no argument, a non-UTF-8 argument (panic, 101), and standard output closed (panic, 101). The checking allocator ([ADR 0032](0032-generated-code-allocates-through-three-runtime-functions.md)) shows zero live allocations after a normal exit and a non-zero count after a panic.

## Considered options

The ri-qlh record gives no reasons for 101 and names no rejected alternative. These are what the wording excludes.

- **Status 1, 2, 3 or 130.** Charting Q11 requires a status distinct from the driver's, and these are driver statuses.
- **Abnormal termination by a signal, as `abort` does.** The program would end with a platform-dependent status and might write a core dump, and Q10 names status 101.
- **Unwinding and running cleanup before the exit.** ADR 0005 rejected it.
- **A trace in slice 1.** Q22 says none.

## Open

The owner did not decide these. Nothing above decides them.

- The message text of a failed `log` write. No owner decision names it.
- Whether and when panics gain a trace, and what status and report a stack overflow, an allocation failure and other fatal conditions use. Slice 3 adds the overflow report.
- Whether standard output is buffered.
- What a spawned child process inherits of the ignored `SIGPIPE` disposition. The slice that adds process spawning decides it.
- What a panic message may contain: multiple lines, bytes that are not UTF-8, or a length limit.
- Which statuses other than 0 and 101 a program can return once a later slice adds a way to set one.

## Note (2026-12-15): the overflow text of checked `i32` addition

An `i32` overflow in `+` writes exactly `panic: attempt to add with overflow` and a newline to standard error and ends the program with status 101. The chief of staff decided the text under the owner's delegation (comment on ri-qlh, 2026-12-15 04:36Z). Other operators get their text in the slice that adds them.

## Note (2026-12-19): the stack-overflow report moves from slice 3 to slice 3b

Owner decision of 2026-12-15, recorded on ri-qlh as "slice 3 Q4" (comment on ri-qlh, 2026-12-15 22:57Z): the stack-overflow report that the Open section above places in slice 3 moves to slice 3b, its own spec, built straight after slice 3 and before slice 4. Slice 3 admits recursion as ordinary calls under the C convention with no depth check, and a runaway recursion ends at the entry stack's guard page until slice 3b. This note does not change the text above.

## Note (2026-12-20): the panic texts of slice 3's checked arithmetic

The checked `i32` operations slice 3 admits panic through the one `rill_rt_panic` entry, each writing exactly `panic: <message>` and a newline to standard error and ending the program with status 101: `attempt to add with overflow` (addition overflow), `attempt to subtract with overflow` (subtraction overflow), `attempt to multiply with overflow` (multiplication overflow), `attempt to divide by zero` and `attempt to divide with overflow` (division by zero; the minimum over -1), `attempt to calculate the remainder with a divisor of zero` and `attempt to calculate the remainder with overflow` (remainder by zero; the minimum over -1), and `attempt to negate with overflow` (negation of the minimum). Each message is a constant in generated code; no new runtime entry joins the decision's table. The add text is the chief of staff's 2026-12-15 decision named in the note above; the other seven are the spec's Implementation Decisions (ri-qlh.156). This note supersedes the 2026-12-15 note's "other operators get their text in the slice that adds them": the slice has added them.

## Note (2026-12-29): the stack overflow report is not a panic (ri-qlh.185.3)

Slice 3b ticket .3 adds a stack overflow report that is distinct from a panic. A stack overflow writes exactly `fatal: stack overflow: the program's stack is <n> bytes` and a newline to standard error, where `<n>` is the usable stack size after rounding up to a page, and ends the process by `abort` (SIGABRT). Under `rill run` the exit status is 134 (128 + 6). Under `rill test` the overflow line appears above the "ended early" line and the exit status is 1. A panic writes `panic: <message>` and ends with status 101; the overflow report uses `fatal:` and ends by signal. The line identifies the overflow: status 134 means abort, which a stack overflow raises but so does any other call to `abort`. This note does not change the text above.
