use super::*;
use compiler::analysis::{
    QueryError,
    ownership::lower_root,
    typed::{Primitive, PrimitiveProvider, PrimitiveRole},
};

const I32_EQ: &str = "implement eq(left: &i32, right: &i32): bool { return *left == *right; }";

fn compare_module(graph: &loader::Graph) -> &loader::Module {
    graph
        .modules()
        .iter()
        .find(|module| module.key.origin == Origin::Standard && module.key.path == "compare.rill")
        .unwrap()
}

fn provider<'g>(typed: &TypedReport<'g>) -> Option<PrimitiveProvider<'g>> {
    typed
        .primitive_providers()
        .iter()
        .copied()
        .find(|provider| {
            provider.role == PrimitiveRole::Equality && provider.primitive == Primitive::I32
        })
}

fn report_for<'a, 'g>(report: &'a GraphReport<'g>, owner: BodyOwner<'_>) -> &'a RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| root.owner() == owner)
        .unwrap()
}

#[test]
fn installed_i32_equality_checks_the_loaded_source_root() {
    fixture(
        "graph::scalar_comparison::installed_i32_equality_checks_the_loaded_source_root",
        &[HELPER],
        |_, request, graph, receipt, typed| {
            let compare = compare_module(graph);
            let provider = provider(typed).unwrap();
            assert!(provider.binding.is_none());
            assert!(std::ptr::eq(
                provider.family,
                &typed.equality_role().unwrap().id
            ));
            assert_eq!(provider.implementation.id.module, compare.key);
            let owner = BodyOwner::Declaration(&provider.implementation.id);
            let run_target_raw = |limits| lower_root(receipt, compare, owner, limits).unwrap();
            let run_target =
                |limits| run_target_raw(limits).expect_finished("the root lowering finishes");
            let run_graph_raw = |limits| analyze_ownership(receipt, limits);
            let run_graph =
                |limits| run_graph_raw(limits).expect_finished("the ownership run finishes");
            let target = run_target(AnalysisLimits::default());
            let report = run_graph(AnalysisLimits::default());
            let root = report_for(&report, owner);
            assert_eq!(root.site().span.bytes(), I32_EQ.as_bytes());
            assert_eq!(report.completion(), GraphCompletion::Incomplete);
            assert!(report.findings().is_empty());
            assert_eq!(target.completion(), Completion::Checked);
            assert_eq!(root.ordinary_completion(), Completion::Checked);
            assert!(root.dependencies().is_empty());
            assert!(matches!(root.enabled_frame(), Delivery::Unresolved));
            assert!(matches!(root.selected_call(), Delivery::Unresolved));
            assert!(matches!(
                root.replacement_cancellation(),
                Delivery::Unresolved
            ));
            assert_equality_body(target.mir().unwrap());
            assert_equality_body(root.ordinary_mir().unwrap());

            let other_implementations = report.roots().iter().filter(|root| {
                root.site().module == &compare.key && root.owner() != owner
                    && matches!(root.owner(), BodyOwner::Declaration(id) if id.kind == Implementation)
            });
            for other in other_implementations {
                assert_pending(&report, receipt, compare, other.owner());
            }
            let foreign = loader::load_installed(request.clone()).unwrap();
            let foreign_compare = compare_module(&foreign);
            let foreign_id = &foreign_compare
                .declarations
                .iter()
                .find(|d| {
                    d.id.start == provider.implementation.id.start && d.id.kind == Implementation
                })
                .unwrap()
                .id;
            assert!(matches!(
                lower_root(
                    receipt,
                    compare,
                    BodyOwner::Declaration(foreign_id),
                    AnalysisLimits::default()
                ),
                Err(QueryError::InvalidRequest)
            ));
            assert!(matches!(
                lower_root(receipt, foreign_compare, owner, AnalysisLimits::default()),
                Err(QueryError::InvalidRequest)
            ));
        },
    );
}

