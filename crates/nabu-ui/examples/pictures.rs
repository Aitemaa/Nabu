//! Writes pictures of the window with made-up files: cargo run -p nabu-ui --example pictures -- <folder>

use std::path::{Path, PathBuf};
use std::time::Instant;

use nabu_engine::{Entry, Kind, Op};
use nabu_ui::{
    Access, Assets, Clock, Command, Frame, Icon, Job, Key, MouseButton, Note, Pixmap, Press,
    Proposal, Side, Target, ThemeMode, Ui, paint, wanted_pictures,
};

const HOME: &str = "/home/mira";
const NOW: u64 = 1_798_801_200;

fn clock(at: u64) -> Clock {
    let days = NOW.saturating_sub(at) / 86_400;
    let (year, month, day) = match days {
        0 => (2027, 1, 1),
        1..=300 => (2026, 12 - (days / 30) as u8, 1 + (days % 28) as u8),
        _ => (2025, 6, 4),
    };
    Clock {
        year,
        month,
        day,
        hour: (at / 3600 % 24) as u8,
        minute: (at / 60 % 60) as u8,
    }
}

fn entry(name: &str, size: u64, days: u64) -> Entry {
    let folder = size == 0;
    Entry {
        name: name.trim_end_matches('@').into(),
        kind: match (name.ends_with('@'), folder) {
            (true, _) => Kind::Link,
            (_, true) => Kind::Folder,
            _ => Kind::File,
        },
        folder,
        size,
        modified: Some(NOW - days * 86_400 - size % 40_000),
        hidden: name.starts_with('.'),
    }
}

fn downloads() -> Vec<Entry> {
    vec![
        entry("Camera", 0, 2),
        entry("Fonts", 0, 40),
        entry("Invoices", 0, 1),
        entry("Shared drive@", 0, 1),
        entry("archlinux-2026.12.01-x86_64.iso", 1_310_000_000, 31),
        entry("boarding pass.pdf", 182_400, 0),
        entry("budget 2027.ods", 48_200, 0),
        entry(
            "contract signed final version with all the appendices and notes from the meeting.pdf",
            2_400_000,
            3,
        ),
        entry("IMG_2041.jpg", 3_204_000, 2),
        entry("IMG_2042.jpg", 2_904_000, 2),
        entry("IMG_2043.jpg", 3_640_100, 2),
        entry("invoice-1182.pdf", 84_000, 6),
        entry("invoice-1183.pdf", 86_300, 6),
        entry("main.rs", 9_120, 12),
        entry("meeting.mp3", 24_300_000, 20),
        entry("notes.md", 2_100, 0),
        entry("old-site.tar.gz", 88_120_000, 400),
        entry("receipt.png", 420_000, 9),
        entry("trailer.mkv", 412_000_000, 15),
    ]
}

fn side(icon: Icon, label: &str, folder: &str) -> Side {
    Side {
        icon,
        label: label.into(),
        detail: String::new(),
        target: Target::Folder(Path::new(HOME).join(folder)),
        heading: None,
    }
}

fn open(theme: ThemeMode) -> Ui {
    let folder = PathBuf::from("/home/mira/Downloads");
    let mut ui = Ui::new(theme, HOME.into(), folder.clone(), clock);
    ui.now = clock(NOW);
    ui.places = vec![
        side(Icon::Home, "Home", ""),
        side(Icon::Desktop, "Desktop", "Desktop"),
        side(Icon::Document, "Documents", "Documents"),
        side(Icon::Download, "Downloads", "Downloads"),
        side(Icon::Picture, "Pictures", "Pictures"),
        side(Icon::Music, "Music", "Music"),
        side(Icon::Video, "Videos", "Videos"),
        side(Icon::Trash, "Trash", ".local/share/Trash/files"),
    ];
    ui.drives = [
        ("System", "/", "212 GiB free"),
        ("Backup", "/media/b", "1.4 TiB free"),
    ]
    .map(|(label, folder, detail)| Side {
        detail: detail.into(),
        ..side(Icon::Drive, label, folder)
    })
    .into();
    ui.shares = vec![
        (folder.clone(), Access::Ask),
        ("/home/mira/Projects".into(), Access::Read),
    ];
    answer(&mut ui);
    ui
}

