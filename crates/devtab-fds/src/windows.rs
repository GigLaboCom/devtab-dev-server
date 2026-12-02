//! The Windows sweep. Windows has no fork: nothing runs in a child before its program starts, so the sweep runs in
//! the parent. A child gets every handle of its parent that is marked inheritable — the standard library always
//! creates a child with inheritance on, to pass it the standard handles — so the sweep clears the inherit flag of
//! every handle of this process, the standard ones included: the standard library gives a child the standard
//! handles it inherits as copies it makes inheritable for that child alone, so the originals need no flag, and with
//! it they would reach every child that gets other standard handles as extra handles. Handles are numbers,
//! multiples of 4: they are tried in order until as many were found as the process holds (`GetProcessHandleCount`),
//! with a bound. Nothing allocates.
//!
//! Handles the standard library makes are never inheritable, and it serialises the starting of children so that
//! the inheritable ends of one child's pipes reach no other child; what the sweep clears is what this process
//! inherited itself, and what other code made inheritable.

#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{
    GetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_TYPE_CHAR, FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType,
};
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

/// Handle numbers tried at most: 4 × 2^20, far above what a process of the companion holds.
const LAST_HANDLE: usize = 4 << 20;

/// Clears the inherit flag of one open handle if it has it.
pub fn mark_not_inherited(handle: std::os::windows::io::BorrowedHandle<'_>) {
    use std::os::windows::io::AsRawHandle as _;
    let handle: HANDLE = handle.as_raw_handle();
    let mut flags = 0u32;
    // SAFETY: `GetHandleInformation` on a value that is not an open handle only returns FALSE.
    if unsafe { GetHandleInformation(handle, &raw mut flags) } != 0
        && flags & HANDLE_FLAG_INHERIT != 0
    {
        // SAFETY: as above; clears one flag of an open handle of this process.
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Clears the inherit flag of every handle of this process, so that no child gets one but the standard handles the
/// standard library passes it (see the module's notes). Handles that are not inheritable stay so. The name is the
/// one the other systems' sweep has: a handle that is not inheritable is, for a child, what a descriptor marked
/// close-on-exec is; the standard ones stay usable, as descriptors 0–2 do.
pub fn mark_all_above_stderr_close_on_exec() {
    let mut count = 0u32;
    // SAFETY: the pseudo handle of this process and a writable `u32`.
    if unsafe { GetProcessHandleCount(GetCurrentProcess(), &raw mut count) } == 0 {
        count = u32::MAX;
    }
    let mut found = 0u32;
    let mut value = 4usize;
    while found < count && value <= LAST_HANDLE {
        let handle = value as HANDLE;
        let mut flags = 0u32;
        // SAFETY: as in `mark_not_inherited`.
        if unsafe { GetHandleInformation(handle, &raw mut flags) } != 0 {
            found += 1;
            if flags & HANDLE_FLAG_INHERIT != 0 {
                // SAFETY: as in `mark_not_inherited`.
                unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
            }
        }
        value += 4;
    }
}

/// One handle of [`inheritable_handles`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inheritable {
    /// The handle's number.
    pub value: usize,
    /// One of the standard input, output and error.
    pub standard: bool,
    /// What it is, as `GetFileType` tells: `file`, `char` (a console or a device), `pipe` (a pipe or a socket) or
    /// `other`.
    pub kind: &'static str,
}

/// The handles of this process marked inheritable: what a child started now would get. A handle a child inherits
/// stays inheritable there, so a child that lists its own sees what it was given (the tests' probe of S19 on
/// Windows). Found as the sweep finds them.
pub fn inheritable_handles() -> Vec<Inheritable> {
    // SAFETY: as in `mark_all_above_stderr_close_on_exec`.
    let standard = unsafe {
        [
            GetStdHandle(STD_INPUT_HANDLE),
            GetStdHandle(STD_OUTPUT_HANDLE),
            GetStdHandle(STD_ERROR_HANDLE),
        ]
    };
    let mut count = 0u32;
    // SAFETY: the pseudo handle of this process and a writable `u32`.
    if unsafe { GetProcessHandleCount(GetCurrentProcess(), &raw mut count) } == 0 {
        count = u32::MAX;
    }
    let mut found = 0u32;
    let mut value = 4usize;
    let mut out = Vec::new();
    while found < count && value <= LAST_HANDLE {
        let handle = value as HANDLE;
        let mut flags = 0u32;
        // SAFETY: as in `mark_not_inherited`.
        if unsafe { GetHandleInformation(handle, &raw mut flags) } != 0 {
            found += 1;
            if flags & HANDLE_FLAG_INHERIT != 0 {
                // SAFETY: an open handle of this process; only its type is asked.
                let kind = match unsafe { GetFileType(handle) } {
                    FILE_TYPE_DISK => "file",
                    FILE_TYPE_CHAR => "char",
                    FILE_TYPE_PIPE => "pipe",
                    _ => "other",
                };
                out.push(Inheritable {
                    value,
                    standard: standard.contains(&handle),
                    kind,
                });
            }
        }
        value += 4;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, TRUE};
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::Pipes::CreatePipe;

    fn inheritable(handle: HANDLE) -> bool {
        let mut flags = 0u32;
        // SAFETY: an open handle and a writable `u32`.
        unsafe {
            GetHandleInformation(handle, &raw mut flags) != 0 && flags & HANDLE_FLAG_INHERIT != 0
        }
    }

    #[test]
    fn every_handle_ends_not_inheritable_the_standard_ones_too() {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap(),
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: TRUE,
        };
        let mut read: HANDLE = std::ptr::null_mut();
        let mut write: HANDLE = std::ptr::null_mut();
        // SAFETY: two writable handles and attributes that ask for inheritable ends.
        assert_ne!(
            unsafe { CreatePipe(&raw mut read, &raw mut write, &raw const attributes, 0) },
            0
        );
        assert!(inheritable(read) && inheritable(write));
        // SAFETY: as in `inheritable_handles`.
        let standard = unsafe {
            [
                GetStdHandle(STD_INPUT_HANDLE),
                GetStdHandle(STD_OUTPUT_HANDLE),
                GetStdHandle(STD_ERROR_HANDLE),
            ]
        };
        mark_all_above_stderr_close_on_exec();
        assert!(!inheritable(read) && !inheritable(write));
        assert!(standard.iter().all(|h| !inheritable(*h)));
        assert!(inheritable_handles().is_empty());
        // SAFETY: closes the two handles made above, owned by nothing else.
        unsafe {
            CloseHandle(read);
            CloseHandle(write);
        }
    }
}
