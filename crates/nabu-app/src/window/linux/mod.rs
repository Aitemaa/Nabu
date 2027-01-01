//! The window on Linux, over Wayland.

mod data;
mod input;
mod keymap;
mod shm;

use std::ffi::CString;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use nabu_engine::Folders;
use nabu_ui::{Frame, MIN_HEIGHT, MIN_WIDTH};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::{Errno, read, write};
use rustix::pipe::{PipeFlags, pipe_with};
use wayrs_client::protocol::{WlCompositor, WlSeat, WlShm, WlSurface};
use wayrs_client::{Connection, EventCtx, IoMode};
use wayrs_protocols::fractional_scale_v1::{WpFractionalScaleManagerV1, wp_fractional_scale_v1};
use wayrs_protocols::viewporter::{WpViewport, WpViewporter};
use wayrs_protocols::xdg_decoration_unstable_v1::{
    ZxdgDecorationManagerV1, ZxdgToplevelDecorationV1, zxdg_toplevel_decoration_v1,
};
use wayrs_protocols::xdg_shell::{
    XdgSurface, XdgToplevel, XdgWmBase, xdg_surface, xdg_toplevel, xdg_wm_base,
};

use super::{App, Clip, Request};
use data::Data;
use input::{Keys, Modifiers, Mouse};
use shm::Buffers;

struct Window {
    app: App,
    shm: WlShm,
    surface: WlSurface,
    toplevel: XdgToplevel,
    viewport: Option<WpViewport>,
    seat: Option<WlSeat>,
    mouse: Mouse,
    keys: Keys,
    modifiers: Modifiers,
    data: Data,
    /// The last thing the user did, which the desktop wants to know for some requests.
    serial: u32,
    press_serial: u32,
    buffers: Buffers,
    size: (u32, u32),
    scale_120: u32,
    title: String,
    is_maximized: bool,
    is_configured: bool,
    /// The desktop has not shown the last picture yet.
    is_shown: bool,
    is_dirty: bool,
}

pub fn run(folders: Folders, folder: PathBuf, selected: Option<PathBuf>) -> Result<(), String> {
    let (woken, waker) =
        pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).map_err(|e| format!("pipe: {e}"))?;
    let wake = Arc::new(move || {
        let _ = write(&waker, &[1]);
    });
    let mut conn = Connection::<Window>::connect()
        .map_err(|e| format!("cannot open a window, because there is no Wayland desktop: {e}"))?;
    let app = App::start(folders, folder, selected, wake);
    let mut window = open(&mut conn, app)?;
    window.app.wait_for_files();

    while !window.app.is_closing() {
        window.repeat_key();
        if window.is_dirty {
            window.update(&mut conn);
        }
        if window.is_dirty && window.is_configured && window.is_shown && window.buffers.is_ready() {
            window.draw(&mut conn)?;
        }
        conn.flush(IoMode::Blocking)
            .map_err(|e| format!("lost the desktop: {e}"))?;

        // SAFETY: `conn` stays open for the whole loop.
        let wayland = unsafe { BorrowedFd::borrow_raw(conn.as_raw_fd()) };
        let mut sources = [
            PollFd::new(&wayland, PollFlags::IN),
            PollFd::new(&woken, PollFlags::IN),
        ];
        let wait = window.keys.next_repeat();
        let wait = wait.map(|at| at.saturating_duration_since(Instant::now()));
        let wait = wait.and_then(|wait| Timespec::try_from(wait).ok());
        match poll(&mut sources, wait.as_ref()) {
            Ok(_) | Err(Errno::INTR) => {}
            Err(e) => return Err(format!("poll: {e}")),
        }
        let [has_events, was_woken] = sources.map(|s| !s.revents().is_empty());
        if was_woken {
            let _ = read(&woken, &mut [0; 64]);
            window.is_dirty |= window.app.deliver();
            window.data.finish(&mut conn);
        }
        if has_events {
            match conn.recv_events(IoMode::NonBlocking) {
                Ok(()) => conn.dispatch_events(&mut window),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(format!("lost the desktop: {e}")),
            }
        }
    }
    let Window { app, size, .. } = window;
    drop(conn);
    app.finish(size);
    Ok(())
}

