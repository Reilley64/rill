use super::*;
use compiler::analysis::ownership::DependencyContract;

struct Case {
    text: &'static str,
    typed_stats: Triple,
    graph: (GraphCompletion, Triple),
    roots: &'static [Root],
}

fn check(test: &str, cases: &[Case]) {
    installed(test, |request| {
        for (index, case) in cases.iter().enumerate() {
            fs::write(&request.entry, format!("{IMPORTS}\n{}", case.text)).unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let context = format!("case {index}, test_mode {test_mode}");
                assert_eq!(typed.completion(), TypedCompletion::Checked, "{context}");
                crate::limit::assert_stats(&typed, statistics(case.typed_stats), &context);
                check_receipt(
                    &context,
                    &typed,
                    application(&graph),
                    case.graph,
                    case.roots,
                );
            }
        }
    });
}

fn application(graph: &loader::Graph) -> &loader::Module {
    graph
        .modules()
        .iter()
        .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
        .unwrap()
}

fn place(place: &compiler::analysis::ownership::Place<'_>) -> String {
    let root = String::from_utf8_lossy(place.root.span.bytes()).into_owned();
    match place.field() {
        Some(field) => format!("{root}.{}", field.name.as_deref().unwrap()),
        None => root,
    }
}

fn sequence(mir: &Mir<'_>) -> Vec<String> {
    let blocks = straight_blocks(mir, mir.entry);
    assert!(matches!(
        blocks.last().unwrap().terminator,
        Terminator::Return
    ));
    let mut events = Vec::new();
    for block in blocks {
        match &block.operation {
            Operation::None => {}
            Operation::Copy {
                from,
                into: Some(into),
            } => events.push(format!("copy {} -> {}", place(from), place(into))),
            Operation::FormatI32Template { holes, into } => events.push(format!(
                "format [{}] -> {}",
                holes.iter().map(place).collect::<Vec<_>>().join(", "),
                place(into)
            )),
            Operation::Export(value) => events.push(format!("export {}", place(value))),
            Operation::Cleanup(actions) => {
                for action in actions {
                    events.push(match action {
                        Obligation::EndStorage(value) => format!("end {}", place(value)),
                        Obligation::ReleaseGuard { operand, .. } => {
                            format!("release {}", place(operand))
                        }
                        other => panic!("unexpected cleanup {other:?}"),
                    });
                }
            }
            other => panic!("unexpected operation {other:?}"),
        }
    }
    events
}

#[test]
fn interpolation_reads_end_before_the_guard_is_released_once() {
    installed(
        "rfc_cases::o20::interpolation_reads_end_before_the_guard_is_released_once",
        |request| {
            fs::write(&request.entry, format!("{IMPORTS}\n{}", O20[0].text)).unwrap();
            let expected = [
                "copy outer: Outer.value -> outer.value",
                "copy outer: Outer.value -> outer.value",
                "format [outer.value, outer.value] -> `${outer.value}-${outer.value}`",
                "export `${outer.value}-${outer.value}`",
                "end outer: Outer.value",
                "release outer: Outer.lock",
                "end outer: Outer",
            ];
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().unwrap();
                let module = application(&graph);
                let render = module
                    .declarations
                    .iter()
                    .find(|d| {
                        d.id.kind == DeclarationKind::Function
                            && d.name.as_deref() == Some("render")
                    })
                    .unwrap();
                let targeted = lower_body(&receipt, module, &render.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(targeted.completion(), Completion::Checked);
                assert_eq!(sequence(targeted.mir().unwrap()), expected);

                let report = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                let root = report
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == render.node)
                    .unwrap();
                assert_eq!(root.ordinary_completion(), Completion::Checked);
                assert_eq!(sequence(root.ordinary_mir().unwrap()), expected);
                let [edge] = root.dependencies() else {
                    panic!("{:?}", root.dependencies())
                };
                assert!(matches!(
                    edge.contract,
                    DependencyContract::ProtectedRelease { .. }
                ));
            }
        },
    );
}

