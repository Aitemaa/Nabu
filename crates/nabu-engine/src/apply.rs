use std::fs;
use std::io;
use std::ops::ControlFlow;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Engine;
use crate::error::{Error, Why};
use crate::files::{self, Disk, Stamp};
use crate::history::{Batch, Flush, Journal, Line, StepState};
use crate::plan::{Op, Prepared};
use crate::trash::{self, Bin, Trashed};

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub step: usize,
    pub steps: usize,
    /// Bytes copied in this step, which stays 0 when nothing has to be copied.
    pub bytes: u64,
    pub total: u64,
}

#[derive(Debug)]
pub struct Report {
    pub id: String,
    /// How many steps finished. They stay in place when a later one fails.
    pub done: usize,
    pub warnings: Vec<String>,
    pub failed: Option<Error>,
    pub flush: Flush,
}

#[derive(Debug)]
pub struct Undone {
    pub id: String,
    pub done: usize,
    /// What could not be put back, and why.
    pub left: Vec<Error>,
    pub flush: Flush,
}

/// What stays open while a batch runs.
struct Tools {
    disk: Disk,
    bin: Bin,
}

#[derive(Default)]
struct Outcome {
    trashed: Option<Trashed>,
    stamp: Option<Stamp>,
    warning: Option<String>,
}

impl Engine {
    /// Runs the steps in order and stops at the first one that fails. `who` is kept in the history.
    pub fn apply(
        &self,
        prepared: Prepared,
        who: &str,
        watch: &mut dyn FnMut(Progress) -> ControlFlow<()>,
    ) -> Result<Report, Error> {
        if !prepared.problems.is_empty() {
            let count = prepared.problems.len();
            return Err(Error::new("", Why::Problems(count)));
        }
        let begin = Line::Begin {
            at: now(),
            who: who.to_string(),
            title: prepared.title,
            steps: prepared.steps,
        };
        let mut journal = self.start_journal(&begin)?;
        let Line::Begin { steps: ops, .. } = begin else {
            unreachable!("this was made above")
        };
        let mut tools = self.tools();
        let (mut done, mut warnings, mut failed) = (0, Vec::new(), None);
        let steps = ops.len();
        for (step, op) in ops.iter().enumerate() {
            let mut watch = |bytes, total| {
                watch(Progress {
                    step,
                    steps,
                    bytes,
                    total,
                })
            };
            match tools.step(&mut journal, step, op, &mut watch) {
                Ok(warning) => warnings.extend(warning),
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
            done += 1;
        }
        Ok(Report {
            id: journal.id.clone(),
            done,
            warnings,
            failed,
            flush: journal.close(),
        })
    }

    fn tools(&self) -> Tools {
        Tools {
            disk: Disk::default(),
            bin: Bin::new(&self.home_trash),
        }
    }

    /// Puts back what a batch changed, newest step first. What was changed since stays as it is.
    pub fn undo(
        &self,
        id: &str,
        watch: &mut dyn FnMut(Progress) -> ControlFlow<()>,
    ) -> Result<Undone, Error> {
        let (mut journal, batch) = self.open_journal(id)?;
        let mut tools = self.tools();
        let (mut done, mut left) = (0, Vec::new());
        let steps = batch.steps.len();
        for (step, (op, state)) in batch.steps.iter().enumerate().rev() {
            let finished = match state {
                StepState::Done => true,
                StepState::Interrupted => false,
                _ => continue,
            };
            let mut watch = |bytes, total| {
                watch(Progress {
                    step,
                    steps,
                    bytes,
                    total,
                })
            };
            match tools.reverse(&batch, step, op, finished, &mut watch) {
                Ok(()) => {
                    journal.add(&Line::Undone(step))?;
                    done += 1;
                }
                Err(error) => {
                    let stop = matches!(error.why, Why::Cancelled);
                    left.push(error);
                    if stop {
                        break;
                    }
                }
            }
        }
        Ok(Undone {
            id: id.to_string(),
            done,
            left,
            flush: journal.close(),
        })
    }
}

impl Tools {
    /// Runs one step and notes the result. Returns a warning.
    fn step(
        &mut self,
        journal: &mut Journal,
        step: usize,
        op: &Op,
        watch: files::Watch,
    ) -> Result<Option<String>, Error> {
        let result = if watch(0, 0).is_break() {
            Err(Error::new(op.subject(), Why::Cancelled))
        } else {
            self.run(op, watch)
        };
        match result {
            Ok(outcome) => {
                journal.add(&Line::Done {
                    step,
                    trashed: outcome.trashed,
                    stamp: outcome.stamp,
                })?;
                Ok(outcome.warning)
            }
            Err(error) => {
                journal.add(&Line::Failed {
                    step,
                    error: error.to_string(),
                })?;
                Err(error)
            }
        }
    }

