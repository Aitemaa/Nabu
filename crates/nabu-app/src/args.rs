use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use nabu_agent::Level;
use nabu_engine::Conflict;

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    /// Opens the window, at a folder or a file.
    Open(Option<PathBuf>),
    List {
        folder: PathBuf,
        all: bool,
        json: bool,
    },
    Mkdir(Vec<PathBuf>, Options),
    Move(Vec<PathBuf>, PathBuf, Options),
    Copy(Vec<PathBuf>, PathBuf, Options),
    Trash(Vec<PathBuf>, Options),
    /// `None` reads the plan from standard input.
    Apply(Option<PathBuf>, Options),
    History {
        json: bool,
    },
    Undo(Option<String>),
    /// Without a folder, shows what is shared.
    Share(Option<PathBuf>, Level),
    Unshare(PathBuf),
    Approve(Option<String>),
    Mcp,
    Tool {
        name: Option<String>,
        input: Option<String>,
        picture: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub dry_run: bool,
    pub yes: bool,
    pub conflict: Option<Conflict>,
}

pub fn parse(given: Vec<OsString>) -> Result<Command, String> {
    match given.first().and_then(|first| first.to_str()) {
        Some("--mcp") if given.len() == 1 => return Ok(Command::Mcp),
        Some("--mcp") => return Err("--mcp takes nothing else".into()),
        Some("--tool") => return tool(given),
        None if given.is_empty() => return Ok(Command::Open(None)),
        _ => {}
    }
    if let [path] = &given[..]
        && is_path(path)
    {
        return Ok(Command::Open(Some(path.into())));
    }
    let mut options = Options::default();
    let mut level = None;
    let (mut all, mut json, mut only_words) = (false, false, false);
    let mut flags = Vec::new();
    let mut words = Vec::new();
    let mut given = given.into_iter();
    while let Some(arg) = given.next() {
        let flag = arg.to_str().filter(|a| a.len() > 1 && a.starts_with('-'));
        let Some(flag) = flag.filter(|_| !only_words) else {
            words.push(arg);
            continue;
        };
        match flag {
            "--" => {
                only_words = true;
                continue;
            }
            "--help" | "-h" => return Ok(Command::Help),
            "--version" | "-V" => return Ok(Command::Version),
            "--all" | "-a" => all = true,
            "--json" => json = true,
            "--dry-run" => options.dry_run = true,
            "--yes" | "-y" => options.yes = true,
            "--conflict" => {
                let choice = given.next().unwrap_or_default();
                options.conflict = Some(match choice.to_str() {
                    Some("stop") => Conflict::Stop,
                    Some("skip") => Conflict::Skip,
                    Some("keep-both") => Conflict::KeepBoth,
                    Some("replace") => Conflict::Replace,
                    Some("merge") => Conflict::Merge,
                    _ => {
                        return Err(
                            "--conflict needs stop, skip, keep-both, replace or merge".into()
                        );
                    }
                });
            }
            "--level" => {
                let choice = given.next().unwrap_or_default();
                level = Some(match choice.to_str() {
                    Some("read") => Level::Read,
                    Some("ask") => Level::Ask,
                    Some("auto") => Level::Auto,
                    _ => return Err("--level needs read, ask or auto".into()),
                });
            }
            _ => return Err(format!("unknown option {flag}")),
        }
        flags.push(flag.to_string());
    }
    let mut words = words.into_iter();
    let name = words.next().ok_or("no command given")?;
    let name = name.to_string_lossy().into_owned();
    let allowed: &[&str] = match name.as_str() {
        "list" => &["--all", "-a", "--json"],
        "mkdir" | "trash" => &["--dry-run"],
        "move" | "copy" => &["--dry-run", "--conflict"],
        "apply" => &["--dry-run", "--conflict", "--yes", "-y"],
        "history" => &["--json"],
        "open" | "undo" | "unshare" | "approve" => &[],
        "share" => &["--level"],
        _ => return Err(format!("unknown command {name}")),
    };
    if let Some(flag) = flags.iter().find(|f| !allowed.contains(&f.as_str())) {
        return Err(format!("{flag} does not work with {name}"));
    }
    let mut paths: Vec<PathBuf> = words.map(PathBuf::from).collect();
    if paths.iter().any(|p| p.as_os_str().is_empty()) {
        return Err("a path is empty".into());
    }
    let most = match name.as_str() {
        "open" | "list" | "apply" | "undo" | "share" | "unshare" | "approve" => 1,
        "history" => 0,
        _ => usize::MAX,
    };
    if paths.len() > most {
        return Err(format!("too many arguments after {name}"));
    }
    Ok(match name.as_str() {
        "open" => Command::Open(paths.pop()),
        "list" => Command::List {
            folder: paths.pop().unwrap_or_else(|| ".".into()),
            all,
            json,
        },
        "history" => Command::History { json },
        "undo" => Command::Undo(paths.pop().map(|id| id.to_string_lossy().into_owned())),
        "share" if paths.is_empty() && level.is_some() => return Err("share needs a folder".into()),
        "share" => Command::Share(paths.pop(), level.unwrap_or(Level::Ask)),
        "unshare" => Command::Unshare(paths.pop().ok_or("unshare needs a folder")?),
        "approve" => Command::Approve(paths.pop().map(|id| id.to_string_lossy().into_owned())),
        "apply" => {
            let file = paths.pop().ok_or("apply needs a plan, or - to read it")?;
            Command::Apply((file.as_os_str() != "-").then_some(file), options)
        }
        "mkdir" | "trash" if paths.is_empty() => return Err(format!("{name} needs a path")),
        "mkdir" => Command::Mkdir(paths, options),
        "trash" => Command::Trash(paths, options),
        _ if paths.len() < 2 => return Err(format!("{name} needs an item and where it goes")),
        _ => {
            let to = paths.pop().unwrap_or_default();
            if name == "move" {
                Command::Move(paths, to, options)
            } else {
                Command::Copy(paths, to, options)
            }
        }
    })
}