#[test]
fn incomplete_interpolation_caps_now_give_resource_limit() {
    installed(
        "rfc_cases::o20::incomplete_interpolation_caps_now_give_resource_limit",
        |request| {
            fs::write(&request.entry, format!("{IMPORTS}\n{}", O20[0].text)).unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().unwrap();
                let module = application(&graph);
                let render = module
                    .declarations
                    .iter()
                    .find(|d| {
                        d.id.kind == DeclarationKind::Function
                            && d.name.as_deref() == Some("render")
                    })
                    .unwrap();
                let (old, _) = limits(statistics((2230, 81, 3)));
                let limited = lower_body(&receipt, module, &render.id, old).unwrap();
                crate::limit::assert_body_limit(&limited);
                let (old, _) = limits(statistics((186364, 4176, 5)));
                let limited = analyze_ownership(&receipt, old);
                crate::limit::assert_graph_limit(&limited);
            }
        },
    );
}

#[test]
fn admitted_interpolation_forms_check() {
    check(
        "rfc_cases::o20::admitted_interpolation_forms_check",
        &[
            Case {
                text: r#"
type Outer = { lock: LockGuard<i32>; value: i32; }
function render(outer: Outer): string { return `${(outer.value)}-${((outer.value))}`; }
"#,
                typed_stats: (437669, 56311, 12),
                graph: (GraphCompletion::Incomplete, (191796, 5195, 6)),
                roots: &[Root {
                    name: "render",
                    want: Want::Checked,
                    graph: None,
                    stats: (2536, 218, 6),
                }],
            },
            Case {
                text: r#"
type Outer = { lock: LockGuard<i32>; value: i32; }
function render(outer: Outer): string { return (`${outer.value}-${outer.value}`); }
"#,
                typed_stats: (437600, 56274, 12),
                graph: (GraphCompletion::Incomplete, (191669, 5193, 5)),
                roots: &[Root {
                    name: "render",
                    want: Want::Checked,
                    graph: None,
                    stats: (2529, 216, 5),
                }],
            },
            Case {
                text: r#"
type Outer = { lock: LockGuard<i32>; value: i32; }
function render(outer: Outer): string { let text = `${outer.value}`; return text; }
"#,
                typed_stats: (436675, 56081, 12),
                graph: (GraphCompletion::Incomplete, (191659, 5222, 5)),
                roots: &[Root {
                    name: "render",
                    want: Want::Checked,
                    graph: None,
                    stats: (2578, 245, 4),
                }],
            },
            Case {
                text: r#"
type Outer = { lock: LockGuard<i32>; value: i32; }
function render(outer: Outer): void { `${outer.value}`; }
"#,
                typed_stats: (436591, 56042, 12),
                graph: (GraphCompletion::Incomplete, (191402, 5152, 5)),
                roots: &[Root {
                    name: "render",
                    want: Want::Checked,
                    graph: None,
                    stats: (2442, 175, 4),
                }],
            },
            Case {
                text: r#"
type Outer = { lock: LockGuard<i32>; value: i32; }
function render(again: bool, outer: Outer): string { while (again) { return `${outer.value}`; } return "none"; }
"#,
                typed_stats: (437023, 56135, 12),
                graph: (GraphCompletion::Incomplete, (192029, 5297, 6)),
                roots: &[Root {
                    name: "render",
                    want: Want::Checked,
                    graph: None,
                    stats: (2706, 320, 6),
                }],
            },
            Case {
                text: r#"
function render(value: i32): string { return `${value}-${1i32}`; }
"#,
                typed_stats: (435698, 56097, 12),
                graph: (GraphCompletion::Incomplete, (190823, 5098, 5)),
                roots: &[Root {
                    name: "render",
                    want: Want::Checked,
                    graph: None,
                    stats: (2077, 122, 4),
                }],
            },
        ],
    );
}

