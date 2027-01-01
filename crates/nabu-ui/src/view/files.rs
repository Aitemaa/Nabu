use nabu_engine::{Entry, Kind, printable, split};

use super::{BODY, COLUMNS, ROW_TITLE, SMALL, STRONG, THUMB, View};
use crate::canvas::{Rect, Style};
use crate::icons::Icon;
use crate::pane::{Column, Pane};
use crate::state::Action;
use crate::words::{Sort, name_of, size, when};

const DATE: f32 = 120.0;
const SIZE: f32 = 86.0;

/// Which columns a list has room for.
#[derive(Clone, Copy)]
struct Room {
    date: bool,
    size: bool,
}

impl Room {
    fn of(area: Rect) -> Self {
        Self {
            date: area.w > 460.0,
            size: area.w > 330.0,
        }
    }

    fn names_end(self, area: Rect) -> f32 {
        let date = if self.date { DATE } else { 0.0 };
        let size = if self.size { SIZE } else { 0.0 };
        area.right() - 20.0 - date - size
    }
}

impl View<'_> {
    pub(super) fn files(&mut self, content: Rect) {
        let tab = self.ui.tab();
        for (i, pane) in tab.panes.iter().enumerate() {
            let blank = Rect::new(pane.area.x, content.y, pane.area.w, content.h);
            self.hit(blank, Action::Blank(i));
            if self.ui.look.grid {
                self.grid(i, pane);
            } else {
                self.list(i, pane);
            }
            self.nothing(pane);
            let most = pane.most_scroll(&self.ui.look);
            self.scroll_bar(pane.area, pane.scroll, most);
            if most > 0.0 {
                let bar = Rect::new(pane.area.right() - 12.0, pane.area.y, 12.0, pane.area.h);
                self.hit(bar, Action::ScrollBar(i));
            }
            let over = self.ui.drag.as_ref().and_then(|d| d.over.as_ref());
            if over.is_some_and(|(at, folder)| {
                matches!(at, Action::Blank(p) | Action::Row(p, _) if *p == i)
                    && *folder == pane.folder
            }) {
                self.c
                    .border(pane.area.grow(-3.0), 10.0, 2.0, self.pal.line_strong);
            }
        }
        // The headers go over rows that are scrolled halfway out.
        for (i, pane) in tab.panes.iter().enumerate() {
            if tab.panes.len() > 1 {
                self.pane_title(i, pane, content);
            }
            if !self.ui.look.grid {
                self.column_heads(i, pane);
            }
            self.filter(pane);
        }
        if tab.panes.len() > 1 {
            let x = tab.panes[1].area.x;
            self.c.line_v(x, content.y, content.h, self.pal.line);
        }
    }

    fn pane_title(&mut self, index: usize, pane: &Pane, content: Rect) {
        let rect = Rect::new(pane.area.x, content.y, pane.area.w, ROW_TITLE);
        self.c.fill(rect, 0.0, self.pal.bg);
        let is_active = index == self.ui.tab().active;
        let color = if is_active {
            self.pal.text
        } else {
            self.pal.faint
        };
        let label = self
            .c
            .fit_name(&name_of(&pane.folder), rect.w - 40.0, STRONG);
        self.c
            .text(&label, rect.x + 18.0, rect.y + 2.0, STRONG, color);
        if is_active {
            self.c
                .fill(Rect::new(rect.x, rect.y, rect.w, 2.0), 0.0, self.pal.text);
        }
        self.hit(rect, Action::Blank(index));
    }

    fn column_heads(&mut self, index: usize, pane: &Pane) {
        let area = pane.area;
        let y = area.y - COLUMNS;
        self.c
            .fill(Rect::new(area.x, y, area.w, COLUMNS), 0.0, self.pal.bg);
        self.c
            .line_h(area.x + 18.0, area.y - 1.0, area.w - 36.0, self.pal.line);
        let room = Room::of(area);
        let style = SMALL.lined(COLUMNS);
        let look = self.ui.look;
        let names_end = room.names_end(area);
        let head = |view: &mut Self, label: &str, from: f32, to: f32, column: Column| {
            let action = Action::Sort(index, column);
            let is_sorted = look.column == column;
            let color = if is_sorted || view.is_hot(&action) {
                view.pal.text
            } else {
                view.pal.faint
            };
            let w = view.c.measure(label, style);
            let x = if column == Column::Name { from } else { to - w };
            view.c.text(label, x, y, style, color);
            if is_sorted {
                let ascending = (column == Column::Name) != look.reverse;
                let icon = if ascending { Icon::Down } else { Icon::Up };
                let icon_x = if column == Column::Name {
                    x + w + 5.0
                } else {
                    x - 17.0
                };
                view.c.icon(icon, icon_x, y + 8.0, 12.0, color);
            }
            let ring = Rect::new(x - 7.0, y + 1.0, w + 14.0, COLUMNS - 2.0);
            view.focus_ring(ring, 6.0, &action);
            view.hit(Rect::new(from, y, to - from, COLUMNS), action);
        };
        head(self, "Name", area.x + 18.0, names_end, Column::Name);
        let right = area.right() - 20.0;
        if room.date {
            let end = if room.size { right - SIZE } else { right };
            head(self, "Changed", end - DATE, end, Column::Modified);
        }
        if room.size {
            head(self, "Size", right - SIZE, right, Column::Size);
        }
    }

    fn list(&mut self, index: usize, pane: &Pane) {
        let area = pane.area;
        let room = Room::of(area);
        let right = area.right() - 20.0;
        let names_end = room.names_end(area);
        for at in pane.visible(&self.ui.look) {
            let Some(entry) = pane.entry(at) else { break };
            let rect = pane.rect(at, &self.ui.look);
            let action = Action::Row(index, at);
            self.row_back(index, pane, at, rect);
            self.hit(rect, action);
            let is_cut = self.is_cut(pane, entry);
            let quiet = is_cut || entry.hidden;
            let color = if quiet { self.pal.faint } else { self.pal.text };
            let shade = if quiet {
                self.pal.faint
            } else {
                self.pal.muted
            };
            let sort = Sort::of(entry);
            self.entry_icon(entry, sort, rect.x + 10.0, rect.y + 6.0, 18.0, quiet);
            let x = rect.x + 38.0;
            let space = names_end - x - 12.0;
            if self.renaming(pane, entry) {
                let field = Rect::new(x - 8.0, rect.y + 1.0, space.min(420.0) + 8.0, 28.0);
                self.rename_field(field);
            } else {
                self.name(entry, x, rect.y, space, color);
            }
            if room.date
                && let Some(modified) = entry.modified
            {
                let text = when((self.ui.local)(modified), self.ui.now);
                let end = if room.size { right - SIZE } else { right };
                self.c.text_right(&text, end, rect.y, BODY, shade);
            }
            if room.size && entry.kind == Kind::File {
                let text = size(entry.size);
                self.c.text_right(&text, right, rect.y, BODY, shade);
            }
        }
    }

    /// The name of an item, after the folder it is in when it was found by a search.
    fn name(&mut self, entry: &Entry, x: f32, y: f32, space: f32, color: crate::theme::Rgba) {
        let path = std::path::Path::new(&entry.name);
        let folder = split(path)
            .map(|(folder, _)| folder)
            .filter(|f| !f.as_os_str().is_empty());
        let Some(folder) = folder else {
            let name = printable(&entry.name.to_string_lossy());
            let is_link = entry.kind == Kind::Link;
            let space = if is_link { space - 18.0 } else { space };
            let name = self.c.fit_name(&name, space, BODY);
            let w = self.c.text(&name, x, y, BODY, color);
            if is_link {
                self.c
                    .icon(Icon::Link, x + w + 4.0, y + 8.0, 13.0, self.pal.muted);
            }
            return;
        };
        let name = self.c.fit_name(&name_of(path), space * 0.7, BODY);
        let w = self.c.text(&name, x, y, BODY, color);
        let folder = printable(&folder.to_string_lossy());
        let folder = self.c.fit(&folder, space - w - 12.0, BODY);
        self.c.text(&folder, x + w + 12.0, y, BODY, self.pal.faint);
    }

    fn row_back(&mut self, index: usize, pane: &Pane, at: usize, rect: Rect) {
        let action = Action::Row(index, at);
        let is_active = index == self.ui.tab().active;
        if pane.is_selected(at) {
            self.c.fill(rect, 8.0, self.pal.surface_2);
        } else if self.is_hot(&action) {
            self.c.fill(rect, 8.0, self.pal.surface);
        }
        if is_active && at == pane.cursor && self.ui.focus.is_none() && !pane.shown.is_empty() {
            self.c.border(rect, 8.0, 1.0, self.pal.line_strong);
        }
        let over = self.ui.drag.as_ref().and_then(|d| d.over.as_ref());
        if over.is_some_and(|(hit, folder)| *hit == action && *folder != pane.folder) {
            self.c.border(rect, 8.0, 2.0, self.pal.text);
        }
    }

    fn is_cut(&self, pane: &Pane, entry: &Entry) -> bool {
        !self.ui.cut.is_empty() && self.ui.cut.contains(&pane.folder.join(&entry.name))
    }

    fn renaming(&self, pane: &Pane, entry: &Entry) -> bool {
        let rename = self.ui.rename.as_ref();
        rename.is_some_and(|r| r.pane == pane.id && r.path == pane.folder.join(&entry.name))
    }

    fn rename_field(&mut self, rect: Rect) {
        if let Some(rename) = &self.ui.rename {
            self.field(rect, &rename.field, true);
            self.hit(rect, Action::Input(0));
        }
    }

    fn entry_icon(&mut self, entry: &Entry, sort: Sort, x: f32, y: f32, size: f32, quiet: bool) {
        let color = match sort {
            _ if quiet => self.pal.faint,
            Sort::Folder => self.pal.text,
            _ => self.pal.muted,
        };
        self.c.icon(sort.icon(), x, y, size, color);
        if entry.kind == Kind::Link && size > 20.0 {
            self.c
                .icon(Icon::Link, x + size, y + size - 16.0, 14.0, self.pal.muted);
        }
    }

    fn grid(&mut self, index: usize, pane: &Pane) {
        let style = Style::regular(12.5, 16.0);
        for at in pane.visible(&self.ui.look) {
            let Some(entry) = pane.entry(at) else { break };
            let rect = pane.rect(at, &self.ui.look);
            let tile = Rect::new(rect.x + 3.0, rect.y + 2.0, rect.w - 6.0, rect.h - 4.0);
            self.row_back(index, pane, at, tile);
            self.hit(tile, Action::Row(index, at));
            let quiet = self.is_cut(pane, entry) || entry.hidden;
            let sort = Sort::of(entry);
            let middle = tile.x + tile.w / 2.0;
            let area = Rect::new(middle - THUMB / 2.0, tile.y + 8.0, THUMB, 72.0);
            let has_picture =
                sort == Sort::Picture && self.c.picture(&pane.folder.join(&entry.name), area);
            if !has_picture {
                let (x, y) = (middle - 20.0, tile.y + 24.0);
                self.entry_icon(entry, sort, x, y, 40.0, quiet);
            }
            if self.renaming(pane, entry) {
                let field = Rect::new(tile.x + 2.0, tile.y + 86.0, tile.w - 4.0, 28.0);
                self.rename_field(field);
                continue;
            }
            let color = if quiet { self.pal.faint } else { self.pal.text };
            let name = name_of(std::path::Path::new(&entry.name));
            for (i, line) in self
                .two_lines(&name, tile.w - 12.0, style)
                .iter()
                .enumerate()
            {
                let y = tile.y + 86.0 + i as f32 * style.line;
                self.c.text_center(line, middle, y, style, color);
            }
        }
    }

    fn two_lines(&mut self, name: &str, width: f32, style: Style) -> Vec<String> {
        if self.c.measure(name, style) <= width {
            return vec![name.to_string()];
        }
        let mut end = 0;
        let mut used = 0.0;
        for (at, c) in name.char_indices() {
            used += self.c.measure(c.encode_utf8(&mut [0; 4]), style);
            if used > width {
                break;
            }
            end = at + c.len_utf8();
        }
        // Breaks after a word when there is one in the second half of the line.
        let word = name[..end]
            .rfind([' ', '-', '_'])
            .map(|at| at + 1)
            .filter(|at| *at > end / 2);
        let (first, rest) = name.split_at(word.unwrap_or(end));
        let rest = self.c.fit_name(rest.trim_start(), width, style);
        vec![first.trim_end().to_string(), rest]
    }

    /// Says why a list is empty.
    fn nothing(&mut self, pane: &Pane) {
        if !pane.shown.is_empty() || !pane.is_loaded {
            return;
        }
        let hidden = pane.entries.len();
        let text = match &pane.search {
            Some(search) if search.field.text().trim().is_empty() => return,
            Some(search) if search.is_running => "Searching".to_string(),
            Some(_) => "Nothing found".to_string(),
            None if !pane.filter.is_empty() => format!("Nothing here has \"{}\"", pane.filter),
            None if hidden > 0 => "Only hidden files. Ctrl+H shows them".to_string(),
            None => "This folder is empty".to_string(),
        };
        let middle = pane.area.x + pane.area.w / 2.0;
        let y = pane.area.y + (pane.area.h / 2.0 - 30.0).max(20.0);
        let text = self.c.fit(&text, pane.area.w - 40.0, BODY);
        self.c.text_center(&text, middle, y, BODY, self.pal.muted);
    }

    /// What was typed to filter the list, at its bottom.
    fn filter(&mut self, pane: &Pane) {
        let label = match &pane.search {
            Some(search) if search.is_cut_off => "Only the first results are shown".to_string(),
            Some(_) => return,
            None if pane.filter.is_empty() => return,
            None => pane.filter.clone(),
        };
        let is_filter = pane.search.is_none();
        let icon = if is_filter { 24.0 } else { 0.0 };
        let text = self.c.fit(&label, pane.area.w * 0.6, STRONG);
        let w = self.c.measure(&text, STRONG) + 26.0 + icon;
        let rect = Rect::new(
            pane.area.right() - w - 18.0,
            pane.area.bottom() - 44.0,
            w,
            32.0,
        );
        self.c.shadow(rect, 9.0, self.pal.shadow);
        self.c.fill(rect, 9.0, self.pal.lit);
        let x = rect.x + 13.0;
        if is_filter {
            self.c
                .icon(Icon::Search, x - 1.0, rect.y + 8.0, 16.0, self.pal.on_lit);
        }
        self.c
            .text(&text, x + icon, rect.y + 1.0, STRONG, self.pal.on_lit);
    }
}
