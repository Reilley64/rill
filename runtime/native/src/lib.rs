//! Rill's native runtime library, linked into every built program.
//!
//! The C symbols below are the contract with generated code. `main` captures the arguments and
//! environment, then calls `rill_startup` and `rill_startup_cleanup`, which generated code
//! provides, on a managed entry stack with a 64 KiB guard whose usable size is the `rill_stack_size`
//! constant generated code provides and the runtime rounds up to a page, and returns 0. In the
//! `test-entry` build, `main` instead calls each generated expectation once and writes a result
//! record per Boolean to file descriptor 3.
#[cfg(all(feature = "checking", feature = "test-entry"))]
compile_error!(
    "the test runtime does not count allocations: enable `checking` or `test-entry`, not both"
);

#[cfg(feature = "checking")]
mod counting;
mod entry_stack;
mod overflow;
#[cfg(feature = "checking")]
mod stack_region;
#[cfg(feature = "test-entry")]
mod test_entry;

use rill_collection::List;
use std::alloc::{self, Layout};
#[cfg(not(feature = "test-entry"))]
use std::ffi::{CStr, c_char};
use std::ffi::{c_int, c_void};
use std::fs::File;
use std::io::Write;
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::sync::OnceLock;

const PANIC_STATUS: c_int = 101;

#[cfg(not(feature = "test-entry"))]
unsafe extern "C" {
    fn rill_startup();
    fn rill_startup_cleanup();
}

struct Captured {
    arguments: Vec<Vec<u8>>,
    environment: Vec<Vec<u8>>,
}

static CAPTURED: OnceLock<Captured> = OnceLock::new();

/// Ignores `SIGPIPE`, captures the arguments and environment, runs startup, then its cleanup,
/// on the entry stack, and returns 0. In the `checking` build, counting of live allocations
/// starts after the capture and the count is reported on standard error after cleanup, or after
/// the panic line.
///
/// # Safety
///
/// Called once by the C runtime with its `argc` and `argv`.
#[unsafe(no_mangle)]
#[cfg(not(feature = "test-entry"))]
pub unsafe extern "C" fn main(argc: c_int, argv: *const *const c_char) -> c_int {
    // SAFETY: `signal` with `SIG_IGN` installs no Rust code as a handler.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let arguments = usize::try_from(argc).unwrap_or(0);
    // SAFETY: the C runtime passes `argc` valid NUL-terminated strings in `argv`, and the
    // environment block it owns is a null-terminated array of the same kind.
    let captured = unsafe {
        Captured {
            arguments: capture(argv, Some(arguments)),
            environment: capture(environment(), None),
        }
    };
    let _ = CAPTURED.set(captured);
    #[cfg(feature = "checking")]
    counting::start();
    if let Err(message) = entry_stack::run_on_entry_stack(run_startup) {
        panic_exit(message);
    }
    report_live_allocations();
    0
}

#[cfg(not(feature = "test-entry"))]
extern "C" fn run_startup() {
    // SAFETY: generated code defines both symbols with these signatures.
    unsafe {
        rill_startup();
        rill_startup_cleanup();
    }
}

#[cfg(not(feature = "checking"))]
fn report_live_allocations() {}

#[cfg(feature = "checking")]
fn report_live_allocations() {
    if let Some(live) = counting::stop() {
        let mut line = [0u8; 48];
        let mut free = &mut line[..];
        let _ = writeln!(free, "live allocations: {live}");
        let length = 48 - free.len();
        let _ = descriptor(2).write_all(&line[..length]);
    }
}

#[cfg(not(feature = "test-entry"))]
unsafe fn capture(strings: *const *const c_char, count: Option<usize>) -> Vec<Vec<u8>> {
    let mut captured = Vec::new();
    if strings.is_null() {
        return captured;
    }
    for index in 0.. {
        // SAFETY: the caller guarantees `count` entries or a terminating null entry.
        let entry = unsafe { *strings.add(index) };
        if entry.is_null() || count.is_some_and(|count| index >= count) {
            break;
        }
        // SAFETY: a non-null entry is a valid NUL-terminated string.
        captured.push(unsafe { CStr::from_ptr(entry) }.to_bytes().to_vec());
    }
    captured
}

#[cfg(all(target_os = "macos", not(feature = "test-entry")))]
unsafe fn environment() -> *const *const c_char {
    unsafe extern "C" {
        fn _NSGetEnviron() -> *const *const *const c_char;
    }
    // SAFETY: `_NSGetEnviron` returns the address of the process's `environ` variable.
    unsafe { *_NSGetEnviron() }
}

#[cfg(all(not(target_os = "macos"), not(feature = "test-entry")))]
unsafe fn environment() -> *const *const c_char {
    unsafe extern "C" {
        static environ: *const *const c_char;
    }
    // SAFETY: `environ` is defined by the C library.
    unsafe { environ }
}

