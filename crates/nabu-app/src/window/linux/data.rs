//! The clipboard, and files that are dragged between windows.

use std::ffi::{CStr, CString, OsString};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use nabu_ui::{How, Into};
use rustix::pipe::{PipeFlags, pipe_with};
use wayrs_client::object::{ObjectId, Proxy};
use wayrs_client::protocol::wl_data_device_manager::DndAction;
use wayrs_client::protocol::{
    WlDataDevice, WlDataDeviceManager, WlDataOffer, WlDataSource, wl_data_device, wl_data_offer,
    wl_data_source,
};
use wayrs_client::{Connection, EventCtx};

use super::Window;
use crate::window::Clip;

const FILES: &CStr = c"text/uri-list";
/// A first line with `copy` or `cut`, then the files.
const GNOME_FILES: &CStr = c"x-special/gnome-copied-files";
/// `1` when the files were cut.
const KDE_CUT: &CStr = c"application/x-kde-cutselection";
const TEXT: [&CStr; 5] = [
    c"text/plain;charset=utf-8",
    c"UTF8_STRING",
    c"text/plain",
    c"TEXT",
    c"STRING",
];
const MOST_BYTES: u64 = 16 << 20;

struct Offer {
    offer: WlDataOffer,
    types: Vec<CString>,
    /// What the desktop wants to happen with files that are dropped.
    action: DndAction,
}

impl Offer {
    fn has(&self, kind: &CStr) -> bool {
        self.types.iter().any(|t| t.as_c_str() == kind)
    }

    /// Asks for the data. The other app writes it while the returned end is read.
    fn read(&self, conn: &mut Connection<Window>, kind: &CStr) -> Option<OwnedFd> {
        let (reader, writer) = pipe_with(PipeFlags::CLOEXEC).ok()?;
        self.offer.receive(conn, kind.to_owned(), writer);
        Some(reader)
    }
}

struct Incoming {
    offer: Offer,
    serial: u32,
    accepted: Option<DndAction>,
}

/// What was copied here, and the object that other apps ask for it.
struct Copied {
    source: WlDataSource,
    clip: Clip,
}

#[derive(Default)]
pub struct Data {
    manager: Option<WlDataDeviceManager>,
    device: Option<WlDataDevice>,
    /// Offers of which it is not known yet what they are for.
    new: Vec<Offer>,
    clipboard: Option<Offer>,
    copied: Option<Copied>,
    incoming: Option<Incoming>,
    /// Files that are dragged out of this window.
    dragged: Option<(WlDataSource, Vec<PathBuf>)>,
    /// Dropped files that are still being read.
    reading: Vec<(WlDataOffer, Arc<AtomicBool>)>,
}

impl Data {
    pub fn open(&mut self, conn: &mut Connection<Window>, seat: super::WlSeat) {
        self.manager = conn.bind_singleton(3..=3).ok();
        self.device = self
            .manager
            .map(|m| m.get_data_device_with_cb(conn, seat, on_device));
    }

    /// Tells other apps when their files were taken over.
    pub fn finish(&mut self, conn: &mut Connection<Window>) {
        self.reading.retain(|(offer, is_read)| {
            let is_read = is_read.load(Ordering::Acquire);
            if is_read {
                offer.finish(conn);
                offer.destroy(conn);
            }
            !is_read
        });
    }

    fn take_new(&mut self, id: ObjectId) -> Option<Offer> {
        let at = self.new.iter().position(|o| o.offer.id() == id)?;
        Some(self.new.swap_remove(at))
    }
}

impl Window {
    pub fn copy(&mut self, conn: &mut Connection<Self>, clip: Clip) {
        let (Some(manager), Some(device)) = (self.data.manager, self.data.device) else {
            return;
        };
        let source = manager.create_data_source_with_cb(conn, on_source);
        for kind in types(&clip) {
            source.offer(conn, kind.to_owned());
        }
        device.set_selection(conn, Some(source), self.serial);
        if let Some(old) = self.data.copied.replace(Copied { source, clip }) {
            old.source.destroy(conn);
        }
    }

