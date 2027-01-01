mod dialog;
mod files;
mod log;

use std::path::PathBuf;

use tiny_skia::PixmapMut;

use crate::canvas::{Assets, Canvas, Rect, Style};
use crate::icons::Icon;
use crate::pane::Pane;
use crate::state::{Action, Do, Hit, Page, Target, Ui};
use crate::theme::{Palette, Rgba};
use crate::words::{Sort, count, name_of, size};

pub const WIDTH: u32 = 1040;
pub const HEIGHT: u32 = 680;
pub const MIN_WIDTH: u32 = 560;
pub const MIN_HEIGHT: u32 = 420;
pub const HEADER: f32 = 52.0;
/// The longest side of a picture in the grid.
pub const THUMB: f32 = 88.0;

const TABS: f32 = 34.0;
const FOOT: f32 = 34.0;
const COLUMNS: f32 = 28.0;
const SIDE_ROW: f32 = 30.0;

const BODY: Style = Style::regular(13.5, 30.0);
const STRONG: Style = Style::medium(13.5, 30.0);
const SMALL: Style = Style::regular(12.0, 18.0);

/// One picture of the window, four bytes for each pixel.
pub struct Frame<'a> {
    pub pixels: &'a mut [u8],
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Lit,
    Line,
    Quiet,
}

struct View<'a> {
    c: Canvas<'a>,
    ui: &'a Ui,
    pal: Palette,
    w: f32,
    h: f32,
    side: f32,
    hits: Vec<Hit>,
    most_side_scroll: f32,
}

const fn is_narrow(w: f32) -> bool {
    w < 720.0
}

/// Where everything goes, worked out before drawing.
struct Layout {
    top: f32,
    content: Rect,
}

fn lay_out(ui: &mut Ui, w: f32, h: f32) -> Layout {
    let top = if ui.tabs.len() > 1 { TABS } else { 0.0 };
    let y = top + HEADER;
    let side = if is_narrow(w) { 160.0 } else { 204.0 };
    let content = Rect::new(side, y, w - side, h - y - FOOT);
    let look = ui.look;
    let tab = &mut ui.tabs[ui.tab];
    let panes = tab.panes.len();
    let width = content.w / panes as f32;
    for (i, pane) in tab.panes.iter_mut().enumerate() {
        let head = if panes > 1 { ROW_TITLE } else { 0.0 } + if look.grid { 0.0 } else { COLUMNS };
        let x = content.x + i as f32 * width;
        pane.place(
            Rect::new(x, content.y + head, width, content.h - head),
            &look,
        );
    }
    if ui.page != Page::Files {
        ui.log_area = content;
        let lines = ui.log_lines();
        let total: f32 = lines.iter().map(|l| l.height()).sum::<f32>() + 24.0;
        ui.most_log_scroll = (total - content.h).max(0.0);
        let most = ui.most_log_scroll;
        let cursor = ui.log().cursor;
        let log = if ui.page == Page::History {
            &mut ui.history_log
        } else {
            &mut ui.proposal_log
        };
        if std::mem::take(&mut log.reveal) {
            let mut y = 12.0;
            for line in &lines {
                if line.spot() == Some(cursor) {
                    log.scroll = log
                        .scroll
                        .min(y - 8.0)
                        .max(y + line.height() + 8.0 - content.h);
                    break;
                }
                y += line.height();
            }
        }
        log.scroll = log.scroll.clamp(0.0, most);
    }
    Layout { top, content }
}

const ROW_TITLE: f32 = 30.0;