unsafe fn captured_entry(entries: &'static [Vec<u8>], index: usize, len: *mut usize) -> *const u8 {
    let Some(entry) = entries.get(index) else {
        panic_exit(b"index out of range");
    };
    // SAFETY: the caller passes a writable `len`.
    unsafe { *len = entry.len() };
    entry.as_ptr()
}

fn captured() -> &'static Captured {
    static EMPTY: Captured = Captured {
        arguments: Vec::new(),
        environment: Vec::new(),
    };
    CAPTURED.get().unwrap_or(&EMPTY)
}

/// The number of arguments `main` received, including argument zero.
#[unsafe(no_mangle)]
pub extern "C" fn rill_rt_arg_count() -> usize {
    captured().arguments.len()
}

/// The bytes of argument `index`, unvalidated and not NUL-terminated; their length goes to `len`.
/// The bytes live for the whole program. An index past the last argument is a panic.
///
/// # Safety
///
/// `len` is valid for one write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rill_rt_arg(index: usize, len: *mut usize) -> *const u8 {
    // SAFETY: the caller passes a writable `len`.
    unsafe { captured_entry(&captured().arguments, index, len) }
}

/// The number of `NAME=value` entries in the environment `main` saw.
#[unsafe(no_mangle)]
pub extern "C" fn rill_rt_env_count() -> usize {
    captured().environment.len()
}

/// The bytes of environment entry `index`, unvalidated and not NUL-terminated; their length goes
/// to `len`. The bytes live for the whole program. An index past the last entry is a panic.
///
/// # Safety
///
/// `len` is valid for one write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rill_rt_env(index: usize, len: *mut usize) -> *const u8 {
    // SAFETY: the caller passes a writable `len`.
    unsafe { captured_entry(&captured().environment, index, len) }
}

fn layout(size: usize, align: usize) -> Layout {
    Layout::from_size_align(size, align)
        .unwrap_or_else(|_| panic_exit(b"invalid allocation layout"))
}

fn dangling(align: usize) -> *mut u8 {
    std::ptr::without_provenance_mut(align)
}

fn checked(pointer: *mut u8) -> *mut u8 {
    if pointer.is_null() {
        panic_exit(b"out of memory");
    }
    pointer
}

/// Allocates `size` bytes aligned to `align` from the system allocator. Never returns null:
/// failure, or an `align` that is not a power of two, is a panic. A zero `size` returns a
/// dangling pointer equal to `align` and allocates nothing; callers should avoid it.
#[unsafe(no_mangle)]
pub extern "C" fn rill_rt_allocate(size: usize, align: usize) -> *mut u8 {
    let layout = layout(size, align);
    if size == 0 {
        return dangling(align);
    }
    // SAFETY: the layout has a nonzero size.
    checked(unsafe { alloc::alloc(layout) })
}

/// Resizes a block from `rill_rt_allocate` or `rill_rt_grow` to `new_size` bytes, keeping the
/// bytes up to the smaller size and the same `align`. Never returns null: failure is a panic.
///
/// # Safety
///
/// `ptr` is a live block of `old_size` bytes aligned to `align` from this library. It is not
/// used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rill_rt_grow(
    ptr: *mut u8,
    old_size: usize,
    align: usize,
    new_size: usize,
) -> *mut u8 {
    let old = layout(old_size, align);
    let new = layout(new_size, align);
    match (old_size, new_size) {
        (0, _) => rill_rt_allocate(new_size, align),
        (_, 0) => {
            // SAFETY: the caller guarantees `ptr` is a live block with this layout.
            unsafe { alloc::dealloc(ptr, old) };
            dangling(align)
        }
        // SAFETY: the caller guarantees `ptr` is a live block with layout `old`, and
        // `new_size` is nonzero and fits `isize` once rounded up to `align`.
        _ => checked(unsafe { alloc::realloc(ptr, old, new.size()) }),
    }
}

/// Returns a block from `rill_rt_allocate` or `rill_rt_grow` to the system allocator.
///
/// # Safety
///
/// `ptr` is a live block of `size` bytes aligned to `align` from this library. It is not used
/// again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rill_rt_release(ptr: *mut u8, size: usize, align: usize) {
    let layout = layout(size, align);
    if size != 0 {
        // SAFETY: the caller guarantees `ptr` is a live block with this layout.
        unsafe { alloc::dealloc(ptr, layout) };
    }
}

fn descriptor(fd: c_int) -> ManuallyDrop<File> {
    // SAFETY: the descriptor is only written to, and `ManuallyDrop` never closes it.
    ManuallyDrop::new(unsafe { File::from_raw_fd(fd) })
}

unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    // SAFETY: the caller passes `len` readable bytes.
    unsafe { std::slice::from_raw_parts(ptr, len) }
}

fn panic_exit(message: &[u8]) -> ! {
    let mut standard_error = descriptor(2);
    let _ = standard_error.write_all(b"panic: ");
    let _ = standard_error.write_all(message);
    let _ = standard_error.write_all(b"\n");
    report_live_allocations();
    // SAFETY: `_exit` ends the process at once and runs no cleanup.
    unsafe { libc::_exit(PANIC_STATUS) }
}

