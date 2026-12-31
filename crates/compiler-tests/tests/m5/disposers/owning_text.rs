use super::*;
use compiler::analysis::ownership::{
    DependencyContract, GraphCompletion, GraphReport, Place, Projection, RootReport,
    analyze_ownership,
};

const SOURCE: &str = r#"
            import std::core::dispose as release;
            type Note = { head: string; moved: string; tail: string; }
            implement release(value: Note): void {
                let saved = value.moved;
            }
            function normal(value: Note): void { }
            function explicit(value: Note, later: string): void { release(value); }
            function canonical(value: Note): void { dispose(value); }
            function outside(value: Note): string { return value.moved; }
            function outsideLocal(value: Note): void { let taken = value.head; }
            type Reread = { text: string; other: string; }
            implement release(value: Reread): void {
                let taken = value.text;
                let again = value.text;
            }
            function reread(value: Reread): void { }
            type Manual = { first: string; second: string; }
            implement release(value: Manual): void { dispose(value.second); }
            function manual(value: Manual): void { }
"#;

fn named<'g>(module: &'g loader::Module, name: &str) -> &'g loader::Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name))
        .unwrap()
}

fn graph_root<'a, 'g>(
    graph: &'a GraphReport<'g>,
    module: &'g loader::Module,
    name: &str,
) -> &'a RootReport<'g> {
    let node = named(module, name).node;
    graph
        .roots()
        .iter()
        .find(|r| r.site().module == &module.key && r.site().node == node)
        .unwrap()
}

fn active_body<'a, 'g>(graph: &'a GraphReport<'g>, header: &str) -> &'a RootReport<'g> {
    let [body] = graph
        .active_disposers()
        .iter()
        .filter(|r| r.site().span.bytes().starts_with(header.as_bytes()))
        .collect::<Vec<_>>()[..]
    else {
        panic!("expected one active body for {header}");
    };
    body
}

fn text(place: &Place<'_>, epilogue: Option<usize>) -> String {
    let root = if Some(place.root.node) == epilogue {
        "epilogue".to_string()
    } else {
        String::from_utf8_lossy(place.root.span.bytes()).into_owned()
    };
    let name = |field: &loader::Declaration| field.name.clone().unwrap();
    match place.path.steps() {
        [] => root,
        [Projection::Field(outer), Projection::Field(inner)] => {
            format!("{root}.{}.{}", name(outer), name(inner))
        }
        _ => format!("{root}.{}", name(place.field().unwrap())),
    }
}

fn kind(value: &impl std::fmt::Debug) -> String {
    let debug = format!("{value:?}");
    debug[..debug.find([' ', '(', '{']).unwrap_or(debug.len())].to_string()
}

fn sequence(mir: &Mir<'_>) -> Vec<(&'static str, String)> {
    sequence_from(mir, mir.entry)
}

fn sequence_from(mir: &Mir<'_>, pc: usize) -> Vec<(&'static str, String)> {
    let blocks = straight_blocks(mir, pc);
    assert!(matches!(
        blocks.last().unwrap().terminator,
        Terminator::Return
    ));
    let mut epilogue = None;
    let mut events = Vec::new();
    for block in blocks {
        match &block.operation {
            Operation::None => {}
            Operation::Initialize(place) => events.push(("init", text(place, epilogue))),
            Operation::Copy { from, into } | Operation::Move { from, into } => events.push((
                if matches!(&block.operation, Operation::Copy { .. }) {
                    "copy"
                } else {
                    "move"
                },
                match into {
                    Some(to) => format!("{} -> {}", text(from, epilogue), text(to, epilogue)),
                    None => text(from, epilogue),
                },
            )),
            Operation::Export(place) => events.push(("export", text(place, epilogue))),
            Operation::Dispose { operand, .. } => events.push(("dispose", text(operand, epilogue))),
            Operation::Cleanup(actions) => {
                for action in actions {
                    if let Obligation::DeferDisposerFields { into, .. } = action {
                        epilogue = Some(into.root.node);
                    }
                    events.push(match action {
                        Obligation::EndStorage(place) => ("end", text(place, epilogue)),
                        Obligation::Drop(place) => ("drop", text(place, epilogue)),
                        Obligation::InvokeDisposer { operand, .. } => {
                            ("disposer", text(operand, epilogue))
                        }
                        Obligation::DeferDisposerFields { from, into } => (
                            "defer",
                            format!("{} -> {}", text(from, epilogue), text(into, epilogue)),
                        ),
                        other => panic!("unexpected cleanup {}", kind(other)),
                    });
                }
            }
            other => panic!("unexpected operation {}", kind(other)),
        }
    }
    events
}

