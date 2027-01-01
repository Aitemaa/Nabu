//! File changes that are planned first, never overwrite, and can be undone.

mod apply;
mod error;
mod files;
mod history;
mod list;
mod names;
mod plan;
pub mod text;
mod trash;
mod view;

use std::env;
use std::path::PathBuf;

pub use apply::{Progress, Report, Undone};
pub use error::{Error, Why};
pub use files::spelled;
pub use history::Flush;
pub use history::{Batch, State, StepState};
pub use list::{Entry, list};
pub use names::{compare, problem as name_problem};
pub use plan::{Conflict, Note, Op, Plan, Prepared, Problem};
pub use text::{inside, printable, shown, split};
pub use view::{Kind, real_folder};

/// Plans, applies and undoes changes, and remembers them in `history`.
pub struct Engine {
    history: PathBuf,
    /// The trash folder in the home folder. Windows has its own and ignores this.
    home_trash: PathBuf,
    /// Folders that cannot be moved or trashed, and neither can any folder they are in.
    protected: Vec<PathBuf>,
}

impl Engine {
    pub fn new(history: PathBuf, home_trash: PathBuf, protected: Vec<PathBuf>) -> Self {
        let real = |path: PathBuf| view::real_folder(&path).unwrap_or(path);
        Self {
            history: real(history),
            home_trash: real(home_trash),
            protected: protected.into_iter().map(real).collect(),
        }
    }

    pub fn from_env() -> Result<Self, String> {
        Ok(Self::of(&Folders::from_env()?))
    }

    pub fn of(folders: &Folders) -> Self {
        let mut protected = vec![folders.home.clone(), folders.config.clone()];
        if cfg!(windows) {
            let system = [
                "SystemRoot",
                "ProgramFiles",
                "ProgramFiles(x86)",
                "ProgramData",
            ];
            protected.extend(system.iter().filter_map(env::var_os).map(PathBuf::from));
        } else {
            let system = ["/usr", "/etc", "/var", "/boot", "/bin", "/lib", "/opt"];
            protected.extend(system.map(PathBuf::from));
            protected.push(folders.trash.clone());
        }
        Self::new(
            folders.state.join("history"),
            folders.trash.clone(),
            protected,
        )
    }
}

/// Where this user's files are.
#[derive(Clone, Debug)]
pub struct Folders {
    pub home: PathBuf,
    /// Nabu's settings.
    pub config: PathBuf,
    /// Nabu's history and the proposals of agents.
    pub state: PathBuf,
    pub trash: PathBuf,
}

impl Folders {
    pub fn from_env() -> Result<Self, String> {
        let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .filter(|h| h.is_absolute())
            .ok_or("the home folder is unknown")?;
        let folder = |key: &str, default: &str| {
            env::var_os(key)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(default))
        };
        let (config, state) = if cfg!(windows) {
            (
                folder("APPDATA", "AppData/Roaming"),
                folder("LOCALAPPDATA", "AppData/Local"),
            )
        } else {
            (
                folder("XDG_CONFIG_HOME", ".config"),
                folder("XDG_STATE_HOME", ".local/state"),
            )
        };
        Ok(Self {
            config: config.join("nabu"),
            state: state.join("nabu"),
            trash: folder("XDG_DATA_HOME", ".local/share").join("Trash"),
            home,
        })
    }
}
