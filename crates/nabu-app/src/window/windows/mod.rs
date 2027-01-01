//! The window on Windows.

mod console;
mod data;
mod input;

use std::mem;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};

use nabu_engine::Folders;
use nabu_ui::{Frame, How, MIN_HEIGHT, MIN_WIDTH, MouseButton, Palette, ThemeMode};
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, DIB_RGB_COLORS, EndPaint, InvalidateRect,
    PAINTSTRUCT, SetDIBitsToDevice,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW, HTCLIENT, IDC_ARROW, IDC_IBEAM,
    IsIconic, IsZoomed, LoadCursorW, LoadIconW, MINMAXINFO, MSG, PostMessageW, PostQuitMessage,
    RegisterClassW, SC_KEYMENU, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage, WM_APP, WM_CHAR,
    WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE,
    WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SETFOCUS, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND,
    WM_SYSKEYDOWN, WM_XBUTTONDOWN, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use windows_sys::core::{PCWSTR, w};

use super::{App, Clip, Request, theme};

const WINDOW_CLASS: PCWSTR = w!("NabuFilesWindow");
const WM_WAKE: u32 = WM_APP + 1;
/// How far one step of the wheel goes.
const NOTCH: f32 = 84.0;

struct Window {
    handle: HWND,
    app: App,
    pixels: Vec<u8>,
    dpi: u32,
    size: (u32, u32),
    title: String,
    is_tracking: bool,
    is_dirty: bool,
    /// Files that are dragged inside this window.
    dragged: Option<Vec<PathBuf>>,
    /// Files that are dragged on to another window, where Windows takes over.
    leaving: Option<Vec<PathBuf>>,
    /// The first half of a character that comes in two.
    half: u16,
}

pub fn run(folders: Folders, folder: PathBuf, selected: Option<PathBuf>) -> Result<(), String> {
    if console::leave()? {
        return Ok(());
    }
    open(folders, folder, selected).inspect_err(|text| console::report(text))
}

fn open(folders: Folders, folder: PathBuf, selected: Option<PathBuf>) -> Result<(), String> {
    let wake_handle = Arc::new(AtomicIsize::new(0));
    let wake = {
        let handle = Arc::clone(&wake_handle);
        Arc::new(move || {
            let handle = handle.load(Ordering::Acquire) as HWND;
            if !handle.is_null() {
                // SAFETY: posting to a window that is gone only fails.
                unsafe { PostMessageW(handle, WM_WAKE, 0, 0) };
            }
        })
    };
    let app = App::start(folders, folder, selected, wake);
    let size = app.size();
    let window = Box::into_raw(Box::new(Window {
        handle: null_mut(),
        app,
        pixels: Vec::new(),
        dpi: 96,
        size,
        title: String::new(),
        is_tracking: false,
        is_dirty: true,
        dragged: None,
        leaving: None,
        half: 0,
    }));
    // SAFETY: `window` stays allocated until the message loop ends, and only this thread uses it.
    unsafe {
        OleInitialize(null());
        let handle = create(window, size)?;
        wake_handle.store(handle as isize, Ordering::Release);
        (*window).dpi = GetDpiForWindow(handle).max(96);
        (*window).color_title_bar();
        (*window).app.wait_for_files();
        PostMessageW(handle, WM_WAKE, 0, 0);
        DragAcceptFiles(handle, 1);
        ShowWindow(handle, SW_SHOW);
        let mut message = MSG::default();
        while GetMessageW(&raw mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
        wake_handle.store(0, Ordering::Release);
        let window = Box::from_raw(window);
        window.app.finish(window.size);
        OleUninitialize();
    }
    Ok(())
}

unsafe fn create(window: *mut Window, size: (u32, u32)) -> Result<HWND, String> {
    // SAFETY: the class and the window name are constants, and `window` outlives the window.
    unsafe {
        let module = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module,
            hIcon: LoadIconW(module, std::ptr::without_provenance(1)),
            lpszClassName: WINDOW_CLASS,
            ..mem::zeroed()
        };
        RegisterClassW(&raw const class);
        let (width, height) = outer_size(size, GetDpiForSystem());
        let handle = CreateWindowExW(
            0,
            WINDOW_CLASS,
            w!("Nabu Files"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            width,
            height,
            null_mut(),
            null_mut(),
            module,
            window.cast(),
        );
        if handle.is_null() {
            let code = GetLastError();
            return Err(format!("Windows cannot open the window (error {code})"));
        }
        Ok(handle)
    }
}

fn outer_size((width, height): (u32, u32), dpi: u32) -> (i32, i32) {
    let side = |length: u32| (length * dpi / 96) as i32;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: side(width),
        bottom: side(height),
    };
    // SAFETY: `rect` is valid for the call.
    unsafe { AdjustWindowRectExForDpi(&raw mut rect, WS_OVERLAPPEDWINDOW, 0, 0, dpi) };
    (rect.right - rect.left, rect.bottom - rect.top)
}

impl Window {
    fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    fn point(&self, lparam: LPARAM) -> (f32, f32) {
        let (x, y) = (lparam as i16, (lparam >> 16) as i16);
        (f32::from(x) / self.scale(), f32::from(y) / self.scale())
    }

