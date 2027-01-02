use std::fs;
use std::ops::ControlFlow::{Break, Continue};
use std::path::{Path, PathBuf};

use nabu_engine::{Conflict, Engine, Error, Op, Plan, Prepared, Report, State, Why};
use tempfile::TempDir;

struct Disk {
    root: TempDir,
    engine: Engine,
}

impl Disk {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("home")).unwrap();
        let at = |p: &str| root.path().join(p);
        let engine = Engine::new(at("history"), at("Trash"), vec![at("home")]);
        Self { root, engine }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.path().join(path)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.at(path)).ok()
    }

    fn there(&self, path: &str) -> bool {
        fs::symlink_metadata(self.at(path)).is_ok()
    }

    fn mv(&self, from: &str, to: &str) -> Op {
        Op::Move {
            from: self.at(from),
            to: self.at(to),
        }
    }

    fn cp(&self, from: &str, to: &str) -> Op {
        Op::Copy {
            from: self.at(from),
            to: self.at(to),
        }
    }

    fn rm(&self, path: &str) -> Op {
        Op::Trash {
            path: self.at(path),
        }
    }

    fn mkdir(&self, path: &str) -> Op {
        Op::Mkdir {
            path: self.at(path),
        }
    }

    fn prepare(&self, on_conflict: Conflict, ops: Vec<Op>) -> Prepared {
        self.engine.prepare(&Plan {
            title: "test".into(),
            on_conflict,
            ops,
        })
    }

    fn apply(&self, on_conflict: Conflict, ops: Vec<Op>) -> Report {
        let prepared = self.prepare(on_conflict, ops);
        assert!(prepared.problems.is_empty(), "{:?}", prepared.problems);
        let report = apply(&self.engine, prepared);
        assert!(report.failed.is_none(), "{:?}", report.failed);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        report
    }

    fn latest(&self) -> nabu_engine::Batch {
        self.engine.history().unwrap().next().unwrap()
    }

    fn undo(&self, id: &str) -> Vec<Error> {
        self.engine.undo(id, &mut |_| Continue(())).unwrap().left
    }

    /// Every path and its text, apart from what Nabu keeps for itself.
    fn all(&self) -> Vec<(PathBuf, Option<String>)> {
        fn walk(path: &Path, out: &mut Vec<(PathBuf, Option<String>)>) {
            for entry in fs::read_dir(path).unwrap() {
                let path = entry.unwrap().path();
                if path.ends_with("history") || path.ends_with("Trash") {
                    continue;
                }
                let folder = path.is_dir() && !path.is_symlink();
                out.push((path.clone(), fs::read_to_string(&path).ok()));
                if folder {
                    walk(&path, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self.root.path(), &mut out);
        out.sort();
        out
    }

    fn problem(&self, op: Op) -> Why {
        let mut problems = self.prepare(Conflict::Stop, vec![op]).problems;
        assert_eq!(problems.len(), 1, "{problems:?}");
        problems.remove(0).error.why
    }
}

fn apply(engine: &Engine, prepared: Prepared) -> Report {
    engine
        .apply(prepared, "tester", &mut |_| Continue(()))
        .unwrap()
}

#[test]
fn a_whole_batch_comes_back() {
    let disk = Disk::new();
    disk.write("in/a.txt", "a");
    disk.write("in/b.txt", "b");
    disk.write("in/deep/c.txt", "c");
    disk.write("old.txt", "old");
    let before = disk.all();
    let report = disk.apply(
        Conflict::Stop,
        vec![
            disk.mkdir("out"),
            disk.mv("in/a.txt", "out/2026/a.txt"),
            disk.cp("in", "out/copy"),
            disk.mv("in/b.txt", "out/copy/extra.txt"),
            disk.rm("in/deep"),
            disk.rm("old.txt"),
        ],
    );
    assert_eq!(disk.read("out/2026/a.txt").unwrap(), "a");
    assert_eq!(disk.read("out/copy/deep/c.txt").unwrap(), "c");
    assert_eq!(disk.read("out/copy/extra.txt").unwrap(), "b");
    assert!(!disk.there("in/deep") && !disk.there("old.txt"));
    let batch = disk.latest();
    assert_eq!((batch.who.as_str(), batch.state()), ("tester", State::Done));

    let left = disk.undo(&report.id);
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(disk.all(), before);
    let batch = disk.latest();
    assert_eq!(batch.state(), State::Undone);
    assert!(!batch.can_undo());
}

#[test]
fn preparing_changes_nothing() {
    let disk = Disk::new();
    disk.write("a.txt", "a");
    let before = disk.all();
    disk.prepare(
        Conflict::Replace,
        vec![disk.mv("a.txt", "x/y/b.txt"), disk.rm("x")],
    );
    assert_eq!(disk.all(), before);
    assert!(!disk.there("history") && !disk.there("Trash"));
}

#[test]
fn later_steps_see_earlier_ones() {
    let disk = Disk::new();
    disk.write("a/1.txt", "one");
    disk.write("b.txt", "b");
    disk.apply(
        Conflict::Stop,
        vec![
            disk.mv("a", "c"),
            disk.mv("c/1.txt", "c/2.txt"),
            disk.mv("b.txt", "a"),
            disk.rm("c/2.txt"),
            disk.mv("a", "c/2.txt"),
        ],
    );
    assert_eq!(disk.read("c/2.txt").unwrap(), "b");
    assert!(!disk.there("a"));

    let gone = vec![disk.rm("c"), disk.mv("c/2.txt", "d.txt")];
    let prepared = disk.prepare(Conflict::Stop, gone);
    assert_eq!(prepared.problems[0].op, 1);
    assert!(matches!(prepared.problems[0].error.why, Why::NotFound));
}

#[test]
fn names_can_be_swapped() {
    let disk = Disk::new();
    disk.write("a", "a");
    disk.write("b", "b");
    let swap = vec![disk.mv("a", "t"), disk.mv("b", "a"), disk.mv("t", "b")];
    let report = disk.apply(Conflict::Stop, swap);
    assert_eq!(
        (disk.read("a"), disk.read("b")),
        (Some("b".into()), Some("a".into()))
    );
    assert!(disk.undo(&report.id).is_empty());
    assert_eq!(
        (disk.read("a"), disk.read("b")),
        (Some("a".into()), Some("b".into()))
    );
}

#[test]
fn taken_names() {
    let disk = Disk::new();
    for (path, text) in [
        ("new.txt", "new"),
        ("d/new.txt", "old"),
        ("d/new (2).txt", "2"),
    ] {
        disk.write(path, text);
    }
    let op = || disk.cp("new.txt", "d/new.txt");
    assert!(matches!(disk.problem(op()), Why::Exists));

    let skipped = disk.prepare(Conflict::Skip, vec![op()]);
    assert!(skipped.steps.is_empty() && skipped.notes.len() == 1);

    disk.apply(Conflict::KeepBoth, vec![op(), op()]);
    assert_eq!(disk.read("d/new.txt").unwrap(), "old");
    assert_eq!(disk.read("d/new (2).txt").unwrap(), "2");
    assert_eq!(disk.read("d/new (3).txt").unwrap(), "new");
    assert_eq!(disk.read("d/new (4).txt").unwrap(), "new");

    let replaced = disk.apply(Conflict::Replace, vec![op()]);
    assert_eq!(disk.read("d/new.txt").unwrap(), "new");
    assert!(disk.undo(&replaced.id).is_empty());
    assert_eq!(disk.read("d/new.txt").unwrap(), "old");
}

#[test]
fn folders_are_merged() {
    let b = Disk::new();
    b.write("new/photos/a.jpg", "new a");
    b.write("new/photos/b.jpg", "b");
    b.write("new/photos/trip/c.jpg", "c");
    b.write("new/photos/other/d.jpg", "d");
    b.write("photos/a.jpg", "old a");
    b.write("photos/trip/e.jpg", "e");
    let before = b.all();

    let report = b.apply(Conflict::Merge, vec![b.cp("new/photos", "photos")]);
    assert!(report.failed.is_none());
    for (path, text) in [
        ("photos/a.jpg", "old a"),
        ("photos/a (2).jpg", "new a"),
        ("photos/b.jpg", "b"),
        ("photos/trip/c.jpg", "c"),
        ("photos/trip/e.jpg", "e"),
        ("photos/other/d.jpg", "d"),
        ("new/photos/a.jpg", "new a"),
    ] {
        assert_eq!(b.read(path).as_deref(), Some(text), "{path}");
    }
    assert!(b.undo(&report.id).is_empty());
    assert_eq!(b.all(), before);

    let report = b.apply(Conflict::Merge, vec![b.mv("new/photos", "photos")]);
    assert!(!b.there("new/photos"));
    assert_eq!(b.read("photos/trip/c.jpg").as_deref(), Some("c"));
    assert!(b.undo(&report.id).is_empty());
    assert_eq!(b.all(), before);

    let filled = vec![
        b.mv("photos/a.jpg", "new/photos/x.jpg"),
        b.mv("new/photos", "photos"),
    ];
    let prepared = b.prepare(Conflict::Merge, filled);
    assert_eq!(prepared.problems.len(), 0);
    assert!(
        prepared
            .steps
            .iter()
            .all(|s| !matches!(s, Op::Trash { .. }))
    );
}

#[test]
fn bad_plans_are_refused() {
    let disk = Disk::new();
    disk.write("a/b.txt", "b");
    disk.write("home/x", "x");
    assert!(matches!(disk.problem(disk.mv("a", "a/c")), Why::IntoItself));
    assert!(matches!(
        disk.problem(disk.cp("a", "a/c/d")),
        Why::IntoItself
    ));
    assert!(matches!(disk.problem(disk.mv("no", "c")), Why::NotFound));
    assert!(matches!(
        disk.problem(disk.cp("a", "a/b.txt/c")),
        Why::IntoItself
    ));
    assert!(matches!(
        disk.problem(disk.mv("home/x", "a/b.txt/c")),
        Why::NotAFolder
    ));
    assert!(matches!(disk.problem(disk.rm("home")), Why::Protected));
    assert!(matches!(disk.problem(disk.mv("home", "h")), Why::Protected));
    assert!(matches!(disk.problem(disk.rm("")), Why::Protected));
    let relative = Op::Trash { path: "a".into() };
    assert!(matches!(disk.problem(relative), Why::NotAbsolute));
    assert!(matches!(
        disk.problem(disk.rm("home/../a")),
        Why::NotAbsolute
    ));

    let inside = disk.prepare(Conflict::Replace, vec![disk.mv("a/b.txt", "a")]);
    assert!(matches!(inside.problems[0].error.why, Why::InsideReplaced));
    let home = disk.prepare(Conflict::Replace, vec![disk.mv("a", "home")]);
    assert!(matches!(home.problems[0].error.why, Why::Protected));

    let all = disk.prepare(Conflict::Stop, vec![disk.rm("a"), disk.rm("no")]);
    let refused = disk.engine.apply(all, "tester", &mut |_| Continue(()));
    assert!(matches!(refused.unwrap_err().why, Why::Problems(1)));
    assert!(disk.there("a/b.txt"));
}

#[test]
fn a_file_that_appears_after_the_preview_is_safe() {
    let disk = Disk::new();
    disk.write("a", "a");
    disk.write("b", "b");
    for op in [disk.mv("b", "c"), disk.cp("b", "c")] {
        let prepared = disk.prepare(Conflict::Replace, vec![disk.mv("a", "a2"), op]);
        disk.write("c", "surprise");
        let report = apply(&disk.engine, prepared);
        assert_eq!(report.done, 1);
        assert!(matches!(report.failed.unwrap().why, Why::Exists));
        assert_eq!(disk.read("c").unwrap(), "surprise");
        assert_eq!(disk.read("b").unwrap(), "b");
        assert_eq!(disk.latest().state(), State::Partial);
        assert!(disk.undo(&report.id).is_empty());
        assert_eq!(disk.read("a").unwrap(), "a");
        fs::remove_file(disk.at("c")).unwrap();
    }
}

#[test]
fn undo_keeps_what_changed_since() {
    let disk = Disk::new();
    disk.write("a", "a");
    disk.write("b", "b");
    disk.write("d/x", "x");
    let report = disk.apply(
        Conflict::Stop,
        vec![
            disk.mkdir("new"),
            disk.cp("a", "a2"),
            disk.cp("d", "d2"),
            disk.mv("b", "b2"),
            disk.mv("a", "a3"),
        ],
    );
    disk.write("a2", "edited");
    disk.write("d2/y", "added");
    disk.write("b", "someone else");
    disk.write("new/file", "kept");
    assert_eq!(disk.undo(&report.id).len(), 4);
    assert_eq!(disk.read("a2").unwrap(), "edited");
    assert_eq!(disk.read("d2/y").unwrap(), "added");
    assert_eq!(disk.read("b").unwrap(), "someone else");
    assert_eq!(disk.read("b2").unwrap(), "b");
    assert_eq!(disk.read("new/file").unwrap(), "kept");
    assert_eq!(disk.read("a").unwrap(), "a");
    let batch = disk.latest();
    assert_eq!(batch.state(), State::PartlyUndone);

    fs::remove_file(disk.at("b")).unwrap();
    fs::remove_file(disk.at("new/file")).unwrap();
    assert_eq!(disk.undo(&report.id).len(), 2);
    assert_eq!(disk.read("b").unwrap(), "b");
    assert!(!disk.there("new"));
}

#[test]
fn cancelling_leaves_no_half_copy() {
    let disk = Disk::new();
    disk.write("big/a", &"x".repeat(3 << 20));
    disk.write("big/b", "b");
    let prepared = disk.prepare(Conflict::Stop, vec![disk.cp("big", "copy")]);
    let before = disk.all();
    let mut calls = 0;
    let report = disk.engine.apply(prepared, "tester", &mut |_| {
        calls += 1;
        if calls > 3 { Break(()) } else { Continue(()) }
    });
    assert!(matches!(
        report.unwrap().failed.unwrap().why,
        Why::Cancelled
    ));
    assert_eq!(disk.latest().state(), State::Failed);
    assert_eq!(disk.all(), before);
}

#[test]
fn large_files() {
    let disk = Disk::new();
    fs::write(disk.at("large"), vec![7; 50 << 20]).unwrap();
    let mut seen = Vec::new();
    let prepared = disk.prepare(Conflict::Stop, vec![disk.cp("large", "copy")]);
    let report = disk.engine.apply(prepared, "tester", &mut |p| {
        seen.push(p.bytes);
        Continue(())
    });
    assert!(report.unwrap().failed.is_none());
    assert!(seen.is_sorted(), "{seen:?}");
    assert!(fs::read(disk.at("large")).unwrap() == fs::read(disk.at("copy")).unwrap());

    let prepared = disk.prepare(Conflict::Stop, vec![disk.cp("large", "stopped")]);
    let report = disk.engine.apply(prepared, "tester", &mut |p| {
        if p.bytes > 0 { Break(()) } else { Continue(()) }
    });
    // A drive that shares the data instead of copying it can be done before it is stopped.
    if let Some(failed) = report.unwrap().failed {
        assert!(matches!(failed.why, Why::Cancelled), "{failed}");
        assert!(!disk.there("stopped"));
    }
}

#[test]
fn a_crash_is_understood() {
    let disk = Disk::new();
    disk.write("a", "a");
    disk.write("b", "b");
    let report = disk.apply(Conflict::Stop, vec![disk.mv("a", "a2"), disk.mv("b", "b2")]);
    let file = disk.at(&format!("history/{}.jsonl", report.id));
    let text = fs::read_to_string(&file).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3);
    let cut = format!("{}\n{{\"done\":{{\"st", lines[..2].join("\n"));
    fs::write(&file, cut).unwrap();

    assert!(disk.undo(&report.id).is_empty());
    assert_eq!(disk.read("a").unwrap(), "a");
    assert_eq!(disk.read("b").unwrap(), "b");
    assert_eq!(disk.latest().state(), State::Undone);
}

#[test]
fn unknown_batches() {
    let disk = Disk::new();
    assert!(disk.engine.history().unwrap().next().is_none());
    for id in ["", "nope", "../x"] {
        assert!(disk.engine.undo(id, &mut |_| Continue(())).is_err());
    }
}

#[test]
fn copies_keep_times() {
    let disk = Disk::new();
    disk.write("d/a", "a");
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let file = fs::File::options()
        .write(true)
        .open(disk.at("d/a"))
        .unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    let folder = fs::metadata(disk.at("d")).unwrap().modified().unwrap();
    disk.apply(Conflict::Stop, vec![disk.cp("d", "e")]);
    let time = |p: &str| fs::metadata(disk.at(p)).unwrap().modified().unwrap();
    assert_eq!(time("e/a"), old);
    assert_eq!(time("e"), folder);
}

#[test]
fn folders_that_move_while_files_go_into_them() {
    let disk = Disk::new();
    for i in 0..4 {
        disk.write(&format!("in/{i}"), &i.to_string());
    }
    disk.write("a/old", "old");
    let before = disk.all();
    let report = disk.apply(
        Conflict::Stop,
        vec![
            disk.mv("in/0", "a/0"),
            disk.mv("a", "b"),
            disk.mkdir("a"),
            disk.mv("in/1", "a/1"),
            disk.mv("in/2", "b/2"),
            disk.rm("a"),
            disk.cp("in/3", "a/3"),
        ],
    );
    assert_eq!(disk.read("b/0").unwrap(), "0");
    assert_eq!(disk.read("b/2").unwrap(), "2");
    assert_eq!(disk.read("a/3").unwrap(), "3");
    assert!(!disk.there("a/1") && !disk.there("a/2"));
    let left = disk.undo(&report.id);
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(disk.all(), before);
}

#[test]
fn a_folder_that_changes_during_a_copy_is_noticed() {
    for added in ["d/new", "d/a"] {
        let disk = Disk::new();
        disk.write("d/a", "a");
        disk.write("d/z", "z");
        let prepared = disk.prepare(Conflict::Stop, vec![disk.cp("d", "copy")]);
        let mut calls = 0;
        let report = disk.engine.apply(prepared, "tester", &mut |_| {
            calls += 1;
            if calls == 3 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                disk.write(added, "changed");
                disk.write("d/new", "changed");
            }
            Continue(())
        });
        let failed = report.unwrap().failed.unwrap();
        assert!(matches!(failed.why, Why::Changed), "{failed}");
        assert!(!disk.there("copy"));
        let parts = fs::read_dir(disk.root.path()).unwrap();
        assert!(
            !parts
                .flatten()
                .any(|e| e.file_name().to_string_lossy().ends_with(".part"))
        );
    }
}

