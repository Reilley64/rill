use super::*;

#[test]
fn option_admission_at_maximum_depth_does_not_double_per_level() {
    fn deep_option(depth: usize) -> String {
        format!("{}i32{}", "Option<".repeat(depth), ">".repeat(depth))
    }
    let mut source = String::from("import std::log;\nimport std::option::Option;\n");
    for depth in [4usize, 8, 12, 16] {
        source.push_str(&format!(
            "function f{depth}(d: {}): i32 {{ return 1i32; }}\n",
            deep_option(depth)
        ));
    }
    source.push_str(
        "if (f4(Option.None) == 1i32 && f8(Option.None) == 1i32\n\
         && f12(Option.None) == 1i32 && f16(Option.None) == 1i32) { log(\"ok\"); }\n",
    );
    probe(
        "option_admission::option_admission_at_maximum_depth_does_not_double_per_level",
        &source,
        |_, module, receipt| {
            let mut previous: Option<(usize, usize)> = None;
            for depth in [4usize, 8, 12, 16] {
                let declaration = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(&format!("f{depth}")))
                    .unwrap();
                let local = lower_body(receipt, module, &declaration.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the deep option body finishes");
                assert_eq!(local.completion(), Completion::Checked, "f{depth}");
                let statistics = local.statistics();
                if let Some((_, previous_entries)) = previous {
                    let growth = statistics.entries.saturating_sub(previous_entries);
                    assert!(
                        growth < 4_000,
                        "f{depth} admission entries grow by {growth} over the previous depth; \
                         a walk that checks the argument and the substituted payload again \
                         doubles per level"
                    );
                }
                previous = Some((statistics.work, statistics.entries));
            }
        },
    );
}
