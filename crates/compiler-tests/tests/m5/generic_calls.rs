use super::output::{program, programs, sequence, startup};
use super::*;
use compiler::analysis::ownership::{GraphReport, RootReport, analyze_ownership, lower_root};
use compiler::analysis::scalars::BodyOwner;

const KEEP: &str = "function keep<T>(value: T): void { }\n";
const PEEK: &str = "function peek<T>(value: &T): void { }\n";

fn function<'a, 'g>(report: &'a GraphReport<'g>, prefix: &str) -> &'a RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| {
            root.site().module.path == "main.rill"
                && matches!(root.owner(), BodyOwner::Declaration(_))
                && root.site().span.bytes().starts_with(prefix.as_bytes())
        })
        .unwrap()
}

fn checked(report: &GraphReport<'_>, prefix: &str) -> Vec<String> {
    let root = function(report, prefix);
    assert_eq!(root.completion(), Completion::Checked, "{prefix}");
    sequence(report, root.mir().unwrap())
}

fn startup_of<'g>(
    graph: &'g loader::Graph,
    receipt: &TypedReceipt<'_, 'g>,
) -> (
    &'g loader::Module,
    compiler::analysis::ownership::Report<'g>,
) {
    let module = graph
        .modules()
        .iter()
        .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
        .unwrap();
    let report = lower_root(
        receipt,
        module,
        BodyOwner::Startup,
        AnalysisLimits::default(),
    )
    .unwrap()
    .expect_finished("the root lowering finishes");
    (module, report)
}

#[test]
fn a_user_generic_function_called_with_a_string_reaches_checked_as_one_ordered_sequence() {
    program(
        "generic_calls::a_user_generic_function_called_with_a_string_reaches_checked_as_one_ordered_sequence",
        &format!("{KEEP}keep(\"a\");\n"),
        |_, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let start = startup(&report);
            assert_eq!(start.completion(), Completion::Checked);
            assert_eq!(
                sequence(&report, start.mir().unwrap()),
                ["init \"a\"", "call function keep<T>(value: T): void"]
            );
            assert_eq!(checked(&report, "function keep"), ["drop value: T"]);
        },
    );
}

fn name_of(graph: &loader::Graph, id: &loader::DeclarationId) -> String {
    graph
        .modules()
        .iter()
        .flat_map(|module| &module.declarations)
        .find(|declaration| declaration.id == *id)
        .and_then(|declaration| declaration.name.clone())
        .unwrap()
}

fn render(graph: &loader::Graph, ty: &compiler::analysis::TypeTerm<'_>) -> String {
    use compiler::analysis::TypeTerm;
    match ty {
        TypeTerm::Primitive(primitive) => primitive.name().to_owned(),
        TypeTerm::Parameter { declaration, .. } => name_of(graph, declaration),
        TypeTerm::Reference { mutable, referent } => format!(
            "&{}{}",
            if *mutable { "mut " } else { "" },
            render(graph, referent)
        ),
        TypeTerm::Nominal {
            declaration,
            arguments,
        } => {
            let name = name_of(graph, declaration);
            if arguments.is_empty() {
                return name;
            }
            let arguments: Vec<_> = arguments.iter().map(|ty| render(graph, ty)).collect();
            format!("{name}<{}>", arguments.join(", "))
        }
        _ => "other".to_owned(),
    }
}

pub(super) fn instances(graph: &loader::Graph, root: &RootReport<'_>) -> Vec<String> {
    let typed =
        analyze_typed(graph, AnalysisLimits::default()).expect_finished("the typed run finishes");
    let module = graph
        .modules()
        .iter()
        .find(|m| m.key == *root.site().module)
        .unwrap();
    root.mir()
        .unwrap()
        .blocks
        .iter()
        .filter(|block| matches!(&block.operation, Operation::Call { .. }))
        .map(|block| {
            let fact = typed
                .bodies()
                .node(module, block.site.node)
                .unwrap()
                .unwrap();
            let compiler::analysis::scalars::NodeFactKind::Expression(expression) = &fact.kind
            else {
                panic!("a call expression");
            };
            let call = expression.call.as_ref().unwrap();
            let arguments: Vec<_> = call
                .substitution
                .iter()
                .map(|entry| render(graph, &entry.argument))
                .collect();
            format!("<{}>", arguments.join(", "))
        })
        .collect()
}

