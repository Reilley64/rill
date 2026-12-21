use super::generic_calls::instances;
use super::guards::{assert_graph_caps, assert_targeted_caps};
use super::output::{programs, startup};
use super::roots::assert_limits;
use super::*;
use compiler::analysis::ownership::{GraphReport, Place, analyze_ownership, lower_root};
use compiler::analysis::scalars::BodyOwner;
use std::collections::BTreeMap;

type Triple = (usize, usize, usize);

fn text(place: &Place<'_>) -> String {
    let root = String::from_utf8_lossy(place.root.span.bytes()).into_owned();
    match (place.projection, place.field()) {
        (None, _) => root,
        (Some(_), Some(field)) => format!("{root}.{}", field.name.as_deref().unwrap()),
        (Some(projection), None) => panic!("unexpected projection {projection:?}"),
    }
}

fn site_text(site: &compiler::analysis::scalars::Site<'_>) -> String {
    String::from_utf8_lossy(site.span.bytes()).into_owned()
}

fn declaration(
    graph: &loader::Graph,
    report: &GraphReport<'_>,
    id: &loader::DeclarationId,
) -> String {
    let source = match report
        .roots()
        .iter()
        .find(|root| root.owner() == BodyOwner::Declaration(id))
    {
        Some(root) => site_text(&root.site()),
        None => graph
            .modules()
            .iter()
            .flat_map(|module| &module.declarations)
            .find(|declaration| declaration.id == *id)
            .map(|declaration| String::from_utf8_lossy(declaration.span.bytes()).into_owned())
            .unwrap(),
    };
    source[..source.find(" {").unwrap_or(source.len())]
        .trim_end_matches(';')
        .to_owned()
}

fn operation(graph: &loader::Graph, report: &GraphReport<'_>, operation: &Operation<'_>) -> String {
    match operation {
        Operation::None => "none".to_owned(),
        Operation::Initialize(place) => format!("init {}", text(place)),
        Operation::Borrow {
            source,
            holder,
            exclusive,
            ..
        } => format!(
            "borrow{} {} in {}",
            if *exclusive { " exclusive" } else { "" },
            text(source),
            text(holder)
        ),
        Operation::BorrowStatic { holder, literal } => {
            format!("borrow-static {} in {}", site_text(literal), text(holder))
        }
        Operation::Copy {
            from,
            into: Some(into),
        } => format!("copy {} into {}", text(from), text(into)),
        Operation::Move {
            from,
            into: Some(into),
        } => format!("move {} into {}", text(from), text(into)),
        Operation::Call { callee: id, .. } => format!("call {}", declaration(graph, report, id)),
        Operation::CommitListText { elements, into, .. } => format!(
            "commit-list {} into {}",
            elements.iter().map(text).collect::<Vec<_>>().join(" "),
            text(into)
        ),
        Operation::TestVariant { operand, .. } => format!("test {}", text(operand)),
        Operation::TakeOptionPayload { operand, into } => {
            format!("take {} into {}", text(operand), text(into))
        }
        Operation::TakeResultSuccess { operand, into } => format!(
            "take success {} into {}",
            text(operand),
            into.as_ref().map_or("nothing".to_owned(), text)
        ),
        Operation::Drop(place) => format!("drop {}", text(place)),
        Operation::WriteLine { text: place } => format!("write-line {}", text(place)),
        Operation::AppendText { target, text: from } => {
            format!("append {} to {}", text(from), text(target))
        }
        Operation::Export(place) => format!("export {}", text(place)),
        Operation::Cleanup(actions) => {
            let actions: Vec<_> = actions
                .iter()
                .map(|action| match action {
                    Obligation::EndStorage(place) => format!("end {}", text(place)),
                    Obligation::Drop(place) => format!("drop {}", text(place)),
                    Obligation::DisposeListText { operand, .. } => {
                        format!("dispose-list {}", text(operand))
                    }
                    Obligation::DisposeList { operand, .. } => {
                        format!("dispose list {}", text(operand))
                    }
                    other => panic!("unexpected cleanup {:.80}", format!("{other:?}")),
                })
                .collect();
            format!("cleanup [{}]", actions.join("; "))
        }
        other => panic!("unexpected operation {:.80}", format!("{other:?}")),
    }
}

