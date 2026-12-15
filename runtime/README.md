# Target-runtime support

This directory owns target-runtime support, including future compiler-required native support and target-specific runtime inputs. Rill standard-library algorithms belong in [`stdlib/`](../stdlib/README.md). The [native runtime library](native/src/lib.rs) is the only input that connects to Rill programs, and only through the C symbols below.

## Native runtime library

`native/` is the package `rill-runtime`: a static library per host target that also links [`collection/`](collection/src/lib.rs) unchanged. It is built three times: the product archive, `librill_runtime.a`, the checking archive, `librill_runtime_checking.a`, which is the same library built with the cargo feature `checking`, and the test archive, `librill_runtime_test.a`, built with the cargo feature `test-entry` (see [Test entry](#test-entry)). The two features are never enabled together. It uses Rust `std`; on macOS its `rustc --print native-static-libs` list is `-liconv -lSystem -lc -lm`. Programs link it through the host `cc`. The [harness](native/tests/harness.rs) builds a C startup file against the archive and checks each behaviour below through the process's streams and status.

| Symbol | Provided by | Behaviour |
|---|---|---|
| `int main(int argc, char **argv)` | runtime | Sets `SIGPIPE` to ignored, copies the arguments and environment as bytes, starts counting allocations in the checking archive, calls `rill_startup`, then `rill_startup_cleanup`, on the entry stack, switches back, unmaps the stack, reports the count in the checking archive and returns 0. |
| `void rill_startup(void)` | generated code | The program's startup. |
| `void rill_startup_cleanup(void)` | generated code | Runs after normal completion of startup; a panic skips it. |
| `void rill_rt_entry_stack_region(uintptr_t *low, uintptr_t *high)` | runtime | Test support, in the checking archive only. The lowest usable address of the entry stack and one past the highest, `high - low` being 1 MiB; both are 0 before `main` switches to it and after it switches back. |
| `uint8_t *rill_rt_allocate(size_t size, size_t align)` | runtime | System allocator. Never returns null: failure panics with `out of memory`, an `align` that is not a power of two or a `size` that rounds up past `isize::MAX` at that `align` with `invalid allocation layout`. A zero `size` allocates nothing and returns a dangling pointer equal to `align`; callers should avoid it. |
| `uint8_t *rill_rt_grow(uint8_t *ptr, size_t old_size, size_t align, size_t new_size)` | runtime | Resizes a block, keeping the bytes up to the smaller size. Same failure rules. A zero `old_size` allocates; a zero `new_size` releases and returns the dangling pointer. |
| `void rill_rt_release(uint8_t *ptr, size_t size, size_t align)` | runtime | Returns a block. A zero `size` does nothing. |
| `void rill_rt_write_line(const uint8_t *ptr, size_t len)` | runtime | Writes the bytes and one `\n` to file descriptor 1 with no buffering, retrying interrupted and partial writes. Any other failure, including a closed descriptor (`EBADF`) and a pipe with no reader (`EPIPE`), is a panic with `standard output is not writable`. |
| `_Noreturn void rill_rt_panic(const uint8_t *ptr, size_t len)` | runtime | Writes exactly `panic: <message>\n` to file descriptor 2 and ends the process with status 101 through `_exit`: no cleanup runs and nothing is buffered. |
| `size_t rill_rt_arg_count(void)`, `const uint8_t *rill_rt_arg(size_t index, size_t *len)` | runtime | The captured arguments, argument zero first, unvalidated and not NUL-terminated. An index out of range panics with `index out of range`. |
| `size_t rill_rt_env_count(void)`, `const uint8_t *rill_rt_env(size_t index, size_t *len)` | runtime | The captured `NAME=value` entries, with the same rules. |
| `void *rill_rt_inputs_capture(void)` | runtime | A new list of 24-byte slots, one `Bytes` per captured argument (pointer, length, capacity), argument zero first, each allocated with `rill_rt_allocate` and empty ones dangling with capacity 0. Returns the list's handle, which the caller owns. |
| `void *rill_rt_args_decode(const void *inputs, uint8_t *error)` | runtime | Copies each slot of an `inputs` list as text into a new list of 24-byte slots, in order, and returns its handle. An element that is not UTF-8 writes 2 to `error` and gives null with nothing allocated. |
| `const uint8_t *rill_rt_list_w24_get(const void *list, uint64_t index)` | runtime | The slot of a 24-byte list at `index`, or null past the end. |
| `void rill_rt_list_w24_dispose(void *list, void (*drop)(uint8_t *slot))` | runtime | Calls `drop` once per slot, last to first, then frees the list's backing and its handle. |

`SIGPIPE` is ignored so that a write to a closed pipe fails and panics instead of ending the process by signal.

Checked `i32` addition panics on overflow through `rill_rt_panic` with the message `attempt to add with overflow`, so a program that overflows `+` writes exactly `panic: attempt to add with overflow` and a newline to file descriptor 2 and ends with status 101 ([ADR 0035](../docs/adr/0035-panic-ends-the-program-with-status-101.md)). The chief of staff chose the text under the owner's delegation (2026-12-15). Other operators get their text in the slice that adds them.

The entry stack ([ADR 0033](../docs/adr/0033-the-runtime-owns-main-and-the-entry-stack.md)) is an anonymous `mmap` region of 1 MiB of usable bytes with one page below it made `PROT_NONE` by `mprotect`. The page size comes from `sysconf`. An inline-asm trampoline for `x86_64` and `aarch64` switches the stack pointer to the top of the usable bytes, runs startup and its cleanup, and switches back. Overrunning the guard page ends the process by a signal (`SIGSEGV` or `SIGBUS`) and nothing more is specified in slice 1. A panic on the entry stack still ends the process with status 101 at once, without switching back.

The checking allocator is selected at link time by the hidden option `--check-allocations` of `rill build` and `rill run`, which links the checking archive instead of the product archive. `build` takes the option before or after the entry; `run` takes it before the entry (`rill run --check-allocations <entry> ...`), because every argument after the entry belongs to the program. It is listed in no help text and no user documentation. The product archive has no counting allocator, reports nothing and exports no test-support symbol (`rill_rt_entry_stack_region`); `runtime/native/tests/harness.rs` lists its symbols to prove it. In the checking archive the runtime's `#[global_allocator]` forwards to the system allocator, and `rill_rt_allocate`, `rill_rt_grow` and `rill_rt_release` allocate through it, so one counter of live allocations covers them and the list backing in `runtime/collection`. A grow counts neither as an allocation nor as a release unless it allocates fresh. Counting starts after the runtime captures the arguments and environment, so those are not counted. At exit the runtime writes exactly `live allocations: <N>` and a newline to file descriptor 2, unbuffered, once: after startup cleanup on a normal exit, and after the `panic: <message>` line on a panic. Generated code no longer defines a byte for the option: the choice of archive is the only switch.

The [ownership archive](ownership/lib.rs) supplies the counted-owner retain and release operations, lock guard release, and channel endpoint retain and release for the target the compiler is built for. The Rust guard borrows its mutex until release, and blocking channel calls borrow their endpoints until return. There is no detached native I/O in this archive. Goroutine scheduling, cancellation, native I/O release and backend lowering still need separate implementations.

The [compiler build](../crates/compiler/build.rs) produces `librill_ownership.rlib` in Cargo's `OUT_DIR` for that target. To stage the scoped provider, copy that exact archive from the same compiler build into `lib/rill/runtime/<that target>/`. Stage the corresponding [standard-library sources](../stdlib/README.md) from the same revision. The installed loader verifies the bytes; it does not load or run Rust code from the installed archive. The linked [Rust tests](ownership/tests.rs) exercise the native operations without running Rill or validating a Rill ABI.

**Note, 2026-11-25 (ri-qlh.22.3, owner decision Q18).** The analysis profile is no longer `aarch64-apple-darwin` alone. The compiler build produces the archive for the target the compiler is built for, one of `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `aarch64-apple-darwin` and `x86_64-apple-darwin`, and stages it at `lib/rill/runtime/<that target>/`. The compiler analyses for the host it runs on and does not cross-compile. A request that names any other target loads source and gets no first-party evidence.

Cross-component runtime and target acceptance is owned by [`tests/`](../tests/README.md) through `test:runtime`, which currently exits nonzero as unavailable. The separate `test:llvm` task checks an LLVM C-API compile/link smoke only; it does not validate a Rill runtime.

[ADR 0014](../docs/adr/0014-bounded-stacks-proper-tail-calls-and-backend-gates.md) and [ADR 0006](../docs/adr/0006-whole-program-monomorphization-on-llvm-23.md) record the backend decisions and qualifications. ri-48g retains production/formal ABI, lowering and runtime acceptance. ri-dej completed standalone mechanism experiments, not production integration. Provider-specific gates remain separate.

Existing [experiments](../experiments/README.md) stay in place with their recorded results and limitations. They are not runtime source or passing product suites. Future installed target inputs live under `lib/rill/runtime/<target>/`; [development](../docs/development.md) covers toolchain selection and host prerequisites.

## Test entry

The test archive replaces `main` with a test entry, so `rill test` links it where `rill build` links the product archive. It defines every other `rill_rt_*` symbol of the table above, and none of the test-entry symbols below exists in the product or checking archive.

| Symbol | Provided by | Behaviour |
|---|---|---|
| `int main(int argc, char **argv)` | runtime (test archive) | Sets `SIGPIPE` to ignored, captures no arguments and no environment, and on the 1 MiB entry stack writes the header record, calls each `rill_tests[i]` once in order and writes its result record after it returns, then writes the summary record. Returns 0, also when a result was `fail`. It never references `rill_startup` or `rill_startup_cleanup`, and it writes nothing to descriptors 1 and 2. |
| `const uint64_t rill_test_count` | generated code | The number of expectations. |
| `bool (*const rill_tests[])(void)` | generated code | One function per expectation in test order. Each evaluates its expression once, runs the expression's cleanup and returns the Boolean, so the record follows the cleanup. |
| `void rill_rt_test_operand_i32(uint32_t side, int32_t value)` | runtime (test archive) | Called by the function of an expectation whose expression is a top-level `==` of two `i32` values, once with `side` 0 and the left operand's value, then once with `side` 1 and the right operand's value, during the expression's one evaluation and before the comparison. Nothing is evaluated again. The runtime keeps the two values until that function returns, sends them in the `fail` record of the expectation and drops them otherwise. Another `side` is a panic. Bool operands are not reported in slice 2: ownership does not lower `==` on bool. |

`rill_rt_arg_count` and `rill_rt_env_count` return 0 in the test archive ([ADR 0019](../docs/adr/0019-owned-startup-environment-and-arguments.md)).

The result channel is file descriptor 3, which the driver makes the write end of a pipe in the test program. The runtime writes each record with one `write` of the whole line, retrying `EINTR` and partial writes; a record is far shorter than `PIPE_BUF`, so the write is atomic. A record write that fails otherwise, including a closed descriptor 3 (`EBADF`) and a pipe with no reader (`EPIPE`), is a panic with the message `test result channel is not writable`. A panic writes its `panic: <message>` line to descriptor 2, sends no further record and ends the process with status 101.

Record format, version 1: ASCII text, one record per line, fields separated by one space, each line ending in `\n`.

| Record | When | Meaning |
|---|---|---|
| `rill-test 1` | Once, before any expectation runs. | The format version. |
| `result <index> pass` or `result <index> fail` | After each expectation, in order. | `<index>` is the zero-based position in test order, in decimal without leading zeros. |
| `result <index> fail left <type> <value> right <type> <value>` | After an expectation that failed and reported both operands. | The `fail` record with the operand values of its top-level `==`, left then right. `<type>` is `i32` in slice 2 and `<value>` is canonical decimal: an optional `-`, no `+`, no leading zero, within the range of `i32`. A `pass` record and a `fail` record of any other expectation have no suffix. A driver reads a suffix on a `pass`, a type other than `i32`, a missing, repeated or reordered field and a non-canonical value as an impossible record. An `i32` value takes at most 11 bytes, far inside the 4096-byte operand preview budget of RFC 0001. |
| `summary <count>` | Once, after the last result. | `<count>` is the number of results sent. |

The format is internal to the toolchain and versioned with it; there is no public schema.
