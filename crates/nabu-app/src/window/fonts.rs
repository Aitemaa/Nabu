//! Finds fonts for characters that the built-in one does not have.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use super::{Event, Outbox};

#[derive(Default)]
pub struct Fonts {
    used: Arc<Mutex<HashSet<(PathBuf, u32)>>>,
}

impl Fonts {
    pub fn find(&self, out: &Outbox, missing: Vec<char>) {
        let used = Arc::clone(&self.used);
        out.run(move |out| {
            let mut used = used.lock().unwrap_or_else(PoisonError::into_inner);
            for (path, index) in system::fonts_for(&missing) {
                if used.insert((path.clone(), index))
                    && let Some(bytes) = system::map(&path)
                {
                    out.send(Event::Font(bytes, index));
                }
            }
        });
    }
}

#[cfg(unix)]
mod system {
    use super::*;
    use std::ffi::OsStr;
    use std::fs::File;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::process::Command;

    use rustix::mm::{MapFlags, ProtFlags, mmap};

    /// The fonts that the desktop would use, one for each kind of character.
    pub fn fonts_for(missing: &[char]) -> Vec<(PathBuf, u32)> {
        let mut blocks = HashSet::new();
        let mut out = Vec::new();
        for c in missing.iter().filter(|c| blocks.insert(**c as u32 >> 8)) {
            let answer = Command::new("fc-match")
                .args(["-f", "%{index} %{file}"])
                .arg(format!(":charset={:x}", *c as u32))
                .output();
            let Ok(answer) = answer else { break };
            let space = answer.stdout.iter().position(|b| *b == b' ');
            let Some((index, file)) = space.map(|at| answer.stdout.split_at(at)) else {
                continue;
            };
            let index = std::str::from_utf8(index).ok().and_then(|i| i.parse().ok());
            out.push((
                PathBuf::from(OsStr::from_bytes(&file[1..])),
                index.unwrap_or(0),
            ));
        }
        out
    }

    /// The content of a font, which stays in memory only as far as it is used.
    pub fn map(path: &Path) -> Option<&'static [u8]> {
        let file = File::open(path).ok()?;
        let length = file.metadata().ok()?.len() as usize;
        if length == 0 {
            return None;
        }
        let (read, private) = (ProtFlags::READ, MapFlags::PRIVATE);
        // SAFETY: a new read-only mapping of a font file, which is never unmapped.
        unsafe {
            let start = mmap(std::ptr::null_mut(), length, read, private, &file, 0).ok()?;
            Some(std::slice::from_raw_parts(start.cast(), length))
        }
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::env;
    use std::fs::File;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::ptr::null;

    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY,
    };

    pub fn fonts_for(missing: &[char]) -> Vec<(PathBuf, u32)> {
        let root = env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let folder = PathBuf::from(root).join("Fonts");
        let names: HashSet<&str> = missing.iter().map(|c| font_of(*c)).collect();
        let paths = names.into_iter().map(|name| (folder.join(name), 0));
        paths.filter(|(path, _)| path.is_file()).collect()
    }

    /// The font that comes with Windows for a script.
    fn font_of(c: char) -> &'static str {
        match c {
            '\u{0900}'..='\u{0dff}' => "Nirmala.ttc",
            '\u{0e00}'..='\u{0eff}' => "LeelawUI.ttf",
            '\u{3040}'..='\u{30ff}' => "YuGothM.ttc",
            '\u{1100}'..='\u{11ff}' | '\u{ac00}'..='\u{d7af}' => "malgun.ttf",
            '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{ffef}' => "msyh.ttc",
            '\u{2190}'..='\u{2bff}' | '\u{1f000}'..='\u{1ffff}' => "seguisym.ttf",
            _ => "segoeui.ttf",
        }
    }

    pub fn map(path: &Path) -> Option<&'static [u8]> {
        let file = File::open(path).ok()?;
        let length = file.metadata().ok()?.len() as usize;
        // SAFETY: a new read-only view of a font file, which is never unmapped.
        unsafe {
            let handle = file.as_raw_handle();
            let mapping = CreateFileMappingW(handle, null(), PAGE_READONLY, 0, 0, null());
            if mapping.is_null() {
                return None;
            }
            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0).Value;
            (!view.is_null()).then(|| std::slice::from_raw_parts(view.cast(), length))
        }
    }
}
