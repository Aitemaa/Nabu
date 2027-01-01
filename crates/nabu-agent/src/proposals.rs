//! Changes that agents proposed, one file each, until the user decides.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nabu_engine::{Conflict, Engine, Folders, Op, Plan, Prepared, Progress};
use serde::{Deserialize, Serialize};

use crate::guard::Guard;

const LASTS: Duration = Duration::from_secs(24 * 3600);
const MOST_WAITING: usize = 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Proposal {
    /// Seconds since 1970.
    pub at: u64,
    pub who: String,
    pub what: What,
    pub state: State,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Change {
        title: String,
        steps: Vec<Op>,
    },
    Undo {
        batch: String,
        title: String,
        /// What is put back, in the order it was done.
        steps: Vec<Op>,
    },
}

impl What {
    pub fn steps(&self) -> &[Op] {
        match self {
            Self::Change { steps, .. } | Self::Undo { steps, .. } => steps,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Change { title, .. } | Self::Undo { title, .. } => title,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Waiting,
    Running,
    Done(Outcome),
    Declined,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub batch: String,
    pub done: usize,
    /// What went wrong after some of the changes were made.
    pub problems: Vec<String>,
    /// How many steps the user took out before approving.
    #[serde(default)]
    pub left_out: usize,
}

pub type Progressing<'a> = &'a mut dyn FnMut(Progress) -> std::ops::ControlFlow<()>;

pub struct Proposals {
    folder: PathBuf,
}

impl Proposals {
    pub fn new(folders: &Folders) -> Self {
        Self {
            folder: folders.state.join("proposals"),
        }
    }

    pub fn add(&self, who: &str, what: What) -> Result<String, String> {
        if self.waiting()?.len() >= MOST_WAITING {
            return Err(format!(
                "{MOST_WAITING} proposals are waiting already. The user can decide with: nabu approve"
            ));
        }
        make_private(&self.folder).map_err(problem)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let proposal = Proposal {
            at: now.as_secs(),
            who: who.to_string(),
            what,
            state: State::Waiting,
        };
        let text = serde_json::to_vec(&proposal).map_err(|e| e.to_string())?;
        let mut number = now.as_millis();
        loop {
            let id = short(number);
            let mut options = File::options();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            match options.open(self.file(&id)) {
                Ok(mut file) => {
                    file.write_all(&text).map_err(problem)?;
                    return Ok(id);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => number += 1,
                Err(e) => return Err(problem(e)),
            }
        }
    }

    pub fn get(&self, id: &str) -> Result<Proposal, String> {
        self.read(&self.open(id, false)?, id)
    }

    /// Where they are stored, to watch for new ones.
    pub fn folder(&self) -> Result<&Path, String> {
        make_private(&self.folder).map_err(problem)?;
        Ok(&self.folder)
    }

    /// Those that wait for the user, oldest first. Forgets the ones from before yesterday.
    pub fn waiting(&self) -> Result<Vec<(String, Proposal)>, String> {
        let mut out = Vec::new();
        let entries = match fs::read_dir(&self.folder) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
            entries => entries.map_err(problem)?,
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            let changed = entry.metadata().and_then(|m| m.modified());
            if changed.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > LASTS)) {
                let _ = fs::remove_file(entry.path());
            } else if let Ok(proposal) = self.get(id)
                && proposal.state == State::Waiting
            {
                out.push((id.to_string(), proposal));
            }
        }
        out.sort_by(|(a, x), (b, y)| (x.at, a).cmp(&(y.at, b)));
        Ok(out)
    }

    pub fn decline(&self, id: &str) -> Result<(), String> {
        let (mut file, mut proposal) = self.claim(id)?;
        proposal.state = State::Declined;
        store(&mut file, &proposal)
    }

    /// Makes the changes, but only when they still lead to exactly the steps that were shown.
    /// Steps at the positions in `left_out` are not done.
    pub fn approve(
        &self,
        id: &str,
        left_out: &[usize],
        engine: &Engine,
        guard: &Guard,
        watch: Progressing,
    ) -> Result<State, String> {
        let (mut file, mut proposal) = self.claim(id)?;
        proposal.state = State::Running;
        store(&mut file, &proposal)?;
        proposal.state = match run(&proposal, left_out, engine, guard, watch) {
            Ok(outcome) => State::Done(outcome),
            Err(text) => State::Failed(text),
        };
        store(&mut file, &proposal)?;
        Ok(proposal.state)
    }

    /// Opens a waiting proposal so that nobody else can decide about it.
    fn claim(&self, id: &str) -> Result<(File, Proposal), String> {
        let file = self.open(id, true)?;
        if file.try_lock().is_err() {
            return Err(format!("{id} is being applied right now"));
        }
        let proposal = self.read(&file, id)?;
        match proposal.state {
            State::Waiting => Ok((file, proposal)),
            _ => Err(format!("{id} was already decided")),
        }
    }

