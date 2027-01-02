//! The disk as it will look partway through a plan, without changing anything.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, FileType, Metadata};
use std::hash::{BuildHasherDefault, Hasher};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Why};
use crate::files;
use crate::text::{inside, split};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    File,
    Folder,
    Link,
    Special,
}

impl Kind {
    pub(crate) fn of(meta: &Metadata) -> Self {
        Self::of_type(meta.file_type())
    }

    fn of_type(kind: FileType) -> Self {
        if kind.is_symlink() {
            Self::Link
        } else if kind.is_dir() {
            Self::Folder
        } else if kind.is_file() {
            Self::File
        } else {
            Self::Special
        }
    }
}

enum Effect {
    Gone,
    NewFolder,
    From(PathBuf),
}

struct Change {
    at: usize,
    /// The change before this one with the same hash.
    previous: Option<usize>,
    key: OsString,
    effect: Effect,
}

pub struct Found {
    pub kind: Kind,
    /// Where it is on the disk right now, unless the plan creates it.
    pub now: Option<PathBuf>,
    /// Whether an earlier step of the plan brings it here.
    pub moved: bool,
}

#[derive(Default)]
pub struct View {
    changes: Vec<Change>,
    /// The last change for the hash of a key.
    last: HashMap<u64, usize, BuildHasherDefault<Hashed>>,
    count: usize,
    parents: HashMap<OsString, PathBuf>,
    folders: HashMap<OsString, Listing>,
    known: Option<PathBuf>,
    recent: Vec<Hashes>,
}

/// The hashes of a folder and the ones above it, because long plans ask for the same few.
struct Hashes {
    folder: PathBuf,
    key_length: usize,
    /// With how much of the path each one covers.
    above: Vec<(u64, usize)>,
}

/// What is in a folder, read once it was asked about often enough.
#[derive(Default)]
struct Listing {
    asked: usize,
    /// By their key, with the name on the disk when that is different.
    names: Option<HashMap<OsString, (Kind, Option<OsString>)>>,
}

impl Listing {
    const WORTH_IT: usize = 32;
    const MOST: usize = 200_000;

    fn read(folder: &Path) -> Option<HashMap<OsString, (Kind, Option<OsString>)>> {
        let mut names = HashMap::new();
        for entry in fs::read_dir(folder).ok()? {
            let entry = entry.ok()?;
            let kind = Kind::of_type(entry.file_type().ok()?);
            let name = entry.file_name();
            let key = key(Path::new(&name)).into_owned();
            let name = (name != key).then_some(name);
            // Some Windows folders tell upper and lower case apart.
            if names.insert(key, (kind, name)).is_some() || names.len() > Self::MOST {
                return None;
            }
        }
        Some(names)
    }

    /// Whether a name that is not listed cannot be another way to write one that is.
    fn is_sure(name: &OsStr) -> bool {
        let plain = |b: &u8| b.is_ascii_alphanumeric() || b" ._-()".contains(b);
        let name = name.as_encoded_bytes();
        cfg!(unix) || (name.iter().all(plain) && !matches!(name.last(), Some(b'.' | b' ')))
    }
}

impl View {
    pub fn create(&mut self, path: &Path) {
        self.add(path, Effect::NewFolder);
    }

    pub fn copy(&mut self, from: &Path, to: &Path) {
        self.add(to, Effect::From(from.to_path_buf()));
    }

    pub fn remove(&mut self, path: &Path) {
        self.add(path, Effect::Gone);
    }

    pub fn rename(&mut self, from: &Path, to: &Path) {
        self.add(from, Effect::Gone);
        self.count -= 1;
        self.add(to, Effect::From(from.to_path_buf()));
    }

    fn add(&mut self, path: &Path, effect: Effect) {
        self.count += 1;
        if self.known.as_ref().is_some_and(|k| inside(k, path)) {
            self.known = None;
        }
        let key = key(path).into_owned();
        let hash = self.hash(path).1;
        self.changes.push(Change {
            at: self.count,
            previous: self.last.insert(hash, self.changes.len()),
            effect,
            key,
        });
    }

    pub fn changes_inside(&self, folder: &Path) -> bool {
        let folder = key(folder);
        let folder = Path::new(&folder);
        self.changes
            .iter()
            .any(|change| inside(Path::new(&change.key), folder))
    }

    /// Whether `known_folder` was called for this path, and nothing happened to it since.
    pub fn is_known_folder(&self, path: &Path) -> bool {
        self.known
            .as_ref()
            .is_some_and(|k| k.as_os_str() == path.as_os_str())
    }