pub(super) fn trace(graph: &loader::Graph, report: &GraphReport<'_>, mir: &Mir<'_>) -> Vec<String> {
    struct Walk<'a, 'g> {
        graph: &'a loader::Graph,
        report: &'a GraphReport<'g>,
        mir: &'a Mir<'g>,
        seen: BTreeMap<usize, usize>,
        lines: Vec<String>,
    }
    impl Walk<'_, '_> {
        fn walk(&mut self, mut pc: usize) {
            loop {
                if let Some(label) = self.seen.get(&pc) {
                    self.lines.push(format!("goto {label}"));
                    return;
                }
                let label = self.seen.len();
                self.seen.insert(pc, label);
                let block = &self.mir.blocks[pc];
                self.lines.push(format!(
                    "{label}: {}",
                    operation(self.graph, self.report, &block.operation)
                ));
                match block.terminator {
                    Terminator::Goto(next) => pc = next,
                    Terminator::Branch { yes, no } | Terminator::BranchOn { yes, no, .. } => {
                        self.lines.push("yes:".to_owned());
                        self.walk(yes);
                        self.lines.push("no:".to_owned());
                        self.walk(no);
                        return;
                    }
                    Terminator::Return => {
                        self.lines.push("return".to_owned());
                        return;
                    }
                    Terminator::FinishStartup => {
                        self.lines.push("finish startup".to_owned());
                        return;
                    }
                    Terminator::FinishExpectation => {
                        self.lines.push("finish expectation".to_owned());
                        return;
                    }
                }
            }
        }
    }
    let mut walk = Walk {
        graph,
        report,
        mir,
        seen: BTreeMap::new(),
        lines: Vec::new(),
    };
    walk.walk(mir.entry);
    walk.lines
}

const HEAD: &str = "import std::log;
import std::collection::{first, get as at};
import std::string::append;
import std::option::Option;
";
const ARGUMENTS: &str = "let arguments = [\"Ada\", \"Lin\"];\n";
const SELECT: &str = "let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};
";
const GREET: &str = "let mut greeting = \"Hello \";
append(&mut greeting, name);
log(&greeting);
";

fn program(body: &str) -> String {
    format!("{}\n{HEAD}{body}", super::IMPORTS)
}

fn root_named<'a, 'g>(
    report: &'a GraphReport<'g>,
    prefix: &str,
) -> &'a compiler::analysis::ownership::RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| {
            root.site().module.path == "collection.rill"
                && root.site().span.bytes().starts_with(prefix.as_bytes())
        })
        .unwrap()
}

fn lines(trace: &[&str]) -> Vec<String> {
    trace.iter().map(|line| (*line).to_owned()).collect()
}

#[test]
fn the_name_selection_reaches_checked_as_one_ordered_sequence_through_the_std_get() {
    let source = program(&format!("{ARGUMENTS}{SELECT}{GREET}"));
    programs(
        "get_match::the_name_selection_reaches_checked_as_one_ordered_sequence_through_the_std_get",
        &[&source],
        |_, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Checked);
            assert_eq!(
                trace(graph, &report, root.mir().unwrap()),
                lines(&[
                    "0: init \"Ada\"",
                    "1: init \"Lin\"",
                    "2: commit-list \"Ada\" \"Lin\" into arguments",
                    "3: borrow arguments in &arguments",
                    "4: init 1u64",
                    "5: call implement<T> get<&List<T>, u64, &T>(source: &List<T>, index: u64): Option<&T>",
                    "6: test at(&arguments, 1u64)",
                    "yes:",
                    "7: take at(&arguments, 1u64) into given",
                    "8: copy given into name",
                    "9: none",
                    "10: init greeting",
                    "11: borrow exclusive greeting in &mut greeting",
                    "12: copy name into name",
                    "13: call function append(target: &mut string, text: &string): void",
                    "14: none",
                    "15: borrow greeting in &greeting",
                    "16: call implement log(text: &string): void",
                    "17: none",
                    "18: cleanup [drop greeting; end name; dispose-list arguments]",
                    "19: none",
                    "finish startup",
                    "no:",
                    "20: none",
                    "21: borrow-static \"world\" in name",
                    "22: init greeting",
                    "23: borrow exclusive greeting in &mut greeting",
                    "24: copy name into name",
                    "25: call function append(target: &mut string, text: &string): void",
                    "26: none",
                    "27: borrow greeting in &greeting",
                    "28: call implement log(text: &string): void",
                    "29: none",
                    "30: cleanup [drop greeting; end name; dispose-list arguments]",
                    "goto 19",
                ])
            );
        },
    );
}

