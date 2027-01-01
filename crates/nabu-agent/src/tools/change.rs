use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use nabu_engine::{
    Batch, Op, Plan, Prepared, Progress, StepState, inside, printable, real_folder, shown, split,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Agent, Reply};
use crate::Watch;
use crate::guard::{Guard, Level};
use crate::proposals::{self, Outcome, State, What, backwards};

const MOST_OPS: usize = 20_000;
const MOST_STEPS_SHOWN: usize = 50;
const MOST_QUESTION_LINES: usize = 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Propose {
    title: String,
    #[serde(default)]
    on_conflict: nabu_engine::Conflict,
    ops: Vec<Op>,
    #[serde(default)]
    only_preview: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Undo {
    batch: Option<String>,
}

impl Agent {
    pub(super) fn propose(
        &self,
        guard: &Guard,
        ask: Propose,
        watch: Watch,
    ) -> Result<Reply, String> {
        if ask.ops.len() > MOST_OPS {
            return Err(format!("that is more than {MOST_OPS} operations"));
        }
        // Checked before looking at the disk, so that errors say nothing about other folders.
        guard.level_for(&ask.ops)?;
        let title: String = printable(ask.title.trim()).chars().take(100).collect();
        let prepared = self.engine.prepare(&Plan {
            title: title.clone(),
            on_conflict: ask.on_conflict,
            ops: ask.ops,
        });
        if !prepared.problems.is_empty() {
            return Err(problems(&prepared));
        }
        let level = guard.level_for(&prepared.steps)?;
        let mut data = json!({});
        if !prepared.notes.is_empty() {
            let notes = prepared.notes.iter().take(MOST_STEPS_SHOWN);
            let notes: Vec<_> = notes
                .map(|n| format!("{} {}", n.path.to_string_lossy(), n.text))
                .collect();
            data["notes"] = notes.into();
        }
        if prepared.steps.is_empty() {
            data["status"] = "nothing_to_do".into();
            return Ok(data.into());
        }
        if ask.only_preview {
            data["status"] = "preview".into();
            data["needs_approval"] = (level == Level::Ask).into();
            add_steps(&mut data, &prepared.steps);
            return Ok(data.into());
        }
        if level == Level::Auto {
            let done = proposals::apply(&self.engine, prepared, &self.who, &mut steps(watch))?;
            return Ok(report(data, &done, "applied").into());
        }
        let steps = prepared.steps;
        self.ask(What::Change { title, steps })
    }

    fn ask(&self, what: What) -> Result<Reply, String> {
        let home = real_folder(&self.folders.home).map_err(|e| e.to_string())?;
        let id = self.proposals.add(&self.who, what.clone())?;
        let question = question(&what, &id, &home);
        Ok(Reply::Ask { id, question })
    }

    /// Puts the user's answer to a question into action.
    pub fn answer(&self, id: &str, approved: bool, watch: Watch) -> Result<Reply, String> {
        if approved {
            let guard = Guard::load(&self.folders)?;
            self.proposals
                .approve(id, &[], &self.engine, &guard, &mut steps(watch))?;
        } else {
            self.proposals.decline(id)?;
        }
        self.status(id)
    }

    pub(super) fn check(&self, ask: &Check) -> Result<Reply, String> {
        self.status(&ask.id)
    }

    fn status(&self, id: &str) -> Result<Reply, String> {
        let proposal = self.proposals.get(id)?;
        let undo = matches!(proposal.what, What::Undo { .. });
        let data = match proposal.state {
            State::Waiting => return self.waiting(id),
            State::Running => json!({
                "status": "running",
                "next": "If this stays, Nabu was stopped. The user can look at: nabu history",
            }),
            State::Done(done) => report(json!({}), &done, if undo { "undone" } else { "applied" }),
            State::Declined => json!({
                "status": "declined",
                "next": "The user said no, so nothing was changed. Ask what they want instead.",
            }),
            State::Failed(text) => return Err(text),
        };
        Ok(data.into())
    }

    /// What to tell an agent while the user has not decided.
    pub fn waiting(&self, id: &str) -> Result<Reply, String> {
        let proposal = self.proposals.get(id)?;
        let mut data = json!({
            "status": "waiting",
            "id": id,
            "next": format!(
                "Nothing was changed yet. Ask the user to look at Proposals in Nabu, or to run \
                 `nabu approve {id}` in a terminal, then call check_proposal."
            ),
        });
        add_steps(&mut data, proposal.what.steps());
        Ok(data.into())
    }

    pub(super) fn undo(&self, guard: &Guard, ask: &Undo, watch: Watch) -> Result<Reply, String> {
        let mut batches = self.engine.history().map_err(|e| e.to_string())?;
        let batch = batches
            .find(|b| match &ask.batch {
                Some(id) => b.id == *id,
                None => by_agent(b) && b.can_undo(),
            })
            .filter(by_agent)
            .ok_or("there is no such batch that an agent made")?;
        if !batch.can_undo() {
            return Ok(json!({"status": "already_undone", "batch": batch.id}).into());
        }
        let steps: Vec<Op> = batch
            .steps
            .into_iter()
            .filter(|(_, state)| matches!(state, StepState::Done | StepState::Interrupted))
            .map(|(op, _)| op)
            .collect();
        if guard.level_for(&backwards(&steps))? == Level::Auto {
            let done = proposals::undo(&self.engine, &batch.id, &mut self::steps(watch))?;
            return Ok(report(json!({}), &done, "undone").into());
        }
        self.ask(What::Undo {
            batch: batch.id,
            title: batch.title,
            steps,
        })
    }
}

fn by_agent(batch: &Batch) -> bool {
    batch.who.starts_with("agent")
}

fn steps(watch: Watch) -> impl FnMut(Progress) -> ControlFlow<()> {
    move |p| {
        let part = p.bytes as f64 / p.total.max(1) as f64;
        watch(p.step as f64 + part.min(1.0), Some(p.steps as f64))
    }
}

fn report(mut data: Value, done: &Outcome, status: &str) -> Value {
    data["status"] = status.into();
    data["batch"] = done.batch.clone().into();
    data["changes"] = done.done.into();
    if !done.problems.is_empty() {
        data["status"] = format!("partly_{status}").into();
        data["problems"] = done.problems.clone().into();
    }
    if done.left_out > 0 {
        data["left_out"] = done.left_out.into();
        data["next"] =
            "The user took some of the steps out. Look at the folder before going on.".into();
    }
    data
}

fn problems(prepared: &Prepared) -> String {
    let all = &prepared.problems;
    let mut text = String::from("Nothing was changed, because the plan has problems:");
    for problem in all.iter().take(20) {
        text += &format!("\nops[{}]: {}", problem.op, problem.error);
    }
    if all.len() > 20 {
        text += &format!("\nand {} more", all.len() - 20);
    }
    text
}

fn add_steps(data: &mut Value, steps: &[Op]) {
    data["changes"] = steps.len().into();
    data["steps"] = json!(&steps[..steps.len().min(MOST_STEPS_SHOWN)]);
    if steps.len() > MOST_STEPS_SHOWN {
        data["steps_left_out"] = (steps.len() - MOST_STEPS_SHOWN).into();
    }
}

/// Agent apps may show only the first lines, so the totals and the place come first. `None` when
/// the steps are too many to list, even by folder.
fn question(what: &What, id: &str, home: &Path) -> Option<String> {
    let steps = what.steps();
    let place = common_folder(steps);
    let back = match what {
        What::Change { .. } => "",
        What::Undo { .. } => "undo: ",
    };
    let mut text = format!("{back}{} in {}\n", totals(steps), from_home(&place, home));
    if !what.title().is_empty() {
        text += &format!("The agent calls it \"{}\"\n", printable(what.title()));
    }
    text += &format!("To see every step first: nabu approve {id}\n");
    if steps.len() <= MOST_QUESTION_LINES {
        for step in steps {
            text += &format!("\n{}", line(step, &place));
        }
        return Some(text);
    }
    let groups = groups(steps);
    if groups.len() > MOST_QUESTION_LINES {
        return None;
    }
    for group in groups {
        text += &format!("\n{}", group.line(&place));
    }
    Some(text)
}

/// For example "trash 2, move 10, create 1 folder".
fn totals(steps: &[Op]) -> String {
    let count = |kind: fn(&Op) -> bool| steps.iter().filter(|s| kind(s)).count();
    let folders = count(|s| matches!(s, Op::Mkdir { .. }));
    let parts = [
        ("trash", count(|s| matches!(s, Op::Trash { .. })), ""),
        ("move", count(|s| matches!(s, Op::Move { .. })), ""),
        ("copy", count(|s| matches!(s, Op::Copy { .. })), ""),
        (
            "create",
            folders,
            if folders == 1 { " folder" } else { " folders" },
        ),
    ];
    let parts = parts.iter().filter(|(_, count, _)| *count > 0);
    let parts: Vec<_> = parts
        .map(|(verb, n, what)| format!("{verb} {n}{what}"))
        .collect();
    parts.join(", ")
}

/// The deepest folder that holds everything the steps name.
fn common_folder(steps: &[Op]) -> PathBuf {
    let mut common: Option<PathBuf> = None;
    for step in steps {
        let (first, second) = match step {
            Op::Mkdir { path } | Op::Trash { path } => (path, None),
            Op::Move { from, to } | Op::Copy { from, to } => (from, Some(to)),
        };
        for path in [Some(first), second].into_iter().flatten() {
            let folder = split(path).map_or(path.as_path(), |(folder, _)| folder);
            match &mut common {
                None => common = Some(folder.to_path_buf()),
                Some(common) => while !inside(folder, common) && common.pop() {},
            }
        }
    }
    common.unwrap_or_default()
}

fn from_home(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => shown(&Path::new("~").join(rest)),
        Err(_) => shown(path),
    }
}

