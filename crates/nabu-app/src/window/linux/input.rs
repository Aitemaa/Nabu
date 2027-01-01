//! The mouse and the keyboard.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

use nabu_ui::{HEADER, Key, MouseButton, Press};
use wayrs_client::protocol::{WlKeyboard, WlPointer, WlSeat, wl_keyboard, wl_pointer, wl_seat};
use wayrs_client::{Connection, EventCtx};
use wayrs_protocols::cursor_shape_v1::wp_cursor_shape_device_v1::Shape;
use wayrs_protocols::cursor_shape_v1::{WpCursorShapeDeviceV1, WpCursorShapeManagerV1};
use wayrs_protocols::xdg_shell::xdg_toplevel::ResizeEdge;

use super::Window;
use super::keymap::{Keymap, Typed};

const SHIFT: u32 = 1;
const CONTROL: u32 = 4;
const ALT: u32 = 8;
const SUPER: u32 = 64;
/// How far one step of the wheel goes.
const NOTCH: f32 = 84.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// How close to the edge the window can be made larger, if the desktop has no frame for it.
const EDGE: f32 = 6.0;
const MOST_KEYMAP: u32 = 16 << 20;

#[derive(Clone, Copy, Default)]
pub struct Modifiers {
    all: u32,
    pub shift: bool,
    pub control: bool,
    alt: bool,
    has_super: bool,
}

impl Modifiers {
    fn new(all: u32) -> Self {
        Self {
            all,
            shift: all & SHIFT != 0,
            control: all & CONTROL != 0,
            alt: all & ALT != 0,
            has_super: all & SUPER != 0,
        }
    }

    fn press(self, typed: Typed) -> Press {
        Press {
            key: typed.key,
            text: typed.text.filter(|_| !self.control && !self.alt),
            shift: self.shift,
            control: self.control,
            alt: self.alt,
        }
    }
}

pub struct Mouse {
    shapes: Option<WpCursorShapeManagerV1>,
    cursor: Option<WpCursorShapeDeviceV1>,
    pointer: Option<WlPointer>,
    shape: Option<Shape>,
    entered: u32,
    at: (f32, f32),
    scrolled: f32,
    notches: f32,
    header_click: Option<Instant>,
}

impl Mouse {
    pub fn new(shapes: Option<WpCursorShapeManagerV1>) -> Self {
        Self {
            shapes,
            cursor: None,
            pointer: None,
            shape: None,
            entered: 0,
            at: (0.0, 0.0),
            scrolled: 0.0,
            notches: 0.0,
            header_click: None,
        }
    }
}

struct Repeat {
    code: u32,
    press: Press,
    next: Instant,
}

pub struct Keys {
    keyboard: Option<WlKeyboard>,
    keymap: Keymap,
    layout: u32,
    repeat: Option<Repeat>,
    delay: Duration,
    every: Option<Duration>,
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            keyboard: None,
            keymap: Keymap::default(),
            layout: 0,
            repeat: None,
            delay: Duration::from_millis(400),
            every: Some(Duration::from_millis(33)),
        }
    }
}

impl Keys {
    pub fn next_repeat(&self) -> Option<Instant> {
        self.repeat.as_ref().map(|r| r.next)
    }
}

impl Window {
    /// Presses the held key again when it is time.
    pub fn repeat_key(&mut self) {
        let now = Instant::now();
        if let (Some(repeat), Some(every)) = (&mut self.keys.repeat, self.keys.every)
            && repeat.next <= now
        {
            repeat.next = now + every;
            let press = repeat.press;
            self.app.ui.press(press);
            self.is_dirty = true;
        }
    }

    fn release_keys(&mut self) {
        self.keys.repeat = None;
        self.keys.keymap.forget();
        self.modifiers = Modifiers::default();
    }

