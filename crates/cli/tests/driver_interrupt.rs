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

use driver::Expectation;
use scratch::Scratch;
use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static CALLS: AtomicUsize = AtomicUsize::new(0);

const HELPER: &str = "RILL_DRIVER_INTERRUPT_HELPER";
const STARTED: &str = "RILL_DRIVER_INTERRUPT_STARTED";
const REPORT: &str = "RILL_DRIVER_INTERRUPT_REPORT";
const RECORDS: &str = "RILL_DRIVER_INTERRUPT_RECORDS";
const WAIT: &str = "printf 'out\\n\\001'; printf 'err\\n\\002' >&2; \
    echo $$ > \"$RILL_DRIVER_INTERRUPT_STARTED\"; exec /bin/sleep 30";
const POSSIBLE: &str = "printf 'rill-test 1\\nresult 0 pass\\nresult 1 fail\\n' >&3;";
const IMPOSSIBLE: &str =
    "printf 'rill-test 1\\nresult 0 pass\\nresult 5 pass\\nresult 1 fail\\n' >&3;";

fn main() {
    if std::env::var_os(HELPER).is_some() {
        helper();
    }
    let tests: [(&str, fn()); 5] = [
        (
            "an_interrupt_ends_the_program_keeps_the_results_and_exits_130",
            || interrupted(libc::SIGINT, 130, POSSIBLE, "Pass, Fail(None)"),
        ),
        (
            "a_termination_ends_the_program_keeps_the_results_and_exits_143",
            || interrupted(libc::SIGTERM, 143, POSSIBLE, "Pass, Fail(None)"),
        ),
        (
            "an_interrupt_during_an_impossible_stream_keeps_the_results_before_it_and_exits_130",
            || interrupted(libc::SIGINT, 130, IMPOSSIBLE, "Pass"),
        ),
        (
            "an_interrupt_and_a_termination_together_end_the_program_with_either_130_or_143",
            || together([libc::SIGINT, libc::SIGTERM]),
        ),
        (
            "a_termination_and_an_interrupt_together_end_the_program_with_either_130_or_143",
            || together([libc::SIGTERM, libc::SIGINT]),
        ),
    ];
    for (name, test) in tests {
        test();
        println!("test {name} ... ok");
    }
}

fn helper() -> ! {
    interrupt::exit_on_signals().unwrap();
    interrupt::report_signals();
    let scratch = Scratch::create().unwrap();
    let mut command = Command::new("/bin/sh");
    let script = format!("{} {WAIT}", std::env::var(RECORDS).unwrap());
    command.arg("-c").arg(script).current_dir(&scratch.0);
    let expectations: Vec<_> = (0..3)
        .map(|index| Expectation {
            location: format!("a.rill:{index}"),
            expression: format!("e{index}"),
        })
        .collect();
    let run = driver::run_tests(command, &expectations, false).unwrap();
    drop(scratch);
    fs::write(std::env::var_os(REPORT).unwrap(), format!("{run:?}")).unwrap();
    std::process::exit(i32::from(run.status));
}