fn owned_events(events: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
    events.iter().map(|(k, p)| (*k, p.to_string())).collect()
}

fn assert_finding(
    finding: &compiler::analysis::ownership::Finding<'_>,
    expected: (&str, &str, &str),
) {
    let (code, site, related) = expected;
    assert_eq!(finding.code(), code);
    assert_eq!(finding.site.span.bytes(), site.as_bytes());
    assert_eq!(finding.related.span.bytes(), related.as_bytes());
}

#[test]
fn outer_disposer_runs_once_then_drops_the_remaining_text_fields() {
    probe(
        "disposers::owning_text::outer_disposer_runs_once_then_drops_the_remaining_text_fields",
        SOURCE,
        |_, module, receipt| {
            let query = |name: &str| {
                let id = &named(module, name).id;
                move |limits| lower_body(receipt, module, id, limits).unwrap()
            };
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");

            let body = owned_events(&[
                ("move", "value: Note.moved -> saved"),
                ("drop", "saved"),
                ("defer", "value: Note -> epilogue"),
                ("drop", "epilogue.tail"),
                ("drop", "epilogue.head"),
                ("end", "epilogue"),
            ]);
            let active = active_body(&graph, "implement release(value: Note)");
            assert_eq!(active.ordinary_completion(), Completion::Checked);
            assert_eq!(sequence(active.ordinary_mir().unwrap()), body);
            assert!(active.dependencies().is_empty());

            for (name, caller) in [
                ("normal", &[("disposer", "value: Note")][..]),
                (
                    "explicit",
                    &[
                        ("disposer", "value: Note"),
                        ("init", "release(value)"),
                        ("drop", "later: string"),
                    ][..],
                ),
                (
                    "canonical",
                    &[("disposer", "value: Note"), ("init", "dispose(value)")][..],
                ),
            ] {
                let target = query(name)(AnalysisLimits::default())
                    .expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::Checked, "{name}");
                assert!(target.findings().is_empty());
                let mir = target.mir().unwrap();
                let caller = owned_events(caller);
                assert_eq!(sequence(mir), caller, "{name}");
                let [implementation] = mir
                    .blocks
                    .iter()
                    .flat_map(|block| match &block.operation {
                        Operation::Cleanup(actions) => actions.as_slice(),
                        _ => &[],
                    })
                    .filter_map(|action| match action {
                        Obligation::InvokeDisposer { implementation, .. } => Some(*implementation),
                        _ => None,
                    })
                    .collect::<Vec<_>>()[..]
                else {
                    panic!("{name}: expected one outer disposer invocation");
                };
                let selected = module
                    .declarations
                    .iter()
                    .find(|d| &d.id == implementation)
                    .unwrap();
                assert!(
                    selected
                        .span
                        .bytes()
                        .starts_with(b"implement release(value: Note)")
                );
                assert_eq!(
                    sequence(mir.disposer(implementation).unwrap()),
                    body,
                    "{name}"
                );

                let root = graph_root(&graph, module, name);
                assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
                assert_eq!(sequence(root.ordinary_mir().unwrap()), caller, "{name}");
                assert!(matches!(root.dependencies(), [edge]
                    if edge.contract == DependencyContract::ActiveDisposer
                        && edge.declaration == implementation));
            }

            assert_eq!(graph.completion(), GraphCompletion::SourceRejected);
        },
    );
}

#[test]
fn text_fields_reject_reread_and_moves_outside_the_active_disposer() {
    probe(
        "disposers::owning_text::text_fields_reject_reread_and_moves_outside_the_active_disposer",
        SOURCE,
        |_, module, receipt| {
            let query = |name: &str| {
                let id = &named(module, name).id;
                move |limits| lower_body(receipt, module, id, limits).unwrap()
            };
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let rejected = [
                ("outside", ("R0501", "value.moved", "value: Note")),
                ("outsideLocal", ("R0501", "value.head", "value: Note")),
                ("reread", ("R0200", "value.text", "value.text")),
            ];
            for (name, expected) in rejected {
                let target = query(name)(AnalysisLimits::default())
                    .expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::SourceRejected, "{name}");
                assert!(target.mir().is_none());
                let [finding] = target.findings() else {
                    panic!("{name}: expected one finding");
                };
                assert_finding(finding, expected);

                let root = graph_root(&graph, module, name);
                assert_eq!(
                    root.ordinary_completion(),
                    Completion::SourceRejected,
                    "{name}"
                );
                assert!(root.ordinary_mir().is_none());
            }
            let [outside, local, reread] = graph.findings() else {
                panic!("expected one finding per rejected body");
            };
            for (finding, (_, expected)) in [outside, local, reread].into_iter().zip(rejected) {
                assert_finding(finding, expected);
            }
            assert!(reread.related.span.start() < reread.site.span.start());
            let active = active_body(&graph, "implement release(value: Reread)");
            assert_eq!(active.ordinary_completion(), Completion::SourceRejected);
            assert!(active.ordinary_mir().is_none());
        },
    );
}

