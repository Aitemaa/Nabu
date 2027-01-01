//! Notices when something else changes the folders on screen.

use std::path::PathBuf;
use std::time::Duration;

use super::{Event, Outbox};

/// Changes often come in groups, which are shown together.
const TOGETHER: Duration = Duration::from_millis(120);

pub use system::Watcher;

#[cfg(target_os = "linux")]
mod system {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::mem::MaybeUninit;
    use std::os::fd::OwnedFd;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread;

    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    use rustix::io::Errno;

    type Folders = Arc<Mutex<HashMap<i32, PathBuf>>>;

    pub struct Watcher {
        queue: Arc<OwnedFd>,
        folders: Folders,
    }

    impl Watcher {
        pub fn start(outbox: &Outbox) -> Option<Self> {
            let queue = Arc::new(inotify::init(CreateFlags::CLOEXEC).ok()?);
            let folders = Folders::default();
            let (reading, known, outbox) = (queue.clone(), folders.clone(), outbox.clone());
            thread::spawn(move || listen(&reading, &known, &outbox));
            Some(Self { queue, folders })
        }

        pub fn set(&self, wanted: Vec<PathBuf>) {
            let mut known = self.folders.lock().unwrap_or_else(PoisonError::into_inner);
            let gone: Vec<i32> = known
                .iter()
                .filter(|(_, folder)| !wanted.contains(folder))
                .map(|(id, _)| *id)
                .collect();
            for id in gone {
                let _ = inotify::remove_watch(&*self.queue, id);
                known.remove(&id);
            }
            let flags = WatchFlags::CREATE
                | WatchFlags::DELETE
                | WatchFlags::MOVE
                | WatchFlags::CLOSE_WRITE
                | WatchFlags::ATTRIB
                | WatchFlags::ONLYDIR;
            for folder in wanted {
                if !known.values().any(|f| *f == folder)
                    && let Ok(id) = inotify::add_watch(&*self.queue, &folder, flags)
                {
                    known.insert(id, folder);
                }
            }
        }

        pub fn release(&self) {}
    }

    fn listen(queue: &OwnedFd, known: &Mutex<HashMap<i32, PathBuf>>, outbox: &Outbox) {
        let mut buffer = [MaybeUninit::uninit(); 16 * 1024];
        loop {
            let mut reader = inotify::Reader::new(queue, &mut buffer);
            let mut ids = HashSet::new();
            match reader.next() {
                Ok(event) => ids.insert(event.wd()),
                Err(Errno::INTR) => continue,
                Err(_) => return,
            };
            while !reader.is_buffer_empty() {
                if let Ok(event) = reader.next() {
                    ids.insert(event.wd());
                }
            }
            let known = known.lock().unwrap_or_else(PoisonError::into_inner);
            let changed: Vec<PathBuf> = ids.iter().filter_map(|i| known.get(i)).cloned().collect();
            drop(known);
            if !changed.is_empty() {
                outbox.send(Event::Changed(changed));
                thread::sleep(TOGETHER);
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::thread;

    use windows_sys::Win32::Foundation::{
        CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification, FindFirstChangeNotificationW,
        FindNextChangeNotification,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects,
    };

    enum Order {
        Watch(Vec<PathBuf>),
        Release(Sender<()>),
    }

    /// An event of Windows, which every thread can use.
    #[derive(Clone, Copy)]
    struct Bell(HANDLE);

    // SAFETY: Windows allows events to be used from any thread.
    unsafe impl Send for Bell {}

    pub struct Watcher {
        orders: Sender<Order>,
        bell: Bell,
    }

    impl Watcher {
        pub fn start(outbox: &Outbox) -> Option<Self> {
            // SAFETY: a plain call. The event lives as long as the program.
            let handle = unsafe { CreateEventW(null(), 0, 0, null()) };
            if handle.is_null() {
                return None;
            }
            let bell = Bell(handle);
            let (orders, inbox) = channel();
            let outbox = outbox.clone();
            thread::spawn(move || listen(bell, &inbox, &outbox));
            Some(Self { orders, bell })
        }

        pub fn set(&self, wanted: Vec<PathBuf>) {
            self.order(Order::Watch(wanted));
        }

        /// Lets go of every folder before it returns.
        pub fn release(&self) {
            let (done, wait) = channel();
            self.order(Order::Release(done));
            let _ = wait.recv_timeout(Duration::from_millis(500));
        }

        fn order(&self, order: Order) {
            let _ = self.orders.send(order);
            // SAFETY: the event is never closed.
            unsafe { SetEvent(self.bell.0) };
        }
    }

    fn open(folder: PathBuf) -> Option<(HANDLE, PathBuf)> {
        let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let what = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE;
        // SAFETY: `wide` ends with a zero and outlives the call.
        let handle = unsafe { FindFirstChangeNotificationW(wide.as_ptr(), 0, what) };
        (handle != INVALID_HANDLE_VALUE && !handle.is_null()).then_some((handle, folder))
    }

    fn listen(bell: Bell, orders: &Receiver<Order>, outbox: &Outbox) {
        let mut open_now: Vec<(HANDLE, PathBuf)> = Vec::new();
        loop {
            let handles: Vec<HANDLE> = std::iter::once(bell.0)
                .chain(open_now.iter().map(|(handle, _)| *handle))
                .collect();
            // SAFETY: every handle is open and there are far fewer than 64.
            let woken = unsafe {
                WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE)
            };
            let at = woken.wrapping_sub(WAIT_OBJECT_0) as usize;
            if at == 0 {
                while let Ok(order) = orders.try_recv() {
                    for (handle, _) in open_now.drain(..) {
                        // SAFETY: the handle is open and not used again.
                        unsafe { FindCloseChangeNotification(handle) };
                    }
                    match order {
                        Order::Watch(folders) => {
                            open_now = folders.into_iter().filter_map(open).collect();
                        }
                        Order::Release(done) => drop(done.send(())),
                    }
                }
            } else if let Some((handle, folder)) = open_now.get(at - 1) {
                outbox.send(Event::Changed(vec![folder.clone()]));
                thread::sleep(TOGETHER);
                // SAFETY: the handle is open.
                unsafe { FindNextChangeNotification(*handle) };
            } else {
                // SAFETY: as above. This only happens when waiting fails for good.
                unsafe { CloseHandle(bell.0) };
                return;
            }
        }
    }
}
