use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nabu_engine::{Batch, Conflict, Entry, Op, shown};

use crate::canvas::Rect;
use crate::dialog::{Answer, Dialog, bad_name, stem_and_ending};
use crate::field::{Field, Typed};
use crate::icons::Icon;
use crate::log::{self, Line, Log, Proposal, Spot};
use crate::pane::{Column, Going, Look, Pane};
use crate::theme::ThemeMode;
use crate::words::{Clock, count, describe, name_of, tidy};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const DRAG_AFTER: f32 = 6.0;
const MOST_TABS: usize = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Escape,
    Enter,
    Tab,
    Space,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Menu,
    F(u8),
    /// In lower case, as on the key.
    Char(char),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Press {
    pub key: Option<Key>,
    pub text: Option<char>,
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// What agents may do in a shared folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Ask,
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// Moves on the same drive and copies to another one.
    Auto,
    Copy,
    Move,
}

/// What a paste goes into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Into {
    Folder(PathBuf),
    Field,
}

/// Work that the window cannot do by itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    List {
        pane: u64,
        folder: PathBuf,
    },
    Search {
        pane: u64,
        folder: PathBuf,
        text: String,
    },
    StopSearch,
    Open(Vec<PathBuf>),
    Change {
        ops: Vec<Op>,
        conflict: Conflict,
    },
    Transfer {
        paths: Vec<PathBuf>,
        into: PathBuf,
        how: How,
    },
    Undo(String),
    CancelJob,
    Approve {
        id: String,
        left_out: Vec<usize>,
    },
    Decline(String),
    LoadHistory,
    CopyFiles {
        paths: Vec<PathBuf>,
        cut: bool,
    },
    CopyText(String),
    Paste(Into),
    Share {
        folder: PathBuf,
        access: Option<Access>,
    },
    /// Lets the desktop drag these, also to other apps.
    Drag(Vec<PathBuf>),
    RecycleBin,
    Close,
}

/// Everything that buttons, menus and keys can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    Back,
    Forward,
    Up,
    Open,
    OpenInTab,
    OpenFolderOf,
    Cut,
    Copy,
    Paste,
    Rename,
    Trash,
    NewFolder,
    CopyPath,
    Share,
    SelectAll,
    Hidden,
    List,
    Grid,
    Split,
    NewTab,
    CloseTab,
    NextTab,
    PreviousTab,
    Search,
    EditPath,
    Refresh,
    Undo,
    Proposals,
    History,
    OtherPane,
    Menu,
    /// The menu of the selected files.
    SelectionMenu,
    Help,
    Close,
}

