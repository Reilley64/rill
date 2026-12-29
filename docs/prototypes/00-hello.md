# Hello World case inventory

Read the source in [`prototypes/00-hello.rill`](../../prototypes/00-hello.rill). It is the acceptance program of M6 slice 1: `rill run` and `rill build` compile it and run it on the four hosted platforms, and `mise run test:prototypes` (`crates/cli/tests/prototypes.rs`) runs the real `rill` binary on every case below. It reaches only `std::log`, `std::panic`, `std::env::{inputs, args}`, `std::collection::get`, `std::string::append` and `std::option::Option`.

## Acceptance cases

| Case | Standard output | Standard error | Status | Test |
| --- | --- | --- | --- | --- |
| `rill run 00-hello.rill -- Ada` | `Hello Ada\n` | empty | 0 | `run_greets_the_name_it_is_given` |
| `rill run 00-hello.rill` | `Hello world\n` | empty | 0 | `run_greets_the_world_when_no_name_is_given` |
| a non-UTF-8 argument | empty | `panic: an argument is not valid UTF-8\n` | 101 | `a_non_utf8_argument_panics_from_the_guard_with_status_101` |
| `rill build`, then run the executable with `Ada` | `Hello Ada\n` | empty | 0 | `build_then_run_the_executable_greets_the_name_it_is_given` |
| standard output closed, built executable | empty | `panic: standard output is not writable\n` | 101 | `a_built_acceptance_program_with_standard_output_closed_panics_with_status_101` |
| standard output a pipe whose reader has exited, built executable | empty | `panic: standard output is not writable\n` | 101 | `a_built_acceptance_program_whose_standard_output_reader_has_exited_panics_with_status_101` |
| standard output a pipe whose reader has exited, `rill run` | empty | `panic: standard output is not writable\n` | 101 | `run_with_a_standard_output_whose_reader_has_exited_panics_with_status_101` |
| an unsupported shape (a loop over the arguments) | no executable | `R0605` naming the loop | 1 | `a_loop_over_the_arguments_is_an_unsupported_shape_with_no_executable` |

`rill run` with standard output closed has no case: the program's write succeeds and the run exits 0, where story 10 asks for a panic with status 101. This is a known defect, `ri-qlh.84`, not scope.

## Cleanup cases under the checking allocator

| Chart rule | Outcome | Test |
| --- | --- | --- |
| R1 | each startup value is disposed at most once: zero live allocations, never a negative count | `r01_a_startup_value_is_disposed_at_most_once` |
| R2c | startup cleanup runs before a normal exit: zero live allocations after both normal runs and after the built executable | `r02c_startup_values_are_cleaned_up_before_a_normal_exit` |
| R3 | a moved value is never disposed by startup: zero live allocations | `r03_a_moved_value_is_never_disposed_by_startup` |
| R8 | a panic disposes nothing: more than zero live allocations after the non-UTF-8 argument | `r08_a_panic_disposes_nothing_so_values_stay_live` |

## Arguments and the entry stack

`run_logs_argument_zero_as_the_entry_file_then_the_supplied_arguments_in_order` logs argument zero (the entry file as passed), then the supplied arguments in order, and `a_non_utf8_argument_makes_args_return_its_error_and_the_program_panics_from_its_guard` shows the guard's panic. Logging every argument needs a loop over `List<string>`, which the compiler does not compile yet: the loop case above reports `R0605`.

`startups_log_write_runs_inside_the_managed_entry_stack` links the built program with a `write` that reports whether its own stack frame lies inside the entry stack the runtime reports, and checks that the real write still happens.
