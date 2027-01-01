//! Single changes on the disk. None of them replaces an existing file.

use std::fs::{self, File, Metadata};
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

#[cfg(unix)]
use std::{os::fd::OwnedFd, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Why};
#[cfg(unix)]
use crate::text::{inside, split};
use crate::view::Kind;

/// From this many files on, Windows copies them at the same time. On Linux that is slower.
const FEWEST_TOGETHER: usize = 16;

/// Called with the bytes copied so far and the total. `Break` cancels.
pub type Watch<'a> = &'a mut dyn FnMut(u64, u64) -> ControlFlow<()>;
type Step<'a> = &'a mut dyn FnMut(u64) -> ControlFlow<()>;

/// The files in a copy, to notice later that it was edited. Folder times are left out, because
/// undoing later steps changes them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    items: usize,
    size: u64,
    /// Nanoseconds since 1970 of the file that changed last.
    modified: u64,
}

impl Stamp {
    pub fn of(path: &Path) -> Option<Self> {
        let mut stamp = Self::default();
        for item in scan(path).ok()? {
            stamp.add(item.kind, &item.meta);
        }
        Some(stamp)
    }

    fn add(&mut self, kind: Kind, meta: &Metadata) {
        self.items += 1;
        if kind == Kind::Folder {
            return;
        }
        if kind == Kind::File {
            self.size += meta.len();
        }
        let modified = meta.modified().ok();
        let since = modified.and_then(|m| m.duration_since(UNIX_EPOCH).ok());
        let nanos = u64::try_from(since.unwrap_or_default().as_nanos()).unwrap_or(0);
        self.modified = self.modified.max(nanos);
    }
}

struct Item {
    /// Empty for the copied file or folder itself.
    rest: PathBuf,
    kind: Kind,
    meta: Metadata,
}

impl Item {
    fn under(&self, root: &Path) -> PathBuf {
        if self.rest.as_os_str().is_empty() {
            root.to_path_buf()
        } else {
            root.join(&self.rest)
        }
    }
}

enum Copied {
    /// What was made, and the original as it was when it was copied.
    Done(Box<(Metadata, Metadata)>),
    Cancelled,
    Changed,
}

/// Makes changes, and keeps the folders it works in open.
#[derive(Default)]
pub struct Disk {
    #[cfg(unix)]
    folders: Vec<(PathBuf, Arc<OwnedFd>)>,
}

