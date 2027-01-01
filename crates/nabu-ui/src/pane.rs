use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use nabu_engine::Entry;

use crate::canvas::Rect;
use crate::field::Field;

pub const ROW: f32 = 30.0;
pub const TILE_HEIGHT: f32 = 128.0;
const TILE_WIDTH: f32 = 116.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Modified,
    Size,
}

/// How every folder is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub hidden: bool,
    pub grid: bool,
    pub column: Column,
    pub reverse: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            hidden: false,
            grid: false,
            column: Column::Name,
            reverse: false,
        }
    }
}

/// Why a folder is being opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Going {
    New,
    Back,
    Forward,
}

#[derive(Clone, Debug)]
pub struct Visit {
    pub folder: PathBuf,
    cursor: Option<OsString>,
    scroll: f32,
}

#[derive(Debug)]
pub struct Search {
    pub field: Field,
    pub is_typing: bool,
    pub is_running: bool,
    pub is_cut_off: bool,
    /// What was in the list before.
    folder: Vec<Entry>,
}

/// One list of files.
#[derive(Debug)]
pub struct Pane {
    pub id: u64,
    pub folder: PathBuf,
    pub entries: Vec<Entry>,
    /// What is on screen, as positions in `entries`.
    pub shown: Vec<usize>,
    pub selected: HashSet<usize>,
    /// A position in `shown`.
    pub cursor: usize,
    anchor: usize,
    pub filter: String,
    pub scroll: f32,
    pub search: Option<Search>,
    pub going: Option<(PathBuf, Going)>,
    pub is_loaded: bool,
    pub back: Vec<Visit>,
    pub forward: Vec<Visit>,
    /// Names to select as soon as they are in the list.
    pub want: Vec<OsString>,
    /// Where the rows are, without the header.
    pub area: Rect,
    pub columns: usize,
    pub reveal: bool,
}

impl Pane {
    pub fn new(id: u64, folder: PathBuf) -> Self {
        Self {
            id,
            going: Some((folder.clone(), Going::New)),
            folder,
            entries: Vec::new(),
            shown: Vec::new(),
            selected: HashSet::new(),
            cursor: 0,
            anchor: 0,
            filter: String::new(),
            scroll: 0.0,
            search: None,
            is_loaded: false,
            back: Vec::new(),
            forward: Vec::new(),
            want: Vec::new(),
            area: Rect::default(),
            columns: 1,
            reveal: false,
        }
    }

    pub fn entry(&self, at: usize) -> Option<&Entry> {
        self.entries.get(*self.shown.get(at)?)
    }

    pub fn path(&self, at: usize) -> Option<PathBuf> {
        Some(self.folder.join(&self.entry(at)?.name))
    }

    pub fn is_selected(&self, at: usize) -> bool {
        self.shown
            .get(at)
            .is_some_and(|i| self.selected.contains(i))
    }

    /// The selected items in the order on screen.
    pub fn selection(&self) -> impl Iterator<Item = &Entry> {
        self.shown
            .iter()
            .filter(|i| self.selected.contains(i))
            .map(|i| &self.entries[*i])
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selection()
            .map(|e| self.folder.join(&e.name))
            .collect()
    }

    pub fn select_only(&mut self, at: usize) {
        self.selected.clear();
        self.selected.extend(self.shown.get(at));
        (self.cursor, self.anchor) = (at, at);
    }

    pub fn toggle(&mut self, at: usize) {
        if let Some(i) = self.shown.get(at)
            && !self.selected.remove(i)
        {
            self.selected.insert(*i);
        }
        (self.cursor, self.anchor) = (at, at);
    }

    pub fn select_to(&mut self, at: usize) {
        let (from, to) = (self.anchor.min(at), self.anchor.max(at));
        self.selected.clear();
        self.selected
            .extend(self.shown.iter().take(to + 1).skip(from));
        self.cursor = at;
    }

    pub fn select_all(&mut self) {
        self.selected = self.shown.iter().copied().collect();
    }

