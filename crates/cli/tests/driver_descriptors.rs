#![allow(
    dead_code,
    unused_imports,
    reason = "the module files are shared with the binary"
)]

#[path = "../src/driver.rs"]
mod driver;
#[path = "../src/interrupt.rs"]
mod interrupt;
#[path = "../src/scratch.rs"]
mod scratch;

use driver::{Ending, Report, Run};
use scratch::Scratch;
use std::fs::{self, File};
use std::process::Command;

const ERR_BYTES: &[u8] = b"err\n\x02\xfey";
const OUT_BYTES: &[u8] = b"out\n\x01\xffx";

fn main() {
    open_foreign_descriptors();
    close_every_descriptor_above_two();
    only_descriptor_3_carries_the_result_pipe_into_the_program();
    println!("test only_descriptor_3_carries_the_result_pipe_into_the_program ... ok");
}

fn open_foreign_descriptors() {
    for _ in 0..3 {
        // SAFETY: `dup` copies descriptor 2, which the process holds open for its whole life.
        let opened = unsafe { libc::dup(2) };
        assert!(opened > 2);
    }
}

fn close_every_descriptor_above_two() {
    let mut descriptors = Vec::new();
    for entry in fs::read_dir("/dev/fd").unwrap() {
        let name = entry.unwrap().file_name();
        let Ok(number) = name.to_string_lossy().parse::<libc::c_int>() else {
            continue;
        };
        if number > 2 {
            descriptors.push(number);
        }
    }
    for number in descriptors {
        // SAFETY: `close` releases a descriptor the listing reported open; EBADF means it is gone already.
        let status = unsafe { libc::close(number) };
        assert!(
            status == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EBADF),
            "closing descriptor {number}"
        );
    }
}

fn only_descriptor_3_carries_the_result_pipe_into_the_program() {
    let script = "for fd in 4 5 6 7 8 9; do if (: >&$fd) 2>/dev/null; then printf 'open %s ' $fd >&2; fi; done; \
         printf 'rill-test 1\\nsummary 0\\n' >&3;";
    let scratch = Scratch::create().unwrap();
    let path = scratch.0.clone();
    fs::write(path.join("stdin"), "").unwrap();
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(format!(
            "printf 'out\\n\\001\\377x'; printf 'err\\n\\002\\376y' >&2; {script}"
        ))
        .current_dir(&path)
        .stdin(File::open(path.join("stdin")).unwrap())
        .stdout(File::create(path.join("stdout")).unwrap())
        .stderr(File::create(path.join("stderr")).unwrap());
    let run = driver::run_tests(command, &[], false).unwrap();
    assert_eq!(
        run,
        Run {
            report: Report {
                results: Vec::new(),
                live: Vec::new(),
                summary: Some(0),
                ending: Ending::Complete,
            },
            status: 0,
        }
    );
    assert_eq!(fs::read(path.join("stdout")).unwrap(), OUT_BYTES);
    assert_eq!(fs::read(path.join("stderr")).unwrap(), ERR_BYTES);
    drop(scratch);
    assert!(!path.exists(), "the scratch directory is left behind");
}