#[test]
fn the_std_get_and_first_implementations_are_proved_roots_that_call_the_lookup_bridge() {
    let source = program(&format!(
        "{ARGUMENTS}let found = at(&arguments, 1u64);\nlet head = first(&arguments);\n"
    ));
    programs(
        "get_match::the_std_get_and_first_implementations_are_proved_roots_that_call_the_lookup_bridge",
        &[&source],
        |_, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let get = root_named(&report, "implement<T> get");
            assert_eq!(get.completion(), Completion::Checked);
            assert_eq!(
                trace(graph, &report, get.mir().unwrap()),
                lines(&[
                    "0: copy source: &List<T> into source",
                    "1: copy index: u64 into index",
                    "2: call function lookupList<T>(source: &List<T>, index: u64): Option<&T>",
                    "3: export lookupList(source, index)",
                    "4: cleanup [end index: u64; end source: &List<T>]",
                    "5: none",
                    "return",
                ])
            );
            let first = root_named(&report, "implement<T> first");
            assert_eq!(first.completion(), Completion::Checked);
            assert_eq!(
                trace(graph, &report, first.mir().unwrap()),
                lines(&[
                    "0: copy source: &List<T> into source",
                    "1: init 0u64",
                    "2: call function lookupList<T>(source: &List<T>, index: u64): Option<&T>",
                    "3: export lookupList(source, 0u64)",
                    "4: cleanup [end source: &List<T>]",
                    "5: none",
                    "return",
                ])
            );
            let module = graph
                .modules()
                .iter()
                .find(|module| module.key.path == "collection.rill")
                .unwrap();
            for (root, caps) in [(get, (3408, 420, 5)), (first, (3359, 398, 5))] {
                let BodyOwner::Declaration(id) = root.owner() else {
                    unreachable!()
                };
                let targeted = lower_root(receipt, module, root.owner(), AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the root lowering finishes");
                assert_eq!(targeted.completion(), Completion::Checked, "{id:?}");
                assert_eq!(
                    trace(graph, &report, targeted.mir().unwrap()),
                    trace(graph, &report, root.mir().unwrap())
                );
                assert_limits(receipt, module, root.owner(), &targeted, caps);
            }
            assert_eq!(
                trace(graph, &report, startup(&report).mir().unwrap()),
                lines(&[
                    "0: init \"Ada\"",
                    "1: init \"Lin\"",
                    "2: commit-list \"Ada\" \"Lin\" into arguments",
                    "3: borrow arguments in &arguments",
                    "4: init 1u64",
                    "5: call implement<T> get<&List<T>, u64, &T>(source: &List<T>, index: u64): Option<&T>",
                    "6: borrow arguments in &arguments",
                    "7: call implement<T> first<&List<T>, &T>(source: &List<T>): Option<&T>",
                    "8: cleanup [end head; end found; dispose-list arguments]",
                    "9: none",
                    "finish startup",
                ])
            );
        },
    );
}

struct Form {
    name: &'static str,
    body: &'static str,
    targeted: Triple,
    graph: Triple,
}

