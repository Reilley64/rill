use super::{FailureKind, Fault, FaultKind, Finding, Limits, Result, failure};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Name(OsString),
    Parent,
    Boundary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Directory,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Probe {
    pub path: PathBuf,
    pub kind: Kind,
}

#[derive(Debug)]
pub(super) struct Host {
    pub limits: Limits,
    pub work: usize,
    probes: usize,
    entries: usize,
    bytes: usize,
    retained: usize,
    observations: BTreeMap<(PathBuf, Option<PathBuf>), Option<Probe>>,
}

impl Host {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            work: 0,
            probes: 0,
            entries: 0,
            bytes: 0,
            retained: 0,
            observations: BTreeMap::new(),
        }
    }

    pub fn charge(&mut self, amount: usize) -> Result<()> {
        add(&mut self.work, amount, self.limits.max_work)
    }

    pub fn probe(&mut self, path: &Path, root: Option<&Path>) -> Result<Option<Probe>> {
        self.charge(path.as_os_str().len())?;
        let path = absolute(path)?;
        let key = (path.clone(), root.map(Path::to_path_buf));
        if let Some(probe) = self.observations.get(&key) {
            return Ok(probe.clone());
        }
        let probe = self.inspect(&path, root)?;
        self.charge(1)?;
        self.observations.insert(key, probe.clone());
        Ok(probe)
    }

    fn inspect(&mut self, path: &Path, root: Option<&Path>) -> Result<Option<Probe>> {
        add(&mut self.probes, 1, self.limits.max_probes)?;
        self.charge(path.as_os_str().len())?;
        let mut pending: VecDeque<_> = components(path)?
            .into_iter()
            .map(|part| (part, false))
            .collect();
        let mut at = PathBuf::from("/");
        let mut links = 0;
        let mut link_states = BTreeSet::new();
        while let Some((part, link_target)) = pending.pop_front() {
            self.charge(1)?;
            let name = match part {
                Part::Boundary => {
                    if root.is_some_and(|root| !at.starts_with(root)) {
                        return Err(escape(&at));
                    }
                    continue;
                }
                Part::Parent => {
                    if !fs::metadata(&at).map_err(|e| io_error(&at, e))?.is_dir() {
                        return if link_target {
                            Err(host_error(&at, "non-directory symbolic-link target"))
                        } else {
                            Ok(None)
                        };
                    }
                    at.pop();
                    if at.as_os_str().is_empty() {
                        at.push("/");
                    }
                    continue;
                }
                Part::Name(name) => name,
            };
            let mut exact = false;
            let directory = match fs::read_dir(&at) {
                Ok(directory) => directory,
                Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => {
                    return if link_target {
                        Err(host_error(&at, "non-directory symbolic-link target"))
                    } else {
                        Ok(None)
                    };
                }
                Err(error) => return Err(io_error(&at, error)),
            };
            for entry in directory {
                add(&mut self.entries, 1, self.limits.max_directory_entries)?;
                self.charge(1)?;
                if entry.map_err(|e| io_error(&at, e))?.file_name() == name {
                    exact = true;
                }
            }
            at.push(&name);
            if !exact {
                return match fs::symlink_metadata(&at) {
                    Ok(_) => Err(host_error(
                        &at,
                        "host cannot establish exact case/Unicode spelling",
                    )),
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ) =>
                    {
                        if link_target {
                            Err(host_error(&at, "broken symbolic link"))
                        } else {
                            Ok(None)
                        }
                    }
                    Err(error) => Err(io_error(&at, error)),
                };
            }
            let metadata = fs::symlink_metadata(&at).map_err(|e| io_error(&at, e))?;
            if metadata.file_type().is_symlink() {
                self.charge(pending.len().checked_add(1).ok_or_else(resource)?)?;
                let state: Vec<_> = pending
                    .iter()
                    .filter(|(part, _)| *part != Part::Boundary)
                    .map(|(part, _)| part.clone())
                    .collect();
                if !link_states.insert((at.clone(), state)) {
                    return Err(host_error(&at, "filesystem symbolic-link loop"));
                }
                links += 1;
                if links > 64 {
                    return Err(resource());
                }
                let target = fs::read_link(&at).map_err(|e| io_error(&at, e))?;
                let target = if target.is_absolute() {
                    target
                } else {
                    at.parent().unwrap().join(target)
                };
                self.charge(target.as_os_str().len())?;
                let mut next: VecDeque<_> = components(&target)?
                    .into_iter()
                    .map(|part| (part, true))
                    .collect();
                next.push_back((Part::Boundary, false));
                next.append(&mut pending);
                pending = next;
                at = PathBuf::from("/");
                continue;
            }
        }
        if root.is_some_and(|root| !at.starts_with(root)) {
            return Err(escape(&at));
        }
        let metadata = fs::metadata(&at).map_err(|e| io_error(&at, e))?;
        let kind = if metadata.is_file() {
            Kind::File
        } else if metadata.is_dir() {
            Kind::Directory
        } else {
            Kind::Other
        };
        Ok(Some(Probe { path: at, kind }))
    }

    pub fn read(&mut self, path: &Path, retain: bool) -> Result<Vec<u8>> {
        let metadata = fs::metadata(path).map_err(|e| io_error(path, e))?;
        if !metadata.is_file() {
            return Err(host_error(path, "source is not a regular file"));
        }
        let length = usize::try_from(metadata.len()).map_err(|_| resource())?;
        if length > self.limits.max_source_bytes {
            return Err(resource());
        }
        if retain
            && self
                .retained
                .checked_add(length)
                .is_none_or(|n| n > self.limits.max_total_bytes)
        {
            return Err(resource());
        }
        let cap = self
            .limits
            .max_source_bytes
            .checked_add(1)
            .ok_or_else(resource)?;
        let remaining = self
            .limits
            .max_total_bytes
            .checked_mul(2)
            .and_then(|n| n.checked_sub(self.bytes))
            .ok_or_else(resource)?;
        let limit = cap
            .min(remaining.saturating_add(1))
            .min((self.limits.max_work - self.work).saturating_add(1));
        let file = fs::File::open(path).map_err(|e| io_error(path, e))?;
        if !file.metadata().map_err(|e| io_error(path, e))?.is_file() {
            return Err(host_error(path, "opened source is not a regular file"));
        }
        let mut bytes = Vec::new();
        file.take(u64::try_from(limit).map_err(|_| resource())?)
            .read_to_end(&mut bytes)
            .map_err(|e| io_error(path, e))?;
        if bytes.len() > self.limits.max_source_bytes {
            return Err(resource());
        }
        add(
            &mut self.bytes,
            bytes.len(),
            self.limits
                .max_total_bytes
                .checked_mul(2)
                .ok_or_else(resource)?,
        )?;
        if retain {
            add(&mut self.retained, bytes.len(), self.limits.max_total_bytes)?;
        }
        self.charge(bytes.len())?;
        Ok(bytes)
    }

    pub fn replay<'a>(
        &self,
        limits: Limits,
        sources: impl Iterator<Item = (&'a Path, &'a [u8])>,
        continuing: bool,
    ) -> Result<()> {
        let mut replay = Self::new(limits);
        if continuing {
            replay.work = self.work;
            replay.probes = self.probes;
            replay.entries = self.entries;
            replay.bytes = self.bytes;
            replay.retained = self.retained;
        }
        replay.charge(self.observations.len())?;
        for ((path, root), expected) in &self.observations {
            let actual = replay.inspect(path, root.as_deref()).map_err(|mut error| {
                if error.kind == FaultKind::Failed(FailureKind::SourceRejected) {
                    error.kind = FaultKind::Failed(FailureKind::SourceChanged);
                    error.message = "a previously confined path now escapes its origin".into();
                    error.findings.clear();
                }
                error
            })?;
            if &actual != expected {
                return Err(failure(
                    FailureKind::SourceChanged,
                    "path observation changed",
                ));
            }
        }
        for (path, expected) in sources {
            if replay.read(path, false)? != expected {
                return Err(failure(FailureKind::SourceChanged, "source bytes changed"));
            }
        }
        Ok(())
    }
}

