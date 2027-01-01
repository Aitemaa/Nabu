//! One file per batch of changes. It starts with every step, and each result is added at once.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::Engine;
use crate::error::{Error, Why};
use crate::files::{self, Stamp};
use crate::plan::Op;
use crate::trash::Trashed;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Line {
    Begin {
        /// Seconds since 1970.
        at: u64,
        who: String,
        title: String,
        steps: Vec<Op>,
    },
    Done {
        step: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trashed: Option<Trashed>,
        /// Identifies a copy, to notice later that it was edited.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stamp: Option<Stamp>,
    },
    Failed {
        step: usize,
        error: String,
    },
    Undone(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepState {
    Waiting,
    /// Nabu stopped before it could note the result.
    Interrupted,
    Done,
    Failed(String),
    Undone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Done,
    /// Some steps did not run.
    Partial,
    /// Nothing was changed.
    Failed,
    Undone,
    PartlyUndone,
}

/// A group of changes that were applied together.
#[derive(Debug)]
pub struct Batch {
    pub id: String,
    pub at: u64,
    pub who: String,
    pub title: String,
    pub steps: Vec<(Op, StepState)>,
    pub(crate) trashed: Vec<Option<Trashed>>,
    pub(crate) stamps: Vec<Option<Stamp>>,
}

impl Batch {
    pub fn state(&self) -> State {
        let has = |f: fn(&StepState) -> bool| self.steps.iter().any(|(_, s)| f(s));
        let done = has(|s| matches!(s, StepState::Done | StepState::Interrupted));
        if has(|s| *s == StepState::Undone) {
            if done {
                State::PartlyUndone
            } else {
                State::Undone
            }
        } else if !done {
            State::Failed
        } else if has(|s| *s != StepState::Done) {
            State::Partial
        } else {
            State::Done
        }
    }

    pub fn can_undo(&self) -> bool {
        self.steps
            .iter()
            .any(|(_, s)| matches!(s, StepState::Done | StepState::Interrupted))
    }

    fn read(id: &str, text: &str) -> Option<Self> {
        // A crash can leave the last line unfinished.
        let mut lines = text.lines().map_while(|l| serde_json::from_str(l).ok());
        let Line::Begin {
            at,
            who,
            title,
            steps,
        } = lines.next()?
        else {
            return None;
        };
        let mut batch = Self {
            id: id.to_string(),
            at,
            who,
            title,
            trashed: vec![None; steps.len()],
            stamps: vec![None; steps.len()],
            steps: steps.into_iter().map(|s| (s, StepState::Waiting)).collect(),
        };
        let mut next = Some(0);
        for line in lines {
            match line {
                Line::Done { step, .. } => next = Some(step + 1),
                Line::Failed { .. } => next = None,
                _ => {}
            }
            let (step, state) = match line {
                Line::Begin { .. } => return None,
                Line::Failed { step, error } => (step, StepState::Failed(error)),
                Line::Undone(step) => (step, StepState::Undone),
                Line::Done {
                    step,
                    trashed,
                    stamp,
                } => {
                    *batch.trashed.get_mut(step)? = trashed;
                    *batch.stamps.get_mut(step)? = stamp;
                    (step, StepState::Done)
                }
            };
            batch.steps.get_mut(step)?.1 = state;
        }
        let next = next.and_then(|n| batch.steps.get_mut(n));
        if let Some((_, state @ StepState::Waiting)) = next {
            *state = StepState::Interrupted;
        }
        Some(batch)
    }
}

pub struct Journal {
    file: File,
    pub id: String,
    line: Vec<u8>,
    saved: Instant,
}

impl Journal {
    fn new(file: File, id: String) -> Self {
        Self {
            file,
            id,
            line: Vec::new(),
            saved: Instant::now(),
        }
    }

    /// The line survives when Nabu is killed. When the power fails, a second can be missing.
    pub fn add(&mut self, line: &Line) -> Result<(), Error> {
        self.line.clear();
        serde_json::to_writer(&mut self.line, line).map_err(|e| problem(&self.id, e))?;
        self.line.push(b'\n');
        let mut written = self.file.write_all(&self.line);
        if self.saved.elapsed() > Duration::from_secs(1) {
            written = written.and_then(|()| self.file.sync_data());
            self.saved = Instant::now();
        }
        written.map_err(|e| problem(&self.id, e))
    }

    /// Lets others use the batch again.
    pub fn close(self) -> Flush {
        let _ = self.file.unlock();
        Flush(self.file)
    }
}

/// The history is written, but the drive can still be busy storing it.
#[derive(Debug)]
#[must_use = "call `wait`, so that undo also works after a power failure"]
pub struct Flush(File);

impl Flush {
    pub fn wait(&self) -> io::Result<()> {
        files::store(&self.0)
    }
}

fn problem(id: &str, error: impl ToString) -> Error {
    Error::new(id, Why::History(error.to_string()))
}

impl Engine {
    /// Every batch, newest first. Each one is read when it is asked for.
    pub fn history(&self) -> Result<impl Iterator<Item = Batch>, Error> {
        let mut ids = Vec::new();
        match fs::read_dir(&self.history) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(problem("history", e)),
            Ok(entries) => {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let id = name.to_str().and_then(|n| n.strip_suffix(".jsonl"));
                    ids.extend(id.map(String::from));
                }
            }
        }
        ids.sort_by(|a, b| b.cmp(a));
        Ok(ids
            .into_iter()
            .filter_map(|id| Batch::read(&id, &fs::read_to_string(self.file_of(&id)).ok()?)))
    }

    pub(crate) fn start_journal(&self, begin: &Line) -> Result<Journal, Error> {
        make_private(&self.history).map_err(|e| problem("history", e))?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let mut millis = now.map_or(0, |d| d.as_millis());
        loop {
            let id = base36(millis);
            match private_file(&self.file_of(&id)) {
                Ok(file) => {
                    file.try_lock().map_err(|e| problem(&id, e))?;
                    let mut journal = Journal::new(file, id);
                    journal.add(begin)?;
                    return Ok(journal);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => millis += 1,
                Err(e) => return Err(problem(&id, e)),
            }
        }
    }

    /// Opens a batch to change it. Fails while another Nabu is working on it.
    pub(crate) fn open_journal(&self, id: &str) -> Result<(Journal, Batch), Error> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(problem(id, "there is no such batch"));
        }
        let path = self.file_of(id);
        let mut file = File::options()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| match e.kind() {
                io::ErrorKind::NotFound => problem(id, "there is no such batch"),
                _ => problem(id, e),
            })?;
        if file.try_lock().is_err() {
            return Err(problem(id, "this batch is still running"));
        }
        let mut text = String::new();
        file.read_to_string(&mut text).map_err(|e| problem(id, e))?;
        let batch = Batch::read(id, &text).ok_or_else(|| problem(id, "the file is damaged"))?;
        if !text.ends_with('\n') {
            let whole = text.rfind('\n').map_or(0, |at| at + 1);
            file.set_len(whole as u64)
                .and_then(|()| file.seek(SeekFrom::Start(whole as u64)))
                .map_err(|e| problem(id, e))?;
        }
        Ok((Journal::new(file, id.to_string()), batch))
    }

    fn file_of(&self, id: &str) -> PathBuf {
        self.history.join(format!("{id}.jsonl"))
    }
}

/// Nine digits until the year 5188, so that the ids sort by time.
fn base36(mut n: u128) -> String {
    let mut out = [b'0'; 9];
    for digit in out.iter_mut().rev() {
        *digit = b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize];
        n /= 36;
    }
    out.iter().map(|b| char::from(*b)).collect()
}

#[cfg(unix)]
fn make_private(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
}

#[cfg(windows)]
fn make_private(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)
}

fn private_file(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true).append(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_sort_by_time() {
        assert_eq!(base36(0), "000000000");
        assert_eq!(base36(36), "000000010");
        assert!(base36(1_798_800_000_000) < base36(1_798_800_000_001));
    }
}
