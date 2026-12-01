use std::{
    io,
    os::unix::process::ExitStatusExt,
    path::Path,
    process::{Command, ExitStatus, Output},
    time::{Duration, Instant},
};

pub(crate) fn describe_failure(
    program: &Path,
    status: ExitStatus,
    elapsed: Duration,
    stdout: &str,
    stderr: &str,
) -> String {
    let cause = match (status.code(), status.signal()) {
        (Some(code), _) => format!("exit code {code}"),
        (None, Some(signal)) => format!("signal {signal}, core dumped: {}", status.core_dumped()),
        (None, None) => "no exit code and no signal".to_owned(),
    };
    format!(
        "probe child {} failed with {cause} after {elapsed:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        program.display()
    )
}

pub(crate) fn run_copied_probe(command: &mut Command) -> io::Result<Output> {
    rill_test_support::stage_current_exe(Path::new(command.get_program()))?;
    let started = Instant::now();
    let output = rill_test_support::run_staged(command)?;
    let elapsed = started.elapsed();
    if std::env::var_os("RILL_M5_PROBE_VERBOSE").is_some() {
        print!("{}", String::from_utf8_lossy(&output.stdout));
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        describe_failure(
            Path::new(command.get_program()),
            output.status,
            elapsed,
            &stdout,
            &String::from_utf8_lossy(&output.stderr)
        )
    );
    assert!(
        stdout.contains("running 1 test\n") && stdout.contains("test result: ok. 1 passed;"),
        "probe child ran no test or more than one:\n{stdout}"
    );
    Ok(output)
}
