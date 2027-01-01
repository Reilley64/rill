use compiler::loader::{self, InstalledRequest};
use std::process::Command;

const TARGET: &str = env!("RILL_HOST_TARGET");
const ROOT_ENV: &str = "RILL_TAIL_INDEX_ROOT";

const SOURCE: &str = "enum C { Red, Green }
function f(c: C, n: i32): i32 { if (n == 0i32) { return 0i32; } return match (c) { C.Red => f(C.Green, n - 1i32), C.Green => f(C.Red, n - 1i32) }; }
let r = f(C.Red, 10i32);
";

#[test]
fn a_function_with_several_self_calls_builds_one_index() {
    let Some(root) = std::env::var_os(ROOT_ENV) else {
        stage_and_rerun();
        return;
    };
    let root = std::path::PathBuf::from(root);
    count_index_builds(&root);
}

fn stage_and_rerun() {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("tail-index");
    let _ = std::fs::remove_dir_all(&root);
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let std = root.join("lib/rill/std");
    let runtime = root.join("lib/rill/runtime").join(TARGET);
    for directory in [&root.join("bin"), &root.join("app"), &std, &runtime] {
        std::fs::create_dir_all(directory).unwrap();
    }
    for name in include_str!("../../../tests/installed/typed/stdlib-sources.txt")
        .lines()
        .chain(include_str!("../../../tests/installed/typed/routine-sources.txt").lines())
    {
        std::fs::create_dir_all(std.join(name).parent().unwrap()).unwrap();
        std::fs::copy(repo.join("stdlib").join(name), std.join(name)).unwrap();
    }
    std::fs::copy(
        repo.join("runtime/error/src/lib.rs"),
        runtime.join("error.rs"),
    )
    .unwrap();
    std::fs::write(
        runtime.join("librill_ownership.rlib"),
        compiler::loader::pinned_ownership_archive(),
    )
    .unwrap();
    std::fs::write(root.join("app/main.rill"), SOURCE).unwrap();

    let probe = root.join("bin/probe");
    rill_test_support::stage_current_exe(&probe).unwrap();
    let output = rill_test_support::run_staged(
        Command::new(&probe)
            .args([
                "--exact",
                "a_function_with_several_self_calls_builds_one_index",
                "--include-ignored",
                "--nocapture",
            ])
            .env(ROOT_ENV, &root)
            .current_dir(root.join("app")),
    )
    .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn count_index_builds(root: &std::path::Path) {
    use compiler::analysis::AnalysisLimits;
    use compiler::analysis::compilable::{Compilability, ProgramAnalysis};
    use compiler::analysis::typed::analyze_typed;

    let request = InstalledRequest {
        entry: root.join("app/main.rill"),
        target: TARGET.into(),
        options: Default::default(),
        test_mode: false,
        limits: Default::default(),
    };
    let graph = loader::load_installed(request).expect("the program loads");
    let typed =
        analyze_typed(&graph, AnalysisLimits::default()).expect_finished("the program is analyzed");
    let analysis = ProgramAnalysis::new(&graph, &typed, AnalysisLimits::default());
    let program = match analysis.compilability() {
        Compilability::Compilable(program) => program,
        Compilability::Blocked(blocker) => {
            panic!("the program is compilable: {blocker:?}")
        }
    };
    let before = compiler::analysis::ownership::definitions_built();
    codegen_llvm::emit_object(
        &graph,
        &typed,
        &program,
        64 * 1024,
        &root.join("app/program.o"),
    )
    .expect("the object is emitted");
    let built = compiler::analysis::ownership::definitions_built() - before;
    assert_eq!(
        built, 1,
        "the function with two self calls builds one shared index; the startup's call stops at the target clause"
    );
}
