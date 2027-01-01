//! The window: connects what it shows to the disk, the agents and the desktop.

mod clock;
mod fonts;
#[cfg(target_os = "linux")]
mod linux;
mod open;
mod pictures;
mod places;
mod search;
mod settings;
mod theme;
mod watch;
#[cfg(windows)]
mod windows;
mod work;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use nabu_agent::{Proposals, Publisher, Shares};
use nabu_engine::{Batch, Engine, Entry, Folders, Op, list};
use nabu_ui::{
    Access, Assets, Command, Ended, Frame, How, Into, Job, Note, Page, Pixmap, Proposal, Side, Ui,
    paint, wanted_pictures,
};

#[cfg(target_os = "linux")]
use linux as desktop;
use settings::Settings;
#[cfg(windows)]
use windows as desktop;
use work::Task;

const FIRST_LIST: Duration = Duration::from_millis(60);
const MOST_HISTORY: usize = 300;

pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// What another thread found out.
enum Event {
    Listed {
        pane: u64,
        folder: PathBuf,
        result: Result<Vec<Entry>, String>,
    },
    Found {
        pane: u64,
        text: String,
        results: Vec<Entry>,
        done: bool,
        cut_off: bool,
    },
    Places(Vec<Side>, Vec<Side>),
    Shares(Vec<(PathBuf, Access)>),
    Proposals(Vec<Proposal>),
    History(Vec<Batch>),
    Progress(Job),
    Conflict {
        ops: Vec<Op>,
        taken: Vec<PathBuf>,
        folders: bool,
    },
    Ended(Ended),
    /// One change is over, whatever came of it.
    Idle,
    Failed(String),
    Picture {
        path: PathBuf,
        modified: u64,
        pixels: Option<Pixmap>,
    },
    Font(&'static [u8], u32),
    Changed(Vec<PathBuf>),
    Pasted(Into, Clip),
}

/// What the clipboard holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clip {
    Files { paths: Vec<PathBuf>, cut: bool },
    Text(String),
    Nothing,
}

/// What only the desktop can do.
pub enum Request {
    CopyFiles { paths: Vec<PathBuf>, cut: bool },
    CopyText(String),
    Paste(Into),
    Drag(Vec<PathBuf>),
}

/// Sends events to the window from any thread.
#[derive(Clone)]
pub struct Outbox {
    events: Sender<Event>,
    wake: Wake,
}

impl Outbox {
    fn send(&self, event: Event) {
        if self.events.send(event).is_ok() {
            (self.wake)();
        }
    }

    pub fn pasted(&self, into: Into, clip: Clip) {
        self.send(Event::Pasted(into, clip));
    }

    fn run(&self, work: impl FnOnce(&Self) + Send + 'static) {
        let outbox = self.clone();
        thread::spawn(move || work(&outbox));
    }
}

pub struct App {
    pub ui: Ui,
    folders: Folders,
    assets: Assets,
    outbox: Outbox,
    events: Receiver<Event>,
    worker: work::Worker,
    search: search::Search,
    pictures: pictures::Pictures,
    fonts: fonts::Fonts,
    watcher: Option<watch::Watcher>,
    watched: Vec<PathBuf>,
    is_paused: bool,
    settings: Settings,
    publisher: Option<Publisher>,
    published: (PathBuf, Vec<PathBuf>),
    was_focused: bool,
    is_closing: bool,
}

/// Opens the window and returns when it is closed.
pub fn run(at: Option<&Path>) -> Result<(), String> {
    let folders = Folders::from_env()?;
    let (folder, selected) = start_at(at, &folders.home)?;
    desktop::run(folders, folder, selected)
}

/// A file opens the folder it is in.
fn start_at(at: Option<&Path>, home: &Path) -> Result<(PathBuf, Option<PathBuf>), String> {
    let Some(at) = at else {
        return Ok((home.to_path_buf(), None));
    };
    let path = std::path::absolute(at).map_err(|e| format!("{}: {e}", at.display()))?;
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_dir() => Ok((path, None)),
        Ok(_) => {
            let folder = path.parent().unwrap_or(&path).to_path_buf();
            Ok((folder, Some(path)))
        }
        Err(e) => Err(format!("cannot open {}: {e}", path.display())),
    }
}

impl App {
    fn start(folders: Folders, folder: PathBuf, selected: Option<PathBuf>, wake: Wake) -> Self {
        let (events, inbox) = channel();
        let outbox = Outbox { events, wake };
        let settings = Settings::load(&folders);
        let mut ui = Ui::new(theme::detect(), folders.home.clone(), folder, clock::local);
        ui.look = settings.look();
        ui.now = clock::now();
        if let Some(path) = selected {
            ui.select(&path);
        }
        let mut app = Self {
            ui,
            assets: Assets::load(),
            worker: work::Worker::start(&folders, &outbox),
            search: search::Search::default(),
            pictures: pictures::Pictures::default(),
            fonts: fonts::Fonts::default(),
            watcher: watch::Watcher::start(&outbox),
            watched: Vec::new(),
            is_paused: false,
            publisher: None,
            published: Default::default(),
            settings,
            folders,
            outbox,
            events: inbox,
            was_focused: false,
            is_closing: false,
        };
        app.update();
        app.load_rest();
        app
    }