fn interrupted(signal: i32, status: i32, records: &str, results: &str) {
    let root = std::env::temp_dir().join(format!(
        "rill-driver-interrupt-{}-{}",
        std::process::id(),
        CALLS.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    let temporary = root.join("tmp");
    fs::create_dir_all(&temporary).unwrap();
    let helper = root.join("helper");
    rill_test_support::stage_current_exe(&helper).unwrap();
    let started = root.join("started");
    let report = root.join("report");
    let mut command = Command::new(&helper);
    command
        .env(HELPER, "1")
        .env("TMPDIR", &temporary)
        .env(STARTED, &started)
        .env(REPORT, &report)
        .env(RECORDS, records);
    let mut child = rill_test_support::spawn_staged(&mut command).expect("start the helper");
    let deadline = Instant::now() + Duration::from_secs(60);
    let program: i32 = loop {
        if let Ok(text) = fs::read_to_string(&started)
            && let Some(pid) = text.strip_suffix('\n').and_then(|text| text.parse().ok())
        {
            break pid;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "the helper ended before the program started"
        );
        assert!(Instant::now() < deadline, "the program never started");
        std::thread::park_timeout(Duration::from_millis(10));
    };
    assert_eq!(
        fs::read_dir(&temporary).unwrap().count(),
        1,
        "one scratch directory"
    );
    let interrupted = Instant::now();
    // SAFETY: `kill` takes a process id and a signal number and touches no memory.
    let sent = unsafe { libc::kill(i32::try_from(child.id()).unwrap(), signal) };
    assert_eq!(sent, 0);
    let output = child.wait_with_output().unwrap();
    assert!(
        interrupted.elapsed() < Duration::from_secs(20),
        "the waiting program was not stopped"
    );
    assert_eq!(output.status.code(), Some(status), "{output:?}");
    assert_eq!(output.stdout, b"out\n\x01");
    assert_eq!(output.stderr, b"err\n\x02");
    assert_eq!(
        fs::read_to_string(&report).unwrap(),
        format!(
            "Run {{ report: Report {{ results: [{results}], live: [], summary: None, ending: Interrupted({signal}) }}, status: {status} }}"
        )
    );
    assert_eq!(
        fs::read_dir(&temporary).unwrap().count(),
        0,
        "a scratch directory is left"
    );
    // SAFETY: signal 0 only checks that the process id exists.
    let alive = unsafe { libc::kill(program, 0) } == 0;
    assert!(!alive, "the test program is still running");
    fs::remove_dir_all(&root).unwrap();
}

fn together(signals: [i32; 2]) {
    let root = std::env::temp_dir().join(format!(
        "rill-driver-interrupt-{}-{}",
        std::process::id(),
        CALLS.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    let temporary = root.join("tmp");
    fs::create_dir_all(&temporary).unwrap();
    let helper = root.join("helper");
    rill_test_support::stage_current_exe(&helper).unwrap();
    let started = root.join("started");
    let report = root.join("report");
    let mut command = Command::new(&helper);
    command
        .env(HELPER, "1")
        .env("TMPDIR", &temporary)
        .env(STARTED, &started)
        .env(REPORT, &report)
        .env(RECORDS, POSSIBLE);
    let mut child = rill_test_support::spawn_staged(&mut command).expect("start the helper");
    let deadline = Instant::now() + Duration::from_secs(60);
    let program: i32 = loop {
        if let Ok(text) = fs::read_to_string(&started)
            && let Some(pid) = text.strip_suffix('\n').and_then(|text| text.parse().ok())
        {
            break pid;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "the helper ended before the program started"
        );
        assert!(Instant::now() < deadline, "the program never started");
        std::thread::park_timeout(Duration::from_millis(10));
    };
    assert_eq!(
        fs::read_dir(&temporary).unwrap().count(),
        1,
        "one scratch directory"
    );
    let interrupted = Instant::now();
    for signal in signals {
        // SAFETY: `kill` takes a process id and a signal number and touches no memory.
        let sent = unsafe { libc::kill(i32::try_from(child.id()).unwrap(), signal) };
        assert_eq!(sent, 0);
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        interrupted.elapsed() < Duration::from_secs(20),
        "the waiting program was not stopped"
    );
    assert_eq!(output.stdout, b"out\n\x01");
    assert_eq!(output.stderr, b"err\n\x02");
    let text = fs::read_to_string(&report).unwrap();
    assert!(
        text.starts_with(
            "Run { report: Report { results: [Pass, Fail(None)], live: [], summary: None, ending: Interrupted("
        ),
        "{text}"
    );
    let recorded: i32 = text
        .split_once("ending: Interrupted(")
        .and_then(|(_, rest)| rest.split_once(')'))
        .and_then(|(number, _)| number.parse().ok())
        .unwrap_or_else(|| panic!("no interrupted signal in {text}"));
    assert!(
        recorded == libc::SIGINT || recorded == libc::SIGTERM,
        "{text}"
    );
    assert!(
        text.contains(&format!("}}, status: {} }}", 128 + recorded)),
        "{text}"
    );
    assert_eq!(output.status.code(), Some(128 + recorded), "{output:?}");
    assert_eq!(
        fs::read_dir(&temporary).unwrap().count(),
        0,
        "a scratch directory is left"
    );
    // SAFETY: signal 0 only checks that the process id exists.
    let alive = unsafe { libc::kill(program, 0) } == 0;
    assert!(!alive, "the test program is still running");
    fs::remove_dir_all(&root).unwrap();
}
