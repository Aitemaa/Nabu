use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use nabu_engine::{Entry, Kind};

use super::{Event, Outbox};

const MOST: usize = 5000;
const BETWEEN: Duration = Duration::from_millis(100);

/// Looks for names below a folder, one search at a time.
#[derive(Default)]
pub struct Search {
    stop: Option<Arc<AtomicBool>>,
}

impl Search {
    pub fn start(&mut self, out: &Outbox, pane: u64, folder: PathBuf, text: String, hidden: bool) {
        self.stop();
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = Some(Arc::clone(&stop));
        out.run(move |out| {
            let send = |results: Vec<Entry>, done: bool, cut_off: bool| {
                if !stop.load(Ordering::Acquire) {
                    out.send(Event::Found {
                        pane,
                        text: text.clone(),
                        results,
                        done,
                        cut_off,
                    });
                }
                !stop.load(Ordering::Acquire)
            };
            walk(&folder, &text, hidden, send);
        });
    }

    pub fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Release);
        }
    }
}

/// Goes through the folders level by level, so that close results come first.
fn walk(
    root: &Path,
    text: &str,
    hidden: bool,
    mut send: impl FnMut(Vec<Entry>, bool, bool) -> bool,
) {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    let mut folders = VecDeque::from([PathBuf::new()]);
    let mut found = Vec::new();
    let mut count = 0;
    let mut next = Instant::now() + BETWEEN;
    while let Some(folder) = folders.pop_front() {
        let Ok(items) = fs::read_dir(root.join(&folder)) else {
            continue;
        };
        for item in items.flatten() {
            let name = item.file_name();
            if Instant::now() >= next {
                if !send(std::mem::take(&mut found), false, false) {
                    return;
                }
                next = Instant::now() + BETWEEN;
            }
            let lower = name.to_string_lossy().to_lowercase();
            let fits = words.iter().all(|word| lower.contains(word));
            let is_folder = item.file_type().is_ok_and(|t| t.is_dir());
            if !fits && !is_folder {
                continue;
            }
            let Some(mut entry) = Entry::of(&item).filter(|e| hidden || !e.hidden) else {
                continue;
            };
            let path = folder.join(&name);
            if entry.kind == Kind::Folder {
                folders.push_back(path.clone());
            }
            if fits {
                entry.name = path.into_os_string();
                found.push(entry);
                count += 1;
                if count == MOST {
                    send(found, true, true);
                    return;
                }
            }
        }
    }
    send(found, true, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_below_the_folder() {
        let root = tempfile::tempdir().unwrap();
        for path in [
            "Bills/2026/Bill May.pdf",
            "may.txt",
            ".secret/may.key",
            "june.txt",
        ] {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        #[cfg(windows)]
        assert!(
            std::process::Command::new("attrib")
                .arg("+h")
                .arg(root.path().join(".secret"))
                .status()
                .unwrap()
                .success()
        );
        let find = |text: &str, hidden| {
            let mut all = Vec::new();
            walk(root.path(), text, hidden, |found, _, _| {
                all.extend(found.into_iter().map(|e| PathBuf::from(e.name)));
                true
            });
            all.sort();
            all
        };
        let bill = Path::new("Bills/2026/Bill May.pdf");
        assert_eq!(find("MAY", false), [bill, Path::new("may.txt")]);
        assert_eq!(find("may bill", false), [bill]);
        assert_eq!(find("may", true).len(), 3);
    }
}