    /// Gives the files a moment to arrive, so that the first picture is not empty.
    fn wait_for_files(&mut self) {
        let until = Instant::now() + FIRST_LIST;
        while let Ok(event) = self
            .events
            .recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            let is_listing = matches!(event, Event::Listed { .. });
            self.handle(event);
            if is_listing {
                break;
            }
        }
    }

    /// Loads what the sidebar shows. Also called when the window is used again.
    fn load_rest(&self) {
        let folders = self.folders.clone();
        self.outbox.run(move |out| {
            out.send(Event::Shares(shares(&folders)));
            out.send(Event::Proposals(proposals(&folders)));
            let (places, drives) = places::find(&folders);
            out.send(Event::Places(places, drives));
        });
    }

    /// Called when the window gets the keyboard.
    pub fn focused(&mut self) {
        if !std::mem::replace(&mut self.was_focused, true) {
            return;
        }
        self.ui.theme = theme::detect();
        self.ui.now = clock::now();
        self.published = Default::default();
        self.publish();
        self.load_rest();
    }

    /// Takes in what other threads found. Returns whether something changed.
    pub fn deliver(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.events.try_recv() {
            self.handle(event);
            changed = true;
        }
        changed
    }

    fn handle(&mut self, event: Event) {
        let ui = &mut self.ui;
        match event {
            Event::Listed {
                pane,
                folder,
                result,
            } => {
                ui.now = clock::now();
                ui.listed(pane, &folder, result);
            }
            Event::Found {
                pane,
                text,
                results,
                done,
                cut_off,
            } => {
                ui.found(pane, &text, results, done, cut_off);
            }
            Event::Places(places, drives) => (ui.places, ui.drives) = (places, drives),
            Event::Shares(shares) => ui.shares = shares,
            Event::Proposals(proposals) => ui.set_proposals(proposals),
            Event::History(batches) => ui.batches = Some(batches),
            Event::Progress(job) => {
                let is_stopping = ui.job.as_ref().is_some_and(|j| j.is_stopping);
                ui.job = Some(Job { is_stopping, ..job });
            }
            Event::Conflict {
                ops,
                taken,
                folders,
            } => ui.conflict(ops, taken, folders),
            Event::Ended(ended) => ui.ended(ended),
            Event::Idle => self.is_paused = false,
            Event::Failed(text) => ui.fail(text),
            Event::Picture {
                path,
                modified,
                pixels,
            } => self.assets.add_picture(path, modified, pixels),
            Event::Font(bytes, index) => {
                self.assets.add_font(bytes, index);
            }
            Event::Changed(folders) => self.changed(&folders),
            Event::Pasted(Into::Field, Clip::Text(text)) => ui.pasted(&text),
            Event::Pasted(Into::Folder(folder), Clip::Files { paths, cut }) => {
                let how = if cut { How::Move } else { How::Copy };
                ui.transfer(paths, folder, how);
            }
            Event::Pasted(Into::Folder(_), _) => {
                ui.fail("There are no files to paste".to_string());
            }
            Event::Pasted(Into::Field, _) => {}
        }
    }

    fn changed(&mut self, folders: &[PathBuf]) {
        let has = |folder: &Path| folders.iter().any(|f| f == folder);
        for pane in &self.ui.tab().panes {
            if has(&pane.folder) {
                self.list(pane.id, pane.folder.clone());
            }
        }
        if has(&self.folders.state.join("proposals")) {
            let folders = self.folders.clone();
            self.outbox
                .run(move |out| out.send(Event::Proposals(proposals(&folders))));
        }
        if self.ui.page == Page::History && has(&self.folders.state.join("history")) {
            self.load_history();
        }
    }

    fn list(&self, pane: u64, folder: PathBuf) {
        self.outbox.run(move |out| {
            let result = list(&folder).map_err(|e| e.to_string());
            out.send(Event::Listed {
                pane,
                folder,
                result,
            });
        });
    }

    fn load_history(&self) {
        let folders = self.folders.clone();
        self.outbox
            .run(move |out| match Engine::of(&folders).history() {
                Ok(all) => out.send(Event::History(all.take(MOST_HISTORY).collect())),
                Err(e) => out.send(Event::Failed(e.to_string())),
            });
    }

    /// Does what the last input asked for, and returns what the desktop has to do.
    pub fn update(&mut self) -> Vec<Request> {
        let mut requests = Vec::new();
        for command in self.ui.take_commands() {
            match command {
                Command::List { pane, folder } => self.list(pane, folder),
                Command::Search { pane, folder, text } => {
                    let hidden = self.ui.look.hidden;
                    self.search.start(&self.outbox, pane, folder, text, hidden);
                }
                Command::StopSearch => self.search.stop(),
                Command::Open(paths) => self.outbox.run(move |out| {
                    if let Err(text) = open::files(&paths) {
                        out.send(Event::Failed(text));
                    }
                }),
                Command::RecycleBin => self.outbox.run(|out| {
                    if let Err(text) = open::recycle_bin() {
                        out.send(Event::Failed(text));
                    }
                }),
                Command::Change { ops, conflict } => {
                    self.start_change(Task::Change { ops, conflict })
                }
                Command::Transfer { paths, into, how } => {
                    self.start_change(Task::Transfer { paths, into, how });
                }
                Command::Undo(id) => self.start_change(Task::Undo(id)),
                Command::Approve { id, left_out } => {
                    self.start_change(Task::Approve { id, left_out });
                }
                Command::Decline(id) => self.start_change(Task::Decline(id)),
                Command::CancelJob => self.worker.stop_current(),
                Command::LoadHistory => self.load_history(),
                Command::Share { folder, access } => {
                    let folders = self.folders.clone();
                    self.outbox.run(move |out| {
                        if let Err(text) = share(&folders, &folder, access) {
                            out.send(Event::Failed(text));
                        }
                        out.send(Event::Shares(shares(&folders)));
                    });
                }
                Command::CopyFiles { paths, cut } => {
                    requests.push(Request::CopyFiles { paths, cut });
                }
                Command::CopyText(text) => requests.push(Request::CopyText(text)),
                Command::Paste(into) => requests.push(Request::Paste(into)),
                Command::Drag(paths) => requests.push(Request::Drag(paths)),
                Command::Close => self.close(),
            }
        }
        self.watch();
        self.publish();
        requests
    }

    /// Closes the window, but asks for it twice while files are being changed.
    pub fn close(&mut self) {
        if self.worker.is_busy() && !self.worker.is_stopping() {
            self.ui.note = Some(Note {
                text: "Files are still being changed. Close again to stop that".to_string(),
                is_problem: true,
                undo: None,
            });
            self.worker.warn();
            return;
        }
        self.is_closing = true;
    }

    pub fn is_closing(&self) -> bool {
        self.is_closing
    }

    fn start_change(&mut self, task: Task) {
        // Windows refuses to move folders while something watches them.
        if cfg!(windows)
            && let Some(watcher) = &self.watcher
        {
            watcher.release();
            self.watched.clear();
            self.is_paused = true;
        }
        self.worker.add(task);
    }

    fn watch(&mut self) {
        if self.is_paused {
            return;
        }
        let mut folders = self.ui.visible_folders();
        folders.extend(
            Proposals::new(&self.folders)
                .folder()
                .map(Path::to_path_buf),
        );
        folders.push(self.folders.state.join("history"));
        if folders != self.watched
            && let Some(watcher) = &self.watcher
        {
            watcher.set(folders.clone());
            self.watched = folders;
        }
    }

    fn publish(&mut self) {
        let pane = self.ui.pane();
        let now = (pane.folder.clone(), pane.selected_paths());
        if now == self.published {
            return;
        }
        if self.publisher.is_none() {
            self.publisher = Publisher::new(&self.folders).ok();
        }
        if let Some(publisher) = &self.publisher {
            let _ = publisher.publish(&now.0, &now.1);
        }
        self.published = now;
    }

    /// Draws the window with red and blue swapped, which is what both desktops use.
    pub fn paint(&mut self, mut frame: Frame) {
        paint(&mut self.ui, &mut frame, &mut self.assets);
        for pixel in frame.pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let wanted = wanted_pictures(&self.ui, &self.assets);
        let side = (nabu_ui::THUMB * frame.scale).ceil() as u32;
        self.pictures.want(&self.outbox, wanted, side);
        let missing = self.assets.missing();
        if !missing.is_empty() {
            self.fonts.find(&self.outbox, missing);
        }
    }

    /// Stops everything and keeps how files are shown for the next time.
    fn finish(mut self, size: (u32, u32)) {
        self.search.stop();
        self.settings.store(&self.folders, &self.ui.look, size);
        drop(self.publisher.take());
        self.worker.finish();
    }

    fn size(&self) -> (u32, u32) {
        self.settings.size()
    }
}

fn shares(folders: &Folders) -> Vec<(PathBuf, Access)> {
    let shares = Shares::load(folders).unwrap_or_default().folders;
    shares
        .into_iter()
        .map(|s| (s.path, work::access(s.level)))
        .collect()
}

fn share(folders: &Folders, folder: &Path, access: Option<Access>) -> Result<(), String> {
    match access {
        Some(access) => Shares::add(folders, folder, work::level(access)).map(drop),
        None => match Shares::load(folders)?
            .folders
            .iter()
            .any(|s| s.path == folder)
        {
            true => Shares::remove(folders, folder).map(drop),
            false => Ok(()),
        },
    }
}

fn proposals(folders: &Folders) -> Vec<Proposal> {
    let waiting = Proposals::new(folders).waiting().unwrap_or_default();
    let shown = |(id, proposal): (String, nabu_agent::Proposal)| Proposal {
        id,
        at: proposal.at,
        who: proposal.who,
        title: proposal.what.title().to_string(),
        steps: proposal.what.steps().to_vec(),
        is_undo: matches!(proposal.what, nabu_agent::What::Undo { .. }),
    };
    waiting.into_iter().map(shown).collect()
}
