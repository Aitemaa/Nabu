//! One thread that changes files, one change after the other.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use nabu_agent::{Guard, Level, Proposals, State, What};
use nabu_engine::{Batch, Conflict, Engine, Folders, Op, Plan, Progress, Why, shown};
use nabu_ui::{Access, Ended, How, Job, Ui, describe, doing};

use super::{Event, Outbox};

/// Changes that are faster than this do not show their progress.
const QUICK: Duration = Duration::from_millis(150);
const BETWEEN: Duration = Duration::from_millis(80);

pub enum Task {
    Change {
        ops: Vec<Op>,
        conflict: Conflict,
    },
    Transfer {
        paths: Vec<PathBuf>,
        into: PathBuf,
        how: How,
    },
    Undo(String),
    Approve {
        id: String,
        left_out: Vec<usize>,
    },
    Decline(String),
}

#[derive(Default)]
struct Shared {
    waiting: AtomicUsize,
    stop: AtomicBool,
    warned: AtomicBool,
}

pub struct Worker {
    tasks: Sender<Task>,
    shared: Arc<Shared>,
    thread: JoinHandle<()>,
}

impl Worker {
    pub fn start(folders: &Folders, outbox: &Outbox) -> Self {
        let (tasks, queue) = channel::<Task>();
        let shared = Arc::new(Shared::default());
        let (folders, outbox) = (folders.clone(), outbox.clone());
        let bench = Bench {
            folders,
            outbox,
            shared: Arc::clone(&shared),
        };
        let thread = thread::spawn(move || {
            for task in queue {
                bench.run(task);
                let left = bench.shared.waiting.fetch_sub(1, Ordering::AcqRel) - 1;
                if left == 0 {
                    bench.shared.warned.store(false, Ordering::Release);
                }
            }
        });
        Self {
            tasks,
            shared,
            thread,
        }
    }

    pub fn add(&self, task: Task) {
        if self.shared.waiting.fetch_add(1, Ordering::AcqRel) == 0 {
            self.shared.stop.store(false, Ordering::Release);
        }
        let _ = self.tasks.send(task);
    }

    pub fn is_busy(&self) -> bool {
        self.shared.waiting.load(Ordering::Acquire) > 0
    }

    pub fn stop_current(&self) {
        self.shared.stop.store(true, Ordering::Release);
    }

    pub fn is_stopping(&self) -> bool {
        self.shared.warned.load(Ordering::Acquire)
    }

    /// Notes that the user knows that closing stops what is going on.
    pub fn warn(&self) {
        self.shared.warned.store(true, Ordering::Release);
    }

    pub fn finish(self) {
        self.stop_current();
        drop(self.tasks);
        let _ = self.thread.join();
    }
}

pub const fn access(level: Level) -> Access {
    match level {
        Level::Read => Access::Read,
        Level::Ask => Access::Ask,
        Level::Auto => Access::Auto,
    }
}

pub const fn level(access: Access) -> Level {
    match access {
        Access::Read => Level::Read,
        Access::Ask => Level::Ask,
        Access::Auto => Level::Auto,
    }
}

struct Bench {
    folders: Folders,
    outbox: Outbox,
    shared: Arc<Shared>,
}

impl Bench {
    fn run(&self, task: Task) {
        let engine = Engine::of(&self.folders);
        match task {
            Task::Change { ops, conflict } => self.change(&engine, ops, conflict),
            Task::Transfer { paths, into, how } => {
                let (ops, conflict) = transfer(&paths, &into, how);
                if !ops.is_empty() {
                    self.change(&engine, ops, conflict);
                }
            }
            Task::Undo(id) => self.undo(&engine, &id),
            Task::Approve { id, left_out } => {
                let ended = self.approve(&engine, &id, &left_out);
                self.show_proposals();
                self.outbox.send(Event::Ended(ended));
            }
            Task::Decline(id) => {
                if let Err(text) = Proposals::new(&self.folders).decline(&id) {
                    self.outbox.send(Event::Failed(text));
                }
                self.show_proposals();
            }
        }
        self.outbox.send(Event::Idle);
    }

    fn show_proposals(&self) {
        let waiting = super::proposals(&self.folders);
        self.outbox.send(Event::Proposals(waiting));
    }

    fn change(&self, engine: &Engine, ops: Vec<Op>, conflict: Conflict) {
        let plan = Plan {
            title: String::new(),
            on_conflict: conflict,
            ops,
        };
        let prepared = engine.prepare(&plan);
        let problems = &prepared.problems;
        let only_taken = problems.iter().all(|p| matches!(p.error.why, Why::Exists));
        if !problems.is_empty() && only_taken && conflict == Conflict::Stop {
            let is_pair = |op: usize, to: &Path| match &plan.ops[op] {
                Op::Move { from, .. } | Op::Copy { from, .. } => is_folder(from) && is_folder(to),
                _ => false,
            };
            return self.outbox.send(Event::Conflict {
                taken: problems.iter().map(|p| p.error.path.clone()).collect(),
                folders: problems.iter().all(|p| is_pair(p.op, &p.error.path)),
                ops: plan.ops,
            });
        }
        if !problems.is_empty() {
            return self.nothing(problems.iter().map(|p| p.error.to_string()).collect());
        }
        if prepared.steps.is_empty() {
            let note = prepared.notes.first();
            let why = note.map(|n| format!("{} {}", shown(&n.path), n.text));
            return self.nothing(vec![why.unwrap_or_else(|| "Nothing to do".to_string())]);
        }
        let steps = prepared.steps.clone();
        let report = match engine.apply(prepared, "you", &mut self.progress(&doing(&steps))) {
            Ok(report) => report,
            Err(e) => return self.nothing(vec![e.to_string()]),
        };
        let mut problems = report.warnings;
        problems.extend(report.failed.map(|e| e.to_string()));
        let done = &steps[..report.done];
        self.outbox.send(Event::Ended(Ended {
            batch: (report.done > 0).then_some(report.id),
            text: describe(done),
            problems,
            made: made(done),
            is_undo: false,
        }));
        let _ = report.flush.wait();
    }

