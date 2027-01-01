use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::text::shown;

/// What went wrong, and with which file.
#[derive(Debug)]
pub struct Error {
    pub path: PathBuf,
    pub why: Why,
}

#[derive(Debug)]
pub enum Why {
    NotFound,
    Exists,
    NotAbsolute,
    NotAFolder,
    IntoItself,
    InsideReplaced,
    Protected,
    BadName(&'static str),
    Special,
    Changed,
    NoTrash,
    NotInTrash,
    Cancelled,
    Problems(usize),
    History(String),
    Io(io::Error),
}

impl Error {
    pub(crate) fn new(path: impl AsRef<Path>, why: Why) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            why,
        }
    }

    pub(crate) fn io(path: impl AsRef<Path>, error: io::Error) -> Self {
        let why = match error.kind() {
            io::ErrorKind::NotFound => Why::NotFound,
            io::ErrorKind::AlreadyExists => Why::Exists,
            _ => Why::Io(error),
        };
        Self::new(path, why)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = shown(&self.path);
        match &self.why {
            Why::NotFound => write!(f, "{path} was not found"),
            Why::Exists => write!(f, "{path} already exists"),
            Why::NotAbsolute => write!(f, "{path} is not a full path"),
            Why::NotAFolder => write!(f, "{path} is not a folder"),
            Why::IntoItself => write!(f, "{path} cannot go inside itself"),
            Why::InsideReplaced => write!(f, "{path} holds the item that would replace it"),
            Why::Protected => write!(f, "{path} is protected and cannot be moved or trashed"),
            Why::BadName(reason) => write!(f, "{path} {reason}"),
            Why::Special => write!(f, "{path} is a device, pipe or socket and cannot be copied"),
            Why::Changed => write!(f, "{path} changed while it was being copied"),
            Why::NoTrash => write!(f, "the drive of {path} has no trash that Nabu can use"),
            Why::NotInTrash => write!(f, "{path} is no longer in the trash"),
            Why::Cancelled => write!(f, "cancelled at {path}"),
            Why::Problems(n) => write!(f, "the plan has {n} problems and was not started"),
            Why::History(text) => write!(f, "the undo history has a problem: {text}"),
            Why::Io(error) => write!(f, "{path}: {error}"),
        }
    }
}

impl std::error::Error for Error {}