fn below(path: &Path, place: &Path) -> String {
    match path.strip_prefix(place) {
        Ok(rest) if rest.as_os_str().is_empty() => "this folder".into(),
        Ok(rest) => shown(rest),
        Err(_) => shown(path),
    }
}

fn line(step: &Op, place: &Path) -> String {
    let below = |path| below(path, place);
    match step {
        Op::Mkdir { path } => format!("create {}", below(path)),
        Op::Move { from, to } => format!("move {} → {}", below(from), below(to)),
        Op::Copy { from, to } => format!("copy {} → {}", below(from), below(to)),
        Op::Trash { path } => format!("trash {}", below(path)),
    }
}

struct Group<'a> {
    verb: &'static str,
    from: &'a Path,
    to: Option<&'a Path>,
    names: Vec<String>,
    count: usize,
    renamed: usize,
}

fn groups(steps: &[Op]) -> Vec<Group<'_>> {
    let mut groups: Vec<Group> = Vec::new();
    for step in steps {
        let (verb, path, to) = match step {
            Op::Mkdir { path } => ("create", path, None),
            Op::Move { from, to } => ("move", from, Some(to)),
            Op::Copy { from, to } => ("copy", from, Some(to)),
            Op::Trash { path } => ("trash", path, None),
        };
        let parts = |path| split(path).unwrap_or((path, path.as_os_str()));
        let (from, name) = parts(path);
        let target = to.map(|to| parts(to));
        let key = (verb, from, target.map(|(folder, _)| folder));
        let at = match groups.iter().rposition(|g| (g.verb, g.from, g.to) == key) {
            Some(at) => at,
            None if groups.len() > MOST_QUESTION_LINES => return groups,
            None => {
                groups.push(Group {
                    verb,
                    from,
                    to: key.2,
                    names: Vec::new(),
                    count: 0,
                    renamed: 0,
                });
                groups.len() - 1
            }
        };
        let group = &mut groups[at];
        group.count += 1;
        group.renamed += usize::from(target.is_some_and(|(_, new)| new != name));
        if group.names.len() < 3 {
            group.names.push(printable(&name.to_string_lossy()));
        }
    }
    groups
}