    fn nothing(&self, problems: Vec<String>) {
        self.outbox.send(Event::Ended(failed(problems)));
    }

    fn undo(&self, engine: &Engine, id: &str) {
        let batch = engine
            .history()
            .ok()
            .and_then(|mut all| all.find(|b| b.id == id));
        let steps = batch.as_ref().map_or(Vec::new(), |b: &Batch| {
            b.steps.iter().map(|(op, _)| op.clone()).collect()
        });
        match engine.undo(id, &mut self.progress("Undoing")) {
            Ok(undone) => {
                let title = batch.as_ref().map(Ui::batch_title).unwrap_or_default();
                self.outbox.send(Event::Ended(Ended {
                    batch: Some(undone.id),
                    text: format!("Undone: {title}"),
                    problems: undone.left.iter().map(ToString::to_string).collect(),
                    made: came_back(&steps),
                    is_undo: true,
                }));
                let _ = undone.flush.wait();
            }
            Err(e) => self.nothing(vec![e.to_string()]),
        }
    }

    fn approve(&self, engine: &Engine, id: &str, left_out: &[usize]) -> Ended {
        let proposals = Proposals::new(&self.folders);
        let result = proposals.get(id).and_then(|proposal| {
            let guard = Guard::load(&self.folders)?;
            let title = doing(proposal.what.steps());
            let watch = &mut self.progress(&title);
            let state = proposals.approve(id, left_out, engine, &guard, watch)?;
            Ok((proposal, state))
        });
        match result {
            Ok((proposal, State::Done(done))) => Ended {
                batch: Some(done.batch),
                text: nabu_engine::printable(proposal.what.title()),
                problems: done.problems,
                made: made(proposal.what.steps()),
                is_undo: matches!(proposal.what, What::Undo { .. }),
            },
            Ok((_, State::Failed(text))) | Err(text) => failed(vec![text]),
            Ok(_) => failed(vec!["The proposal was not applied".to_string()]),
        }
    }

    fn progress(&self, title: &str) -> impl FnMut(Progress) -> ControlFlow<()> {
        let mut next = Instant::now() + QUICK;
        move |progress: Progress| {
            if self.shared.stop.load(Ordering::Acquire) {
                return ControlFlow::Break(());
            }
            let now = Instant::now();
            if now >= next {
                next = now + BETWEEN;
                self.outbox.send(Event::Progress(Job {
                    title: title.to_string(),
                    step: progress.step,
                    steps: progress.steps,
                    bytes: progress.bytes,
                    total: progress.total,
                    is_stopping: false,
                }));
            }
            ControlFlow::Continue(())
        }
    }
}

fn failed(problems: Vec<String>) -> Ended {
    Ended {
        problems,
        ..Ended::default()
    }
}

fn is_folder(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn made(steps: &[Op]) -> Vec<PathBuf> {
    let made = steps.iter().filter_map(|op| match op {
        Op::Mkdir { path } => Some(path),
        Op::Move { to, .. } | Op::Copy { to, .. } => Some(to),
        Op::Trash { .. } => None,
    });
    made.cloned().collect()
}

fn came_back(steps: &[Op]) -> Vec<PathBuf> {
    let back = steps.iter().filter_map(|op| match op {
        Op::Move { from, .. } | Op::Trash { path: from } => Some(from),
        Op::Mkdir { .. } | Op::Copy { .. } => None,
    });
    back.cloned().collect()
}

/// The steps for dropped or pasted files, and what to do about names that are taken.
fn transfer(paths: &[PathBuf], into: &Path, how: How) -> (Vec<Op>, Conflict) {
    let all_here = paths.iter().all(|p| p.parent() == Some(into));
    let moves = |from: &Path| match how {
        How::Move => true,
        How::Copy => false,
        How::Auto => same_drive(from, into),
    };
    let ops = paths.iter().filter_map(|from| {
        let to = into.join(from.file_name()?);
        let from = from.clone();
        if !moves(&from) {
            Some(Op::Copy { from, to })
        } else {
            (from != to).then_some(Op::Move { from, to })
        }
    });
    let conflict = if all_here {
        Conflict::KeepBoth
    } else {
        Conflict::Stop
    };
    (ops.collect(), conflict)
}

#[cfg(unix)]
fn same_drive(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let drive = |path: &Path| path.symlink_metadata().map(|m| m.dev()).ok();
    drive(a).is_some() && drive(a) == drive(b)
}

#[cfg(windows)]
fn same_drive(a: &Path, b: &Path) -> bool {
    a.components().next() == b.components().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasting_next_to_the_original_keeps_both() {
        let root = tempfile::tempdir().unwrap();
        let (a, sub) = (root.path().join("a"), root.path().join("sub"));
        std::fs::write(&a, "a").unwrap();
        std::fs::create_dir(&sub).unwrap();
        let (ops, conflict) = transfer(std::slice::from_ref(&a), root.path(), How::Copy);
        assert_eq!(conflict, Conflict::KeepBoth);
        assert_eq!(
            ops,
            [Op::Copy {
                from: a.clone(),
                to: a.clone()
            }]
        );
        let (ops, _) = transfer(std::slice::from_ref(&a), root.path(), How::Auto);
        assert!(ops.is_empty());
        let (ops, conflict) = transfer(std::slice::from_ref(&a), &sub, How::Auto);
        assert_eq!(conflict, Conflict::Stop);
        assert!(matches!(&ops[..], [Op::Move { .. }]));
    }
}
