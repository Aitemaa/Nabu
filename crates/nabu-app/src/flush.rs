use nabu_engine::Flush;

/// Finishes storing the history after Nabu has exited, so nobody waits for the drive.
#[cfg(unix)]
pub fn later(flush: &Flush) {
    // SAFETY: Nabu has one thread here. The child only closes files, syncs and exits.
    unsafe {
        match libc::fork() {
            -1 => drop(flush.wait()),
            0 => {
                // An open pipe would keep whoever reads the output waiting.
                for stream in 0..3 {
                    libc::close(stream);
                }
                let _ = flush.wait();
                libc::_exit(0)
            }
            _ => {}
        }
    }
}

#[cfg(windows)]
pub fn later(flush: &Flush) {
    let _ = flush.wait();
}
