use super::*;
use compiler::analysis::ownership::{GraphCompletion, analyze_ownership};

const SOURCE: &str = r#"
    import std::result::Err as fail;
    function marker(): Result<i32, i32> {
        let seed = fail<i32, i32>(7i32);
        let value = seed ? 9i32;
        return Result.Ok(value);
    }
    function after(flag: bool): bool { return flag; }
    function wrapsAfterRhs(input: Result<bool, i32>, tail: string): Result<bool, i32> {
        let flag = input ? (marker()?);
        return Result.Ok(after(flag));
    }
    function scalarWrap(input: Result<bool, i32>, tail: string): Result<bool, i32> {
        let flag = input ? 3i32;
        return Result.Ok(flag);
    }
    function carryFailure(source: Result<i32, i32>.Err): Result<i32, i32>.Err {
        return source;
    }
    function terminalRhs(input: Result<bool, i32>.Err, source: Result<i32, i32>.Err, tail: string): Result<bool, i32> {
        let _ = input ? (carryFailure(source)?);
        return Result.Ok(after(true));
    }
"#;

#[test]
fn wraps_after_rhs_has_no_graph_root_mir_only_because_of_the_retained_display_edge() {
    probe(
        "propagation::closeout::wraps_after_rhs_has_no_graph_root_mir_only_because_of_the_retained_display_edge",
        SOURCE,
        |_, module, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root_of = |name: &str| {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                let root = graph
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == decl.node)
                    .unwrap();
                (decl, root)
            };
            let blocked = |name: &str| {
                let (_, root) = root_of(name);
                root.blocked_at()
                    .map(|site| site.span.bytes().escape_ascii().to_string())
            };

            let (decl, root) = root_of("wrapsAfterRhs");
            let targeted = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the body lowering finishes");
            assert_eq!(targeted.completion(), Completion::Checked);
            assert!(targeted.mir().is_some());
            let stats = targeted.statistics();
            crate::limit::assert_triple(&targeted, (11_830, 2_019, 6), "");
            let exact = AnalysisLimits {
                max_work: stats.work,
                max_entries: stats.entries,
                max_depth: stats.max_depth,
            };
            let at_raw = |limits| lower_body(receipt, module, &decl.id, limits).unwrap();
            let at = |limits| at_raw(limits).expect_finished("the body lowering finishes");
            assert!(at(exact).mir().is_some());
            for short in [
                AnalysisLimits {
                    max_work: exact.max_work - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_entries: exact.max_entries - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_depth: exact.max_depth - 1,
                    ..exact
                },
            ] {
                let limited = at_raw(short);
                crate::limit::assert_body_limit(&limited);
            }
            assert_eq!(root.ordinary_completion(), Completion::Incomplete);
            assert!(root.ordinary_mir().is_none());
            assert_eq!(
                blocked("wrapsAfterRhs").as_deref(),
                Some("input ? (marker()?)")
            );

            assert_eq!(blocked("scalarWrap").as_deref(), Some("input ? 3i32"));
            let (_, root) = root_of("terminalRhs");
            assert_eq!(root.ordinary_completion(), Completion::Checked);
            assert!(root.ordinary_mir().is_some());

            assert_eq!(graph.completion(), GraphCompletion::Incomplete);
            assert!(graph.findings().is_empty());

            let s = graph.statistics();
            let exact = AnalysisLimits {
                max_work: s.work,
                max_entries: s.entries,
                max_depth: s.max_depth,
            };
            assert_pre_equality_graph_cap(receipt, (203_035, 7_345, 6));
            crate::limit::assert_triple(&graph, (208_307, 8_360, 6), "");
            let again =
                analyze_ownership(receipt, exact).expect_finished("the ownership run finishes");
            assert_eq!(again.completion(), GraphCompletion::Incomplete);
            for short in [
                AnalysisLimits {
                    max_work: exact.max_work - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_entries: exact.max_entries - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_depth: exact.max_depth - 1,
                    ..exact
                },
            ] {
                crate::limit::assert_graph_limit(&analyze_ownership(receipt, short));
            }
        },
    );
}