pub fn paint(ui: &mut Ui, frame: &mut Frame, assets: &mut Assets) {
    let scale = frame.scale;
    let (w, h) = (frame.width as f32 / scale, frame.height as f32 / scale);
    let layout = lay_out(ui, w, h);
    let pixmap = PixmapMut::from_bytes(frame.pixels, frame.width, frame.height);
    let Some(pixmap) = pixmap else { return };
    let mut view = View {
        c: Canvas::new(pixmap, assets, scale),
        ui,
        pal: Palette::of(ui.theme),
        w,
        h,
        side: layout.content.x,
        hits: Vec::new(),
        most_side_scroll: 0.0,
    };
    view.c.clear(view.pal.bg);
    match ui.page {
        Page::Files => view.files(layout.content),
        Page::Proposals | Page::History => view.log(layout.content),
    }
    view.header(&layout);
    if layout.top > 0.0 {
        view.tabs();
    }
    view.side();
    view.foot();
    if ui.drag.is_some() {
        view.dragged();
    }
    if ui.menu.is_some() {
        view.menu();
    }
    if ui.dialog.is_some() {
        view.dialog();
    }
    let View {
        hits,
        most_side_scroll,
        ..
    } = view;
    ui.hits = hits;
    ui.most_side_scroll = most_side_scroll;
    ui.side_scroll = ui.side_scroll.min(most_side_scroll);
    if let Some(crate::dialog::Dialog::Rename { scroll, items, .. }) = &mut ui.dialog {
        let most = items.len().saturating_sub(dialog::RENAME_ROWS);
        *scroll = scroll.clamp(0.0, most as f32);
    }
}

/// The pictures that the grid shows right now and that are not loaded yet.
pub fn wanted_pictures(ui: &Ui, assets: &Assets) -> Vec<(PathBuf, u64)> {
    if ui.page != Page::Files || !ui.look.grid {
        return Vec::new();
    }
    let visible = |pane: &Pane| {
        let entries = pane.visible(&ui.look).filter_map(|at| {
            let entry = pane.entry(at).filter(|e| Sort::of(e) == Sort::Picture)?;
            let path = pane.folder.join(&entry.name);
            let modified = entry.modified.unwrap_or(0);
            assets
                .needs_picture(&path, modified)
                .then_some((path, modified))
        });
        entries.collect::<Vec<_>>()
    };
    ui.tab().panes.iter().flat_map(visible).collect()
}

