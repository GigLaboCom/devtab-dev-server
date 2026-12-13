//! The swap of `bin` (spec §4.1 step 4, §4.2, §4.3), and the way back.
//!
//! Every prepared `versions/<version>/bin` carries a marker, `.devtab-version`, holding its version: which folder is
//! live is read from `bin`'s marker, so whoever comes next knows whether a swap happened.
//!
//! - [`Mode::Exchange`] (macOS, Linux): the new `versions/<v>/bin` and `bin` exchanged in one step, then the old one
//!   (now at `versions/<v>/bin`) renamed to `bin.previous`, which a former `bin.previous` gave way to. `bin` is always
//!   a working folder: before the exchange the old one, after it the new one.
//! - [`Mode::Link`] (a file system without the exchange): `bin` becomes a symbolic link to `versions/<v>/bin`, switched
//!   by renaming a new link over it (one step); `bin.previous` is a link to the version before. Turning a real `bin`
//!   into the link takes two renames — the old folder to `versions/<old>/bin`, the new link to `bin` — and between
//!   them, for two system calls, there is no `bin`: the one moment the tree is without one (the report says so).
//! - [`Mode::Files`] (Windows, where a running program can be renamed but not replaced, and a folder holding one not
//!   renamed at all): `bin` is copied to `bin.previous`, then each entry of the new `bin` takes its place — the old one
//!   renamed aside to `<name>.old-<version>` first —, the marker last. The renamed-aside programs that still run are
//!   removed when they no longer do ([`tidy`]).
//!
//! A test stops the swap at its named points ([`Stop`]) to stand for a helper that dies there.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use devtab_companion_api::layout::Layout;
use serde::{Deserialize, Serialize};

use super::job::{Job, Step};
use super::sys;
use super::unpack::remove_all;
use crate::Version;

/// The marker of a prepared `bin`: its version.
pub const VERSION_MARKER: &str = ".devtab-version";

/// How `bin` is swapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Exchange,
    Link,
    Files,
}

/// The file system's operations a swap needs beyond renaming: the seam a test fills to stand for a file system
/// without the exchange.
pub trait Folders {
    fn exchange(&self, a: &Path, b: &Path) -> Result<(), sys::Exchange>;
    fn symlink(&self, target: &Path, link: &Path) -> io::Result<()>;
}

/// The system's.
pub struct System;

impl Folders for System {
    fn exchange(&self, a: &Path, b: &Path) -> Result<(), sys::Exchange> {
        sys::exchange(a, b)
    }

    fn symlink(&self, target: &Path, link: &Path) -> io::Result<()> {
        sys::symlink(target, link)
    }
}

/// A named point of a swap; a test's [`Stop`] ends the swap there.
pub type Point = &'static str;

/// Asked at each named point: `true` ends the swap there, as if the helper died.
pub type Stop<'a> = &'a mut dyn FnMut(Point) -> bool;

/// Why a swap did not finish.
#[derive(Debug)]
pub enum SwapError {
    /// `versions/<version>/bin` is not there, or is not that version's.
    NotPrepared,
    /// A step failed; `step` names it.
    Io { step: Point, error: io::Error },
    /// A test stopped it at this point.
    Stopped(Point),
}

impl std::fmt::Display for SwapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SwapError::NotPrepared => f.write_str("the new version is not prepared"),
            SwapError::Io { step, error } => write!(f, "{step}: {error}"),
            SwapError::Stopped(point) => write!(f, "stopped at {point}"),
        }
    }
}

impl std::error::Error for SwapError {}

fn io(step: Point) -> impl Fn(io::Error) -> SwapError {
    move |error| SwapError::Io { step, error }
}

fn at(stop: &mut dyn FnMut(Point) -> bool, point: Point) -> Result<(), SwapError> {
    if stop(point) {
        Err(SwapError::Stopped(point))
    } else {
        Ok(())
    }
}

/// `versions/<version>/bin`.
pub fn prepared_bin(layout: &Layout, version: &Version) -> PathBuf {
    layout.versions().join(version.to_string()).join("bin")
}