impl Disk {
    /// Moves `from` to `to`, also to another drive. Returns what is left to tell the user.
    pub fn relocate(
        &mut self,
        from: &Path,
        to: &Path,
        watch: Watch,
    ) -> Result<Option<String>, Error> {
        match self.rename_new(from, to) {
            Ok(()) => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(Error::new(to, Why::Exists));
            }
            Err(e) => return Err(Error::io(from, e)),
        }
        let (items, _) = self.copy_checked(from, to, watch)?;
        sync(to).map_err(|e| Error::io(to, e))?;
        self.forget(from);
        for item in items.iter().rev() {
            let path = item.under(from);
            let gone = match item.kind {
                Kind::Folder => remove_folder(&path).map_err(|e| Error::io(&path, e)),
                Kind::File if !unchanged(&path, &item.meta) => Err(Error::new(&path, Why::Changed)),
                _ => remove_file(&path).map_err(|e| Error::io(&path, e)),
            };
            if let Err(left) = gone {
                return Ok(Some(format!(
                    "everything was copied, but some of the original is still there: {left}"
                )));
            }
        }
        Ok(None)
    }

    pub fn copy(&mut self, from: &Path, to: &Path, watch: Watch) -> Result<Stamp, Error> {
        self.copy_checked(from, to, watch).map(|(_, stamp)| stamp)
    }

    /// Copies next to `to` first, so `to` only ever appears complete.
    fn copy_checked(
        &mut self,
        from: &Path,
        to: &Path,
        watch: Watch,
    ) -> Result<(Vec<Item>, Stamp), Error> {
        let folder = to.parent().unwrap_or(to);
        let meta = fs::symlink_metadata(from).map_err(|e| Error::io(from, e))?;
        if meta.is_dir() {
            let real = canonical(folder).map_err(|e| Error::io(folder, e))?;
            if real.starts_with(real_item(from)?) {
                return Err(Error::new(from, Why::IntoItself));
            }
        }
        if fs::symlink_metadata(to).is_ok() {
            return Err(Error::new(to, Why::Exists));
        }
        let mut items = scan(from)?;
        let part = folder.join(part_name());
        let copied = self
            .copy_items(from, &part, &mut items, watch)
            .and_then(|stamp| {
                self.rename_new(&part, to).map_err(|e| Error::io(to, e))?;
                Ok(stamp)
            });
        match copied {
            Ok(stamp) => Ok((items, stamp)),
            Err(error) => {
                self.forget(&part);
                let _ = if part.is_dir() && !part.is_symlink() {
                    fs::remove_dir_all(&part)
                } else {
                    fs::remove_file(&part)
                };
                Err(error)
            }
        }
    }

    /// Notices when the original changes, because then the copy could be a mix of old and new.
    fn copy_items(
        &mut self,
        from: &Path,
        to: &Path,
        items: &mut [Item],
        watch: Watch,
    ) -> Result<Stamp, Error> {
        let size = |i: &Item| {
            if i.kind == Kind::File {
                i.meta.len()
            } else {
                0
            }
        };
        let total = items.iter().map(size).sum();
        let mut done = 0;
        let mut stamp = Stamp::default();
        let files = items.iter().filter(|i| i.kind == Kind::File).count();
        let together = cfg!(windows) && files >= FEWEST_TOGETHER;
        for item in items.iter_mut() {
            if together && item.kind == Kind::File {
                continue;
            }
            let (source, target) = (item.under(from), item.under(to));
            let problem = |e| Error::io(&source, e);
            if watch(done, total).is_break() {
                return Err(Error::new(source, Why::Cancelled));
            }
            let made = match item.kind {
                Kind::Folder => {
                    fs::create_dir(&target).map_err(problem)?;
                    None
                }
                Kind::Link => {
                    copy_link(&source, &target).map_err(problem)?;
                    Some(fs::symlink_metadata(&target).map_err(problem)?)
                }
                Kind::File => {
                    let mut step = |bytes| watch(done + bytes, total);
                    let copied = self.copy_file(&source, &target, &item.meta, &mut step);
                    match copied.map_err(problem)? {
                        Copied::Done(both) => {
                            let (made, original) = *both;
                            item.meta = original;
                            Some(made)
                        }
                        Copied::Cancelled => return Err(Error::new(source, Why::Cancelled)),
                        Copied::Changed => return Err(Error::new(source, Why::Changed)),
                    }
                }
                Kind::Special => return Err(Error::new(source, Why::Special)),
            };
            done += size(item);
            stamp.add(item.kind, made.as_ref().unwrap_or(&item.meta));
        }
        if together {
            let mut files: Vec<_> = items.iter_mut().filter(|i| i.kind == Kind::File).collect();
            for (at, made, original) in copy_together(from, to, &files, total, watch)? {
                stamp.add(Kind::File, &made);
                files[at].meta = original;
            }
        }
        for item in items.iter().rev().filter(|i| i.kind != Kind::File) {
            let source = item.under(from);
            let now = fs::symlink_metadata(&source).map_err(|e| Error::io(&source, e))?;
            if !same(&item.meta, &now) {
                return Err(Error::new(source, Why::Changed));
            }
            if item.kind == Kind::Folder {
                let finished = finish_folder(&item.under(to), &item.meta);
                finished.map_err(|e| Error::io(&source, e))?;
            }
        }
        Ok(stamp)
    }
}

/// Which file, what was made of it, and the original as it was when it was copied.
type Made = (usize, Metadata, Metadata);

