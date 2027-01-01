use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nabu_engine::{Conflict, Entry, Kind, Op};
use nabu_ui::{
    Assets, Clock, Command, Ended, Frame, HEIGHT, Key, MouseButton, Page, Press, Proposal,
    ThemeMode, Ui, WIDTH, paint,
};

const HOME: &str = "/home/mira";

fn at(path: &str) -> PathBuf {
    path.split('/')
        .fold(PathBuf::from(HOME), |p, part| p.join(part))
}

fn entry(name: &str, folder: bool) -> Entry {
    Entry {
        name: name.into(),
        kind: if folder { Kind::Folder } else { Kind::File },
        folder,
        size: 10,
        modified: Some(0),
        hidden: name.starts_with('.'),
    }
}

/// A window that shows a folder with some files.
fn ui() -> Ui {
    let mut ui = Ui::new(ThemeMode::Dark, HOME.into(), HOME.into(), |_| {
        Clock::default()
    });
    let entries = vec![
        entry("Archive", true),
        entry("Music", true),
        entry(".secret", false),
        entry("a.txt", false),
        entry("b.txt", false),
        entry("c.txt", false),
    ];
    ui.take_commands();
    ui.listed(ui.pane().id, Path::new(HOME), Ok(entries));
    ui
}

fn key(ui: &mut Ui, key: Key) -> Vec<Command> {
    with(ui, key, false, false)
}

fn with(ui: &mut Ui, key: Key, control: bool, shift: bool) -> Vec<Command> {
    ui.press(Press {
        key: Some(key),
        control,
        shift,
        ..Press::default()
    });
    ui.take_commands()
}

fn say(ui: &mut Ui, text: &str) {
    for c in text.chars() {
        ui.press(Press {
            key: c.is_ascii().then_some(Key::Char(c)),
            text: Some(c),
            ..Press::default()
        });
    }
}

fn draw(ui: &mut Ui) {
    let mut pixels = vec![0; (WIDTH * HEIGHT * 4) as usize];
    let mut frame = Frame {
        pixels: &mut pixels,
        width: WIDTH,
        height: HEIGHT,
        scale: 1.0,
    };
    paint(ui, &mut frame, &mut Assets::load());
}

fn tab_to(ui: &mut Ui, what: &str) {
    draw(ui);
    for _ in 0..40 {
        key(ui, Key::Tab);
        if format!("{:?}", ui.focus) == format!("Some({what})") {
            return;
        }
    }
    panic!("Tab does not reach {what}");
}

fn selected(ui: &Ui) -> Vec<String> {
    let paths = ui.pane().selected_paths();
    let name = |p: PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
    paths.into_iter().map(name).collect()
}

fn folder_of(commands: &[Command]) -> Option<&Path> {
    commands.iter().find_map(|c| match c {
        Command::List { folder, .. } => Some(folder.as_path()),
        _ => None,
    })
}

#[test]
fn typing_filters_and_enter_opens() {
    let mut ui = ui();
    assert_eq!(ui.pane().shown.len(), 5);
    say(&mut ui, "mus");
    assert_eq!(selected(&ui), ["Music"]);
    let asked = key(&mut ui, Key::Enter);
    assert_eq!(folder_of(&asked), Some(at("Music").as_path()));
    assert_eq!(ui.pane().folder, Path::new(HOME), "it waits for the files");

    let pane = ui.pane().id;
    ui.listed(pane, &at("Music"), Ok(vec![entry("song.mp3", false)]));
    assert_eq!(ui.pane().folder, at("Music"));
    assert!(ui.pane().filter.is_empty());

    let asked = key(&mut ui, Key::Backspace);
    assert_eq!(folder_of(&asked), Some(Path::new(HOME)));
}

#[test]
fn a_folder_that_cannot_be_opened_changes_nothing() {
    let mut ui = ui();
    say(&mut ui, "arch");
    key(&mut ui, Key::Enter);
    let pane = ui.pane().id;
    ui.listed(pane, &at("Archive"), Err("no access".to_string()));
    assert_eq!(ui.pane().folder, Path::new(HOME));
    assert!(ui.note.as_ref().is_some_and(|n| n.is_problem));
}

#[test]
fn several_files_with_the_keyboard() {
    let mut ui = ui();
    key(&mut ui, Key::End);
    assert_eq!(selected(&ui), ["c.txt"]);
    with(&mut ui, Key::Up, false, true);
    assert_eq!(selected(&ui), ["b.txt", "c.txt"]);
    let asked = key(&mut ui, Key::Delete);
    let trash = |name| Op::Trash { path: at(name) };
    let Command::Change { ops, conflict } = &asked[0] else {
        panic!("{asked:?}");
    };
    assert_eq!(ops, &[trash("b.txt"), trash("c.txt")]);
    assert_eq!(*conflict, Conflict::Stop);

    with(&mut ui, Key::Char('a'), true, false);
    assert_eq!(selected(&ui).len(), 5);
    key(&mut ui, Key::Escape);
    assert!(selected(&ui).is_empty());
}

#[test]
fn renaming_keeps_the_ending() {
    let mut ui = ui();
    say(&mut ui, "a.t");
    key(&mut ui, Key::F(2));
    say(&mut ui, "Über uns");
    let asked = key(&mut ui, Key::Enter);
    let Some(Command::Change { ops, .. }) = asked.first() else {
        panic!("{asked:?}");
    };
    let (from, to) = (at("a.txt"), at("Über uns.txt"));
    assert_eq!(ops, &[Op::Move { from, to }]);

    key(&mut ui, Key::F(2));
    say(&mut ui, "a/b");
    assert!(key(&mut ui, Key::Enter).is_empty());
    assert!(ui.note.as_ref().is_some_and(|n| n.is_problem));
}