#[test]
fn a_written_field_disposal_is_a_verified_graph_edge() {
    probe(
        "disposers::owning_text::a_written_field_disposal_is_a_verified_graph_edge",
        SOURCE,
        |_, module, receipt| {
            let id = &named(module, "manual").id;
            let query = |limits| lower_body(receipt, module, id, limits).unwrap();
            let target =
                query(AnalysisLimits::default()).expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
            let mir = target.mir().unwrap();
            assert_eq!(
                sequence(mir),
                owned_events(&[("disposer", "value: Manual")])
            );
            let [Obligation::InvokeDisposer { implementation, .. }] =
                path_drops(mir, mir.entry)[..]
            else {
                panic!("expected one outer disposer invocation");
            };
            let body = owned_events(&[
                ("dispose", "value: Manual.second"),
                ("init", "dispose(value.second)"),
                ("defer", "value: Manual -> epilogue"),
                ("drop", "epilogue.first"),
                ("end", "epilogue"),
            ]);
            assert_eq!(sequence(mir.disposer(implementation).unwrap()), body);

            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = graph_root(&graph, module, "manual");
            assert_eq!(root.ordinary_completion(), Completion::Checked);
            assert_eq!(
                sequence(root.ordinary_mir().unwrap()),
                owned_events(&[("disposer", "value: Manual")])
            );
            assert!(matches!(root.dependencies(), [edge]
                if edge.contract == DependencyContract::ActiveDisposer
                    && edge.declaration == implementation));
            let active = active_body(&graph, "implement release(value: Manual)");
            assert_eq!(active.ordinary_completion(), Completion::Checked);
            assert_eq!(sequence(active.ordinary_mir().unwrap()), body);
            assert!(matches!(active.dependencies(), [edge]
                if edge.contract == DependencyContract::BuiltinDispose));
        },
    );
}

const NESTED: &str = r#"
            import std::core::dispose as release;
            type Inner = { text: string; }
            type Nested = { head: string; child: Inner; moved: string; manual: string; tail: string; }
            implement release(value: Nested): void {
                let saved = value.moved;
                dispose(value.manual);
            }
            function nested(value: Nested): void { }
            type Leaf = { head: string; child: Inner; tail: string; }
            implement release(value: Leaf): void { dispose(value.child.text); }
            function leaf(value: Leaf): void { }
            type Bare = { head: string; child: Inner; manual: string; }
            implement release(value: Bare): void { dispose(value.manual); }
            function bare(value: Bare): void { }
            type Grouped = { head: string; child: Inner; manual: string; }
            implement release(value: Grouped): void { dispose((value.manual)); }
            function grouped(value: Grouped): void { }
            type ConstantDead = { head: string; child: Inner; manual: string; }
            implement release(value: ConstantDead): void { if (false) { dispose(value.manual); } }
            function constantDead(value: ConstantDead): void { }
            type Twice = { head: string; child: Inner; manual: string; }
            implement release(value: Twice): void { dispose(value.manual); dispose(value.manual); }
            function twice(value: Twice): void { }
            function outside(value: Nested): void { dispose(value.manual); }
            function explicit(value: Nested): void { release(value); }
            function canonical(value: Nested): void { dispose(value); }
            type Plain = { head: string; child: Inner; }
            function ordinaryField(value: Plain): void { dispose(value.child.text); }
"#;

