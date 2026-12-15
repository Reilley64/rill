use std::io;
use std::process::Command;

pub struct Expectation {
    pub location: String,
    pub expression: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Impossible {
    Header,
    Malformed,
    OutOfOrder,
    AfterSummary,
    SummaryCount,
    TruncatedLine,
    NoSummary,
    UnexpectedStatus(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Complete,
    Panicked,
    Signaled(i32),
    Impossible(Impossible),
    Interrupted(i32),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub results: Vec<Outcome>,
    pub summary: Option<u64>,
    pub ending: Ending,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Run {
    pub report: Report,
    pub status: u8,
}

pub fn run_tests(command: Command, expectations: &[Expectation]) -> io::Result<Run> {
    let _ = (command, expectations);
    Ok(Run {
        report: Report {
            results: Vec::new(),
            summary: None,
            ending: Ending::Complete,
        },
        status: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::Impossible::*;
    use super::Outcome::{Fail, Pass};
    use super::*;
    use crate::scratch::Scratch;
    use std::fs::{self, File};
    use std::process::Stdio;

    const OUT: &str = "out\\n\\001\\377x";
    const ERR: &str = "err\\n\\002\\376y";
    const OUT_BYTES: &[u8] = b"out\n\x01\xffx";
    const ERR_BYTES: &[u8] = b"err\n\x02\xfey";
    const HEADER: &str = "printf 'rill-test 1\\n' >&3;";

    fn expectations(count: usize) -> Vec<Expectation> {
        (0..count)
            .map(|index| Expectation {
                location: format!("a.rill:{}", index + 1),
                expression: format!("e{index}"),
            })
            .collect()
    }

    fn records(lines: &[&str]) -> String {
        let mut script = String::from(HEADER);
        for line in lines {
            script.push_str(&format!(" printf '{line}\\n' >&3;"));
        }
        script
    }

    struct Observed {
        run: Run,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        marker: bool,
    }

    fn observe_with_input(script: &str, count: usize, input: &str) -> Observed {
        let scratch = Scratch::create().unwrap();
        let path = scratch.0.clone();
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(format!("printf '{OUT}'; printf '{ERR}' >&2; {script}"))
            .current_dir(&path)
            .stdin(File::open(write_input(&path, input)).unwrap())
            .stdout(File::create(path.join("stdout")).unwrap())
            .stderr(File::create(path.join("stderr")).unwrap());
        let run = run_tests(command, &expectations(count)).unwrap();
        let observed = Observed {
            run,
            stdout: fs::read(path.join("stdout")).unwrap(),
            stderr: fs::read(path.join("stderr")).unwrap(),
            marker: path.join("done").exists(),
        };
        drop(scratch);
        assert!(!path.exists(), "the scratch directory is left behind");
        observed
    }

    fn write_input(directory: &std::path::Path, input: &str) -> std::path::PathBuf {
        let path = directory.join("stdin");
        fs::write(&path, input).unwrap();
        path
    }

    fn observe(script: &str, count: usize) -> Observed {
        let observed = observe_with_input(script, count, "");
        assert_eq!(observed.stdout, OUT_BYTES);
        assert_eq!(observed.stderr, ERR_BYTES);
        observed
    }

    fn run(script: &str, count: usize) -> Run {
        observe(script, count).run
    }

    fn report(results: &[Outcome], summary: Option<u64>, ending: Ending, status: u8) -> Run {
        Run {
            report: Report {
                results: results.to_vec(),
                summary,
                ending,
            },
            status,
        }
    }

    fn impossible(script: &str, count: usize, results: &[Outcome], reason: Impossible) {
        assert_eq!(
            run(script, count),
            report(results, None, Ending::Impossible(reason), 3),
            "{script}"
        );
    }

    #[test]
    fn exit_0_when_every_expectation_passes() {
        let script = records(&["result 0 pass", "result 1 pass", "summary 2"]);
        assert_eq!(
            run(&script, 2),
            report(&[Pass, Pass], Some(2), Ending::Complete, 0)
        );
    }

    #[test]
    fn exit_0_for_zero_tests() {
        assert_eq!(
            run(&records(&["summary 0"]), 0),
            report(&[], Some(0), Ending::Complete, 0)
        );
    }

    #[test]
    fn exit_1_when_an_expectation_is_false() {
        let script = records(&[
            "result 0 pass",
            "result 1 fail",
            "result 2 pass",
            "summary 3",
        ]);
        assert_eq!(
            run(&script, 3),
            report(&[Pass, Fail, Pass], Some(3), Ending::Complete, 1)
        );
    }

    #[test]
    fn exit_1_when_the_program_ends_with_status_101() {
        let script = format!("{} exit 101", records(&["result 0 pass"]));
        assert_eq!(run(&script, 2), report(&[Pass], None, Ending::Panicked, 1));
    }

    #[test]
    fn exit_1_when_status_101_follows_a_complete_summary() {
        let script = format!("{} exit 101", records(&["result 0 pass", "summary 1"]));
        assert_eq!(
            run(&script, 1),
            report(&[Pass], Some(1), Ending::Panicked, 1)
        );
    }

    #[test]
    fn exit_1_when_a_signal_ends_the_program() {
        let script = format!("{} kill -KILL $$", records(&["result 0 fail"]));
        assert_eq!(
            run(&script, 2),
            report(&[Fail], None, Ending::Signaled(libc::SIGKILL), 1)
        );
    }

    #[test]
    fn exit_1_when_a_signal_ends_the_program_after_a_complete_summary() {
        let script = format!("{} kill -TERM $$", records(&["result 0 pass", "summary 1"]));
        assert_eq!(
            run(&script, 1),
            report(&[Pass], Some(1), Ending::Signaled(libc::SIGTERM), 1)
        );
    }

    #[test]
    fn exit_1_when_a_signal_ends_the_program_before_any_record() {
        assert_eq!(
            run("kill -KILL $$", 1),
            report(&[], None, Ending::Signaled(libc::SIGKILL), 1)
        );
    }

    #[test]
    fn exit_3_for_a_first_line_other_than_the_header() {
        let script = "printf 'rill-test 2\\nsummary 0\\n' >&3;";
        impossible(script, 0, &[], Header);
        impossible("printf 'summary 0\\n' >&3;", 0, &[], Header);
    }

    #[test]
    fn exit_3_for_a_line_that_does_not_parse() {
        for line in [
            "result x pass",
            "result 0 maybe",
            "result 0",
            "result  0 pass",
            "rill-test 1",
            "bogus",
            "",
        ] {
            impossible(&records(&[line]), 1, &[], Malformed);
        }
    }

    #[test]
    fn exit_3_for_an_index_with_a_leading_zero_or_a_sign() {
        for index in ["00", "01", "+0", "-0", "0x0", "18446744073709551616"] {
            impossible(
                &records(&[&format!("result {index} pass")]),
                1,
                &[],
                Malformed,
            );
        }
    }

    #[test]
    fn exit_3_for_a_suffix_on_a_result_until_failure_operands_exist() {
        let script = records(&["result 0 fail left i32 1 right i32 2"]);
        impossible(&script, 1, &[], Malformed);
        impossible(&records(&["result 0 pass extra"]), 1, &[], Malformed);
    }

    #[test]
    fn exit_3_for_a_result_out_of_order() {
        impossible(&records(&["result 1 pass"]), 2, &[], OutOfOrder);
        impossible(
            &records(&["result 0 pass", "result 2 pass"]),
            3,
            &[Pass],
            OutOfOrder,
        );
    }

    #[test]
    fn exit_3_for_a_result_twice() {
        impossible(
            &records(&["result 0 pass", "result 0 pass"]),
            2,
            &[Pass],
            OutOfOrder,
        );
    }

    #[test]
    fn exit_3_for_a_result_at_or_past_the_count_discovered() {
        impossible(&records(&["result 0 pass"]), 0, &[], OutOfOrder);
        impossible(
            &records(&["result 0 pass", "result 1 pass"]),
            1,
            &[Pass],
            OutOfOrder,
        );
    }

    #[test]
    fn exit_3_for_a_record_after_the_summary() {
        for line in ["result 1 pass", "summary 1", "bogus"] {
            let script = records(&["result 0 pass", "summary 1", line]);
            assert_eq!(
                run(&script, 2),
                report(&[Pass], Some(1), Ending::Impossible(AfterSummary), 3),
                "{line}"
            );
        }
    }

    #[test]
    fn exit_3_for_a_summary_early() {
        let script = records(&["result 0 pass", "summary 1"]);
        assert_eq!(
            run(&script, 2),
            report(&[Pass], Some(1), Ending::Impossible(SummaryCount), 3)
        );
    }

    #[test]
    fn exit_3_for_a_summary_that_is_not_the_results_read() {
        let script = records(&["result 0 pass", "summary 2"]);
        assert_eq!(
            run(&script, 2),
            report(&[Pass], Some(2), Ending::Impossible(SummaryCount), 3)
        );
    }

    #[test]
    fn exit_3_for_end_of_file_inside_a_line() {
        let script = format!("{HEADER} printf 'result 0 pa' >&3;");
        impossible(&script, 1, &[], TruncatedLine);
        let script = format!("{} printf 'summary 1' >&3;", records(&["result 0 pass"]));
        impossible(&script, 1, &[Pass], TruncatedLine);
    }

    #[test]
    fn exit_3_for_exit_0_without_a_summary() {
        impossible(&records(&["result 0 pass"]), 1, &[Pass], NoSummary);
        impossible("exit 0", 1, &[], NoSummary);
    }

    #[test]
    fn exit_3_for_a_status_other_than_0_or_101_that_is_not_a_signal() {
        for status in [1, 2, 3, 100, 102, 130] {
            let script = format!("{} exit {status}", records(&["result 0 pass"]));
            impossible(&script, 1, &[Pass], UnexpectedStatus(status));
        }
        let script = format!("{} exit 7", records(&["result 0 pass", "summary 1"]));
        assert_eq!(
            run(&script, 1),
            report(&[Pass], Some(1), Ending::Impossible(UnexpectedStatus(7)), 3)
        );
    }

    #[test]
    fn exit_3_reads_to_end_of_file_and_reports_nothing_further() {
        let flood =
            "i=0; while [ $i -lt 3000 ]; do printf 'result 0 pass\\n' >&3; i=$((i+1)); done;";
        let script = format!(
            "{} {flood} printf 'result 1 pass\\nsummary 2\\n' >&3; : > done; exit 0",
            records(&["result 0 pass", "result 5 pass"])
        );
        let observed = observe(&script, 2);
        assert!(observed.marker, "the driver stopped reading the pipe");
        assert_eq!(
            observed.run,
            report(&[Pass], None, Ending::Impossible(OutOfOrder), 3)
        );
    }

    #[test]
    fn an_impossible_record_wins_over_the_way_the_program_ended() {
        let script = format!("{} exit 101", records(&["result 3 pass"]));
        impossible(&script, 2, &[], OutOfOrder);
        let script = format!("{} kill -KILL $$", records(&["result 3 pass"]));
        impossible(&script, 2, &[], OutOfOrder);
    }

    #[test]
    fn t11_the_report_holds_one_result_per_expectation_in_test_order() {
        let script = records(&[
            "result 0 fail",
            "result 1 pass",
            "result 2 fail",
            "summary 3",
        ]);
        let run = run(&script, 3);
        assert_eq!(run.report.results, [Fail, Pass, Fail]);
        impossible(
            &records(&["result 1 pass", "result 0 pass", "summary 2"]),
            2,
            &[],
            OutOfOrder,
        );
    }

    #[test]
    fn t12_the_report_is_what_the_program_sent() {
        let script = format!("{} exit 101", records(&["result 0 pass", "result 1 fail"]));
        assert_eq!(
            run(&script, 3),
            report(&[Pass, Fail], None, Ending::Panicked, 1)
        );
        let script = records(&[
            "result 0 pass",
            "result 0 fail",
            "result 1 fail",
            "summary 2",
        ]);
        impossible(&script, 2, &[Pass], OutOfOrder);
        let script = format!("{} kill -KILL $$", records(&["result 0 pass"]));
        assert_eq!(
            run(&script, 2),
            report(&[Pass], None, Ending::Signaled(libc::SIGKILL), 1)
        );
    }

    #[test]
    fn t13_success_needs_every_pass_the_summary_and_a_normal_exit() {
        let all = ["result 0 pass", "result 1 pass", "summary 2"];
        assert_eq!(run(&records(&all), 2).status, 0);
        assert_eq!(run(&records(&all[..2]), 2).status, 3);
        assert_eq!(run(&format!("{} exit 101", records(&all)), 2).status, 1);
        assert_eq!(
            run(&format!("{} kill -KILL $$", records(&all)), 2).status,
            1
        );
        assert_eq!(
            run(
                &records(&["result 0 pass", "result 1 fail", "summary 2"]),
                2
            )
            .status,
            1
        );
        assert_eq!(run(&records(&["summary 2"]), 2).status, 3);
    }

    #[test]
    fn t14_the_status_the_summary_and_the_records_agree() {
        let all = records(&["result 0 pass", "result 1 fail", "summary 2"]);
        let scripts = [
            records(&["result 0 pass", "result 1 pass", "summary 2"]),
            all.clone(),
            records(&["result 0 pass"]),
            format!("{all} exit 101"),
            format!("{all} kill -KILL $$"),
            records(&["result 0 pass", "summary 1"]),
            records(&["result 1 pass"]),
            "exit 0".to_owned(),
            "exit 101".to_owned(),
        ];
        for script in scripts {
            let run = run(&script, 2);
            assert!(matches!(run.status, 0 | 1 | 3), "{script}: {run:?}");
            let any_fail = run.report.results.contains(&Fail);
            assert!(!any_fail || run.status != 0, "{script}: {run:?}");
            if run.status == 0 {
                let counted = u64::try_from(run.report.results.len()).unwrap();
                assert_eq!(run.report.summary, Some(counted), "{script}");
                assert_eq!(run.report.ending, Ending::Complete, "{script}");
            }
            if let Some(summary) = run.report.summary
                && run.report.ending == Ending::Complete
            {
                assert_eq!(summary, u64::try_from(run.report.results.len()).unwrap());
            }
        }
        assert_eq!(run(&all, 2).status, 1);
    }

    #[test]
    fn t15_a_panic_is_reported_ended_early_and_exits_1_not_101() {
        let script = format!("{} printf 'panic: boom\\n' >&2; exit 101", records(&[]));
        let observed = observe_with_input(&script, 1, "");
        assert_eq!(observed.run, report(&[], None, Ending::Panicked, 1));
        let mut expected = ERR_BYTES.to_vec();
        expected.extend_from_slice(b"panic: boom\n");
        assert_eq!(observed.stderr, expected);
    }

    #[test]
    fn t16_the_counts_are_the_records_in_the_report() {
        let script = records(&["result 0 pass", "result 1 fail", "summary 2"]);
        let run = run(&script, 2);
        assert_eq!(
            run.report.summary,
            Some(u64::try_from(run.report.results.len()).unwrap())
        );
        assert_eq!(run.report.results.iter().filter(|r| **r == Pass).count(), 1);
        assert_eq!(
            self::run(&records(&["result 0 pass", "summary 5"]), 5),
            report(&[Pass], Some(5), Ending::Impossible(SummaryCount), 3)
        );
        assert_eq!(
            self::run(&records(&["summary 0"]), 2),
            report(&[], Some(0), Ending::Impossible(SummaryCount), 3)
        );
    }

    #[test]
    fn t17_an_empty_suite_reports_zero_tests() {
        let run = run(&records(&["summary 0"]), 0);
        assert_eq!(run, report(&[], Some(0), Ending::Complete, 0));
        assert!(run.report.results.is_empty());
        impossible("exit 0", 0, &[], NoSummary);
        impossible(
            &records(&["result 0 pass", "summary 1"]),
            0,
            &[],
            OutOfOrder,
        );
    }

    #[test]
    fn the_program_standard_streams_pass_through_unchanged() {
        let ends = [
            records(&["result 0 pass", "summary 1"]),
            records(&["result 0 fail", "summary 1"]),
            format!("{} exit 101", records(&[])),
            format!("{} kill -KILL $$", records(&["result 0 pass"])),
            records(&["bogus"]),
            "exit 9".to_owned(),
        ];
        for script in ends {
            let observed = observe_with_input(&format!("cat; {script}"), 1, "in\nput\x01");
            let mut stdout = OUT_BYTES.to_vec();
            stdout.extend_from_slice(b"in\nput\x01");
            assert_eq!(observed.stdout, stdout, "{script}");
            assert_eq!(observed.stderr, ERR_BYTES, "{script}");
        }
    }

    #[test]
    fn only_descriptor_3_carries_the_result_pipe_into_the_program() {
        let script = "for fd in 4 5 6 7 8 9 10 11 12; do if (: >&$fd) 2>/dev/null; then printf 'open %s ' $fd >&2; fi; done; \
             printf 'rill-test 1\\nsummary 0\\n' >&3;";
        let observed = observe_with_input(script, 0, "");
        assert_eq!(observed.run, report(&[], Some(0), Ending::Complete, 0));
        assert_eq!(observed.stderr, ERR_BYTES);
    }

    #[test]
    fn the_program_runs_with_the_streams_it_is_given_and_nothing_else_is_created() {
        let scratch = Scratch::create().unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(records(&["summary 0"]))
            .current_dir(&scratch.0)
            .stdin(Stdio::null());
        let run = run_tests(command, &[]).unwrap();
        assert_eq!(run.status, 0);
        assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 0);
    }
}
