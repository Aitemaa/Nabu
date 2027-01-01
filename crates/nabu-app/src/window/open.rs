//! Opens files in other apps.

use std::path::{Path, PathBuf};

use nabu_ui::Sort;

/// The app of the suite that a file belongs to.
fn sister(path: &Path) -> Option<&'static str> {
    let ending = path.extension().unwrap_or_default().to_string_lossy();
    let ending = ending.to_ascii_lowercase();
    match Sort::of_name(path) {
        Sort::Picture => (!matches!(ending.as_str(), "svg" | "avif" | "heic")).then_some("iris"),
        Sort::Code => Some("klio"),
        Sort::Text => matches!(ending.as_str(), "txt" | "md" | "log" | "csv").then_some("klio"),
        _ => None,
    }
}

pub fn files(paths: &[PathBuf]) -> Result<(), String> {
    paths.iter().try_for_each(|path| system::open(path))
}

pub fn recycle_bin() -> Result<(), String> {
    system::recycle_bin()
}

#[cfg(unix)]
mod system {
    use std::env;
    use std::ffi::OsStr;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::thread;

    pub fn open(path: &Path) -> Result<(), String> {
        if let Some(app) = super::sister(path).and_then(find)
            && start(app.as_os_str(), path).is_ok()
        {
            return Ok(());
        }
        start(OsStr::new("xdg-open"), path)
            .map_err(|e| format!("cannot open {}: xdg-open: {e}", nabu_engine::shown(path)))
    }

    pub fn recycle_bin() -> Result<(), String> {
        Ok(())
    }

    fn find(name: &str) -> Option<PathBuf> {
        let folders = env::var_os("PATH").unwrap_or_default();
        let own = env::home_dir().map(|home| home.join(".local/bin"));
        env::split_paths(&folders)
            .chain(own)
            .map(|folder| folder.join(name))
            .find(|path| path.is_file())
    }

    /// Starts an app that goes on when Nabu closes.
    fn start(app: &OsStr, path: &Path) -> std::io::Result<()> {
        let mut child = Command::new(app)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        thread::spawn(move || child.wait());
        Ok(())
    }
}

#[cfg(windows)]
mod system {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::null_mut;

    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows_sys::w;

    fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
        text.encode_wide().chain([0]).collect()
    }

    pub fn open(path: &Path) -> Result<(), String> {
        if let Some(app) = super::sister(path) {
            let mut quoted = std::ffi::OsString::from("\"");
            quoted.push(path);
            quoted.push("\"");
            if start(&wide(format!("{app}.exe").as_ref()), Some(&wide(&quoted))) {
                return Ok(());
            }
        }
        if start(&wide(path.as_os_str()), None) {
            return Ok(());
        }
        Err(format!("no app opens {}", nabu_engine::shown(path)))
    }

    pub fn recycle_bin() -> Result<(), String> {
        let bin = wide("shell:RecycleBinFolder".as_ref());
        start(&bin, None)
            .then_some(())
            .ok_or_else(|| "cannot open the Recycle Bin".to_string())
    }

    fn start(file: &[u16], arguments: Option<&[u16]>) -> bool {
        let flags = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32;
        let arguments = arguments.map_or(std::ptr::null(), <[u16]>::as_ptr);
        // SAFETY: both texts end with a zero and outlive the call. COM is closed when it was opened.
        unsafe {
            let com = CoInitializeEx(std::ptr::null(), flags);
            let result = ShellExecuteW(
                null_mut(),
                w!("open"),
                file.as_ptr(),
                arguments,
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
            if com >= 0 {
                CoUninitialize();
            }
            result as isize > 32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_suite_opens_what_it_can() {
        assert_eq!(sister(Path::new("/a/b.JPG")), Some("iris"));
        assert_eq!(sister(Path::new("/a/notes.md")), Some("klio"));
        assert_eq!(sister(Path::new("/a/report.pdf")), None);
        assert_eq!(sister(Path::new("/a/file")), None);
    }
}