#[test]
fn undo_is_for_the_last_change_of_this_window() {
    let mut ui = ui();
    let ended = |id: &str, is_undo| Ended {
        batch: Some(id.to_string()),
        text: "Done".to_string(),
        is_undo,
        ..Ended::default()
    };
    ui.ended(ended("one", false));
    ui.ended(ended("two", false));
    ui.take_commands();
    let undo = |ui: &mut Ui| with(ui, Key::Char('z'), true, false);
    assert_eq!(undo(&mut ui), [Command::Undo("two".to_string())]);
    ui.ended(ended("two", true));
    ui.take_commands();
    assert_eq!(undo(&mut ui), [Command::Undo("one".to_string())]);
    ui.ended(ended("one", true));
    ui.take_commands();
    undo(&mut ui);
    assert_eq!(ui.page, Page::History);
}

#[test]
fn a_taken_name_is_a_question() {
    let mut ui = ui();
    let (from, to) = (at("a.txt"), at("Archive/a.txt"));
    let ops = vec![Op::Move { from, to }];
    ui.conflict(ops.clone(), vec![at("Archive/a.txt")], false);
    assert!(key(&mut ui, Key::Escape).is_empty());
    assert!(ui.dialog.is_none());

    ui.conflict(ops.clone(), vec![at("Archive/a.txt")], false);
    let asked = key(&mut ui, Key::Enter);
    let conflict = Conflict::KeepBoth;
    assert_eq!(asked, [Command::Change { ops, conflict }]);
}

#[test]
fn steps_of_a_proposal_can_be_left_out() {
    let mut ui = ui();
    let steps = vec![
        Op::Move {
            from: at("a.txt"),
            to: at("Archive/a.txt"),
        },
        Op::Trash { path: at("b.txt") },
    ];
    ui.set_proposals(vec![Proposal {
        id: "k7f2".to_string(),
        at: 0,
        who: "agent".to_string(),
        title: "Tidy up".to_string(),
        steps,
        is_undo: false,
    }]);
    ui.take_commands();
    let side = ui.sides().iter().position(|s| s.label == "Proposals");
    tab_to(&mut ui, &format!("Side({})", side.unwrap()));
    key(&mut ui, Key::Enter);
    assert_eq!(ui.page, Page::Proposals);

    key(&mut ui, Key::Down);
    key(&mut ui, Key::Down);
    key(&mut ui, Key::Space);
    assert_eq!(ui.kept(&ui.proposals[0]), 1);
    tab_to(&mut ui, "Apply(0)");
    let (id, left_out) = ("k7f2".to_string(), vec![1]);
    assert_eq!(
        key(&mut ui, Key::Enter),
        [Command::Approve { id, left_out }]
    );
}

#[test]
fn shortcuts_for_files_rest_while_other_pages_are_shown() {
    let mut ui = ui();
    say(&mut ui, "a.t");
    with(&mut ui, Key::Char('z'), true, false);
    assert_eq!(ui.page, Page::History);
    ui.take_commands();
    assert!(key(&mut ui, Key::Delete).is_empty());
    assert!(key(&mut ui, Key::F(2)).is_empty() && ui.rename.is_none());
    key(&mut ui, Key::Escape);
    assert_eq!(ui.page, Page::Files);
}

#[test]
fn every_button_is_reached_with_the_keyboard() {
    let mut ui = ui();
    draw(&mut ui);
    let mut seen = Vec::new();
    loop {
        key(&mut ui, Key::Tab);
        let Some(focus) = ui.focus.clone() else { break };
        assert!(!seen.contains(&focus), "{focus:?} comes back too early");
        seen.push(focus);
    }
    let text = format!("{seen:?}");
    for part in ["Side", "Up", "Search", "Grid", "Split", "Menu", "Sort"] {
        assert!(text.contains(part), "{part} is not in {text}");
    }
}

#[test]
fn a_double_click_opens_and_a_drag_takes_the_selection_along() {
    let mut ui = ui();
    draw(&mut ui);
    let pane = ui.pane();
    let middle = |i: usize| {
        let rect = pane.rect(i, &ui.look);
        (rect.x + 60.0, rect.y + rect.h / 2.0)
    };
    let (folder, file) = (middle(0), middle(2));
    let now = Instant::now();
    let press = Press::default();

    ui.pointer_move(file.0, file.1);
    ui.pointer_down(MouseButton::Left, &press, now);
    assert!(
        !ui.pointer_move(file.0 + 2.0, file.1),
        "a shaky click is no drag"
    );
    ui.pointer_move(file.0 + 20.0, file.1);
    assert_eq!(ui.take_commands(), [Command::Drag(vec![at("a.txt")])]);
    assert!(
        !ui.drag_over(&[at("a.txt")], file.0, file.1),
        "it is already there"
    );
    assert!(ui.drag_over(&[at("a.txt")], folder.0, folder.1));
    ui.drag_leave();

    ui.pointer_move(folder.0, folder.1);
    for wait in [1000, 1100] {
        ui.pointer_down(MouseButton::Left, &press, now + Duration::from_millis(wait));
        ui.pointer_up();
    }
    let asked = ui.take_commands();
    assert_eq!(folder_of(&asked), Some(at("Archive").as_path()));
}