fn open(conn: &mut Connection<Window>, app: App) -> Result<Window, String> {
    conn.blocking_roundtrip()
        .map_err(|e| format!("cannot talk to the desktop: {e}"))?;
    let missing = |what: &str| format!("this desktop has no {what}");
    let compositor: WlCompositor = conn
        .bind_singleton(4..=6)
        .map_err(|_| missing("wl_compositor"))?;
    let shm: WlShm = conn.bind_singleton(1..=1).map_err(|_| missing("wl_shm"))?;
    let shell: XdgWmBase = conn
        .bind_singleton_with_cb(1..=6, |ctx: EventCtx<Window, XdgWmBase>| {
            if let xdg_wm_base::Event::Ping(serial) = ctx.event {
                ctx.proxy.pong(ctx.conn, serial);
            }
        })
        .map_err(|_| missing("xdg_wm_base"))?;
    let seat: Option<WlSeat> = conn.bind_singleton_with_cb(5..=8, input::on_seat).ok();
    let viewporter: Option<WpViewporter> = conn.bind_singleton(1..=1).ok();
    let scales: Option<WpFractionalScaleManagerV1> = conn.bind_singleton(1..=1).ok();
    let decorations: Option<ZxdgDecorationManagerV1> = conn.bind_singleton(1..=1).ok();
    let mut data = Data::default();
    if let Some(seat) = seat {
        data.open(conn, seat);
    }

    let surface = compositor.create_surface(conn);
    let viewport = viewporter.map(|v| v.get_viewport(conn, surface));
    if let Some(scales) = scales.filter(|_| viewport.is_some()) {
        scales.get_fractional_scale_with_cb(conn, surface, |ctx| {
            let wp_fractional_scale_v1::Event::PreferredScale(scale) = ctx.event else {
                return;
            };
            let window: &mut Window = ctx.state;
            window.is_dirty |= window.scale_120 != scale;
            window.scale_120 = scale.max(60);
        });
    }
    let toplevel = shell
        .get_xdg_surface_with_cb(conn, surface, |ctx: EventCtx<Window, XdgSurface>| {
            if let xdg_surface::Event::Configure(serial) = ctx.event {
                ctx.proxy.ack_configure(ctx.conn, serial);
                ctx.state.is_configured = true;
                ctx.state.is_dirty = true;
            }
        })
        .get_toplevel_with_cb(conn, on_toplevel);
    toplevel.set_app_id(conn, c"nabu".into());
    toplevel.set_min_size(conn, MIN_WIDTH as i32, MIN_HEIGHT as i32);

    let size = app.size();
    let mut window = Window {
        app,
        shm,
        surface,
        toplevel,
        viewport,
        seat,
        mouse: Mouse::new(conn.bind_singleton(1..=1).ok()),
        keys: Keys::default(),
        modifiers: Modifiers::default(),
        data,
        serial: 0,
        press_serial: 0,
        buffers: Buffers::default(),
        size,
        scale_120: 120,
        title: String::new(),
        is_maximized: false,
        is_configured: false,
        is_shown: true,
        is_dirty: true,
    };
    window.app.ui.has_close_button = decorations.is_none();
    if let Some(decorations) = decorations {
        decorations
            .get_toplevel_decoration_with_cb(conn, toplevel, on_decoration)
            .set_mode(conn, zxdg_toplevel_decoration_v1::Mode::ServerSide);
    }
    window.set_title(conn);
    surface.commit(conn);
    conn.flush(IoMode::Blocking)
        .map_err(|e| format!("lost the desktop: {e}"))?;
    Ok(window)
}

impl Window {
    /// Does what the last input or answer asked for.
    fn update(&mut self, conn: &mut Connection<Self>) {
        for request in self.app.update() {
            self.is_dirty = true;
            match request {
                Request::CopyFiles { paths, cut } => self.copy(conn, Clip::Files { paths, cut }),
                Request::CopyText(text) => self.copy(conn, Clip::Text(text)),
                Request::Paste(into) => self.paste(conn, into),
                Request::Drag(paths) => self.drag(conn, paths),
            }
        }
    }

    fn set_title(&mut self, conn: &mut Connection<Self>) {
        let title = self.app.ui.title();
        if title != self.title {
            let text = CString::new(title.replace('\0', "")).unwrap_or_default();
            self.toplevel.set_title(conn, text);
            self.title = title;
        }
    }

    fn draw(&mut self, conn: &mut Connection<Self>) -> Result<(), String> {
        let scale = self.scale_120 as f32 / 120.0;
        let side = |length: u32| (length as f32 * scale).round().max(1.0) as u32;
        let (width, height) = (side(self.size.0), side(self.size.1));
        let next = self
            .buffers
            .next(conn, self.shm, (width, height), |window, index| {
                window.buffers.release(index);
            });
        let (buffer, pixels) = next?;
        self.app.paint(Frame {
            pixels,
            width,
            height,
            scale,
        });
        if let Some(viewport) = self.viewport {
            viewport.set_destination(conn, self.size.0 as i32, self.size.1 as i32);
        }
        self.surface
            .frame_with_cb(conn, |ctx| ctx.state.is_shown = true);
        self.surface.attach(conn, Some(buffer), 0, 0);
        self.surface
            .damage_buffer(conn, 0, 0, width as i32, height as i32);
        self.surface.commit(conn);
        self.set_title(conn);
        self.is_shown = false;
        self.is_dirty = false;
        Ok(())
    }
}

fn on_toplevel(ctx: EventCtx<Window, XdgToplevel>) {
    match ctx.event {
        xdg_toplevel::Event::Configure(wanted) => {
            let (w, h) = (wanted.width.max(0) as u32, wanted.height.max(0) as u32);
            let size = &mut ctx.state.size;
            size.0 = if w > 0 { w } else { size.0 };
            size.1 = if h > 0 { h } else { size.1 };
            let maximized = (xdg_toplevel::State::Maximized as u32).to_ne_bytes();
            ctx.state.is_maximized = wanted.states.as_chunks::<4>().0.contains(&maximized);
        }
        xdg_toplevel::Event::Close => ctx.state.app.close(),
        _ => {}
    }
    ctx.state.is_dirty = true;
}

fn on_decoration(ctx: EventCtx<Window, ZxdgToplevelDecorationV1>) {
    if let zxdg_toplevel_decoration_v1::Event::Configure(mode) = ctx.event {
        ctx.state.app.ui.has_close_button = mode == zxdg_toplevel_decoration_v1::Mode::ClientSide;
    }
}
