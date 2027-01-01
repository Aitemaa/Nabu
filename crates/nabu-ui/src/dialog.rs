use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use nabu_engine::{Conflict, Op, name_problem};

use crate::field::Field;
use crate::state::Access;
use crate::words::name_of;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Cancel,
    Create,
    Rename,
    Share,
    Solve(Conflict),
}

#[derive(Debug)]
pub enum Dialog {
    Message {
        title: String,
        text: Vec<String>,
    },
    Help,
    NewFolder {
        folder: PathBuf,
        name: Field,
    },
    Conflict {
        ops: Vec<Op>,
        /// What is there already.
        taken: Vec<PathBuf>,
        /// Whether all of them are folders that would get a folder.
        folders: bool,
    },
    Rename {
        items: Vec<PathBuf>,
        /// Those of them that are folders, which have no ending.
        folders: HashSet<PathBuf>,
        /// Names in the same folder that are not renamed.
        others: HashSet<OsString>,
        fields: [Field; 3],
        scroll: f32,
    },
    Share {
        folder: PathBuf,
        access: Option<Access>,
    },
}

pub const RENAME_FIELDS: [&str; 3] = ["Find", "Replace with", "New name"];

impl Dialog {
    pub fn rename(
        items: Vec<PathBuf>,
        folders: HashSet<PathBuf>,
        others: HashSet<OsString>,
    ) -> Self {
        Self::Rename {
            items,
            folders,
            others,
            fields: [Field::default(), Field::default(), Field::new("{name}")],
            scroll: 0.0,
        }
    }

    pub fn fields(&self) -> &[Field] {
        match self {
            Self::NewFolder { name, .. } => std::slice::from_ref(name),
            Self::Rename { fields, .. } => fields,
            _ => &[],
        }
    }

    pub fn field_mut(&mut self, at: usize) -> Option<&mut Field> {
        match self {
            Self::NewFolder { name, .. } => (at == 0).then_some(name),
            Self::Rename { fields, .. } => fields.get_mut(at),
            _ => None,
        }
    }

    /// The buttons from left to right. The last one is what Enter does.
    pub fn buttons(&self) -> Vec<(String, Answer)> {
        let button = |text: &str, answer| (text.to_string(), answer);
        match self {
            Self::Message { .. } | Self::Help => vec![button("Close", Answer::Cancel)],
            Self::NewFolder { .. } => vec![
                button("Cancel", Answer::Cancel),
                button("Create", Answer::Create),
            ],
            Self::Conflict { folders, .. } => {
                let mut all = vec![
                    button("Cancel", Answer::Cancel),
                    button("Skip", Answer::Solve(Conflict::Skip)),
                    button("Replace", Answer::Solve(Conflict::Replace)),
                ];
                all.push(button("Keep both", Answer::Solve(Conflict::KeepBoth)));
                if *folders {
                    all.push(button("Merge", Answer::Solve(Conflict::Merge)));
                }
                all
            }
            Self::Rename { .. } => {
                let n = self.renames().iter().filter(|r| r.changes()).count();
                vec![
                    button("Cancel", Answer::Cancel),
                    (format!("Rename {n}"), Answer::Rename),
                ]
            }
            Self::Share { .. } => vec![
                button("Cancel", Answer::Cancel),
                button("Save", Answer::Share),
            ],
        }
    }

    /// Why the last button does nothing yet. Empty when that is obvious.
    pub fn problem(&self) -> Option<String> {
        match self {
            Self::NewFolder { name, .. } => bad_name(name.text()).map(String::from),
            Self::Rename { .. } => {
                let all = self.renames();
                if let Some(bad) = all.iter().find(|r| r.problem.is_some()) {
                    return bad.problem.map(|p| format!("{} {p}", bad.new));
                }
                let changes = all.iter().any(Renaming::changes);
                (!changes).then(String::new)
            }
            _ => None,
        }
    }

    pub fn renames(&self) -> Vec<Renaming> {
        let Self::Rename {
            items,
            folders,
            others,
            fields: [find, with, pattern],
            ..
        } = self
        else {
            return Vec::new();
        };
        let digits = items.len().to_string().len();
        let mut all: Vec<Renaming> = items
            .iter()
            .enumerate()
            .map(|(i, from)| {
                let old = name_of(from);
                let (stem, ending) = stem_and_ending(&old, folders.contains(from));
                let stem = match find.text() {
                    "" => stem.to_string(),
                    find => stem.replace(find, with.text()),
                };
                let number = format!("{:0digits$}", i + 1);
                let new = pattern
                    .text()
                    .replace("{n}", &number)
                    .replace("{name}", &stem);
                let new = format!("{new}{ending}");
                Renaming {
                    from: from.clone(),
                    problem: bad_name(&new),
                    old,
                    new,
                }
            })
            .collect();
        let mut uses: HashMap<String, usize> = HashMap::new();
        for one in &all {
            *uses.entry(one.new.clone()).or_default() += 1;
        }
        let before: HashSet<String> = all.iter().map(|r| r.old.clone()).collect();
        for one in &mut all {
            let is_used = uses[&one.new] > 1
                || others.contains(&OsString::from(&one.new))
                || (one.changes() && before.contains(&one.new));
            if one.problem.is_none() && is_used {
                one.problem = Some("is used more than once");
            }
        }
        all
    }
}

#[derive(Debug)]
pub struct Renaming {
    pub from: PathBuf,
    pub old: String,
    pub new: String,
    pub problem: Option<&'static str>,
}

impl Renaming {
    pub fn changes(&self) -> bool {
        self.old != self.new
    }

    pub fn op(&self) -> Op {
        Op::Move {
            from: self.from.clone(),
            to: self.from.with_file_name(&self.new),
        }
    }
}

/// `photo.tar` and `.gz`. A name that starts with a dot has no ending.
pub fn stem_and_ending(name: &str, folder: bool) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && !folder => name.split_at(dot),
        _ => (name, ""),
    }
}

pub fn bad_name(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        return Some("needs a name");
    }
    if matches!(name, "." | "..") || name.contains('/') || (cfg!(windows) && name.contains('\\')) {
        return Some("is not a name");
    }
    name_problem(Path::new(name).as_os_str())
}