#[test]
fn one_generic_body_serves_every_instance_and_each_call_keeps_its_own_type_arguments() {
    program(
        "generic_calls::one_generic_body_serves_every_instance_and_each_call_keeps_its_own_type_arguments",
        &format!("{KEEP}let s = \"b\";\nkeep(\"a\");\nkeep(&s);\nkeep(1i32);\n"),
        |graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let start = startup(&report);
            assert_eq!(start.completion(), Completion::Checked);
            let call = "call function keep<T>(value: T): void";
            assert_eq!(
                sequence(&report, start.mir().unwrap()),
                [
                    "init s",
                    "init \"a\"",
                    call,
                    "borrow s in &s",
                    call,
                    "init 1i32",
                    call,
                    "drop s",
                ]
            );
            let roots: Vec<_> = report
                .roots()
                .iter()
                .filter(|root| {
                    matches!(root.owner(), BodyOwner::Declaration(_))
                        && root.site().span.bytes().starts_with(b"function keep")
                })
                .map(|root| root.completion())
                .collect();
            assert_eq!(roots, [Completion::Checked]);
            assert_eq!(instances(graph, start), ["<string>", "<&string>", "<i32>"]);
            assert_eq!(checked(&report, "function keep"), ["drop value: T"]);
        },
    );
}

#[test]
fn a_generic_body_passes_its_parameter_on_and_a_second_use_is_rejected_once() {
    programs(
        "generic_calls::a_generic_body_passes_its_parameter_on_and_a_second_use_is_rejected_once",
        &[
            &format!(
                "{}\n{KEEP}function relay<U>(value: U): void {{ keep(value); }}\nrelay(\"a\");\n",
                super::IMPORTS
            ),
            &format!(
                "{}\n{KEEP}function relay<U>(value: U): void {{ keep(value); keep(value); }}\nrelay(\"a\");\nrelay(1i32);\n",
                super::IMPORTS
            ),
        ],
        |index, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            if index == 0 {
                assert_eq!(startup(&report).completion(), Completion::Checked);
                assert_eq!(
                    checked(&report, "function relay"),
                    [
                        "move value: U into value",
                        "call function keep<T>(value: T): void"
                    ]
                );
                let root = function(&report, "function relay");
                assert_eq!(instances(graph, root), ["<U>"]);
            } else {
                let relay = function(&report, "function relay");
                assert_eq!(relay.completion(), Completion::SourceRejected);
                let findings: Vec<_> = report
                    .findings()
                    .iter()
                    .map(|finding| {
                        (
                            finding.code(),
                            finding.site.span.bytes().escape_ascii().to_string(),
                        )
                    })
                    .collect();
                assert_eq!(findings, [("R0200", "value".to_owned())]);
            }
        },
    );
}

const INSTANCES: [(&str, &str, &str, [&str; 3]); 4] = [
    (
        "function names",
        "function names(list: &List<string>): void { peek(list); }",
        "<List<string>>",
        [
            "copy list: &List<string> into list",
            "call function peek<T>(value: &T): void",
            "end list: &List<string>",
        ],
    ),
    (
        "function option",
        "function option(value: Option<string>): void { keep(value); }",
        "<Option<string>>",
        [
            "move value: Option<string> into value",
            "call function keep<T>(value: T): void",
            "",
        ],
    ),
    (
        "function result",
        "function result(value: &Result<string, string>): void { peek(value); }",
        "<Result<string, string>>",
        [
            "copy value: &Result<string, string> into value",
            "call function peek<T>(value: &T): void",
            "end value: &Result<string, string>",
        ],
    ),
    (
        "function inputs",
        "function inputs(value: &Result<List<string>, string>): void { peek(value); }",
        "<Result<List<string>, string>>",
        [
            "copy value: &Result<List<string>, string> into value",
            "call function peek<T>(value: &T): void",
            "end value: &Result<List<string>, string>",
        ],
    ),
];

