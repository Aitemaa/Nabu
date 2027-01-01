use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use nabu_engine::{Op, StepState};

use crate::words::{name_of, tidy};

/// The most steps of a past batch that are written out.
const MOST_PAST: usize = 500;

/// Changes that an agent proposed and that wait for the user.
#[derive(Clone, Debug)]
pub struct Proposal {
    pub id: String,
    pub at: u64,
    pub who: String,
    pub title: String,
    pub steps: Vec<Op>,
    /// Whether these steps were done and would be put back.
    pub is_undo: bool,
}

/// The page with proposals, or the one with earlier changes.
#[derive(Debug, Default)]
pub struct Log {
    pub open: HashSet<String>,
    /// Steps the user left out, for each proposal.
    pub left_out: HashMap<String, HashSet<usize>>,
    pub cursor: Spot,
    pub scroll: f32,
    pub reveal: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spot {
    pub entry: usize,
    pub step: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Head(usize),
    /// The folder that the next steps end in.
    Group(String),
    Step(Spot),
    More(usize),
    Space,
}

impl Line {
    pub const fn height(&self) -> f32 {
        match self {
            Self::Head(_) => 56.0,
            Self::Group(_) => 30.0,
            Self::Step(_) | Self::More(_) => 26.0,
            Self::Space => 12.0,
        }
    }

    pub fn spot(&self) -> Option<Spot> {
        match self {
            Self::Head(entry) => Some(Spot {
                entry: *entry,
                step: None,
            }),
            Self::Step(spot) => Some(*spot),
            _ => None,
        }
    }
}

/// Writes out steps grouped by the folder they end in.
pub fn steps<'a>(
    entry: usize,
    all: impl ExactSizeIterator<Item = &'a Op>,
    home: &Path,
    most: Option<usize>,
    out: &mut Vec<Line>,
) {
    let total = all.len();
    let most = most.unwrap_or(total);
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    let mut known: HashMap<Option<&Path>, usize> = HashMap::new();
    for (i, op) in all.enumerate().take(most) {
        let folder = match op {
            Op::Trash { .. } => None,
            Op::Mkdir { path } => path.parent(),
            Op::Move { to, .. } | Op::Copy { to, .. } => to.parent(),
        };
        let group = *known.entry(folder).or_insert_with(|| {
            let name = folder.map_or("Trash".to_string(), |f| tidy(f, home));
            groups.push((name, Vec::new()));
            groups.len() - 1
        });
        groups[group].1.push(i);
    }
    for (name, steps) in groups {
        out.push(Line::Group(name));
        out.extend(steps.into_iter().map(|step| {
            Line::Step(Spot {
                entry,
                step: Some(step),
            })
        }));
    }
    if total > most {
        out.push(Line::More(total - most));
    }
    out.push(Line::Space);
}

pub fn past_steps(entry: usize, all: &[(Op, StepState)], home: &Path, out: &mut Vec<Line>) {
    let ops = all.iter().map(|(op, _)| op);
    steps(entry, ops, home, Some(MOST_PAST), out);
}

/// The two halves of a step: what it is about, and what becomes of it.
pub fn in_words(op: &Op, home: &Path) -> (String, String) {
    let from_folder = |path: &PathBuf| path.parent().map_or_else(String::new, |p| tidy(p, home));
    match op {
        Op::Mkdir { path } => (name_of(path), "new folder".to_string()),
        Op::Trash { path } => (name_of(path), format!("from {}", from_folder(path))),
        Op::Move { from, to } if from.parent() == to.parent() => {
            (name_of(to), format!("was {}", name_of(from)))
        }
        Op::Move { from, to } | Op::Copy { from, to } => {
            let verb = if matches!(op, Op::Copy { .. }) {
                "copy from"
            } else {
                "from"
            };
            let mut how = format!("{verb} {}", from_folder(from));
            if from.file_name() != to.file_name() {
                how = format!("was {}, {how}", name_of(from));
            }
            (name_of(to), how)
        }
    }
}

/// The steps that cannot happen without the one at `out`, and itself.
pub fn needing(steps: &[Op], out: usize) -> Vec<usize> {
    let mut gone = vec![out];
    for (i, step) in steps.iter().enumerate().skip(out + 1) {
        if gone.iter().any(|g| needs(step, &steps[*g])) {
            gone.push(i);
        }
    }
    gone
}

/// The steps that the one at `wanted` cannot happen without, and itself.
pub fn needed(steps: &[Op], wanted: usize) -> Vec<usize> {
    let mut all = vec![wanted];
    for i in (0..wanted).rev() {
        if all.iter().any(|a| needs(&steps[*a], &steps[i])) {
            all.push(i);
        }
    }
    all
}

fn needs(later: &Op, earlier: &Op) -> bool {
    let (uses, target) = match later {
        Op::Mkdir { path } => (None, Some(path)),
        Op::Trash { path } => (Some(path), None),
        Op::Move { from, to } | Op::Copy { from, to } => (Some(from), Some(to)),
    };
    let made = match earlier {
        Op::Mkdir { path } => Some(path),
        Op::Move { to, .. } | Op::Copy { to, .. } => Some(to),
        Op::Trash { .. } => None,
    };
    let freed = match earlier {
        Op::Trash { path } | Op::Move { from: path, .. } => Some(path),
        _ => None,
    };
    let touches = |path: Option<&PathBuf>, of: Option<&PathBuf>| {
        path.zip(of).is_some_and(|(path, of)| path.starts_with(of))
    };
    touches(uses, made) || touches(target, made) || touches(target, freed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Vec<Op> {
        let moved = |from: &str, to: &str| Op::Move {
            from: from.into(),
            to: to.into(),
        };
        vec![
            Op::Mkdir {
                path: "/d/2026".into(),
            },
            moved("/d/a.pdf", "/d/2026/a.pdf"),
            Op::Trash {
                path: "/d/old/b".into(),
            },
            moved("/d/b", "/d/old/b"),
            moved("/d/c", "/d/old/c"),
        ]
    }

    #[test]
    fn leaving_out_a_step_takes_what_needs_it() {
        assert_eq!(needing(&plan(), 0), [0, 1]);
        assert_eq!(needing(&plan(), 2), [2, 3]);
        assert_eq!(needing(&plan(), 4), [4]);
        assert_eq!(needed(&plan(), 1), [1, 0]);
        assert_eq!(needed(&plan(), 3), [3, 2]);
    }

    #[test]
    fn steps_are_grouped_by_where_they_end() {
        let mut lines = Vec::new();
        let plan = plan();
        steps(0, plan.iter(), Path::new("/d"), None, &mut lines);
        let groups: Vec<&str> = lines
            .iter()
            .filter_map(|l| match l {
                Line::Group(name) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        let sep = std::path::MAIN_SEPARATOR;
        let expected = ["~", &format!("~{sep}2026"), "Trash", &format!("~{sep}old")];
        assert_eq!(groups, expected);
    }
}