/// Copies small files at the same time, and large ones one by one.
fn copy_together(
    from: &Path,
    to: &Path,
    files: &[&mut Item],
    total: u64,
    watch: Watch,
) -> Result<Vec<Made>, Error> {
    const MOST_THREADS: usize = 4;
    const LARGE: u64 = 4 << 20;
    const LOOK: Duration = Duration::from_millis(50);

    let (next, done) = (AtomicUsize::new(0), AtomicU64::new(0));
    let stop = AtomicBool::new(false);
    let large = Mutex::new(());
    let work = |tell: mpsc::Sender<Result<Made, Error>>| {
        let mut disk = Disk::default();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = files.get(at) else {
                return;
            };
            let alone = item.meta.len() >= LARGE;
            let _alone = alone.then(|| large.lock().unwrap_or_else(PoisonError::into_inner));
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let (source, target) = (item.under(from), item.under(to));
            let mut before = 0;
            let mut step = |bytes: u64| {
                done.fetch_add(bytes.saturating_sub(before), Ordering::Relaxed);
                before = before.max(bytes);
                if stop.load(Ordering::Relaxed) {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            };
            let copied = disk.copy_file(&source, &target, &item.meta, &mut step);
            let _ = step(item.meta.len());
            let _ = tell.send(match copied {
                Ok(Copied::Done(both)) => Ok((at, both.0, both.1)),
                Ok(Copied::Cancelled) => Err(Error::new(source, Why::Cancelled)),
                Ok(Copied::Changed) => Err(Error::new(source, Why::Changed)),
                Err(e) => Err(Error::io(source, e)),
            });
        }
    };
    let mut made = Vec::with_capacity(files.len());
    let mut failed = None;
    thread::scope(|scope| {
        let (tell, told) = mpsc::channel();
        let threads = thread::available_parallelism().map_or(1, usize::from);
        for _ in 0..threads.min(MOST_THREADS) {
            let tell = tell.clone();
            scope.spawn(|| work(tell));
        }
        drop(tell);
        loop {
            match told.recv_timeout(LOOK) {
                Ok(Ok(file)) => made.push(file),
                Ok(Err(error)) => {
                    failed.get_or_insert(error);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if failed.is_none() && watch(done.load(Ordering::Relaxed), total).is_break() {
                failed = Some(Error::new(from, Why::Cancelled));
            }
            if failed.is_some() {
                stop.store(true, Ordering::Relaxed);
            }
        }
    });
    failed.map_or(Ok(made), Err)
}

/// The size of a folder means nothing, and Windows reports it differently each time.
fn same(a: &Metadata, b: &Metadata) -> bool {
    a.file_type() == b.file_type()
        && (a.is_dir() || a.len() == b.len())
        && a.modified().ok() == b.modified().ok()
}

fn unchanged(path: &Path, before: &Metadata) -> bool {
    fs::symlink_metadata(path).is_ok_and(|now| same(before, &now))
}

#[cfg(unix)]
impl Disk {
    const MOST_OPEN: usize = 16;

    /// The opened folder of `path`, and its name in there.
    pub fn place<'a>(&mut self, path: &'a Path) -> io::Result<(Arc<OwnedFd>, &'a std::ffi::OsStr)> {
        use rustix::fs::{Mode, OFlags, open};
        let (folder, name) = split(path).ok_or(io::ErrorKind::InvalidInput)?;
        let known = |(path, _): &(PathBuf, _)| path.as_os_str() == folder.as_os_str();
        if let Some(at) = self.folders.iter().rposition(known) {
            return Ok((self.folders[at].1.clone(), name));
        }
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let opened = Arc::new(open(folder, flags, Mode::empty())?);
        if self.folders.len() == Self::MOST_OPEN {
            self.folders.remove(0);
        }
        self.folders.push((folder.to_path_buf(), opened.clone()));
        Ok((opened, name))
    }

    /// Call this when a folder was moved or removed, so that its old path is looked up again.
    pub fn forget(&mut self, path: &Path) {
        self.folders.retain(|(folder, _)| !inside(folder, path));
    }

    pub fn rename_new(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        use rustix::fs::{RenameFlags, renameat_with};
        use rustix::io::Errno;
        let (old, old_name) = self.place(from)?;
        let (new, new_name) = self.place(to)?;
        match renameat_with(&old, old_name, &new, new_name, RenameFlags::NOREPLACE) {
            // Some network and FUSE drives do not support NOREPLACE.
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
                if fs::symlink_metadata(to).is_ok() {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                fs::rename(from, to)?;
            }
            result => result?,
        }
        self.forget(from);
        Ok(())
    }

    fn copy_file(
        &mut self,
        from: &Path,
        to: &Path,
        scanned: &Metadata,
        step: Step,
    ) -> io::Result<Copied> {
        use rustix::fs::{Mode, OFlags, ioctl_ficlone, openat};
        use std::os::unix::fs::MetadataExt;
        const PERMISSIONS: u32 = 0o7777;

        let (folder, name) = self.place(from)?;
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let source = File::from(openat(&folder, name, flags, Mode::empty())?);
        let (folder, name) = self.place(to)?;
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        let mode = Mode::from_raw_mode(scanned.mode() & PERMISSIONS);
        let target = File::from(openat(&folder, name, flags, mode)?);

        if ioctl_ficlone(&target, &source).is_err() && !copy_data(&source, &target, scanned, step)?
        {
            return Ok(Copied::Cancelled);
        }
        if !same(scanned, &source.metadata()?) {
            return Ok(Copied::Changed);
        }
        target.set_modified(scanned.modified()?)?;
        let made = target.metadata()?;
        if (made.mode() ^ scanned.mode()) & PERMISSIONS != 0 {
            target.set_permissions(scanned.permissions())?;
        }
        Ok(Copied::Done(Box::new((made, scanned.clone()))))
    }
}

#[cfg(windows)]
impl Disk {
    pub fn forget(&mut self, _: &Path) {}

    pub fn rename_new(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        rename_new(from, to)
    }

    fn copy_file(
        &mut self,
        from: &Path,
        to: &Path,
        scanned: &Metadata,
        step: Step,
    ) -> io::Result<Copied> {
        // What the folder listing says about a file can be out of date.
        let before = fs::symlink_metadata(from)?;
        if before.file_type() != scanned.file_type() {
            return Ok(Copied::Changed);
        }
        const LARGE: u64 = 16 << 20;
        let whole = match (before.len() >= LARGE).then(|| copy_large(from, to, step)) {
            Some(Ok(Some(whole))) => whole,
            Some(Err(e)) => return Err(e),
            _ => copy_file(from, to, step)?,
        };
        if !whole {
            return Ok(Copied::Cancelled);
        }
        if !unchanged(from, &before) {
            return Ok(Copied::Changed);
        }
        Ok(Copied::Done(Box::new((fs::symlink_metadata(to)?, before))))
    }
}

/// Copies what is in a file and keeps its holes. Returns false when it was cancelled.
#[cfg(unix)]
fn copy_data(source: &File, target: &File, meta: &Metadata, step: Step) -> io::Result<bool> {
    use rustix::fs::{SeekFrom, seek};
    use rustix::io::Errno;
    use std::os::unix::fs::MetadataExt;
    if meta.blocks() * 512 >= meta.len() {
        return copy_range(source, target, 0, u64::MAX, step);
    }
    let mut at = 0;
    loop {
        let start = match seek(source, SeekFrom::Data(at)) {
            Err(Errno::NXIO) => break,
            Err(Errno::INVAL) => return copy_range(source, target, at, u64::MAX, step),
            start => start?,
        };
        at = seek(source, SeekFrom::Hole(start))?;
        if !copy_range(source, target, start, at, step)? {
            return Ok(false);
        }
    }
    target.set_len(meta.len())?;
    Ok(true)
}

/// Lets the kernel copy the bytes when it can.
#[cfg(unix)]
fn copy_range(source: &File, target: &File, start: u64, end: u64, step: Step) -> io::Result<bool> {
    use rustix::fs::{SeekFrom, seek, sendfile};
    use rustix::io::Errno;
    use std::os::unix::fs::FileExt;
    const KERNEL: u64 = 8 << 20;
    const BUFFER: u64 = 256 << 10;
    seek(target, SeekFrom::Start(start))?;
    let mut at = start;
    let mut buffer = Vec::new();
    while at < end {
        let copied = if buffer.is_empty() {
            let mut from = at;
            match sendfile(
                target,
                source,
                Some(&mut from),
                (end - at).min(KERNEL) as usize,
            ) {
                Err(Errno::INTR) => continue,
                Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
                    buffer.resize(BUFFER as usize, 0);
                    continue;
                }
                copied => copied?,
            }
        } else {
            let most = (end - at).min(BUFFER) as usize;
            match source.read_at(&mut buffer[..most], at) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                copied => {
                    let copied = copied?;
                    target.write_all_at(&buffer[..copied], at)?;
                    copied
                }
            }
        };
        if copied == 0 {
            break;
        }
        at += copied as u64;
        if step(at).is_break() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn real_item(path: &Path) -> Result<PathBuf, Error> {
    let parent = path.parent().unwrap_or(path);
    let real = canonical(parent).map_err(|e| Error::io(parent, e))?;
    Ok(real.join(path.file_name().unwrap_or_default()))
}

/// Makes sure a copy has reached the drive before its original is removed.
#[cfg(unix)]
fn sync(path: &Path) -> io::Result<()> {
    let folder = File::open(path.parent().unwrap_or(path))?;
    Ok(rustix::fs::syncfs(folder)?)
}

/// Writes every file first and has the drive store them all at once, because that takes long.
#[cfg(windows)]
fn sync(path: &Path) -> io::Result<()> {
    let mut last = None;
    for item in scan(path).map_err(io::Error::other)? {
        if item.kind == Kind::File {
            match open_to_store(&item.under(path), &item.meta) {
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {}
                file => {
                    let file = file?;
                    if !write_out(&file) {
                        file.sync_all()?;
                    }
                    last = Some(file);
                }
            }
        }
    }
    last.map_or(Ok(()), |file| file.sync_all())
}

/// Read-only files have to be writable for a moment.
#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn open_to_store(path: &Path, meta: &Metadata) -> io::Result<File> {
    let open = || File::options().write(true).open(path);
    if !meta.permissions().readonly() {
        return open();
    }
    let mut writable = meta.permissions();
    writable.set_readonly(false);
    fs::set_permissions(path, writable)?;
    let file = open();
    fs::set_permissions(path, meta.permissions())?;
    file
}

