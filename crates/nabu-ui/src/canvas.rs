use std::collections::{HashMap, HashSet};
use std::path::{Path as FilePath, PathBuf};

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapMut, PixmapPaint,
    Stroke, Transform,
};

use crate::icons::{self, Icon};
use crate::theme::Rgba;

const BUILT_IN: usize = 3;
const MOST_GLYPHS: usize = 6000;
const MOST_PICTURE_BYTES: usize = 24 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
}

#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub size: f32,
    pub line: f32,
    pub weight: Weight,
}

impl Style {
    pub const fn regular(size: f32, line: f32) -> Self {
        Self::new(size, line, Weight::Regular)
    }

    pub const fn medium(size: f32, line: f32) -> Self {
        Self::new(size, line, Weight::Medium)
    }

    pub const fn title(size: f32, line: f32) -> Self {
        Self::new(size, line, Weight::SemiBold)
    }

    const fn new(size: f32, line: f32, weight: Weight) -> Self {
        Self { size, line, weight }
    }

    pub const fn lined(self, line: f32) -> Self {
        Self { line, ..self }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub const fn right(&self) -> f32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub const fn grow(&self, by: f32) -> Self {
        Self::new(
            self.x - by,
            self.y - by,
            self.w + by * 2.0,
            self.h + by * 2.0,
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    c: char,
    weight: Weight,
    /// In sixteenths of a pixel.
    size: u16,
    /// The position between two pixels, in quarters.
    shift: u8,
}

struct Glyph {
    left: i32,
    top: i32,
    width: usize,
    cover: Box<[u8]>,
}

struct Picture {
    modified: u64,
    pixels: Option<Pixmap>,
    used: u64,
}

/// Fonts and pictures that stay loaded between two frames.
pub struct Assets {
    fonts: Vec<FontRef<'static>>,
    advances: HashMap<(char, Weight), (usize, f32)>,
    glyphs: HashMap<GlyphKey, Glyph>,
    missing: HashSet<char>,
    asked: HashSet<char>,
    pictures: HashMap<PathBuf, Picture>,
    frame: u64,
}

impl Assets {
    pub fn load() -> Self {
        let font = |bytes: &'static [u8]| FontRef::try_from_slice(bytes).expect("built-in font");
        Self {
            fonts: vec![
                font(include_bytes!("../../../assets/fonts/Archivo-Regular.ttf")),
                font(include_bytes!("../../../assets/fonts/Archivo-Medium.ttf")),
                font(include_bytes!(
                    "../../../assets/fonts/ArchivoSemiExpanded-SemiBold.ttf"
                )),
            ],
            advances: HashMap::new(),
            glyphs: HashMap::new(),
            missing: HashSet::new(),
            asked: HashSet::new(),
            pictures: HashMap::new(),
            frame: 0,
        }
    }

    /// Characters that no loaded font has, each of them once.
    pub fn missing(&mut self) -> Vec<char> {
        let new: Vec<char> = self.missing.drain().collect();
        self.asked.extend(&new);
        new
    }

    /// Adds a font for characters that the others do not have.
    pub fn add_font(&mut self, bytes: &'static [u8], index: u32) -> bool {
        let Ok(font) = FontRef::try_from_slice_and_index(bytes, index) else {
            return false;
        };
        self.fonts.push(font);
        self.advances.clear();
        self.glyphs.clear();
        self.asked.clear();
        true
    }

    /// Whether a picture still has to be made for this version of a file.
    pub fn needs_picture(&self, path: &FilePath, modified: u64) -> bool {
        self.pictures
            .get(path)
            .is_none_or(|p| p.modified != modified)
    }

    /// Keeps the picture of a file. `None` means that it has none.
    pub fn add_picture(&mut self, path: PathBuf, modified: u64, pixels: Option<Pixmap>) {
        let used = self.frame;
        self.pictures.insert(
            path,
            Picture {
                modified,
                pixels,
                used,
            },
        );
        let bytes = |p: &Picture| p.pixels.as_ref().map_or(64, |p| p.data().len());
        let mut total: usize = self.pictures.values().map(bytes).sum();
        while total > MOST_PICTURE_BYTES {
            let oldest = self
                .pictures
                .iter()
                .filter(|(_, p)| p.used < self.frame)
                .min_by_key(|(_, p)| p.used)
                .map(|(path, _)| path.clone());
            let Some(old) = oldest.and_then(|path| self.pictures.remove(&path)) else {
                break;
            };
            total -= bytes(&old);
        }
    }

    fn font_for(&mut self, c: char, weight: Weight) -> (usize, f32) {
        if let Some(known) = self.advances.get(&(c, weight)) {
            return *known;
        }
        let has = |i: &usize| self.fonts[*i].glyph_id(c).0 != 0;
        let found = Some(weight as usize)
            .into_iter()
            .chain(BUILT_IN..self.fonts.len())
            .find(has);
        if found.is_none() && !self.asked.contains(&c) {
            self.missing.insert(c);
        }
        let index = found.unwrap_or(weight as usize);
        let font = &self.fonts[index];
        let units = font.units_per_em().unwrap_or(1000.0);
        let known = (index, font.h_advance_unscaled(font.glyph_id(c)) / units);
        self.advances.insert((c, weight), known);
        known
    }

    fn glyph(&mut self, key: GlyphKey) -> &Glyph {
        if self.glyphs.len() > MOST_GLYPHS {
            self.glyphs.clear();
        }
        let (index, _) = self.font_for(key.c, key.weight);
        let font = &self.fonts[index];
        self.glyphs.entry(key).or_insert_with(|| {
            let scale = em(font, f32::from(key.size) / 16.0);
            let at = point(f32::from(key.shift) / 4.0, 0.0);
            let glyph = font.glyph_id(key.c).with_scale_and_position(scale, at);
            let Some(outline) = font.outline_glyph(glyph) else {
                return Glyph {
                    left: 0,
                    top: 0,
                    width: 0,
                    cover: Box::default(),
                };
            };
            let bounds = outline.px_bounds();
            let (width, height) = (bounds.width() as usize, bounds.height() as usize);
            let mut cover = vec![0; width * height].into_boxed_slice();
            outline.draw(|x, y, c| {
                if let Some(pixel) = cover.get_mut(y as usize * width + x as usize) {
                    *pixel = (c.min(1.0) * 255.0) as u8;
                }
            });
            Glyph {
                left: bounds.min.x as i32,
                top: bounds.min.y as i32,
                width,
                cover,
            }
        })
    }
}

pub struct Canvas<'a> {
    pixmap: PixmapMut<'a>,
    assets: &'a mut Assets,
    scale: f32,
}

impl<'a> Canvas<'a> {
    pub fn new(pixmap: PixmapMut<'a>, assets: &'a mut Assets, scale: f32) -> Self {
        assets.frame += 1;
        Self {
            pixmap,
            assets,
            scale,
        }
    }

    pub fn clear(&mut self, color: Rgba) {
        self.pixmap.fill(to_color(color));
    }

    pub fn fill(&mut self, rect: Rect, radius: f32, color: Rgba) {
        if radius == 0.0 && color.a == 255 {
            self.fill_rows(rect, color);
        } else if let Some(path) = rounded(self.snap(rect), radius * self.scale) {
            self.fill_path(&path, color);
        }
    }

    fn fill_rows(&mut self, rect: Rect, color: Rgba) {
        let rect = self.snap(rect);
        let (width, height) = (self.pixmap.width() as usize, self.pixmap.height() as usize);
        let within = |v: f32, most: usize| (v.max(0.0) as usize).min(most);
        let (left, right) = (within(rect.x, width), within(rect.right(), width));
        let pixel = [color.r, color.g, color.b, 255];
        for y in within(rect.y, height)..within(rect.bottom(), height) {
            let row = &mut self.pixmap.data_mut()[(y * width + left) * 4..(y * width + right) * 4];
            row.as_chunks_mut::<4>().0.fill(pixel);
        }
    }

    pub fn border(&mut self, rect: Rect, radius: f32, width: f32, color: Rgba) {
        let width = (width * self.scale).floor().max(1.0);
        let inner = self.snap(rect).grow(-width / 2.0);
        if let Some(path) = rounded(inner, radius * self.scale - width / 2.0) {
            self.stroke_path(&path, width, color);
        }
    }

    pub fn line_h(&mut self, x: f32, y: f32, w: f32, color: Rgba) {
        let thin = self.scale.floor().max(1.0) / self.scale;
        self.fill(Rect::new(x, y, w, thin), 0.0, color);
    }

    pub fn line_v(&mut self, x: f32, y: f32, h: f32, color: Rgba) {
        let thin = self.scale.floor().max(1.0) / self.scale;
        self.fill(Rect::new(x, y, thin, h), 0.0, color);
    }

    pub fn shadow(&mut self, rect: Rect, radius: f32, color: Rgba) {
        const LAYERS: u8 = 12;
        for layer in 0..LAYERS {
            let spread = f32::from(LAYERS - layer) * 2.0 - 8.0;
            let mut shape = rect.grow(spread);
            shape.y += 12.0;
            self.fill(
                shape,
                (radius + spread).max(0.0),
                color.with_alpha(color.a / LAYERS / 2),
            );
        }
    }

    pub fn icon(&mut self, icon: Icon, x: f32, y: f32, size: f32, color: Rgba) {
        let unit = size / 24.0 * self.scale;
        let place = Transform::from_row(unit, 0.0, 0.0, unit, x * self.scale, y * self.scale);
        if let Some(path) = icons::path(icon).and_then(|p| p.transform(place)) {
            // Large icons get thinner lines than they would have when only enlarged.
            let thinner = (18.0 / size).sqrt().min(1.0);
            self.stroke_path(&path, icons::weight(icon) * unit * thinner, color);
        }
    }

    /// Draws the picture of a file in the middle of `area`, if it is there.
    pub fn picture(&mut self, path: &FilePath, area: Rect) -> bool {
        let area = self.snap(area);
        let frame = self.assets.frame;
        let Some(picture) = self.assets.pictures.get_mut(path) else {
            return false;
        };
        picture.used = frame;
        let Some(pixels) = &picture.pixels else {
            return false;
        };
        let (w, h) = (pixels.width() as f32, pixels.height() as f32);
        let fit = (area.w / w).min(area.h / h).min(1.0);
        let x = (area.x + (area.w - w * fit) / 2.0).round();
        let y = (area.y + (area.h - h * fit) / 2.0).round();
        let paint = PixmapPaint {
            quality: if fit < 1.0 {
                tiny_skia::FilterQuality::Bilinear
            } else {
                tiny_skia::FilterQuality::Nearest
            },
            ..PixmapPaint::default()
        };
        let place = Transform::from_row(fit, 0.0, 0.0, fit, x, y);
        self.pixmap
            .draw_pixmap(0, 0, pixels.as_ref(), &paint, place, None);
        true
    }

    pub fn measure(&mut self, text: &str, style: Style) -> f32 {
        let advance = |c| self.assets.font_for(typeset(c), style.weight).1;
        text.chars().map(advance).sum::<f32>() * style.size
    }

    pub fn text(&mut self, text: &str, x: f32, y: f32, style: Style, color: Rgba) -> f32 {
        let size = style.size * self.scale;
        let font = &self.assets.fonts[style.weight as usize];
        let scaled = font.as_scaled(em(font, size));
        let height = scaled.ascent() - scaled.descent();
        let baseline =
            (y * self.scale + (style.line * self.scale - height) / 2.0 + scaled.ascent()).round();
        let (width, rows) = (self.pixmap.width() as i32, self.pixmap.height() as i32);
        let pixels = self.pixmap.data_mut();
        let start = x * self.scale;
        let mut pen = start;
        for c in text.chars().map(typeset) {
            let (_, advance) = self.assets.font_for(c, style.weight);
            let at = (pen * 4.0).round() / 4.0;
            let glyph = self.assets.glyph(GlyphKey {
                c,
                weight: style.weight,
                size: (size * 16.0).round() as u16,
                shift: (at.rem_euclid(1.0) * 4.0) as u8,
            });
            pen += advance * size;
            if glyph.width == 0 {
                continue;
            }
            let (left, top) = (at.floor() as i32 + glyph.left, baseline as i32 + glyph.top);
            for (row, cover) in glyph.cover.chunks_exact(glyph.width).enumerate() {
                let py = top + row as i32;
                if !(0..rows).contains(&py) {
                    continue;
                }
                for (column, cover) in cover.iter().enumerate() {
                    let px = left + column as i32;
                    if *cover > 0 && (0..width).contains(&px) {
                        let at = (py * width + px) as usize * 4;
                        blend(&mut pixels[at..at + 4], color, *cover);
                    }
                }
            }
        }
        (pen - start) / self.scale
    }

    pub fn text_right(&mut self, text: &str, right: f32, y: f32, style: Style, color: Rgba) -> f32 {
        let x = right - self.measure(text, style);
        self.text(text, x, y, style, color);
        x
    }

    pub fn text_center(&mut self, text: &str, middle: f32, y: f32, style: Style, color: Rgba) {
        let x = middle - self.measure(text, style) / 2.0;
        self.text(text, x, y, style, color);
    }

    /// Cuts the end off when the text is too wide.
    pub fn fit(&mut self, text: &str, width: f32, style: Style) -> String {
        self.shorten(text, width, style, 0)
    }

    /// Cuts the middle out when a name is too wide, so that its ending stays readable.
    pub fn fit_name(&mut self, text: &str, width: f32, style: Style) -> String {
        self.shorten(text, width, style, 8)
    }

    fn shorten(&mut self, text: &str, width: f32, style: Style, keep: usize) -> String {
        if self.measure(text, style) <= width {
            return text.to_string();
        }
        let end: String = match text.char_indices().rev().nth(keep.saturating_sub(1)) {
            Some((at, _)) if keep > 0 => text[at..].to_string(),
            _ => String::new(),
        };
        let mut left = width - self.measure("…", style) - self.measure(&end, style);
        if left <= 0.0 && keep > 0 {
            return self.shorten(text, width, style, 0);
        }
        let start = text.chars().take_while(|c| {
            left -= self.assets.font_for(typeset(*c), style.weight).1 * style.size;
            left >= 0.0
        });
        let start: String = start.collect();
        format!("{}…{end}", start.trim_end())
    }

    pub fn wrap(&mut self, text: &str, width: f32, style: Style) -> Vec<String> {
        let mut lines = Vec::new();
        let mut line = String::new();
        for word in text.split(' ').filter(|w| !w.is_empty()) {
            let longer = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if line.is_empty() || self.measure(&longer, style) <= width {
                line = longer;
            } else {
                lines.push(self.fit(&line, width, style));
                line = word.to_string();
            }
        }
        if !line.is_empty() {
            lines.push(self.fit(&line, width, style));
        }
        lines
    }

    fn snap(&self, rect: Rect) -> Rect {
        let at = |v: f32| (v * self.scale).round();
        let (x, y) = (at(rect.x), at(rect.y));
        Rect::new(x, y, at(rect.right()) - x, at(rect.bottom()) - y)
    }

    fn fill_path(&mut self, path: &Path, color: Rgba) {
        let paint = paint(color);
        let still = Transform::identity();
        self.pixmap
            .fill_path(path, &paint, FillRule::Winding, still, None);
    }

    fn stroke_path(&mut self, path: &Path, width: f32, color: Rgba) {
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(path, &paint(color), &stroke, Transform::identity(), None);
    }
}

fn em(font: &FontRef, size: f32) -> PxScale {
    let units = font.units_per_em().unwrap_or(1000.0);
    PxScale::from(size * font.height_unscaled() / units)
}

fn typeset(c: char) -> char {
    if c == '\'' { '’' } else { c }
}

fn blend(pixel: &mut [u8], color: Rgba, cover: u8) {
    let alpha = u32::from(cover) * u32::from(color.a) / 255;
    let mix = |new: u8, old: u8| {
        ((u32::from(new) * alpha + u32::from(old) * (255 - alpha) + 127) / 255) as u8
    };
    pixel[0] = mix(color.r, pixel[0]);
    pixel[1] = mix(color.g, pixel[1]);
    pixel[2] = mix(color.b, pixel[2]);
    pixel[3] = mix(255, pixel[3]);
}

fn to_color(c: Rgba) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn paint(color: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(to_color(color));
    paint
}

fn rounded(rect: Rect, radius: f32) -> Option<Path> {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return None;
    }
    let Rect { x, y, w, h } = rect;
    let r = radius.clamp(0.0, w.min(h) / 2.0);
    if r == 0.0 {
        let rect = tiny_skia::Rect::from_xywh(x, y, w, h)?;
        return Some(PathBuilder::from_rect(rect));
    }
    let (right, bottom) = (x + w, y + h);
    let k = r * 0.447_715_2;
    let mut path = PathBuilder::new();
    path.move_to(x + r, y);
    path.line_to(right - r, y);
    path.cubic_to(right - k, y, right, y + k, right, y + r);
    path.line_to(right, bottom - r);
    path.cubic_to(right, bottom - k, right - k, bottom, right - r, bottom);
    path.line_to(x + r, bottom);
    path.cubic_to(x + k, bottom, x, bottom - k, x, bottom - r);
    path.line_to(x, y + r);
    path.cubic_to(x, y + k, x + k, y, x + r, y);
    path.close();
    path.finish()
}
