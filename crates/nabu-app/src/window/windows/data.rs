//! The clipboard, and files that are dragged to and from other windows.

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{copy_nonoverlapping, null_mut};
use std::slice;
use std::thread;
use std::time::Duration;

use nabu_ui::Into;
use windows_sys::Win32::Foundation::{GlobalFree, HWND, POINT};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Ole::{
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
};
use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
use windows_sys::Win32::UI::Shell::{
    BHID_DataObject, DROPFILES, DragFinish, DragQueryFileW, DragQueryPoint, HDROP, ILFree,
    SHCreateShellItemArrayFromIDLists, SHDoDragDrop, SHParseDisplayName,
};
use windows_sys::core::{GUID, HRESULT, w};

use super::wide;
use crate::window::Clip;

static IID_DATA_OBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);

/// The clipboard, open until this is dropped.
struct Clipboard;

impl Clipboard {
    fn open(window: HWND) -> Option<Self> {
        for _ in 0..10 {
            // SAFETY: a plain call with this window's handle.
            if unsafe { OpenClipboard(window) } != 0 {
                return Some(Self);
            }
            thread::sleep(Duration::from_millis(10));
        }
        None
    }

    fn clear(&self) {
        // SAFETY: the clipboard is open.
        unsafe { EmptyClipboard() };
    }

    fn put(&self, format: u32, bytes: &[u8]) {
        // SAFETY: the memory is as long as `bytes`, and belongs to Windows once it was taken.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if memory.is_null() {
                return;
            }
            copy_nonoverlapping(bytes.as_ptr(), GlobalLock(memory).cast(), bytes.len());
            GlobalUnlock(memory);
            if SetClipboardData(format, memory).is_null() {
                GlobalFree(memory);
            }
        }
    }

    fn get(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: the memory stays valid while the clipboard is open, and is as long as it says.
        unsafe {
            let memory = GetClipboardData(format);
            if memory.is_null() {
                return None;
            }
            let start = GlobalLock(memory);
            if start.is_null() {
                return None;
            }
            let bytes = slice::from_raw_parts(start.cast(), GlobalSize(memory)).to_vec();
            GlobalUnlock(memory);
            Some(bytes)
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: the clipboard was opened by this thread.
        unsafe { CloseClipboard() };
    }
}

fn effect_format() -> u32 {
    // SAFETY: a constant text.
    unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
}

fn bytes(text: &[u16]) -> Vec<u8> {
    text.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

pub fn copy(window: HWND, paths: &[PathBuf], cut: bool) {
    let Some(clipboard) = Clipboard::open(window) else {
        return;
    };
    let mut names: Vec<u16> = Vec::new();
    let mut lines: Vec<u16> = Vec::new();
    for path in paths {
        names.extend(path.as_os_str().encode_wide().chain([0]));
        if !lines.is_empty() {
            lines.extend([13, 10]);
        }
        lines.extend(path.as_os_str().encode_wide());
    }
    names.push(0);
    lines.push(0);
    let header = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        pt: POINT::default(),
        fNC: 0,
        fWide: 1,
    };
    // SAFETY: a structure of plain numbers without gaps, read as bytes.
    let header =
        unsafe { slice::from_raw_parts((&raw const header).cast::<u8>(), size_of::<DROPFILES>()) };
    let effect = if cut {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY | DROPEFFECT_LINK
    };
    clipboard.clear();
    clipboard.put(u32::from(CF_HDROP), &[header, &bytes(&names)].concat());
    clipboard.put(effect_format(), &effect.to_le_bytes());
    clipboard.put(u32::from(CF_UNICODETEXT), &bytes(&lines));
}

pub fn copy_text(window: HWND, text: &str) {
    if let Some(clipboard) = Clipboard::open(window) {
        clipboard.clear();
        clipboard.put(u32::from(CF_UNICODETEXT), &bytes(&wide(text)));
    }
}

pub fn clear(window: HWND) {
    if let Some(clipboard) = Clipboard::open(window) {
        clipboard.clear();
    }
}