/// Stores what was written so far. Windows can hand it to the drive without waiting for it.
pub fn store(file: &File) -> io::Result<()> {
    #[cfg(windows)]
    if write_out(file) {
        return Ok(());
    }
    file.sync_data()
}

/// Hands the file to the drive without waiting until it is stored. Not every drive can.
#[cfg(windows)]
fn write_out(file: &File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Wdk::Storage::FileSystem::NtFlushBuffersFileEx;
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
    const FLUSH_FLAGS_NO_SYNC: u32 = 2;
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: the handle is open, and `status` outlives the call.
    let result = unsafe {
        NtFlushBuffersFileEx(
            file.as_raw_handle(),
            FLUSH_FLAGS_NO_SYNC,
            std::ptr::null(),
            0,
            &mut status,
        )
    };
    result == 0
}

fn part_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(".nabu-{}-{n}.part", process::id())
}

/// Every file and folder from `root` down, each folder before what is in it.
fn scan(root: &Path) -> Result<Vec<Item>, Error> {
    let meta = fs::symlink_metadata(root).map_err(|e| Error::io(root, e))?;
    let mut items = vec![Item {
        rest: PathBuf::new(),
        kind: Kind::of(&meta),
        meta,
    }];
    let mut next = 0;
    while let Some(item) = items.get(next) {
        next += 1;
        if item.kind == Kind::Special {
            return Err(Error::new(item.under(root), Why::Special));
        }
        if item.kind != Kind::Folder {
            continue;
        }
        let (path, rest) = (item.under(root), item.rest.clone());
        let problem = |e| Error::io(&path, e);
        for entry in fs::read_dir(&path).map_err(problem)? {
            let entry = entry.map_err(problem)?;
            let mut meta = entry.metadata().map_err(problem)?;
            // The time of a folder in a Windows listing can be out of date.
            if cfg!(windows) && meta.is_dir() {
                meta = fs::symlink_metadata(entry.path()).map_err(problem)?;
            }
            items.push(Item {
                rest: rest.join(entry.file_name()),
                kind: Kind::of(&meta),
                meta,
            });
        }
    }
    Ok(items)
}