/// Writes the bytes and one `\n` straight to file descriptor 1, unbuffered. A write that fails
/// is a panic with the message `standard output is not writable`.
///
/// # Safety
///
/// `ptr` is valid for `len` bytes of reads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rill_rt_write_line(ptr: *const u8, len: usize) {
    let mut standard_output = descriptor(1);
    // SAFETY: the caller passes `ptr` valid for `len` bytes of reads.
    let text = unsafe { bytes(ptr, len) };
    let written = standard_output
        .write_all(text)
        .and_then(|()| standard_output.write_all(b"\n"));
    if written.is_err() {
        panic_exit(b"standard output is not writable");
    }
}

/// Writes exactly `panic: <message>\n` to file descriptor 2 and ends the process with status
/// 101. No startup cleanup runs and nothing is buffered.
///
/// # Safety
///
/// `ptr` is valid for `len` bytes of reads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rill_rt_panic(ptr: *const u8, len: usize) -> ! {
    // SAFETY: the caller passes `ptr` valid for `len` bytes of reads.
    panic_exit(unsafe { bytes(ptr, len) })
}

#[repr(C, align(8))]
struct Slot([usize; 3]);

fn text_slot(bytes: &[u8]) -> Slot {
    if bytes.is_empty() {
        return Slot([std::ptr::without_provenance_mut::<u8>(1) as usize, 0, 0]);
    }
    let pointer = rill_rt_allocate(bytes.len(), 1);
    // SAFETY: `pointer` is a fresh block of `bytes.len()` bytes, so the ranges do not overlap.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len()) };
    Slot([pointer as usize, bytes.len(), bytes.len()])
}

unsafe fn slot_bytes(slot: &Slot) -> &[u8] {
    // SAFETY: the caller passes a slot whose pointer is valid for its length.
    unsafe { bytes(slot.0[0] as *const u8, slot.0[1]) }
}

/// The `Bytes` of every captured argument in a new list of 24-byte slots, argument zero first,
/// each allocated with `rill_rt_allocate`. Returns the list's handle, owned by the caller.
#[unsafe(no_mangle)]
pub extern "C" fn rill_rt_inputs_capture() -> *mut c_void {
    let list = List::from_elements(
        captured()
            .arguments
            .iter()
            .map(|argument| text_slot(argument)),
    );
    Box::into_raw(Box::new(list)).cast()
}

/// Copies each `Bytes` of `inputs` as text into a new list of 24-byte slots, in order, and
/// returns its handle, owned by the caller. When an element is not valid UTF-8 it writes 2 to
/// `error`, which is the `InvalidUtf8` variant's index, allocates nothing and returns null.
///
/// # Safety
///
/// `inputs` is a handle from `rill_rt_inputs_capture`, and `error` is valid for one write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rill_rt_args_decode(inputs: *const c_void, error: *mut u8) -> *mut c_void {
    // SAFETY: the caller passes a live handle that holds 24-byte slots.
    let list = unsafe { &*inputs.cast::<List<Slot>>() };
    if list.iter().any(|slot| {
        // SAFETY: the slots of an `inputs` list point at live blocks of their length.
        std::str::from_utf8(unsafe { slot_bytes(slot) }).is_err()
    }) {
        // SAFETY: the caller passes a writable `error`.
        unsafe { *error = 2 };
        return std::ptr::null_mut();
    }
    let decoded = List::from_elements(list.iter().map(|slot| {
        // SAFETY: the slots of an `inputs` list point at live blocks of their length.
        text_slot(unsafe { slot_bytes(slot) })
    }));
    Box::into_raw(Box::new(decoded)).cast()
}

/// The 24-byte slot at `index`, or null when `index` is past the last element.
///
/// # Safety
///
/// `list` is a live handle that holds 24-byte slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rill_rt_list_w24_get(list: *const c_void, index: u64) -> *const u8 {
    // SAFETY: the caller passes a live handle that holds 24-byte slots.
    let list = unsafe { &*list.cast::<List<Slot>>() };
    list.get(index)
        .map_or(std::ptr::null(), |slot| std::ptr::from_ref(slot).cast())
}

/// Calls `drop` once per element, last to first, then frees the elements' backing and the handle.
///
/// # Safety
///
/// `list` is a live handle that holds 24-byte slots and is not used again; `drop` accepts a
/// pointer to one slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rill_rt_list_w24_dispose(
    list: *mut c_void,
    drop: unsafe extern "C" fn(*mut u8),
) {
    // SAFETY: the caller passes a live handle from this library that it never uses again.
    let list = unsafe { Box::from_raw(list.cast::<List<Slot>>()) };
    list.dispose_with(|mut slot| {
        // SAFETY: `drop` accepts a pointer to one slot, which stays valid for the call.
        unsafe { drop(std::ptr::from_mut(&mut slot).cast()) }
    });
}