const FORMS: [Form; 8] = [
    Form {
        name: "bare",
        body: "let arguments = [\"Ada\", \"Lin\"];
let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};
log(name);
",
        targeted: (4468, 853, 8),
        graph: (201700, 6188, 8),
    },
    Form {
        name: "list group",
        body: "let arguments = ([\"Ada\", \"Lin\"]);
let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};
log(name);
",
        targeted: (4473, 854, 8),
        graph: (201765, 6189, 8),
    },
    Form {
        name: "borrow group",
        body: "let arguments = [\"Ada\", \"Lin\"];
let name = match (at(&(arguments), 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};
log(name);
",
        targeted: (4471, 854, 9),
        graph: (201763, 6189, 9),
    },
    Form {
        name: "scrutinee group",
        body: "let arguments = [\"Ada\", \"Lin\"];
let name = match ((at(&arguments, 1u64))) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};
log(name);
",
        targeted: (4472, 854, 9),
        graph: (201764, 6189, 9),
    },
    Form {
        name: "arm groups",
        body: "let arguments = [\"Ada\", \"Lin\"];
let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => (given),
  Option.None => (&(\"world\")),
};
log(name);
",
        targeted: (4479, 856, 8),
        graph: (201891, 6191, 8),
    },
    Form {
        name: "match group",
        body: "let arguments = [\"Ada\", \"Lin\"];
let name = (match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
});
log(name);
",
        targeted: (4473, 854, 9),
        graph: (201765, 6189, 9),
    },
    Form {
        name: "scope",
        body: "{
  let arguments = [\"Ada\", \"Lin\"];
  let name = match (at(&arguments, 1u64)) {
    Option.Some(given) => given,
    Option.None => &\"world\",
  };
  log(name);
}
",
        targeted: (4468, 852, 9),
        graph: (201758, 6187, 9),
    },
    Form {
        name: "greeting",
        body: "let arguments = [\"Ada\", \"Lin\"];
let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};
let mut greeting = \"Hello \";
append(&mut greeting, name);
log(&greeting);
",
        targeted: (5580, 1401, 8),
        graph: (203394, 6738, 8),
    },
];

#[test]
fn grouped_and_scoped_selections_are_checked_and_add_depth_once_per_layer() {
    let sources: Vec<String> = FORMS.iter().map(|form| program(form.body)).collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "get_match::grouped_and_scoped_selections_are_checked_and_add_depth_once_per_layer",
        &sources,
        |index, graph, receipt| {
            let form = &FORMS[index];
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_eq!(
                startup(&report).completion(),
                Completion::Checked,
                "{}",
                form.name
            );
            assert_targeted_caps(receipt, graph, "startup", form.targeted);
            assert_graph_caps(receipt, &report, form.graph, form.name);
            if crate::limit::reporting() {
                return;
            }
            let depth = |label: &str| {
                FORMS
                    .iter()
                    .find(|form| form.name == label)
                    .unwrap()
                    .targeted
                    .2
            };
            for deeper in ["borrow group", "scrutinee group", "match group", "scope"] {
                assert_eq!(depth(deeper), depth("bare") + 1, "{deeper}");
            }
            for level in ["list group", "arm groups"] {
                assert_eq!(depth(level), depth("bare"), "{level}");
            }
        },
    );
}

#[test]
fn a_string_list_literal_is_an_owner_cleaned_at_scope_end_in_one_ordered_list() {
    let sources = [
        program("let arguments = [\"Ada\", \"Lin\"];\nlog(\"x\");\n"),
        program("let arguments = ([\"Ada\", \"Lin\"]);\nlog(\"x\");\n"),
        program("{ let arguments = [\"Ada\", \"Lin\"]; log(\"x\"); }\n"),
    ];
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "get_match::a_string_list_literal_is_an_owner_cleaned_at_scope_end_in_one_ordered_list",
        &sources,
        |index, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Checked, "{index}");
            let expected = lines(&[
                "0: init \"Ada\"",
                "1: init \"Lin\"",
                "2: commit-list \"Ada\" \"Lin\" into arguments",
                "3: init \"x\"",
                "4: call implement log(text: string): void",
                "5: none",
                "6: cleanup [dispose-list arguments]",
                "7: none",
                "finish startup",
            ]);
            assert_eq!(
                trace(graph, &report, root.mir().unwrap()),
                expected,
                "{index}"
            );
        },
    );
}

#[test]
fn code_after_a_diverging_statement_grants_no_owner_and_no_lookup() {
    let source = program(&format!(
        "import std::panic;\npanic(\"stop\");\n{ARGUMENTS}{SELECT}{GREET}"
    ));
    programs(
        "get_match::code_after_a_diverging_statement_grants_no_owner_and_no_lookup",
        &[&source],
        |_, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Checked);
            assert_eq!(
                trace(graph, &report, root.mir().unwrap()),
                lines(&[
                    "0: init \"stop\"",
                    "1: call implement panic(message: string): never",
                    "2: none",
                    "finish startup",
                ])
            );
        },
    );
}