/// The version a `bin`-like folder's marker names (through a link).
pub fn marker(dir: &Path) -> Option<String> {
    fs::read_to_string(dir.join(VERSION_MARKER))
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// The version in `bin` now, as its marker says (none: an installation no update made yet).
pub fn live_version(layout: &Layout) -> Option<String> {
    marker(&layout.bin())
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

fn bin_next(layout: &Layout) -> PathBuf {
    layout.root.join("bin.next")
}

/// The link's text for `versions/<version>/bin`, relative to the state folder.
fn link_to(version: &Version) -> PathBuf {
    Path::new("versions").join(version.to_string()).join("bin")
}

/// Swaps the prepared `versions/<job.version>/bin` into `bin`, in `mode`, writing the job's step and mode as it goes.
pub fn swap_in(
    layout: &Layout,
    job: &mut Job,
    mode: Mode,
    folders: &dyn Folders,
    stop: Stop<'_>,
) -> Result<(), SwapError> {
    let new = prepared_bin(layout, &job.version);
    if marker(&new).as_deref() != Some(job.version.to_string().as_str()) {
        return Err(SwapError::NotPrepared);
    }
    job.mode = Some(mode);
    job.at(Step::Swapping, layout).map_err(io("job"))?;
    match mode {
        Mode::Files => files_in(layout, job, stop)?,
        Mode::Exchange | Mode::Link if is_link(&layout.bin()) => {
            link_switch(layout, job, folders, stop)?;
        }
        Mode::Exchange | Mode::Link => exchange_in(layout, job, folders, stop)?,
    }
    job.at(Step::Swapped, layout).map_err(io("job"))
}

fn exchange_in(
    layout: &Layout,
    job: &mut Job,
    folders: &dyn Folders,
    stop: Stop<'_>,
) -> Result<(), SwapError> {
    let (bin, previous, new) = (
        layout.bin(),
        layout.bin_previous(),
        prepared_bin(layout, &job.version),
    );
    remove_all(&previous).map_err(io("previous"))?;
    at(stop, "before-exchange")?;
    match folders.exchange(&new, &bin) {
        Ok(()) => {}
        Err(sys::Exchange::Unsupported) => return link_convert(layout, job, folders, stop),
        Err(sys::Exchange::Failed(error)) => {
            return Err(SwapError::Io {
                step: "exchange",
                error,
            });
        }
    }
    at(stop, "after-exchange")?;
    fs::rename(&new, &previous).map_err(io("previous"))
}

/// A real `bin` made a link (the file system has no exchange): the old folder to `versions/<from>/bin`, the link in
/// its place, `bin.previous` a link to the old one.
fn link_convert(
    layout: &Layout,
    job: &mut Job,
    folders: &dyn Folders,
    stop: Stop<'_>,
) -> Result<(), SwapError> {
    job.mode = Some(Mode::Link);
    job.write(layout).map_err(io("job"))?;
    let (bin, previous, next) = (layout.bin(), layout.bin_previous(), bin_next(layout));
    let old_slot = prepared_bin(layout, &job.from);
    remove_all(&old_slot).map_err(io("old-slot"))?;
    if let Some(parent) = old_slot.parent() {
        fs::create_dir_all(parent).map_err(io("old-slot"))?;
    }
    remove_all(&next).map_err(io("link"))?;
    folders
        .symlink(&link_to(&job.version), &next)
        .map_err(io("link"))?;
    fs::rename(&bin, &old_slot).map_err(io("old-slot"))?;
    at(stop, "link-window")?;
    fs::rename(&next, &bin).map_err(io("link"))?;
    at(stop, "after-link")?;
    remove_all(&previous).map_err(io("previous"))?;
    folders
        .symlink(&link_to(&job.from), &previous)
        .map_err(io("previous"))
}

/// `bin` already a link: a new link renamed over it, `bin.previous` the old one's target.
fn link_switch(
    layout: &Layout,
    job: &mut Job,
    folders: &dyn Folders,
    stop: Stop<'_>,
) -> Result<(), SwapError> {
    job.mode = Some(Mode::Link);
    job.write(layout).map_err(io("job"))?;
    let (bin, previous, next) = (layout.bin(), layout.bin_previous(), bin_next(layout));
    let old_target = fs::read_link(&bin).map_err(io("link"))?;
    remove_all(&next).map_err(io("link"))?;
    folders
        .symlink(&link_to(&job.version), &next)
        .map_err(io("link"))?;
    fs::rename(&next, &bin).map_err(io("link"))?;
    at(stop, "after-link")?;
    remove_all(&previous).map_err(io("previous"))?;
    folders
        .symlink(&old_target, &previous)
        .map_err(io("previous"))
}

/// The entries of `dir`, by name, the marker last.
fn entries(dir: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<_>>()?;
    names.sort_by_key(|name| (name == VERSION_MARKER, name.clone()));
    Ok(names)
}

fn aside(bin: &Path, name: &str, word: &str, version: &Version) -> PathBuf {
    bin.join(format!("{name}.{word}-{version}"))
}

/// Windows: `bin` copied to `bin.previous`, then each entry of the new `bin` in its place, the old one aside first.
fn files_in(layout: &Layout, job: &mut Job, stop: Stop<'_>) -> Result<(), SwapError> {
    let (bin, previous, new) = (
        layout.bin(),
        layout.bin_previous(),
        prepared_bin(layout, &job.version),
    );
    remove_all(&previous).map_err(io("previous"))?;
    copy_all(&bin, &previous).map_err(io("previous"))?;
    for name in entries(&new).map_err(io("entries"))? {
        let (target, source) = (bin.join(&name), new.join(&name));
        if fs::symlink_metadata(&target).is_ok() {
            let old = aside(&bin, &name, "old", &job.version);
            remove_all(&old).map_err(io("aside"))?;
            job.replaced.push(name.clone());
            job.write(layout).map_err(io("job"))?;
            fs::rename(&target, &old).map_err(io("aside"))?;
            at(stop, "after-aside")?;
        } else {
            job.added.push(name.clone());
            job.write(layout).map_err(io("job"))?;
        }
        fs::rename(&source, &target).map_err(io("place"))?;
        at(stop, "after-place")?;
    }
    Ok(())
}

/// Copies the folder `from` to `to` (links as links).
fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            sys::symlink(&fs::read_link(&source)?, &target)?;
        } else if kind.is_dir() {
            copy_all(&source, &target)?;
        } else {
            fs::copy(&source, &target)?;
        }
    }
    Ok(())
}

