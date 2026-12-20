//! The job of one installation, `updates/<version>/job.json`: what the supervisor hands its helper (the version, the
//! one it replaces, the archive and its sha256, the supervisor's pid) and what the helper has done so far (the step,
//! the way `bin` was swapped, the programs it renamed aside on Windows). Written whole before and after every step
//! that changes the state folder, so that whoever starts next ([`super::apply::recover`]) knows where it stopped.

use std::fs;
use std::io::{self, Write as _};
use std::path::PathBuf;

use devtab_companion_api::layout::Layout;
use serde::{Deserialize, Serialize};

use super::apply::Rollback;
use super::swap::Mode;
use crate::Version;

/// The job's file name in `updates/<version>/`.
pub const JOB_FILE: &str = "job.json";

/// How far the helper got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    /// The supervisor wrote the job and started the helper.
    HandedOver,
    /// `bin` is being swapped.
    Swapping,
    /// `bin` holds the new version.
    Swapped,
    /// The service was asked to start again; the helper waits for the new version to answer.
    Restarted,
    /// `bin` is being swapped back.
    SwappingBack,
}

/// One installation's job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    /// The version installed.
    pub version: Version,
    /// The version it replaces: the supervisor's own.
    pub from: Version,
    /// The archive's name in `updates/<version>/`.
    pub file: String,
    /// The archive's sha256, as signed: the helper checks it again.
    pub sha256: String,
    /// The supervisor that handed over: the helper waits for it to be gone.
    pub supervisor_pid: u32,
    pub step: Step,
    /// How `bin` was swapped, once it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    /// Windows: the programs (and folders) of `bin` renamed aside, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaced: Vec<String>,
    /// Windows: the new ones put where none was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    /// Once it is being taken back: why and since when the version is refused. Whoever finishes it after a helper that
    /// died writes this refusal, not one of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<Refusal>,
}

/// Why a version is taken back, and when that was decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub reason: Rollback,
    pub at_ms: u64,
}

impl Job {
    /// `updates/<version>/job.json`.
    pub fn path(layout: &Layout, version: &Version) -> PathBuf {
        layout.updates().join(version.to_string()).join(JOB_FILE)
    }

    /// The job of `version`, if there is one.
    pub fn read(layout: &Layout, version: &Version) -> io::Result<Option<Job>> {
        match fs::read(Job::path(layout, version)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The job some installation left, if any (at most one runs at a time).
    pub fn find(layout: &Layout) -> io::Result<Option<Job>> {
        let entries = match fs::read_dir(layout.updates()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        for entry in entries {
            let name = entry?.file_name();
            if let Some(version) = name.to_str().and_then(|v| Version::parse(v).ok())
                && let Some(job) = Job::read(layout, &version)?
            {
                return Ok(Some(job));
            }
        }
        Ok(None)
    }

    /// Writes it whole: a temporary file beside it (0600), flushed, renamed over it.
    pub fn write(&self, layout: &Layout) -> io::Result<()> {
        let path = Job::path(layout, &self.version);
        let folder = path.parent().unwrap_or(&layout.root);
        devtab_companion_api::platform::create_dirs_with_mode(folder, 0o700)?;
        let temporary = folder.join(format!(".{JOB_FILE}.{}.tmp", std::process::id()));
        let _ = fs::remove_file(&temporary);
        let text = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let written = (|| {
            let mut file = devtab_companion_api::platform::with_mode(
                fs::OpenOptions::new().write(true).create_new(true),
                0o600,
            )
            .open(&temporary)?;
            file.write_all(&text)?;
            file.sync_all()
        })();
        written
            .and_then(|()| fs::rename(&temporary, &path))
            .inspect_err(|_| {
                let _ = fs::remove_file(&temporary);
            })
    }

    /// Sets the step and writes the job.
    pub fn at(&mut self, step: Step, layout: &Layout) -> io::Result<()> {
        self.step = step;
        self.write(layout)
    }

    /// Removes the job: the installation is over.
    pub fn remove(layout: &Layout, version: &Version) -> io::Result<()> {
        match fs::remove_file(Job::path(layout, version)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// The lock the helper holds for as long as it works: `run/update-helper.lock`. A supervisor that starts meanwhile
/// (the service manager starts the old one again right after it left for its helper) finds it held and leaves the job
/// alone ([`super::apply::recover`]); the system frees it when the helper ends, however it ends.
pub fn helper_lock(layout: &Layout) -> PathBuf {
    layout.run().join("update-helper.lock")
}

/// Takes the helper's lock, waiting for it; held until the guard is dropped.
pub fn hold_helper_lock(layout: &Layout) -> io::Result<HelperLock> {
    let file = open_lock(layout)?;
    file.lock()?;
    Ok(HelperLock(file))
}

/// The helper's lock, held while this lives, and let go explicitly when it is dropped. The lock belongs to the open
/// file (`flock` on macOS and Linux), which every descriptor of it shares — also the copy a program another thread of
/// the process is starting holds from its fork until its exec closes it. Closing this descriptor alone would leave
/// the lock taken for that moment, and a start looking then would take the job for a helper still at work. On
/// Windows (`LockFileEx`) the handle is never inherited; letting go first is the same there. A helper that dies
/// lets go when the system closes its files.
#[derive(Debug)]
pub struct HelperLock(fs::File);

impl HelperLock {
    /// Another descriptor of the same open file, as a program being started holds one.
    #[cfg(test)]
    pub(crate) fn try_clone(&self) -> io::Result<fs::File> {
        self.0.try_clone()
    }
}

impl Drop for HelperLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Whether a helper holds its lock now.
pub fn helper_running(layout: &Layout) -> bool {
    let Ok(file) = open_lock(layout) else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(fs::TryLockError::WouldBlock) => true,
        Err(fs::TryLockError::Error(_)) => false,
    }
}

fn open_lock(layout: &Layout) -> io::Result<fs::File> {
    devtab_companion_api::platform::create_dirs_with_mode(&layout.run(), 0o700)?;
    devtab_companion_api::platform::with_mode(
        fs::OpenOptions::new().read(true).write(true).create(true),
        0o600,
    )
    .open(helper_lock(layout))
}
