use super::output::{program, programs, sequence, startup};
use super::roots::assert_limits;
use super::*;
use compiler::analysis::ownership::{GraphReport, RootReport, analyze_ownership, lower_root};
use compiler::analysis::scalars::BodyOwner;

type Triple = (usize, usize, usize);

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
        .filter(|block| matches!(block.operation, Operation::Call { .. }))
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

const GROUPED: [(&str, &str, Triple, &[&str]); 6] = [
    (
        "literal",
        "keep(\"a\");\n",
        (3885, 94, 5),
        &["init \"a\"", CALL],
    ),
    (
        "literal group",
        "keep((\"a\"));\n",
        (3893, 96, 6),
        &["init (\"a\")", CALL],
    ),
    (
        "literal scope",
        "{ keep(\"a\"); }\n",
        (3891, 96, 6),
        &["init \"a\"", CALL],
    ),
    (
        "borrow",
        "let s = \"a\";\nkeep(&s);\n",
        (3999, 148, 6),
        &["init s", "borrow s in &s", CALL, "drop s"],
    ),
    (
        "borrow groups",
        "let s = \"a\";\nkeep(((&s)));\n",
        (4015, 152, 8),
        &["init s", "borrow s in ((&s))", CALL, "drop s"],
    ),
    (
        "move",
        "let s = \"a\";\nkeep(s);\n",
        (3988, 144, 5),
        &["init s", "move s into s", CALL],
    ),
];

#[test]
fn grouped_and_scoped_generic_calls_add_depth_once_per_layer_and_lower_to_their_exact_events() {
    let sources: Vec<String> = GROUPED
        .iter()
        .map(|(_, body, _, _)| format!("{}\n{KEEP}{body}", super::IMPORTS))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "generic_calls::grouped_and_scoped_generic_calls_add_depth_once_per_layer_and_lower_to_their_exact_events",
        &sources,
        |index, graph, receipt| {
            let (name, _, triple, wanted) = GROUPED[index];
            let (module, targeted) = startup_of(graph, receipt);
            assert_eq!(targeted.completion(), Completion::Checked, "{name}");
            assert_limits(receipt, module, BodyOwner::Startup, &targeted, triple);
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let events = sequence(&report, startup(&report).mir().unwrap());
            assert_eq!(events, wanted, "{name}");
            if crate::limit::reporting() {
                return;
            }
            let depth = |label: &str| GROUPED.iter().find(|row| row.0 == label).unwrap().2.2;
            assert_eq!(depth("literal group"), depth("literal") + 1);
            assert_eq!(depth("literal scope"), depth("literal") + 1);
            assert_eq!(depth("borrow groups"), depth("borrow") + 2);
        },
    );
}

const SIBLINGS: [(&str, &str, &str, Triple); 7] = [
    (
        "piped",
        "\"a\" |> keep();\n",
        "\"a\" |> keep()",
        (1881, 11, 3),
    ),
    (
        "piped group",
        "(\"a\") |> keep();\n",
        "(\"a\") |> keep()",
        (1884, 12, 3),
    ),
    (
        "piped scope",
        "{ \"a\" |> keep(); }\n",
        "\"a\" |> keep()",
        (1885, 12, 4),
    ),
    (
        "callable",
        "keep(() => true);\n",
        "keep(() => true)",
        (1881, 12, 3),
    ),
    (
        "exclusive",
        "type Boxed = { text: string; }\nfunction bump<T>(value: &mut T): void { }\nlet mut b = Boxed { text: \"a\" };\nbump(&mut b);\n",
        "bump(&mut b)",
        (2265, 85, 3),
    ),
    (
        "requirement",
        "function pick<T>(value: &T): void where copy(T) { }\nlet s = \"a\";\npick(&s);\n",
        "pick(&s)",
        (1907, 26, 3),
    ),
    (
        "requirement scope",
        "function pick<T>(value: &T): void where copy(T) { }\nlet s = \"a\";\n{ pick(&s); }\n",
        "pick(&s)",
        (1911, 27, 4),
    ),
];

