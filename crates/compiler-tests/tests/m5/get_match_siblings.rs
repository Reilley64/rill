use super::guards::assert_targeted_caps;
use super::output::programs;
use super::*;
use compiler::analysis::ownership::lower_root;
use compiler::analysis::scalars::BodyOwner;

type Triple = (usize, usize, usize);

const HEAD: &str = "import std::log;
import std::collection::{first, get as at};
import std::string::append;
import std::option::Option;
";

struct Sibling {
    name: &'static str,
    body: &'static str,
    root: &'static str,
    blocker: &'static str,
    targeted: Triple,
}

const SIBLINGS: [Sibling; 12] = [
    Sibling {
        name: "list of bools",
        body: "let flags = [true, false];\nlog(\"x\");\n",
        root: "startup",
        blocker: "flags",
        targeted: (1914, 10, 1),
    },
    Sibling {
        name: "list of strings in a function",
        body: "function names(): void { let items = [\"a\"]; }\n",
        root: "names",
        blocker: "items",
        targeted: (1903, 7, 1),
    },
    Sibling {
        name: "list of named strings",
        body: "let word = \"a\";\nlet items = [word];\nlog(\"x\");\n",
        root: "startup",
        blocker: "items",
        targeted: (1923, 15, 1),
    },
    Sibling {
        name: "list from a function, startup",
        body: "function make(): List<string> { return [\"a\"]; }\nlet arguments = make();\nlog(\"x\");\n",
        root: "startup",
        blocker: "arguments",
        targeted: (1926, 15, 1),
    },
    Sibling {
        name: "list from a function, function",
        body: "function make(): List<string> { return [\"a\"]; }\nlet arguments = make();\nlog(\"x\");\n",
        root: "make",
        blocker: "[\"a\"]",
        targeted: (1918, 14, 2),
    },
    Sibling {
        name: "owned list parameter",
        body: "function pick(arguments: List<string>): void { let found = at(&arguments, 1u64); }\n",
        root: "pick",
        blocker: "arguments: List<string>",
        targeted: (1909, 11, 0),
    },
    Sibling {
        name: "get on a list of i32",
        body: "let numbers = [1i32, 2i32];\nlet found = at(&numbers, 0u64);\n",
        root: "startup",
        blocker: "found",
        targeted: (1942, 15, 1),
    },
    Sibling {
        name: "match on a built option, literal arm",
        body: "let word = \"a\";\nlet name = match (Option.Some(&word)) {\n  Option.Some(given) => given,\n  Option.None => &\"world\",\n};\nlog(name);\n",
        root: "startup",
        blocker: "match (Option.Some(&word)) {\n  Option.Some(given) => given,\n  Option.None => &\"world\",\n}",
        targeted: (2048, 37, 5),
    },
    Sibling {
        name: "match on a built option, named arm",
        body: "let word = \"a\";\nlet other = \"b\";\nlet name = match (Option.Some(&word)) {\n  Option.Some(given) => given,\n  Option.None => &other,\n};\nlog(name);\n",
        root: "startup",
        blocker: "match (Option.Some(&word)) {\n  Option.Some(given) => given,\n  Option.None => &other,\n}",
        targeted: (2060, 44, 5),
    },
    Sibling {
        name: "match with the arms swapped",
        body: "let word = \"a\";\nlet name = match (Option.Some(&word)) {\n  Option.None => &\"world\",\n  Option.Some(given) => given,\n};\nlog(name);\n",
        root: "startup",
        blocker: "match (Option.Some(&word)) {\n  Option.None => &\"world\",\n  Option.Some(given) => given,\n}",
        targeted: (2048, 37, 5),
    },
    Sibling {
        name: "match with a guard",
        body: "let word = \"a\";\nlet name = match (Option.Some(&word)) {\n  Option.Some(given) if true => given,\n  Option.None => &\"world\",\n  Option.Some(other) => other,\n};\nlog(name);\n",
        root: "startup",
        blocker: "match (Option.Some(&word)) {\n  Option.Some(given) if true => given,\n  Option.None => &\"world\",\n  Option.Some(other) => other,\n}",
        targeted: (2056, 41, 5),
    },
    Sibling {
        name: "match on an owned text option",
        body: "let name = match (Option.Some(\"a\")) {\n  Option.Some(given) => given,\n  Option.None => \"world\",\n};\nlog(&name);\n",
        root: "startup",
        blocker: "match (Option.Some(\"a\")) {\n  Option.Some(given) => given,\n  Option.None => \"world\",\n}",
        targeted: (2035, 29, 6),
    },
];

#[test]
fn unadmitted_siblings_keep_their_parent_caps_and_blockers() {
    let sources: Vec<String> = SIBLINGS
        .iter()
        .map(|sibling| format!("{}\n{HEAD}{}", super::IMPORTS, sibling.body))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "get_match_siblings::unadmitted_siblings_keep_their_parent_caps_and_blockers",
        &sources,
        |index, graph, receipt| {
            let sibling = &SIBLINGS[index];
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let declaration = module
                .declarations
                .iter()
                .find(|d| d.name.as_deref() == Some(sibling.root));
            let owner = declaration.map_or(BodyOwner::Startup, |d| BodyOwner::Declaration(&d.id));
            let report = lower_root(receipt, module, owner, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the root lowering finishes");
            assert_eq!(
                report.completion(),
                Completion::Incomplete,
                "{}",
                sibling.name
            );
            assert_eq!(
                report.blocked_at().unwrap().span.bytes(),
                sibling.blocker.as_bytes(),
                "{}",
                sibling.name
            );
            assert_targeted_caps(receipt, graph, sibling.root, sibling.targeted);
        },
    );
}