#[test]
fn other_compare_bodies_stay_incomplete_at_their_declaration() {
    fixture(
        "graph::scalar_comparison::other_compare_bodies_stay_incomplete_at_their_declaration",
        &[HELPER],
        |_, _, graph, receipt, typed| {
            let compare = compare_module(graph);
            let equality = provider(typed).unwrap().implementation;
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_eq!(report.completion(), GraphCompletion::Incomplete);
            let others = compare
                .declarations
                .iter()
                .filter(|d| d.id.kind == Implementation && !std::ptr::eq(*d, equality))
                .collect::<Vec<_>>();
            assert_eq!(others.len(), 13);
            for other in others {
                let owner = BodyOwner::Declaration(&other.id);
                let target = lower_root(receipt, compare, owner, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the root lowering finishes");
                assert_eq!(target.completion(), Completion::Incomplete);
                assert!(target.mir().is_none() && target.findings().is_empty());
                assert_eq!(
                    target.blocked_at().unwrap().span.bytes(),
                    other.span.bytes()
                );
                let root = report_for(&report, owner);
                assert_eq!(root.ordinary_completion(), Completion::Incomplete);
                assert!(root.ordinary_mir().is_none());
                assert_eq!(root.blocked_at().unwrap().span.bytes(), other.span.bytes());
            }
        },
    );
}

fn assert_equality_body(mir: &Mir<'_>) {
    assert!(mir.cancellation().is_none());
    let path = straight_blocks(mir, mir.entry);
    let operations: Vec<_> = path
        .iter()
        .map(|block| &block.operation)
        .filter(|op| !matches!(op, Operation::None))
        .collect();
    let [
        Operation::CopyReferent {
            from: left_ref,
            into: left_value,
        },
        Operation::CopyReferent {
            from: right_ref,
            into: right_value,
        },
        Operation::EqualI32 { left, right, into },
        Operation::Export(exported),
        Operation::Cleanup(cleanup),
    ] = operations.as_slice()
    else {
        panic!(
            "expected two referent reads, comparison, export and descriptor cleanup: {operations:?}"
        );
    };
    assert_eq!(left_ref.root.span.bytes(), b"left: &i32");
    assert_eq!(right_ref.root.span.bytes(), b"right: &i32");
    assert_eq!(left_value.root.span.bytes(), b"*left");
    assert_eq!(right_value.root.span.bytes(), b"*right");
    assert_eq!(left.root.node, left_value.root.node);
    assert_eq!(right.root.node, right_value.root.node);
    assert_eq!(into.root.span.bytes(), b"*left == *right");
    assert_eq!(into.root.node, exported.root.node);
    assert!(
        matches!(cleanup.as_slice(), [Obligation::EndStorage(right), Obligation::EndStorage(left)]
        if right.root.node == right_ref.root.node && left.root.node == left_ref.root.node)
    );
    assert_eq!(path.last().unwrap().terminator, Terminator::Return);
}

fn assert_pending<'g>(
    report: &GraphReport<'g>,
    receipt: &TypedReceipt<'_, 'g>,
    compare: &'g loader::Module,
    owner: BodyOwner<'_>,
) {
    let target = lower_root(receipt, compare, owner, AnalysisLimits::default())
        .unwrap()
        .expect_finished("the root lowering finishes");
    assert_eq!(target.completion(), Completion::Incomplete);
    assert!(target.blocked_at().is_some() && target.mir().is_none());
    let root = report_for(report, owner);
    assert_eq!(root.ordinary_completion(), Completion::Incomplete);
    assert!(root.blocked_at().is_some() && root.ordinary_mir().is_none());
}

#[test]
fn altered_or_missing_installed_equality_cannot_reuse_the_pin() {
    installed(
        "graph::scalar_comparison::altered_or_missing_installed_equality_cannot_reuse_the_pin",
        |request| {
            fs::write(&request.entry, "import std::compare::eq;\n").unwrap();
            let path = request.entry.with_file_name("../lib/rill/std/compare.rill");
            let original = fs::read_to_string(&path).unwrap();
            assert!(original.contains(I32_EQ));
            for variant in [
                I32_EQ.replace("*left == *right", "*left != *right"),
                I32_EQ.replace("*left == *right", "*right == *left"),
                String::new(),
            ] {
                fs::write(&path, original.replace(I32_EQ, &variant)).unwrap();
                for test_mode in [false, true] {
                    let error = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap_err()
                    .expect_finished("the load finishes within its budget");
                    assert_eq!(error.kind, loader::FailureKind::InstallationUnavailable);
                    assert_eq!(error.message, "installed source differs from toolchain pin");
                    assert_eq!(error.path.unwrap().file_name().unwrap(), "compare.rill");
                }
            }
            fs::write(path, original).unwrap();
        },
    );
}