impl View<'_> {
    fn hit(&mut self, rect: Rect, action: Action) {
        self.hits.push(Hit { rect, action });
    }

    fn is_hot(&self, action: &Action) -> bool {
        self.ui.hover.as_ref() == Some(action)
    }

    fn has_focus(&self, action: &Action) -> bool {
        self.ui.focus.as_ref() == Some(action)
    }

    fn focus_ring(&mut self, rect: Rect, radius: f32, action: &Action) {
        if self.has_focus(action) {
            self.c
                .border(rect.grow(1.0), radius + 1.0, 2.0, self.pal.text);
        }
    }

    fn icon_button(&mut self, icon: Icon, x: f32, y: f32, what: Do, on: bool, enabled: bool) {
        let action = Action::Do(what);
        let rect = Rect::new(x, y, 32.0, 32.0);
        let hot = enabled && self.is_hot(&action);
        if hot || on {
            self.c.fill(rect, 9.0, self.pal.surface_2);
        }
        let color = if !enabled {
            self.pal.line_strong
        } else if hot || on {
            self.pal.text
        } else {
            self.pal.muted
        };
        self.c.icon(icon, x + 7.0, y + 7.0, 18.0, color);
        self.focus_ring(rect, 9.0, &action);
        if enabled {
            self.hit(rect, action);
        }
    }

    fn button_width(&mut self, label: &str) -> f32 {
        self.c.measure(label, STRONG) + 28.0
    }

    fn button(&mut self, rect: Rect, label: &str, look: Tone, enabled: bool, action: Action) {
        let pal = self.pal;
        let hot = enabled && self.is_hot(&action);
        let (fill, text, edge) = match look {
            _ if !enabled => (Some(pal.surface), pal.faint, Some(pal.line)),
            Tone::Lit if hot => (Some(pal.lit.with_alpha(222)), pal.on_lit, None),
            Tone::Lit => (Some(pal.lit), pal.on_lit, None),
            Tone::Line if hot => (Some(pal.surface_2), pal.text, Some(pal.line_strong)),
            Tone::Line => (Some(pal.surface), pal.text, Some(pal.line_strong)),
            Tone::Quiet if hot => (Some(pal.surface_2), pal.text, None),
            Tone::Quiet => (None, pal.muted, None),
        };
        if let Some(fill) = fill {
            self.c.fill(rect, 9.0, fill);
        }
        if let Some(edge) = edge {
            self.c.border(rect, 9.0, 1.0, edge);
        }
        let middle = rect.x + rect.w / 2.0;
        self.c
            .text_center(label, middle, rect.y, STRONG.lined(rect.h), text);
        self.focus_ring(rect, 9.0, &action);
        if enabled {
            self.hit(rect, action);
        }
    }

    /// Draws buttons that end at `right`, and returns where the first one starts.
    fn buttons(&mut self, right: f32, y: f32, all: Vec<(String, Tone, bool, Action)>) -> f32 {
        let mut x = right;
        for (label, look, enabled, action) in all.into_iter().rev() {
            let w = self.button_width(&label);
            x -= w;
            self.button(Rect::new(x, y, w, 30.0), &label, look, enabled, action);
            x -= 8.0;
        }
        x
    }

    fn scroll_bar(&mut self, area: Rect, scroll: f32, most: f32) {
        if most > 0.0 {
            let thumb = crate::state::scroll_thumb(area, scroll, most);
            self.c.fill(thumb, 2.0, self.pal.line_strong);
        }
    }

    fn field(&mut self, rect: Rect, field: &crate::field::Field, focused: bool) {
        self.c.fill(rect, 8.0, self.pal.surface);
        let edge = if focused {
            self.pal.muted
        } else {
            self.pal.line_strong
        };
        self.c.border(rect, 8.0, 1.0, edge);
        let inner = Rect::new(rect.x + 10.0, rect.y, rect.w - 20.0, rect.h);
        self.field_text(inner, field, focused);
    }

    /// The text of a field, moved so that the cursor is visible.
    fn field_text(&mut self, rect: Rect, field: &crate::field::Field, focused: bool) {
        let style = BODY.lined(rect.h);
        let text = field.text();
        let mut start = 0;
        while self.c.measure(&text[start..field.cursor()], style) > rect.w - 2.0 {
            start += text[start..].chars().next().map_or(1, char::len_utf8);
        }
        let mut end = text.len();
        while self.c.measure(&text[start..end], style) > rect.w {
            end -= text[..end].chars().next_back().map_or(1, char::len_utf8);
        }
        let selected = field.selection();
        let at = |view: &mut Self, i: usize| {
            rect.x + view.c.measure(&text[start..i.clamp(start, end)], style)
        };
        let (from, to) = (at(self, selected.start), at(self, selected.end));
        let bar = Rect::new(from, rect.y + (rect.h - 20.0) / 2.0, to - from, 20.0);
        if focused && !selected.is_empty() {
            self.c.fill(bar, 3.0, self.pal.line_strong);
        }
        self.c
            .text(&text[start..end], rect.x, rect.y, style, self.pal.text);
        if focused {
            let x = at(self, field.cursor());
            self.c
                .fill(Rect::new(x, bar.y, 1.5, 20.0), 0.0, self.pal.text);
        }
    }

    fn tabs(&mut self) {
        self.c.fill(
            Rect::new(self.side, 0.0, self.w - self.side, TABS),
            0.0,
            self.pal.panel,
        );
        self.c
            .line_h(self.side, TABS - 1.0, self.w - self.side, self.pal.line);
        let n = self.ui.tabs.len() as f32;
        let w = ((self.w - self.side - 16.0) / n).min(200.0);
        for (i, tab) in self.ui.tabs.iter().enumerate() {
            let rect = Rect::new(self.side + 8.0 + i as f32 * w, 4.0, w - 4.0, TABS - 8.0);
            let is_open = i == self.ui.tab;
            let (tab_action, close) = (Action::Tab(i), Action::CloseTab(i));
            let hot = self.is_hot(&tab_action) || self.is_hot(&close);
            if is_open || hot {
                self.c.fill(rect, 8.0, self.pal.surface_2);
            }
            let color = if is_open {
                self.pal.text
            } else {
                self.pal.muted
            };
            let label = name_of(&tab.panes[tab.active].folder);
            let label = self.c.fit(&label, rect.w - 40.0, STRONG);
            self.c
                .text(&label, rect.x + 12.0, rect.y, STRONG.lined(rect.h), color);
            self.hit(rect, tab_action.clone());
            self.focus_ring(rect, 8.0, &tab_action);
            if is_open || hot {
                let x = rect.right() - 23.0;
                let color = if self.is_hot(&close) {
                    self.pal.text
                } else {
                    self.pal.faint
                };
                self.c.icon(Icon::Close, x, rect.y + 5.0, 16.0, color);
                self.hit(Rect::new(x - 3.0, rect.y, 24.0, rect.h), close);
            }
            self.drop_ring(rect, &Action::Tab(i));
        }
    }

    fn drop_ring(&mut self, rect: Rect, action: &Action) {
        let over = self.ui.drag.as_ref().and_then(|d| d.over.as_ref());
        if over.is_some_and(|(at, _)| at == action) {
            self.c.border(rect, 8.0, 2.0, self.pal.text);
        }
    }

    fn header(&mut self, layout: &Layout) {
        let top = layout.top;
        let bar = Rect::new(self.side, top, self.w - self.side, HEADER);
        self.c.fill(bar, 0.0, self.pal.panel);
        self.c
            .line_h(self.side, bar.bottom() - 1.0, bar.w, self.pal.line);
        let y = top + 10.0;
        let on_files = self.ui.page == Page::Files;
        let pane = self.ui.pane();
        let can_back = !on_files || !pane.back.is_empty();
        let can_up = !on_files || pane.folder.parent().is_some();
        let x = self.side + 10.0;
        self.icon_button(Icon::Back, x, y, Do::Back, false, can_back);
        self.icon_button(
            Icon::Forward,
            x + 34.0,
            y,
            Do::Forward,
            false,
            on_files && !pane.forward.is_empty(),
        );
        self.icon_button(Icon::Up, x + 68.0, y, Do::Up, false, can_up);

        let mut right = self.w - 10.0;
        let grid = self.ui.look.grid;
        let split = self.ui.tab().panes.len() > 1;
        let mut buttons = vec![(Icon::More, Do::Menu, false)];
        if on_files {
            let other = if grid {
                (Icon::List, Do::List, false)
            } else {
                (Icon::Grid, Do::Grid, false)
            };
            if !is_narrow(self.w) {
                buttons.push((Icon::Split, Do::Split, split));
            }
            buttons.extend([other, (Icon::Search, Do::Search, pane.search.is_some())]);
        }
        if self.ui.has_close_button {
            buttons.insert(0, (Icon::Close, Do::Close, false));
        }
        for (icon, what, on) in buttons {
            right -= 32.0;
            self.icon_button(icon, right, y, what, on, true);
            right -= 2.0;
        }
        let space = Rect::new(x + 110.0, y, right - x - 118.0, 32.0);
        if on_files {
            self.path(space);
        } else {
            let title = if self.ui.page == Page::History {
                "History"
            } else {
                "Proposals"
            };
            let style = Style::title(15.0, 32.0);
            self.c.text(title, space.x + 4.0, y, style, self.pal.text);
        }
    }

    fn path(&mut self, space: Rect) {
        if let Some(field) = &self.ui.path_field {
            let focused = self.ui.focus.is_none();
            return self.field(space, field, focused);
        }
        if let Some(search) = &self.ui.pane().search {
            let typing = search.is_typing && self.ui.focus.is_none();
            self.c.fill(space, 8.0, self.pal.surface);
            let edge = if typing {
                self.pal.muted
            } else {
                self.pal.line_strong
            };
            self.c.border(space, 8.0, 1.0, edge);
            self.c.icon(
                Icon::Search,
                space.x + 9.0,
                space.y + 8.0,
                16.0,
                self.pal.muted,
            );
            let inner = Rect::new(space.x + 34.0, space.y, space.w - 44.0, space.h);
            if search.field.text().is_empty() {
                let hint = format!("Search in {}", name_of(&self.ui.pane().folder));
                let hint = self.c.fit(&hint, inner.w, BODY);
                let style = BODY.lined(inner.h);
                self.c
                    .text(&hint, inner.x + 4.0, inner.y, style, self.pal.faint);
            }
            self.field_text(inner, &search.field, typing);
            self.hit(space, Action::Do(Do::Search));
            return;
        }
        // Left of the crumbs is empty space, where a click starts typing a path.
        self.hit(space, Action::Do(Do::EditPath));
        self.focus_ring(space, 7.0, &Action::Do(Do::EditPath));
        let crumbs = self.ui.crumbs();
        let style = STRONG.lined(space.h);
        let widths: Vec<f32> = crumbs
            .iter()
            .map(|(name, _)| self.c.measure(name, style).min(190.0) + 14.0)
            .collect();
        let mut first = 0;
        let between = 12.0;
        let width = |from: usize| {
            let hidden = if from > 0 { 26.0 } else { 0.0 };
            widths[from..].iter().map(|w| w + between).sum::<f32>() + hidden
        };
        while first + 1 < crumbs.len() && width(first) > space.w {
            first += 1;
        }
        let mut x = space.x;
        if first > 0 {
            self.c.text("…", x + 7.0, space.y, style, self.pal.faint);
            x += 26.0;
        }
        for (i, (name, _)) in crumbs.iter().enumerate().skip(first) {
            let w = widths[i].min(space.right() - x);
            let is_last = i + 1 == crumbs.len();
            let action = Action::Crumb(i);
            let rect = Rect::new(x, space.y + 3.0, w, space.h - 6.0);
            if self.is_hot(&action) {
                self.c.fill(rect, 7.0, self.pal.surface_2);
            }
            let color = if is_last || self.is_hot(&action) {
                self.pal.text
            } else {
                self.pal.muted
            };
            let label = self.c.fit_name(name, w - 13.0, style);
            self.c.text(&label, x + 7.0, space.y, style, color);
            self.focus_ring(rect, 7.0, &action);
            self.hit(rect, action.clone());
            self.drop_ring(rect, &action);
            x += w;
            if !is_last {
                self.c
                    .text("/", x + 3.0, space.y, style, self.pal.line_strong);
                x += between;
            }
        }
    }

    fn side(&mut self) {
        let area = Rect::new(0.0, 0.0, self.side, self.h);
        self.c.fill(area, 0.0, self.pal.panel);
        self.c.line_v(self.side - 1.0, 0.0, self.h, self.pal.line);
        let current = self.ui.pane().folder.clone();
        let mut y = 12.0 - self.ui.side_scroll;
        let mut marked = false;
        for (i, side) in self.ui.sides().into_iter().enumerate() {
            if let Some(heading) = side.heading {
                y += 12.0;
                self.c
                    .text(heading, 20.0, y, SMALL.lined(24.0), self.pal.faint);
                y += 24.0;
            }
            let rect = Rect::new(8.0, y, self.side - 17.0, SIDE_ROW);
            y += SIDE_ROW;
            if rect.bottom() < 0.0 || rect.y > self.h {
                continue;
            }
            let action = Action::Side(i);
            let is_open = match &side.target {
                Target::Folder(folder) => self.ui.page == Page::Files && *folder == current,
                Target::Proposals => self.ui.page == Page::Proposals,
                Target::History => self.ui.page == Page::History,
                Target::RecycleBin => false,
            };
            let is_open = is_open && !marked;
            marked |= is_open;
            if is_open || self.is_hot(&action) {
                self.c.fill(rect, 8.0, self.pal.surface_2);
            }
            let color = if is_open {
                self.pal.text
            } else {
                self.pal.muted
            };
            self.c
                .icon(side.icon, rect.x + 9.0, rect.y + 6.0, 18.0, color);
            let mut right = rect.right() - 10.0;
            if side.target == Target::Proposals && !side.detail.is_empty() {
                let w = self.c.measure(&side.detail, STRONG).max(8.0) + 12.0;
                let badge = Rect::new(right - w, rect.y + 6.0, w, 18.0);
                self.c.fill(badge, 9.0, self.pal.red);
                let style = Style::medium(12.0, 18.0);
                let white = Rgba::hex(0xFFFFFF);
                self.c
                    .text_center(&side.detail, badge.x + w / 2.0, badge.y, style, white);
                right -= w + 8.0;
            } else if !side.detail.is_empty() && !is_narrow(self.w) {
                let style = SMALL.lined(SIDE_ROW);
                let x = self
                    .c
                    .text_right(&side.detail, right, rect.y, style, self.pal.faint);
                right = x - 8.0;
            }
            let label = self.c.fit(&side.label, right - rect.x - 36.0, STRONG);
            self.c
                .text(&label, rect.x + 36.0, rect.y, STRONG, self.pal.text);
            self.focus_ring(rect, 8.0, &action);
            self.hit(rect, action.clone());
            self.drop_ring(rect, &action);
        }
        self.most_side_scroll = (y + self.ui.side_scroll + 12.0 - self.h).max(0.0);
    }

    fn foot(&mut self) {
        let y = self.h - FOOT;
        let bar = Rect::new(self.side, y, self.w - self.side, FOOT);
        self.c.fill(bar, 0.0, self.pal.panel);
        self.c.line_h(self.side, y, bar.w, self.pal.line);
        let style = Style::regular(12.5, FOOT);
        let left = self.side + 18.0;
        let right = self.w - 12.0;
        if let Some(job) = &self.ui.job {
            let action = Action::CancelJob;
            let label = if job.is_stopping {
                "Stopping"
            } else {
                "Cancel"
            };
            let w = self.button_width(label);
            let rect = Rect::new(right - w, y + 4.0, w, FOOT - 8.0);
            self.button(rect, label, Tone::Quiet, !job.is_stopping, action);
            let bar = Rect::new(rect.x - 172.0, y + FOOT / 2.0 - 2.0, 160.0, 4.0);
            let step = if job.total > 0 {
                job.bytes as f32 / job.total as f32
            } else {
                0.0
            };
            let part = (job.step as f32 + step) / job.steps.max(1) as f32;
            self.c.fill(bar, 2.0, self.pal.line_strong);
            let done = Rect::new(bar.x, bar.y, bar.w * part.clamp(0.0, 1.0), bar.h);
            self.c.fill(done, 2.0, self.pal.text);
            let mut text = job.title.clone();
            if job.total > 0 {
                text = format!("{text}, {} of {}", size(job.bytes), size(job.total));
            } else if job.steps > 1 {
                text = format!("{text}, {} of {}", job.step + 1, job.steps);
            }
            let text = self.c.fit(&text, bar.x - left - 16.0, style);
            self.c.text(&text, left, y, style, self.pal.text);
            return;
        }
        let mut x = right;
        if let Some(note) = &self.ui.note {
            let action = if note.undo.is_some() {
                Action::UndoLast
            } else {
                Action::HideNote
            };
            let label = if note.undo.is_some() { "Undo" } else { "Hide" };
            let w = self.button_width(label);
            let rect = Rect::new(right - w, y + 4.0, w, FOOT - 8.0);
            self.button(rect, label, Tone::Quiet, true, action);
            let color = if note.is_problem {
                self.pal.red_text
            } else {
                self.pal.text
            };
            let most = (rect.x - left - 24.0).min(if note.is_problem { 560.0 } else { 420.0 });
            let text = self.c.fit(&note.text, most, style);
            x = self.c.text_right(&text, rect.x - 6.0, y, style, color);
        }
        let text = self.foot_text();
        let text = self.c.fit(&text, x - left - 20.0, style);
        self.c.text(&text, left, y, style, self.pal.muted);
    }

    fn foot_text(&self) -> String {
        match self.ui.page {
            Page::Files => self.ui.summary(),
            Page::Proposals => match self.ui.proposals.len() {
                0 => String::new(),
                n => format!("{} waiting for you", count(n, "proposal")),
            },
            Page::History => match &self.ui.batches {
                Some(batches) => count(batches.len(), "change"),
                None => "Loading".to_string(),
            },
        }
    }

    fn dragged(&mut self) {
        let Some(drag) = self.ui.drag.as_ref().filter(|d| !d.paths.is_empty()) else {
            return;
        };
        let label = match &drag.paths[..] {
            [one] => name_of(one),
            all => count(all.len(), "item"),
        };
        let label = self.c.fit_name(&label, 220.0, STRONG);
        let w = self.c.measure(&label, STRONG) + 24.0;
        let x = (drag.at.0 + 14.0).min(self.w - w - 4.0);
        let y = (drag.at.1 + 10.0).min(self.h - 34.0);
        let rect = Rect::new(x, y, w, 30.0);
        self.c.fill(rect, 8.0, self.pal.lit);
        self.c.text(&label, x + 12.0, y, STRONG, self.pal.on_lit);
    }

    fn menu(&mut self) {
        let Some(menu) = &self.ui.menu else { return };
        let keys = SMALL.lined(30.0);
        let mut widest = 0.0f32;
        for (label, key, _) in &menu.items {
            let w = self.c.measure(label, STRONG) + self.c.measure(key, keys);
            widest = widest.max(w);
        }
        let (w, h) = (widest + 64.0, menu.items.len() as f32 * 30.0 + 12.0);
        let x = menu.anchor.x.min(self.w - w - 8.0).max(8.0);
        let below = menu.anchor.bottom() + 4.0;
        let y = if below + h > self.h - 8.0 {
            (menu.anchor.y - 4.0 - h).max(8.0)
        } else {
            below
        };
        let panel = Rect::new(x, y, w, h);
        self.hits.clear();
        self.c.shadow(panel, 12.0, self.pal.shadow);
        self.c.fill(panel, 12.0, self.pal.panel);
        self.c.border(panel, 12.0, 1.0, self.pal.line_strong);
        for (i, (label, key, what)) in menu.items.iter().enumerate() {
            let item = Rect::new(x + 6.0, y + 6.0 + i as f32 * 30.0, w - 12.0, 30.0);
            let action = Action::Item(i);
            if self.is_hot(&action) || menu.cursor == Some(i) {
                self.c.fill(item, 7.0, self.pal.surface_2);
            }
            let on = match what {
                Do::Hidden => self.ui.look.hidden,
                Do::Split => self.ui.tab().panes.len() > 1,
                _ => false,
            };
            if on {
                let (x, y) = (item.right() - 20.0, item.y + 8.0);
                self.c.icon(Icon::Check, x, y, 14.0, self.pal.text);
            } else {
                let right = item.right() - 10.0;
                self.c.text_right(key, right, item.y, keys, self.pal.faint);
            }
            self.c
                .text(label, item.x + 12.0, item.y, STRONG, self.pal.text);
            self.hit(item, action);
        }
    }
}
