//! Mouse buttons and keys.

use std::time::Instant;

use nabu_ui::{How, Key, MouseButton, Press};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_APPS, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1,
    VK_F12, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_CHAR};

use super::Window;

fn is_down(key: u16) -> bool {
    // SAFETY: a plain call.
    unsafe { GetKeyState(i32::from(key)) < 0 }
}

fn held() -> Press {
    Press {
        shift: is_down(VK_SHIFT),
        control: is_down(VK_CONTROL),
        alt: is_down(VK_MENU),
        ..Press::default()
    }
}

/// What happens to dropped files, which the held keys decide.
pub fn how(otherwise: How) -> How {
    if is_down(VK_CONTROL) {
        How::Copy
    } else if is_down(VK_SHIFT) {
        How::Move
    } else {
        otherwise
    }
}

impl Window {
    pub fn mouse_down(&mut self, button: MouseButton) {
        self.app.ui.pointer_down(button, &held(), Instant::now());
        self.is_dirty = true;
    }

    /// Returns whether the key was for this window, and not for Windows itself.
    pub fn key_down(&mut self, code: u16, with_alt: bool) -> bool {
        let named = named(code);
        let ours = matches!(named, Some(Key::Left | Key::Right | Key::Up | Key::F(10)));
        if with_alt && !ours {
            return false;
        }
        if named == Some(Key::Escape) && self.dragged.take().is_some() {
            self.app.ui.drag_leave();
            self.is_dirty = true;
            return true;
        }
        let mut press = held();
        let mut rest = Vec::new();
        for unit in self.waiting_text() {
            if let Some(c) = self.complete(unit) {
                match press.text {
                    None => press.text = Some(c),
                    Some(_) => rest.push(c),
                }
            }
        }
        // The right Alt key of many layouts types characters, and comes with Ctrl.
        if press.text.is_some() && press.control && press.alt {
            (press.control, press.alt) = (false, false);
        }
        let typed = press.text.filter(char::is_ascii);
        press.key = named.or(typed.map(|c| Key::Char(c.to_ascii_lowercase())));
        if press.key.is_none() && press.text.is_none() {
            return false;
        }
        self.app.ui.press(press);
        for c in rest {
            self.type_char(c);
        }
        self.is_dirty = true;
        true
    }

    /// The text that Windows made of the key that was just pressed.
    fn waiting_text(&self) -> Vec<u16> {
        let mut out = Vec::new();
        let mut message = MSG::default();
        // SAFETY: `message` is valid for the call.
        while unsafe { PeekMessageW(&raw mut message, self.handle, WM_CHAR, WM_CHAR, PM_REMOVE) }
            != 0
        {
            out.push(message.wParam as u16);
        }
        out
    }

    /// Text that did not come from a key, such as from an input method.
    pub fn typed(&mut self, unit: u16) {
        if let Some(c) = self.complete(unit) {
            self.type_char(c);
            self.is_dirty = true;
        }
    }

    fn type_char(&mut self, c: char) {
        self.app.ui.press(Press {
            text: Some(c),
            ..Press::default()
        });
    }

    fn complete(&mut self, unit: u16) -> Option<char> {
        if (0xD800..0xDC00).contains(&unit) {
            self.half = unit;
            return None;
        }
        let units = [std::mem::take(&mut self.half), unit];
        let units = if units[0] == 0 {
            &units[1..]
        } else {
            &units[..]
        };
        let c = char::decode_utf16(units.iter().copied()).next()?.ok()?;
        (!c.is_control()).then_some(c)
    }
}

fn named(code: u16) -> Option<Key> {
    Some(match code {
        VK_ESCAPE => Key::Escape,
        VK_RETURN => Key::Enter,
        VK_TAB => Key::Tab,
        VK_SPACE => Key::Space,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_APPS => Key::Menu,
        VK_F1..=VK_F12 => Key::F((code - VK_F1 + 1) as u8),
        0x30..=0x39 | 0x41..=0x5A => Key::Char((code as u8).to_ascii_lowercase().into()),
        _ => return None,
    })
}