/// Swaps back what [`swap_in`] did for `job` (as far as it got): `bin` is the old version's again. Nothing to do when
/// it already is.
pub fn swap_back(layout: &Layout, job: &mut Job, folders: &dyn Folders) -> Result<(), SwapError> {
    job.at(Step::SwappingBack, layout).map_err(io("job"))?;
    match job.mode {
        None => Ok(()),
        Some(Mode::Files) => files_back(layout, job),
        Some(Mode::Exchange) => exchange_back(layout, job, folders),
        Some(Mode::Link) => link_back(layout, job, folders),
    }
}

fn exchange_back(layout: &Layout, job: &Job, folders: &dyn Folders) -> Result<(), SwapError> {
    let (bin, previous) = (layout.bin(), layout.bin_previous());
    let version = job.version.to_string();
    if marker(&bin).as_deref() != Some(version.as_str()) {
        return Ok(());
    }
    // Died between the exchange and the rename: the old folder is still at `versions/<v>/bin`.
    let new_slot = prepared_bin(layout, &job.version);
    let old = if previous.exists() {
        previous
    } else {
        new_slot
    };
    match folders.exchange(&old, &bin) {
        Ok(()) => remove_all(&old).map_err(io("failed")),
        Err(sys::Exchange::Unsupported) => {
            let failed = layout.root.join("bin.failed");
            remove_all(&failed).map_err(io("failed"))?;
            fs::rename(&bin, &failed).map_err(io("failed"))?;
            fs::rename(&old, &bin).map_err(io("back"))?;
            remove_all(&failed).map_err(io("failed"))
        }
        Err(sys::Exchange::Failed(error)) => Err(SwapError::Io {
            step: "back",
            error,
        }),
    }
}