#[test]
fn folders_with_many_files() {
    let disk = Disk::new();
    for folder in ["d/a", "d/b", "d/b/c"] {
        for i in 0..150 {
            disk.write(&format!("{folder}/{i}.txt"), &format!("{folder} {i}"));
        }
    }
    let before = disk.all();
    let copied = disk.apply(Conflict::Stop, vec![disk.cp("d", "copy")]);
    for folder in ["a", "b", "b/c"] {
        let (from, to) = (disk.at("d").join(folder), disk.at("copy").join(folder));
        let time = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
        assert_eq!(time(&from), time(&to));
        for i in 0..150 {
            let read = |path: &Path| fs::read(path.join(format!("{i}.txt"))).unwrap();
            assert_eq!(read(&from), read(&to));
        }
    }
    let trashed = disk.apply(Conflict::Stop, vec![disk.rm("d"), disk.rm("copy/a/1.txt")]);
    assert!(!disk.there("d") && !disk.there("copy/a/1.txt"));
    assert!(disk.undo(&trashed.id).is_empty());
    assert!(disk.undo(&copied.id).is_empty());
    assert_eq!(disk.all(), before);
}

#[cfg(windows)]
#[test]
fn names_come_back_as_they_were() {
    let disk = Disk::new();
    for i in 0..40 {
        disk.write(&format!("Photo {i}.JPG"), "x");
    }
    let before = disk.all();
    let moves = (0..40).map(|i| disk.mv(&format!("photo {i}.jpg"), &format!("new/{i}.jpg")));
    let report = disk.apply(Conflict::Stop, moves.collect());
    assert!(disk.undo(&report.id).is_empty());
    assert_eq!(disk.all(), before);
    disk.write("other.jpg", "other");
    let taken = disk.all();
    let replaced = disk.apply(Conflict::Replace, vec![disk.mv("other.jpg", "PHOTO 1.jpg")]);
    assert!(disk.undo(&replaced.id).is_empty());
    assert_eq!(disk.all(), taken);
    fs::remove_file(disk.at("other.jpg")).unwrap();
    let itself = disk.prepare(
        Conflict::Replace,
        vec![disk.cp("Photo 2.JPG", "photo 2.jpg")],
    );
    assert!(matches!(itself.problems[0].error.why, Why::Exists));
    let trash = (0..40).map(|i| disk.rm(&format!("PHOTO {i}.jpg")));
    let report = disk.apply(Conflict::Stop, trash.collect());
    assert!(disk.undo(&report.id).is_empty());
    assert_eq!(disk.all(), before);
}

