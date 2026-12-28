//! Owns LLVM code generation from the shared compiler's results.
//!
//! [`emit_object`] lowers a compilable program to a native object for the
//! host. It builds only with the static LLVM 23.1 prefix that `mise run
//! setup:llvm` installs, named by `LLVM_SYS_231_PREFIX`.

mod error;
mod facts;
mod lower;
mod mono;
mod syntax;
mod tail;
mod types;

pub use error::BackendError;

use compiler::analysis::compilable::{CompilableProgram, TestProgram};
use compiler::analysis::typed::TypedReport;
use compiler::loader::Graph;
use std::path::Path;

/// Write the object file of `program` to `object`, for the host's target.
///
/// `graph` is the loaded graph the program's analysis was built from, and
/// `typed` is the typed report `program` was decided from: the backend reads
/// types, literals and call arguments from its facts and from the program's
/// MIR, never from source spelling.
///
/// The object defines exactly three external symbols, `rill_startup` (the
/// entry module's startup body), `rill_startup_cleanup` and the read-only
/// `rill_stack_size` constant holding `stack_size`, and needs the
/// runtime's `rill_rt_allocate`, `rill_rt_grow`, `rill_rt_release`,
/// `rill_rt_write_line`, `rill_rt_panic`, `rill_rt_inputs_capture`,
/// `rill_rt_args_decode`, `rill_rt_list_w24_get` and `rill_rt_list_w24_dispose`.
/// Everything else is internal. The runtime owns `main`.
///
/// `stack_size` is the program's stack size in bytes. The runtime reads
/// `rill_stack_size` and rounds it up to a page; the backend writes it
/// unchanged.
///
/// The LLVM verifier checks the module before anything is written: nothing is
/// written on an error.
///
/// The compilable-program rule decides what the backend lowers: it admits
/// only the shapes `compiler::analysis::compilable::capability::Shape` lists,
/// and the backend lowers every one. A shape the backend refuses
/// anyway is a backend bug, returned as [`BackendError::Internal`], which the
/// driver reports as an internal tool failure (status 3), never as R0605.
pub fn emit_object(
    graph: &Graph,
    typed: &TypedReport<'_>,
    program: &CompilableProgram<'_, '_>,
    stack_size: u64,
    object: &Path,
) -> Result<(), BackendError> {
    lower::emit_object(graph, typed, program, stack_size, object)
}

/// Write the object file of `program`'s expectations to `object`, for the
/// host's target.
///
/// `graph` and `typed` are the loaded graph and typed report `program` was
/// decided from, as for [`emit_object`].
///
/// The object defines exactly three external symbols: `rill_test_count`, a
/// `uint64_t` holding the number of expectations, `rill_tests`, an array
/// of that many `bool (*)(void)` functions in the order of
/// [`TestProgram::expectations`], and the read-only `rill_stack_size` constant
/// holding `stack_size`, which the runtime reads and rounds up to a page. Each
/// function evaluates its expectation once, runs its cleanup and returns the
/// Boolean. When the expectation's expression
/// is a top-level comparison, its function also reports both operands before it
/// compares: `rill_rt_test_operand_i32(side, value)` for a comparison of two
/// `i32` values and `rill_rt_test_operand_bool(side, value)` for `==` or `!=`
/// on two `bool` values, once for the left operand and once for the right, with
/// the values the comparison reads: the one evaluation reports its operands,
/// and nothing is evaluated again. The object defines no `rill_startup` and no
/// `rill_startup_cleanup`, and needs the runtime symbols [`emit_object`] lists,
/// and those when an expectation is such a comparison. The runtime's test
/// archive owns `main`.
///
/// Nothing is written on an error, and an error is a backend bug, as for
/// [`emit_object`].
pub fn emit_test_object(
    graph: &Graph,
    typed: &TypedReport<'_>,
    program: &TestProgram<'_, '_>,
    stack_size: u64,
    object: &Path,
) -> Result<(), BackendError> {
    lower::emit_test_object(graph, typed, program, stack_size, object)
}
