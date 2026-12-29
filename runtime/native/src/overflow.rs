use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

static GUARD_LOW: AtomicUsize = AtomicUsize::new(0);
static GUARD_HIGH: AtomicUsize = AtomicUsize::new(0);

// SAFETY: `sigaction` is a POD type; zeroed() creates a valid all-bits-zero value.
static mut PREVIOUS_SIGSEGV: libc::sigaction = unsafe { std::mem::zeroed() };
// SAFETY: `sigaction` is a POD type; zeroed() creates a valid all-bits-zero value.
static mut PREVIOUS_SIGBUS: libc::sigaction = unsafe { std::mem::zeroed() };

static mut LINE_BUF: [u8; 80] = [0u8; 80];
static LINE_LEN: AtomicUsize = AtomicUsize::new(0);

/// Publishes the guard range and the overflow line for the handler to print.
///
/// # Safety
///
/// The caller calls this at most once, from one thread, before any code runs on the entry
/// stack, so that no handler can fault inside the guard and read `LINE_BUF` while this
/// writes it.
pub unsafe fn publish(low: usize, high: usize, size: usize) {
    GUARD_LOW.store(low, Ordering::Relaxed);
    GUARD_HIGH.store(high, Ordering::Relaxed);

    let mut line = [0u8; 80];
    let mut free: &mut [u8] = &mut line[..];
    let _ = std::io::Write::write_fmt(
        &mut free,
        format_args!("fatal: stack overflow: the program's stack is {size} bytes\n"),
    );
    let len = 80 - free.len();

    // SAFETY: `LINE_BUF` is an 80-byte static buffer and `len` is at most 80. Only the handler
    // reads it, and only for a fault inside the guard range; this runs before any code runs on
    // the entry stack, so no handler can be reading it while this writes.
    unsafe {
        std::ptr::copy_nonoverlapping(line.as_ptr(), &raw mut LINE_BUF as *mut u8, len);
    }
    LINE_LEN.store(len, Ordering::Relaxed);
}

pub(crate) fn clear() {
    GUARD_LOW.store(0, Ordering::Relaxed);
    GUARD_HIGH.store(0, Ordering::Relaxed);
    LINE_LEN.store(0, Ordering::Relaxed);
}

unsafe extern "C" fn on_fault(signal: c_int, info: *mut libc::siginfo_t, _: *mut c_void) {
    // SAFETY: the kernel passes a valid `siginfo_t`.
    let address = unsafe { (*info).si_addr() as usize };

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

    if is_fault && address >= low && address < high {
        let len = LINE_LEN.load(Ordering::Relaxed);
        // SAFETY: `write` and `abort` are async-signal-safe. `LINE_BUF` is a static buffer
        // of at least 80 bytes, and `len` is at most 80.
        unsafe {
            libc::write(2, &raw const LINE_BUF as *const c_void, len);
            libc::abort();
        }
    }

    let previous = if signal == libc::SIGBUS {
        &raw const PREVIOUS_SIGBUS
    } else {
        &raw const PREVIOUS_SIGSEGV
    };
    // SAFETY: `sigaction` and `raise` are async-signal-safe. The previous action is valid.
    unsafe {
        libc::sigaction(signal, previous, std::ptr::null_mut());
        libc::raise(signal);
    }
}

/// Maps the signal stack and installs the SIGSEGV/SIGBUS handlers.
///
/// # Safety
///
/// `page` is the system page size. The caller calls this at most once, from one thread,
/// before the program's own code runs: nothing else writes `PREVIOUS_SIGSEGV` or
/// `PREVIOUS_SIGBUS`, and no handler runs on another thread while the handlers go in.
pub unsafe fn install(page: usize) -> Result<(), &'static [u8]> {
    let signal_stack_size = (64 * 1024).max(libc::SIGSTKSZ).next_multiple_of(page);
    let signal_mapped = signal_stack_size + page;

    // SAFETY: an anonymous private mapping of `signal_mapped` bytes at a kernel-chosen address.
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

    // SAFETY: `signal_base` is page-aligned and mapped; adding `page` stays within the mapping.
    let signal_low = unsafe { signal_base.cast::<u8>().add(page) };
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

    // SAFETY: `sigaction` is a POD type; zeroed() creates a valid all-bits-zero value.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = on_fault as *const () as usize;
    action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
    // SAFETY: `sigemptyset` initializes the signal mask, then we add both signals to it.
    unsafe {
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaddset(&mut action.sa_mask, libc::SIGSEGV);
        libc::sigaddset(&mut action.sa_mask, libc::SIGBUS);
    }

    // SAFETY: `action` is the initialized structure above and `on_fault` has the signature
    // `SA_SIGINFO` handlers take; one thread at startup calls this, so `PREVIOUS_SIGSEGV`
    // is written here alone, and read only by the handler this installs or by the restore
    // below when the SIGBUS call fails.
    if unsafe { libc::sigaction(libc::SIGSEGV, &action, &raw mut PREVIOUS_SIGSEGV) } != 0 {
        unmap_signal(signal_base, signal_mapped);
        return Err(b"cannot install the SIGSEGV handler");
    }
    // SAFETY: the same initialized `action` for SIGBUS, and one thread at startup writes
    // `PREVIOUS_SIGBUS` only here.
    if unsafe { libc::sigaction(libc::SIGBUS, &action, &raw mut PREVIOUS_SIGBUS) } != 0 {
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
    // SAFETY: `base` and `length` are the whole mapping `install` created from its own
    // `mmap`. Every path here runs after a step failed or was undone, so no handler of
    // ours is installed on the signal stack: `sigaltstack` may still name these bytes,
    // but nothing of ours reads or writes them after the unmap.
    unsafe { libc::munmap(base, length) };
}
