//! The download of an offer (spec §3, steps 5 and 6).
//!
//! 5. The free space of the state folder's volume must hold the archive three times (the archive, its unpacked copy,
//!    the previous version): else [`DownloadError::DiskLow`], the companion's `disk-low`.
//! 6. The archive goes to `<state>/updates/<version>/<file>.part` (folders 0700, the file 0600), its sha256 computed on
//!    the way, cut at the statement's size plus one byte. Only a file that is the statement's — its size and its
//!    sha256 — is renamed to `<file>`; any other is deleted. When the bytes are not the statement's, or the source
//!    fails, the same file is fetched from the other source (spec §1.3) and held to the same statement; then the
//!    download fails.
//!
//! A file already at `<file>` that is the statement's is kept, and nothing is fetched. The free space comes from the
//! caller (the supervisor's system boundary), which keeps every system call out of this crate.

use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest as _, Sha256};

use crate::Url;
use crate::check::{Offer, Updater};
use crate::endpoints::SourceId;
use crate::fetch::{Reason, Redirects};
use crate::github;
use crate::transport::Accept;

/// The folder of downloads in the state folder.
pub const UPDATES_DIR: &str = "updates";

/// How many times the archive's size must be free (spec §3, step 5).
pub const SPACE_FACTOR: u64 = 3;

/// Why one source's file was not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The source failed.
    Reason(Reason),
    /// More bytes came than the statement says: cut one byte past it.
    Longer,
    /// Fewer bytes came than the statement says.
    Shorter,
    /// The bytes are not the statement's.
    Sha256,
    /// The other source does not list the file.
    Missing,
}

impl Fault {
    /// The word of the journal.
    pub fn code(&self) -> String {
        match self {
            Fault::Reason(reason) => reason.code(),
            Fault::Longer => "longer".to_owned(),
            Fault::Shorter => "shorter".to_owned(),
            Fault::Sha256 => "sha256".to_owned(),
            Fault::Missing => "missing".to_owned(),
        }
    }
}

/// Why a download was not kept. Each leaves no `.part` behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadError {
    /// The volume of the state folder has less free than three times the archive.
    DiskLow { need: u64, free: u64 },
    /// The free space could not be told.
    FreeSpace(io::ErrorKind),
    /// The file or its folder could not be written.
    Write(io::ErrorKind),
    /// Asked to stop.
    Cancelled,
    /// Neither source gave the statement's bytes: each source tried, and why.
    Failed(Vec<(SourceId, Fault)>),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::DiskLow { need, free } => {
                write!(f, "{need} bytes must be free, {free} are")
            }
            DownloadError::FreeSpace(kind) => {
                write!(f, "the free space could not be told: {kind:?}")
            }
            DownloadError::Write(kind) => write!(f, "the download could not be written: {kind:?}"),
            DownloadError::Cancelled => f.write_str("cancelled"),
            DownloadError::Failed(tried) => {
                let tried: Vec<String> = tried
                    .iter()
                    .map(|(source, fault)| format!("{}: {}", source.key(), fault.code()))
                    .collect();
                write!(f, "no source gave the signed file ({})", tried.join(", "))
            }
        }
    }
}

impl std::error::Error for DownloadError {}

/// A download kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    /// `<state>/updates/<version>/<file>`.
    pub path: PathBuf,
    /// The source whose bytes were kept.
    pub source: SourceId,
    /// The source tried before it, and why its file was not kept.
    pub failed: Vec<(SourceId, Fault)>,
}

/// Where an offer's archive is kept: `<state>/updates/<version>/<file>`.
pub fn place(state: &Path, offer: &Offer) -> PathBuf {
    state
        .join(UPDATES_DIR)
        .join(&offer.statement.version)
        .join(offer.file())
}

/// What ended one source's attempt.
enum Stop {
    /// Try the other source.
    Fault(Fault),
    /// Stop altogether.
    Error(DownloadError),
}