    pub fn known_folder(&mut self, path: &Path) {
        self.known = Some(path.to_path_buf());
    }

    pub fn find(&mut self, path: &Path) -> Result<Option<Found>, Error> {
        let mut path = Cow::Borrowed(path);
        let mut before = usize::MAX;
        loop {
            let (recent, own) = self.hash(&path);
            let whole = path.as_os_str().len();
            let mut latest: Option<(&Change, &Path)> = None;
            let above = self.recent[recent].above.iter().copied();
            for (hash, length) in above.chain([(own, whole)]) {
                let Some(mut next) = self.last.get(&hash) else {
                    continue;
                };
                let folder = start_of(&path, length);
                let key = key(folder);
                let change = loop {
                    let change = &self.changes[*next];
                    if change.at < before && *change.key == *key {
                        break Some(change);
                    }
                    match &change.previous {
                        Some(previous) => next = previous,
                        None => break None,
                    }
                };
                if let Some(change) = change
                    && latest.is_none_or(|(l, _)| change.rank() > l.rank())
                {
                    latest = Some((change, folder));
                }
            }
            let Some((change, folder)) = latest else {
                let moved = before != usize::MAX;
                let found = self.on_disk(path.into_owned())?;
                return Ok(found.map(|found| Found { moved, ..found }));
            };
            match &change.effect {
                Effect::Gone => return Ok(None),
                Effect::NewFolder => {
                    return Ok((folder.as_os_str().len() == whole).then_some(Found {
                        kind: Kind::Folder,
                        now: None,
                        moved: false,
                    }));
                }
                Effect::From(source) => {
                    let rest = path.strip_prefix(folder).unwrap_or(Path::new(""));
                    let moved = if rest.as_os_str().is_empty() {
                        source.clone()
                    } else {
                        source.join(rest)
                    };
                    before = change.at;
                    path = Cow::Owned(moved);
                }
            }
        }
    }

    /// Which of `recent` has the folders above `path`, and the hash of `path` itself.
    fn hash(&mut self, path: &Path) -> (usize, u64) {
        const MOST: usize = 4;
        let folder = split(path).map_or(path, |(folder, _)| folder);
        let known = |h: &Hashes| h.folder.as_os_str() == folder.as_os_str();
        let at = self.recent.iter().position(known).unwrap_or_else(|| {
            if self.recent.len() == MOST {
                self.recent.remove(0);
            }
            let above = folder.ancestors().map(|f| {
                let hash = add_bytes(SEED, key(f).as_encoded_bytes());
                (hash, f.as_os_str().len())
            });
            self.recent.push(Hashes {
                folder: folder.to_path_buf(),
                key_length: key(folder).len(),
                above: above.collect(),
            });
            self.recent.len() - 1
        });
        let recent = &self.recent[at];
        let key = key(path);
        let rest = &key.as_encoded_bytes()[recent.key_length..];
        (at, add_bytes(recent.above[0].0, rest))
    }

    fn on_disk(&mut self, path: PathBuf) -> Result<Option<Found>, Error> {
        if let Some((folder, name)) = split(&path) {
            if !self.folders.contains_key(folder.as_os_str()) {
                let folder = folder.as_os_str().to_os_string();
                self.folders.insert(folder, Listing::default());
            }
            if let Some(listing) = self.folders.get_mut(folder.as_os_str()) {
                listing.asked += 1;
                if listing.asked == Listing::WORTH_IT {
                    listing.names = Listing::read(folder);
                }
                if let Some(names) = &listing.names {
                    let key = key(Path::new(name));
                    if let Some((kind, real)) = names.get(&*key) {
                        let real = real.as_deref().unwrap_or(&key);
                        let now = if real == name {
                            path
                        } else {
                            folder.join(real)
                        };
                        return Ok(Some(Found {
                            kind: *kind,
                            now: Some(now),
                            moved: false,
                        }));
                    }
                    if Listing::is_sure(name) {
                        return Ok(None);
                    }
                }
            }
        }
        match fs::symlink_metadata(&path) {
            Ok(meta) => Ok(Some(Found {
                kind: Kind::of(&meta),
                now: Some(files::spelled(path)),
                moved: false,
            })),
            Err(e) if missing(&e) => Ok(None),
            Err(e) => Err(Error::io(path, e)),
        }
    }

