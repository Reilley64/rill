use rill_test_support::run_staged;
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
    pub out: &'a mut dyn Write,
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

pub fn run(cfg: Config<'_>) -> ExitCode {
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
    let next = AtomicUsize::new(0);
    let programs = std::sync::Arc::new(programs);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..programs.len().min(8) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(program) = programs.get(index) else { break };
                let line = run_program(&runner, program);
                results.lock().unwrap().push((program.id(), line));
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.0.cmp(&b.0));
    let mut passed = 0;
    let mut failed = 0;
    for (_, line) in &results {
        let _ = writeln!(cfg.out, "{line}");
        if line.ends_with("... ok") {
            passed += 1;
        } else {
            failed += 1;
        }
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

fn discover(tree: &Path, filter: Option<&str>) -> Result<Vec<Program>, String> {
    let mut programs = Vec::new();
    let mut families = fs::read_dir(tree)
        .map_err(|error| format!("cannot read {}: {error}", tree.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, std::io::Error>>()
        .map_err(|error| error.to_string())?;
    families.sort();
    for family in families {
        if !family.is_dir() {
            continue;
        }
        let family_name = family.file_name().unwrap().to_string_lossy().into_owned();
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
            if entry.is_file() && entry.extension().is_some_and(|e| e == "rill") {
                let name = file_name.trim_end_matches(".rill").to_owned();
                programs.push(load(tree, &family_name, &name, entry)?);
            } else if entry.is_dir() {
                let main = entry.join("main.rill");
                if main.is_file() {
                    programs.push(load(tree, &family_name, &file_name, main)?);
                }
            }
        }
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

fn load(tree: &Path, family: &str, name: &str, entry: PathBuf) -> Result<Program, String> {
    let source = fs::read_to_string(&entry).map_err(|error| error.to_string())?;
    let directive = source
        .lines()
        .next()
        .and_then(parse_directive)
        .ok_or_else(|| format!("{family}/{name}: no directive on the first line"))?;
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
    let _ = tree;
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
            .map(Directive::RunFail),
    }
}

fn run_program(cfg: &Runner, program: &Program) -> String {
    let id = program.id();
    let directory = cfg.work.join("programs").join(format!("{}_{}", program.family, program.name));
    let temporary = cfg.work.join("tmp").join(format!("{}_{}", program.family, program.name));
    if let Err(error) = fs::create_dir_all(&directory).and_then(|()| fs::create_dir_all(&temporary))
    {
        return format!("test {id} ... FAILED\nerror: {error}");
    }
    for source in &program.sources {
        let target = directory.join(source.file_name().unwrap());
        if let Err(error) = fs::copy(source, &target) {
            return format!("test {id} ... FAILED\nerror: {error}");
        }
    }
    let entry = directory.join(program.entry.file_name().unwrap());
    match program.directive {
        Directive::CheckPass => check(cfg, program, &id, &entry, &temporary),
        _ => format!("test {id} ... FAILED\nerror: directive not run yet"),
    }
}

fn check(cfg: &Runner, program: &Program, id: &str, entry: &Path, temporary: &Path) -> String {
    let output = rill_command(cfg, program, id, entry, temporary, &["check"]);
    let report = normalise(&output, cfg, program);
    let saved = saved_report(cfg, program);
    if output.status.code() != Some(0) {
        return format!("test {id} ... FAILED\ncheck exited {}", code(&output));
    }
    if !output.stdout.is_empty() {
        return format!("test {id} ... FAILED\ncheck printed standard output");
    }
    if report != saved {
        return format!("test {id} ... FAILED\nreport differs");
    }
    format!("test {id} ... ok")
}

fn rill_command(
    cfg: &Runner,
    program: &Program,
    id: &str,
    entry: &Path,
    temporary: &Path,
    args: &[&str],
) -> std::process::Output {
    let _ = (program, id);
    run_staged(
        Command::new(cfg.rill)
            .args(args)
            .arg(entry)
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

fn normalise(output: &std::process::Output, cfg: &Runner, program: &Program) -> String {
    let directory = cfg
        .work
        .join("programs")
        .join(format!("{}_{}", program.family, program.name));
    let prefix = format!("{}/", fs::canonicalize(&directory).unwrap().display());
    String::from_utf8_lossy(&output.stderr).replace(&prefix, "$DIR/")
}

fn saved_report(cfg: &Runner, program: &Program) -> String {
    let path = cfg
        .tree
        .join(&program.family)
        .join(format!("{}.stderr", program.name));
    match fs::read_to_string(&path) {
        Ok(report) => report,
        Err(_) => String::new(),
    }
}