use super::*;
use compiler::analysis::ownership::{BorrowedMemberBinding, Projection};

pub(super) struct Case {
    pub(super) text: &'static str,
    pub(super) graph: GraphCompletion,
    pub(super) roots: &'static [Root],
}

fn check(test: &str, cases: &[Case]) {
    installed(test, |request| check_cases(&request, cases));
}

pub(super) fn check_cases(request: &InstalledRequest, cases: &[Case]) {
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
            check_receipt(
                &context,
                &typed,
                application(&graph),
                case.graph,
                case.roots,
            );
        }
    }
}

pub(super) fn application(graph: &loader::Graph) -> &loader::Module {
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
            Operation::Initialize(value) => events.push(format!("init {}", place(value))),
            Operation::Copy {
                from,
                into: Some(into),
            } => events.push(format!("copy {} -> {}", place(from), place(into))),
            Operation::CallIntoTemporary {
                arguments, into, ..
            } => events.push(format!(
                "call [{}] -> {}",
                arguments.iter().map(place).collect::<Vec<_>>().join(", "),
                place(into)
            )),
            Operation::Borrow {
                source,
                holder,
                exclusive: false,
            } => events.push(format!("borrow {} -> {}", place(source), place(holder))),
            Operation::BorrowStatic { holder, .. } => {
                events.push(format!("borrow static -> {}", place(holder)))
            }
            Operation::BindBorrowedMember {
                descriptor,
                projection,
                into,
                binding: BorrowedMemberBinding::CopyScalar,
            } => {
                let [Projection::Field(field)] = projection.steps() else {
                    panic!("expected a single member projection");
                };
                events.push(format!(
                    "read {}.{} -> {}",
                    place(descriptor),
                    field.name.as_deref().unwrap(),
                    place(into)
                ));
            }
            Operation::Export(value) => events.push(format!("export {}", place(value))),
            Operation::Cleanup(actions) => {
                for action in actions {
                    events.push(match action {
                        Obligation::EndStorage(value) => format!("end {}", place(value)),
                        other => panic!("unexpected cleanup {other:?}"),
                    });
                }
            }
            other => panic!("unexpected operation {other:?}"),
        }
    }
    events
}

const SEQUENCES: &str = r#"
type Point = { x: i32; y: i32 };
function shifted(point: Point): Point { return point; }
function within(): i32 { return (&shifted(Point { x: 1, y: 2 })).x; }
function unused(): void { let view = &shifted(Point { x: 1, y: 2 }); }
function literal(): &string { return &"static"; }
function bound(): &string { let view = &"static"; return view; }
"#;

#[test]
fn borrowed_temporary_ends_with_its_statement_and_static_view_has_no_owner() {
    let producer = r#"shifted(Point { x: 1, y: 2 })"#;
    let temporary = |event: &str| event.replace("TEMP", producer);
    let fields = [
        "init Point { x: 1, y: 2 }.x",
        "init Point { x: 1, y: 2 }.y",
        "init Point { x: 1, y: 2 }",
    ];
    let borrowed: Vec<(&str, Vec<String>)> = vec![
        (
            "within",
            fields
                .iter()
                .map(|event| event.to_string())
                .chain(
                    [
                        "call [Point { x: 1, y: 2 }] -> TEMP",
                        "borrow TEMP -> &TEMP",
                        "read &TEMP.x -> (&TEMP).x",
                        "end &TEMP",
                        "end TEMP.y",
                        "end TEMP.x",
                        "end TEMP",
                        "export (&TEMP).x",
                    ]
                    .map(temporary),
                )
                .collect(),
        ),
        (
            "unused",
            fields
                .iter()
                .map(|event| event.to_string())
                .chain(
                    [
                        "call [Point { x: 1, y: 2 }] -> TEMP",
                        "borrow TEMP -> view",
                        "end TEMP.y",
                        "end TEMP.x",
                        "end TEMP",
                        "end view",
                    ]
                    .map(temporary),
                )
                .collect(),
        ),
        (
            "literal",
            vec![
                r#"borrow static -> &"static""#.to_string(),
                r#"export &"static""#.to_string(),
            ],
        ),
        (
            "bound",
            vec![
                "borrow static -> view".to_string(),
                "copy view -> view".to_string(),
                "export view".to_string(),
                "end view".to_string(),
            ],
        ),
    ];
    installed(
        "rfc_cases::o12::borrowed_temporary_ends_with_its_statement_and_static_view_has_no_owner",
        |request| {
            fs::write(&request.entry, format!("{IMPORTS}\n{SEQUENCES}")).unwrap();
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
                let whole = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                for (name, expected) in &borrowed {
                    let declaration = module
                        .declarations
                        .iter()
                        .find(|d| {
                            d.id.kind == DeclarationKind::Function
                                && d.name.as_deref() == Some(*name)
                        })
                        .unwrap();
                    let targeted =
                        lower_body(&receipt, module, &declaration.id, AnalysisLimits::default())
                            .unwrap()
                            .expect_finished("the body lowering finishes");
                    assert_eq!(targeted.completion(), Completion::Checked, "{name}");
                    assert!(targeted.findings().is_empty(), "{name}");
                    assert_eq!(&sequence(targeted.mir().unwrap()), expected, "{name}");
                    let root = whole
                        .roots()
                        .iter()
                        .find(|r| {
                            r.site().module == &module.key && r.site().node == declaration.node
                        })
                        .unwrap();
                    assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
                    assert_eq!(&sequence(root.ordinary_mir().unwrap()), expected, "{name}");
                }
            }
        },
    );
}