pub(super) fn resource() -> Fault {
    Fault {
        kind: FaultKind::Limit,
        path: None,
        span: None,
        message: "loader work or storage budget exhausted".into(),
        findings: Vec::new(),
        partial: Box::default(),
    }
}

pub(super) fn add(counter: &mut usize, amount: usize, maximum: usize) -> Result<()> {
    *counter = counter
        .checked_add(amount)
        .filter(|&n| n <= maximum)
        .ok_or_else(resource)?;
    Ok(())
}

pub(super) fn host_error(path: &Path, message: &str) -> Fault {
    let mut error = failure(FailureKind::InputFailure, message);
    error.path = Some(path.to_path_buf());
    error
}

fn io_error(path: &Path, error: std::io::Error) -> Fault {
    host_error(path, &error.to_string())
}

pub(super) fn escape(path: &Path) -> Fault {
    let mut error = failure(FailureKind::SourceRejected, "path escapes selected origin");
    error.path = Some(path.to_path_buf());
    error.findings.push(Finding {
        code: "R0404",
        span: None,
        message: error.message.clone(),
        candidates: Vec::new(),
        witnesses: Vec::new(),
    });
    error
}

fn absolute(path: &Path) -> Result<PathBuf> {
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| host_error(path, &e.to_string()))?
            .join(path)
    })
}

