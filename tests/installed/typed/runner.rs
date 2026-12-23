use compiler::analysis::{AnalysisLimits, Run, typed::analyze_typed};
use compiler::loader::{self, InstalledRequest, Limits};
use std::{env, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(entry) = args
        .next()
        .map(PathBuf::from)
        .filter(|_| args.next().is_none())
    else {
        eprintln!("usage: m4_8_installed <entry.rill>");
        return ExitCode::FAILURE;
    };
    let mut accepted = true;
    for test_mode in [false, true] {
        let mode = if test_mode { "test" } else { "normal" };
        let graph = match loader::load_installed(InstalledRequest {
            entry: entry.clone(),
            target: env!("RILL_ANALYSIS_TARGET").into(),
            options: Default::default(),
            limits: Limits::default(),
            test_mode,
        }) {
            Ok(graph) => graph,
            Err(Run::ResourceLimit(limited)) => {
                eprintln!(
                    "{mode}: installed capture failed: ResourceLimit: {}",
                    limited.message
                );
                accepted = false;
                continue;
            }
            Err(Run::Finished(failure)) => {
                eprintln!(
                    "{mode}: installed capture failed: {:?}: {}",
                    failure.kind, failure.message
                );
                for finding in failure.findings {
                    eprintln!(
                        "  {}: {} ({})",
                        finding.code,
                        finding.message,
                        finding.span.as_ref().map_or_else(String::new, |span| {
                            String::from_utf8_lossy(span.bytes()).into_owned()
                        }),
                    );
                }
                accepted = false;
                continue;
            }
        };
        let report = match analyze_typed(&graph, AnalysisLimits::default()) {
            Run::Finished(report) => report,
            Run::ResourceLimit(limited) => {
                eprintln!("{mode}: resource limit; {:?}", limited.statistics());
                accepted = false;
                continue;
            }
        };
        eprintln!(
            "{mode}: {:?}; core blockers: {:?}",
            report.completion(),
            report.core_blockers()
        );
        if let Some(receipt) = report.receipt() {
            println!(
                "{mode}: typed receipt; not performed: {:?}",
                receipt.not_performed()
            );
        } else {
            accepted = false;
        }
        for finding in report.bodies().findings() {
            eprintln!(
                "  {}:{}: {:?}",
                finding.site.module.path,
                finding.site.span.start(),
                finding.kind
            );
        }
        for obligation in report.bodies().obligations() {
            eprintln!(
                "  {}:{}: {:?}",
                obligation.site.module.path,
                obligation.site.span.start(),
                obligation.reason
            );
        }
        if let Some(uses) = report.result_use() {
            for witness in uses.discards() {
                eprintln!(
                    "  {}:{}: {}",
                    witness.discard.module.path,
                    witness.discard.span.start(),
                    witness.code()
                );
            }
            for pending in uses.pending() {
                eprintln!(
                    "  {}:{}: {:?}",
                    pending.site.module.path,
                    pending.site.span.start(),
                    pending.blocker
                );
            }
        }
    }
    if accepted {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