    pub fn paste(&mut self, conn: &mut Connection<Self>, into: Into) {
        let out = self.app.outbox.clone();
        if let Some(copied) = &self.data.copied {
            let clip = copied.clip.clone();
            let is_cut = matches!(clip, Clip::Files { cut: true, .. });
            if is_cut && matches!(into, Into::Folder(_)) {
                copied.source.destroy(conn);
                self.data.copied = None;
                if let Some(device) = self.data.device {
                    device.set_selection(conn, None, self.serial);
                }
            }
            return out.pasted(into, clip);
        }
        let Some(offer) = &self.data.clipboard else {
            return out.pasted(into, Clip::Nothing);
        };
        let kinds: &[&CStr] = match into {
            Into::Folder(_) => &[GNOME_FILES, FILES],
            Into::Field => &TEXT,
        };
        let Some(kind) = kinds.iter().copied().find(|kind| offer.has(kind)) else {
            return out.pasted(into, Clip::Nothing);
        };
        let data = offer.read(conn, kind);
        let cut = (kind == FILES && offer.has(KDE_CUT))
            .then(|| offer.read(conn, KDE_CUT))
            .flatten();
        thread::spawn(move || {
            let data = data.map(read_all).unwrap_or_default();
            let clip = if matches!(into, Into::Field) {
                Clip::Text(String::from_utf8_lossy(&data).into_owned())
            } else {
                let is_cut = data.starts_with(b"cut") || cut.is_some_and(|c| read_all(c) == b"1");
                files(paths(&data), is_cut)
            };
            out.pasted(into, clip);
        });
    }

    pub fn drag(&mut self, conn: &mut Connection<Self>, paths: Vec<PathBuf>) {
        let (Some(manager), Some(device)) = (self.data.manager, self.data.device) else {
            return;
        };
        let source = manager.create_data_source_with_cb(conn, on_source);
        source.offer(conn, FILES.to_owned());
        source.set_actions(conn, DndAction::Copy | DndAction::Move);
        device.start_drag(conn, Some(source), self.surface, None, self.press_serial);
        if let Some((old, _)) = self.data.dragged.replace((source, paths)) {
            old.destroy(conn);
        }
    }

    fn dragged_over(&mut self, conn: &mut Connection<Self>, x: f32, y: f32) {
        let Some(incoming) = &mut self.data.incoming else {
            return;
        };
        if !incoming.offer.has(FILES) {
            return;
        }
        let own = self
            .data
            .dragged
            .as_ref()
            .map(|(_, paths)| paths.as_slice());
        let can = self.app.ui.drag_over(own.unwrap_or_default(), x, y);
        let wanted = if own.is_some() && !self.modifiers.control {
            DndAction::Move
        } else {
            DndAction::Copy
        };
        let wanted = can.then_some(wanted);
        if incoming.accepted != wanted {
            let offer = incoming.offer.offer;
            let kind = wanted.map(|_| FILES.to_owned());
            offer.accept(conn, incoming.serial, kind);
            match wanted {
                Some(wanted) => {
                    offer.set_actions(conn, DndAction::Copy | DndAction::Move, wanted);
                }
                None => offer.set_actions(conn, DndAction::None, DndAction::None),
            }
            incoming.accepted = wanted;
        }
        self.is_dirty = true;
    }

