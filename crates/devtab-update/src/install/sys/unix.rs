//! macOS and Linux: the exchange of two folders through `rustix` (`renameatx_np(RENAME_SWAP)`, `renameat2(RENAME_EXCHANGE)`).

use std::path::Path;

use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;

use super::Exchange;

pub fn exchange(a: &Path, b: &Path) -> Result<(), Exchange> {
    match renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE) {
        Ok(()) => Ok(()),
        // The flag not known by the kernel or the file system (Linux: EINVAL, ENOSYS; macOS: ENOTSUP), or no
        // `renameatx_np` at all.
        Err(errno)
            if [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&errno) =>
        {
            Err(Exchange::Unsupported)
        }
        Err(errno) => Err(Exchange::Failed(std::io::Error::from(errno))),
    }
}