/// Whether a lone argument is a place to open and not a misspelled command.
fn is_path(given: &OsStr) -> bool {
    let text = given.to_string_lossy();
    !text.starts_with('-')
        && (text.contains(std::path::is_separator) || text == "." || text == "..")
}

/// `--tool [name] [json | -] [-o picture.jpg]`
fn tool(given: Vec<OsString>) -> Result<Command, String> {
    let mut words = Vec::new();
    let mut picture = None;
    let mut given = given.into_iter().skip(1);
    while let Some(arg) = given.next() {
        if arg == "-o" {
            picture = Some(given.next().ok_or("-o needs a file")?.into());
        } else {
            words.push(arg.into_string().map_err(|_| "the input is not text")?);
        }
    }
    if words.len() > 2 {
        return Err("too many arguments after --tool".into());
    }
    let mut words = words.into_iter();
    Ok(Command::Tool {
        name: words.next(),
        input: words.next(),
        picture,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(line: &str) -> Result<Command, String> {
        parse(line.split_whitespace().map(OsString::from).collect())
    }

    #[test]
    fn commands() {
        let options = Options {
            dry_run: true,
            yes: false,
            conflict: Some(Conflict::KeepBoth),
        };
        assert_eq!(
            run("move a b c --dry-run --conflict keep-both"),
            Ok(Command::Move(
                vec!["a".into(), "b".into()],
                "c".into(),
                options
            ))
        );
        assert_eq!(
            run("trash -- -a"),
            Ok(Command::Trash(vec!["-a".into()], Options::default()))
        );
        assert_eq!(run("apply -"), Ok(Command::Apply(None, Options::default())));
        assert_eq!(run("undo"), Ok(Command::Undo(None)));
        assert_eq!(run(""), Ok(Command::Open(None)));
        assert_eq!(run("open"), Ok(Command::Open(None)));
        assert_eq!(run("open a"), Ok(Command::Open(Some("a".into()))));
        assert_eq!(run("./list"), Ok(Command::Open(Some("./list".into()))));
        assert_eq!(run(".."), Ok(Command::Open(Some("..".into()))));
        assert_eq!(run("share"), Ok(Command::Share(None, Level::Ask)));
        assert_eq!(
            run("share a --level auto"),
            Ok(Command::Share(Some("a".into()), Level::Auto))
        );
        assert_eq!(run("--mcp"), Ok(Command::Mcp));
        assert_eq!(
            run("--tool read {} -o a.jpg"),
            Ok(Command::Tool {
                name: Some("read".into()),
                input: Some("{}".into()),
                picture: Some("a.jpg".into()),
            })
        );
    }

    #[test]
    fn mistakes() {
        for line in [
            "fly",
            "open a b",
            "open --all",
            "./a ./b",
            "--",
            "move a",
            "trash",
            "list a b",
            "copy a b --conflict",
            "copy a b --conflict maybe",
            "trash a --yes",
            "history x",
            "list --force",
            "share --level auto",
            "share a --level all",
            "unshare",
            "approve a --yes",
            "--mcp now",
            "--tool a b c",
            "--tool read -o",
        ] {
            assert!(run(line).is_err(), "{line}");
        }
    }
}