    fn dropped(&mut self, conn: &mut Connection<Self>) {
        let Some(incoming) = self.data.incoming.take() else {
            return;
        };
        self.is_dirty = true;
        let offer = incoming.offer;
        let over = self.app.ui.drag.as_ref().and_then(|d| d.over.clone());
        let is_taken = incoming.accepted.is_some() && offer.action != DndAction::None;
        let Some((_, folder)) = over.filter(|_| is_taken) else {
            self.app.ui.drag_leave();
            offer.offer.destroy(conn);
            return;
        };
        if let Some((_, paths)) = &self.data.dragged {
            let how = if self.modifiers.control || offer.action == DndAction::Copy {
                How::Copy
            } else if self.modifiers.shift {
                How::Move
            } else {
                How::Auto
            };
            self.app.ui.drop(paths.clone(), how);
            offer.offer.finish(conn);
            offer.offer.destroy(conn);
            return;
        }
        self.app.ui.drag_leave();
        let is_move = offer.action == DndAction::Move;
        let Some(data) = offer.read(conn, FILES) else {
            offer.offer.destroy(conn);
            return;
        };
        let is_read = Arc::new(AtomicBool::new(false));
        self.data.reading.push((offer.offer, is_read.clone()));
        let out = self.app.outbox.clone();
        thread::spawn(move || {
            let paths = paths(&read_all(data));
            is_read.store(true, Ordering::Release);
            out.pasted(Into::Folder(folder), files(paths, is_move));
        });
    }
}

fn on_device(ctx: EventCtx<Window, WlDataDevice>) {
    let window = ctx.state;
    match ctx.event {
        wl_data_device::Event::DataOffer(offer) => {
            ctx.conn.set_callback_for(offer, on_offer);
            window.data.new.push(Offer {
                offer,
                types: Vec::new(),
                action: DndAction::None,
            });
        }
        wl_data_device::Event::Selection(id) => {
            let new = id.and_then(|id| window.data.take_new(id));
            if let Some(old) = std::mem::replace(&mut window.data.clipboard, new) {
                old.offer.destroy(ctx.conn);
            }
        }
        wl_data_device::Event::Enter(enter) => {
            let offer = enter.id.and_then(|id| window.data.take_new(id));
            window.data.incoming = offer.map(|offer| Incoming {
                offer,
                serial: enter.serial,
                accepted: None,
            });
            window.dragged_over(ctx.conn, enter.x.as_f32(), enter.y.as_f32());
        }
        wl_data_device::Event::Motion(motion) => {
            window.dragged_over(ctx.conn, motion.x.as_f32(), motion.y.as_f32());
        }
        wl_data_device::Event::Leave => {
            window.app.ui.drag_leave();
            window.is_dirty = true;
            if let Some(old) = window.data.incoming.take() {
                old.offer.offer.destroy(ctx.conn);
            }
        }
        wl_data_device::Event::Drop => window.dropped(ctx.conn),
        _ => {}
    }
}

fn on_offer(ctx: EventCtx<Window, WlDataOffer>) {
    let data = &mut ctx.state.data;
    let incoming = data.incoming.as_mut().map(|i| &mut i.offer);
    let all = data
        .new
        .iter_mut()
        .chain(incoming)
        .chain(&mut data.clipboard);
    let Some(offer) = all.into_iter().find(|o| o.offer == ctx.proxy) else {
        return;
    };
    match ctx.event {
        wl_data_offer::Event::Offer(kind) => offer.types.push(kind),
        wl_data_offer::Event::Action(action) => offer.action = action,
        _ => {}
    }
}

fn on_source(ctx: EventCtx<Window, WlDataSource>) {
    let data = &mut ctx.state.data;
    let is_copied = data.copied.as_ref().is_some_and(|c| c.source == ctx.proxy);
    let is_dragged = data.dragged.as_ref().is_some_and(|d| d.0 == ctx.proxy);
    match ctx.event {
        wl_data_source::Event::Send(send) => {
            let content = match (&data.copied, &data.dragged) {
                (Some(copied), _) if is_copied => written(&copied.clip, &send.mime_type),
                (_, Some((_, paths))) if is_dragged => uris(paths),
                _ => return,
            };
            thread::spawn(move || File::from(send.fd).write_all(&content));
        }
        wl_data_source::Event::Cancelled | wl_data_source::Event::DndFinished => {
            if is_copied {
                data.copied = None;
            }
            if is_dragged {
                data.dragged = None;
            }
            if is_copied || is_dragged {
                ctx.proxy.destroy(ctx.conn);
            }
        }
        _ => {}
    }
}

