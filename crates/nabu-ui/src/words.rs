use std::path::Path;

use nabu_engine::{Entry, Kind, Op, printable, shown, split};

use crate::icons::Icon;

/// A moment in the time zone of the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    pub year: i32,
    /// From 1.
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// As short as it can be while it is still clear which day is meant.
pub fn when(at: Clock, now: Clock) -> String {
    let time = format!("{:02}:{:02}", at.hour, at.minute);
    let month = MONTHS[usize::from(at.month.clamp(1, 12)) - 1];
    if (at.year, at.month, at.day) == (now.year, now.month, now.day) {
        time
    } else if at.year == now.year {
        format!("{} {month} {time}", at.day)
    } else {
        format!("{} {month} {}", at.day, at.year)
    }
}

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1023.95 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    let digits = usize::from(unit > 0);
    format!("{size:.digits$} {}", UNITS[unit])
}

pub fn count(n: usize, what: &str) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    format!("{out} {what}{}", if n == 1 { "" } else { "s" })
}

pub fn name_of(path: &Path) -> String {
    match split(path) {
        Some((_, name)) => printable(&name.to_string_lossy()),
        None => shown(path),
    }
}

/// The path with the home folder written as `~`.
pub fn tidy(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, shown(rest)),
        Err(_) => shown(path),
    }
}

/// What a file holds, going by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Folder,
    Picture,
    Music,
    Video,
    Text,
    Code,
    Archive,
    Other,
}

impl Sort {
    pub fn of(entry: &Entry) -> Self {
        if entry.folder {
            Self::Folder
        } else if entry.kind == Kind::Special {
            Self::Other
        } else {
            Self::of_name(Path::new(&entry.name))
        }
    }

    pub fn of_name(path: &Path) -> Self {
        let ending = path.extension().unwrap_or_default().to_string_lossy();
        match ending.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "svg" | "avif" | "heic" | "tif"
            | "tiff" | "ico" => Self::Picture,
            "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" | "aac" => Self::Music,
            "mp4" | "mkv" | "webm" | "mov" | "avi" => Self::Video,
            "txt" | "md" | "pdf" | "doc" | "docx" | "odt" | "rtf" | "csv" | "log" | "xlsx"
            | "ods" | "epub" | "tex" => Self::Text,
            "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "go" | "java"
            | "sh" | "ps1" | "html" | "css" | "json" | "toml" | "yaml" | "yml" | "xml" | "lua"
            | "kdl" | "qml" | "sql" => Self::Code,
            "zip" | "tar" | "gz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "tgz" | "deb" | "rpm" => {
                Self::Archive
            }
            _ => Self::Other,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Folder => Icon::Folder,
            Self::Picture => Icon::Picture,
            Self::Music => Icon::Music,
            Self::Video => Icon::Video,
            Self::Text => Icon::Document,
            Self::Code => Icon::Code,
            Self::Archive => Icon::Archive,
            Self::Other => Icon::File,
        }
    }
}

/// What steps do, such as "Moved 3 items to Documents".
pub fn describe(steps: &[Op]) -> String {
    let (mut moved, mut renamed, mut copied) = (Vec::new(), Vec::new(), Vec::new());
    let (mut trashed, mut made) = (Vec::new(), Vec::new());
    for step in steps {
        match step {
            Op::Move { from, to } if from.parent() == to.parent() => renamed.push((from, to)),
            Op::Move { from, to } => moved.push((from, to)),
            Op::Copy { from, to } => copied.push((from, to)),
            Op::Trash { path } => trashed.push(path),
            Op::Mkdir { path } => made.push(path),
        }
    }
    let mut parts = Vec::new();
    for (verb, all) in [("moved", &moved), ("copied", &copied)] {
        let Some((first, to)) = all.first() else {
            continue;
        };
        let into = to.parent();
        let what = match all.len() {
            1 => name_of(first),
            n => count(n, "item"),
        };
        match into.filter(|into| all.iter().all(|(_, to)| to.parent() == Some(into))) {
            Some(into) => parts.push(format!("{verb} {what} to {}", name_of(into))),
            None => parts.push(format!("{verb} {what}")),
        }
    }
    match &renamed[..] {
        [] => {}
        [(from, to)] => parts.push(format!("renamed {} to {}", name_of(from), name_of(to))),
        all => parts.push(format!("renamed {}", count(all.len(), "item"))),
    }
    match &trashed[..] {
        [] => {}
        [path] => parts.push(format!("trashed {}", name_of(path))),
        all => parts.push(format!("trashed {}", count(all.len(), "item"))),
    }
    match &made[..] {
        [] => {}
        [path] => parts.push(format!("created {}", name_of(path))),
        all => parts.push(format!("created {}", count(all.len(), "folder"))),
    }
    let mut text = parts.join(", ");
    if let Some(first) = text.get(..1) {
        let first = first.to_ascii_uppercase();
        text.replace_range(..1, &first);
    }
    text
}

/// What is going on while steps run, such as "Moving 3 items".
pub fn doing(steps: &[Op]) -> String {
    let verb = match steps.iter().find(|s| !matches!(s, Op::Mkdir { .. })) {
        None => return "Creating folders".to_string(),
        Some(Op::Move { from, to }) if from.parent() == to.parent() => "Renaming",
        Some(Op::Move { .. }) => "Moving",
        Some(Op::Copy { .. }) => "Copying",
        Some(_) => "Moving to the trash:",
    };
    format!("{verb} {}", count(steps.len(), "item"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_counts() {
        let shown = [0, 1023, 1024, 1_048_575, 5 << 30].map(size);
        assert_eq!(shown, ["0 B", "1023 B", "1.0 KiB", "1.0 MiB", "5.0 GiB"]);
        assert_eq!(count(1, "item"), "1 item");
        assert_eq!(count(1234567, "item"), "1,234,567 items");
    }

    #[test]
    fn dates_are_as_short_as_possible() {
        let clock = |year, month, day| Clock {
            year,
            month,
            day,
            hour: 9,
            minute: 5,
        };
        let now = clock(2027, 1, 1);
        assert_eq!(when(now, now), "09:05");
        assert_eq!(when(clock(2027, 3, 1), now), "1 Mar 09:05");
        assert_eq!(when(clock(2026, 12, 31), now), "31 Dec 2026");
    }

    #[test]
    fn steps_in_words() {
        let op = |from: &str, to: &str| Op::Move {
            from: from.into(),
            to: to.into(),
        };
        assert_eq!(describe(&[op("/a/x", "/a/y")]), "Renamed x to y");
        assert_eq!(
            describe(&[op("/a/x", "/b/x"), op("/a/y", "/b/y")]),
            "Moved 2 items to b"
        );
        let mixed = [
            Op::Mkdir { path: "/c".into() },
            op("/a/x", "/c/x"),
            op("/a/y", "/d/y"),
            Op::Trash {
                path: "/a/z".into(),
            },
        ];
        assert_eq!(describe(&mixed), "Moved 2 items, trashed z, created c");
    }
}
