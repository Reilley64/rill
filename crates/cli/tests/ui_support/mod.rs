use rill_test_support::run_staged;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct Config<'a> {
    pub tree: &'a Path,
    pub rill: &'a Path,
    pub work: &'a Path,
    pub llvm: bool,
    pub filter: Option<&'a str>,
    pub bless: bool,
    pub ci: bool,
    pub threads: usize,
    pub out: &'a mut dyn Write,
}

pub struct Args {
    pub bless: bool,
    pub filter: Option<String>,
    pub threads: usize,
}

pub fn parse_args(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut bless = false;
    let mut filter: Option<String> = None;
    let mut threads = 8;
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        if arg == "--bless" {
            bless = true;
        } else if let Some(value) = arg.strip_prefix("--test-threads=") {
            threads = parse_threads(value)?;
        } else if arg == "--test-threads" {
            let value = args
                .next()
                .ok_or_else(|| String::from("error: --test-threads requires a value"))?;
            threads = parse_threads(&value)?;
        } else if arg.starts_with("--") {
            return Err(format!("error: unknown option {arg}"));
        } else if filter.is_none() {
            filter = Some(arg);
        } else {
            return Err(format!("error: more than one filter: {arg}"));
        }
    }
    Ok(Args {
        bless,
        filter,
        threads,
    })
}

fn parse_threads(value: &str) -> Result<usize, String> {
    let threads = value
        .parse::<usize>()
        .map_err(|_| format!("error: --test-threads requires a number: {value}"))?;
    if threads == 0 {
        return Err(String::from(
            "error: --test-threads requires a number above zero",
        ));
    }
    Ok(threads)
}

struct Runner<'a> {
    tree: &'a Path,
    rill: &'a Path,
    work: &'a Path,
    llvm: bool,
    bless: bool,
}

pub enum Directive {
    CheckPass,
    CheckFail,
    RunPass,
    RunFail(i32),
    TestPass,
    TestFail,
}

pub struct Program {
    pub family: String,
    pub name: String,
    pub directive: Directive,
    pub sources: Vec<PathBuf>,
    pub entry: PathBuf,
}

impl Program {
    fn id(&self) -> String {
        format!("{}/{}", self.family, self.name)
    }
}

enum Save {
    Text(String),
    Bytes(Vec<u8>),
}

struct Outcome {
    id: String,
    ok: bool,
    sound: bool,
    detail: String,
    saves: Vec<(String, Save)>,
}

impl Outcome {
    fn unsound(id: String, detail: String) -> Self {
        Self {
            id,
            ok: false,
            sound: false,
            detail,
            saves: Vec::new(),
        }
    }

    fn differs(id: String, detail: String, saves: Vec<(String, Save)>) -> Self {
        Self {
            id,
            ok: false,
            sound: true,
            detail,
            saves,
        }
    }
}

