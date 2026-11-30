//! The macOS sweep: the process's descriptors from `proc_pidinfo(PROC_PIDLISTFDS)` into a buffer on the stack, and
//! `fcntl(F_GETFD / F_SETFD)` for each; when the list cannot be had or may be cut short, every number up to
//! `getdtablesize()`. Nothing allocates and nothing takes a lock, so it may run in a child between fork and exec.

#![allow(unsafe_code)]

use std::ffi::{c_int, c_void};

/// Most descriptors listed at once; a process with more is swept by number instead.
const LISTED_DESCRIPTORS: usize = 1024;

/// Marks one descriptor close-on-exec if it is open and not marked yet. Async-signal-safe: `fcntl` only.
pub fn mark_close_on_exec(fd: c_int) {
    // SAFETY: `fcntl` on a descriptor number that may not be open only returns an error (EBADF).
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
        // SAFETY: as above; sets a flag on an open descriptor.
        unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
    }
}

/// Marks every descriptor of this process above 2 close-on-exec: the ones the system lists, or, when the listing
/// fails or may be cut short, every number up to the table's size. Descriptors already close-on-exec stay so.
/// Async-signal-safe: `getpid`, `proc_pidinfo` (one system call, `proc_info`, into a buffer on the stack),
/// `getdtablesize` (`getrlimit`) and `fcntl`.
pub fn mark_all_above_stderr_close_on_exec() {
    let mut listed = [libc::proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    }; LISTED_DESCRIPTORS];
    let size = size_of::<libc::proc_fdinfo>();
    // SAFETY: `getpid` cannot fail.
    let pid = unsafe { libc::getpid() };
    // SAFETY: `listed` is a writable array of `LISTED_DESCRIPTORS` plain structures; `proc_pidinfo` writes at most
    // the size given and returns the number of bytes written (or 0 / -1 on failure).
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDLISTFDS,
            0,
            listed.as_mut_ptr().cast::<c_void>(),
            c_int::try_from(LISTED_DESCRIPTORS * size).unwrap_or(c_int::MAX),
        )
    };
    let count = usize::try_from(written).unwrap_or(0) / size;
    if count > 0 && count < LISTED_DESCRIPTORS {
        for info in &listed[..count] {
            if info.proc_fd > 2 {
                mark_close_on_exec(info.proc_fd);
            }
        }
    } else {
        // SAFETY: `getdtablesize` cannot fail.
        let max = unsafe { libc::getdtablesize() };
        for fd in 3..max {
            mark_close_on_exec(fd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd as _;

    fn cloexec(fd: c_int) -> bool {
        // SAFETY: `fcntl(F_GETFD)` on an open descriptor.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        flags >= 0 && flags & libc::FD_CLOEXEC != 0
    }

    #[test]
    fn every_descriptor_above_2_ends_close_on_exec_and_0_to_2_are_left() {
        let mut fds: [c_int; 2] = [-1; 2];
        // SAFETY: `fds` is two writable ints; `pipe` fills both on success, neither close-on-exec.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        assert!(!cloexec(fds[0]) && !cloexec(fds[1]));
        let stdin_before = cloexec(std::io::stdin().as_raw_fd());
        mark_all_above_stderr_close_on_exec();
        assert!(cloexec(fds[0]) && cloexec(fds[1]));
        assert_eq!(cloexec(std::io::stdin().as_raw_fd()), stdin_before);
        for fd in fds {
            // SAFETY: closes the two descriptors made above, owned by nothing else.
            unsafe { libc::close(fd) };
        }
    }
}
