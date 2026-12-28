#[expect(
    dead_code,
    unused_imports,
    reason = "shared by every cli test target, each of which uses a subset"
)]
mod support;
mod ui_support;

use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut bless = false;
    let mut filter: Option<String> = None;
    for arg in env::args().skip(1) {
        match arg.as_str() {
            "--bless" => bless = true,
            other => {
                if filter.is_none() {
                    filter = Some(other.to_owned());
                } else {
                    eprintln!("error: more than one filter: {other}");
                    return ExitCode::from(2);
                }
            }
        }
    }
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
        filter: filter.as_deref(),
        bless,
        ci: env::var_os("CI").is_some(),
        out: &mut out,
    })
}