impl Group<'_> {
    fn line(&self, place: &Path) -> String {
        let mut text = format!(
            "{} {} in {}",
            self.verb,
            self.count,
            below(self.from, place)
        );
        if let Some(to) = self.to {
            text += &format!(" → {}", below(to, place));
        }
        text += &format!(" ({}", self.names.join(", "));
        if self.count > self.names.len() {
            text += ", …";
        }
        if self.renamed > 0 {
            text += &format!("; {} get a new name", self.renamed);
        }
        text + ")"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(title: &str, steps: Vec<Op>) -> Option<String> {
        let title = title.into();
        let text = question(&What::Change { title, steps }, "k3f9", Path::new("/home/k"));
        text.map(|text| text.replace('\\', "/"))
    }

    fn moves(count: usize, to: impl Fn(usize) -> String) -> Vec<Op> {
        let op = |i| Op::Move {
            from: format!("/home/k/in/{i}.jpg").into(),
            to: to(i).into(),
        };
        (0..count).map(op).collect()
    }

    #[test]
    fn the_first_line_says_it_all() {
        let mut steps = moves(2, |i| format!("/home/k/out/{i}.jpg"));
        steps.push(Op::Trash {
            path: "/home/k/in/old".into(),
        });
        let text = ask("Sort\n\u{202e}x", steps).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(
            lines,
            [
                "trash 1, move 2 in ~",
                "The agent calls it \"Sort\u{fffd}\u{fffd}x\"",
                "To see every step first: nabu approve k3f9",
                "",
                "move in/0.jpg → out/0.jpg",
                "move in/1.jpg → out/1.jpg",
                "trash in/old",
            ]
        );
    }

    #[test]
    fn long_plans_are_grouped() {
        let steps = moves(500, |i| match i {
            0 => "/home/k/in/new/other.jpg".into(),
            _ => format!("/home/k/in/new/{i}.jpg"),
        });
        let text = ask("", steps).unwrap();
        assert!(text.starts_with("move 500 in ~/in\n"), "{text}");
        let line = "move 500 in this folder → new (0.jpg, 1.jpg, 2.jpg, …; 1 get a new name)";
        assert!(text.ends_with(line), "{text}");
        assert_eq!(ask("", moves(500, |i| format!("/out/{i}/x"))), None);
        let text = ask("", moves(1, |_| "/mnt/x".into())).unwrap();
        assert!(text.starts_with("move 1 in /\n"), "{text}");
    }
}