    fn run(&mut self, op: &Op, watch: files::Watch) -> Result<Outcome, Error> {
        let mut outcome = Outcome::default();
        match op {
            Op::Mkdir { path } => fs::create_dir(path).map_err(|e| Error::io(path, e))?,
            Op::Move { from, to } => outcome.warning = self.disk.relocate(from, to, watch)?,
            Op::Copy { from, to } => outcome.stamp = Some(self.disk.copy(from, to, watch)?),
            Op::Trash { path } => outcome.trashed = Some(self.bin.trash(&mut self.disk, path)?),
        }
        Ok(outcome)
    }

    fn reverse(
        &mut self,
        batch: &Batch,
        step: usize,
        op: &Op,
        finished: bool,
        watch: files::Watch,
    ) -> Result<(), Error> {
        let there = |path: &Path| fs::symlink_metadata(path).is_ok();
        if !finished {
            let untouched = match op {
                Op::Mkdir { path } => !there(path),
                Op::Move { from, to } | Op::Copy { from, to } => there(from) && !there(to),
                Op::Trash { path } => there(path),
            };
            let moved = matches!(op, Op::Move { from, to } if !there(from) && there(to));
            if untouched {
                return Ok(());
            }
            if !moved && !matches!(op, Op::Mkdir { .. }) {
                let why = "Nabu stopped during this step, so check it by hand";
                return Err(Error::io(op.subject(), io::Error::other(why)));
            }
        }
        match op {
            Op::Mkdir { path } => {
                self.disk.forget(path);
                match fs::remove_dir(path) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                    result => result.map_err(|e| Error::io(path, e)),
                }
            }
            Op::Move { from, to } => {
                let moved = match self.disk.relocate(to, from, watch) {
                    Err(Error {
                        why: Why::NotFound, ..
                    }) if make_parent(from)? => self.disk.relocate(to, from, watch),
                    moved => moved,
                };
                match moved? {
                    Some(left) => Err(Error::io(to, io::Error::other(left))),
                    None => Ok(()),
                }
            }
            Op::Copy { to, .. } => {
                if !there(to) {
                    return Ok(());
                }
                if batch.stamps[step].is_none() || Stamp::of(to) != batch.stamps[step] {
                    let why = "the copy was changed since, so it was kept";
                    return Err(Error::io(to, io::Error::other(why)));
                }
                self.bin.trash(&mut self.disk, to).map(drop)
            }
            Op::Trash { path } => {
                let item = batch.trashed[step].as_ref();
                let item = item.ok_or_else(|| Error::new(path, Why::NotInTrash))?;
                match trash::restore(&mut self.disk, item, path) {
                    Err(Error {
                        why: Why::NotFound, ..
                    }) if make_parent(path)? => trash::restore(&mut self.disk, item, path),
                    result => result,
                }
            }
        }
    }
}

impl Op {
    fn subject(&self) -> &Path {
        match self {
            Self::Mkdir { path } | Self::Trash { path } => path,
            Self::Move { from, .. } | Self::Copy { from, .. } => from,
        }
    }
}

/// Returns whether the folder of `path` was missing.
fn make_parent(path: &Path) -> Result<bool, Error> {
    let parent = path.parent().unwrap_or(path);
    if parent.is_dir() {
        return Ok(false);
    }
    fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    Ok(true)
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |d| d.as_secs())
}
