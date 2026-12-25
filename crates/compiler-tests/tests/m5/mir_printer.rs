use super::*;
use compiler::analysis::ownership::{GraphReport, RootReport, analyze_ownership, print_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::loader::{self, DeclarationKind};

fn stage_fixture(request: &InstalledRequest, fixture: &str) {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5");
    let app = request.entry.parent().unwrap();
    for file in fs::read_dir(tests.join("legacy-caps").join(fixture)).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), app.join(file.file_name())).unwrap();
    }
}

fn root_named<'a, 'g>(
    graph: &'a loader::Graph,
    report: &'a GraphReport<'g>,
    module_path: &str,
    name: &str,
) -> &'a RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| {
            root.site().module.path == module_path
                && match root.owner() {
                    BodyOwner::Startup => false,
                    BodyOwner::Declaration(id) => graph
                        .modules()
                        .iter()
                        .find(|m| m.key.path == module_path)
                        .and_then(|m| m.declarations.iter().find(|d| &d.id == id))
                        .is_some_and(|d| {
                            d.name.as_deref() == Some(name)
                                && id.kind == DeclarationKind::Function
                        }),
                }
        })
        .expect("the named root exists")
}

#[test]
fn a_checked_root_prints_its_verdict_blocks_and_slots() {
    installed("mir_printer::a_checked_root_prints_its_verdict_blocks_and_slots", |request| {
        stage_fixture(&request, "baseline");
        let graph = loader::load_installed(request).unwrap();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        let receipt = typed.receipt().expect("the program type-checks");
        let report = analyze_ownership(&receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
        let root = root_named(&graph, &report, "checks.rill", "ready");
        let text = print_root(&graph, &report, root);
        assert_eq!(
            text,
            "\
checks.rill#Function:ready Checked
L1
  Initialize <true>
  Goto L1
  Export <true>
  Goto L1
  None
  Return
slot <true> : bool
enabled frame proved
  cancellation entry at checks.rill { return true; }
  entry delivery retains nothing
  entry delivery cleans nothing
selected call unresolved
forwarded call unresolved
replacement unresolved
"
        );
    });
}