    fn color_title_bar(&self) {
        let pal = Palette::of(self.app.ui.theme);
        let is_dark = u32::from(self.app.ui.theme == ThemeMode::Dark);
        for (what, value) in [
            (DWMWA_USE_IMMERSIVE_DARK_MODE, is_dark),
            (DWMWA_CAPTION_COLOR, pal.panel.to_colorref()),
            (DWMWA_BORDER_COLOR, pal.line.to_colorref()),
            (DWMWA_TEXT_COLOR, pal.text.to_colorref()),
        ] {
            // SAFETY: every one of these attributes takes four bytes.
            unsafe {
                DwmSetWindowAttribute(self.handle, what as u32, (&raw const value).cast(), 4);
            }
        }
    }

    fn resized(&mut self) {
        let mut area = RECT::default();
        // SAFETY: `area` is valid for the call, and the others only ask about this window.
        let is_normal = unsafe {
            GetClientRect(self.handle, &raw mut area);
            IsIconic(self.handle) == 0 && IsZoomed(self.handle) == 0
        };
        if is_normal && area.right > 0 {
            let side = |length: i32| (length as f32 / self.scale()).round() as u32;
            self.size = (side(area.right), side(area.bottom));
        }
    }

    fn paint(&mut self) {
        let mut area = RECT::default();
        // SAFETY: `area` is valid for the call.
        unsafe { GetClientRect(self.handle, &raw mut area) };
        let (width, height) = (area.right as u32, area.bottom as u32);
        self.pixels.resize(width as usize * height as usize * 4, 0);
        let scale = self.scale();
        if width > 0 && height > 0 {
            self.app.paint(Frame {
                pixels: &mut self.pixels,
                width,
                height,
                scale,
            });
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        // SAFETY: `pixels` holds `height` rows of `width` four-byte pixels, as `info` says.
        unsafe {
            let mut paint = mem::zeroed::<PAINTSTRUCT>();
            let screen = BeginPaint(self.handle, &raw mut paint);
            SetDIBitsToDevice(
                screen,
                0,
                0,
                width,
                height,
                0,
                0,
                0,
                height,
                self.pixels.as_ptr().cast(),
                &raw const info,
                DIB_RGB_COLORS,
            );
            EndPaint(self.handle, &raw const paint);
        }
    }

    fn watch_for_leave(&mut self) {
        if self.is_tracking {
            return;
        }
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.handle,
            dwHoverTime: 0,
        };
        // SAFETY: `track` is valid for the call.
        self.is_tracking = unsafe { TrackMouseEvent(&raw mut track) } != 0;
    }

    fn mouse_moved(&mut self, x: f32, y: f32) {
        let Some(paths) = &self.dragged else {
            self.watch_for_leave();
            self.is_dirty |= self.app.ui.pointer_move(x, y);
            return;
        };
        self.is_dirty = true;
        let (w, h) = self.size_now();
        if x < 0.0 || y < 0.0 || x >= w || y >= h {
            self.app.ui.drag_leave();
            self.leaving = self.dragged.take();
        } else {
            self.app.ui.drag_over(paths, x, y);
        }
    }

    fn size_now(&self) -> (f32, f32) {
        let mut area = RECT::default();
        // SAFETY: `area` is valid for the call.
        unsafe { GetClientRect(self.handle, &raw mut area) };
        let scale = self.scale();
        (area.right as f32 / scale, area.bottom as f32 / scale)
    }

    fn mouse_up(&mut self) {
        match self.dragged.take() {
            Some(paths) => self.app.ui.drop(paths, input::how(How::Auto)),
            None => self.app.ui.pointer_up(),
        }
        self.is_dirty = true;
    }

    /// Does what the last input or answer asked for.
    fn update(&mut self) {
        for request in self.app.update() {
            self.is_dirty = true;
            match request {
                Request::CopyFiles { paths, cut } => data::copy(self.handle, &paths, cut),
                Request::CopyText(text) => data::copy_text(self.handle, &text),
                Request::Paste(into) => {
                    let clip = data::read(self.handle, &into);
                    let is_cut = matches!(clip, Clip::Files { cut: true, .. });
                    self.app.outbox.pasted(into, clip);
                    if is_cut {
                        data::clear(self.handle);
                    }
                }
                Request::Drag(paths) => self.dragged = Some(paths),
            }
        }
    }

