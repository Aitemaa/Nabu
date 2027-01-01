use std::fs::{self, File};
use std::io::{BufRead, BufReader, Cursor, Read, Seek};
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use nabu_engine::Folders;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Reply;
use crate::dates;
use crate::guard::Guard;
use crate::selection;

const MOST_TEXT: usize = 48 * 1024;
const MOST_PICTURE: u64 = 200 << 20;
const PREVIEW: u32 = 768;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    path: Option<PathBuf>,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

pub fn list(guard: &Guard, ask: &List) -> Result<Reply, String> {
    let Some(path) = &ask.path else {
        return Ok(shared(guard).into());
    };
    let folder = guard.look(path)?;
    let mut entries = nabu_engine::list(&folder).map_err(|e| e.to_string())?;
    let all = entries.len();
    entries.retain(|e| !guard.is_private(&folder.join(&e.name), &e.name));
    let limit = ask.limit.unwrap_or(200).clamp(1, 1000);
    let shown: Vec<Value> = entries
        .iter()
        .skip(ask.offset)
        .take(limit)
        .map(|entry| {
            let mut row = json!({"name": entry.name.to_string_lossy()});
            if entry.folder {
                row["folder"] = true.into();
            } else {
                row["size"] = entry.size.into();
            }
            if entry.kind == nabu_engine::Kind::Link {
                row["link"] = true.into();
            }
            if let Some(at) = entry.modified {
                row["modified"] = dates::text(at).into();
            }
            if entry.name.to_str().is_none() {
                row["unusable_name"] = true.into();
            }
            row
        })
        .collect();
    let next = ask.offset.saturating_add(shown.len());
    let mut data = json!({
        "folder": folder.to_string_lossy(),
        "total": entries.len(),
        "entries": shown,
    });
    if next < entries.len() {
        data["next_offset"] = next.into();
    }
    if all > entries.len() {
        data["hidden_or_secret"] = (all - entries.len()).into();
    }
    Ok(data.into())
}

fn shared(guard: &Guard) -> Value {
    let folders: Vec<Value> = guard
        .shares
        .iter()
        .map(|s| json!({"path": s.path.to_string_lossy(), "level": s.level}))
        .collect();
    let mut data = json!({"shared_folders": folders});
    if guard.shares.is_empty() {
        data["next"] = "Nothing is shared yet. Ask the user to open a folder in Nabu and choose \
                        Share with agents, or to run: nabu share <folder>"
            .into();
    }
    data
}

