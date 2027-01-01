use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Engine;
use crate::error::{Error, Why};
use crate::names;
use crate::text::{self, inside, shown, split};
use crate::view::{Kind, View, key};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// Creates a folder.
    Mkdir {
        #[serde(with = "text")]
        path: PathBuf,
    },
    /// Moves or renames a file or folder.
    Move {
        #[serde(with = "text")]
        from: PathBuf,
        #[serde(with = "text")]
        to: PathBuf,
    },
    Copy {
        #[serde(with = "text")]
        from: PathBuf,
        #[serde(with = "text")]
        to: PathBuf,
    },
    Trash {
        #[serde(with = "text")]
        path: PathBuf,
    },
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mkdir { path } => write!(f, "new folder  {}", shown(path)),
            Self::Move { from, to } => {
                write!(f, "move        {}  ->  {}", shown(from), shown(to))
            }
            Self::Copy { from, to } => {
                write!(f, "copy        {}  ->  {}", shown(from), shown(to))
            }
            Self::Trash { path } => write!(f, "trash       {}", shown(path)),
        }
    }
}

/// What to do when something already has the new name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conflict {
    #[default]
    Stop,
    Skip,
    /// Adds a number to the new name.
    KeepBoth,
    /// Moves the existing file or folder to the trash first.
    Replace,
    /// Puts folders with the same name together, and keeps both files.
    Merge,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub on_conflict: Conflict,
    pub ops: Vec<Op>,
}

/// The exact steps a plan leads to. Applying them never makes new choices.
#[derive(Debug, Default)]
pub struct Prepared {
    pub title: String,
    pub steps: Vec<Op>,
    pub notes: Vec<Note>,
    pub problems: Vec<Problem>,
}

/// Something in the plan that turned out differently than asked.
#[derive(Debug)]
pub struct Note {
    /// The position in `Plan::ops`.
    pub op: usize,
    pub path: PathBuf,
    pub text: &'static str,
}

#[derive(Debug)]
pub struct Problem {
    /// The position in `Plan::ops`.
    pub op: usize,
    pub error: Error,
}

struct Draft<'a> {
    engine: &'a Engine,
    view: View,
    out: Prepared,
    op: usize,
    conflict: Conflict,
}

impl Engine {
    /// Works out every step of a plan against the disk. Changes nothing.
    pub fn prepare(&self, plan: &Plan) -> Prepared {
        let mut draft = Draft {
            engine: self,
            view: View::default(),
            out: Prepared {
                title: plan.title.clone(),
                ..Prepared::default()
            },
            op: 0,
            conflict: plan.on_conflict,
        };
        for (i, op) in plan.ops.iter().enumerate() {
            draft.op = i;
            if let Err(error) = draft.add(op, true) {
                draft.out.problems.push(Problem { op: i, error });
            }
        }
        draft.out
    }

    fn check_movable(&self, path: &Path) -> Result<(), Error> {
        let holds_protected = self.protected.iter().any(|p| inside(p, path));
        if holds_protected || inside(&self.history, path) {
            return Err(Error::new(path, Why::Protected));
        }
        Ok(())
    }
}

