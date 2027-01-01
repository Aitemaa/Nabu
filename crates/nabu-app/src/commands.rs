use std::borrow::Cow;
use std::fs;
use std::io::{self, BufWriter, IsTerminal, Read, Write};
use std::ops::ControlFlow;
use std::path::{Component, Path, PathBuf, absolute};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use nabu_agent::{Guard, Level, Proposal, Proposals, Shares, State as Answer, What};
use nabu_engine::{
    Batch, Engine, Entry, Folders, Kind, Op, Plan, Prepared, Progress, State, StepState, list,
    printable, shown, split,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::args::{Command, Options};
use crate::{flush, interrupt, wildcards, window};

const WHO: &str = "you";
const NOTHING: u8 = 2;

type Outcome = Result<ExitCode, String>;

pub fn run(command: Command) -> Outcome {
    match command {
        Command::Help | Command::Version => Ok(ExitCode::SUCCESS),
        Command::Open(at) => window::run(at.as_deref()).map(|()| ExitCode::SUCCESS),
        Command::List { folder, all, json } => show_folder(&folder, all, json),
        Command::History { json } => show_history(json),
        Command::Undo(id) => undo(id),
        Command::Mkdir(paths, options) => {
            let ops = each(paths, |path| Op::Mkdir { path })?;
            change(ops, options)
        }
        Command::Trash(paths, options) => {
            let ops = each(chosen(paths, None)?, |path| Op::Trash { path })?;
            change(ops, options)
        }
        Command::Move(items, to, options) => change(
            pairs(items, &to, |from, to| Op::Move { from, to })?,
            options,
        ),
        Command::Copy(items, to, options) => change(
            pairs(items, &to, |from, to| Op::Copy { from, to })?,
            options,
        ),
        Command::Apply(file, options) => {
            let from_input = file.is_none();
            let mut plan = read_plan(file.as_deref())?;
            plan.on_conflict = options.conflict.unwrap_or(plan.on_conflict);
            execute(&plan, options, !options.yes, from_input)
        }
        Command::Share(Some(folder), level) => share(&folder, level),
        Command::Share(None, _) => show_shares(),
        Command::Unshare(folder) => {
            let folder = Here::find()?.full(&folder)?;
            let path = Shares::remove(&Folders::from_env()?, &folder)?;
            println!("Agents can no longer use {}", shown(&path));
            Ok(ExitCode::SUCCESS)
        }
        Command::Approve(id) => approve(id),
        Command::Mcp => nabu_agent::serve().map(|()| ExitCode::SUCCESS),
        Command::Tool {
            name,
            input,
            picture,
        } => {
            interrupt::listen();
            let (name, input) = (name.as_deref(), input.as_deref());
            nabu_agent::run_tool(name, input, picture.as_deref(), &mut |_, _| go_on())?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn change(ops: Vec<Op>, options: Options) -> Outcome {
    let plan = Plan {
        title: String::new(),
        on_conflict: options.conflict.unwrap_or_default(),
        ops,
    };
    execute(&plan, options, false, false)
}

fn execute(plan: &Plan, options: Options, ask: bool, input_used: bool) -> Outcome {
    let engine = Engine::from_env()?;
    let prepared = engine.prepare(plan);
    if ask || options.dry_run {
        preview(&prepared);
    } else {
        explain(&prepared);
    }
    if !prepared.problems.is_empty() {
        return Err("the plan has problems, so nothing was changed".into());
    }
    if prepared.steps.is_empty() {
        println!("Nothing to do.");
        return Ok(NOTHING.into());
    }
    if options.dry_run {
        return Ok(ExitCode::SUCCESS);
    }
    if ask {
        if input_used || !io::stdin().is_terminal() {
            return Err("add --yes to apply this plan without a question".into());
        }
        if !confirm()? {
            println!("Nothing was changed.");
            return Ok(NOTHING.into());
        }
    }
    let steps = prepared.steps.len();
    let report = engine
        .apply(prepared, WHO, &mut progress())
        .map_err(|e| e.to_string())?;
    clear_progress();
    flush::later(&report.flush);
    for warning in &report.warnings {
        eprintln!("nabu: {}", printable(warning));
    }
    if let Some(error) = report.failed {
        if report.done == 0 {
            return Err(format!("{error}\nNothing was changed."));
        }
        return Err(format!(
            "{error}\n{} of {} done. To put back: nabu undo {}",
            report.done,
            count(steps, "change"),
            report.id
        ));
    }
    println!(
        "{} done. To put back: nabu undo {}",
        count(steps, "change"),
        report.id
    );
    Ok(ExitCode::SUCCESS)
}

fn undo(id: Option<String>) -> Outcome {
    let engine = Engine::from_env()?;
    let id = match id {
        Some(id) => id,
        None => {
            let mut batches = engine.history().map_err(|e| e.to_string())?;
            match batches.find(Batch::can_undo) {
                Some(batch) => batch.id,
                None => {
                    println!("Nothing to undo.");
                    return Ok(NOTHING.into());
                }
            }
        }
    };
    let undone = engine
        .undo(&id, &mut progress())
        .map_err(|e| e.to_string())?;
    clear_progress();
    flush::later(&undone.flush);
    if undone.left.is_empty() {
        if undone.done == 0 {
            println!("{id} was already put back.");
            return Ok(NOTHING.into());
        }
        println!("{} put back.", count(undone.done, "change"));
        return Ok(ExitCode::SUCCESS);
    }
    for error in &undone.left {
        eprintln!("nabu: {error}");
    }
    Err(format!(
        "{} put back and {} left as it is",
        count(undone.done, "change"),
        undone.left.len()
    ))
}

fn share(folder: &Path, level: Level) -> Outcome {
    let folder = Here::find()?.full(folder)?;
    let path = Shares::add(&Folders::from_env()?, &folder, level)?;
    println!("Agents can now {} in {}", can(level), shown(&path));
    println!("What they read goes to the company that runs their AI model.");
    println!("Hidden files, keys and passwords stay private.");
    Ok(ExitCode::SUCCESS)
}

fn show_shares() -> Outcome {
    let shares = Shares::load(&Folders::from_env()?)?;
    if shares.folders.is_empty() {
        println!("Agents cannot use any folder. Share one with: nabu share <folder>");
    }
    for share in shares.folders {
        println!("{:<5} {}", share.level.name(), shown(&share.path));
    }
    Ok(ExitCode::SUCCESS)
}

fn can(level: Level) -> &'static str {
    match level {
        Level::Read => "look at files",
        Level::Ask => "look at files and propose changes that you approve",
        Level::Auto => "look at files and make changes that can be undone",
    }
}

fn approve(id: Option<String>) -> Outcome {
    let folders = Folders::from_env()?;
    let proposals = Proposals::new(&folders);
    let mut waiting = proposals.waiting()?;
    let (id, proposal) = match id {
        Some(id) => {
            let proposal = proposals.get(&id)?;
            if proposal.state != Answer::Waiting {
                return Err(format!("{id} was already decided"));
            }
            (id, proposal)
        }
        None if waiting.len() > 1 => {
            for (id, proposal) in &waiting {
                println!("{id}  {:>8}  {}", ago(proposal.at), summary(proposal));
            }
            println!("Look at one with: nabu approve <id>");
            return Ok(ExitCode::SUCCESS);
        }
        None => match waiting.pop() {
            Some(only) => only,
            None => {
                println!("No agent is waiting for an answer.");
                return Ok(NOTHING.into());
            }
        },
    };
    println!("{}", summary(&proposal));
    for step in proposal.what.steps() {
        println!("  {step}");
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("proposals can only be approved in a terminal".into());
    }
    if !confirm()? {
        proposals.decline(&id)?;
        println!("Nothing was changed.");
        return Ok(NOTHING.into());
    }
    let guard = Guard::load(&folders)?;
    let answer = proposals.approve(&id, &[], &Engine::of(&folders), &guard, &mut progress())?;
    clear_progress();
    let done = match answer {
        Answer::Done(done) => done,
        Answer::Failed(text) => return Err(text),
        _ => return Err("the proposal was not applied".into()),
    };
    for problem in &done.problems {
        eprintln!("nabu: {}", printable(problem));
    }
    let changes = count(done.done, "change");
    if matches!(proposal.what, What::Undo { .. }) {
        println!("{changes} put back.");
    } else {
        println!("{changes} done. To put back: nabu undo {}", done.batch);
    }
    if done.problems.is_empty() {
        Ok(ExitCode::SUCCESS)
    } else {
        Ok(ExitCode::FAILURE)
    }
}

fn summary(proposal: &Proposal) -> String {
    let what = match proposal.what {
        What::Change { .. } => "wants to make",
        What::Undo { .. } => "wants to put back",
    };
    let changes = count(proposal.what.steps().len(), "change");
    let title = printable(proposal.what.title());
    format!("{} {what} {changes}: {title}", printable(&proposal.who))
}

fn preview(prepared: &Prepared) {
    if !prepared.title.is_empty() {
        println!("{}", printable(&prepared.title));
    }
    for step in &prepared.steps {
        println!("  {step}");
    }
    explain(prepared);
}

fn explain(prepared: &Prepared) {
    for note in &prepared.notes {
        println!("  note: {} {}", shown(&note.path), note.text);
    }
    for problem in &prepared.problems {
        eprintln!("  problem in {}: {}", problem.op + 1, problem.error);
    }
}

fn confirm() -> Result<bool, String> {
    print!("Apply? [y/N] ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .map_err(|e| format!("cannot read the answer: {e}"))?;
    Ok(matches!(line.trim().to_lowercase().as_str(), "y" | "yes"))
}

fn progress() -> impl FnMut(Progress) -> ControlFlow<()> {
    interrupt::listen();
    let terminal = io::stderr().is_terminal();
    let mut last = None;
    move |p| {
        let percent = p.bytes.saturating_mul(100).checked_div(p.total);
        if let Some(percent) = percent.filter(|_| terminal && p.total > 64 << 20)
            && last != Some((p.step, percent))
        {
            last = Some((p.step, percent));
            eprint!("\r\x1b[K{} of {}: {percent}%", p.step + 1, p.steps);
        }
        go_on()
    }
}

fn go_on() -> ControlFlow<()> {
    if interrupt::pressed() {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(())
    }
}

fn clear_progress() {
    if io::stderr().is_terminal() {
        eprint!("\r\x1b[K");
    }
}

fn read_plan(file: Option<&Path>) -> Result<Plan, String> {
    let text = match file {
        Some(file) => fs::read_to_string(file),
        None => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text).map(|_| text)
        }
    };
    let text = text.map_err(|e| format!("cannot read the plan: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("this is not a plan: {e}"))
}

fn each(paths: Vec<PathBuf>, op: impl Fn(PathBuf) -> Op) -> Result<Vec<Op>, String> {
    let here = Here::find()?;
    paths.iter().map(|p| here.full(p).map(&op)).collect()
}

fn chosen(items: Vec<PathBuf>, to: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    if cfg!(windows) {
        wildcards::expand(items, to)
    } else {
        Ok(items)
    }
}

fn pairs(
    items: Vec<PathBuf>,
    to: &Path,
    op: impl Fn(PathBuf, PathBuf) -> Op,
) -> Result<Vec<Op>, String> {
    let here = Here::find()?;
    let items = chosen(items, Some(to))?;
    let ends_with_slash = to.to_string_lossy().ends_with(std::path::is_separator);
    let into = items.len() > 1 || ends_with_slash || to.is_dir();
    let to = here.full(to)?;
    items
        .iter()
        .map(|item| {
            let from = here.full(item)?;
            let to = match split(&from) {
                Some((_, name)) if into => to.join(name),
                _ => to.clone(),
            };
            Ok(op(from, to))
        })
        .collect()
}

/// Whether there is nothing to resolve, such as `..` or a double slash.
fn is_plain(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    let bytes = bytes.strip_prefix(b"/").unwrap_or(bytes);
    cfg!(unix)
        && bytes
            .split(|b| *b == b'/')
            .all(|part| !matches!(part, b"" | b"." | b".."))
}

/// The folder that short paths start from.
struct Here(PathBuf);

impl Here {
    fn find() -> Result<Self, String> {
        let here = std::env::current_dir();
        here.map(Self)
            .map_err(|e| format!("the current folder is unknown: {e}"))
    }

    /// The full path, with `..` resolved on the disk.
    fn full(&self, path: &Path) -> Result<PathBuf, String> {
        if is_plain(path) {
            return Ok(self.0.join(path));
        }
        let problem = |e: io::Error| format!("{}: {e}", shown(path));
        let full = absolute(path).map_err(problem)?;
        if !full.components().any(|c| c == Component::ParentDir) {
            return Ok(full.components().collect());
        }
        match (full.parent(), full.file_name()) {
            (Some(parent), Some(name)) => Ok(fs::canonicalize(parent).map_err(problem)?.join(name)),
            _ => fs::canonicalize(&full).map_err(problem),
        }
    }
}

fn show_folder(folder: &Path, all: bool, as_json: bool) -> Outcome {
    let mut entries = list(folder).map_err(|e| e.to_string())?;
    entries.retain(|e| all || !e.hidden);
    let mut out = BufWriter::with_capacity(1 << 16, io::stdout().lock());
    if as_json {
        let full = Here::find()?.full(folder)?;
        let listing = Listing {
            folder: full.to_string_lossy(),
            entries: entries.iter().map(Row::new).collect(),
        };
        let _ = serde_json::to_writer_pretty(&mut out, &listing);
        let _ = writeln!(out).and_then(|()| out.flush());
        return Ok(ExitCode::SUCCESS);
    }
    for entry in &entries {
        let size = if entry.kind == Kind::File {
            human(entry.size)
        } else {
            String::new()
        };
        let mark = if entry.folder { "/" } else { "" };
        let name = printable(&entry.name.to_string_lossy());
        if writeln!(out, "{size:>9}  {name}{mark}").is_err() {
            break;
        }
    }
    let _ = out.flush();
    Ok(ExitCode::SUCCESS)
}

#[derive(Serialize)]
struct Listing<'a> {
    folder: Cow<'a, str>,
    entries: Vec<Row<'a>>,
}

#[derive(Serialize)]
struct Row<'a> {
    name: Cow<'a, str>,
    kind: Kind,
    folder: bool,
    size: u64,
    modified: Option<u64>,
    hidden: bool,
    /// The real name is not valid text, so `name` cannot be used to find the file.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    lossy_name: bool,
}

impl<'a> Row<'a> {
    fn new(entry: &'a Entry) -> Self {
        Self {
            name: entry.name.to_string_lossy(),
            kind: entry.kind,
            folder: entry.folder,
            size: entry.size,
            modified: entry.modified,
            hidden: entry.hidden,
            lossy_name: entry.name.to_str().is_none(),
        }
    }
}

fn show_history(as_json: bool) -> Outcome {
    let engine = Engine::from_env()?;
    let batches = engine.history().map_err(|e| e.to_string())?;
    if as_json {
        let batches: Vec<Value> = batches.map(|b| batch_json(&b)).collect();
        return print_json(&json!({"batches": batches}));
    }
    let mut out = io::stdout().lock();
    for batch in batches {
        let title = match (batch.title.as_str(), batch.steps.first()) {
            ("", Some((op, _))) => op.to_string(),
            (title, _) => printable(title),
        };
        let line = writeln!(
            out,
            "{}  {:>8}  {:<14} {:<10} {:>11}  {title}",
            batch.id,
            ago(batch.at),
            state(batch.state()),
            printable(&batch.who),
            count(batch.steps.len(), "change"),
        );
        if line.is_err() {
            break;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn batch_json(batch: &Batch) -> Value {
    let steps: Vec<Value> = batch
        .steps
        .iter()
        .map(|(op, state)| {
            let mut step = json!(op);
            let (state, error) = match state {
                StepState::Waiting => ("not run", None),
                StepState::Interrupted => ("interrupted", None),
                StepState::Done => ("done", None),
                StepState::Failed(error) => ("failed", Some(error)),
                StepState::Undone => ("undone", None),
            };
            step["state"] = state.into();
            if let Some(error) = error {
                step["error"] = error.as_str().into();
            }
            step
        })
        .collect();
    json!({
        "id": batch.id,
        "at": batch.at,
        "who": batch.who,
        "title": batch.title,
        "state": state(batch.state()),
        "can_undo": batch.can_undo(),
        "steps": steps,
    })
}

fn state(state: State) -> &'static str {
    match state {
        State::Done => "done",
        State::Partial => "partly done",
        State::Failed => "failed",
        State::Undone => "undone",
        State::PartlyUndone => "partly undone",
    }
}

fn print_json(value: &Value) -> Outcome {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let _ = writeln!(io::stdout(), "{text}");
    Ok(ExitCode::SUCCESS)
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1023.95 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    let digits = usize::from(unit > 0);
    format!("{size:.digits$} {}", UNITS[unit])
}

fn ago(at: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let passed = now.map_or(0, |d| d.as_secs()).saturating_sub(at);
    match passed {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", passed / 60),
        3600..86400 => format!("{}h ago", passed / 3600),
        _ => format!("{}d ago", passed / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        let shown = [0, 1023, 1024, 1_048_575, 5 << 30].map(human);
        assert_eq!(shown, ["0 B", "1023 B", "1.0 KiB", "1.0 MiB", "5.0 GiB"]);
    }
}
