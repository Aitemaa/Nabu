mod args;
mod commands;
mod flush;
mod interrupt;
mod wildcards;
mod window;

use std::process::ExitCode;

use args::Command;

const HELP: &str = "\
Nabu Files: a file manager for people and agents

nabu [folder or file]                   open the window. The path needs a slash, or use nabu open
nabu open [folder or file]

nabu list [folder] [--all] [--json]     what is in a folder
nabu mkdir <folder>...                  create folders
nabu move <item>... <to>                move or rename. End <to> with / for a folder
nabu copy <item>... <to>
nabu trash <item>...                    move to the trash
nabu apply <plan.json | ->              run a plan, after asking
nabu history [--json]                   earlier changes
nabu undo [id]                          put back the last change, or a given one

nabu share [folder] [--level <level>]   let AI agents use a folder, or show what is shared
nabu unshare <folder>
nabu approve [id]                       look at what an agent proposed, and decide
nabu --mcp                              serve agents over MCP
nabu --tool [name] [json | -]           run one of the agent tools, or show them all

  --dry-run             only show the steps
  --conflict <choice>   when a name is taken: stop (default), skip, keep-both, replace or merge
  --yes                 apply without asking
  --level <level>       read, ask (default, changes wait for approval) or auto
  -o <file.jpg>         where --tool read puts the preview of a picture
  --help, --version

Nothing is overwritten or deleted for good. Replaced files go to the trash.
Exit codes: 0 done, 1 failed, 2 nothing to do, 64 wrong usage";

fn main() -> ExitCode {
    let given: Vec<_> = std::env::args_os().skip(1).collect();
    let command = match args::parse(given) {
        Ok(Command::Help) => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            println!("nabu {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(command) => command,
        Err(text) => {
            eprintln!("nabu: {text}\nTry nabu --help");
            return ExitCode::from(64);
        }
    };
    commands::run(command).unwrap_or_else(|text| {
        eprintln!("nabu: {text}");
        ExitCode::FAILURE
    })
}
