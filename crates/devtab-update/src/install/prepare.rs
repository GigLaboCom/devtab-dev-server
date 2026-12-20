//! Steps 7 and 8 of the specification's §3, run by the supervisor once the archive is downloaded: the archive unpacked
//! with its checks ([`super::unpack`]) into `versions/<version>/`, then the system's checks of what it holds —
//!
//! - everywhere: `bin/devtabd --version` and `bin/devtab --version` say the statement's version (`devtabd 0.2.0`,
//!   `devtab 0.2.0`);
//! - macOS: every Mach-O under `bin/` is signed by the running program's own team, the signature whole, with the
//!   hardened runtime ([`SystemCheck::signature`]; the team is [`super::Team`]). A file is a Mach-O by its first four
//!   bytes.
//! - Linux and Windows: the statement's signature only (no code signing yet).
//!
//! Then `bin/.devtab-version` is written: the version is ready. A check that fails removes `versions/<version>/`.

use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use devtab_companion_api::layout::Layout;

use super::Team;
use super::swap::VERSION_MARKER;
use super::unpack::{self, Limits, Refused, remove_all};
use crate::check::Offer;
use crate::{Platform, Version};

/// The system's checks of the unpacked programs: the seam a test fills.
pub trait SystemCheck {
    /// The first line `program --version` prints.
    fn version_line(&self, program: &Path) -> Result<String, String>;
    /// Whether the Mach-O `file` is signed by `team` with the hardened runtime (macOS).
    fn signature(&self, file: &Path, team: &str) -> Result<(), String>;
}

/// Why the unpacked programs are refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckFailed {
    /// A program did not say the statement's version (or could not be run).
    Version { program: String, said: String },
    /// macOS: a file that can run is not signed by the team, or not whole, or without the hardened runtime.
    Signature { file: String, why: String },
    /// macOS: the running program has no team to hold the new ones to.
    NotSigned,
}

/// Why a version was not prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepareError {
    /// The archive (§3 step 7).
    Unpack(Refused),
    /// The programs (§3 step 8).
    Check(CheckFailed),
    /// The archive's name is not its platform's archive of that version.
    NotThisArchive,
    /// The marker could not be written.
    Write(io::ErrorKind),
}

impl PrepareError {
    /// The word of the journal's `update-refused`.
    pub fn code(&self) -> &'static str {
        match self {
            PrepareError::Unpack(refused) => refused.code(),
            PrepareError::Check(CheckFailed::Version { .. }) => "version",
            PrepareError::Check(CheckFailed::Signature { .. }) => "code-signature",
            PrepareError::Check(CheckFailed::NotSigned) => "not-signed",
            PrepareError::NotThisArchive => "file",
            PrepareError::Write(_) => "write",
        }
    }
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PrepareError::Unpack(refused) => write!(f, "{refused}"),
            PrepareError::Check(CheckFailed::Version { program, said }) => {
                write!(f, "{program} --version said {said:?}")
            }
            PrepareError::Check(CheckFailed::Signature { file, why }) => {
                write!(f, "{file} is not signed as it must be: {why}")
            }
            PrepareError::Check(CheckFailed::NotSigned) => {
                f.write_str("this program is signed by no Apple team")
            }
            PrepareError::NotThisArchive => f.write_str("the archive is not this platform's"),
            PrepareError::Write(kind) => write!(f, "the version cannot be marked ready: {kind:?}"),
        }
    }
}

impl std::error::Error for PrepareError {}

/// A version ready to swap in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub version: Version,
    /// `versions/<version>/`.
    pub dir: PathBuf,
}

/// A prepared version dropped (no source offers it any more): `versions/<version>/` and its download in
/// `updates/<version>/`. What cannot be removed is left for the next tidying.
pub fn forget(layout: &Layout, version: &crate::Version) {
    let _ = super::unpack::remove_all(&layout.versions().join(version.to_string()));
    let _ = super::unpack::remove_all(&layout.updates().join(version.to_string()));
}