pub fn read(window: HWND, into: &Into) -> Clip {
    let Some(clipboard) = Clipboard::open(window) else {
        return Clip::Nothing;
    };
    if matches!(into, Into::Field) {
        let Some(text) = clipboard.get(u32::from(CF_UNICODETEXT)) else {
            return Clip::Nothing;
        };
        let units = text
            .as_chunks::<2>()
            .0
            .iter()
            .map(|u| u16::from_le_bytes(*u));
        let units: Vec<u16> = units.take_while(|u| *u != 0).collect();
        return Clip::Text(String::from_utf16_lossy(&units));
    }
    // SAFETY: the clipboard is open, so the handle is null or a list of files.
    let drop = unsafe { GetClipboardData(u32::from(CF_HDROP)) };
    let paths = files(drop);
    if paths.is_empty() {
        return Clip::Nothing;
    }
    let effect = clipboard.get(effect_format()).unwrap_or_default();
    let cut = effect
        .first()
        .is_some_and(|e| u32::from(*e) & (DROPEFFECT_MOVE | DROPEFFECT_COPY) == DROPEFFECT_MOVE);
    Clip::Files { paths, cut }
}

fn files(drop: HDROP) -> Vec<PathBuf> {
    if drop.is_null() {
        return Vec::new();
    }
    // SAFETY: `drop` is a list of files, and `name` has room for the name and a zero.
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
        (0..count)
            .map(|i| {
                let length = DragQueryFileW(drop, i, null_mut(), 0) as usize;
                let mut name = vec![0; length + 1];
                DragQueryFileW(drop, i, name.as_mut_ptr(), name.len() as u32);
                PathBuf::from(OsString::from_wide(&name[..length]))
            })
            .collect()
    }
}

/// Where files were dropped, in pixels, and which ones.
pub fn dropped(drop: HDROP) -> (f32, f32, Vec<PathBuf>) {
    let mut at = POINT::default();
    // SAFETY: `drop` comes with the message, and is released after its last use.
    unsafe {
        DragQueryPoint(drop, &raw mut at);
        let paths = files(drop);
        DragFinish(drop);
        (at.x as f32, at.y as f32, paths)
    }
}

/// The first functions of every COM object.
#[repr(C)]
struct Unknown {
    query: usize,
    add: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct ItemArray {
    base: Unknown,
    bind: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const GUID,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT,
}

unsafe fn release(object: *mut c_void) {
    // SAFETY: the caller owns a COM object, which starts with a pointer to its functions.
    unsafe { ((**object.cast::<*const Unknown>()).release)(object) };
}

/// Lets Windows drag files to another window, until they are dropped.
pub fn drag_out(window: HWND, paths: &[PathBuf]) {
    let ids: Vec<*const ITEMIDLIST> = paths.iter().filter_map(|p| id_of(p)).collect();
    // SAFETY: the ids stay valid until they are freed at the end, and each object is released once.
    unsafe {
        let mut array = null_mut();
        let count = ids.len() as u32;
        if count > 0
            && SHCreateShellItemArrayFromIDLists(count, ids.as_ptr(), &raw mut array) >= 0
            && !array.is_null()
        {
            let functions = &**array.cast::<*const ItemArray>();
            let mut object = null_mut();
            let kind = BHID_DataObject;
            (functions.bind)(
                array,
                null_mut(),
                &raw const kind,
                &raw const IID_DATA_OBJECT,
                &raw mut object,
            );
            if !object.is_null() {
                let mut done = 0;
                let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
                SHDoDragDrop(window, object, null_mut(), allowed, &raw mut done);
                release(object);
            }
            release(array);
        }
        for id in ids {
            ILFree(id);
        }
    }
}

fn id_of(path: &Path) -> Option<*const ITEMIDLIST> {
    let text: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut id = null_mut();
    // SAFETY: `text` ends with a zero and `id` is valid for the call.
    let status =
        unsafe { SHParseDisplayName(text.as_ptr(), null_mut(), &raw mut id, 0, null_mut()) };
    (status >= 0 && !id.is_null()).then_some(id.cast_const())
}