#[cfg(unix)]
pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path)
}

/// Without the `\\?\` prefix, which the shell functions do not accept.
#[cfg(windows)]
pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    use std::path::{Component, Prefix};
    let real = fs::canonicalize(path)?;
    let mut parts = real.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Ok(real);
    };
    let start = match prefix.kind() {
        Prefix::VerbatimDisk(letter) => format!("{}:", letter as char).into(),
        Prefix::VerbatimUNC(server, share) => {
            let mut start = std::ffi::OsString::from(r"\\");
            start.push(server);
            start.push(r"\");
            start.push(share);
            start
        }
        _ => return Ok(real),
    };
    let mut out = PathBuf::from(start);
    out.extend(parts);
    Ok(out)
}

#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both paths are null-terminated and outlive the call.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Null-terminated, and prefixed when it is too long for the classic limit.
#[cfg(windows)]
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let plain: Vec<u16> = path.as_os_str().encode_wide().collect();
    let slash = u16::from(b'\\');
    let mut out: Vec<u16> = Vec::with_capacity(plain.len() + 8);
    if plain.len() < 240 || plain.starts_with(&[slash, slash, u16::from(b'?')]) {
        out.extend(&plain);
    } else if plain.starts_with(&[slash, slash]) {
        out.extend(r"\\?\UNC".encode_utf16());
        out.extend(&plain[1..]);
    } else {
        out.extend(r"\\?\".encode_utf16());
        out.extend(&plain);
    }
    out.push(0);
    out
}

