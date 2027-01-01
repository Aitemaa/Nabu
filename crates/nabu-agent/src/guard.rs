//! The folders the user shares with agents, and what in them stays private.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use nabu_engine::{Folders, Op, inside, real_folder, shown};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Look only.
    Read,
    /// Changes wait for approval.
    Ask,
    /// Changes are made at once and can be undone.
    Auto,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Ask => "ask",
            Self::Auto => "auto",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Share {
    #[serde(with = "nabu_engine::text")]
    pub path: PathBuf,
    pub level: Level,
}

/// The list of shared folders in Nabu's settings.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Shares {
    pub folders: Vec<Share>,
}

impl Shares {
    pub fn load(folders: &Folders) -> Result<Self, String> {
        let problem =
            |e: &dyn ToString| format!("cannot read the shared folders: {}", e.to_string());
        match fs::read(folders.config.join("shares.json")) {
            Ok(text) => serde_json::from_slice(&text).map_err(|e| problem(&e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(problem(&e)),
        }
    }

    fn save(&self, folders: &Folders) -> Result<(), String> {
        let problem = |e: io::Error| format!("cannot store the shared folders: {e}");
        fs::create_dir_all(&folders.config).map_err(problem)?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let new = folders.config.join("shares.json.new");
        fs::write(&new, text).map_err(problem)?;
        fs::rename(&new, folders.config.join("shares.json")).map_err(problem)
    }

    /// Shares a folder, or changes the level of one that is shared. Returns its real path.
    pub fn add(folders: &Folders, folder: &Path, level: Level) -> Result<PathBuf, String> {
        let path = real_folder(folder).map_err(|e| e.to_string())?;
        if !path.is_dir() {
            return Err(format!("{} is not a folder", shown(&path)));
        }
        if path.parent().is_none() {
            return Err("a whole drive cannot be shared".into());
        }
        if own(folders).iter().any(|own| inside(&path, own)) {
            return Err("Nabu's own folders cannot be shared".into());
        }
        let mut shares = Self::load(folders)?;
        shares.folders.retain(|s| s.path != path);
        shares.folders.push(Share {
            path: path.clone(),
            level,
        });
        shares.folders.sort_by(|a, b| a.path.cmp(&b.path));
        shares.save(folders)?;
        Ok(path)
    }

    pub fn remove(folders: &Folders, folder: &Path) -> Result<PathBuf, String> {
        let real = real_folder(folder).map_err(|e| e.to_string())?;
        let mut shares = Self::load(folders)?;
        let before = shares.folders.len();
        shares
            .folders
            .retain(|s| s.path != real && s.path != folder);
        if shares.folders.len() == before {
            return Err(format!("{} is not shared", shown(&real)));
        }
        shares.save(folders)?;
        Ok(real)
    }
}

fn own(folders: &Folders) -> Vec<PathBuf> {
    [&folders.config, &folders.state, &folders.trash]
        .map(|f| real_folder(f).unwrap_or_else(|_| f.clone()))
        .into()
}

/// Decides what agents can reach. Every path from an agent goes through here.
#[derive(Debug)]
pub struct Guard {
    pub shares: Vec<Share>,
    own: Vec<PathBuf>,
}

impl Guard {
    pub fn load(folders: &Folders) -> Result<Self, String> {
        Ok(Self {
            shares: Shares::load(folders)?.folders,
            own: own(folders),
        })
    }

    /// Where a file or folder really is, with every link followed, when agents can look at it.
    pub fn look(&self, path: &Path) -> Result<PathBuf, String> {
        let (item, _) = self.item(path)?;
        let real = real_folder(&item).map_err(|e| e.to_string())?;
        if real != item {
            let leaves = |_| format!("{} is a link to something that is not shared", shown(path));
            self.level(&real).map_err(leaves)?;
        }
        match fs::symlink_metadata(&real) {
            Ok(_) => Ok(real),
            Err(_) => Err(format!("{} was not found", shown(path))),
        }
    }

    /// The real path of an item and what agents can do there. A link counts as itself.
    fn item(&self, path: &Path) -> Result<(PathBuf, Level), String> {
        let dots = path.components().any(|c| c == Component::ParentDir);
        if !path.is_absolute() || dots {
            return Err(format!("{} is not a full path", shown(path)));
        }
        let real = match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => real_folder(parent).map(|p| p.join(name)),
            _ => Ok(path.to_path_buf()),
        };
        let real = real.map_err(|_| not_shared(path))?;
        let level = self.level(&real).map_err(|private| {
            if private {
                let path = shown(path);
                format!("{path} is hidden or looks like a secret, so agents cannot use it")
            } else {
                not_shared(path)
            }
        })?;
        Ok((real, level))
    }

    /// The level of the closest shared folder. The error says whether it is private in one.
    fn level(&self, real: &Path) -> Result<Level, bool> {
        let share = self
            .shares
            .iter()
            .filter(|s| inside(real, &s.path))
            .max_by_key(|s| s.path.as_os_str().len())
            .ok_or(false)?;
        let mut path = share.path.clone();
        for part in real.strip_prefix(&share.path).map_err(|_| false)? {
            path.push(part);
            if self.is_private(&path, part) {
                return Err(true);
            }
        }
        if self.own.iter().any(|own| inside(real, own)) {
            return Err(true);
        }
        Ok(share.level)
    }

    /// Whether an item in a folder that agents can see stays hidden from them.
    pub fn is_private(&self, path: &Path, name: &OsStr) -> bool {
        is_secret(name) || hidden_on_disk(path) || self.own.iter().any(|own| own == path)
    }

    /// The lowest level among everything that the steps change.
    pub fn level_for(&self, steps: &[Op]) -> Result<Level, String> {
        let mut lowest = Level::Auto;
        for step in steps {
            let (away, other) = match step {
                Op::Mkdir { path } => (None, path),
                Op::Move { from, to } => (Some(from), to),
                Op::Copy { from, to } => {
                    self.item(from)?;
                    (None, to)
                }
                Op::Trash { path } => (Some(path), path),
            };
            if let Some(path) = away {
                let (real, level) = self.item(path)?;
                lowest = lowest.min(level);
                let holds = |folder: &PathBuf| inside(folder, &real);
                if self.shares.iter().any(|s| holds(&s.path)) || self.own.iter().any(holds) {
                    let path = shown(path);
                    return Err(format!(
                        "{path} is or holds a shared folder, so it has to stay"
                    ));
                }
            }
            lowest = lowest.min(self.item(other)?.1);
        }
        if lowest == Level::Read {
            return Err("this needs changes in a folder that is shared for reading only".into());
        }
        Ok(lowest)
    }
}

fn not_shared(path: &Path) -> String {
    format!(
        "{} is not in a shared folder. The user can share one with: nabu share <folder>",
        shown(path)
    )
}

/// Dot files, keys and password stores.
fn is_secret(name: &OsStr) -> bool {
    const NAMES: [&str; 8] = [
        "_netrc",
        "cookies.sqlite",
        "credentials.json",
        "key3.db",
        "key4.db",
        "login data",
        "logins.json",
        "wallet.dat",
    ];
    const ENDS: [&str; 11] = [
        ".env",
        ".jks",
        ".kdb",
        ".kdbx",
        ".key",
        ".keystore",
        ".p12",
        ".pem",
        ".pfx",
        ".ppk",
        ".tfstate",
    ];
    const STARTS: [&str; 5] = [".", "id_dsa", "id_ecdsa", "id_ed25519", "id_rsa"];
    let name = name.to_string_lossy().to_lowercase();
    // Windows ignores dots and spaces at the end, and opens parts of a file with a colon.
    let name = name.trim_end_matches(['.', ' ']);
    STARTS.iter().any(|start| name.starts_with(start))
        || ENDS.iter().any(|end| name.ends_with(end))
        || NAMES.contains(&name)
        || (cfg!(windows) && name.contains(':'))
}

#[cfg(unix)]
fn hidden_on_disk(_: &Path) -> bool {
    false
}

#[cfg(windows)]
fn hidden_on_disk(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 2;
    fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & HIDDEN != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn setup(shares: &[(&str, Level)]) -> (TempDir, PathBuf, Guard) {
        let temp = tempfile::tempdir().unwrap();
        let root = real_folder(temp.path()).unwrap();
        let folders = Folders {
            home: root.clone(),
            config: root.join("in/config"),
            state: root.join("state"),
            trash: root.join("trash"),
        };
        for folder in ["in/sub/.git", "in/config", "in/closed", "out", "state"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in ["in/a", "in/sub/b", "in/sub/.env", "in/server.pem", "out/c"] {
            fs::write(root.join(file), file).unwrap();
        }
        for (path, level) in shares {
            Shares::add(&folders, &root.join(path), *level).unwrap();
        }
        let guard = Guard::load(&folders).unwrap();
        (temp, root, guard)
    }

    #[test]
    fn looking() {
        let (_temp, root, guard) = setup(&[("in", Level::Read)]);
        for path in ["in", "in/a", "in/sub", "in/sub/b"] {
            assert!(guard.look(&root.join(path)).is_ok(), "{path}");
        }
        for path in [
            "",
            "out",
            "out/c",
            "in/../out/c",
            "in/sub/.env",
            "in/sub/.git",
            "in/server.pem",
            "in/config",
            "in/config/shares.json",
            "in/none",
        ] {
            assert!(guard.look(&root.join(path)).is_err(), "{path}");
        }
        assert!(guard.look(Path::new("in/a")).is_err());
        let missing = |path: &str| guard.look(&root.join(path)).unwrap_err();
        assert_eq!(missing("out/c").replace("/c", "/d"), missing("out/d"));
    }

    #[cfg(unix)]
    #[test]
    fn links_do_not_lead_out() {
        use std::os::unix::fs::symlink;
        let (_temp, root, guard) = setup(&[("in", Level::Auto)]);
        symlink(root.join("out"), root.join("in/way out")).unwrap();
        symlink(root.join("out/c"), root.join("in/file")).unwrap();
        symlink(root.join("in/server.pem"), root.join("in/plain")).unwrap();
        symlink(root.join("in/a"), root.join("in/fine")).unwrap();
        for path in ["in/way out", "in/way out/c", "in/file", "in/plain"] {
            assert!(guard.look(&root.join(path)).is_err(), "{path}");
        }
        assert_eq!(guard.look(&root.join("in/fine")), Ok(root.join("in/a")));
        let step = |path: &str| Op::Trash {
            path: root.join(path),
        };
        assert!(guard.level_for(&[step("in/way out/c")]).is_err());
        assert!(guard.level_for(&[step("in/way out")]).is_ok());
    }

    #[test]
    fn changing() {
        let (_temp, root, guard) = setup(&[
            ("in", Level::Auto),
            ("in/sub", Level::Ask),
            ("in/closed", Level::Read),
        ]);
        let mv = |from: &str, to: &str| {
            let (from, to) = (root.join(from), root.join(to));
            guard.level_for(&[Op::Move { from, to }]).ok()
        };
        let cp = |from: &str, to: &str| {
            let (from, to) = (root.join(from), root.join(to));
            guard.level_for(&[Op::Copy { from, to }]).ok()
        };
        assert_eq!(mv("in/a", "in/b"), Some(Level::Auto));
        assert_eq!(mv("in/a", "in/new/b"), Some(Level::Auto));
        assert_eq!(mv("in/a", "in/sub/a"), Some(Level::Ask));
        assert_eq!(mv("in/sub/b", "in/b"), Some(Level::Ask));
        assert_eq!(cp("in/closed/x", "in/x"), Some(Level::Auto));
        for (from, to) in [
            ("in/closed/x", "in/x"),
            ("in/a", "in/closed/a"),
            ("in/a", "out/a"),
            ("out/c", "in/c"),
            ("in/a", "in/.bashrc"),
            ("in/sub/.env", "in/env.txt"),
            ("in/a", "in/config/shares.json"),
            ("in/config", "in/other"),
            ("in/sub", "in/other"),
            ("in", "in2"),
        ] {
            assert_eq!(mv(from, to), None, "{from} {to}");
        }
        assert_eq!(cp("out/c", "in/c"), None);
        assert_eq!(cp("in/a", "in/closed/a"), None);
    }

    #[test]
    fn secrets() {
        for name in [
            ".ssh",
            "id_rsa",
            "ID_ED25519.pub",
            "prod.env",
            "x.PEM",
            "x.key. ",
        ] {
            assert!(is_secret(name.as_ref()), "{name}");
        }
        for name in ["photo.jpg", "environment", "keys.txt", "Cookies"] {
            assert!(!is_secret(name.as_ref()), "{name}");
        }
    }

    #[test]
    fn what_cannot_be_shared() {
        let (_temp, root, _) = setup(&[]);
        let folders = Folders {
            home: root.clone(),
            config: root.join("in/config"),
            state: root.join("state"),
            trash: root.join("trash"),
        };
        let add = |path: PathBuf| Shares::add(&folders, &path, Level::Ask);
        assert!(add(root.join("in/config")).is_err());
        assert!(add(root.join("in/a")).is_err());
        assert!(add(root.ancestors().last().unwrap().to_path_buf()).is_err());
        assert!(add(root.join("in")).is_ok());
        assert!(Shares::remove(&folders, &root.join("in")).is_ok());
        assert!(Shares::remove(&folders, &root.join("in")).is_err());
    }
}