/// Read-only is 1 and hidden is 2.
#[cfg(windows)]
fn attributes(path: &Path) -> u32 {
    use std::os::windows::fs::MetadataExt;
    fs::symlink_metadata(path).unwrap().file_attributes() & 3
}

#[cfg(windows)]
#[test]
fn folders_keep_their_attributes() {
    let disk = Disk::new();
    disk.write("d/hidden/a.txt", "a");
    disk.write("d/b.txt", "b");
    for (path, marks) in [("d/b.txt", &["+R"][..]), ("d/hidden", &["+H", "+R"])] {
        let mut attrib = std::process::Command::new("attrib");
        let path = disk.at(path).to_string_lossy().replace('/', r"\");
        assert!(attrib.args(marks).arg(path).status().unwrap().success());
    }
    let before = disk.all();
    assert_eq!(attributes(&disk.at("d/hidden")), 3);
    let copied = disk.apply(Conflict::Stop, vec![disk.cp("d", "copy")]);
    assert_eq!(attributes(&disk.at("copy/hidden")), 3);
    assert!(disk.undo(&copied.id).is_empty());

    // The build machines have a second drive.
    let Ok(other) = tempfile::tempdir_in(r"D:\") else {
        return;
    };
    let (from, to) = (disk.at("d"), other.path().join("d"));
    let op = Op::Move {
        from,
        to: to.clone(),
    };
    let moved = disk.apply(Conflict::Stop, vec![op]);
    assert!(!disk.there("d"));
    assert_eq!(attributes(&to.join("hidden")), 3);
    assert_eq!(attributes(&to.join("b.txt")), 1);
    assert!(disk.undo(&moved.id).is_empty());
    assert_eq!(attributes(&disk.at("d/hidden")), 3);
    assert_eq!(disk.all(), before);
}

#[cfg(windows)]
#[test]
fn only_the_case_changes() {
    let disk = Disk::new();
    disk.write("a.txt", "a");
    disk.apply(Conflict::Stop, vec![disk.mv("a.txt", "A.txt")]);
    let names = nabu_engine::list(disk.root.path()).unwrap();
    assert!(names.iter().any(|e| e.name == "A.txt"));
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    use super::*;

    #[test]
    fn links_are_moved_not_followed() {
        let disk = Disk::new();
        disk.write("real/a", "a");
        symlink(disk.at("real"), disk.at("link")).unwrap();
        symlink("nowhere", disk.at("real/broken")).unwrap();
        disk.apply(
            Conflict::Stop,
            vec![
                disk.cp("real", "copy"),
                disk.cp("link", "link2"),
                disk.rm("link"),
            ],
        );
        assert_eq!(
            fs::read_link(disk.at("copy/broken")).unwrap(),
            Path::new("nowhere")
        );
        assert_eq!(fs::read_link(disk.at("link2")).unwrap(), disk.at("real"));
        assert_eq!(disk.read("real/a").unwrap(), "a");
        // Through a link, the folder would go inside itself.
        assert!(matches!(
            disk.problem(disk.mv("real", "link2/x")),
            Why::IntoItself
        ));
    }

    #[test]
    fn odd_names_survive() {
        let disk = Disk::new();
        let odd = disk.root.path().join(OsStr::from_bytes(b"caf\xe9\n.txt"));
        fs::write(&odd, "odd").unwrap();
        let report = disk.apply(Conflict::Stop, vec![Op::Trash { path: odd.clone() }]);
        assert!(!odd.exists());
        assert!(disk.undo(&report.id).is_empty());
        assert_eq!(fs::read_to_string(&odd).unwrap(), "odd");
    }

    #[test]
    fn the_trash_follows_the_standard() {
        let disk = Disk::new();
        disk.write("a b.txt", "1");
        disk.apply(Conflict::Stop, vec![disk.rm("a b.txt")]);
        disk.write("a b.txt", "2");
        disk.apply(Conflict::Stop, vec![disk.rm("a b.txt")]);
        assert_eq!(disk.read("Trash/files/a b.txt").unwrap(), "1");
        assert_eq!(disk.read("Trash/files/a b.txt.2").unwrap(), "2");
        let info = disk.read("Trash/info/a b.txt.2.trashinfo").unwrap();
        let lines: Vec<&str> = info.lines().collect();
        assert_eq!(lines[0], "[Trash Info]");
        assert!(lines[1].starts_with("Path=/") && lines[1].ends_with("/a%20b.txt"));
        assert!(lines[2].starts_with("DeletionDate=20") && lines[2].len() == 32);
        let mode = fs::metadata(disk.at("Trash/files"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn pipes_are_not_copied() {
        let disk = Disk::new();
        let _socket = std::os::unix::net::UnixListener::bind(disk.at("s")).unwrap();
        assert!(matches!(disk.problem(disk.cp("s", "s2")), Why::Special));
    }

    #[test]
    fn between_drives() {
        let disk = Disk::new();
        let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
            return;
        };
        let device = |p: &Path| fs::metadata(p).unwrap().dev();
        if device(other.path()) == device(disk.root.path()) {
            return;
        }
        disk.write("d/a", "a");
        disk.write("d/deep/b", "b");
        symlink("a", disk.at("d/link")).unwrap();
        fs::set_permissions(disk.at("d/a"), fs::Permissions::from_mode(0o640)).unwrap();
        let before = disk.all();
        let there = other.path().join("d");
        let ops = vec![
            Op::Move {
                from: disk.at("d"),
                to: there.clone(),
            },
            Op::Trash {
                path: there.join("deep"),
            },
        ];
        let report = disk.apply(Conflict::Stop, ops);
        assert!(!disk.there("d") && !there.join("deep").exists());
        assert_eq!(fs::read_link(there.join("link")).unwrap(), Path::new("a"));
        let mode = fs::metadata(there.join("a")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 1);

        let left = disk.undo(&report.id);
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(disk.all(), before);
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
        let trash = PathBuf::from(format!(
            "/dev/shm/.Trash-{}",
            rustix::process::getuid().as_raw()
        ));
        for folder in ["files", "info", ""] {
            let _ = fs::remove_dir(trash.join(folder));
        }
    }

    #[test]
    fn nothing_goes_through_a_link_that_the_plan_moves() {
        for make in [Disk::mv, Disk::cp] {
            let disk = Disk::new();
            disk.write("file", "text");
            disk.write("outside/x", "x");
            fs::create_dir(disk.at("d")).unwrap();
            std::os::unix::fs::symlink(disk.at("outside"), disk.at("d/link")).unwrap();
            for (from, to, into) in [("d/link", "new", "new/file"), ("d", "e", "e/link/file")] {
                let ops = vec![make(&disk, from, to), disk.cp("file", into)];
                let problems = disk.prepare(Conflict::Stop, ops).problems;
                assert!(
                    matches!(problems[..], [ref p] if matches!(p.error.why, Why::NotAFolder)),
                    "{into} {problems:?}"
                );
            }
        }
    }

    #[test]
    fn holes_stay_holes() {
        use std::os::unix::fs::FileExt;
        let disk = Disk::new();
        let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
            return;
        };
        let file = fs::File::create(disk.at("holes")).unwrap();
        file.write_all_at(b"middle", 5 << 20).unwrap();
        file.set_len(64 << 20).unwrap();
        for to in [disk.at("copy"), other.path().join("copy")] {
            let op = Op::Copy {
                from: disk.at("holes"),
                to: to.clone(),
            };
            disk.apply(Conflict::Stop, vec![op]);
            assert!(fs::read(&to).unwrap() == fs::read(disk.at("holes")).unwrap());
            assert!(fs::metadata(&to).unwrap().blocks() * 512 < 1 << 20);
        }
    }

    #[test]
    fn many_files_are_planned_quickly() {
        let disk = Disk::new();
        fs::create_dir(disk.at("in")).unwrap();
        let count = 5000;
        for i in 0..count {
            fs::write(disk.at(&format!("in/{i}")), "").unwrap();
        }
        let ops = (0..count)
            .map(|i| disk.mv(&format!("in/{i}"), &format!("out/{}/{i}", i % 50)))
            .collect();
        let start = std::time::Instant::now();
        let report = disk.apply(Conflict::Stop, ops);
        assert!(disk.undo(&report.id).is_empty());
        assert_eq!(fs::read_dir(disk.at("in")).unwrap().count(), count);
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }
}
