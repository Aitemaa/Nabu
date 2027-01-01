#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::Bin;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Bin;

#[cfg(any(windows, test))]
mod recycled;

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Why};
use crate::files::Disk;
use crate::text;

/// Where the trash keeps an item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trashed {
    #[serde(with = "text")]
    pub stored: PathBuf,
    /// The small file that says where the item came from.
    #[serde(with = "text")]
    pub info: PathBuf,
}

pub fn restore(disk: &mut Disk, item: &Trashed, to: &Path) -> Result<(), Error> {
    if let Err(e) = disk.rename_new(&item.stored, to) {
        if fs::symlink_metadata(&item.stored).is_err() {
            return Err(Error::new(to, Why::NotInTrash));
        }
        return Err(Error::io(to, e));
    }
    let _ = fs::remove_file(&item.info);
    Ok(())
}