impl Draft<'_> {
    /// `asked` is false for what is inside a folder that is being merged.
    fn add(&mut self, op: &Op, asked: bool) -> Result<(), Error> {
        match op {
            Op::Mkdir { path } => {
                let path = self.view.resolve(path)?;
                if self.is_folder(&path)? {
                    self.note(&path, "already exists");
                    return Ok(());
                }
                self.make_parents(&path)?;
                self.make_folder(path)
            }
            Op::Trash { path } => {
                let (path, _) = self.source(path)?;
                self.trash(path)
            }
            Op::Move { from, to } => {
                let ((from, kind), to) = (self.source(from)?, self.view.resolve(to)?);
                if from == to {
                    self.note(&from, "is already there");
                    return Ok(());
                }
                self.engine.check_movable(&from)?;
                if let Some(names) = self.merging(&from, &to, kind, asked)? {
                    for name in names {
                        let (from, to) = (from.join(&name), to.join(name));
                        self.add(&Op::Move { from, to }, false)?;
                    }
                    return self.trash(from);
                }
                let Some(to) = self.target(&from, to, kind, true)? else {
                    return Ok(());
                };
                self.view.rename(&from, &to);
                self.out.steps.push(Op::Move { from, to });
                Ok(())
            }
            Op::Copy { from, to } => {
                let ((from, kind), to) = (self.source(from)?, self.view.resolve(to)?);
                if kind == Kind::Special {
                    return Err(Error::new(from, Why::Special));
                }
                if let Some(names) = self.merging(&from, &to, kind, asked)? {
                    for name in names {
                        let (from, to) = (from.join(&name), to.join(name));
                        self.add(&Op::Copy { from, to }, false)?;
                    }
                    return Ok(());
                }
                let Some(to) = self.target(&from, to, kind, false)? else {
                    return Ok(());
                };
                self.view.copy(&from, &to);
                self.out.steps.push(Op::Copy { from, to });
                Ok(())
            }
        }
    }

    /// What is in `from`, when it is a folder that goes into the one at `to`.
    fn merging(
        &mut self,
        from: &Path,
        to: &Path,
        kind: Kind,
        asked: bool,
    ) -> Result<Option<Vec<OsString>>, Error> {
        if self.conflict != Conflict::Merge
            || kind != Kind::Folder
            || inside(from, to)
            || inside(to, from)
            || (asked && self.view.changes_inside(from))
        {
            return Ok(None);
        }
        let there = self.view.find(to)?;
        if there.is_none_or(|found| found.kind != Kind::Folder) {
            return Ok(None);
        }
        let Some(now) = self.view.find(from)?.and_then(|found| found.now) else {
            return Ok(None);
        };
        let mut names = fs::read_dir(&now)
            .and_then(|all| {
                all.map(|e| Ok(e?.file_name()))
                    .collect::<io::Result<Vec<_>>>()
            })
            .map_err(|e| Error::io(from, e))?;
        names.sort();
        Ok(Some(names))
    }

    /// The path to use as the new one, or `None` to leave this item alone.
    fn target(
        &mut self,
        from: &Path,
        to: PathBuf,
        kind: Kind,
        moving: bool,
    ) -> Result<Option<PathBuf>, Error> {
        if to != from && inside(&to, from) {
            return Err(Error::new(from, Why::IntoItself));
        }
        self.make_parents(&to)?;
        check_name(&to)?;
        let only_case_changes = cfg!(windows) && moving && key(from) == key(&to);
        if only_case_changes || self.view.find(&to)?.is_none() {
            return Ok(Some(to));
        }
        match self.conflict {
            Conflict::Stop => Err(Error::new(to, Why::Exists)),
            Conflict::Skip => {
                self.note(from, "was skipped, because the new name is taken");
                Ok(None)
            }
            Conflict::KeepBoth | Conflict::Merge => {
                let name = to.file_name().unwrap_or_default();
                for n in 2.. {
                    let free = to.with_file_name(names::numbered(name, kind == Kind::Folder, n));
                    if self.view.find(&free)?.is_none() {
                        check_name(&free)?;
                        self.note(&free, "has a number, because the name was taken");
                        return Ok(Some(free));
                    }
                }
                unreachable!("a folder cannot hold every number")
            }
            Conflict::Replace => {
                let (taken, _) = self.source(&to)?;
                if from == taken {
                    return Err(Error::new(to, Why::Exists));
                }
                if inside(from, &taken) {
                    return Err(Error::new(to, Why::InsideReplaced));
                }
                self.trash(taken)?;
                Ok(Some(to))
            }
        }
    }

    fn trash(&mut self, path: PathBuf) -> Result<(), Error> {
        self.engine.check_movable(&path)?;
        self.view.remove(&path);
        self.out.steps.push(Op::Trash { path });
        Ok(())
    }

    fn make_parents(&mut self, path: &Path) -> Result<(), Error> {
        let parent = split(path).map_or(path, |(parent, _)| parent);
        if self.view.is_known_folder(parent) {
            return Ok(());
        }
        let mut missing = Vec::new();
        for folder in parent.ancestors() {
            if self.view.find(folder)?.is_none() {
                missing.push(folder.to_path_buf());
            } else if self.is_folder(folder)? {
                break;
            } else {
                return Err(Error::new(folder, Why::NotAFolder));
            }
        }
        for folder in missing.iter().rev() {
            check_name(folder)?;
        }
        for folder in missing.into_iter().rev() {
            self.make_folder(folder)?;
        }
        self.view.known_folder(parent);
        Ok(())
    }

    fn make_folder(&mut self, path: PathBuf) -> Result<(), Error> {
        check_name(&path)?;
        if self.view.find(&path)?.is_some() {
            return Err(Error::new(path, Why::Exists));
        }
        self.view.create(&path);
        self.out.steps.push(Op::Mkdir { path });
        Ok(())
    }

    /// The resolved path of an existing item, with its name as it is on the disk.
    fn source(&mut self, path: &Path) -> Result<(PathBuf, Kind), Error> {
        let path = self.view.resolve(path)?;
        match self.view.find(&path)? {
            None => Err(Error::new(path, Why::NotFound)),
            Some(found) => Ok(match found.now {
                Some(now) if !found.moved => (now, found.kind),
                _ => (path, found.kind),
            }),
        }
    }

    fn is_folder(&mut self, path: &Path) -> Result<bool, Error> {
        Ok(match self.view.find(path)? {
            None => false,
            Some(found) => match (found.kind, found.now) {
                // Writing through a link that the plan moves would end up somewhere not shown.
                (Kind::Link, Some(now)) => {
                    !found.moved && fs::metadata(now).is_ok_and(|m| m.is_dir())
                }
                (kind, _) => kind == Kind::Folder,
            },
        })
    }

    fn note(&mut self, path: &Path, text: &'static str) {
        self.out.notes.push(Note {
            op: self.op,
            path: path.to_path_buf(),
            text,
        });
    }
}

fn check_name(path: &Path) -> Result<(), Error> {
    match names::problem(split(path).map_or(path.as_os_str(), |(_, name)| name)) {
        Some(reason) => Err(Error::new(path, Why::BadName(reason))),
        None => Ok(()),
    }
}