fn answer(ui: &mut Ui) {
    for command in ui.take_commands() {
        if let Command::List { pane, folder } = command {
            ui.listed(pane, &folder, Ok(downloads()));
        }
    }
}

fn press(ui: &mut Ui, key: Key) {
    ui.press(Press {
        key: Some(key),
        ..Press::default()
    });
    answer(ui);
}

fn control(ui: &mut Ui, key: char) {
    ui.press(Press {
        key: Some(Key::Char(key)),
        control: true,
        ..Press::default()
    });
    answer(ui);
}

fn type_text(ui: &mut Ui, text: &str) {
    for c in text.chars() {
        ui.press(Press {
            key: Some(Key::Char(c)),
            text: Some(c),
            ..Press::default()
        });
    }
}

fn proposal() -> Proposal {
    let at = |p: &str| Path::new("/home/mira/Downloads").join(p);
    let to = |from: &str, to: &str| Op::Move {
        from: at(from),
        to: at(to),
    };
    Proposal {
        id: "k3xa".into(),
        at: NOW - 120,
        who: "agent (files-helper)".into(),
        title: "Sort Downloads by type".into(),
        steps: vec![
            Op::Mkdir { path: at("Photos") },
            to("IMG_2041.jpg", "Photos/2026-12-30 beach.jpg"),
            to("IMG_2042.jpg", "Photos/2026-12-30 harbour.jpg"),
            to("IMG_2043.jpg", "Photos/IMG_2043.jpg"),
            to("invoice-1182.pdf", "Invoices/invoice-1182.pdf"),
            to("invoice-1183.pdf", "Invoices/invoice-1183.pdf"),
            to("boarding pass.pdf", "Invoices/boarding pass.pdf"),
            Op::Trash {
                path: at("old-site.tar.gz"),
            },
        ],
        is_undo: false,
    }
}

struct Out {
    folder: PathBuf,
    assets: Assets,
}

impl Out {
    fn save(&mut self, name: &str, ui: &mut Ui, (w, h): (u32, u32), scale: f32) {
        let (width, height) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
        let mut pixels = Pixmap::new(width, height).unwrap();
        for _ in 0..2 {
            for (path, modified) in wanted_pictures(ui, &self.assets) {
                let picture = photo(modified);
                self.assets.add_picture(path, modified, Some(picture));
            }
            let mut frame = Frame {
                pixels: pixels.data_mut(),
                width,
                height,
                scale,
            };
            paint(ui, &mut frame, &mut self.assets);
        }
        let start = Instant::now();
        let mut frame = Frame {
            pixels: pixels.data_mut(),
            width,
            height,
            scale,
        };
        paint(ui, &mut frame, &mut self.assets);
        println!("{name}: {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
        pixels
            .save_png(self.folder.join(format!("{name}.png")))
            .unwrap();
    }
}

fn photo(seed: u64) -> Pixmap {
    let mut picture = Pixmap::new(176, 120).unwrap();
    let tint = (seed % 90) as u8;
    for (i, pixel) in picture
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        let y = i / 176;
        *pixel = if y < 70 {
            [120 + tint, 150 + y as u8 / 2, 170 + y as u8 / 2, 255]
        } else {
            [60 + tint / 2, 84, 70, 255]
        };
    }
    picture
}

