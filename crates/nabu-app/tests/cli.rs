use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// Runs `nabu` with a home folder of its own.
fn nabu(home: &Path, args: &[&str], input: &str) -> (i32, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_nabu"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home.join("Roaming"))
        .env("LOCALAPPDATA", home.join("Local"))
        .env_remove("XDG_STATE_HOME")
        .env_remove("XDG_DATA_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let out = child.wait_with_output().unwrap();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    (
        out.status.code().unwrap(),
        text(out.stdout),
        text(out.stderr),
    )
}

#[test]
fn from_the_command_line() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let run = |args: &[&str]| nabu(home, args, "");
    for name in ["a10.txt", "a2.txt"] {
        fs::write(home.join(name), name).unwrap();
    }
    if cfg!(unix) {
        fs::write(home.join(".secret"), "").unwrap();
    }

    let (code, out, _) = run(&["list", "--json"]);
    let list: Value = serde_json::from_str(&out).unwrap();
    let names: Vec<_> = list["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| &e["name"])
        .collect();
    assert_eq!(
        (code, names),
        (0, vec![&Value::from("a2.txt"), &Value::from("a10.txt")])
    );

    let (code, out, _) = run(&["move", "a2.txt", "a10.txt", "texts", "--dry-run"]);
    assert_eq!((code, out.lines().count()), (0, 3), "{out}");
    assert!(!home.join("texts").exists());

    assert_eq!(run(&["move", "a2.txt", "a10.txt", "texts"]).0, 0);
    assert_eq!(run(&["trash", "texts/../texts/a2.txt"]).0, 0);
    assert!(!home.join("texts/a2.txt").exists());
    if cfg!(unix) {
        assert!(home.join(".local/share/Trash/files/a2.txt").exists());
    }

    let (_, out, _) = run(&["history", "--json"]);
    let history: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(history["batches"][1]["steps"][0]["op"], "mkdir");
    assert_eq!(history["batches"][1]["who"], "you");

    assert_eq!(run(&["undo"]).0, 0);
    assert!(home.join("texts/a2.txt").exists());
    assert_eq!(run(&["undo"]).0, 0);
    assert!(home.join("a2.txt").exists() && !home.join("texts").exists());
    assert_eq!(run(&["undo"]).0, 2);

    for args in [
        &["trash", "."][..],
        &["trash", ".."],
        &["trash", "/"],
        &["move", ".", "/x"],
    ] {
        let (code, _, error) = run(args);
        assert_eq!(code, 1, "{args:?} {error}");
    }
    assert!(home.join("a2.txt").exists());
    assert_eq!(run(&["move", "a2.txt", "new/"]).0, 0);
    assert!(home.join("new/a2.txt").exists());
    assert_eq!(run(&["fly"]).0, 64);
}

#[cfg(windows)]
#[test]
fn patterns_in_windows_terminals() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    for name in ["a.txt", "b.txt", "c.jpg"] {
        fs::write(home.join(name), name).unwrap();
    }
    assert_eq!(nabu(home, &["copy", "*.txt", "texts"], "").0, 0);
    assert!(home.join("texts/a.txt").exists() && home.join("texts/b.txt").exists());
    assert!(!home.join("texts/c.jpg").exists());
    assert_eq!(nabu(home, &["move", "C.JPG", "pictures/"], "").0, 0);
    let moved = fs::read_dir(home.join("pictures")).unwrap().next();
    assert_eq!(moved.unwrap().unwrap().file_name(), "c.jpg");
    let (code, _, error) = nabu(home, &["trash", "*.png"], "");
    assert!(code == 1 && error.contains("nothing matches"), "{error}");
}

#[test]
fn plans_need_a_yes() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    fs::write(home.join("a"), "a").unwrap();
    let op = json!({"op": "move", "from": home.join("a"), "to": home.join("b")});
    let plan = json!({"title": "Tidy up", "ops": [op]}).to_string();
    let (code, out, error) = nabu(home, &["apply", "-"], &plan);
    assert_eq!(code, 1);
    assert!(
        out.contains("Tidy up") && error.contains("--yes"),
        "{out}{error}"
    );
    assert!(home.join("a").exists());

    assert_eq!(nabu(home, &["apply", "-", "--yes"], &plan).0, 0);
    assert!(home.join("b").exists());

    let typo = plan.replace("\"ops\"", "\"on_conflit\": \"skip\", \"ops\"");
    assert_eq!(nabu(home, &["apply", "-", "--yes"], &typo).0, 1);
}

/// Killing Nabu at any moment must leave a batch that can be undone completely.
#[cfg(target_os = "linux")]
#[test]
fn killed_at_any_moment() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let count = 3000;
    fs::create_dir(home.join("in")).unwrap();
    for i in 0..count {
        fs::write(home.join(format!("in/{i}")), i.to_string()).unwrap();
    }
    let all = || fs::read_dir(home.join("in")).unwrap().count();
    let mut stopped_halfway = 0;
    for (round, command) in ["move", "trash"].iter().cycle().take(16).enumerate() {
        let paths = (0..count).map(|i| format!("in/{i}"));
        let to = (*command == "move").then(|| "out/".to_string());
        let mut child = Command::new(env!("CARGO_BIN_EXE_nabu"))
            .arg(command)
            .args(paths.chain(to))
            .current_dir(home)
            .env("HOME", home)
            .env_remove("XDG_STATE_HOME")
            .env_remove("XDG_DATA_HOME")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        while home.join("in/0").exists() && child.try_wait().unwrap().is_none() {}
        std::thread::sleep(std::time::Duration::from_millis(round as u64 * 3));
        child.kill().unwrap();
        child.wait().unwrap();
        let left = all();
        stopped_halfway += usize::from(left > 0 && left < count);
        let (code, out, error) = nabu(home, &["undo"], "");
        // A trash step that was cut off cannot name its file, and undo has to say so.
        let unclear = error.contains("check it by hand");
        assert!(
            code == 0 || (*command == "trash" && unclear),
            "{out}{error}"
        );
        for file in fs::read_dir(home.join(".local/share/Trash/files"))
            .into_iter()
            .flatten()
        {
            let file = file.unwrap().path();
            fs::rename(&file, home.join("in").join(file.file_name().unwrap())).unwrap();
        }
        assert_eq!(all(), count, "{command} {out}{error}");
        let _ = fs::remove_dir_all(home.join(".local/share/Trash"));
    }
    assert!(
        stopped_halfway > 3,
        "stopped halfway {stopped_halfway} times"
    );
}