impl Updater {
    /// Fetch `offer` into the state folder `state`, held to its statement as it streams (steps 5 and 6).
    ///
    /// `free_space` tells the bytes free for this user on the volume of a folder. `progress` is told the bytes so far
    /// and the total. `cancel` stops it between reads. Blocking: run it on a thread of its own.
    pub fn download(
        &self,
        offer: &Offer,
        state: &Path,
        free_space: &dyn Fn(&Path) -> io::Result<u64>,
        progress: &mut dyn FnMut(u64, u64),
        cancel: &AtomicBool,
    ) -> Result<Downloaded, DownloadError> {
        let into = place(state, offer);
        if already(&into, offer) {
            progress(offer.size(), offer.size());
            return Ok(Downloaded {
                path: into,
                source: offer.source,
                failed: Vec::new(),
            });
        }
        let need = offer.size().saturating_mul(SPACE_FACTOR);
        let free = free_space(state).map_err(|error| DownloadError::FreeSpace(error.kind()))?;
        if free < need {
            return Err(DownloadError::DiskLow { need, free });
        }
        let folder = into.parent().unwrap_or(state);
        devtab_companion_api::platform::create_dirs_with_mode(folder, 0o700)
            .map_err(|error| DownloadError::Write(error.kind()))?;
        let part = part_of(&into);
        let mut failed = Vec::new();
        // The other source only when the build has it: one source has nothing to fall over to.
        let sources = [offer.source, offer.source.other()];
        for source in sources
            .into_iter()
            .filter(|source| self.endpoints.has(*source))
        {
            let location = if source == offer.source {
                Ok(offer.location.clone())
            } else {
                self.locate(source, offer)
            };
            let attempt = location
                .map_err(Stop::Fault)
                .and_then(|url| self.attempt(source, &url, offer, &part, progress, cancel));
            match attempt {
                Ok(()) => {
                    fs::rename(&part, &into).map_err(|error| {
                        let _ = fs::remove_file(&part);
                        DownloadError::Write(error.kind())
                    })?;
                    return Ok(Downloaded {
                        path: into,
                        source,
                        failed,
                    });
                }
                Err(Stop::Fault(fault)) => {
                    let _ = fs::remove_file(&part);
                    failed.push((source, fault));
                }
                Err(Stop::Error(error)) => {
                    let _ = fs::remove_file(&part);
                    return Err(error);
                }
            }
        }
        Err(DownloadError::Failed(failed))
    }

    /// Where `source` serves the offer's file: the release service at the address this program builds; GitHub at the
    /// address its release list gives for the file of that name, on a host of the list.
    fn locate(&self, source: SourceId, offer: &Offer) -> Result<Url, Fault> {
        match source {
            SourceId::Service => self
                .endpoints
                .artifact_url(&offer.statement.version, offer.platform, offer.file())
                .ok_or(Fault::Missing),
            SourceId::Github => {
                let list = self
                    .endpoints
                    .releases_url(self.limits.per_page)
                    .ok_or(Fault::Missing)?;
                let bytes = self
                    .fetch()
                    .small(&list, Accept::GithubJson, Redirects::Listed)
                    .map_err(Fault::Reason)?;
                let releases = github::parse(&bytes).map_err(Fault::Reason)?;
                let url = releases
                    .iter()
                    .flat_map(|release| &release.assets)
                    .find(|asset| asset.name == offer.file())
                    .ok_or(Fault::Missing)?;
                github::allowed(&url.browser_download_url, &self.endpoints)
                    .map_err(|_| Fault::Reason(Reason::Host))
            }
        }
    }

    /// One source's bytes into `part`, held to the statement.
    fn attempt(
        &self,
        source: SourceId,
        url: &Url,
        offer: &Offer,
        part: &Path,
        progress: &mut dyn FnMut(u64, u64),
        cancel: &AtomicBool,
    ) -> Result<(), Stop> {
        let size = offer.size();
        let reply = self
            .fetch()
            .get(url, Accept::Bytes, Redirects::of(source))
            .map_err(|reason| Stop::Fault(Fault::Reason(reason)))?;
        if reply.length.is_some_and(|length| length > size) {
            return Err(Stop::Fault(Fault::Longer));
        }
        let write = |error: io::Error| Stop::Error(DownloadError::Write(error.kind()));
        // A `.part` left by an earlier run is removed, never written through: the new one is created, not opened.
        match fs::remove_file(part) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(write(error)),
            _ => {}
        }
        let mut file = devtab_companion_api::platform::with_mode(
            fs::OpenOptions::new().write(true).create_new(true),
            0o600,
        )
        .open(part)
        .map_err(write)?;
        let mut body = reply.body.take(size.saturating_add(1));
        let mut hasher = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        let mut got: u64 = 0;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(Stop::Error(DownloadError::Cancelled));
            }
            let read = match body.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(Stop::Fault(Fault::Reason(Reason::of_read(&error)))),
            };
            got = got.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
            if got > size {
                return Err(Stop::Fault(Fault::Longer));
            }
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read]).map_err(write)?;
            progress(got, size);
        }
        if got < size {
            return Err(Stop::Fault(Fault::Shorter));
        }
        if hasher.finalize()[..] != offer.sha256[..] {
            return Err(Stop::Fault(Fault::Sha256));
        }
        file.sync_all().map_err(write)
    }
}

/// `<into>.part`.
fn part_of(into: &Path) -> PathBuf {
    let mut name = into.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    into.with_file_name(name)
}

/// Whether `into` already holds the statement's bytes.
fn already(into: &Path, offer: &Offer) -> bool {
    let Ok(meta) = fs::symlink_metadata(into) else {
        return false;
    };
    if !meta.is_file() || meta.len() != offer.size() {
        return false;
    }
    let Ok(mut file) = File::open(into) else {
        return false;
    };
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    hasher.finalize()[..] == offer.sha256[..]
}

#[cfg(test)]
mod tests;