/// Returns false when it was cancelled.
#[cfg(windows)]
fn copy_file(from: &Path, to: &Path, step: Step) -> io::Result<bool> {
    use std::ffi::c_void;
    use std::ptr;
    use windows_sys::Win32::Foundation::{ERROR_REQUEST_ABORTED, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::{COPY_FILE_FAIL_IF_EXISTS, CopyFileExW};

    unsafe extern "system" fn report(
        _: i64,
        done: i64,
        _: i64,
        _: i64,
        _: u32,
        _: u32,
        _: HANDLE,
        _: HANDLE,
        data: *const c_void,
    ) -> u32 {
        // SAFETY: `data` is the `Step` that `copy_file` keeps alive during the copy.
        let step = unsafe { &mut *(data as *mut Step) };
        u32::from(step(done.max(0) as u64).is_break())
    }

    let mut step: Step = step;
    let (source, target) = (wide(from), wide(to));
    // SAFETY: the paths are null-terminated, and `step` outlives the call that uses it.
    let copied = unsafe {
        CopyFileExW(
            source.as_ptr(),
            target.as_ptr(),
            Some(report),
            (&raw mut step).cast(),
            ptr::null_mut(),
            COPY_FILE_FAIL_IF_EXISTS,
        )
    };
    if copied != 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_REQUEST_ABORTED as i32) {
        return Ok(false);
    }
    Err(error)
}

/// Faster for large files. Returns `None` when this Windows is too old for it.
#[cfg(windows)]
fn copy_large(from: &Path, to: &Path, step: Step) -> io::Result<Option<bool>> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{E_INVALIDARG, ERROR_REQUEST_ABORTED};
    use windows_sys::Win32::Storage::FileSystem::{
        COPY_FILE_FAIL_IF_EXISTS, COPYFILE2_CALLBACK_CHUNK_FINISHED,
        COPYFILE2_EXTENDED_PARAMETERS_V2, COPYFILE2_MESSAGE, COPYFILE2_PROGRESS_CANCEL,
        COPYFILE2_PROGRESS_CONTINUE, CopyFile2,
    };
    const CHUNK: u32 = 16 << 20;

    unsafe extern "system" fn report(
        message: *const COPYFILE2_MESSAGE,
        data: *const c_void,
    ) -> i32 {
        // SAFETY: Windows passes a valid message, and its type says which part of it is set.
        let done = unsafe {
            if (*message).Type != COPYFILE2_CALLBACK_CHUNK_FINISHED {
                return COPYFILE2_PROGRESS_CONTINUE;
            }
            (*message).Info.ChunkFinished.uliTotalBytesTransferred
        };
        // SAFETY: `data` is the `Step` that `copy_large` keeps alive during the copy.
        let step = unsafe { &mut *(data as *mut Step) };
        if step(done).is_break() {
            COPYFILE2_PROGRESS_CANCEL
        } else {
            COPYFILE2_PROGRESS_CONTINUE
        }
    }

    let mut step: Step = step;
    let (source, target) = (wide(from), wide(to));
    let options = COPYFILE2_EXTENDED_PARAMETERS_V2 {
        dwSize: size_of::<COPYFILE2_EXTENDED_PARAMETERS_V2>() as u32,
        dwCopyFlags: COPY_FILE_FAIL_IF_EXISTS,
        pProgressRoutine: Some(report),
        pvCallbackContext: (&raw mut step).cast(),
        ioDesiredSize: CHUNK,
        ..Default::default()
    };
    // SAFETY: the paths are null-terminated, `options` says its own size, and it and `step`
    // outlive the call that uses them.
    let result = unsafe {
        CopyFile2(
            source.as_ptr(),
            target.as_ptr(),
            (&raw const options).cast(),
        )
    };
    match result {
        0.. => Ok(Some(true)),
        E_INVALIDARG => Ok(None),
        // The lower half is the usual error code.
        _ => match result & 0xFFFF {
            code if code == ERROR_REQUEST_ABORTED as i32 => Ok(Some(false)),
            code => Err(io::Error::from_raw_os_error(code)),
        },
    }
}

#[cfg(unix)]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

#[cfg(windows)]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
    let target = fs::read_link(from)?;
    if fs::symlink_metadata(from)?.file_type().is_symlink_dir() {
        symlink_dir(target, to)
    } else {
        symlink_file(target, to)
    }
}