#[test]
fn read_through_a_stored_view_of_a_temporary_rejects_its_release() {
    const VIEW: &str = r####"
type Point = { x: i32; y: i32 };
function shifted(point: Point): Point { return point; }
function viewField(): i32 { let view = &shifted(Point { x: 1, y: 2 }); return view.x; }
"####;
    installed(
        "rfc_cases::o12::read_through_a_stored_view_of_a_temporary_rejects_its_release",
        |request| {
            check_cases(
                &request,
                &[Case {
                    text: VIEW,
                    graph: GraphCompletion::SourceRejected,
                    roots: &[
                        Root {
                            name: "shifted",
                            want: Want::Checked,
                            graph: None,
                        },
                        Root {
                            name: "viewField",
                            want: Want::Rejected {
                                code: "R0203",
                                site: r####"let view = &shifted(Point { x: 1, y: 2 });"####,
                                related: r####"&shifted(Point { x: 1, y: 2 })"####,
                            },
                            graph: None,
                        },
                    ],
                }],
            );
        },
    );
}

#[test]
fn admitted_forms_check_and_a_feasible_store_rejects() {
    check(
        "rfc_cases::o12::admitted_forms_check_and_a_feasible_store_rejects",
        &[Case {
            text: r####"
type Point = { x: i32; y: i32 };
function shifted(point: Point): Point { return point; }
function bare(): void { let view = &shifted(Point { x: 1, y: 2 }); }
function grouped(): i32 { return (((&((shifted(Point { x: 1, y: 2 })))))).x; }
function groupedLiteral(): &string { return &(("static")); }
function viaParam(p: Point): i32 { return (&shifted(p)).x; }
function second(): i32 { return (&shifted(Point { x: 1, y: 2 })).y; }
function looped(again: bool): i32 { while (again) { return (&shifted(Point { x: 1, y: 2 })).x; } return 0i32; }
function loopedLiteral(again: bool): &string { while (again) { return &"static"; } return &"other"; }
function constantDeadStore(): void { if (false) { let view = &shifted(Point { x: 1, y: 2 }); let later = view; } }
function liveStore(flag: bool): void { if (flag) { let view = &shifted(Point { x: 1, y: 2 }); let later = view; } }
function rawLiteral(): &string { return &r#"raw"#; }
function backtick(): &string { return &`tick`; }
function boundLiteral(): &string { let view = &"static"; return view; }
function literal(): &string { return &"static"; }
"####,
            graph: GraphCompletion::SourceRejected,
            roots: &[
                Root {
                    name: "shifted",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "bare",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "grouped",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "groupedLiteral",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "viaParam",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "second",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "looped",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "loopedLiteral",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "constantDeadStore",
                    want: Want::Rejected {
                        code: "R0203",
                        site: r####"let view = &shifted(Point { x: 1, y: 2 });"####,
                        related: r####"&shifted(Point { x: 1, y: 2 })"####,
                    },
                    graph: None,
                },
                Root {
                    name: "liveStore",
                    want: Want::Rejected {
                        code: "R0203",
                        site: r####"let view = &shifted(Point { x: 1, y: 2 });"####,
                        related: r####"&shifted(Point { x: 1, y: 2 })"####,
                    },
                    graph: None,
                },
                Root {
                    name: "rawLiteral",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "backtick",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "boundLiteral",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "literal",
                    want: Want::Checked,
                    graph: None,
                },
            ],
        }],
    );
}

#[test]
fn unsupported_siblings_keep_their_outcomes() {
    check(
        "rfc_cases::o12::unsupported_siblings_keep_their_outcomes",
        &[Case {
            text: r####"
type Point = { x: i32; y: i32 };
function shifted(point: Point): Point { return point; }
function copyOut(): Point { return *(&shifted(Point { x: 1, y: 2 })); }
function bound(): i32 { let x = (&shifted(Point { x: 1, y: 2 })).x; return x; }
function interpolated(n: i32): &string { return &`a${n}`; }
function number(): &i32 { return &1i32; }
function owner(): &string { let text = "x"; return &text; }
function flag(b: bool): &string { return &`a${b}`; }
"####,
            graph: GraphCompletion::SourceRejected,
            roots: &[
                Root {
                    name: "shifted",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "copyOut",
                    want: Want::Incomplete {
                        blocker: r####"*(&shifted(Point { x: 1, y: 2 }))"####,
                    },
                    graph: None,
                },
                Root {
                    name: "bound",
                    want: Want::Incomplete {
                        blocker: r####"(&shifted(Point { x: 1, y: 2 })).x"####,
                    },
                    graph: None,
                },
                Root {
                    name: "interpolated",
                    want: Want::Incomplete {
                        blocker: r####"`a${n}`"####,
                    },
                    graph: None,
                },
                Root {
                    name: "number",
                    want: Want::Incomplete {
                        blocker: r####"1i32"####,
                    },
                    graph: None,
                },
                Root {
                    name: "owner",
                    want: Want::Rejected {
                        code: "R0202",
                        site: r####"return &text;"####,
                        related: r####"text"####,
                    },
                    graph: None,
                },
                Root {
                    name: "flag",
                    want: Want::Incomplete {
                        blocker: r####"`a${b}`"####,
                    },
                    graph: None,
                },
            ],
        }],
    );
}

#[test]
fn text_record_results_stay_incomplete() {
    const TEXT: &str = r####"
type Named = { x: i32; label: string };
function named(): Named { return Named { x: 1, label: "a" }; }
function textRead(): i32 { return (&named()).x; }
function textBind(): void { let view = &named(); }
"####;
    installed(
        "rfc_cases::o12::text_record_results_stay_incomplete",
        |request| {
            check_cases(
                &request,
                &[Case {
                    text: TEXT,
                    graph: GraphCompletion::Incomplete,
                    roots: &[
                        Root {
                            name: "named",
                            want: Want::Checked,
                            graph: None,
                        },
                        Root {
                            name: "textRead",
                            want: Want::Incomplete {
                                blocker: r####"(&named()).x"####,
                            },
                            graph: None,
                        },
                        Root {
                            name: "textBind",
                            want: Want::Incomplete {
                                blocker: r####"named()"####,
                            },
                            graph: None,
                        },
                    ],
                }],
            );
        },
    );
}

#[test]
fn disposer_record_results_keep_their_outcomes_and_blockers() {
    const DISPOSER: &str = r####"
type Tracked = { x: i32 };
implement dispose(value: Tracked): void {}
function make(): Tracked { return Tracked { x: 1i32 }; }
function within(): i32 { return (&make()).x; }
function bound(): void { let v = &make(); }
"####;
    const ALIASED: &str = r####"
import std::core::dispose as release;
type Tracked = { x: i32 };
implement release(value: Tracked): void {}
function make(): Tracked { return Tracked { x: 1i32 }; }
function within(): i32 { return (&make()).x; }
function bound(): void { let v = &make(); }
"####;
    const ROOTS: &[Root] = &[
        Root {
            name: "make",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "within",
            want: Want::Incomplete {
                blocker: r####"(&make()).x"####,
            },
            graph: None,
        },
        Root {
            name: "bound",
            want: Want::Incomplete {
                blocker: r####"make()"####,
            },
            graph: None,
        },
    ];
    installed(
        "rfc_cases::o12::disposer_record_results_keep_their_outcomes_and_blockers",
        |request| {
            check_cases(
                &request,
                &[
                    Case {
                        text: DISPOSER,
                        graph: GraphCompletion::Incomplete,
                        roots: ROOTS,
                    },
                    Case {
                        text: ALIASED,
                        graph: GraphCompletion::Incomplete,
                        roots: ROOTS,
                    },
                ],
            );
        },
    );
}