#[test]
fn unsupported_generic_siblings_keep_their_parent_caps_and_blockers() {
    let sources: Vec<String> = SIBLINGS
        .iter()
        .map(|(_, body, ..)| format!("{}\n{KEEP}{body}", super::IMPORTS))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "generic_calls::unsupported_generic_siblings_keep_their_parent_caps_and_blockers",
        &sources,
        |index, graph, receipt| {
            let (name, _, blocker, triple) = SIBLINGS[index];
            let (module, report) = startup_of(graph, receipt);
            assert_eq!(report.completion(), Completion::Incomplete, "{name}");
            assert_eq!(
                report.blocked_at().unwrap().span.bytes(),
                blocker.as_bytes(),
                "{name}"
            );
            assert_limits(receipt, module, BodyOwner::Startup, &report, triple);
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

const GENERIC_LOANS: [(&str, &str, LoanFinding, Triple); 19] = [
    (
        "same moved before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = same(&arguments);\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("R0203", "arguments", "&arguments")),
        (3955, 606, 7),
    ),
    (
        "same disposed before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = same(&arguments);\ndispose(arguments);\n{SELECT}log(name);\n",
        Some(("R0203", "dispose(arguments)", "&arguments")),
        (3999, 619, 7),
    ),
    (
        "identity moved before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = identity(&arguments);\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("R0203", "arguments", "&arguments")),
        (3955, 606, 7),
    ),
    (
        "identity disposed before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = identity(&arguments);\ndispose(arguments);\n{SELECT}log(name);\n",
        Some(("R0203", "dispose(arguments)", "&arguments")),
        (3999, 619, 7),
    ),
    (
        "same moved after the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = same(&arguments);\n{SELECT}log(name);\nlet moved = arguments;\n",
        None,
        (5137, 1153, 7),
    ),
    (
        "identity disposed after the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = identity(&arguments);\n{SELECT}log(name);\ndispose(arguments);\n",
        None,
        (5260, 1217, 7),
    ),
    (
        "control: a direct borrow moved before the last use",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = &arguments;\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("R0203", "arguments", "&arguments")),
        (3859, 552, 7),
    ),
    (
        "control: a direct borrow disposed before the last use",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = &arguments;\ndispose(arguments);\n{SELECT}log(name);\n",
        Some(("R0203", "dispose(arguments)", "&arguments")),
        (3903, 565, 7),
    ),
    (
        "control: same with a string moved before the last use",
        "let word = \"a\";\nlet view = same(&word);\nlet moved = word;\nlog(view);\n",
        Some(("R0203", "word", "&word")),
        (2333, 180, 6),
    ),
    (
        "control: identity with a string moved before the last use",
        "let word = \"a\";\nlet view = identity(&word);\nlet moved = word;\nlog(view);\n",
        Some(("R0203", "word", "&word")),
        (2333, 180, 6),
    ),
    (
        "control: same with a string moved after the last use",
        "let word = \"a\";\nlet view = same(&word);\nlog(view);\nlet moved = word;\n",
        None,
        (6835, 403, 6),
    ),
    (
        "control: the non-generic call stays unadmitted",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = sameList(&arguments);\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("", "sameList(&arguments)", "")),
        (3399, 293, 7),
    ),
    (
        "grouped argument: same moved before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = same((&arguments));\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("R0203", "arguments", "&arguments")),
        (3961, 607, 7),
    ),
    (
        "grouped call: same moved before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = (same(&arguments));\nlet moved = arguments;\n{SELECT}log(name);\n",
        Some(("R0203", "arguments", "&arguments")),
        (3960, 607, 7),
    ),
    (
        "doubly grouped call: identity disposed before the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = ((identity(&arguments)));\ndispose(arguments);\n{SELECT}log(name);\n",
        Some(("R0203", "dispose(arguments)", "&arguments")),
        (4009, 621, 8),
    ),
    (
        "grouped argument and call: same moved after the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = (same((&arguments)));\n{SELECT}log(name);\nlet moved = arguments;\n",
        None,
        (5148, 1155, 8),
    ),
    (
        "grouped call: identity disposed after the last use of the result",
        "let arguments = [\"Ada\", \"Lin\"];\nlet view = (identity(&arguments));\n{SELECT}log(name);\ndispose(arguments);\n",
        None,
        (5265, 1218, 7),
    ),
    (
        "grouped call: same with a string moved before the last use",
        "let word = \"a\";\nlet view = (same(&word));\nlet moved = word;\nlog(view);\n",
        Some(("R0203", "word", "&word")),
        (2338, 181, 7),
    ),
    (
        "grouped argument: same with a string moved before the last use",
        "let word = \"a\";\nlet view = same((&word));\nlet moved = word;\nlog(view);\n",
        Some(("R0203", "word", "&word")),
        (2339, 181, 7),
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
        |index, graph, receipt| {
            let (name, _, expected, triple) = GENERIC_LOANS[index];
            let (module, targeted) = startup_of(graph, receipt);
            assert_limits(receipt, module, BodyOwner::Startup, &targeted, triple);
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
    for (grouped, bare, sets_depth) in GROUPED_LOANS {
        let (name, _, expected, (_, _, depth)) = GENERIC_LOANS[grouped];
        let (bare_name, _, bare_expected, (_, _, bare_depth)) = GENERIC_LOANS[bare];
        assert_eq!(expected, bare_expected, "{name} against {bare_name}");
        let context = format!("{name}: {depth} against {bare_name}: {bare_depth}");
        if sets_depth {
            assert!(depth > bare_depth, "{context}");
        } else {
            assert!(depth >= bare_depth, "{context}");
        }
    }
}