pub fn run(cfg: Config<'_>) -> ExitCode {
    if cfg.bless && cfg.ci {
        let _ = writeln!(cfg.out, "error: refusing to bless when CI is set");
        return ExitCode::from(101);
    }
    let runner = Runner {
        tree: cfg.tree,
        rill: cfg.rill,
        work: cfg.work,
        llvm: cfg.llvm,
        bless: cfg.bless,
    };
    let programs = match discover(cfg.tree, cfg.filter) {
        Ok(programs) => programs,
        Err(error) => {
            let _ = writeln!(cfg.out, "error: {error}");
            return ExitCode::from(101);
        }
    };
    let (programs, left_out) = if cfg.llvm {
        (programs, 0)
    } else {
        let mut left_out = 0;
        let programs = programs
            .into_iter()
            .filter(|program| {
                let kept = !matches!(
                    program.directive,
                    Directive::RunPass
                        | Directive::RunFail(_)
                        | Directive::TestPass
                        | Directive::TestFail
                );
                if !kept {
                    left_out += 1;
                }
                kept
            })
            .collect::<Vec<_>>();
        (programs, left_out)
    };
    let next = AtomicUsize::new(0);
    let outcomes = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..programs.len().min(cfg.threads) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(program) = programs.get(index) else {
                        break;
                    };
                    let outcome = run_program(&runner, program);
                    outcomes.lock().unwrap().push(outcome);
                }
            });
        }
    });
    let mut outcomes = outcomes.into_inner().unwrap();
    outcomes.sort_by_key(|outcome| outcome.id.clone());
    let mut passed = 0;
    for outcome in &outcomes {
        if outcome.ok {
            passed += 1;
        }
        let _ = writeln!(
            cfg.out,
            "test {} ... {}",
            outcome.id,
            if outcome.ok { "ok" } else { "FAILED" }
        );
        if !outcome.ok && !outcome.detail.is_empty() {
            let _ = writeln!(cfg.out, "{}", outcome.detail);
        }
    }
    if cfg.bless {
        let mut save_errors = false;
        for outcome in outcomes.iter().filter(|outcome| outcome.sound) {
            for (rel, content) in &outcome.saves {
                let path = cfg.tree.join(rel);
                let bytes: &[u8] = match content {
                    Save::Text(text) => text.as_bytes(),
                    Save::Bytes(bytes) => bytes,
                };
                if bytes.is_empty() {
                    if path.exists() {
                        match fs::remove_file(&path) {
                            Ok(()) => {
                                let _ = writeln!(cfg.out, "deleted {rel}");
                            }
                            Err(error) => {
                                let _ = writeln!(cfg.out, "error: cannot delete {rel}: {error}");
                                save_errors = true;
                            }
                        }
                    }
                } else if fs::read(&path).ok().as_deref() != Some(bytes) {
                    match fs::write(&path, bytes) {
                        Ok(()) => {
                            let _ = writeln!(cfg.out, "wrote {rel}");
                        }
                        Err(error) => {
                            let _ = writeln!(cfg.out, "error: cannot write {rel}: {error}");
                            save_errors = true;
                        }
                    }
                }
            }
        }
        if save_errors {
            return ExitCode::from(101);
        }
    }
    let failed = outcomes.len() - passed;
    if left_out > 0 {
        let _ = writeln!(
            cfg.out,
            "left out {left_out} files that need the llvm feature"
        );
    }
    let _ = writeln!(
        cfg.out,
        "test result: {}. {passed} passed; {failed} failed",
        if failed == 0 { "ok" } else { "FAILED" }
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(101)
    }
}

#[derive(PartialEq, Clone, Copy)]
enum SavedKind {
    Stderr,
    RunStdout,
    RunStderr,
    TestStdout,
    TestStderr,
}

struct Saved {
    display: String,
    base: String,
    kind: SavedKind,
    empty: bool,
}