#[test]
fn a_borrow_static_carries_the_literal_it_borrows() {
    let source = program(
        "let mut greeting = \"Hello \";\nlet name = &\"world\";\nappend(&mut greeting, name);\n",
    );
    programs(
        "get_match::a_borrow_static_carries_the_literal_it_borrows",
        &[&source],
        |_, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Checked);
            let statics: Vec<_> = root
                .mir()
                .unwrap()
                .blocks
                .iter()
                .filter_map(|block| match &block.operation {
                    Operation::BorrowStatic { holder, literal } => {
                        let module = graph
                            .modules()
                            .iter()
                            .find(|module| module.key == *literal.module)
                            .unwrap();
                        let borrow = &module.syntax.nodes[block.site.node];
                        Some((
                            text(holder),
                            site_text(literal),
                            borrow.children.as_slice() == [literal.node],
                        ))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(statics, [("name".to_owned(), "\"world\"".to_owned(), true)]);
        },
    );
}

#[test]
fn the_get_call_carries_the_typed_substitution_of_its_family() {
    let source = program(&format!("{ARGUMENTS}{SELECT}"));
    programs(
        "get_match::the_get_call_carries_the_typed_substitution_of_its_family",
        &[&source],
        |_, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_eq!(
                instances(graph, startup(&report)),
                lines(&["<&List<string>, u64, &string>"])
            );
        },
    );
}

type Finding = (&'static str, &'static str, &'static str);

const LOANS: [(&str, &str, Option<Finding>); 4] = [
    (
        "arguments outlives the last use of name",
        "log(name);\ndispose(arguments);\n",
        None,
    ),
    (
        "disposed before the last use of name",
        "dispose(arguments);\nlog(name);\n",
        Some(("R0203", "dispose(arguments)", "&arguments")),
    ),
    (
        "moved before the last use of name",
        "let moved = arguments;\nlog(name);\n",
        Some(("R0203", "arguments", "&arguments")),
    ),
    (
        "moved after the last use of name",
        "log(name);\nlet moved = arguments;\n",
        None,
    ),
];

// docs/rfcs/0007-ownership-borrowing-mutation-and-cleanup.md
#[test]
fn name_depends_on_arguments_so_arguments_outlives_the_last_use_of_name() {
    let sources: Vec<String> = LOANS
        .iter()
        .map(|(_, tail, _)| program(&format!("{ARGUMENTS}{SELECT}{tail}")))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "get_match::name_depends_on_arguments_so_arguments_outlives_the_last_use_of_name",
        &sources,
        |index, _, receipt| {
            let (name, _, finding) = LOANS[index];
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let findings: Vec<_> = report
                .findings()
                .iter()
                .map(|finding| {
                    (
                        finding.code(),
                        site_text(&finding.site),
                        site_text(&finding.related),
                    )
                })
                .collect();
            match finding {
                None => {
                    assert_eq!(startup(&report).completion(), Completion::Checked, "{name}");
                    assert!(findings.is_empty(), "{name}: {findings:?}");
                }
                Some((code, site, related)) => {
                    assert_eq!(
                        startup(&report).completion(),
                        Completion::SourceRejected,
                        "{name}"
                    );
                    assert_eq!(
                        findings,
                        [(code, site.to_owned(), related.to_owned())],
                        "{name}"
                    );
                }
            }
        },
    );
}

#[test]
fn a_named_arm_keeps_the_match_unadmitted_once_the_owner_and_the_lookup_are() {
    let source = program(&format!(
        "{ARGUMENTS}let other = \"fallback\";\nlet name = match (at(&arguments, 1u64)) {{\n  Option.Some(given) => given,\n  Option.None => &other,\n}};\nlog(name);\n"
    ));
    programs(
        "get_match::a_named_arm_keeps_the_match_unadmitted_once_the_owner_and_the_lookup_are",
        &[&source],
        |_, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Incomplete);
            assert_eq!(
                root.blocked_at().unwrap().span.bytes(),
                b"match (at(&arguments, 1u64)) {\n  Option.Some(given) => given,\n  Option.None => &other,\n}"
            );
            assert_targeted_caps(receipt, graph, "startup", (2165, 47, 5));
        },
    );
}
