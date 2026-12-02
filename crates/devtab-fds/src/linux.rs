//! The Linux sweep: one system call, `close_range(3, ~0, CLOSE_RANGE_CLOEXEC)` (Linux 5.11), marks every descriptor
//! above 2 close-on-exec at once. On an older kernel (`ENOSYS`, or `EINVAL` for the flag) every number up to
//! `getdtablesize()` gets `fcntl(F_GETFD / F_SETFD)`. Nothing allocates and nothing takes a lock, so it may run in a
//! child between fork and exec. The system call is made through `syscall(2)` rather than glibc's wrapper, which
//! only glibc 2.34 has.

#![allow(unsafe_code)]

use std::ffi::{c_int, c_uint};

/// Marks one descriptor close-on-exec if it is open and not marked yet. Async-signal-safe: `fcntl` only.
pub fn mark_close_on_exec(fd: c_int) {
    // SAFETY: `fcntl` on a descriptor number that may not be open only returns an error (EBADF).
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
        // SAFETY: as above; sets a flag on an open descriptor.
        unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
    }
}

/// Marks every descriptor of this process above 2 close-on-exec: with `close_range`, or, when the kernel has no such
/// call, every number up to the table's size. Descriptors already close-on-exec stay so. Async-signal-safe:
/// `syscall(SYS_close_range)`, `getdtablesize` (`getrlimit`) and `fcntl`.
pub fn mark_all_above_stderr_close_on_exec() {
    // SAFETY: `close_range` takes three integers and touches only the process's descriptor table; with
    // `CLOSE_RANGE_CLOEXEC` it closes nothing, it only sets the flag. It returns 0 or -1 with `errno`.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            c_uint::from(3_u8),
            c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    };
    if rc == 0 {
        return;
    }
    // SAFETY: `getdtablesize` cannot fail.
    let max = unsafe { libc::getdtablesize() };
    for fd in 3..max {
        mark_close_on_exec(fd);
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
