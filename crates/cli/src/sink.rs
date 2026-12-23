use crate::check::{DriverError, escape};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const NULL_DEVICE: &str = "/dev/null";

pub struct Sink {
    file: File,
    path: PathBuf,
}

impl Sink {
    pub fn open(path: &str, entry: &str, prefix: Option<&Path>) -> Result<Self, DriverError> {
        let shown = escape(path);
        let destination = Path::new(path);
        if destination.is_dir() {
            return Err(DriverError::invocation(format!(
                "the report file '{shown}' is a directory"
            )));
        }
        let resolved = resolve(destination).map_err(|error| {
            DriverError::io(format!("cannot use the report file '{shown}': {error}"))
        })?;
        if prefix.is_some_and(|prefix| resolved.starts_with(prefix)) {
            return Err(DriverError::invocation(format!(
                "the report file '{shown}' is inside the installation of the toolchain"
            )));
        }
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(destination)
            .map_err(|error| {
                DriverError::io(format!("cannot open the report file '{shown}': {error}"))
            })?;
        let sink = Self {
            file,
            path: resolved,
        };
        if let Ok(entry) = fs::metadata(entry)
            && sink.is(&entry)
        {
            return Err(DriverError::invocation(format!(
                "the report file '{shown}' is the entry file"
            )));
        }
        if !sink.is_null_device() && (sink.is_stream(io::stdout()) || sink.is_stream(io::stderr()))
        {
            return Err(DriverError::invocation(format!(
                "the report file '{shown}' is standard output or standard error; test JSONL needs an explicit non-stdout sink"
            )));
        }
        Ok(sink)
    }

    pub fn guard(&self, sources: &[String]) -> Result<(), DriverError> {
        let shown = escape(&self.path.display().to_string());
        for source in sources {
            if fs::metadata(source).is_ok_and(|source| self.is(&source)) {
                return Err(DriverError::invocation(format!(
                    "the report file '{shown}' is a loaded source file"
                )));
            }
        }
        Ok(())
    }

    pub fn write(self, text: &str) -> Result<(), DriverError> {
        let shown = escape(&self.path.display().to_string());
        let mut file = self.file;
        let is_file = file.metadata().is_ok_and(|metadata| metadata.is_file());
        if is_file {
            file.set_len(0)
                .map_err(|error| write_failure(&shown, &error))?;
        }
        file.write_all(text.as_bytes())
            .and_then(|()| file.flush())
            .map_err(|error| write_failure(&shown, &error))
    }

    fn is(&self, other: &fs::Metadata) -> bool {
        self.file
            .metadata()
            .is_ok_and(|mine| (mine.dev(), mine.ino()) == (other.dev(), other.ino()))
    }

    fn is_null_device(&self) -> bool {
        fs::metadata(NULL_DEVICE).is_ok_and(|null| self.is(&null))
    }

    fn is_stream(&self, stream: impl AsFd) -> bool {
        stream
            .as_fd()
            .try_clone_to_owned()
            .map(File::from)
            .and_then(|stream| stream.metadata())
            .is_ok_and(|stream| self.is(&stream))
    }
}

fn write_failure(shown: &str, error: &io::Error) -> DriverError {
    DriverError::io(format!("cannot write the report file '{shown}': {error}"))
}

fn resolve(path: &Path) -> std::io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(resolved) => Ok(resolved),
        Err(_) => {
            let name = path
                .file_name()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty());
            Ok(fs::canonicalize(parent.unwrap_or(Path::new(".")))?.join(name))
        }
    }
}