#[test]
fn nested_record_disposer_runs_once_then_drops_the_remaining_fields() {
    probe(
        "disposers::owning_text::nested_record_disposer_runs_once_then_drops_the_remaining_fields",
        NESTED,
        |_, module, receipt| {
            let query = |name: &str| {
                let id = &named(module, name).id;
                move |limits| lower_body(receipt, module, id, limits).unwrap()
            };
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let epilogue = |operand: &str, fields: &[(&'static str, &str)]| {
                let mut events = vec![("defer", format!("{operand} -> epilogue"))];
                events.extend(fields.iter().map(|(k, p)| (*k, p.to_string())));
                events.push(("end", "epilogue".to_string()));
                events
            };
            let cases = [
                (
                    "nested",
                    "Nested",
                    [
                        &[
                            ("move", "value: Nested.moved -> saved"),
                            ("dispose", "value: Nested.manual"),
                            ("init", "dispose(value.manual)"),
                            ("drop", "saved"),
                        ][..],
                        &[
                            ("drop", "epilogue.tail"),
                            ("drop", "epilogue.child.text"),
                            ("end", "epilogue.child"),
                            ("drop", "epilogue.head"),
                        ],
                    ],
                    1,
                ),
                (
                    "leaf",
                    "Leaf",
                    [
                        &[
                            ("dispose", "value: Leaf.child.text"),
                            ("init", "dispose(value.child.text)"),
                        ],
                        &[
                            ("drop", "epilogue.tail"),
                            ("end", "epilogue.child"),
                            ("drop", "epilogue.head"),
                        ],
                    ],
                    1,
                ),
                (
                    "bare",
                    "Bare",
                    [
                        &[
                            ("dispose", "value: Bare.manual"),
                            ("init", "dispose(value.manual)"),
                        ],
                        &[
                            ("drop", "epilogue.child.text"),
                            ("end", "epilogue.child"),
                            ("drop", "epilogue.head"),
                        ],
                    ],
                    1,
                ),
                (
                    "grouped",
                    "Grouped",
                    [
                        &[
                            ("dispose", "value: Grouped.manual"),
                            ("init", "dispose((value.manual))"),
                        ],
                        &[
                            ("drop", "epilogue.child.text"),
                            ("end", "epilogue.child"),
                            ("drop", "epilogue.head"),
                        ],
                    ],
                    1,
                ),
            ];
            for (name, ty, [body, fields], edges) in cases {
                let operand = format!("value: {ty}");
                let mut expected = owned_events(body);
                expected.extend(epilogue(&operand, fields));
                let caller = vec![("disposer", operand.clone())];

                let target = query(name)(AnalysisLimits::default())
                    .expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::Checked, "{name}");
                assert!(target.findings().is_empty());
                let mir = target.mir().unwrap();
                assert_eq!(sequence(mir), caller, "{name}");
                let [Obligation::InvokeDisposer { implementation, .. }] =
                    path_drops(mir, mir.entry)[..]
                else {
                    panic!("{name}: expected one outer disposer invocation");
                };
                assert_eq!(
                    sequence(mir.disposer(implementation).unwrap()),
                    expected,
                    "{name}"
                );

                let root = graph_root(&graph, module, name);
                assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
                assert_eq!(sequence(root.ordinary_mir().unwrap()), caller, "{name}");
                assert!(matches!(root.dependencies(), [edge]
                    if edge.contract == DependencyContract::ActiveDisposer
                        && edge.declaration == implementation));
                let active = active_body(&graph, &format!("implement release({operand})"));
                assert_eq!(active.ordinary_completion(), Completion::Checked, "{name}");
                assert_eq!(sequence(active.ordinary_mir().unwrap()), expected, "{name}");
                let written = active
                    .dependencies()
                    .iter()
                    .filter(|edge| edge.contract == DependencyContract::BuiltinDispose)
                    .count();
                assert_eq!(
                    (written, active.dependencies().len()),
                    (edges, edges),
                    "{name}"
                );
            }

            let target = query("constantDead")(AnalysisLimits::default())
                .expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
            let root = graph_root(&graph, module, "constantDead");
            assert_eq!(root.ordinary_completion(), Completion::Checked);
            let active = active_body(&graph, "implement release(value: ConstantDead)");
            assert_eq!(active.ordinary_completion(), Completion::Checked);
            assert!(matches!(active.dependencies(), [edge]
                if edge.contract == DependencyContract::BuiltinDispose));
            let mir = active.ordinary_mir().unwrap();
            let (yes, no) = branch_targets(mir);
            let operand = "value: ConstantDead";
            let mut disposed = owned_events(&[
                ("dispose", "value: ConstantDead.manual"),
                ("init", "dispose(value.manual)"),
            ]);
            disposed.extend(epilogue(
                operand,
                &[
                    ("drop", "epilogue.child.text"),
                    ("end", "epilogue.child"),
                    ("drop", "epilogue.head"),
                ],
            ));
            assert_eq!(sequence_from(mir, yes), disposed);
            assert_eq!(
                sequence_from(mir, no),
                epilogue(
                    operand,
                    &[
                        ("drop", "epilogue.manual"),
                        ("drop", "epilogue.child.text"),
                        ("end", "epilogue.child"),
                        ("drop", "epilogue.head"),
                    ]
                )
            );
            for (name, expected) in [
                (
                    "twice",
                    ("R0200", "dispose(value.manual)", "dispose(value.manual)"),
                ),
                (
                    "outside",
                    ("R0501", "dispose(value.manual)", "value: Nested"),
                ),
            ] {
                let target = query(name)(AnalysisLimits::default())
                    .expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::SourceRejected, "{name}");
                assert!(target.mir().is_none());
                let [finding] = target.findings() else {
                    panic!("{name}: expected one finding");
                };
                assert_finding(finding, expected);
                let root = graph_root(&graph, module, name);
                assert_eq!(root.ordinary_completion(), Completion::SourceRejected);
                assert!(root.ordinary_mir().is_none());
            }
            assert_eq!(graph.findings().len(), 2);
            let twice = graph
                .findings()
                .iter()
                .find(|f| f.code() == "R0200")
                .unwrap();
            assert!(twice.related.span.start() < twice.site.span.start());

            for (name, graph_blocker) in [("explicit", "value"), ("canonical", "value")] {
                let target = query(name)(AnalysisLimits::default())
                    .expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::Incomplete, "{name}");
                assert!(target.mir().is_none() && target.findings().is_empty());
                assert_eq!(target.blocked_at().unwrap().span.bytes(), b"value");
                let root = graph_root(&graph, module, name);
                assert_eq!(root.ordinary_completion(), Completion::Incomplete);
                assert_eq!(
                    root.blocked_at().unwrap().span.bytes(),
                    graph_blocker.as_bytes()
                );
            }
            let target = query("ordinaryField")(AnalysisLimits::default())
                .expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
            assert_eq!(
                sequence(target.mir().unwrap()),
                owned_events(&[
                    ("dispose", "value: Plain.child.text"),
                    ("init", "dispose(value.child.text)"),
                    ("end", "value: Plain.child"),
                    ("drop", "value: Plain.head"),
                    ("end", "value: Plain"),
                ])
            );
            let root = graph_root(&graph, module, "ordinaryField");
            assert_eq!(root.ordinary_completion(), Completion::Incomplete);
            assert!(root.ordinary_mir().is_none());
            assert_eq!(
                root.blocked_at().unwrap().span.bytes(),
                b"dispose(value.child.text)"
            );

            assert_eq!(graph.completion(), GraphCompletion::SourceRejected);
        },
    );
}