/// The programs' suffix on `platform`.
pub fn exe(platform: Platform) -> &'static str {
    if platform == Platform::WindowsX64 {
        ".exe"
    } else {
        ""
    }
}

/// Unpacks `archive` (the downloaded file of `offer`) into `versions/<version>/` and checks it (§3 steps 7–8).
pub fn prepare(
    layout: &Layout,
    offer: &Offer,
    archive: &Path,
    team: &Team,
    checks: &dyn SystemCheck,
    limits: Limits,
) -> Result<Prepared, PrepareError> {
    let format = offer.platform.format();
    let top = unpack::top_folder(offer.file(), format).ok_or(PrepareError::NotThisArchive)?;
    if offer.platform.archive_name(&offer.statement.version) != offer.file() {
        return Err(PrepareError::NotThisArchive);
    }
    let dir = layout.versions().join(offer.version.to_string());
    let exe = exe(offer.platform);
    unpack::unpack(archive, format, top, &dir, exe, limits).map_err(PrepareError::Unpack)?;
    let checked = check(&dir.join("bin"), &offer.version, exe, team, checks)
        .map_err(PrepareError::Check)
        .and_then(|()| {
            fs::write(
                dir.join("bin").join(VERSION_MARKER),
                format!("{}\n", offer.version),
            )
            .map_err(|e| PrepareError::Write(e.kind()))
        });
    if checked.is_err() {
        let _ = remove_all(&dir);
    }
    checked.map(|()| Prepared {
        version: offer.version.clone(),
        dir,
    })
}

/// Step 8 on the unpacked `bin`.
fn check(
    bin: &Path,
    version: &Version,
    exe: &str,
    team: &Team,
    checks: &dyn SystemCheck,
) -> Result<(), CheckFailed> {
    // The signatures first: nothing of the archive runs before they hold.
    match team {
        Team::NotNeeded => {}
        Team::None => return Err(CheckFailed::NotSigned),
        Team::Of(team) => {
            for file in code_files(bin) {
                checks
                    .signature(&file, team)
                    .map_err(|why| CheckFailed::Signature {
                        file: file
                            .strip_prefix(bin)
                            .unwrap_or(&file)
                            .display()
                            .to_string(),
                        why,
                    })?;
            }
        }
    }
    for program in ["devtabd", "devtab"] {
        let path = bin.join(format!("{program}{exe}"));
        let expected = format!("{program} {version}");
        let said = checks
            .version_line(&path)
            .unwrap_or_else(|why| format!("(not run: {why})"));
        if said != expected {
            return Err(CheckFailed::Version {
                program: program.to_owned(),
                said,
            });
        }
    }
    Ok(())
}

/// Every file under `dir` (not through links) that can run: a Mach-O, or any file marked executable — a script in a
/// program's place is no Mach-O, and `codesign` refuses it. In a stable order.
pub fn code_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() && (is_mach_o(&entry.path()) || is_executable(&entry)) {
                found.push(entry.path());
            }
        }
    }
    found.sort();
    found
}

/// Whether the file starts as a Mach-O does (thin, either byte order, or universal).
fn is_mach_o(path: &Path) -> bool {
    let mut head = [0u8; 4];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && matches!(
            u32::from_be_bytes(head),
            0xFEED_FACE | 0xFEED_FACF | 0xCEFA_EDFE | 0xCFFA_EDFE | 0xCAFE_BABE | 0xBEBA_FECA
        )
}

/// Whether the file is marked executable (Unix: any execute bit).
#[cfg(unix)]
fn is_executable(entry: &fs::DirEntry) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    // A file whose mode cannot be read is held to the signature too.
    entry
        .metadata()
        .map_or(true, |meta| meta.permissions().mode() & 0o111 != 0)
}

/// Windows has no such mark, and no team to hold a program to.
#[cfg(not(unix))]
fn is_executable(_entry: &fs::DirEntry) -> bool {
    false
}

#[cfg(test)]
mod tests;