    fn move_to(&mut self, conn: &mut Connection<Self>, x: f32, y: f32) {
        self.mouse.at = (x, y);
        self.is_dirty |= self.app.ui.pointer_move(x, y);
        let shape = match self.edge() {
            Some(ResizeEdge::Left | ResizeEdge::Right) => Shape::EwResize,
            Some(ResizeEdge::Top | ResizeEdge::Bottom) => Shape::NsResize,
            Some(ResizeEdge::TopLeft | ResizeEdge::BottomRight) => Shape::NwseResize,
            Some(ResizeEdge::TopRight | ResizeEdge::BottomLeft) => Shape::NeswResize,
            _ if self.app.ui.is_over_text() => Shape::Text,
            _ => Shape::Default,
        };
        if self.mouse.shape != Some(shape)
            && let Some(cursor) = self.mouse.cursor
        {
            cursor.set_shape(conn, self.mouse.entered, shape);
            self.mouse.shape = Some(shape);
        }
    }

    fn edge(&self) -> Option<ResizeEdge> {
        if !self.app.ui.has_close_button || self.is_maximized {
            return None;
        }
        let ((x, y), (w, h)) = (self.mouse.at, self.size);
        let (left, right) = (x < EDGE, x > w as f32 - EDGE);
        let (top, bottom) = (y < EDGE, y > h as f32 - EDGE);
        Some(match (left, right, top, bottom) {
            (true, _, true, _) => ResizeEdge::TopLeft,
            (true, _, _, true) => ResizeEdge::BottomLeft,
            (_, true, true, _) => ResizeEdge::TopRight,
            (_, true, _, true) => ResizeEdge::BottomRight,
            (true, ..) => ResizeEdge::Left,
            (_, true, ..) => ResizeEdge::Right,
            (_, _, true, _) => ResizeEdge::Top,
            (.., true) => ResizeEdge::Bottom,
            _ => return None,
        })
    }

    fn mouse_down(&mut self, conn: &mut Connection<Self>, button: MouseButton, serial: u32) {
        let is_left = button == MouseButton::Left;
        if let (Some(edge), Some(seat), true) = (self.edge(), self.seat, is_left) {
            self.toplevel.resize(conn, seat, serial, edge);
            return;
        }
        let now = Instant::now();
        let press = self.modifiers.press(Typed {
            key: None,
            text: None,
        });
        self.app.ui.pointer_down(button, &press, now);
        let on_header = self.mouse.at.1 < HEADER && self.app.ui.pressed.is_none();
        let Some(seat) = self.seat.filter(|_| is_left && on_header) else {
            return;
        };
        let before = self.mouse.header_click.replace(now);
        if before.is_none_or(|before| now - before > DOUBLE_CLICK) {
            self.toplevel.r#move(conn, seat, serial);
        } else if self.is_maximized {
            self.toplevel.unset_maximized(conn);
        } else {
            self.toplevel.set_maximized(conn);
        }
    }
}

pub fn on_seat(ctx: EventCtx<Window, WlSeat>) {
    let wl_seat::Event::Capabilities(has) = ctx.event else {
        return;
    };
    let window = ctx.state;
    if !has.contains(wl_seat::Capability::Pointer) {
        if let Some(cursor) = window.mouse.cursor.take() {
            cursor.destroy(ctx.conn);
        }
        if let Some(pointer) = window.mouse.pointer.take() {
            pointer.release(ctx.conn);
            window.is_dirty |= window.app.ui.pointer_leave();
        }
    } else if window.mouse.pointer.is_none() {
        let pointer = ctx.proxy.get_pointer_with_cb(ctx.conn, on_pointer);
        let shapes = window.mouse.shapes;
        window.mouse.cursor = shapes.map(|s| s.get_pointer(ctx.conn, pointer));
        window.mouse.pointer = Some(pointer);
    }
    if !has.contains(wl_seat::Capability::Keyboard) {
        if let Some(keyboard) = window.keys.keyboard.take() {
            keyboard.release(ctx.conn);
            window.release_keys();
        }
    } else if window.keys.keyboard.is_none() {
        window.keys.keyboard = Some(ctx.proxy.get_keyboard_with_cb(ctx.conn, on_key));
    }
}

