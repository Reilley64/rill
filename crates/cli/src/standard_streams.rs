use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicU8, Ordering};

static CLOSED: AtomicU8 = AtomicU8::new(0);

extern "C" fn record_closed_standard_streams() {
    let mut closed = 0;
    for descriptor in 0..3 {
        // SAFETY: `fcntl` with `F_GETFD` reads the descriptor flags and touches no memory.
        let missing = unsafe { libc::fcntl(descriptor, libc::F_GETFD) } == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::EBADF);
        if missing {
            closed |= 1 << descriptor;
        }
    }
    CLOSED.store(closed, Ordering::Relaxed);
}

#[used]
#[cfg_attr(target_os = "linux", unsafe(link_section = ".init_array"))]
#[cfg_attr(
    target_vendor = "apple",
    unsafe(link_section = "__DATA,__mod_init_func")
)]
static RECORD_CLOSED: extern "C" fn() = record_closed_standard_streams;

pub fn leave_closed_as_the_caller_left_them(command: &mut Command) -> &mut Command {
    let closed = CLOSED.load(Ordering::Relaxed);
    // SAFETY: the closure runs between `fork` and `exec` and calls only `close`, which is
    // async-signal-safe and touches no memory but the descriptor table.
    unsafe {
        command.pre_exec(move || {
            for descriptor in 0..3 {
                if closed & (1 << descriptor) != 0 {
                    libc::close(descriptor);
                }
            }
            Ok(())
        })
    }
}
