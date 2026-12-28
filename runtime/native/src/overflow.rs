use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

static GUARD_LOW: AtomicUsize = AtomicUsize::new(0);
static GUARD_HIGH: AtomicUsize = AtomicUsize::new(0);

static mut PREVIOUS_SIGSEGV: libc::sigaction = unsafe { std::mem::zeroed() };
static mut PREVIOUS_SIGBUS: libc::sigaction = unsafe { std::mem::zeroed() };

static mut LINE_BUF: [u8; 80] = [0u8; 80];
static LINE_LEN: AtomicUsize = AtomicUsize::new(0);

/// Publishes the guard bounds and formats the overflow line. Called before installing the handler.
///
/// # Safety
///
/// `low` and `high` are the guard region bounds, `low < high`, both page-aligned.
/// `size` is the usable stack size in bytes.
pub(crate) unsafe fn publish(low: usize, high: usize, size: usize) {
    GUARD_LOW.store(low, Ordering::Relaxed);
    GUARD_HIGH.store(high, Ordering::Relaxed);

    // Format the overflow line once, before startup runs.
    let mut line = [0u8; 80];
    let mut free: &mut [u8] = &mut line[..];
    let _ = std::io::Write::write_fmt(
        &mut free,
        format_args!("fatal: stack overflow: the program's stack is {size} bytes\n"),
    );
    let len = 80 - free.len();

    // SAFETY: `LINE_BUF` is a static buffer of at least 80 bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(line.as_ptr(), &raw mut LINE_BUF as *mut u8, len);
    }
    LINE_LEN.store(len, Ordering::Relaxed);
}

/// Clears the guard bounds after the entry stack is unmapped.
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

pub(crate) unsafe fn install(page: usize) -> Result<(), &'static [u8]> {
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

    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: `on_fault` is a valid function pointer with the right signature.
    action.sa_sigaction = on_fault as *const () as usize;
    action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
    // SAFETY: `sigemptyset` initializes the signal mask, then we add both signals to it.
    unsafe {
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaddset(&mut action.sa_mask, libc::SIGSEGV);
        libc::sigaddset(&mut action.sa_mask, libc::SIGBUS);
    }

    // SAFETY: `sigaction` installs the handler and saves the previous action.
    if unsafe { libc::sigaction(libc::SIGSEGV, &action, &raw mut PREVIOUS_SIGSEGV) } != 0 {
        unmap_signal(signal_base, signal_mapped);
        return Err(b"cannot install the SIGSEGV handler");
    }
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
    // SAFETY: `base` and `length` are the whole signal stack mapping.
    unsafe { libc::munmap(base, length) };
}