#[cfg(unix)]
fn finish_folder(path: &Path, like: &Metadata) -> io::Result<()> {
    let folder = File::open(path)?;
    folder.set_modified(like.modified()?)?;
    folder.set_permissions(like.permissions())
}

#[cfg(windows)]
fn finish_folder(path: &Path, like: &Metadata) -> io::Result<()> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY,
        FILE_ATTRIBUTE_SYSTEM, FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES,
        SetFileAttributesW,
    };
    const KEPT: u32 = FILE_ATTRIBUTE_READONLY
        | FILE_ATTRIBUTE_HIDDEN
        | FILE_ATTRIBUTE_SYSTEM
        | FILE_ATTRIBUTE_ARCHIVE;
    let folder = File::options()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    folder.set_modified(like.modified()?)?;
    let attributes = like.file_attributes() & KEPT;
    if attributes == 0 {
        return Ok(());
    }
    let path = wide(path);
    // SAFETY: the path is null-terminated and outlives the call.
    if unsafe { SetFileAttributesW(path.as_ptr(), attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn remove_folder(path: &Path) -> io::Result<()> {
    fs::remove_dir(path)
}

#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn remove_folder(path: &Path) -> io::Result<()> {
    let mut permissions = fs::symlink_metadata(path)?.permissions();
    if permissions.readonly() {
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    fs::remove_dir(path)
}

/// The path with the name as it is on the disk, which can be typed in another case or shortened.
#[cfg(windows)]
pub fn spelled(path: PathBuf) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    let Some(name) = path.file_name() else {
        return path;
    };
    // These stand for other characters in a search.
    if name.to_string_lossy().contains(['*', '?', '<', '>', '"']) {
        return path;
    }
    let mut found = WIN32_FIND_DATAW::default();
    let search = wide(&path);
    // SAFETY: the path is null-terminated, `found` outlives the calls, and the search is closed.
    unsafe {
        let handle = FindFirstFileW(search.as_ptr(), &mut found);
        if handle == INVALID_HANDLE_VALUE {
            return path;
        }
        FindClose(handle);
    }
    let length = found.cFileName.iter().take_while(|unit| **unit != 0);
    let real = std::ffi::OsString::from_wide(&found.cFileName[..length.count()]);
    if real == name {
        path
    } else {
        path.with_file_name(real)
    }
}

#[cfg(unix)]
pub fn spelled(path: PathBuf) -> PathBuf {
    path
}

#[cfg(unix)]
fn remove_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

/// Links to folders need the folder call, and read-only files need the mark taken off.
#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn remove_file(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::FileTypeExt;
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink_dir() {
        return fs::remove_dir(path);
    }
    if meta.is_file() && meta.permissions().readonly() {
        let mut permissions = meta.permissions();
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    fs::remove_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_copied_together() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        for folder in ["a", "b"] {
            fs::create_dir_all(from.join(folder)).unwrap();
            fs::create_dir_all(to.join(folder)).unwrap();
            for i in 0..50 {
                fs::write(from.join(folder).join(i.to_string()), vec![i; 1000]).unwrap();
            }
        }
        fs::write(from.join("large"), vec![7; 9 << 20]).unwrap();
        let mut items = scan(&from).unwrap();
        let files: Vec<_> = items.iter_mut().filter(|i| i.kind == Kind::File).collect();
        let total = files.iter().map(|i| i.meta.len()).sum();

        let mut last = 0;
        let made = copy_together(&from, &to, &files, total, &mut |done, _| {
            assert!(done >= last && done <= total);
            last = done;
            ControlFlow::Continue(())
        });
        assert_eq!((made.unwrap().len(), last), (101, total));
        for item in &files {
            let read = |root| fs::read(item.under(root)).unwrap();
            assert!(read(&from) == read(&to));
        }

        let failed = copy_together(&from, &to, &files, total, &mut |_, _| {
            ControlFlow::Continue(())
        });
        assert!(matches!(failed.unwrap_err().why, Why::Exists));
        let empty = root.path().join("empty");
        for folder in ["a", "b"] {
            fs::create_dir_all(empty.join(folder)).unwrap();
        }
        let stopped = copy_together(&from, &empty, &files, total, &mut |_, _| {
            ControlFlow::Break(())
        });
        assert!(matches!(stopped.unwrap_err().why, Why::Cancelled));
    }
}