fn components(path: &Path) -> Result<VecDeque<Part>> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(name) => Some(Ok(Part::Name(name.to_os_string()))),
            Component::ParentDir => Some(Ok(Part::Parent)),
            Component::RootDir | Component::CurDir => None,
            Component::Prefix(_) => Some(Err(host_error(path, "unsupported host path prefix"))),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::Run;
    use crate::loader::{Graph, Prelude, Request, Selector, load};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn request(limits: Limits) -> Request {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        Request {
            entry: root.join("tests/cost/conversions/parse.rill"),
            standard_root: root.join("stdlib"),
            prelude: Prelude {
                copy: Selector {
                    module: "core.rill".into(),
                    name: "copy".into(),
                },
                dispose: Selector {
                    module: "core.rill".into(),
                    name: "dispose".into(),
                },
            },
            target: "loader-boundaries".into(),
            options: BTreeMap::new(),
            test_mode: false,
            limits,
        }
    }

    fn content(graph: &Graph) -> String {
        format!(
            "{:?}|{:?}|{:?}|{:?}|{:?}|{}",
            graph.modules(),
            graph.bindings(),
            graph.imports(),
            graph.implementations(),
            graph.prelude(),
            graph.declaration_count()
        )
    }

    fn spend(graph: &Graph) -> Limits {
        let mut host = Host::new(Limits::default());
        host.work = graph.host.work;
        host.probes = graph.host.probes;
        host.entries = graph.host.entries;
        host.bytes = graph.host.bytes;
        host.retained = graph.host.retained;
        host.charge(graph.host.observations.len()).unwrap();
        for (path, root) in graph.host.observations.keys() {
            host.inspect(path, root.as_deref()).unwrap();
        }
        for module in graph.modules() {
            host.read(module.path.as_path(), false).unwrap();
        }
        Limits {
            max_modules: graph.modules().len(),
            max_source_bytes: graph
                .modules()
                .iter()
                .map(|module| module.snapshot.bytes().len())
                .max()
                .unwrap(),
            max_total_bytes: host.retained.max(host.bytes.div_ceil(2)),
            max_work: host.work,
            max_probes: host.probes,
            max_directory_entries: host.entries,
            parser: Limits::default().parser,
        }
    }

    #[test]
    fn every_spent_axis_of_a_plain_load_finishes_at_its_measured_spend_and_gives_the_limited_variant_one_short()
     {
        let measured = load(request(Limits::default())).expect("the plain program loads");
        let caps = spend(&measured);
        for (axis, spent) in [
            ("modules", caps.max_modules),
            ("source bytes", caps.max_source_bytes),
            ("total bytes", caps.max_total_bytes),
            ("work", caps.max_work),
            ("probes", caps.max_probes),
            ("directory entries", caps.max_directory_entries),
        ] {
            assert!(spent >= 1, "the plain program spends no {axis}: {caps:?}");
        }
        let exact = load(request(caps)).expect("the exact caps finish");
        assert!(
            content(&exact) == content(&measured),
            "the exact caps change what the load reports"
        );
        for (axis, limits) in [
            (
                "modules",
                Limits {
                    max_modules: caps.max_modules - 1,
                    ..caps
                },
            ),
            (
                "source bytes",
                Limits {
                    max_source_bytes: caps.max_source_bytes - 1,
                    ..caps
                },
            ),
            (
                "total bytes",
                Limits {
                    max_total_bytes: caps.max_total_bytes - 1,
                    ..caps
                },
            ),
            (
                "work",
                Limits {
                    max_work: caps.max_work - 1,
                    ..caps
                },
            ),
            (
                "probes",
                Limits {
                    max_probes: caps.max_probes - 1,
                    ..caps
                },
            ),
            (
                "directory entries",
                Limits {
                    max_directory_entries: caps.max_directory_entries - 1,
                    ..caps
                },
            ),
        ] {
            let outcome = load(request(limits));
            assert!(
                matches!(outcome, Err(Run::ResourceLimit(_))),
                "the {axis} cap one short does not give the limited variant: finished={}",
                outcome.is_ok()
            );
        }
    }

    #[test]
    fn validate_inputs_finishes_at_its_measured_spend_and_gives_the_limited_variant_one_short() {
        let graph = load(request(Limits::default())).expect("the plain program loads");
        crate::loader::validate_inputs(&graph, Limits::default())
            .expect("the default limits validate");
        let mut host = Host::new(Limits::default());
        host.charge(graph.host.observations.len()).unwrap();
        for (path, root) in graph.host.observations.keys() {
            host.inspect(path, root.as_deref()).unwrap();
        }
        for module in graph.modules() {
            host.read(module.path.as_path(), false).unwrap();
        }
        let caps = Limits {
            max_modules: graph.modules().len(),
            max_source_bytes: graph
                .modules()
                .iter()
                .map(|module| module.snapshot.bytes().len())
                .max()
                .unwrap(),
            max_total_bytes: host.bytes.div_ceil(2),
            max_work: host.work,
            max_probes: host.probes,
            max_directory_entries: host.entries,
            parser: Limits::default().parser,
        };
        for (axis, spent) in [
            ("source bytes", caps.max_source_bytes),
            ("total bytes", caps.max_total_bytes),
            ("work", caps.max_work),
            ("probes", caps.max_probes),
            ("directory entries", caps.max_directory_entries),
        ] {
            assert!(spent >= 1, "the validation spends no {axis}: {caps:?}");
        }
        crate::loader::validate_inputs(&graph, caps).expect("the exact caps validate");
        for (axis, limits) in [
            (
                "source bytes",
                Limits {
                    max_source_bytes: caps.max_source_bytes - 1,
                    ..caps
                },
            ),
            (
                "total bytes",
                Limits {
                    max_total_bytes: caps.max_total_bytes - 1,
                    ..caps
                },
            ),
            (
                "work",
                Limits {
                    max_work: caps.max_work - 1,
                    ..caps
                },
            ),
            (
                "probes",
                Limits {
                    max_probes: caps.max_probes - 1,
                    ..caps
                },
            ),
            (
                "directory entries",
                Limits {
                    max_directory_entries: caps.max_directory_entries - 1,
                    ..caps
                },
            ),
        ] {
            let outcome = crate::loader::validate_inputs(&graph, limits);
            assert!(
                matches!(outcome, Err(Run::ResourceLimit(_))),
                "the {axis} cap one short does not give the limited variant: finished={}",
                outcome.is_ok()
            );
        }
    }
}