    /// Takes the new content of a folder. Keeps the selection when it is the same folder.
    pub fn listed(&mut self, folder: &Path, entries: Vec<Entry>, look: &Look) {
        let arriving = self.going.take_if(|(to, _)| to == folder);
        if arriving.is_none() && self.folder != folder {
            return;
        }
        if let Some((_, going)) = arriving.filter(|_| self.is_loaded) {
            self.leave(going, folder);
        }
        self.is_loaded = true;
        if let Some(search) = &mut self.search {
            search.folder = entries;
            return;
        }
        self.replace(entries, look);
    }

    fn leave(&mut self, going: Going, folder: &Path) {
        let here = Visit {
            folder: self.folder.clone(),
            cursor: self.entry(self.cursor).map(|e| e.name.clone()),
            scroll: self.scroll,
        };
        let there = match going {
            Going::New if self.folder == folder => None,
            Going::New => {
                self.back.push(here);
                self.forward.clear();
                None
            }
            Going::Back => {
                self.forward.push(here);
                self.back.pop()
            }
            Going::Forward => {
                self.back.push(here);
                self.forward.pop()
            }
        };
        self.folder = folder.to_path_buf();
        self.search = None;
        self.filter.clear();
        self.entries.clear();
        self.shown.clear();
        self.selected.clear();
        (self.cursor, self.anchor, self.scroll) = (0, 0, 0.0);
        if let Some(there) = there {
            self.scroll = there.scroll;
            self.want = there.cursor.into_iter().collect();
        }
    }

