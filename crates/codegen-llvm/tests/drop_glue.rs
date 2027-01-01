mod support;

use std::process::Command;

const SHARED_RECORD: &str = "import std::log;\nimport std::string::append;\ntype R = { s: string; };\nenum A { Hold(R), Plain }\nenum B { Wrap(R), Empty }\nfunction fa(a: A): i32 { return match (a) { A.Hold(_) => 1i32, A.Plain => 0i32 }; }\nfunction fb(b: B): i32 { return match (b) { B.Wrap(_) => 1i32, B.Empty => 0i32 }; }\nfunction g(): i32 { let mut x = \"glue count text alpha\"; append(&mut x, &\" one\"); let a = A.Hold(R { s: x }); let mut y = \"glue count text beta\"; append(&mut y, &\" two\"); let b = B.Wrap(R { s: y }); return fa(a) + fb(b); }\nif (g() == 2i32) { log(\"ok\"); }\n";

#[test]
fn two_enums_holding_one_record_share_its_single_glue() {
    let Some(built) = support::emit(
        "two_enums_holding_one_record_share_its_single_glue",
        SHARED_RECORD,
    ) else {
        return;
    };
    assert_eq!(built.error, None, "the program lowers");
    let output = built.run();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(output.stdout, b"ok\n", "{output:?}");
    let nm = Command::new("nm")
        .arg(built.object())
        .output()
        .expect("nm runs on the emitted object");
    let text = String::from_utf8_lossy(&nm.stdout).into_owned();
    let drops: Vec<String> = text
        .lines()
        .filter(|line| line.contains("rill.drop."))
        .map(|line| line.to_owned())
        .collect();
    assert_eq!(
        drops.len(),
        4,
        "one glue each for string, R, A and B: {drops:?}"
    );
    assert_eq!(
        drops
            .iter()
            .filter(|name| name.contains("rill.drop.string"))
            .count(),
        1,
        "the string glue is emitted once: {drops:?}"
    );
    let mut nominals: Vec<&str> = drops
        .iter()
        .filter(|name| !name.contains("rill.drop.string"))
        .filter_map(|name| name.split_whitespace().last())
        .collect();
    nominals.sort_unstable();
    nominals.dedup();
    assert_eq!(
        nominals.len(),
        3,
        "two enum glues and the one record glue they share: {drops:?}"
    );
}

const OPTION_INSTANCES: &str = "import std::log;\nimport std::option::Option;\nimport std::string::append;\ntype R1 = { s: string; };\ntype R2 = { t: string; };\nfunction f1(o: Option<R1>): i32 { return match (o) { Option.Some(_) => 1i32, Option.None => 0i32 }; }\nfunction f2(o: Option<R2>): i32 { return match (o) { Option.Some(_) => 1i32, Option.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"glue opt text alpha\"; append(&mut x, &\" one\"); let a = f1(Option.Some(R1 { s: x })); let mut y = \"glue opt text beta\"; append(&mut y, &\" two\"); let b = f2(Option.Some(R2 { t: y })); let c = f1(Option.Some(R1 { s: \"glue opt text gamma, long enough\" })); return a + b + c; }\nif (g() == 3i32) { log(\"ok\"); }\n";

#[test]
fn two_option_instantiations_emit_one_glue_per_type() {
    let Some(built) = support::emit(
        "two_option_instantiations_emit_one_glue_per_type",
        OPTION_INSTANCES,
    ) else {
        return;
    };
    assert_eq!(built.error, None, "the program lowers");
    let output = built.run();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(output.stdout, b"ok\n", "{output:?}");
    let nm = Command::new("nm")
        .arg(built.object())
        .output()
        .expect("nm runs on the emitted object");
    let text = String::from_utf8_lossy(&nm.stdout).into_owned();
    let drops: Vec<String> = text
        .lines()
        .filter(|line| line.contains("rill.drop."))
        .map(|line| line.to_owned())
        .collect();
    assert_eq!(
        drops
            .iter()
            .filter(|name| name.contains("rill.drop.string"))
            .count(),
        1,
        "the string glue is emitted once: {drops:?}"
    );
    let mut nominals: Vec<String> = drops
        .iter()
        .filter(|name| !name.contains("rill.drop.string"))
        .map(|name| name.to_owned())
        .collect();
    nominals.sort_unstable();
    let before = nominals.len();
    nominals.dedup();
    assert_eq!(
        nominals.len(),
        before,
        "no nominal glue is emitted twice, however many times its type is used: {drops:?}"
    );
    assert_eq!(
        nominals.len(),
        4,
        "one glue each for R1, R2, Option<R1> and Option<R2>: {drops:?}"
    );
}