#[test]
fn a_borrowed_list_of_strings_an_option_and_a_result_are_instances_of_the_same_path() {
    let sources: Vec<String> = INSTANCES
        .iter()
        .map(|(_, body, ..)| format!("{}\n{KEEP}{PEEK}{body}\n", super::IMPORTS))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "generic_calls::a_borrowed_list_of_strings_an_option_and_a_result_are_instances_of_the_same_path",
        &sources,
        |index, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let (prefix, _, instance, expected) = INSTANCES[index];
            let root = function(&report, prefix);
            assert_eq!(root.completion(), Completion::Checked, "{prefix}");
            assert_eq!(instances(graph, root), [instance], "{prefix}");
            let expected: Vec<_> = expected
                .iter()
                .filter(|event| !event.is_empty())
                .map(|event| (*event).to_owned())
                .collect();
            assert_eq!(checked(&report, prefix), expected, "{prefix}");
        },
    );
}

const CALL: &str = "call function keep<T>(value: T): void";

const GROUPED: [(&str, &str, &[&str]); 6] = [
    ("literal", "keep(\"a\");\n", &["init \"a\"", CALL]),
    ("literal group", "keep((\"a\"));\n", &["init (\"a\")", CALL]),
    ("literal scope", "{ keep(\"a\"); }\n", &["init \"a\"", CALL]),
    (
        "borrow",
        "let s = \"a\";\nkeep(&s);\n",
        &["init s", "borrow s in &s", CALL, "drop s"],
    ),
    (
        "borrow groups",
        "let s = \"a\";\nkeep(((&s)));\n",
        &["init s", "borrow s in ((&s))", CALL, "drop s"],
    ),
    (
        "move",
        "let s = \"a\";\nkeep(s);\n",
        &["init s", "move s into s", CALL],
    ),
];

#[test]
fn grouped_and_scoped_generic_calls_add_depth_once_per_layer_and_lower_to_their_exact_events() {
    let test = "generic_calls::grouped_and_scoped_generic_calls_add_depth_once_per_layer_and_lower_to_their_exact_events";
    installed(test, |request| {
        let mut depths: Vec<(&str, usize)> = Vec::new();
        for (name, body, wanted) in GROUPED {
            let source = format!("{}\n{KEEP}{body}", super::IMPORTS);
            fs::write(&request.entry, &source).unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().expect("typed receipt");
                let (_, targeted) = startup_of(&graph, &receipt);
                assert_eq!(targeted.completion(), Completion::Checked, "{name}");
                depths.push((name, targeted.statistics().max_depth));
                let report = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                let events = sequence(&report, startup(&report).mir().unwrap());
                assert_eq!(events, *wanted, "{name}");
            }
        }
        let depth = |label: &str| depths.iter().find(|(n, _)| *n == label).unwrap().1;
        assert_eq!(depth("literal group"), depth("literal") + 1);
        assert_eq!(depth("literal scope"), depth("literal") + 1);
        assert_eq!(depth("borrow groups"), depth("borrow") + 2);
    });
}

const SIBLINGS: [(&str, &str, &str); 7] = [
    ("piped", "\"a\" |> keep();\n", "\"a\" |> keep()"),
    ("piped group", "(\"a\") |> keep();\n", "(\"a\") |> keep()"),
    ("piped scope", "{ \"a\" |> keep(); }\n", "\"a\" |> keep()"),
    ("callable", "keep(() => true);\n", "keep(() => true)"),
    (
        "exclusive",
        "type Boxed = { text: string; }\nfunction bump<T>(value: &mut T): void { }\nlet mut b = Boxed { text: \"a\" };\nbump(&mut b);\n",
        "bump(&mut b)",
    ),
    (
        "requirement",
        "function pick<T>(value: &T): void where copy(T) { }\nlet s = \"a\";\npick(&s);\n",
        "pick(&s)",
    ),
    (
        "requirement scope",
        "function pick<T>(value: &T): void where copy(T) { }\nlet s = \"a\";\n{ pick(&s); }\n",
        "pick(&s)",
    ),
];