    fn set_title(&mut self) {
        let title = self.app.ui.title();
        if title != self.title {
            let text = wide(&title);
            // SAFETY: `text` ends with a zero and outlives the call.
            unsafe { SetWindowTextW(self.handle, text.as_ptr()) };
            self.title = title;
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe extern "system" fn on_message(
    handle: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: Windows passes valid arguments for each message, and the pointer set in
    // `WM_NCCREATE` stays valid until the message loop has ended.
    unsafe {
        if message == WM_NCCREATE {
            let window = (*(lparam as *const CREATESTRUCTW)).lpCreateParams as *mut Window;
            (*window).handle = handle;
            SetWindowLongPtrW(handle, GWLP_USERDATA, window as isize);
        }
        if message == WM_ERASEBKGND {
            return 1;
        }
        let window = GetWindowLongPtrW(handle, GWLP_USERDATA) as *mut Window;
        if window.is_null() || !handle_message(window, message, wparam, lparam) {
            return DefWindowProcW(handle, message, wparam, lparam);
        }
        after(window);
        0
    }
}

/// What follows from a message. It may send new ones to this window.
unsafe fn after(window: *mut Window) {
    // SAFETY: see `on_message`. No borrow of the window is held while Windows runs a loop of its own.
    unsafe {
        if mem::take(&mut (*window).is_dirty) {
            (*window).update();
            (*window).set_title();
            (*window).is_dirty = false;
            InvalidateRect((*window).handle, null(), 0);
        }
        let handle = (*window).handle;
        if let Some(paths) = (*window).leaving.take() {
            ReleaseCapture();
            data::drag_out(handle, &paths);
        }
        if (*window).app.is_closing() {
            DestroyWindow(handle);
        }
    }
}

/// Returns whether the message needs nothing else from Windows.
unsafe fn handle_message(
    window: *mut Window,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> bool {
    if matches!(message, WM_LBUTTONDOWN | WM_LBUTTONUP) {
        // SAFETY: plain calls with this window's handle, before anything of it is borrowed.
        unsafe {
            if message == WM_LBUTTONDOWN {
                SetCapture((*window).handle);
            } else {
                ReleaseCapture();
            }
        }
    }
    // SAFETY: see `on_message`. Calls that send messages back here come after the last use of `me`.
    let me = unsafe { &mut *window };
    match message {
        WM_PAINT => me.paint(),
        WM_SIZE => {
            me.resized();
            me.is_dirty = true;
        }
        WM_GETMINMAXINFO => {
            let (x, y) = outer_size((MIN_WIDTH, MIN_HEIGHT), me.dpi);
            // SAFETY: `lparam` points to this structure for this message.
            let limits = unsafe { &mut *(lparam as *mut MINMAXINFO) };
            (limits.ptMinTrackSize.x, limits.ptMinTrackSize.y) = (x, y);
        }
        WM_DPICHANGED => {
            me.dpi = (wparam & 0xFFFF) as u32;
            let handle = me.handle;
            // SAFETY: `lparam` points to the suggested place for this message.
            unsafe {
                let to = *(lparam as *const RECT);
                let (w, h) = (to.right - to.left, to.bottom - to.top);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                SetWindowPos(handle, null_mut(), to.left, to.top, w, h, flags);
            }
        }
        WM_SETTINGCHANGE => {
            me.app.ui.theme = theme::detect();
            me.color_title_bar();
            me.is_dirty = true;
        }
        WM_WAKE => me.is_dirty |= me.app.deliver(),
        WM_SETFOCUS => {
            me.app.focused();
            me.color_title_bar();
            me.is_dirty = true;
        }
        WM_MOUSEMOVE => {
            let (x, y) = me.point(lparam);
            me.mouse_moved(x, y);
        }
        WM_MOUSELEAVE => {
            me.is_tracking = false;
            me.is_dirty |= me.app.ui.pointer_leave();
        }
        WM_LBUTTONDOWN => me.mouse_down(MouseButton::Left),
        WM_LBUTTONUP => me.mouse_up(),
        WM_RBUTTONDOWN => me.mouse_down(MouseButton::Right),
        WM_MBUTTONDOWN => me.mouse_down(MouseButton::Middle),
        WM_XBUTTONDOWN if wparam >> 16 & 1 != 0 => me.mouse_down(MouseButton::Back),
        WM_XBUTTONDOWN => me.mouse_down(MouseButton::Forward),
        WM_MOUSEWHEEL => {
            let notches = f32::from((wparam >> 16) as i16) / 120.0;
            me.is_dirty |= me.app.ui.wheel(-notches * NOTCH);
        }
        WM_SETCURSOR if (lparam & 0xFFFF) as u32 == HTCLIENT => {
            let is_text = me.app.ui.is_over_text();
            let shape = if is_text { IDC_IBEAM } else { IDC_ARROW };
            // SAFETY: plain calls with a cursor that comes with Windows.
            unsafe { SetCursor(LoadCursorW(null_mut(), shape)) };
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => return me.key_down(wparam as u16, message == WM_SYSKEYDOWN),
        WM_CHAR => me.typed(wparam as u16),
        // Alt on its own would open a menu that this window does not have.
        WM_SYSCOMMAND if wparam & 0xFFF0 == SC_KEYMENU as usize && lparam == 0 => {}
        WM_DROPFILES => {
            let (x, y, paths) = data::dropped(wparam as HDROP);
            let scale = me.scale();
            me.app.ui.drag_over(&paths, x / scale, y / scale);
            me.app.ui.drop(paths, input::how(How::Copy));
            me.is_dirty = true;
        }
        WM_CLOSE => {
            me.app.close();
            me.is_dirty = true;
        }
        // SAFETY: a plain call.
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return false,
    }
    true
}
