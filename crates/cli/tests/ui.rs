#[expect(
    dead_code,
    reason = "shared by every cli test target, each of which uses a subset"
)]
#[expect(
    unused_imports,
    reason = "harness = false strips the shared module's #[test] probe that uses the imports"
)]
mod support;
mod ui_support;

use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args = match ui_support::parse_args(env::args().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    let tree = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ui");
    let installation = support::Installation::stage("ui");
    if cfg!(feature = "llvm") {
        support::install_runtime_archive(&installation.root);
    }
    let mut out = std::io::stdout();
    ui_support::run(ui_support::Config {
        tree: &tree,
        rill: &installation.root.join("bin/rill"),
        work: &installation.root,
        llvm: cfg!(feature = "llvm"),
        filter: args.filter.as_deref(),
        bless: args.bless,
        ci: env::var_os("CI").is_some(),
        threads: args.threads,
        out: &mut out,
    })
}