fn on_pointer(ctx: EventCtx<Window, WlPointer>) {
    let window = ctx.state;
    match ctx.event {
        wl_pointer::Event::Enter(enter) => {
            window.mouse.entered = enter.serial;
            window.mouse.shape = None;
            window.move_to(ctx.conn, enter.surface_x.as_f32(), enter.surface_y.as_f32());
        }
        wl_pointer::Event::Motion(motion) => {
            let (x, y) = (motion.surface_x.as_f32(), motion.surface_y.as_f32());
            window.move_to(ctx.conn, x, y);
        }
        wl_pointer::Event::Leave(_) => window.is_dirty |= window.app.ui.pointer_leave(),
        wl_pointer::Event::Button(event) => {
            let button = match event.button {
                0x110 => MouseButton::Left,
                0x111 => MouseButton::Right,
                0x112 => MouseButton::Middle,
                0x113 | 0x116 => MouseButton::Back,
                0x114 | 0x115 => MouseButton::Forward,
                _ => return,
            };
            if event.state == wl_pointer::ButtonState::Pressed {
                window.serial = event.serial;
                window.press_serial = event.serial;
                window.mouse_down(ctx.conn, button, event.serial);
            } else if button == MouseButton::Left {
                window.app.ui.pointer_up();
            }
            window.is_dirty = true;
        }
        wl_pointer::Event::Axis(axis) if axis.axis == wl_pointer::Axis::VerticalScroll => {
            window.mouse.scrolled += axis.value.as_f32();
        }
        wl_pointer::Event::AxisDiscrete(axis) if axis.axis == wl_pointer::Axis::VerticalScroll => {
            window.mouse.notches += axis.discrete as f32;
        }
        wl_pointer::Event::AxisValue120(axis) if axis.axis == wl_pointer::Axis::VerticalScroll => {
            window.mouse.notches += axis.value120 as f32 / 120.0;
        }
        wl_pointer::Event::Frame => {
            let scrolled = std::mem::take(&mut window.mouse.scrolled);
            let notches = std::mem::take(&mut window.mouse.notches);
            let by = if notches == 0.0 {
                scrolled
            } else {
                notches * NOTCH
            };
            if by != 0.0 && window.app.ui.wheel(by) {
                let (x, y) = window.mouse.at;
                window.app.ui.pointer_move(x, y);
                window.is_dirty = true;
            }
        }
        _ => {}
    }
}

fn on_key(ctx: EventCtx<Window, WlKeyboard>) {
    let window = ctx.state;
    match ctx.event {
        wl_keyboard::Event::Keymap(keymap) => {
            window.keys.keymap = read_keymap(keymap).unwrap_or_default();
        }
        wl_keyboard::Event::RepeatInfo(info) => {
            let rate = info.rate.max(0) as u32;
            window.keys.every = (rate > 0).then(|| Duration::from_secs(1) / rate);
            window.keys.delay = Duration::from_millis(info.delay.max(0) as u64);
        }
        wl_keyboard::Event::Enter(_) => {
            window.app.focused();
            window.is_dirty = true;
        }
        wl_keyboard::Event::Leave(_) => window.release_keys(),
        wl_keyboard::Event::Modifiers(event) => {
            let all = event.mods_depressed | event.mods_latched | event.mods_locked;
            window.modifiers = Modifiers::new(all);
            window.keys.layout = event.group;
            window.keys.repeat = None;
        }
        wl_keyboard::Event::Key(event) if event.state == wl_keyboard::KeyState::Pressed => {
            window.serial = event.serial;
            let keys = &mut window.keys;
            let modifiers = window.modifiers;
            let typed = keys.keymap.press(event.key, modifiers.all, keys.layout);
            if modifiers.has_super || (typed.key.is_none() && typed.text.is_none()) {
                return;
            }
            let press = modifiers.press(typed);
            let once = matches!(typed.key, Some(Key::Enter | Key::Escape | Key::F(_)));
            keys.repeat = (keys.every.is_some() && !once).then(|| Repeat {
                code: event.key,
                press,
                next: Instant::now() + keys.delay,
            });
            window.app.ui.press(press);
            window.is_dirty = true;
        }
        wl_keyboard::Event::Key(event) => {
            let repeat = &mut window.keys.repeat;
            repeat.take_if(|r| r.code == event.key);
        }
        _ => {}
    }
}

fn read_keymap(keymap: wl_keyboard::KeymapArgs) -> Option<Keymap> {
    if keymap.size > MOST_KEYMAP {
        return None;
    }
    let mut text = vec![0; keymap.size as usize];
    File::from(keymap.fd).read_exact_at(&mut text, 0).ok()?;
    Some(Keymap::parse(&String::from_utf8_lossy(&text)))
}