#[test]
fn unsupported_holes_keep_their_parent_caps() {
    check(
        "rfc_cases::o20::unsupported_holes_keep_their_parent_caps",
        &[
            Case {
                text: r#"
type Flagged = { lock: LockGuard<i32>; ready: bool; }
function render(outer: Flagged): string { return `${outer.ready}`; }
"#,
                typed_stats: (436604, 56044, 12),
                graph: (GraphCompletion::Incomplete, (191182, 5055, 5)),
                roots: &[Root {
                    name: "render",
                    want: Want::Incomplete {
                        blocker: r####"`${outer.ready}`"####,
                    },
                    graph: None,
                    stats: (2251, 79, 3),
                }],
            },
            Case {
                text: r#"
type Named = { lock: LockGuard<i32>; name: string; }
function render(outer: Named): string { return `${outer.name}`; }
"#,
                typed_stats: (436607, 56044, 12),
                graph: (GraphCompletion::Incomplete, (191182, 5055, 5)),
                roots: &[Root {
                    name: "render",
                    want: Want::Incomplete {
                        blocker: r####"`${outer.name}`"####,
                    },
                    graph: None,
                    stats: (2251, 79, 3),
                }],
            },
            Case {
                text: r#"
type Outer = { lock: LockGuard<i32>; value: i32; }
function render(outer: Outer): string { return `${outer.value + outer.value}`; }
"#,
                typed_stats: (437002, 56102, 12),
                graph: (GraphCompletion::Incomplete, (191368, 5058, 5)),
                roots: &[Root {
                    name: "render",
                    want: Want::Incomplete {
                        blocker: r####"`${outer.value + outer.value}`"####,
                    },
                    graph: None,
                    stats: (2257, 82, 3),
                }],
            },
            Case {
                text: r#"
type Outer = { lock: LockGuard<i32>; value: i32; }
function twice(value: i32): i32 { return value; }
function render(outer: Outer): string { return `${twice(outer.value)}`; }
"#,
                typed_stats: (438656, 56168, 12),
                graph: (GraphCompletion::Incomplete, (191893, 5132, 5)),
                roots: &[
                    Root {
                        name: "twice",
                        want: Want::Checked,
                        graph: None,
                        stats: (2014, 83, 3),
                    },
                    Root {
                        name: "render",
                        want: Want::Incomplete {
                            blocker: r####"`${twice(outer.value)}`"####,
                        },
                        graph: None,
                        stats: (2265, 86, 3),
                    },
                ],
            },
            Case {
                text: r#"
type Outer = { lock: LockGuard<i32>; value: i32; }
function render(outer: &Outer): string { return `${outer.value}`; }
"#,
                typed_stats: (436589, 56053, 12),
                graph: (GraphCompletion::Incomplete, (190875, 4997, 5)),
                roots: &[Root {
                    name: "render",
                    want: Want::Incomplete {
                        blocker: r####"`${outer.value}`"####,
                    },
                    graph: None,
                    stats: (1884, 21, 3),
                }],
            },
        ],
    );
}

#[test]
fn interpolation_reads_each_hole_in_written_order_into_its_own_scratch() {
    probe(
        "rfc_cases::o20::interpolation_reads_each_hole_in_written_order_into_its_own_scratch",
        r#"
type Pair = { b: i32 };
function render(a: i32, record: Pair): string { return `${a}-${record.b}-${1i32}`; }
"#,
        |_, module, receipt| {
            let decl = module
                .declarations
                .iter()
                .find(|d| d.name.as_deref() == Some("render"))
                .unwrap();
            let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
            let mir = target.mir().unwrap();
            let path = outline(mir);
            assert_eq!(
                path[..5],
                [
                    "Copy @ a",
                    "Copy @ record.b",
                    "Initialize @ 1i32",
                    "FormatI32Template @ `${a}-${record.b}-${1i32}`",
                    "Export @ return `${a}-${record.b}-${1i32}`;",
                ]
            );
            assert!(
                path[5].starts_with("cleanup [end ")
                    && !path[5].contains("drop")
                    && !path[5].contains("release")
            );
            let holes: Vec<_> = straight_blocks(mir, mir.entry)
                .into_iter()
                .filter_map(|block| match &block.operation {
                    Operation::FormatI32Template { holes, .. } => Some(holes),
                    _ => None,
                })
                .collect();
            let [holes] = holes.as_slice() else {
                panic!("expected one formatting")
            };
            let scratch: Vec<_> = holes.iter().map(|hole| hole.root.node).collect();
            assert_eq!(
                holes.iter().map(place).collect::<Vec<_>>(),
                ["a", "record.b", "1i32"]
            );
            assert!(
                scratch[0] != scratch[1] && scratch[1] != scratch[2] && scratch[0] != scratch[2]
            );
        },
    );
}
