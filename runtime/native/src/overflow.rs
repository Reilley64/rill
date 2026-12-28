//! Stack overflow detection: a SIGSEGV/SIGBUS handler on its own signal stack, a 64 KiB guard
//! and the overflow line. Installed before startup runs, so the handler only writes.

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The lowest address of the guard region (inclusive). 0 when no handler is installed.
static GUARD_LOW: AtomicUsize = AtomicUsize::new(0);
/// The highest address of the guard region (exclusive), which is the lowest usable address.
static GUARD_HIGH: AtomicUsize = AtomicUsize::new(0);
/// The usable stack size in bytes, for the overflow line.
static STACK_SIZE: AtomicUsize = AtomicUsize::new(0);

/// Previous signal actions, saved when we install our handlers.
static mut PREVIOUS_SIGSEGV: libc::sigaction = unsafe { std::mem::zeroed() };
static mut PREVIOUS_SIGBUS: libc::sigaction = unsafe { std::mem::zeroed() };

/// Publishes the guard bounds and stack size. Called before installing the handler.
///
/// # Safety
///
/// `low` and `high` are the guard region bounds, `low < high`, both page-aligned.
/// `size` is the usable stack size in bytes.
pub(crate) unsafe fn publish(low: usize, high: usize, size: usize) {
    GUARD_LOW.store(low, Ordering::Relaxed);
    GUARD_HIGH.store(high, Ordering::Relaxed);
    STACK_SIZE.store(size, Ordering::Relaxed);
}

/// Clears the guard bounds after the entry stack is unmapped.
pub(crate) fn clear() {
    GUARD_LOW.store(0, Ordering::Relaxed);
    GUARD_HIGH.store(0, Ordering::Relaxed);
    STACK_SIZE.store(0, Ordering::Relaxed);
}

/// Writes an unsigned decimal integer into `buf` at `pos`, returning the new position.
/// Only uses async-signal-safe operations: integer arithmetic and byte writes.
///
/// # Safety
///
/// `buf` must be valid for writes at `pos` and above for at least 20 bytes.
unsafe fn write_u64(mut value: u64, buf: *mut u8, mut pos: usize) -> usize {
    if value == 0 {
        // SAFETY: the caller guarantees `buf` is valid for a write at `pos`.
        unsafe { *buf.add(pos) = b'0' };
        return pos + 1;
    }
    // Write digits in reverse, then reverse the buffer.
    let start = pos;
    while value > 0 {
        // SAFETY: the caller guarantees `buf` is valid for a write at `pos`.
        unsafe { *buf.add(pos) = b'0' + (value % 10) as u8 };
        value /= 10;
        pos += 1;
    }
    // Reverse the digits in place.
    let mut left = start;
    let mut right = pos - 1;
    while left < right {
        // SAFETY: `left` and `right` are within the written region.
        unsafe {
            let tmp = *buf.add(left);
            *buf.add(left) = *buf.add(right);
            *buf.add(right) = tmp;
        }
        left += 1;
        right -= 1;
    }
    pos
}

/// The signal handler for SIGSEGV and SIGBUS. Checks if the fault address is inside the guard;
/// if so, writes the overflow line and aborts. Otherwise restores the previous action and
/// re-raises the signal.
///
/// # Safety
///
/// Called by the kernel with a valid `siginfo_t` and `ucontext_t`.
unsafe extern "C" fn on_fault(signal: c_int, info: *mut libc::siginfo_t, _: *mut c_void) {
    // SAFETY: the kernel passes a valid `siginfo_t`.
    let address = unsafe { (*info).si_addr() as usize };

    // On Linux, `si_code > 0` distinguishes a hardware fault from a `kill`-sent signal.
    // On macOS, `si_code` can't distinguish them, so use the address only.
    #[cfg(target_os = "linux")]
    let is_fault = {
        // SAFETY: the kernel passed a valid `siginfo_t`.
        let code = unsafe { (*info).si_code };
        code > 0
    };
    #[cfg(not(target_os = "linux"))]
    let is_fault = true;

    let low = GUARD_LOW.load(Ordering::Relaxed);
    let high = GUARD_HIGH.load(Ordering::Relaxed);

    // Inside the guard: write the line and abort.
    if is_fault && address >= low && address < high {
        // Build the overflow line in a static buffer using only async-signal-safe operations.
        // Format: "fatal: stack overflow: the program's stack is <n> bytes\n"
        let mut line = [0u8; 80];
        let prefix: &[u8] = b"fatal: stack overflow: the program's stack is ";
        let suffix: &[u8] = b" bytes\n";
        let size = STACK_SIZE.load(Ordering::Relaxed) as u64;

        // SAFETY: `line` is a valid buffer of at least 80 bytes, and the prefix/suffix are
        // static slices. We copy them manually without using any library functions.
        unsafe {
            let mut pos = 0;
            // Copy prefix.
            for &byte in prefix {
                *line.get_unchecked_mut(pos) = byte;
                pos += 1;
            }
            // Write the number.
            pos = write_u64(size, line.as_mut_ptr(), pos);
            // Copy suffix.
            for &byte in suffix {
                *line.get_unchecked_mut(pos) = byte;
                pos += 1;
            }
            // SAFETY: `write` is async-signal-safe. The buffer is valid for `pos` bytes.
            libc::write(2, line.as_ptr().cast(), pos);
            // SAFETY: `abort` is async-signal-safe and ends the process.
            libc::abort();
        }
    }

    // Not ours: put back what was there and raise again. macOS gives a signal sent by `kill`
    // the same `si_code` as a fault, so waiting for the fault to recur would swallow it.
    let previous = if signal == libc::SIGBUS {
        // SAFETY: `PREVIOUS_SIGBUS` was filled by `sigaction` in `install`.
        &raw const PREVIOUS_SIGBUS
    } else {
        // SAFETY: `PREVIOUS_SIGSEGV` was filled by `sigaction` in `install`.
        &raw const PREVIOUS_SIGSEGV
    };
    // SAFETY: `sigaction` and `raise` are async-signal-safe. The previous action is valid.
    unsafe {
        libc::sigaction(signal, previous, std::ptr::null_mut());
        libc::raise(signal);
    }
}