#[test]
fn written_field_disposal_siblings_keep_their_outcomes_and_blockers() {
    probe(
        "disposers::owning_text::written_field_disposal_siblings_keep_their_outcomes_and_blockers",
        r#"
            import std::core::dispose as release;
            type FlatFlag = { head: string; flag: bool; }
            implement release(value: FlatFlag): void { dispose(value.flag); }
            function flatFlag(value: FlatFlag): void { }
            type GroupedFlag = { head: string; flag: bool; }
            implement release(value: GroupedFlag): void { dispose((value.flag)); }
            function groupedFlag(value: GroupedFlag): void { }
            type Parcel = { text: string; }
            function projected(parcel: Parcel): void { dispose(parcel.text); }
            function local(): void { let parcel = Parcel { text: "owned" }; dispose(parcel.text); }
        "#,
        |_, module, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            for (name, blocker) in [
                ("flatFlag", "dispose(value.flag)"),
                ("groupedFlag", "dispose((value.flag))"),
                ("projected", "dispose(parcel.text)"),
                ("local", "dispose(parcel.text)"),
            ] {
                let id = &named(module, name).id;
                let query = |limits| lower_body(receipt, module, id, limits).unwrap();
                let target =
                    query(AnalysisLimits::default()).expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::Checked, "{name}");
                let root = graph_root(&graph, module, name);
                assert_eq!(root.ordinary_completion(), Completion::Incomplete, "{name}");
                assert!(root.ordinary_mir().is_none());
                assert_eq!(
                    root.blocked_at().unwrap().span.bytes(),
                    blocker.as_bytes(),
                    "{name}"
                );
            }
            for header in [
                "implement release(value: FlatFlag)",
                "implement release(value: GroupedFlag)",
            ] {
                let active = active_body(&graph, header);
                assert_eq!(active.ordinary_completion(), Completion::Incomplete);
                assert!(matches!(active.dependencies(), [edge]
                    if edge.contract == DependencyContract::BuiltinDispose));
            }
            assert_eq!(graph.completion(), GraphCompletion::Incomplete);
        },
    );
}