fn files(paths: Vec<PathBuf>, cut: bool) -> Clip {
    if paths.is_empty() {
        Clip::Nothing
    } else {
        Clip::Files { paths, cut }
    }
}

fn types(clip: &Clip) -> Vec<&'static CStr> {
    match clip {
        Clip::Files { .. } => vec![FILES, GNOME_FILES, KDE_CUT, TEXT[0], TEXT[1], TEXT[2]],
        _ => TEXT.to_vec(),
    }
}

fn written(clip: &Clip, kind: &CStr) -> Vec<u8> {
    match clip {
        Clip::Text(text) => text.clone().into_bytes(),
        Clip::Nothing => Vec::new(),
        Clip::Files { paths, .. } if kind == FILES => uris(paths),
        Clip::Files { cut, .. } if kind == KDE_CUT => vec![if *cut { b'1' } else { b'0' }],
        Clip::Files { paths, cut } if kind == GNOME_FILES => {
            let lines = String::from_utf8(uris(paths)).unwrap_or_default();
            let first = if *cut { "cut\n" } else { "copy\n" };
            (first.to_string() + lines.replace('\r', "").trim_end()).into_bytes()
        }
        Clip::Files { paths, .. } => {
            let paths: Vec<&[u8]> = paths.iter().map(|p| p.as_os_str().as_bytes()).collect();
            paths.join(&b'\n')
        }
    }
}

fn read_all(from: OwnedFd) -> Vec<u8> {
    let mut data = Vec::new();
    let _ = File::from(from).take(MOST_BYTES).read_to_end(&mut data);
    data
}

fn uris(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = Vec::new();
    for path in paths {
        out.extend(b"file://");
        for byte in path.as_os_str().as_bytes() {
            match byte {
                b'/' | b'-' | b'_' | b'.' | b'~' => out.push(*byte),
                b if b.is_ascii_alphanumeric() => out.push(*b),
                b => out.extend(format!("%{b:02X}").bytes()),
            }
        }
        out.extend(b"\r\n");
    }
    out
}

/// The files on this computer in a list of addresses.
fn paths(list: &[u8]) -> Vec<PathBuf> {
    let path = |line: &[u8]| {
        let rest = line.trim_ascii().strip_prefix(b"file://")?;
        let text = &rest[rest.iter().position(|b| *b == b'/')?..];
        let mut out = Vec::with_capacity(text.len());
        let mut i = 0;
        while i < text.len() {
            let hex = text.get(i + 1..i + 3).filter(|_| text[i] == b'%');
            let byte = hex
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok());
            out.push(byte.unwrap_or(text[i]));
            i += if byte.is_some() { 3 } else { 1 };
        }
        Some(PathBuf::from(OsString::from_vec(out)))
    };
    list.split(|b| *b == b'\n').filter_map(path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_become_paths() {
        let list =
            b"# comment\r\nfile:///a%20b/%E5%A4%8F.jpg\r\nfile://host/c%zz.png\r\nhttps://x/y\r\n";
        let expected = ["/a b/夏.jpg", "/c%zz.png"].map(PathBuf::from);
        assert_eq!(paths(list), expected);
    }

    #[test]
    fn files_survive_the_clipboard() {
        let all = ["/a b/50%.txt", "/夏/#1?.md"].map(PathBuf::from).to_vec();
        let clip = files(all.clone(), true);
        assert_eq!(paths(&written(&clip, FILES)), all);
        let gnome = written(&clip, GNOME_FILES);
        assert!(gnome.starts_with(b"cut\nfile:///a%20b/"));
        assert_eq!(paths(&gnome), all);
        assert_eq!(written(&clip, KDE_CUT), b"1");
        assert_eq!(
            written(&clip, TEXT[0]),
            "/a b/50%.txt\n/夏/#1?.md".as_bytes()
        );
    }
}