impl Do {
    /// Whether this is about the selected files, which only one page shows.
    const fn needs_files(self) -> bool {
        matches!(
            self,
            Self::Open
                | Self::OpenInTab
                | Self::Cut
                | Self::Copy
                | Self::Paste
                | Self::Rename
                | Self::Trash
                | Self::NewFolder
                | Self::CopyPath
                | Self::SelectAll
                | Self::OtherPane
                | Self::SelectionMenu
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Row(usize, usize),
    Blank(usize),
    Side(usize),
    Crumb(usize),
    Do(Do),
    Tab(usize),
    CloseTab(usize),
    Sort(usize, Column),
    ScrollBar(usize),
    Item(usize),
    Input(usize),
    Choice(usize),
    Button(usize),
    Spot(Spot),
    Apply(usize),
    Dismiss(usize),
    UndoBatch(usize),
    CancelJob,
    UndoLast,
    HideNote,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub rect: Rect,
    pub action: Action,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Files,
    Proposals,
    History,
}

#[derive(Debug)]
pub struct Tab {
    /// One, or two next to each other.
    pub panes: Vec<Pane>,
    pub active: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Folder(PathBuf),
    RecycleBin,
    Proposals,
    History,
}

/// A line in the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub icon: Icon,
    pub label: String,
    pub detail: String,
    pub target: Target,
    /// The heading above the first one of a group.
    pub heading: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub struct Job {
    pub title: String,
    pub step: usize,
    pub steps: usize,
    pub bytes: u64,
    pub total: u64,
    pub is_stopping: bool,
}

/// What the line at the bottom says about the last change.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub text: String,
    pub is_problem: bool,
    /// The batch that its button puts back.
    pub undo: Option<String>,
}

/// How a change ended.
#[derive(Clone, Debug, Default)]
pub struct Ended {
    pub batch: Option<String>,
    pub text: String,
    pub problems: Vec<String>,
    /// What is new, to select it.
    pub made: Vec<PathBuf>,
    pub is_undo: bool,
}

#[derive(Debug)]
pub struct Menu {
    pub items: Vec<(&'static str, &'static str, Do)>,
    /// What the menu belongs to. It opens below.
    pub anchor: Rect,
    pub cursor: Option<usize>,
}

#[derive(Debug)]
pub struct Rename {
    pub pane: u64,
    pub path: PathBuf,
    pub field: Field,
}

enum Grab {
    Row { pane: usize, at: usize, alone: bool },
    ScrollBar { pane: usize, offset: f32 },
}

/// Files that are being dragged over the window.
#[derive(Debug, Default)]
pub struct Drag {
    pub paths: Vec<PathBuf>,
    pub at: (f32, f32),
    pub over: Option<(Action, PathBuf)>,
}

pub struct Ui {
    pub theme: ThemeMode,
    pub home: PathBuf,
    pub now: Clock,
    pub local: fn(u64) -> Clock,
    pub has_close_button: bool,
    pub look: Look,
    pub page: Page,
    pub tabs: Vec<Tab>,
    pub tab: usize,
    pub places: Vec<Side>,
    pub drives: Vec<Side>,
    pub shares: Vec<(PathBuf, Access)>,
    pub proposals: Vec<Proposal>,
    pub batches: Option<Vec<Batch>>,
    pub proposal_log: Log,
    pub history_log: Log,
    pub cut: HashSet<PathBuf>,
    pub job: Option<Job>,
    pub note: Option<Note>,
    pub menu: Option<Menu>,
    pub dialog: Option<Dialog>,
    pub rename: Option<Rename>,
    pub path_field: Option<Field>,
    pub drag: Option<Drag>,
    pub focus: Option<Action>,
    pub hover: Option<Action>,
    pub pressed: Option<Action>,
    pub side_scroll: f32,
    pub most_side_scroll: f32,
    pub most_log_scroll: f32,
    pub log_area: Rect,
    pub hits: Vec<Hit>,
    pointer: (f32, f32),
    press_at: (f32, f32),
    grab: Option<Grab>,
    last_click: Option<(Action, Instant)>,
    commands: Vec<Command>,
    /// Batches made in this window, newest last.
    done: Vec<String>,
    next_pane: u64,
}

impl Ui {
    pub fn new(theme: ThemeMode, home: PathBuf, folder: PathBuf, local: fn(u64) -> Clock) -> Self {
        let mut ui = Self {
            theme,
            home,
            now: Clock::default(),
            local,
            has_close_button: false,
            look: Look::default(),
            page: Page::Files,
            tabs: Vec::new(),
            tab: 0,
            places: Vec::new(),
            drives: Vec::new(),
            shares: Vec::new(),
            proposals: Vec::new(),
            batches: None,
            proposal_log: Log::default(),
            history_log: Log::default(),
            cut: HashSet::new(),
            job: None,
            note: None,
            menu: None,
            dialog: None,
            rename: None,
            path_field: None,
            drag: None,
            focus: None,
            hover: None,
            pressed: None,
            side_scroll: 0.0,
            most_side_scroll: 0.0,
            most_log_scroll: 0.0,
            log_area: Rect::default(),
            hits: Vec::new(),
            pointer: (-1.0, -1.0),
            press_at: (0.0, 0.0),
            grab: None,
            last_click: None,
            commands: Vec::new(),
            done: Vec::new(),
            next_pane: 0,
        };
        ui.add_tab(folder);
        ui
    }

    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.tab]
    }

    pub fn pane(&self) -> &Pane {
        let tab = self.tab();
        &tab.panes[tab.active]
    }

    pub fn pane_mut(&mut self) -> &mut Pane {
        let tab = &mut self.tabs[self.tab];
        &mut tab.panes[tab.active]
    }

    fn pane_by_id(&mut self, id: u64) -> Option<&mut Pane> {
        self.tabs
            .iter_mut()
            .flat_map(|t| &mut t.panes)
            .find(|p| p.id == id)
    }

    /// The folders on screen, which have to be watched for changes.
    pub fn visible_folders(&self) -> Vec<PathBuf> {
        self.tab().panes.iter().map(|p| p.folder.clone()).collect()
    }

    pub fn title(&self) -> String {
        match self.page {
            Page::Files => format!("{} - Nabu", name_of(&self.pane().folder)),
            Page::Proposals => "Proposals - Nabu".to_string(),
            Page::History => "History - Nabu".to_string(),
        }
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn log(&self) -> &Log {
        if self.page == Page::History {
            &self.history_log
        } else {
            &self.proposal_log
        }
    }

    fn log_mut(&mut self) -> &mut Log {
        if self.page == Page::History {
            &mut self.history_log
        } else {
            &mut self.proposal_log
        }
    }

    /// What the page with proposals or earlier changes shows, from top to bottom.
    pub fn log_lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        if self.page == Page::History {
            for (i, batch) in self.batches.iter().flatten().enumerate() {
                lines.push(Line::Head(i));
                if self.history_log.open.contains(&batch.id) {
                    log::past_steps(i, &batch.steps, &self.home, &mut lines);
                }
            }
        } else {
            for (i, proposal) in self.proposals.iter().enumerate() {
                lines.push(Line::Head(i));
                if self.proposal_log.open.contains(&proposal.id) {
                    log::steps(i, proposal.steps.iter(), &self.home, None, &mut lines);
                }
            }
        }
        lines
    }

    pub fn is_left_out(&self, spot: Spot) -> bool {
        let Some(proposal) = self.proposals.get(spot.entry) else {
            return false;
        };
        let out = self.proposal_log.left_out.get(&proposal.id);
        out.zip(spot.step)
            .is_some_and(|(out, step)| out.contains(&step))
    }

    /// How many steps of a proposal would be done.
    pub fn kept(&self, proposal: &Proposal) -> usize {
        let out = self.proposal_log.left_out.get(&proposal.id);
        proposal.steps.len() - out.map_or(0, HashSet::len)
    }

    pub fn sides(&self) -> Vec<Side> {
        let fixed = |icon, label: &str, detail: String, target| Side {
            icon,
            label: label.to_string(),
            detail,
            target,
            heading: None,
        };
        let waiting = match self.proposals.len() {
            0 => String::new(),
            n => n.to_string(),
        };
        let mut sides = self.places.clone();
        if let Some(first) = self.drives.first() {
            sides.push(Side {
                heading: Some("Drives"),
                ..first.clone()
            });
            sides.extend_from_slice(&self.drives[1..]);
        }
        sides.push(Side {
            heading: Some("Changes"),
            ..fixed(Icon::Proposal, "Proposals", waiting, Target::Proposals)
        });
        sides.push(fixed(
            Icon::History,
            "History",
            String::new(),
            Target::History,
        ));
        for (i, (folder, access)) in self.shares.iter().enumerate() {
            let detail = match access {
                Access::Read => "read",
                Access::Ask => "ask",
                Access::Auto => "auto",
            };
            sides.push(Side {
                heading: (i == 0).then_some("Shared with agents"),
                ..fixed(
                    Icon::Shared,
                    &name_of(folder),
                    detail.to_string(),
                    Target::Folder(folder.clone()),
                )
            });
        }
        sides
    }

    /// The folders above the open one, from the top, and how each is called.
    pub fn crumbs(&self) -> Vec<(String, PathBuf)> {
        let folder = &self.pane().folder;
        let mut crumbs: Vec<(String, PathBuf)> = folder
            .ancestors()
            .take_while(|f| *f != self.home)
            .map(|f| (name_of(f), f.to_path_buf()))
            .collect();
        if folder.starts_with(&self.home) {
            crumbs.push(("Home".to_string(), self.home.clone()));
        }
        crumbs.reverse();
        crumbs
    }

    // What comes back from the other threads.

    pub fn listed(&mut self, pane: u64, folder: &Path, result: Result<Vec<Entry>, String>) {
        let look = self.look;
        let Some(pane) = self.pane_by_id(pane) else {
            return;
        };
        match result {
            Ok(entries) => pane.listed(folder, entries, &look),
            Err(text) => {
                let was_going = pane.going.take_if(|(to, _)| to == folder).is_some();
                if was_going && !pane.is_loaded {
                    pane.is_loaded = true;
                } else if !was_going && pane.folder == folder {
                    pane.clear_list();
                }
                self.fail(text);
            }
        }
    }

    pub fn found(
        &mut self,
        pane: u64,
        text: &str,
        results: Vec<Entry>,
        done: bool,
        cut_off: bool,
    ) -> bool {
        self.pane_by_id(pane)
            .is_some_and(|p| p.found(text, results, done, cut_off))
    }

    pub fn fail(&mut self, text: String) {
        self.note = Some(Note {
            text,
            is_problem: true,
            undo: None,
        });
    }

    pub fn conflict(&mut self, ops: Vec<Op>, taken: Vec<PathBuf>, folders: bool) {
        self.job = None;
        self.show(Dialog::Conflict {
            ops,
            taken,
            folders,
        });
    }

    pub fn ended(&mut self, ended: Ended) {
        self.job = None;
        if ended.is_undo {
            self.done.retain(|id| Some(id) != ended.batch.as_ref());
        } else {
            self.done.extend(ended.batch.clone());
        }
        let is_problem = !ended.problems.is_empty();
        if ended.problems.len() > 1 || (is_problem && ended.batch.is_some()) {
            self.show(Dialog::Message {
                title: if ended.batch.is_some() {
                    ended.text.clone()
                } else {
                    "Nothing was changed".to_string()
                },
                text: ended.problems.clone(),
            });
        }
        self.note = Some(Note {
            text: if is_problem && ended.batch.is_none() {
                ended.problems[0].clone()
            } else {
                ended.text
            },
            is_problem: is_problem && ended.batch.is_none(),
            undo: ended.batch.filter(|_| !ended.is_undo),
        });
        for pane in &mut self.tabs[self.tab].panes {
            let here = ended
                .made
                .iter()
                .filter(|p| p.parent() == Some(&pane.folder));
            let names: Vec<_> = here
                .filter_map(|p| Some(p.file_name()?.to_os_string()))
                .collect();
            if !names.is_empty() {
                pane.want = names;
            }
        }
        self.refresh();
    }

    pub fn set_proposals(&mut self, proposals: Vec<Proposal>) {
        let log = &mut self.proposal_log;
        for new in &proposals {
            let is_new = self.proposals.iter().all(|p| p.id != new.id);
            if is_new && proposals.len() == 1 {
                log.open.insert(new.id.clone());
            }
        }
        let known: HashSet<&String> = proposals.iter().map(|p| &p.id).collect();
        log.open.retain(|id| known.contains(id));
        log.left_out.retain(|id, _| known.contains(id));
        let current = self.proposals.get(log.cursor.entry).map(|p| &p.id);
        let at = proposals.iter().position(|p| Some(&p.id) == current);
        log.cursor = match at {
            Some(entry) => Spot {
                entry,
                ..log.cursor
            },
            None => Spot::default(),
        };
        self.proposals = proposals;
    }

    pub fn pasted(&mut self, text: &str) {
        if let Some(field) = self.field_mut() {
            field.insert(text);
            self.field_changed();
        }
    }

    /// Lists every visible folder again.
    pub fn refresh(&mut self) {
        let lists = self.tab().panes.iter().map(|p| Command::List {
            pane: p.id,
            folder: p.folder.clone(),
        });
        let lists: Vec<Command> = lists.collect();
        self.commands.extend(lists);
        if self.page == Page::History {
            self.commands.push(Command::LoadHistory);
        }
    }

    /// Selects an item as soon as its folder is listed.
    pub fn select(&mut self, path: &Path) {
        let name = path.file_name().map(|n| n.to_os_string());
        self.pane_mut().want = name.into_iter().collect();
    }

    // Moving around.

    fn add_pane(&mut self, folder: PathBuf) -> Pane {
        self.next_pane += 1;
        self.commands.push(Command::List {
            pane: self.next_pane,
            folder: folder.clone(),
        });
        Pane::new(self.next_pane, folder)
    }

    pub fn add_tab(&mut self, folder: PathBuf) {
        if self.tabs.len() >= MOST_TABS {
            return;
        }
        let pane = self.add_pane(folder);
        let at = if self.tabs.is_empty() {
            0
        } else {
            self.tab + 1
        };
        self.tabs.insert(
            at,
            Tab {
                panes: vec![pane],
                active: 0,
            },
        );
        self.tab = at;
        self.leave();
    }

    fn close_tab(&mut self, at: usize) {
        if self.tabs.len() == 1 {
            self.commands.push(Command::Close);
            return;
        }
        self.tabs.remove(at);
        if self.tab > at || self.tab == self.tabs.len() {
            self.tab -= 1;
        }
        self.go_to_tab(self.tab);
    }

    fn go_to_tab(&mut self, at: usize) {
        self.tab = at;
        self.leave();
        self.refresh();
    }

    /// Forgets what belonged to the folder that was open.
    fn leave(&mut self) {
        self.page = Page::Files;
        self.rename = None;
        self.path_field = None;
        self.focus = None;
        self.grab = None;
        self.commands.push(Command::StopSearch);
    }

    pub fn go(&mut self, folder: PathBuf) {
        self.travel(folder, Going::New);
    }

    fn travel(&mut self, folder: PathBuf, going: Going) {
        self.leave();
        let pane = self.pane_mut();
        pane.going = Some((folder.clone(), going));
        let pane = pane.id;
        self.commands.push(Command::List { pane, folder });
    }

    fn up(&mut self) {
        let pane = self.pane_mut();
        let Some(parent) = pane.folder.parent().map(Path::to_path_buf) else {
            return;
        };
        let name = pane.folder.file_name().map(|n| n.to_os_string());
        self.travel(parent, Going::New);
        self.pane_mut().want = name.into_iter().collect();
    }

    fn open(&mut self) {
        let pane = self.pane();
        let selected: Vec<(PathBuf, bool)> = pane
            .selection()
            .map(|e| (pane.folder.join(&e.name), e.folder))
            .collect();
        match &selected[..] {
            [] => {}
            [(folder, true)] => self.go(folder.clone()),
            all => {
                let files: Vec<PathBuf> = all
                    .iter()
                    .filter(|(_, folder)| !folder)
                    .map(|(path, _)| path.clone())
                    .collect();
                if !files.is_empty() {
                    self.commands.push(Command::Open(files));
                }
            }
        }
    }

    fn open_target(&mut self, target: &Target) {
        match target {
            Target::Folder(folder) => self.go(folder.clone()),
            Target::RecycleBin => self.commands.push(Command::RecycleBin),
            Target::Proposals => self.run(Do::Proposals),
            Target::History => self.run(Do::History),
        }
    }

    pub fn show(&mut self, dialog: Dialog) {
        self.menu = None;
        self.rename = None;
        self.focus = (!dialog.fields().is_empty()).then_some(Action::Input(0));
        self.dialog = Some(dialog);
    }

    fn open_menu(&mut self, anchor: Rect) {
        self.menu = Some(Menu {
            items: self.menu_items(),
            anchor,
            cursor: None,
        });
    }

    fn menu_items(&self) -> Vec<(&'static str, &'static str, Do)> {
        let pane = self.pane();
        let mut items = Vec::new();
        let count = pane.selection().take(2).count();
        if count > 0 {
            items.push(("Open", "Enter", Do::Open));
            if count == 1 && pane.selection().all(|e| e.folder) {
                items.push(("Open in a new tab", "Ctrl+Enter", Do::OpenInTab));
            }
            if pane.search.is_some() && count == 1 {
                items.push(("Show in its folder", "", Do::OpenFolderOf));
            }
            items.extend([
                ("Cut", "Ctrl+X", Do::Cut),
                ("Copy", "Ctrl+C", Do::Copy),
                ("Copy path", "Ctrl+Shift+C", Do::CopyPath),
            ]);
        }
        if pane.search.is_none() {
            items.push(("Paste", "Ctrl+V", Do::Paste));
        }
        if count > 0 {
            items.push(("Rename", "F2", Do::Rename));
            items.push(("Move to trash", "Delete", Do::Trash));
        }
        if pane.search.is_none() {
            items.push(("New folder", "Ctrl+Shift+N", Do::NewFolder));
        }
        items.push(("Share with agents", "", Do::Share));
        items
    }

    fn view_menu() -> Vec<(&'static str, &'static str, Do)> {
        vec![
            ("New tab", "Ctrl+T", Do::NewTab),
            ("New folder", "Ctrl+Shift+N", Do::NewFolder),
            ("Two folders side by side", "F3", Do::Split),
            ("Hidden files", "Ctrl+H", Do::Hidden),
            ("Select all", "Ctrl+A", Do::SelectAll),
            ("Undo last change", "Ctrl+Z", Do::Undo),
            ("Share with agents", "", Do::Share),
            ("Keys", "F1", Do::Help),
        ]
    }

    pub fn run(&mut self, what: Do) {
        let look = self.look;
        match what {
            Do::Back if self.page != Page::Files => self.leave(),
            Do::Back | Do::Forward => {
                let pane = self.pane();
                let (visits, going) = if what == Do::Back {
                    (&pane.back, Going::Back)
                } else {
                    (&pane.forward, Going::Forward)
                };
                if let Some(visit) = visits.last() {
                    self.travel(visit.folder.clone(), going);
                }
            }
            Do::Up if self.page != Page::Files => self.leave(),
            Do::Up => self.up(),
            Do::Open => self.open(),
            Do::OpenInTab => {
                let pane = self.pane();
                let folder = pane.selection().find(|e| e.folder);
                if let Some(folder) = folder.map(|e| pane.folder.join(&e.name)) {
                    self.add_tab(folder);
                }
            }
            Do::OpenFolderOf => {
                let Some(path) = self.pane().selected_paths().into_iter().next() else {
                    return;
                };
                if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                    self.go(parent.to_path_buf());
                    self.pane_mut().want = vec![name.to_os_string()];
                }
            }
            Do::Cut | Do::Copy => {
                let paths = self.pane().selected_paths();
                if paths.is_empty() {
                    return;
                }
                let cut = what == Do::Cut;
                self.cut = paths.iter().filter(|_| cut).cloned().collect();
                self.commands.push(Command::CopyFiles { paths, cut });
            }
            Do::Paste => {
                if self.pane().search.is_none() {
                    let folder = self.pane().folder.clone();
                    self.commands.push(Command::Paste(Into::Folder(folder)));
                }
            }
            Do::CopyPath => {
                let paths = self.pane().selected_paths();
                let paths = if paths.is_empty() {
                    vec![self.pane().folder.clone()]
                } else {
                    paths
                };
                let lines: Vec<String> = paths.iter().map(|p| shown(p)).collect();
                self.commands.push(Command::CopyText(lines.join("\n")));
            }
            Do::Rename => self.start_rename(),
            Do::Trash => {
                let ops: Vec<Op> = self
                    .pane()
                    .selected_paths()
                    .into_iter()
                    .map(|path| Op::Trash { path })
                    .collect();
                self.change(ops);
            }
            Do::NewFolder => {
                let name = Field::new("New folder");
                let folder = self.pane().folder.clone();
                self.show(Dialog::NewFolder { folder, name });
            }
            Do::Share => {
                let pane = self.pane();
                let selected: Vec<&Entry> = pane.selection().take(2).collect();
                let folder = match &selected[..] {
                    [one] if one.folder => pane.folder.join(&one.name),
                    _ => pane.folder.clone(),
                };
                let known = self.shares.iter().find(|(f, _)| *f == folder);
                let access = known.map_or(Some(Access::Ask), |(_, a)| Some(*a));
                self.show(Dialog::Share { folder, access });
            }
            Do::SelectAll => self.pane_mut().select_all(),
            Do::Hidden => self.set_look(Look {
                hidden: !look.hidden,
                ..look
            }),
            Do::List => self.set_look(Look {
                grid: false,
                ..look
            }),
            Do::Grid => self.set_look(Look { grid: true, ..look }),
            Do::Split => {
                self.page = Page::Files;
                if self.tab().panes.len() == 1 {
                    let pane = self.add_pane(self.pane().folder.clone());
                    self.tabs[self.tab].panes.push(pane);
                } else {
                    let tab = &mut self.tabs[self.tab];
                    tab.panes.swap(0, tab.active);
                    tab.panes.truncate(1);
                    tab.active = 0;
                }
            }
            Do::OtherPane => {
                let tab = &mut self.tabs[self.tab];
                tab.active = (tab.active + 1) % tab.panes.len();
            }
            Do::SelectionMenu => {
                let pane = self.pane();
                let rect = pane.rect(pane.cursor, &look);
                self.open_menu(rect);
            }
            Do::NewTab => self.add_tab(self.pane().folder.clone()),
            Do::CloseTab => self.close_tab(self.tab),
            Do::NextTab | Do::PreviousTab => {
                let step = if what == Do::NextTab {
                    1
                } else {
                    self.tabs.len() - 1
                };
                let to = (self.tab + step) % self.tabs.len();
                if to != self.tab {
                    self.go_to_tab(to);
                }
            }
            Do::Search => {
                self.page = Page::Files;
                self.focus = None;
                self.pane_mut().start_search();
            }
            Do::EditPath => {
                self.page = Page::Files;
                self.focus = None;
                let folder = shown(&self.pane().folder);
                self.path_field = Some(Field::new(folder));
            }
            Do::Refresh => self.refresh(),
            Do::Undo if self.job.is_some() => {}
            Do::Undo => match self.done.pop() {
                Some(batch) => self.commands.push(Command::Undo(batch)),
                None => self.run(Do::History),
            },
            Do::Proposals | Do::History => {
                self.leave();
                self.page = if what == Do::History {
                    self.commands.push(Command::LoadHistory);
                    Page::History
                } else {
                    Page::Proposals
                };
            }
            Do::Menu => {
                let anchor = self.hits.iter().find(|h| h.action == Action::Do(Do::Menu));
                let anchor = anchor.map(|h| h.rect).unwrap_or_default();
                self.menu = Some(Menu {
                    items: Self::view_menu(),
                    anchor,
                    cursor: None,
                });
            }
            Do::Help => self.show(Dialog::Help),
            Do::Close => self.commands.push(Command::Close),
        }
    }

    fn set_look(&mut self, look: Look) {
        self.look = look;
        for pane in self.tabs.iter_mut().flat_map(|t| &mut t.panes) {
            let at = pane.shown.get(pane.cursor).copied();
            pane.arrange(&look);
            pane.cursor = pane
                .shown
                .iter()
                .position(|i| Some(*i) == at)
                .unwrap_or(pane.cursor);
            pane.reveal = true;
        }
    }

    fn change(&mut self, ops: Vec<Op>) {
        if !ops.is_empty() {
            let conflict = Conflict::Stop;
            self.commands.push(Command::Change { ops, conflict });
        }
    }

    fn start_rename(&mut self) {
        let pane = self.pane();
        let selected = pane.selected_paths();
        if let [path] = &selected[..] {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                let text = "This name has characters that cannot be typed";
                return self.fail(text.to_string());
            };
            let folder = pane.selection().any(|e| e.folder);
            let stem = stem_and_ending(name, folder).0.len();
            self.rename = Some(Rename {
                pane: pane.id,
                path: path.clone(),
                field: Field::with_selection(name, stem),
            });
            self.pane_mut().reveal = true;
        } else if !selected.is_empty() {
            let folders = pane
                .selection()
                .filter(|e| e.folder)
                .map(|e| pane.folder.join(&e.name))
                .collect();
            let others = (0..pane.entries.len())
                .filter(|i| !pane.selected.contains(i))
                .map(|i| pane.entries[i].name.clone())
                .collect();
            self.show(Dialog::rename(selected, folders, others));
        }
    }

    fn finish_rename(&mut self) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let name = rename.field.text();
        let to = rename.path.with_file_name(name);
        if to == rename.path {
            return;
        }
        if let Some(problem) = bad_name(name) {
            return self.fail(format!("{name} {problem}"));
        }
        self.change(vec![Op::Move {
            from: rename.path,
            to,
        }]);
    }

    fn answer(&mut self, answer: Answer) {
        let can =
            answer == Answer::Cancel || self.dialog.as_ref().is_some_and(|d| d.problem().is_none());
        if !can {
            return;
        }
        self.focus = None;
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        match (answer, dialog) {
            (Answer::Create, Dialog::NewFolder { folder, name }) => {
                self.change(vec![Op::Mkdir {
                    path: folder.join(name.text()),
                }]);
            }
            (Answer::Rename, dialog) => {
                let all = dialog.renames();
                let ops = all.iter().filter(|r| r.changes()).map(|r| r.op());
                self.change(ops.collect());
            }
            (Answer::Share, Dialog::Share { folder, access }) => {
                self.commands.push(Command::Share { folder, access });
            }
            (Answer::Solve(conflict), Dialog::Conflict { ops, .. }) => {
                self.commands.push(Command::Change { ops, conflict });
            }
            _ => {}
        }
    }

    // Typing.

    /// The text that is being typed right now.
    pub fn field_mut(&mut self) -> Option<&mut Field> {
        if self.dialog.is_some() {
            let Some(Action::Input(at)) = self.focus else {
                return None;
            };
            return self.dialog.as_mut()?.field_mut(at);
        }
        if self.menu.is_some() || self.focus.is_some() {
            return None;
        }
        if self.rename.is_some() {
            return self.rename.as_mut().map(|r| &mut r.field);
        }
        if self.path_field.is_some() {
            return self.path_field.as_mut();
        }
        if self.page != Page::Files {
            return None;
        }
        let search = self.pane_mut().search.as_mut();
        search.filter(|s| s.is_typing).map(|s| &mut s.field)
    }

    fn field_changed(&mut self) {
        if self.dialog.is_some() || self.rename.is_some() || self.path_field.is_some() {
            return;
        }
        let pane = self.pane_mut();
        let Some(search) = &mut pane.search else {
            return;
        };
        let text = search.field.text().to_string();
        search.is_running = !text.trim().is_empty();
        let is_running = search.is_running;
        pane.clear_list();
        let command = if is_running {
            Command::Search {
                pane: pane.id,
                folder: pane.folder.clone(),
                text,
            }
        } else {
            Command::StopSearch
        };
        self.commands.push(command);
    }

    pub fn press(&mut self, press: Press) {
        if press.key == Some(Key::Escape) {
            return self.escape();
        }
        if let Some(field) = self.field_mut() {
            let typed = field.press(&press);
            let selected = field.selected().to_string();
            match typed {
                Typed::Changed => return self.field_changed(),
                Typed::Moved => return,
                Typed::Copy | Typed::Cut => {
                    if !selected.is_empty() {
                        self.commands.push(Command::CopyText(selected));
                    }
                    if typed == Typed::Cut {
                        self.pasted("");
                    }
                    return;
                }
                Typed::Paste => return self.commands.push(Command::Paste(Into::Field)),
                Typed::Ignored => {}
            }
        }
        if self.menu.is_some() {
            return self.press_in_menu(press);
        }
        let Some(key) = press.key else {
            return self.type_filter(&press);
        };
        if key == Key::Tab && !press.control {
            return self.move_focus(press.shift);
        }
        if self.dialog.is_some() {
            return self.press_in_dialog(key);
        }
        if self.rename.is_some() {
            if key == Key::Enter {
                self.finish_rename();
            }
            return;
        }
        if self.path_field.is_some() {
            if key == Key::Enter {
                self.finish_path();
            }
            return;
        }
        if let Some(what) = shortcut(&press) {
            if self.page == Page::Files || !what.needs_files() {
                self.run(what);
            }
            return;
        }
        if let Some(focus) = self.focus.clone() {
            match (key, &focus) {
                (Key::Enter | Key::Space, _) => return self.act(&focus),
                (Key::Down, Action::Side(i)) if i + 1 < self.sides().len() => {
                    self.focus = Some(Action::Side(i + 1));
                    return;
                }
                (Key::Up, Action::Side(i)) if *i > 0 => {
                    self.focus = Some(Action::Side(i - 1));
                    return;
                }
                (Key::Down | Key::Up, Action::Side(_)) => return,
                _ => self.focus = None,
            }
        }
        if self.page == Page::Files {
            self.press_in_files(key, &press);
        } else {
            self.press_in_log(key);
        }
    }

    fn escape(&mut self) {
        let look = self.look;
        if self.menu.take().is_some() || self.rename.take().is_some() {
            return;
        }
        if self.dialog.is_some() {
            return self.answer(Answer::Cancel);
        }
        if self.path_field.take().is_some() || self.focus.take().is_some() {
            return;
        }
        if self.page != Page::Files {
            return self.leave();
        }
        let pane = self.pane_mut();
        if pane.search.is_some() {
            pane.end_search(&look);
            self.commands.push(Command::StopSearch);
        } else if !pane.filter.is_empty() {
            pane.set_filter(String::new(), &look);
        } else if pane.going.take().is_some() {
            pane.want.clear();
        } else if !pane.selected.is_empty() {
            pane.selected.clear();
        } else {
            self.note = None;
        }
    }

    fn press_in_menu(&mut self, press: Press) {
        let Some(menu) = &mut self.menu else { return };
        let last = menu.items.len() - 1;
        menu.cursor = match (press.key, menu.cursor) {
            (Some(Key::Down), at) => Some(at.map_or(0, |at| if at == last { 0 } else { at + 1 })),
            (Some(Key::Up), at) => Some(at.map_or(last, |at| at.checked_sub(1).unwrap_or(last))),
            (Some(Key::Home), _) => Some(0),
            (Some(Key::End), _) => Some(last),
            (Some(Key::Enter | Key::Space), Some(at)) => return self.act(&Action::Item(at)),
            (_, at) => at,
        };
    }

    fn press_in_dialog(&mut self, key: Key) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let focus = self.focus.clone();
        match (key, &focus) {
            (Key::Enter | Key::Space, Some(action @ (Action::Button(_) | Action::Choice(_)))) => {
                self.act(action);
            }
            (Key::Enter, _) => {
                let answer = dialog.buttons().last().map(|(_, a)| *a);
                self.answer(answer.unwrap_or(Answer::Cancel));
            }
            (Key::Up | Key::Down, _) => {
                let down = key == Key::Down;
                match dialog {
                    Dialog::Share { access, .. } => {
                        let at = ACCESS.iter().position(|a| a == access).unwrap_or(0);
                        let to = if down { at + 1 } else { at.saturating_sub(1) };
                        *access = ACCESS[to.min(ACCESS.len() - 1)];
                    }
                    Dialog::Rename { scroll, .. } => *scroll += if down { 1.0 } else { -1.0 },
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn press_in_files(&mut self, key: Key, press: &Press) {
        let look = self.look;
        let pane = self.pane_mut();
        let last = pane.shown.len().saturating_sub(1);
        let (at, columns) = (pane.cursor, pane.columns);
        let page = pane.page(&look) * columns;
        let to = match key {
            Key::Down => (at + columns).min(last),
            Key::Up => at.checked_sub(columns).unwrap_or(at),
            Key::Right if look.grid => (at + 1).min(last),
            Key::Left if look.grid => at.saturating_sub(1),
            Key::PageDown => (at + page).min(last),
            Key::PageUp => at.saturating_sub(page),
            Key::Home => 0,
            Key::End => last,
            Key::Enter => return self.open(),
            Key::Right => return self.open_folder_at(at),
            Key::Left => return self.up(),
            Key::Backspace if pane.filter.is_empty() => return self.up(),
            Key::Backspace => {
                let mut filter = pane.filter.clone();
                filter.pop();
                return pane.set_filter(filter, &look);
            }
            Key::Space if pane.filter.is_empty() || press.control => {
                return pane.toggle(at);
            }
            _ => return self.type_filter(press),
        };
        if pane.shown.is_empty() {
            return;
        }
        pane.reveal = true;
        if press.shift {
            pane.select_to(to);
        } else if press.control {
            pane.cursor = to;
        } else if pane.selected.is_empty() && at == 0 && key == Key::Down {
            pane.select_only(0);
        } else {
            pane.select_only(to);
        }
    }

    fn open_folder_at(&mut self, at: usize) {
        let pane = self.pane();
        if pane.entry(at).is_some_and(|e| e.folder)
            && let Some(path) = pane.path(at)
        {
            self.go(path);
        }
    }

    fn type_filter(&mut self, press: &Press) {
        let Some(c) = press.text.filter(|c| !c.is_control()) else {
            return;
        };
        if press.control
            || press.alt
            || self.page != Page::Files
            || self.dialog.is_some()
            || self.menu.is_some()
        {
            return;
        }
        self.focus = None;
        let look = self.look;
        let pane = self.pane_mut();
        if let Some(search) = &mut pane.search {
            search.is_typing = true;
            search.field.press(press);
            return self.field_changed();
        }
        let filter = format!("{}{c}", pane.filter);
        pane.set_filter(filter, &look);
    }

    fn press_in_log(&mut self, key: Key) {
        let spots: Vec<Spot> = self.log_lines().iter().filter_map(Line::spot).collect();
        let now = self.log().cursor;
        let Some(at) = spots.iter().position(|s| *s == now) else {
            self.log_mut().cursor = Spot::default();
            return;
        };
        let page = (self.log_area.h / 30.0) as usize;
        let to = match key {
            Key::Down => at + 1,
            Key::Up => at.saturating_sub(1),
            Key::PageDown => at + page,
            Key::PageUp => at.saturating_sub(page),
            Key::Home => 0,
            Key::End => spots.len(),
            Key::Enter | Key::Space => return self.act(&Action::Spot(now)),
            Key::Right if now.step.is_none() => return self.unfold(now.entry, true),
            Key::Left => {
                self.unfold(now.entry, false);
                let log = self.log_mut();
                log.cursor.step = None;
                log.reveal = true;
                return;
            }
            Key::Backspace => return self.leave(),
            _ => return,
        };
        let log = self.log_mut();
        log.cursor = spots[to.min(spots.len() - 1)];
        log.reveal = true;
    }

    fn unfold(&mut self, entry: usize, open: bool) {
        let id = if self.page == Page::History {
            self.batches
                .as_ref()
                .and_then(|b| b.get(entry))
                .map(|b| b.id.clone())
        } else {
            self.proposals.get(entry).map(|p| p.id.clone())
        };
        let Some(id) = id else { return };
        let log = self.log_mut();
        if open {
            log.open.insert(id);
        } else {
            log.open.remove(&id);
        }
    }

    fn toggle_step(&mut self, entry: usize, step: usize) {
        let Some(proposal) = self.proposals.get(entry).filter(|p| !p.is_undo) else {
            return;
        };
        let out = self
            .proposal_log
            .left_out
            .entry(proposal.id.clone())
            .or_default();
        if out.contains(&step) {
            for i in log::needed(&proposal.steps, step) {
                out.remove(&i);
            }
        } else {
            out.extend(log::needing(&proposal.steps, step));
        }
    }

    fn finish_path(&mut self) {
        let Some(field) = self.path_field.take() else {
            return;
        };
        let text = field.text().trim();
        let path = match text.strip_prefix('~') {
            Some(rest) => self.home.join(rest.trim_start_matches(['/', '\\'])),
            None => self.pane().folder.join(text),
        };
        self.go(path);
    }

    fn move_focus(&mut self, back: bool) {
        let in_dialog = self.dialog.is_some();
        let mut stops: Vec<&Hit> = self
            .hits
            .iter()
            .filter(|h| match h.action {
                Action::Input(_) | Action::Choice(_) | Action::Button(_) => in_dialog,
                Action::Side(_)
                | Action::Crumb(_)
                | Action::Do(_)
                | Action::Tab(_)
                | Action::Sort(..)
                | Action::Apply(_)
                | Action::Dismiss(_)
                | Action::UndoBatch(_)
                | Action::CancelJob
                | Action::UndoLast => !in_dialog,
                _ => false,
            })
            .collect();
        if !in_dialog {
            stops.sort_by_key(|h| {
                let is_side = matches!(h.action, Action::Side(_));
                let middle = h.rect.y + h.rect.h / 2.0;
                (!is_side, middle as i32, h.rect.x as i32)
            });
        }
        let stops: Vec<Action> = stops.iter().map(|h| h.action.clone()).collect();
        if stops.is_empty() {
            return;
        }
        let at = self
            .focus
            .as_ref()
            .and_then(|f| stops.iter().position(|s| s == f));
        let next = match (at, back) {
            (None, false) => Some(0),
            (None, true) => Some(stops.len() - 1),
            (Some(at), false) => Some(at + 1),
            (Some(at), true) => at.checked_sub(1),
        };
        let next = next.and_then(|n| stops.get(n).cloned());
        // Between the last and the first control, the keys belong to the files again.
        self.focus = match next {
            None if in_dialog => stops.first().cloned(),
            next => next,
        };
        if let (Some(Action::Input(at)), Some(dialog)) = (&self.focus, &mut self.dialog)
            && let Some(field) = dialog.field_mut(*at)
        {
            *field = Field::new(field.text());
        }
    }

    /// Does what a click on something does.
    fn act(&mut self, action: &Action) {
        match action {
            Action::Side(i) => {
                if let Some(side) = self.sides().get(*i) {
                    self.open_target(&side.target);
                }
            }
            Action::Crumb(i) => {
                let crumbs = self.crumbs();
                let next = crumbs.get(i + 1).and_then(|c| c.1.file_name());
                let next = next.map(|n| n.to_os_string());
                if let Some((_, folder)) = crumbs.get(*i) {
                    self.go(folder.clone());
                    self.pane_mut().want = next.into_iter().collect();
                }
            }
            Action::Do(what) => self.run(*what),
            Action::Tab(i) => self.go_to_tab(*i),
            Action::CloseTab(i) => self.close_tab(*i),
            Action::Sort(pane, column) => {
                self.tabs[self.tab].active = *pane;
                let reverse = self.look.column == *column && !self.look.reverse;
                self.set_look(Look {
                    column: *column,
                    reverse,
                    ..self.look
                });
            }
            Action::Item(i) => {
                let item = self.menu.take().and_then(|m| m.items.get(*i).copied());
                if let Some((_, _, what)) = item {
                    self.run(what);
                }
            }
            Action::Input(_) => self.focus = Some(action.clone()),
            Action::Choice(i) => {
                if let Some(Dialog::Share { access, .. }) = &mut self.dialog {
                    *access = ACCESS[*i];
                }
            }
            Action::Button(i) => {
                let buttons = self.dialog.as_ref().map(Dialog::buttons);
                if let Some((_, answer)) = buttons.and_then(|b| b.get(*i).cloned()) {
                    self.answer(answer);
                }
            }
            Action::Spot(spot) => {
                self.log_mut().cursor = *spot;
                match spot.step {
                    Some(step) if self.page == Page::Proposals => {
                        self.toggle_step(spot.entry, step);
                    }
                    Some(_) => {}
                    None => {
                        let lines = self.log_lines();
                        let at = lines.iter().position(|l| *l == Line::Head(spot.entry));
                        let is_open = at
                            .and_then(|at| lines.get(at + 1))
                            .is_some_and(|next| !matches!(next, Line::Head(_)));
                        self.unfold(spot.entry, !is_open);
                    }
                }
            }
            Action::Apply(i) => {
                let Some(proposal) = self.proposals.get(*i) else {
                    return;
                };
                if self.job.is_some() || self.kept(proposal) == 0 {
                    return;
                }
                let id = proposal.id.clone();
                let out = self.proposal_log.left_out.get(&id);
                let mut left_out: Vec<usize> = out.into_iter().flatten().copied().collect();
                left_out.sort_unstable();
                self.commands.push(Command::Approve { id, left_out });
            }
            Action::Dismiss(i) => {
                if let Some(proposal) = self.proposals.get(*i) {
                    self.commands.push(Command::Decline(proposal.id.clone()));
                }
            }
            Action::UndoBatch(i) => {
                let batch = self.batches.as_ref().and_then(|b| b.get(*i));
                if let Some(batch) = batch.filter(|b| b.can_undo() && self.job.is_none()) {
                    self.commands.push(Command::Undo(batch.id.clone()));
                }
            }
            Action::CancelJob => {
                if let Some(job) = &mut self.job {
                    job.is_stopping = true;
                    self.commands.push(Command::CancelJob);
                }
            }
            Action::UndoLast => {
                let batch = self.note.take().and_then(|n| n.undo);
                self.commands.extend(batch.map(Command::Undo));
            }
            Action::HideNote => self.note = None,
            Action::Row(..) | Action::Blank(_) | Action::ScrollBar(_) => {}
        }
    }

    // The pointer.

    fn hit(&self, x: f32, y: f32) -> Option<&Hit> {
        self.hits.iter().rev().find(|h| h.rect.contains(x, y))
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) -> bool {
        self.pointer = (x, y);
        let look = self.look;
        if let Some(Grab::ScrollBar { pane, offset }) = self.grab {
            let pane = &mut self.tabs[self.tab].panes[pane];
            let most = pane.most_scroll(&look);
            let (top, track) = scroll_track(pane.area, most);
            pane.scroll = ((y - offset - top) / track * most).clamp(0.0, most);
            return true;
        }
        if let Some(Grab::Row { pane, at, .. }) = self.grab {
            let (from_x, from_y) = self.press_at;
            if (x - from_x).abs().max((y - from_y).abs()) < DRAG_AFTER {
                return false;
            }
            self.grab = None;
            self.pressed = None;
            let pane = &mut self.tabs[self.tab].panes[pane];
            if !pane.is_selected(at) {
                pane.select_only(at);
            }
            let paths = pane.selected_paths();
            self.commands.push(Command::Drag(paths));
            return true;
        }
        let over = self.hit(x, y).map(|h| h.action.clone());
        let changed = over != self.hover;
        self.hover = over;
        changed
    }

    pub fn is_over_text(&self) -> bool {
        matches!(self.hover, Some(Action::Input(_)))
    }

    pub fn pointer_leave(&mut self) -> bool {
        self.hover.take().is_some()
    }

    pub fn pointer_down(&mut self, button: MouseButton, press: &Press, at: Instant) {
        let (x, y) = self.pointer;
        self.press_at = (x, y);
        let hit = self.hit(x, y).cloned();
        let Some(hit) = hit else {
            if self.menu.take().is_none() {
                self.stop_typing();
            }
            return;
        };
        match button {
            MouseButton::Back => return self.run(Do::Back),
            MouseButton::Forward => return self.run(Do::Forward),
            MouseButton::Middle => return self.middle_click(&hit.action),
            MouseButton::Right => return self.right_click(&hit, press),
            MouseButton::Left => {}
        }
        if !matches!(hit.action, Action::Input(_)) && self.dialog.is_none() {
            self.stop_typing();
            self.focus = None;
        }
        let again = self
            .last_click
            .take()
            .is_some_and(|(action, before)| action == hit.action && at - before < DOUBLE_CLICK);
        self.pressed = Some(hit.action.clone());
        match hit.action {
            Action::Row(pane, row) if again && !press.control && !press.shift => {
                self.pressed = None;
                self.activate(pane);
                self.pane_mut().select_only(row);
                self.open();
            }
            Action::Row(index, row) => {
                self.activate(index);
                let pane = self.pane_mut();
                let was_selected = pane.is_selected(row);
                if press.control {
                    pane.toggle(row);
                } else if press.shift {
                    pane.select_to(row);
                } else if !was_selected {
                    pane.select_only(row);
                }
                self.grab = Some(Grab::Row {
                    pane: index,
                    at: row,
                    alone: was_selected && !press.control && !press.shift,
                });
                self.last_click = Some((hit.action, at));
            }
            Action::Blank(pane) => {
                self.activate(pane);
                if !press.control && !press.shift {
                    self.pane_mut().selected.clear();
                }
            }
            Action::ScrollBar(index) => {
                let look = self.look;
                let pane = &mut self.tabs[self.tab].panes[index];
                let most = pane.most_scroll(&look);
                let thumb = scroll_thumb(pane.area, pane.scroll, most);
                let offset = if thumb.contains(thumb.x, y) {
                    y - thumb.y
                } else {
                    thumb.h / 2.0
                };
                self.grab = Some(Grab::ScrollBar {
                    pane: index,
                    offset,
                });
                self.pointer_move(x, y);
            }
            _ => {}
        }
    }

    fn activate(&mut self, pane: usize) {
        self.tabs[self.tab].active = pane;
    }

    fn stop_typing(&mut self) {
        if self.rename.is_some() {
            self.finish_rename();
        }
        self.path_field = None;
        if let Some(search) = &mut self.pane_mut().search {
            search.is_typing = false;
        }
    }

    fn middle_click(&mut self, action: &Action) {
        match action {
            Action::Tab(i) => self.close_tab(*i),
            Action::Row(pane, row) => {
                self.activate(*pane);
                let pane = self.pane();
                let folder = pane.entry(*row).filter(|e| e.folder);
                if let Some(folder) = folder.and_then(|_| pane.path(*row)) {
                    self.add_tab(folder);
                }
            }
            Action::Side(i) => {
                if let Some(Target::Folder(folder)) = self.sides().get(*i).map(|s| &s.target) {
                    self.add_tab(folder.clone());
                }
            }
            _ => {}
        }
    }

    fn right_click(&mut self, hit: &Hit, press: &Press) {
        if self.dialog.is_some() || self.menu.take().is_some() {
            return;
        }
        match hit.action {
            Action::Row(pane, row) => {
                self.activate(pane);
                let pane = self.pane_mut();
                if !pane.is_selected(row) && !press.control {
                    pane.select_only(row);
                }
            }
            Action::Blank(pane) => {
                self.activate(pane);
                self.pane_mut().selected.clear();
            }
            _ => return,
        }
        self.stop_typing();
        let (x, y) = self.pointer;
        self.open_menu(Rect::new(x, y, 0.0, 0.0));
    }

    pub fn pointer_up(&mut self) {
        let (x, y) = self.pointer;
        if let Some(Grab::Row {
            at, alone: true, ..
        }) = self.grab.take()
        {
            self.pane_mut().select_only(at);
        }
        let Some(pressed) = self.pressed.take() else {
            return;
        };
        let over = self.hit(x, y).map(|h| h.action.clone());
        if over.as_ref() == Some(&pressed) {
            self.act(&pressed);
        }
    }

    pub fn wheel(&mut self, by: f32) -> bool {
        let look = self.look;
        let (x, y) = self.pointer;
        if self.menu.is_some() {
            return false;
        }
        if let Some(dialog) = &mut self.dialog {
            if let Dialog::Rename { scroll, .. } = dialog {
                *scroll += by / 24.0;
                return true;
            }
            return false;
        }
        let (scroll, most) = if matches!(self.hit(x, y), Some(h) if matches!(h.action, Action::Side(_)))
        {
            (&mut self.side_scroll, self.most_side_scroll)
        } else if self.page != Page::Files {
            let most = self.most_log_scroll;
            (&mut self.log_mut().scroll, most)
        } else {
            let tab = &mut self.tabs[self.tab];
            let over = tab.panes.iter().position(|p| p.area.contains(x, y));
            let pane = &mut tab.panes[over.unwrap_or(tab.active)];
            let most = pane.most_scroll(&look);
            (&mut pane.scroll, most)
        };
        let before = *scroll;
        *scroll = (*scroll + by).clamp(0.0, most);
        *scroll != before
    }

    // Dragging files over the window.

    /// Notes where files would go. Returns whether they can be dropped there.
    pub fn drag_over(&mut self, paths: &[PathBuf], x: f32, y: f32) -> bool {
        self.pointer = (x, y);
        let over = self.hit(x, y).map(|h| h.action.clone());
        let target = over.and_then(|action| {
            let folder = self.drop_folder(&action)?;
            let is_own = |p: &PathBuf| folder.starts_with(p) || p.parent() == Some(&folder);
            (paths.is_empty() || !paths.iter().all(is_own)).then_some((action, folder))
        });
        let can = target.is_some();
        self.hover = None;
        self.drag = Some(Drag {
            paths: paths.to_vec(),
            at: (x, y),
            over: target,
        });
        can
    }

    fn drop_folder(&self, action: &Action) -> Option<PathBuf> {
        if self.dialog.is_some() || self.menu.is_some() {
            return None;
        }
        let tab = self.tab();
        let open = |pane: &Pane| pane.search.is_none().then(|| pane.folder.clone());
        match action {
            Action::Row(pane, row) => {
                let pane = &tab.panes[*pane];
                match pane.entry(*row) {
                    Some(entry) if entry.folder => pane.path(*row),
                    _ => open(pane),
                }
            }
            Action::Blank(pane) => open(&tab.panes[*pane]),
            Action::Crumb(i) => self.crumbs().get(*i).map(|c| c.1.clone()),
            Action::Side(i) => match &self.sides().get(*i)?.target {
                Target::Folder(folder) => Some(folder.clone()),
                _ => None,
            },
            Action::Tab(i) => {
                let tab = &self.tabs[*i];
                open(&tab.panes[tab.active])
            }
            _ => None,
        }
    }

    pub fn drag_leave(&mut self) {
        self.drag = None;
    }

    pub fn drop(&mut self, paths: Vec<PathBuf>, how: How) {
        let Some((_, into)) = self.drag.take().and_then(|d| d.over) else {
            return;
        };
        self.transfer(paths, into, how);
    }

    pub fn transfer(&mut self, paths: Vec<PathBuf>, into: PathBuf, how: How) {
        if how == How::Move {
            self.cut.clear();
        }
        if !paths.is_empty() {
            self.commands.push(Command::Transfer { paths, into, how });
        }
    }

    /// The line at the bottom when nothing else is going on.
    pub fn summary(&self) -> String {
        let pane = self.pane();
        if let Some((to, _)) = pane.going.as_ref().filter(|_| pane.is_loaded) {
            return format!("Opening {}", tidy(to, &self.home));
        }
        let selected = pane.selection().count();
        if selected > 0 {
            let size: u64 = pane.selection().map(|e| e.size).sum();
            let what = count(selected, "item");
            return if size > 0 {
                format!("{what} selected, {}", crate::words::size(size))
            } else {
                format!("{what} selected")
            };
        }
        count(pane.shown.len(), "item")
    }

    pub fn batch_title(batch: &Batch) -> String {
        if batch.title.is_empty() {
            let steps: Vec<Op> = batch.steps.iter().map(|(op, _)| op.clone()).collect();
            describe(&steps)
        } else {
            nabu_engine::printable(&batch.title)
        }
    }
}

pub const ACCESS: [Option<Access>; 4] = [
    None,
    Some(Access::Read),
    Some(Access::Ask),
    Some(Access::Auto),
];

/// Where the scroll bar starts and how far it can go.
pub fn scroll_track(area: Rect, most: f32) -> (f32, f32) {
    let thumb = scroll_thumb(area, 0.0, most);
    (area.y + 4.0, (area.h - 8.0 - thumb.h).max(1.0))
}

pub fn scroll_thumb(area: Rect, scroll: f32, most: f32) -> Rect {
    let track = area.h - 8.0;
    let height = (track * area.h / (area.h + most)).max(28.0);
    let y = area.y + 4.0 + (track - height) * (scroll / most.max(1.0));
    Rect::new(area.right() - 8.0, y, 4.0, height)
}

fn shortcut(press: &Press) -> Option<Do> {
    let key = press.key?;
    Some(match (press.control, press.shift, press.alt, key) {
        (false, _, true, Key::Left) => Do::Back,
        (false, _, true, Key::Right) => Do::Forward,
        (false, _, true, Key::Up) => Do::Up,
        (true, _, _, Key::Tab) if press.shift => Do::PreviousTab,
        (true, _, _, Key::Tab) => Do::NextTab,
        (true, _, _, Key::Enter) => Do::OpenInTab,
        (true, true, _, Key::Char('n')) => Do::NewFolder,
        (true, true, _, Key::Char('c')) => Do::CopyPath,
        (true, false, false, Key::Char(c)) => match c {
            'a' => Do::SelectAll,
            'c' => Do::Copy,
            'x' => Do::Cut,
            'v' => Do::Paste,
            'f' => Do::Search,
            'h' => Do::Hidden,
            'l' => Do::EditPath,
            'q' => Do::Close,
            'r' => Do::Refresh,
            't' => Do::NewTab,
            'w' => Do::CloseTab,
            'z' => Do::Undo,
            '1' => Do::List,
            '2' => Do::Grid,
            _ => return None,
        },
        (false, _, false, Key::Delete) => Do::Trash,
        (false, _, false, Key::Menu) => Do::SelectionMenu,
        (false, _, false, Key::F(n)) => match n {
            1 => Do::Help,
            2 => Do::Rename,
            3 => Do::Split,
            5 => Do::Refresh,
            6 => Do::OtherPane,
            10 if press.shift => Do::SelectionMenu,
            10 => Do::Menu,
            _ => return None,
        },
        _ => return None,
    })
}

/// The keys in the help, which are the ones above.
pub const KEYS: [(&str, &str); 22] = [
    ("Type", "Filter this folder"),
    ("Ctrl+F", "Search below this folder"),
    ("Enter", "Open"),
    ("Backspace, Alt+Up", "Folder above"),
    ("Alt+Left, Alt+Right", "Back, forward"),
    ("Ctrl+L", "Type a path"),
    ("Space", "Select, or not"),
    ("Shift+arrows", "Select several"),
    ("Ctrl+A", "Select all"),
    ("Ctrl+C, X, V", "Copy, cut, paste"),
    ("Ctrl+Shift+C", "Copy path"),
    ("F2", "Rename"),
    ("Delete", "Move to trash"),
    ("Ctrl+Z", "Undo last change"),
    ("Ctrl+Shift+N", "New folder"),
    ("Ctrl+1, Ctrl+2", "List, grid"),
    ("Ctrl+H", "Hidden files"),
    ("F3, F6", "Two folders, other one"),
    ("Ctrl+T, Ctrl+W", "New tab, close tab"),
    ("Ctrl+Tab", "Next tab"),
    ("Menu, Shift+F10", "Menu of the selection"),
    ("Tab", "Go through the buttons"),
];