    fn open(&self, id: &str, write: bool) -> Result<File, String> {
        let none = || format!("there is no proposal {id}. They are kept for a day");
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(none());
        }
        let file = File::options().read(true).write(write).open(self.file(id));
        file.map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => none(),
            _ => problem(e),
        })
    }

    fn read(&self, mut file: &File, id: &str) -> Result<Proposal, String> {
        let mut text = Vec::new();
        file.rewind().map_err(problem)?;
        file.read_to_end(&mut text).map_err(problem)?;
        serde_json::from_slice(&text).map_err(|e| format!("the proposal {id} is damaged: {e}"))
    }

    fn file(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{id}.json"))
    }
}

fn run(
    proposal: &Proposal,
    left_out: &[usize],
    engine: &Engine,
    guard: &Guard,
    watch: Progressing,
) -> Result<Outcome, String> {
    match &proposal.what {
        What::Change { title, steps } => {
            let left_out: HashSet<&usize> = left_out.iter().collect();
            let kept = steps.iter().enumerate();
            let kept = kept.filter(|(i, _)| !left_out.contains(i));
            let kept: Vec<Op> = kept.map(|(_, step)| step.clone()).collect();
            guard.level_for(&kept)?;
            let prepared = engine.prepare(&Plan {
                title: title.clone(),
                on_conflict: Conflict::Stop,
                ops: kept.clone(),
            });
            if !prepared.problems.is_empty() || prepared.steps != kept {
                return Err(
                    "the files changed since this was proposed, so nothing was done".into(),
                );
            }
            let mut outcome = apply(engine, prepared, &proposal.who, watch)?;
            outcome.left_out = steps.len() - kept.len();
            Ok(outcome)
        }
        What::Undo { .. } if !left_out.is_empty() => {
            Err("a batch can only be put back as a whole".into())
        }
        What::Undo { batch, steps, .. } => {
            guard.level_for(&backwards(steps))?;
            undo(engine, batch, watch)
        }
    }
}

pub fn apply(
    engine: &Engine,
    prepared: Prepared,
    who: &str,
    watch: Progressing,
) -> Result<Outcome, String> {
    let report = engine
        .apply(prepared, who, watch)
        .map_err(|e| e.to_string())?;
    let _ = report.flush.wait();
    if let Some(error) = report.failed.as_ref().filter(|_| report.done == 0) {
        return Err(format!("{error}. Nothing was changed"));
    }
    let mut problems = report.warnings;
    problems.extend(report.failed.map(|e| e.to_string()));
    Ok(Outcome {
        batch: report.id,
        done: report.done,
        problems,
        left_out: 0,
    })
}

pub fn undo(engine: &Engine, batch: &str, watch: Progressing) -> Result<Outcome, String> {
    let undone = engine.undo(batch, watch).map_err(|e| e.to_string())?;
    let _ = undone.flush.wait();
    Ok(Outcome {
        batch: undone.id,
        done: undone.done,
        problems: undone.left.iter().map(ToString::to_string).collect(),
        left_out: 0,
    })
}

/// What undoing these steps does to the disk, to check whether it is allowed.
pub fn backwards(steps: &[Op]) -> Vec<Op> {
    let back = |op: &Op| match op.clone() {
        Op::Mkdir { path } => Op::Trash { path },
        Op::Move { from, to } => Op::Move { from: to, to: from },
        Op::Copy { to, .. } => Op::Trash { path: to },
        Op::Trash { path } => Op::Mkdir { path },
    };
    steps.iter().rev().map(back).collect()
}

fn store(file: &mut File, proposal: &Proposal) -> Result<(), String> {
    let text = serde_json::to_vec(proposal).map_err(|e| e.to_string())?;
    file.rewind().map_err(problem)?;
    file.write_all(&text).map_err(problem)?;
    file.set_len(text.len() as u64).map_err(problem)
}

fn problem(error: io::Error) -> String {
    format!("cannot use the proposals: {error}")
}

/// Four characters that are easy to type. They repeat after half an hour, which `add` handles.
fn short(mut number: u128) -> String {
    let mut out = [b'0'; 4];
    for digit in out.iter_mut().rev() {
        *digit = b"0123456789abcdefghijklmnopqrstuvwxyz"[(number % 36) as usize];
        number /= 36;
    }
    out.iter().map(|b| char::from(*b)).collect()
}

#[cfg(unix)]
fn make_private(folder: &PathBuf) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
}

#[cfg(windows)]
fn make_private(folder: &PathBuf) -> io::Result<()> {
    fs::create_dir_all(folder)
}