fn main() {
    let folder = PathBuf::from(std::env::args_os().nth(1).expect("a folder"));
    std::fs::create_dir_all(&folder).unwrap();
    let mut out = Out {
        folder,
        assets: Assets::load(),
    };
    let normal = (nabu_ui::WIDTH, nabu_ui::HEIGHT);

    let mut ui = open(ThemeMode::Dark);
    ui.set_proposals(vec![proposal()]);
    for _ in 0..9 {
        press(&mut ui, Key::Down);
    }
    ui.press(Press {
        key: Some(Key::Down),
        shift: true,
        ..Press::default()
    });
    out.save("files", &mut ui, normal, 1.0);
    ui.theme = ThemeMode::Light;
    out.save("files-light", &mut ui, normal, 1.0);
    ui.theme = ThemeMode::Dark;

    press(&mut ui, Key::F(2));
    type_text(&mut ui, "");
    out.save("rename", &mut ui, normal, 1.0);
    press(&mut ui, Key::Escape);

    press(&mut ui, Key::Menu);
    press(&mut ui, Key::Down);
    out.save("menu", &mut ui, normal, 1.0);
    press(&mut ui, Key::Escape);
    type_text(&mut ui, "inv");
    ui.note = Some(Note {
        text: "Moved 3 items to Invoices".into(),
        is_problem: false,
        undo: Some("x".into()),
    });
    out.save("filter", &mut ui, normal, 1.0);
    press(&mut ui, Key::Escape);
    control(&mut ui, '2');
    out.save("grid", &mut ui, normal, 1.0);
    control(&mut ui, '1');
    control(&mut ui, 't');
    press(&mut ui, Key::F(3));
    ui.job = Some(Job {
        title: "Copying to Backup".into(),
        step: 3,
        steps: 12,
        bytes: 410_000_000,
        total: 1_310_000_000,
        is_stopping: false,
    });
    out.save("split", &mut ui, normal, 1.0);
    ui.job = None;

    let mut ui = open(ThemeMode::Dark);
    ui.set_proposals(vec![proposal()]);
    out.save("warm", &mut ui, normal, 1.0);
    ui.pointer_move(60.0, 399.0);
    ui.pointer_down(MouseButton::Left, &Press::default(), Instant::now());
    ui.pointer_up();
    for _ in 0..3 {
        press(&mut ui, Key::Down);
    }
    press(&mut ui, Key::Space);
    out.save("proposals", &mut ui, normal, 1.0);
    ui.theme = ThemeMode::Light;
    out.save("proposals-light", &mut ui, normal, 1.5);

    let mut ui = open(ThemeMode::Dark);
    out.save("warm", &mut ui, normal, 1.0);
    ui.press(Press {
        key: Some(Key::Char('n')),
        control: true,
        shift: true,
        ..Press::default()
    });
    out.save("new-folder", &mut ui, normal, 1.0);
    press(&mut ui, Key::Escape);
    ui.conflict(
        proposal().steps,
        vec!["/a/Camera".into(), "/a/Fonts".into()],
        true,
    );
    out.save("conflict", &mut ui, normal, 1.0);
    press(&mut ui, Key::Escape);
    control(&mut ui, 'a');
    press(&mut ui, Key::F(2));
    out.save("rename-many", &mut ui, normal, 1.0);
    press(&mut ui, Key::Escape);
    press(&mut ui, Key::F(1));
    out.save("help", &mut ui, normal, 1.0);
    press(&mut ui, Key::Escape);
    control(&mut ui, 'f');
    type_text(&mut ui, "invoice");
    let pane = 1;
    let found = vec![
        entry("invoice-1182.pdf", 84_000, 6),
        entry("Invoices/2025/invoice-0971.pdf", 84_000, 220),
        entry("Invoices/2026/invoice-1101.pdf", 91_000, 90),
    ];
    ui.found(pane, "invoice", found, true, false);
    out.save("search", &mut ui, normal, 1.0);
    press(&mut ui, Key::Escape);
    out.save(
        "small",
        &mut ui,
        (nabu_ui::MIN_WIDTH, nabu_ui::MIN_HEIGHT),
        2.0,
    );
}