    /// Resolves links in the folders above `path`, so one file has one path.
    pub fn resolve(&mut self, path: &Path) -> Result<PathBuf, Error> {
        let (parent, name) = match split(path) {
            _ if !path.is_absolute() => return Err(Error::new(path, Why::NotAbsolute)),
            Some(parts) => parts,
            _ if path.ends_with("..") => return Err(Error::new(path, Why::NotAbsolute)),
            _ => return Err(Error::new(path, Why::Protected)),
        };
        if let Some(real) = self.parents.get(parent.as_os_str()) {
            return Ok(real.join(name));
        }
        if parent.components().any(|c| c.as_os_str() == "..") {
            return Err(Error::new(path, Why::NotAbsolute));
        }
        let real = real_folder(parent)?;
        let out = real.join(name);
        self.parents.insert(parent.as_os_str().to_os_string(), real);
        Ok(out)
    }
}

impl Change {
    /// A rename makes two changes at once. What arrives counts more than what leaves.
    fn rank(&self) -> (usize, bool) {
        (self.at, matches!(self.effect, Effect::From(_)))
    }
}

/// Resolves links in the part of `path` that exists.
pub fn real_folder(path: &Path) -> Result<PathBuf, Error> {
    for folder in path.ancestors() {
        match files::canonical(folder) {
            Ok(real) => {
                let rest = path.strip_prefix(folder).unwrap_or(Path::new(""));
                return Ok(real.components().chain(rest.components()).collect());
            }
            Err(e) if missing(&e) => {}
            Err(e) => return Err(Error::io(folder, e)),
        }
    }
    Ok(path.to_path_buf())
}

fn missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// The same for every spelling of a path that means the same file. The key of a folder is the start
/// of the keys in it, which is why this goes one character at a time.
pub fn key(path: &Path) -> Cow<'_, OsStr> {
    if cfg!(windows) {
        let text = path.to_string_lossy();
        Cow::Owned(
            text.chars()
                .flat_map(char::to_lowercase)
                .collect::<String>()
                .into(),
        )
    } else {
        Cow::Borrowed(path.as_os_str())
    }
}

/// Passes on keys that are hashes already.
#[derive(Default)]
struct Hashed(u64);

impl Hasher for Hashed {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, _: &[u8]) {
        unreachable!("only used for u64")
    }

    fn write_u64(&mut self, hash: u64) {
        // The map looks at the highest bits too, and those of FNV are weak for short keys.
        self.0 = hash ^ hash.rotate_left(32);
    }
}

const SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// FNV-1a. It can go on from the hash of a folder.
fn add_bytes(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(unix)]
fn start_of(path: &Path, length: usize) -> &Path {
    use std::os::unix::ffi::OsStrExt;
    Path::new(OsStr::from_bytes(&path.as_os_str().as_bytes()[..length]))
}

#[cfg(windows)]
fn start_of(path: &Path, length: usize) -> &Path {
    let mut folders = path.ancestors();
    folders
        .find(|f| f.as_os_str().len() == length)
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_reach_everything_inside() {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        let at = |rest: &str| Path::new(root).join(rest);
        let kind = |view: &mut View, path: &str| view.find(&at(path)).unwrap().map(|f| f.kind);

        let mut view = View::default();
        view.create(&at("nabu-none"));
        assert_eq!(kind(&mut view, "nabu-none"), Some(Kind::Folder));
        assert_eq!(kind(&mut view, "nabu-none/x"), None);

        let real = if cfg!(windows) {
            "Windows/System32"
        } else {
            "usr/bin"
        };
        let top = real.split('/').next().unwrap();
        assert_eq!(kind(&mut view, real), Some(Kind::Folder));
        view.rename(&at(top), &at("nabu-none/moved"));
        assert_eq!(kind(&mut view, real), None);
        let moved = real.replacen(top, "nabu-none/moved", 1);
        assert_eq!(kind(&mut view, &moved), Some(Kind::Folder));
        view.remove(&at("nabu-none"));
        assert_eq!(kind(&mut view, &moved), None);
    }

    #[test]
    fn a_folder_that_was_read_at_once_gives_the_same_answers() {
        let root = tempfile::tempdir().unwrap();
        let at = |i: usize| root.path().join(format!("{i}"));
        for i in (0..100).step_by(2) {
            fs::write(at(i), "").unwrap();
        }
        let mut view = View::default();
        for i in 0..100 {
            assert_eq!(view.find(&at(i)).unwrap().is_some(), i % 2 == 0, "{i}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn case_does_not_matter() {
        let mut view = View::default();
        view.remove(Path::new(r"C:\WINDOWS"));
        assert!(
            view.find(Path::new(r"c:\windows\system32"))
                .unwrap()
                .is_none()
        );
    }
}