fn split_saved(file_name: &str) -> Option<(String, SavedKind)> {
    for (suffix, kind) in [
        (".run.stdout", SavedKind::RunStdout),
        (".run.stderr", SavedKind::RunStderr),
        (".test.stdout", SavedKind::TestStdout),
        (".test.stderr", SavedKind::TestStderr),
        (".stderr", SavedKind::Stderr),
    ] {
        if let Some(base) = file_name.strip_suffix(suffix)
            && !base.is_empty()
        {
            return Some((base.to_owned(), kind));
        }
    }
    None
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn allowed(kinds: &[SavedKind], kind: SavedKind) -> bool {
    match kind {
        SavedKind::Stderr => true,
        SavedKind::RunStdout | SavedKind::RunStderr => kinds.contains(&SavedKind::RunStdout),
        SavedKind::TestStdout | SavedKind::TestStderr => kinds.contains(&SavedKind::TestStdout),
    }
}

fn discover(tree: &Path, filter: Option<&str>) -> Result<Vec<Program>, String> {
    let mut problems: Vec<String> = Vec::new();
    let mut programs: Vec<Program> = Vec::new();
    let mut saved: Vec<(String, Saved)> = Vec::new();
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut families = match fs::read_dir(tree) {
        Ok(entries) => entries
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, std::io::Error>>()
            .map_err(|error| error.to_string())?,
        Err(error) => return Err(format!("cannot read {}: {error}", tree.display())),
    };
    families.sort();
    for family in families {
        let family_name = family.file_name().unwrap().to_string_lossy().into_owned();
        if family_name.starts_with('.') {
            continue;
        }
        if !valid_name(&family_name) {
            problems.push(format!("{family_name}: an invalid name"));
            continue;
        }
        if !family.is_dir() {
            problems.push(format!("{family_name}: a stray file in the test tree"));
            continue;
        }
        let mut entries: Vec<PathBuf> = fs::read_dir(&family)
            .map_err(|error| error.to_string())?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        entries.sort();
        for entry in entries {
            let file_name = entry.file_name().unwrap().to_string_lossy().into_owned();
            if file_name.starts_with('.') {
                continue;
            }
            if entry.is_dir() {
                if !valid_name(&file_name) {
                    problems.push(format!("{family_name}/{file_name}: an invalid name"));
                    continue;
                }
                let main = entry.join("main.rill");
                if !main.is_file() {
                    problems.push(format!(
                        "{family_name}/{file_name}: a directory without main.rill"
                    ));
                    continue;
                }
                for inner in fs::read_dir(&entry).map_err(|error| error.to_string())? {
                    let inner = inner.map_err(|error| error.to_string())?;
                    let inner_name = inner.file_name().to_string_lossy().into_owned();
                    if inner_name.starts_with('.') {
                        continue;
                    }
                    if !inner.path().is_file()
                        || inner.path().extension().and_then(|e| e.to_str()) != Some("rill")
                    {
                        problems.push(format!(
                            "{family_name}/{file_name}/{inner_name}: a stray file in a program directory"
                        ));
                    }
                }
                if seen.contains(&(family_name.clone(), file_name.clone())) {
                    problems.push(format!("{family_name}/{file_name}: a duplicate name"));
                    continue;
                }
                seen.push((family_name.clone(), file_name.clone()));
                match load(&family_name, &file_name, main) {
                    Ok(program) => programs.push(program),
                    Err(error) => problems.push(error),
                }
            } else if entry.extension().is_some_and(|e| e == "rill") {
                let name = file_name.strip_suffix(".rill").unwrap().to_owned();
                if !valid_name(&name) {
                    problems.push(format!("{family_name}/{file_name}: an invalid name"));
                    continue;
                }
                if seen.contains(&(family_name.clone(), name.clone())) {
                    problems.push(format!("{family_name}/{name}: a duplicate name"));
                    continue;
                }
                seen.push((family_name.clone(), name.clone()));
                match load(&family_name, &name, entry) {
                    Ok(program) => programs.push(program),
                    Err(error) => problems.push(error),
                }
            } else if let Some((base, kind)) = split_saved(&file_name) {
                let empty = fs::metadata(&entry).map(|m| m.len() == 0).unwrap_or(false);
                saved.push((
                    family_name.clone(),
                    Saved {
                        display: format!("{family_name}/{file_name}"),
                        base,
                        kind,
                        empty,
                    },
                ));
            } else {
                problems.push(format!("{family_name}/{file_name}: a stray file"));
            }
        }
    }
    for (family, saved) in &saved {
        match programs
            .iter()
            .find(|program| &program.family == family && program.name == saved.base)
        {
            None => problems.push(format!("{}: a saved file with no program", saved.display)),
            Some(program) => {
                let kinds: &[SavedKind] = match program.directive {
                    Directive::CheckPass | Directive::CheckFail => &[],
                    Directive::RunPass | Directive::RunFail(_) => &[SavedKind::RunStdout],
                    Directive::TestPass | Directive::TestFail => &[SavedKind::TestStdout],
                };
                if !allowed(kinds, saved.kind) {
                    problems.push(format!(
                        "{}: a saved file of a kind the directive does not produce",
                        saved.display
                    ));
                }
                if saved.empty {
                    problems.push(format!("{}: an empty saved file", saved.display));
                }
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    if programs.is_empty() {
        return Err("no test files found".to_owned());
    }
    if let Some(filter) = filter {
        programs.retain(|program| program.id().contains(filter));
        if programs.is_empty() {
            return Err(format!("no test file matches {filter:?}"));
        }
    }
    Ok(programs)
}

fn load(family: &str, name: &str, entry: PathBuf) -> Result<Program, String> {
    let source = fs::read_to_string(&entry).map_err(|error| error.to_string())?;
    let directive = source
        .lines()
        .next()
        .and_then(parse_directive)
        .ok_or_else(|| format!("{family}/{name}: the first line is not a directive"))?;
    let mut sources = vec![entry.clone()];
    if entry.file_name().and_then(|n| n.to_str()) == Some("main.rill") {
        for module in fs::read_dir(entry.parent().unwrap()).map_err(|error| error.to_string())? {
            let module = module.map_err(|error| error.to_string())?;
            let path = module.path();
            if path.extension().is_some_and(|e| e == "rill") && path != entry {
                sources.push(path);
            }
        }
        sources.sort();
    }
    Ok(Program {
        family: family.to_owned(),
        name: name.to_owned(),
        directive,
        sources,
        entry,
    })
}

fn parse_directive(line: &str) -> Option<Directive> {
    match line {
        "//@ check-pass" => Some(Directive::CheckPass),
        "//@ check-fail" => Some(Directive::CheckFail),
        "//@ run-pass" => Some(Directive::RunPass),
        "//@ test-pass" => Some(Directive::TestPass),
        "//@ test-fail" => Some(Directive::TestFail),
        other => other
            .strip_prefix("//@ run-fail status=")
            .and_then(|status| status.parse::<i32>().ok())
            .filter(|status| *status != 0)
            .map(Directive::RunFail),
    }
}

fn run_program(cfg: &Runner, program: &Program) -> Outcome {
    let id = program.id();
    let fail = |detail: String| Outcome::unsound(id.clone(), detail);
    let directory = cfg
        .work
        .join("programs")
        .join(&program.family)
        .join(&program.name);
    let temporary = cfg
        .work
        .join("tmp")
        .join(&program.family)
        .join(&program.name);
    if let Err(error) = fs::create_dir_all(&directory).and_then(|()| fs::create_dir_all(&temporary))
    {
        return fail(format!("error: {error}"));
    }
    for source in &program.sources {
        let target = directory.join(source.file_name().unwrap());
        if let Err(error) = fs::copy(source, &target) {
            return fail(format!("error: {error}"));
        }
    }
    let entry = directory.join(program.entry.file_name().unwrap());
    let out_directory = cfg
        .work
        .join("out")
        .join(&program.family)
        .join(&program.name);
    fs::create_dir_all(&out_directory).ok();
    let before = snapshot(&directory);
    match program.directive {
        Directive::CheckPass => check(cfg, program, &entry, &temporary, 0, &before),
        Directive::CheckFail if cfg.llvm => {
            let outcome = check(cfg, program, &entry, &temporary, 1, &before);
            if !outcome.sound {
                return outcome;
            }
            let expected = match outcome.saves.first().map(|(_, content)| content) {
                Some(Save::Text(text)) => text.clone(),
                _ => String::new(),
            };
            let mut rest = refused_chain(
                cfg,
                program,
                &entry,
                &temporary,
                &out_directory,
                &expected,
                &before,
            );
            if !outcome.ok {
                rest.ok = false;
                rest.detail = if rest.detail.is_empty() {
                    outcome.detail
                } else {
                    format!("{}\n{}", outcome.detail, rest.detail)
                };
            }
            rest
        }
        Directive::CheckFail => check(cfg, program, &entry, &temporary, 1, &before),
        Directive::RunPass => chain(cfg, program, &entry, &temporary, "run", 0, &before),
        Directive::RunFail(want) => chain(cfg, program, &entry, &temporary, "run", want, &before),
        Directive::TestPass => chain(cfg, program, &entry, &temporary, "test", 0, &before),
        Directive::TestFail => chain(cfg, program, &entry, &temporary, "test", 1, &before),
    }
}

#[derive(PartialEq)]
enum Snap {
    File(Vec<u8>),
    Dir,
}

fn snapshot(directory: &Path) -> std::collections::BTreeMap<String, Snap> {
    let mut map = std::collections::BTreeMap::new();
    walk(directory, "", &mut map);
    map
}

fn walk(directory: &Path, prefix: &str, map: &mut std::collections::BTreeMap<String, Snap>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let path = entry.path();
        if path.is_dir() {
            map.insert(relative.clone(), Snap::Dir);
            walk(&path, &relative, map);
        } else if let Ok(bytes) = fs::read(&path) {
            map.insert(relative, Snap::File(bytes));
        }
    }
}

fn changed(before: &std::collections::BTreeMap<String, Snap>, directory: &Path) -> Vec<String> {
    let after = snapshot(directory);
    let mut names: Vec<String> = after
        .keys()
        .filter(|name| before.get(*name) != after.get(*name))
        .cloned()
        .collect();
    names.extend(
        before
            .keys()
            .filter(|name| !after.contains_key(*name))
            .cloned(),
    );
    names.sort();
    names.dedup();
    names
}

fn refused_chain(
    cfg: &Runner,
    program: &Program,
    entry: &Path,
    temporary: &Path,
    out_directory: &Path,
    expected: &str,
    before: &std::collections::BTreeMap<String, Snap>,
) -> Outcome {
    let id = program.id();
    let output_path = out_directory.join("out").to_string_lossy().into_owned();
    for command in ["build", "run"] {
        let mut args = vec![command, entry.to_str().unwrap()];
        if command == "build" {
            args.push("-o");
            args.push(&output_path);
        }
        let output = rill(cfg, entry, temporary, &args);
        if output.status.code() != Some(1) {
            return Outcome::unsound(
                id.to_owned(),
                format!(
                    "{command} exited {}\n{}",
                    code(&output),
                    normalise_lossy(&output.stderr, cfg, program)
                ),
            );
        }
        if !output.stdout.is_empty() {
            return Outcome::unsound(id.to_owned(), format!("{command} printed standard output"));
        }
        let report = match normalise(&output.stderr, cfg, program) {
            Ok(report) => report,
            Err(_) => {
                return Outcome::unsound(
                    id.to_owned(),
                    format!("the {command} report is not valid UTF-8"),
                );
            }
        };
        if report != expected {
            return Outcome::unsound(
                id.to_owned(),
                format!(
                    "the {command} report differs from the check report\n{}",
                    unified_diff(expected, &report)
                ),
            );
        }
        let names = changed(before, entry.parent().unwrap());
        if !names.is_empty() || fs::read_dir(out_directory).map(|d| d.count()).unwrap_or(0) != 0 {
            return Outcome::unsound(
                id.to_owned(),
                if names.is_empty() {
                    format!("{command} left a file behind")
                } else {
                    format!("{command} left a file behind: {}", names.join(", "))
                },
            );
        }
    }
    Outcome {
        id: id.to_owned(),
        ok: true,
        sound: true,
        detail: String::new(),
        saves: vec![(
            format!("{}/{}.stderr", program.family, program.name),
            Save::Text(expected.to_owned()),
        )],
    }
}

fn chain(
    cfg: &Runner,
    program: &Program,
    entry: &Path,
    temporary: &Path,
    command: &str,
    want: i32,
    before: &std::collections::BTreeMap<String, Snap>,
) -> Outcome {
    let id = program.id();
    let out_directory = cfg
        .work
        .join("out")
        .join(&program.family)
        .join(&program.name);
    let outcome = check(cfg, program, entry, temporary, 0, before);
    if !outcome.sound {
        return outcome;
    }
    let check_detail = outcome.detail.clone();
    let output_file = out_directory.join("out");
    let built = rill(
        cfg,
        entry,
        temporary,
        &[
            "build",
            entry.to_str().unwrap(),
            "-o",
            &output_file.to_string_lossy(),
        ],
    );
    if built.status.code() != Some(0) {
        return Outcome::unsound(
            id.to_owned(),
            format!(
                "build exited {}\n{}",
                code(&built),
                normalise_lossy(&built.stderr, cfg, program)
            ),
        );
    }
    if !built.stdout.is_empty() || !built.stderr.is_empty() {
        return Outcome::unsound(
            id.to_owned(),
            format!(
                "build printed something\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&built.stdout),
                String::from_utf8_lossy(&built.stderr)
            ),
        );
    }
    let names = changed(before, entry.parent().unwrap());
    if !names.is_empty() {
        return Outcome::unsound(
            id.to_owned(),
            format!("build left a file behind: {}", names.join(", ")),
        );
    }
    let written: Vec<String> = fs::read_dir(out_directory)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    if written != vec!["out".to_owned()] {
        return Outcome::unsound(
            id.to_owned(),
            format!(
                "build wrote {}",
                if written.is_empty() {
                    "nothing"
                } else {
                    "more than its output file"
                }
            ),
        );
    }
    let output = rill(cfg, entry, temporary, &[command, entry.to_str().unwrap()]);
    if output.status.code() != Some(want) {
        return Outcome::unsound(
            id.to_owned(),
            format!(
                "{command} exited {}\n{}",
                code(&output),
                normalise_lossy(&output.stderr, cfg, program)
            ),
        );
    }
    let names = changed(before, entry.parent().unwrap());
    if !names.is_empty() {
        return Outcome::unsound(
            id.to_owned(),
            format!("{command} left a file behind: {}", names.join(", ")),
        );
    }
    let suffix = if command == "run" { "run" } else { "test" };
    let saved_stdout = cfg
        .tree
        .join(&program.family)
        .join(format!("{}.{}.stdout", program.name, suffix));
    let saved_stderr = cfg
        .tree
        .join(&program.family)
        .join(format!("{}.{}.stderr", program.name, suffix));
    let saved_stdout_bytes = match read_saved(&saved_stdout) {
        Ok(bytes) => bytes,
        Err(problem) => {
            return Outcome::unsound(id.to_owned(), problem);
        }
    };
    let saved_report_text = match read_saved_text(&saved_stderr) {
        Ok(text) => text,
        Err(problem) => {
            return Outcome::unsound(id.to_owned(), problem);
        }
    };
    let report = match normalise(&output.stderr, cfg, program) {
        Ok(report) => report,
        Err(_) => {
            return Outcome::unsound(
                id.to_owned(),
                format!("the {command} report is not valid UTF-8"),
            );
        }
    };
    let stdout_saved = saved_stdout_bytes.is_some();
    let expect_stdout = saved_stdout_bytes.unwrap_or_default();
    let mut saves = outcome.saves;
    if !stdout_saved {
        saves.push((
            format!("{}/{}.{}.stdout", program.family, program.name, suffix),
            Save::Bytes(output.stdout.clone()),
        ));
    }
    let mut problems: Vec<String> = Vec::new();
    if !check_detail.is_empty() {
        problems.push(check_detail);
    }
    if output.stdout != expect_stdout && (stdout_saved || !cfg.bless) {
        let rel = format!("{}/{}.{}.stdout", program.family, program.name, suffix);
        let mut detail = format!(
            "the {command} standard output differs\n{}",
            unified_diff(
                &String::from_utf8_lossy(&expect_stdout),
                &String::from_utf8_lossy(&output.stdout)
            )
        );
        if cfg.bless {
            let _ = write!(detail, "\ndelete {rel} and bless again to record it anew");
        }
        problems.push(detail);
    }
    let report_saved = saved_report_text.is_some();
    let expect_report = saved_report_text.unwrap_or_default();
    if !report_saved {
        saves.push((
            format!("{}/{}.{}.stderr", program.family, program.name, suffix),
            Save::Text(report.clone()),
        ));
    }
    if report != expect_report && (report_saved || !cfg.bless) {
        let rel = format!("{}/{}.{}.stderr", program.family, program.name, suffix);
        let mut detail = format!(
            "the {command} report differs\n{}",
            unified_diff(&expect_report, &report)
        );
        if cfg.bless {
            let _ = write!(detail, "\ndelete {rel} and bless again to record it anew");
        }
        problems.push(detail);
    }
    if !problems.is_empty() {
        return Outcome::differs(id.to_owned(), problems.join("\n"), saves);
    }
    Outcome {
        id: id.to_owned(),
        ok: true,
        sound: true,
        detail: String::new(),
        saves,
    }
}

fn check(
    cfg: &Runner,
    program: &Program,
    entry: &Path,
    temporary: &Path,
    want: i32,
    before: &std::collections::BTreeMap<String, Snap>,
) -> Outcome {
    let id = program.id();
    let save_rel = format!("{}/{}.stderr", program.family, program.name);
    let output = rill(cfg, entry, temporary, &["check", entry.to_str().unwrap()]);
    if output.status.code() != Some(want) {
        return Outcome::unsound(
            id.to_owned(),
            format!(
                "check exited {}\n{}",
                code(&output),
                normalise_lossy(&output.stderr, cfg, program)
            ),
        );
    }
    if !output.stdout.is_empty() {
        return Outcome::unsound(id.to_owned(), "check printed standard output".to_owned());
    }
    let names = changed(before, entry.parent().unwrap());
    if !names.is_empty() {
        return Outcome::unsound(
            id.to_owned(),
            format!("check left a file behind: {}", names.join(", ")),
        );
    }
    let report = match normalise(&output.stderr, cfg, program) {
        Ok(report) => report,
        Err(_) => {
            return Outcome::unsound(
                id.to_owned(),
                String::from("the check report is not valid UTF-8"),
            );
        }
    };
    let saved = match saved_report(cfg, program) {
        Ok(saved) => saved,
        Err(problem) => {
            return Outcome::unsound(id.to_owned(), problem);
        }
    };
    let mut problems = Vec::new();
    if report != saved && !cfg.bless {
        problems.push(format!(
            "the check report differs from the saved file\n{}",
            unified_diff(&saved, &report)
        ));
    }
    match comments(&report, program) {
        Ok(()) => {}
        Err(problem) => problems.push(problem),
    }
    Outcome {
        id: id.to_owned(),
        ok: problems.is_empty(),
        sound: true,
        detail: problems.join("\n"),
        saves: vec![(save_rel, Save::Text(report))],
    }
}

struct Finding {
    file: String,
    line: usize,
    severity: String,
    code: String,
    message: String,
    used: bool,
}

struct Annotation {
    file: String,
    target: usize,
    severity: String,
    code: String,
    message: String,
}

fn comments(report: &str, program: &Program) -> Result<(), String> {
    let mut problems: Vec<String> = Vec::new();
    let mut findings = parse_findings(report, &mut problems);
    let mut annotations = match parse_annotations(program) {
        Ok(annotations) => annotations,
        Err(error) => {
            problems.push(error);
            Vec::new()
        }
    };
    if matches!(program.directive, Directive::CheckFail)
        && annotations.is_empty()
        && findings.is_empty()
    {
        problems.push(String::from(
            "the check-fail file has no comment and its report has no finding",
        ));
    }
    annotations.sort_by_key(|a| std::cmp::Reverse(a.message.len()));
    for annotation in &annotations {
        let found = findings.iter_mut().find(|finding| {
            !finding.used
                && finding.file == annotation.file
                && finding.line == annotation.target
                && finding.severity == annotation.severity
                && finding.code == annotation.code
                && finding.message.contains(&annotation.message)
        });
        match found {
            Some(finding) => finding.used = true,
            None => problems.push(format!(
                "comment at {}:{} matches no finding: {} {} {}",
                annotation.file,
                annotation.target,
                annotation.severity,
                annotation.code,
                annotation.message
            )),
        }
    }
    for finding in findings.iter().filter(|finding| !finding.used) {
        problems.push(format!(
            "the finding at {}:{} has no comment: {} {} {}",
            finding.file, finding.line, finding.severity, finding.code, finding.message
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

fn parse_findings(report: &str, problems: &mut Vec<String>) -> Vec<Finding> {
    let mut findings: Vec<Finding> = Vec::new();
    let lines: Vec<&str> = report.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let (severity, rest) = if let Some(rest) = line.strip_prefix("error[") {
            ("ERROR", rest)
        } else if let Some(rest) = line.strip_prefix("warning[") {
            ("WARN", rest)
        } else if line.starts_with("rill: ") && line.contains("more reports omitted; the limit is ")
        {
            index += 1;
            continue;
        } else if line.starts_with(' ') || is_source_line(line) {
            index += 1;
            continue;
        } else {
            problems.push(format!(
                "the check report has a line the runner does not know: {line:?}"
            ));
            index += 1;
            continue;
        };
        let Some(bracket) = rest.find(']') else {
            problems.push(format!(
                "the check report has a finding the runner cannot read: {line:?}"
            ));
            index += 1;
            continue;
        };
        let code = rest[..bracket].to_owned();
        let message = rest[bracket + 1..]
            .strip_prefix(':')
            .unwrap_or_default()
            .trim_start()
            .to_owned();
        let Some((path, at)) = lines
            .get(index + 1)
            .and_then(|l| l.strip_prefix(" --> "))
            .and_then(split_location)
        else {
            problems.push(format!(
                "the {severity} {code} finding has a location line the runner cannot read"
            ));
            index += 1;
            continue;
        };
        findings.push(Finding {
            file: path.strip_prefix("$DIR/").unwrap_or(&path).to_owned(),
            line: at,
            severity: severity.to_owned(),
            code,
            message,
            used: false,
        });
        index += 1;
    }
    findings
}

fn is_source_line(line: &str) -> bool {
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    digits > 0 && line[digits..].starts_with(" | ")
}

fn split_location(location: &str) -> Option<(String, usize)> {
    let column = location.rfind(':')?;
    let line = location[..column].rfind(':')?;
    let number: usize = location[line + 1..column].parse().ok()?;
    let _: usize = location[column + 1..].parse().ok()?;
    Some((location[..line].to_owned(), number))
}

fn parse_annotations(program: &Program) -> Result<Vec<Annotation>, String> {
    let mut out = Vec::new();
    for source in &program.sources {
        let text = fs::read_to_string(source).map_err(|error| error.to_string())?;
        let file = source.file_name().unwrap().to_string_lossy().into_owned();
        for (index, line) in text.lines().enumerate() {
            let Some(position) = line.find("//~") else {
                continue;
            };
            let rest = &line[position + 3..];
            let carets = rest.chars().take_while(|&c| c == '^').count();
            let rest = rest[carets..].trim_start();
            let mut parts = rest.splitn(3, char::is_whitespace);
            let (Some(severity), Some(code), Some(message)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return Err(format!("{file}:{}: a malformed comment", index + 1));
            };
            let message = message.trim();
            if !matches!(severity, "ERROR" | "WARN")
                || !code.starts_with('R')
                || code
                    .get(1..)
                    .map(|d| d.parse::<u32>().is_err())
                    .unwrap_or(true)
                || message.is_empty()
            {
                return Err(format!("{file}:{}: a malformed comment", index + 1));
            }
            out.push(Annotation {
                file: file.clone(),
                target: (index + 1).saturating_sub(carets),
                severity: severity.to_owned(),
                code: code.to_owned(),
                message: message.to_owned(),
            });
        }
    }
    Ok(out)
}

fn unified_diff(saved: &str, actual: &str) -> String {
    let saved_lines: Vec<&str> = saved.lines().collect();
    let actual_lines: Vec<&str> = actual.lines().collect();
    let shared = saved_lines.len().min(actual_lines.len());
    let mut prefix = 0;
    while prefix < shared && saved_lines[prefix] == actual_lines[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < shared - prefix
        && saved_lines[saved_lines.len() - 1 - suffix]
            == actual_lines[actual_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let saved_mid = &saved_lines[prefix..saved_lines.len() - suffix];
    let actual_mid = &actual_lines[prefix..actual_lines.len() - suffix];
    let before = prefix.min(3);
    let after = suffix.min(3);
    let mut out = String::from("--- saved\n+++ actual\n");
    let _ = writeln!(
        out,
        "@@ -{},{} +{},{} @@",
        prefix - before + 1,
        before + saved_mid.len() + after,
        prefix - before + 1,
        before + actual_mid.len() + after
    );
    for line in &actual_lines[prefix - before..prefix] {
        let _ = writeln!(out, " {line}");
    }
    for line in saved_mid {
        let _ = writeln!(out, "-{line}");
    }
    for line in actual_mid {
        let _ = writeln!(out, "+{line}");
    }
    let end = actual_lines.len() - suffix;
    for line in &actual_lines[end..(end + after).min(actual_lines.len())] {
        let _ = writeln!(out, " {line}");
    }
    out
}

fn rill(cfg: &Runner, entry: &Path, temporary: &Path, args: &[&str]) -> std::process::Output {
    run_staged(
        Command::new(cfg.rill)
            .args(args)
            .current_dir(entry.parent().unwrap())
            .env("TMPDIR", temporary),
    )
    .expect("run the rill executable")
}

fn code(output: &std::process::Output) -> String {
    output
        .status
        .code()
        .map(|code| code.to_string())
        .unwrap_or_else(|| "a signal".to_owned())
}

fn normalise(bytes: &[u8], cfg: &Runner, program: &Program) -> Result<String, String> {
    let prefix = work_prefix(cfg, program);
    std::str::from_utf8(bytes)
        .map(|text| text.replace(&prefix, "$DIR/"))
        .map_err(|_| String::from("the report is not valid UTF-8"))
}

fn normalise_lossy(bytes: &[u8], cfg: &Runner, program: &Program) -> String {
    let prefix = work_prefix(cfg, program);
    String::from_utf8_lossy(bytes).replace(&prefix, "$DIR/")
}

fn work_prefix(cfg: &Runner, program: &Program) -> String {
    let directory = cfg
        .work
        .join("programs")
        .join(&program.family)
        .join(&program.name);
    format!("{}/", fs::canonicalize(&directory).unwrap().display())
}

fn saved_report(cfg: &Runner, program: &Program) -> Result<String, String> {
    let path = cfg
        .tree
        .join(&program.family)
        .join(format!("{}.stderr", program.name));
    Ok(read_saved_text(&path)?.unwrap_or_default())
}

fn read_saved(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
        Ok(_) => fs::read(path)
            .map(Some)
            .map_err(|error| format!("cannot read {}: {error}", path.display())),
    }
}

fn read_saved_text(path: &Path) -> Result<Option<String>, String> {
    match read_saved(path)? {
        None => Ok(None),
        Some(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| format!("{} is not valid UTF-8", path.display())),
    }
}