#[test]
fn unsupported_generic_siblings_keep_their_blockers() {
    let sources: Vec<String> = SIBLINGS
        .iter()
        .map(|(_, body, ..)| format!("{}\n{KEEP}{body}", super::IMPORTS))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "generic_calls::unsupported_generic_siblings_keep_their_blockers",
        &sources,
        |index, graph, receipt| {
            let (name, _, blocker) = SIBLINGS[index];
            let (_, report) = startup_of(graph, receipt);
            assert_eq!(report.completion(), Completion::Incomplete, "{name}");
            assert_eq!(
                report.blocked_at().unwrap().span.bytes(),
                blocker.as_bytes(),
                "{name}"
            );
        },
    );
}

const LOAN_HEAD: &str = "import std::log;
import std::collection::{first, get as at};
import std::option::Option;
function same<T>(value: &T): &T { return value; }
function identity<T>(value: T): T { return value; }
function sameList(value: &List<string>): &List<string> { return value; }
";
const LOAN_SELECT: &str = "let name = match (at(view, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};
";

type LoanFinding = Option<(&'static str, &'static str, &'static str)>;

const GENERIC_LOANS: [(&str, &str, LoanFinding); 19] = [
    (
        "same moved before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = same(&arguments);\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("R0203", "arguments", "&arguments")),
    ),
    (
        "same disposed before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = same(&arguments);\ndispose(arguments);\n{SELECT}log(name);\n",
        Some(("R0203", "dispose(arguments)", "&arguments")),
    ),
    (
        "identity moved before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = identity(&arguments);\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("R0203", "arguments", "&arguments")),
    ),
    (
        "identity disposed before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = identity(&arguments);\ndispose(arguments);\n{SELECT}log(name);\n",
        Some(("R0203", "dispose(arguments)", "&arguments")),
    ),
    (
        "same moved after the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = same(&arguments);\n{SELECT}log(name);\nlet moved = arguments;\n",
        None,
    ),
    (
        "identity disposed after the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = identity(&arguments);\n{SELECT}log(name);\ndispose(arguments);\n",
        None,
    ),
    (
        "control: a direct borrow moved before the last use",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = &arguments;\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("R0203", "arguments", "&arguments")),
    ),
    (
        "control: a direct borrow disposed before the last use",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = &arguments;\ndispose(arguments);\n{SELECT}log(name);\n",
        Some(("R0203", "dispose(arguments)", "&arguments")),
    ),
    (
        "control: same with a string moved before the last use",
        "let word = \"a\";\nlet view = same(&word);\nlet moved = word;\nlog(view);\n",
        Some(("R0203", "word", "&word")),
    ),
    (
        "control: identity with a string moved before the last use",
        "let word = \"a\";\nlet view = identity(&word);\nlet moved = word;\nlog(view);\n",
        Some(("R0203", "word", "&word")),
    ),
    (
        "control: same with a string moved after the last use",
        "let word = \"a\";\nlet view = same(&word);\nlog(view);\nlet moved = word;\n",
        None,
    ),
    (
        "control: the non-generic call stays unadmitted",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = sameList(&arguments);\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("", "sameList(&arguments)", "")),
    ),
    (
        "grouped argument: same moved before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = same((&arguments));\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("R0203", "arguments", "&arguments")),
    ),
    (
        "grouped call: same moved before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = (same(&arguments));\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("R0203", "arguments", "&arguments")),
    ),
    (
        "doubly grouped call: identity disposed before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = ((identity(&arguments)));\ndispose(arguments);\n{SELECT}log(name);\n",
        Some(("R0203", "dispose(arguments)", "&arguments")),
    ),
    (
        "grouped argument and call: same moved after the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = (same((&arguments)));\n{SELECT}log(name);\nlet moved = arguments;\n",
        None,
    ),
    (
        "grouped call: identity disposed after the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = (identity(&arguments));\n{SELECT}log(name);\ndispose(arguments);\n",
        None,
    ),
    (
        "grouped call: same with a string moved before the last use",
        "let word = \"a\";\nlet view = (same(&word));\nlet moved = word;\nlog(view);\n",
        Some(("R0203", "word", "&word")),
    ),
    (
        "grouped argument: same with a string moved before the last use",
        "let word = \"a\";\nlet view = same((&word));\nlet moved = word;\nlog(view);\n",
        Some(("R0203", "word", "&word")),
    ),
];