    fn replace(&mut self, entries: Vec<Entry>, look: &Look) {
        let old = std::mem::replace(&mut self.entries, entries);
        let name = |i: &usize| old[*i].name.clone();
        let selected: HashSet<OsString> = self.selected.iter().map(name).collect();
        let cursor = self.shown.get(self.cursor).map(name);
        self.selected = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| selected.contains(&e.name))
            .map(|(i, _)| i)
            .collect();
        self.arrange(look);
        let cursor = self
            .shown
            .iter()
            .position(|i| Some(&self.entries[*i].name) == cursor.as_ref());
        if let Some(at) = cursor {
            (self.cursor, self.anchor) = (at, at);
        }
        self.select_wanted();
    }

    fn select_wanted(&mut self) {
        if self.want.is_empty() {
            return;
        }
        let want: HashSet<&OsString> = self.want.iter().collect();
        let found: Vec<usize> = (0..self.shown.len())
            .filter(|at| want.contains(&self.entries[self.shown[*at]].name))
            .collect();
        if let Some(first) = found.first() {
            self.selected = found.iter().map(|at| self.shown[*at]).collect();
            (self.cursor, self.anchor) = (*first, *first);
            self.reveal = true;
            self.want.clear();
        }
    }

    /// Works out again what is shown, after the filter or the order changed.
    pub fn arrange(&mut self, look: &Look) {
        let filter = self.filter.to_lowercase();
        let entries = &self.entries;
        let fits = |i: &usize| {
            let entry = &entries[*i];
            (look.hidden || !entry.hidden)
                && (filter.is_empty()
                    || entry
                        .name
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&filter))
        };
        self.shown = (0..entries.len()).filter(fits).collect();
        let order = |a: &usize, b: &usize| {
            let (left, right) = (&entries[*a], &entries[*b]);
            let order = match look.column {
                Column::Name => a.cmp(b),
                Column::Size => right.size.cmp(&left.size),
                Column::Modified => right.modified.cmp(&left.modified),
            };
            let order = if look.reverse { order.reverse() } else { order };
            right.folder.cmp(&left.folder).then(order).then(a.cmp(b))
        };
        if look.column != Column::Name || look.reverse {
            self.shown.sort_by(order);
        }
        if self.selected.len() > 1 || !filter.is_empty() {
            let visible: HashSet<usize> = self.shown.iter().copied().collect();
            self.selected.retain(|i| visible.contains(i));
        } else {
            self.selected.retain(|i| self.shown.contains(i));
        }
        self.cursor = self.cursor.min(self.shown.len().saturating_sub(1));
        self.anchor = self.cursor;
    }

    pub fn set_filter(&mut self, filter: String, look: &Look) {
        let cursor = self.shown.get(self.cursor).copied();
        self.filter = filter;
        self.arrange(look);
        if self.filter.is_empty() {
            let at = self.shown.iter().position(|i| Some(*i) == cursor);
            self.cursor = at.unwrap_or(0);
            self.anchor = self.cursor;
        } else {
            self.select_only(0);
        }
        self.reveal = true;
    }

    pub fn start_search(&mut self) {
        if let Some(search) = &mut self.search {
            search.is_typing = true;
            return;
        }
        self.filter.clear();
        self.search = Some(Search {
            field: Field::default(),
            is_typing: true,
            is_running: false,
            is_cut_off: false,
            folder: std::mem::take(&mut self.entries),
        });
        self.clear_list();
    }

    pub fn clear_list(&mut self) {
        self.entries.clear();
        self.shown.clear();
        self.selected.clear();
        (self.cursor, self.anchor, self.scroll) = (0, 0, 0.0);
    }

    pub fn end_search(&mut self, look: &Look) {
        if let Some(search) = self.search.take() {
            self.clear_list();
            self.entries = search.folder;
            self.arrange(look);
            self.reveal = true;
        }
    }

    /// Adds results of the search to the list.
    pub fn found(&mut self, text: &str, results: Vec<Entry>, done: bool, cut_off: bool) -> bool {
        let Some(search) = self.search.as_mut().filter(|s| s.field.text() == text) else {
            return false;
        };
        search.is_running = !done;
        search.is_cut_off = cut_off;
        let start = self.entries.len();
        self.entries.extend(results);
        self.shown.extend(start..self.entries.len());
        if start == 0 {
            self.select_only(0);
        }
        true
    }

    pub fn place(&mut self, area: Rect, look: &Look) {
        self.area = area;
        self.columns = if look.grid {
            ((area.w - 16.0) / TILE_WIDTH).max(1.0) as usize
        } else {
            1
        };
        if std::mem::take(&mut self.reveal) && self.cursor < self.shown.len() {
            let (top, height) = self.span(self.cursor, look);
            self.scroll = self.scroll.clamp(
                (top + height + 8.0 - area.h).max(0.0),
                (top - 8.0).max(0.0).max(top + height + 8.0 - area.h),
            );
        }
        self.scroll = self.scroll.clamp(0.0, self.most_scroll(look));
    }

    pub fn most_scroll(&self, look: &Look) -> f32 {
        let height = if look.grid { TILE_HEIGHT } else { ROW };
        let rows = self.shown.len().div_ceil(self.columns);
        (rows as f32 * height + 16.0 - self.area.h).max(0.0)
    }

    fn span(&self, at: usize, look: &Look) -> (f32, f32) {
        let height = if look.grid { TILE_HEIGHT } else { ROW };
        (8.0 + (at / self.columns) as f32 * height, height)
    }

    /// Where an item is on screen.
    pub fn rect(&self, at: usize, look: &Look) -> Rect {
        let (top, height) = self.span(at, look);
        let y = self.area.y + top - self.scroll;
        if !look.grid {
            return Rect::new(self.area.x + 8.0, y, self.area.w - 16.0, height);
        }
        let width = (self.area.w - 16.0) / self.columns as f32;
        let x = self.area.x + 8.0 + (at % self.columns) as f32 * width;
        Rect::new(x, y, width, height)
    }

    /// The items that are at least partly visible.
    pub fn visible(&self, look: &Look) -> std::ops::Range<usize> {
        let height = if look.grid { TILE_HEIGHT } else { ROW };
        let first = ((self.scroll - 8.0) / height).max(0.0) as usize * self.columns;
        let last = ((self.scroll + self.area.h) / height).ceil().max(0.0) as usize * self.columns;
        first.min(self.shown.len())..last.min(self.shown.len())
    }

    /// How many rows fit on the screen.
    pub fn page(&self, look: &Look) -> usize {
        let height = if look.grid { TILE_HEIGHT } else { ROW };
        ((self.area.h / height) as usize).saturating_sub(1).max(1)
    }
}