/// Installs the SIGSEGV and SIGBUS handlers on a signal stack of at least 64 KiB.
///
/// # Safety
///
/// Called before the entry stack is switched to, from `run_on_entry_stack`.
pub(crate) unsafe fn install(page: usize) -> Result<(), &'static [u8]> {
    // Map the signal stack with its own guard page. The probe found the signal stack directly
    // below the guard on linux-arm, where a jump corrupts memory instead of faulting.
    let signal_stack_size = (64 * 1024).max(libc::SIGSTKSZ).next_multiple_of(page);
    let signal_mapped = signal_stack_size + page;

    // SAFETY: an anonymous private mapping with its lowest page protected.
    let signal_base = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            signal_mapped,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANON,
            -1,
            0,
        )
    };
    if signal_base == libc::MAP_FAILED {
        return Err(b"cannot reserve the signal stack");
    }
    // SAFETY: the first page of the signal stack mapping is guard space.
    if unsafe { libc::mprotect(signal_base, page, libc::PROT_NONE) } != 0 {
        unmap_signal(signal_base, signal_mapped);
        return Err(b"cannot protect the signal stack's guard page");
    }

    // The signal stack grows down from the top of the usable area (after the guard page).
    let signal_low = unsafe { signal_base.cast::<u8>().add(page) };
    // SAFETY: `signal_low` is the start of the usable signal stack area.
    let stack = libc::stack_t {
        ss_sp: signal_low.cast(),
        ss_size: signal_stack_size,
        ss_flags: 0,
    };
    // SAFETY: `sigaltstack` with a valid stack_t installs the signal stack.
    if unsafe { libc::sigaltstack(&stack, std::ptr::null_mut()) } != 0 {
        unmap_signal(signal_base, signal_mapped);
        return Err(b"cannot install the signal stack");
    }

    // Install the handlers for SIGSEGV and SIGBUS.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: `on_fault` is a valid function pointer with the right signature.
    action.sa_sigaction = on_fault as *const () as usize;
    action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
    // SAFETY: `sigemptyset` initializes the signal mask.
    unsafe { libc::sigemptyset(&mut action.sa_mask) };

    // SAFETY: `sigaction` installs the handler and saves the previous action.
    if unsafe { libc::sigaction(libc::SIGSEGV, &action, &raw mut PREVIOUS_SIGSEGV) } != 0 {
        unmap_signal(signal_base, signal_mapped);
        return Err(b"cannot install the SIGSEGV handler");
    }
    if unsafe { libc::sigaction(libc::SIGBUS, &action, &raw mut PREVIOUS_SIGBUS) } != 0 {
        // Restore SIGSEGV before returning.
        // SAFETY: `PREVIOUS_SIGSEGV` was filled by the successful `sigaction` above.
        unsafe {
            libc::sigaction(
                libc::SIGSEGV,
                &raw const PREVIOUS_SIGSEGV,
                std::ptr::null_mut(),
            )
        };
        unmap_signal(signal_base, signal_mapped);
        return Err(b"cannot install the SIGBUS handler");
    }

    Ok(())
}

fn unmap_signal(base: *mut c_void, length: usize) {
    // SAFETY: `base` and `length` are the whole signal stack mapping.
    unsafe { libc::munmap(base, length) };
}