const GROUPED_LOANS: [(usize, usize, bool); 7] = [
    (12, 0, false),
    (13, 0, false),
    (14, 3, true),
    (15, 4, true),
    (16, 5, false),
    (17, 8, true),
    (18, 8, true),
];

// docs/rfcs/0007-ownership-borrowing-mutation-and-cleanup.md
#[test]
fn a_reference_returned_by_a_generic_call_keeps_its_loan_on_the_argument() {
    let sources: Vec<String> = GENERIC_LOANS
        .iter()
        .map(|(_, tail, ..)| {
            format!(
                "{}\n{LOAN_HEAD}{}",
                super::IMPORTS,
                tail.replace("{SELECT}", LOAN_SELECT)
            )
        })
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "generic_calls::a_reference_returned_by_a_generic_call_keeps_its_loan_on_the_argument",
        &sources,
        |index, _graph, receipt| {
            let (name, _, expected) = GENERIC_LOANS[index];
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            let findings: Vec<_> = report
                .findings()
                .iter()
                .map(|finding| {
                    (
                        finding.code().to_owned(),
                        finding.site.span.bytes().escape_ascii().to_string(),
                        finding.related.span.bytes().escape_ascii().to_string(),
                    )
                })
                .collect();
            match expected {
                None => {
                    assert_eq!(root.completion(), Completion::Checked, "{name}");
                    assert!(findings.is_empty(), "{name}: {findings:?}");
                }
                Some(("", blocker, _)) => {
                    assert_eq!(root.completion(), Completion::Incomplete, "{name}");
                    assert_eq!(
                        root.blocked_at().unwrap().span.bytes(),
                        blocker.as_bytes(),
                        "{name}"
                    );
                    assert!(findings.is_empty(), "{name}: {findings:?}");
                }
                Some((code, site, related)) => {
                    assert_eq!(root.completion(), Completion::SourceRejected, "{name}");
                    assert_eq!(
                        findings,
                        [(code.to_owned(), site.to_owned(), related.to_owned())],
                        "{name}"
                    );
                }
            }
        },
    );
}

#[test]
fn a_grouped_generic_call_is_deeper_than_its_bare_form_and_keeps_its_loan() {
    let test =
        "generic_calls::a_grouped_generic_call_is_deeper_than_its_bare_form_and_keeps_its_loan";
    installed(test, |request| {
        let depth_of = |idx: usize| -> [usize; 2] {
            let (name, tail, _) = &GENERIC_LOANS[idx];
            let source = format!(
                "{}\n{LOAN_HEAD}{}",
                super::IMPORTS,
                tail.replace("{SELECT}", LOAN_SELECT)
            );
            fs::write(&request.entry, &source).unwrap();
            let mut depths = [0; 2];
            for (slot, test_mode) in [false, true].into_iter().enumerate() {
                let req = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(req).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().expect("typed receipt");
                let (_, targeted) = startup_of(&graph, &receipt);
                depths[slot] = targeted.statistics().max_depth;
                let _ = name;
            }
            depths
        };
        for (grouped, bare, sets_depth) in GROUPED_LOANS {
            let (name, _, expected) = &GENERIC_LOANS[grouped];
            let (bare_name, _, bare_expected) = &GENERIC_LOANS[bare];
            assert_eq!(expected, bare_expected, "{name} against {bare_name}");
            let gd = depth_of(grouped);
            let bd = depth_of(bare);
            for test_mode in [0, 1] {
                let context = format!(
                    "{name}: {} against {bare_name}: {}",
                    gd[test_mode], bd[test_mode]
                );
                if sets_depth {
                    assert!(gd[test_mode] > bd[test_mode], "{context}");
                } else {
                    assert!(gd[test_mode] >= bd[test_mode], "{context}");
                }
            }
        }
    });
}
