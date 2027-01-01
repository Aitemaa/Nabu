use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use nabu_agent::thumbnail;
use nabu_ui::Pixmap;

use super::{Event, Outbox};

const THREADS: usize = 2;

#[derive(Default)]
struct Queue {
    /// Only what is on screen right now, so that scrolling past a picture costs nothing.
    wanted: Vec<(PathBuf, u64)>,
    started: HashSet<(PathBuf, u64)>,
    side: u32,
    threads: usize,
}

/// Makes small pictures of the files in the grid.
#[derive(Default)]
pub struct Pictures(Arc<Mutex<Queue>>);

fn open(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Pictures {
    pub fn want(&self, out: &Outbox, wanted: Vec<(PathBuf, u64)>, side: u32) {
        let mut queue = open(&self.0);
        queue.wanted = wanted;
        queue.wanted.reverse();
        queue.side = side;
        let new = queue.wanted.len().min(THREADS);
        for _ in queue.threads..new {
            queue.threads += 1;
            let shared = Arc::clone(&self.0);
            out.run(move |out| work(&shared, out));
        }
    }
}

fn work(shared: &Mutex<Queue>, out: &Outbox) {
    loop {
        let (path, modified, side) = {
            let mut queue = open(shared);
            let next = loop {
                match queue.wanted.pop() {
                    Some(next) if queue.started.insert(next.clone()) => break Some(next),
                    Some(_) => {}
                    None => break None,
                }
            };
            let Some((path, modified)) = next else {
                queue.threads -= 1;
                return;
            };
            (path, modified, queue.side)
        };
        let pixels = thumbnail(&path, side).and_then(|(bytes, w, h)| pixmap(bytes, w, h));
        open(shared).started.remove(&(path.clone(), modified));
        out.send(Event::Picture {
            path,
            modified,
            pixels,
        });
    }
}

fn pixmap(mut bytes: Vec<u8>, width: u32, height: u32) -> Option<Pixmap> {
    for pixel in bytes.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for color in &mut pixel[..3] {
            *color = (u16::from(*color) * alpha / 255) as u8;
        }
    }
    let mut out = Pixmap::new(width, height)?;
    out.data_mut().copy_from_slice(&bytes);
    Some(out)
}