fn link_back(layout: &Layout, job: &Job, folders: &dyn Folders) -> Result<(), SwapError> {
    let (bin, previous, next) = (layout.bin(), layout.bin_previous(), bin_next(layout));
    let old = link_to(&job.from);
    if fs::read_link(&bin).is_ok_and(|target| target == old) {
        let _ = remove_all(&next);
        return Ok(());
    }
    // The old version's folder is `versions/<from>/bin` (where the conversion moved it, or where a link pointed);
    // a `bin.previous` link names it otherwise.
    let target = if layout.root.join(&old).is_dir() {
        old
    } else {
        match fs::read_link(&previous) {
            Ok(target) if layout.root.join(&target).is_dir() => target,
            // The conversion did not move the old folder away: `bin` is still it.
            _ => {
                let _ = remove_all(&next);
                return Ok(());
            }
        }
    };
    remove_all(&next).map_err(io("link"))?;
    folders.symlink(&target, &next).map_err(io("link"))?;
    fs::rename(&next, &bin).map_err(io("link"))?;
    remove_all(&previous).map_err(io("previous"))
}

fn files_back(layout: &Layout, job: &Job) -> Result<(), SwapError> {
    let bin = layout.bin();
    let put_aside = |name: &str| -> Result<(), SwapError> {
        let current = bin.join(name);
        if fs::symlink_metadata(&current).is_ok() {
            let failed = aside(&bin, name, "failed", &job.version);
            let _ = remove_all(&failed);
            fs::rename(&current, &failed).map_err(io("failed"))?;
        }
        Ok(())
    };
    for name in &job.added {
        put_aside(name)?;
    }
    for name in job.replaced.iter().rev() {
        let old = aside(&bin, name, "old", &job.version);
        // No old one aside: the helper stopped before it renamed it, so `bin` still has it.
        if fs::symlink_metadata(&old).is_ok() {
            put_aside(name)?;
            fs::rename(&old, bin.join(name)).map_err(io("back"))?;
        }
    }
    Ok(())
}

/// Removes what earlier updates left once nothing needs it: in `bin`, the programs renamed aside (`*.old-<v>`,
/// `*.failed-<v>`; one that still runs is left for the next time); in `versions/` and `updates/`, every version below
/// the live one but the folder `bin.previous` links to, every unfinished `.part`, and every name that is not a
/// version. A version above the live one (prepared and waiting) and the live one's own documents stay. Errors are
/// left for the next time.
pub fn tidy(layout: &Layout) {
    let bin = layout.bin();
    if let Ok(entries) = fs::read_dir(&bin) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if leftover(&name) {
                let _ = remove_all(&entry.path());
            }
        }
    }
    let live = live_version(layout).and_then(|v| Version::parse(&v).ok());
    let linked: Vec<String> = [layout.bin(), layout.bin_previous()]
        .iter()
        .filter_map(|link| fs::read_link(link).ok())
        .filter_map(|target| {
            target
                .components()
                .nth(1)
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
        })
        .collect();
    for folder in [layout.versions(), layout.updates()] {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let keep = linked.contains(&name)
                || Version::parse(&name).is_ok_and(|v| live.as_ref().is_none_or(|live| &v >= live));
            if !keep {
                let _ = remove_all(&entry.path());
            }
        }
    }
}

/// `<name>.old-<version>` or `<name>.failed-<version>`.
fn leftover(name: &str) -> bool {
    ["old", "failed"].iter().any(|word| {
        name.rsplit_once(&format!(".{word}-"))
            .is_some_and(|(head, version)| !head.is_empty() && Version::parse(version).is_ok())
    })
}

#[cfg(test)]
mod tests;