pub fn selection(guard: &Guard, folders: &Folders) -> Result<Reply, String> {
    let open = selection::current(folders).ok_or("Nabu has no window open")?;
    let folder = guard
        .look(&open.folder)
        .map_err(|_| "the folder that is open in the window is not shared")?;
    let items: Vec<_> = open
        .items
        .iter()
        .filter(|item| guard.look(&item.0).is_ok())
        .map(|item| item.0.to_string_lossy())
        .collect();
    let mut data = json!({
        "folder": folder.to_string_lossy(),
        "selected": items,
        "total": open.total,
    });
    if items.len() < open.total {
        data["left_out"] =
            "Items that are hidden, secret, outside shared folders or beyond the first 1000".into();
    }
    Ok(data.into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Show {
    path: PathBuf,
    from_line: Option<usize>,
    lines: Option<usize>,
}

pub fn read(guard: &Guard, ask: &Show) -> Result<Reply, String> {
    let path = guard.look(&ask.path)?;
    let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("only files can be read. Use list for folders".into());
    }
    let problem = |e: std::io::Error| format!("cannot read the file: {e}");
    let mut file = File::open(&path).map_err(problem)?;
    let mut start = Vec::new();
    (&mut file)
        .take(8192)
        .read_to_end(&mut start)
        .map_err(problem)?;
    file.rewind().map_err(problem)?;
    let mut data = json!({"path": path.to_string_lossy(), "size": meta.len()});
    if start.contains(&0) {
        if meta.len() > MOST_PICTURE {
            return Err("this is not text, and too big for a preview".into());
        }
        let (image, width, height) = preview(&path).ok_or("this is not text or a picture")?;
        data["width"] = width.into();
        data["height"] = height.into();
        return Ok(Reply::Done {
            data,
            text: None,
            image: Some(image),
        });
    }
    let from = ask.from_line.unwrap_or(1).max(1);
    let count = ask.lines.unwrap_or(500).max(1);
    let part = lines(BufReader::with_capacity(1 << 16, file), from, count).map_err(problem)?;
    if part.count > 0 {
        data["from_line"] = from.into();
        data["to_line"] = (from + part.count - 1).into();
    }
    if part.more {
        data["next_line"] = (from + part.count).into();
    }
    if part.cut {
        data["last_line_is_cut"] = true.into();
    }
    Ok(Reply::Done {
        data,
        text: Some(String::from_utf8_lossy(&part.text).into_owned()),
        image: None,
    })
}

#[derive(Debug, Default, PartialEq)]
struct Part {
    text: Vec<u8>,
    count: usize,
    more: bool,
    cut: bool,
}

/// Takes whole lines while they fit, and the start of the first one when it is too long.
fn lines(mut input: impl BufRead, from: usize, count: usize) -> std::io::Result<Part> {
    let mut part = Part::default();
    let (mut line, mut started) = (1, 0);
    loop {
        let buffer = input.fill_buf()?;
        if buffer.is_empty() {
            if part.text.len() > started {
                part.count += 1;
            }
            return Ok(part);
        }
        let end = buffer.iter().position(|b| *b == b'\n');
        let length = end.map_or(buffer.len(), |at| at + 1);
        if line >= from + count {
            part.more = true;
            return Ok(part);
        }
        if line >= from {
            let room = MOST_TEXT - part.text.len();
            if length > room {
                if part.count > 0 {
                    part.text.truncate(started);
                } else {
                    part.text.extend_from_slice(&buffer[..room]);
                    part.cut = true;
                    part.count = 1;
                }
                part.more = true;
                return Ok(part);
            }
            part.text.extend_from_slice(&buffer[..length]);
        }
        input.consume(length);
        if end.is_some() {
            if line >= from {
                part.count += 1;
                started = part.text.len();
            }
            line += 1;
        }
    }
}

/// A small JPEG, and the size of the original.
fn preview(path: &Path) -> Option<(Vec<u8>, u32, u32)> {
    let mut picture = open_picture(path)?;
    let (width, height) = (picture.width(), picture.height());
    if width.max(height) > PREVIEW {
        picture = picture.thumbnail(PREVIEW, PREVIEW);
    }
    let mut out = Cursor::new(Vec::new());
    let encoder = JpegEncoder::new_with_quality(&mut out, 80);
    flat(picture).write_with_encoder(encoder).ok()?;
    Some((out.into_inner(), width, height))
}

/// A small version of a JPEG, PNG or WebP picture as RGBA, with its width and height.
pub fn thumbnail(path: &Path, side: u32) -> Option<(Vec<u8>, u32, u32)> {
    let mut picture = open_picture(path)?;
    if picture.width().max(picture.height()) > side {
        picture = picture.thumbnail(side, side);
    }
    let picture = picture.into_rgba8();
    let (width, height) = picture.dimensions();
    Some((picture.into_raw(), width, height))
}

fn open_picture(path: &Path) -> Option<DynamicImage> {
    let mut reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(turned);
    Some(picture)
}

/// Puts transparent pictures on white.
fn flat(picture: DynamicImage) -> DynamicImage {
    if !picture.color().has_alpha() {
        return picture.into_rgb8().into();
    }
    let picture = picture.into_rgba8();
    image::RgbImage::from_fn(picture.width(), picture.height(), |x, y| {
        let [r, g, b, a] = picture.get_pixel(x, y).0.map(u16::from);
        image::Rgb([r, g, b].map(|c| ((c * a + 255 * (255 - a)) / 255) as u8))
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(text: &str, from: usize, count: usize) -> (String, usize, bool, bool) {
        let part = lines(BufReader::with_capacity(3, text.as_bytes()), from, count).unwrap();
        let text = String::from_utf8(part.text).unwrap();
        (text, part.count, part.more, part.cut)
    }

    #[test]
    fn parts_of_text() {
        let text = "one\ntwo\nthree";
        assert_eq!(part(text, 1, 9), (text.into(), 3, false, false));
        assert_eq!(part(text, 1, 2), ("one\ntwo\n".into(), 2, true, false));
        assert_eq!(part(text, 3, 1), ("three".into(), 1, false, false));
        assert_eq!(part(text, 4, 1), (String::new(), 0, false, false));
        assert_eq!(part("", 1, 1), (String::new(), 0, false, false));
        assert_eq!(part("a\n", 1, 1), ("a\n".into(), 1, false, false));
    }

    #[test]
    fn long_lines() {
        let long = "x".repeat(MOST_TEXT + 10);
        let (text, count, more, cut) = part(&format!("{long}\nend"), 1, 5);
        assert_eq!((text.len(), count, more, cut), (MOST_TEXT, 1, true, true));
        let (text, count, more, cut) = part(&format!("a\n{long}"), 1, 5);
        assert_eq!((text.as_str(), count, more, cut), ("a\n", 1, true, false));
    }
}
