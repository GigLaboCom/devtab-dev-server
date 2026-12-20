//! The Recycle Bin: Windows' Trash (`sys::Trash`). An item goes there the way Explorer sends it — the shell's
//! `IFileOperation` with `FOF_ALLOWUNDO` and `FOFX_RECYCLEONDELETE` — or nothing happens: the companion never
//! deletes for good (S9).
//!
//! The shell deletes for good what its Recycle Bin cannot take. With a window it would ask first; the supervisor has
//! none, and without a window (`FOF_NO_UI`, which answers "yes" to every question) the shell does not ask — while
//! `FOF_WANTNUKEWARNING` would make it wait forever on a dialog nobody sees (tried: the move hangs). So the operation
//! carries a progress sink whose `PreDeleteItem` — called before an item is touched — stops the whole operation
//! (`E_ABORT`, nothing deleted) when the item would not go to the bin:
//!
//! - it comes without `TSF_DELETE_RECYCLE_IF_POSSIBLE`: a network share, a drive made by `subst`, a removable drive,
//!   a volume whose bin is turned off — and each item of a folder the shell gave up recycling whole. Electron's
//!   `shell.trashItem` refuses only this way;
//! - it is larger than its volume's bin: the shell still sets the flag, then deletes such an item for good (tried on
//!   Windows 10 22H2: a bin of 3 MiB took a file of 3 MiB and deleted one of 3 MiB and a byte, with the flag set). The
//!   bin's size is the person's setting the shell keeps per volume (`BitBucket\Volume\{volume}\MaxCapacity`, in MiB;
//!   the shell writes it before it calls the sink), at most the share of the volume a policy allows
//!   (`RecycleBinSize`, percent); its "turned off" is `NukeOnDelete` or the policy `NoRecycleFiles`. A setting that
//!   cannot be read is a refusal too.
//!
//! COM is set up on a thread of the move's own (a single-threaded apartment, as `IFileOperation` requires), so the
//! supervisor's threads are never put into an apartment.

use super::super::{Trash, TrashError};
use super::{volume_root, wide};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NO_UI, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation,
    IFileOperation, IFileOperationProgressSink, IShellItem, SHCreateItemFromParsingName,
};
use windows_core::PCWSTR;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW,
};

/// The person's Recycle Bin.
pub struct RecycleBin;

impl Trash for RecycleBin {
    fn trash(&self, path: &Path) -> Result<(), TrashError> {
        let path = path.to_path_buf();
        std::thread::Builder::new()
            .name("recycle-bin".into())
            .spawn(move || recycle(&path))
            .map_err(|_| TrashError::Unavailable)?
            .join()
            .unwrap_or(Err(TrashError::Unavailable))
    }
}

/// The Recycle Bin, for `sys::trash`: Windows always has one per fixed volume; what one cannot take is refused per
/// item.
pub fn recycle_bin() -> Arc<dyn Trash> {
    Arc::new(RecycleBin)
}

/// Why the sink stopped the operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// The shell would not recycle it (no `TSF_DELETE_RECYCLE_IF_POSSIBLE`).
    NotRecyclable,
    /// The volume's bin is turned off.
    TurnedOff,
    /// Larger than the volume's bin.
    TooLarge,
    /// The bin's settings or the item's size could not be read.
    Unknown,
}

impl Refusal {
    fn as_str(self) -> &'static str {
        match self {
            Self::NotRecyclable => {
                "the shell would not recycle it (a network share, a subst or removable drive)"
            }
            Self::TurnedOff => "the Recycle Bin of its volume is turned off",
            Self::TooLarge => "it is larger than the Recycle Bin of its volume",
            Self::Unknown => "the Recycle Bin's settings of its volume could not be read",
        }
    }
}

/// What the sink saw.
#[derive(Default)]
struct Seen {
    refused: Mutex<Option<Refusal>>,
    /// An item went to the bin (`PostDeleteItem` named its new place there).
    recycled: AtomicBool,
}

/// The progress sink, in a module of its own: the code of the `implement` macro trips two pedantic lints
/// (`#[inline(always)]` on its conversions, a reference cast to a pointer), allowed here only.
#[allow(clippy::inline_always, clippy::ref_as_ptr)]
mod sink {
    use super::{Ordering, Refusal, Seen, bin_takes};
    use std::path::PathBuf;
    use std::sync::Arc;
    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::UI::Shell::{
        IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
        TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows_core::{HRESULT, PCWSTR, Ref, implement};

    /// The progress sink of one operation on `path`: lets an item go only to the Recycle Bin.
    #[implement(IFileOperationProgressSink)]
    pub(super) struct OnlyToTheBin {
        pub(super) path: PathBuf,
        pub(super) seen: Arc<Seen>,
    }

    impl IFileOperationProgressSink_Impl for OnlyToTheBin_Impl {
        fn PreDeleteItem(&self, flags: u32, _item: Ref<IShellItem>) -> windows_core::Result<()> {
            let refusal = if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0.cast_unsigned() == 0 {
                Some(Refusal::NotRecyclable)
            } else {
                bin_takes(&self.path).err()
            };
            if let Some(refusal) = refusal {
                if let Ok(mut seen) = self.seen.refused.lock() {
                    seen.get_or_insert(refusal);
                }
                return Err(E_ABORT.into());
            }
            Ok(())
        }

        fn PostDeleteItem(
            &self,
            _flags: u32,
            _item: Ref<IShellItem>,
            result: HRESULT,
            in_bin: Ref<IShellItem>,
        ) -> windows_core::Result<()> {
            if result.is_ok() && !in_bin.is_null() {
                self.seen.recycled.store(true, Ordering::SeqCst);
            }
            Ok(())
        }

        // The rest of the interface: nothing to do.
        fn StartOperations(&self) -> windows_core::Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _result: HRESULT) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreRenameItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostRenameItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows_core::Result<()> {
            Ok(())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> windows_core::Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> windows_core::Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> windows_core::Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> windows_core::Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> windows_core::Result<()> {
            Ok(())
        }
    }
}

use sink::OnlyToTheBin;

// ---------------------------------------------------------------------------------------------------------------
// The bin's settings and the item's size.

/// The shell's settings of the bins, per volume, for this person.
const VOLUMES: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";
/// Where the policies of Explorer are, for this person (`HKEY_CURRENT_USER`) or the machine.
const POLICIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

/// A `REG_DWORD` value.
fn dword(root: HKEY, key: &str, value: &str) -> Option<u32> {
    let (key, value) = (wide(OsStr::new(key)), wide(OsStr::new(value)));
    let mut data = 0u32;
    let mut size = u32::try_from(size_of::<u32>()).ok()?;
    // SAFETY: NUL-terminated names; `data` is writable for `size` bytes, the size of the only type asked for.
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut data).cast(),
            &raw mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

/// The volume's name in the shell's settings: `{…}` of `\\?\Volume{…}\`, from the root of the volume holding `path`.
fn volume_guid(root: &[u16]) -> Option<String> {
    let mut name = [0u16; 64];
    let len = u32::try_from(name.len()).ok()?;
    // SAFETY: `root` is NUL-terminated (`volume_root`) and ends with a backslash; `name` is writable for `len`.
    if unsafe { GetVolumeNameForVolumeMountPointW(root.as_ptr(), name.as_mut_ptr(), len) } == 0 {
        return None;
    }
    let end = name.iter().position(|&c| c == 0)?;
    let text = String::from_utf16(&name[..end]).ok()?;
    let guid = text.strip_prefix(r"\\?\Volume")?.strip_suffix('\\')?;
    (guid.starts_with('{') && guid.ends_with('}')).then(|| guid.to_owned())
}

/// The bytes of the volume this person may use (its quota), from its root.
fn volume_bytes(root: &[u16]) -> Option<u64> {
    let mut total = 0u64;
    // SAFETY: `root` is NUL-terminated; only the total is asked for.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            root.as_ptr(),
            std::ptr::null_mut(),
            &raw mut total,
            std::ptr::null_mut(),
        )
    } != 0;
    ok.then_some(total)
}

/// A volume's bin, as the shell will treat an item on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bin {
    turned_off: bool,
    /// The largest item it takes, in bytes.
    capacity: u64,
}

impl Bin {
    /// The bin of the volume holding `path`; `None` when its settings cannot be read.
    fn of(path: &Path) -> Option<Self> {
        let root = volume_root(path).ok()?;
        let key = format!(r"{VOLUMES}\{}", volume_guid(&root)?);
        let mut capacity = u64::from(dword(HKEY_CURRENT_USER, &key, "MaxCapacity")?) << 20;
        let mut turned_off = dword(HKEY_CURRENT_USER, &key, "NukeOnDelete").is_some_and(|v| v != 0);
        for root_key in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            turned_off |= dword(root_key, POLICIES, "NoRecycleFiles").is_some_and(|v| v != 0);
            if let Some(percent) = dword(root_key, POLICIES, "RecycleBinSize") {
                capacity = capacity.min(volume_bytes(&root)? / 100 * u64::from(percent.min(100)));
            }
        }
        Some(Self {
            turned_off,
            capacity,
        })
    }

    /// Whether it takes an item of `size` bytes (`None`: not known).
    fn takes(self, size: Option<u64>) -> Result<(), Refusal> {
        if self.turned_off {
            return Err(Refusal::TurnedOff);
        }
        match size {
            None => Err(Refusal::Unknown),
            Some(size) if size > self.capacity => Err(Refusal::TooLarge),
            Some(_) => Ok(()),
        }
    }
}

/// The size the shell counts for an item: a file's length, or the sum of the files' lengths in a folder (symlinks and
/// junctions are not followed, they hold nothing). It stops counting once past `limit`; `None` when an entry cannot
/// be read.
fn size_up_to(path: &Path, limit: u64) -> Option<u64> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_dir() {
        return Some(meta.len());
    }
    let mut total = 0u64;
    let mut folders = vec![path.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).ok()? {
            let entry = entry.ok()?;
            let kind = entry.file_type().ok()?;
            if kind.is_dir() {
                folders.push(entry.path());
            } else if !kind.is_symlink() {
                total = total.saturating_add(entry.metadata().ok()?.len());
                if total > limit {
                    return Some(total);
                }
            }
        }
    }
    Some(total)
}

/// Whether the bin of the volume holding `path` takes it whole.
fn bin_takes(path: &Path) -> Result<(), Refusal> {
    let bin = Bin::of(path).ok_or(Refusal::Unknown)?;
    bin.takes(size_up_to(path, bin.capacity))
}

// ---------------------------------------------------------------------------------------------------------------
// The move.

/// COM on this thread, as a single-threaded apartment, until dropped.
struct Apartment;

impl Apartment {
    fn enter() -> Option<Self> {
        // SAFETY: plain call on this thread, which nothing else has put into an apartment (a thread of its own).
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        hr.is_ok().then_some(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful `CoInitializeEx` of `enter`, on the same thread, after every interface of
        // the move is released (`move_to_bin` has returned).
        unsafe { CoUninitialize() };
    }
}

/// Whether a shell error says the item is not there.
fn not_there(e: &windows_core::Error) -> bool {
    e.code() == ERROR_FILE_NOT_FOUND.to_hresult() || e.code() == ERROR_PATH_NOT_FOUND.to_hresult()
}

/// The path as the shell parses it: the companion's paths are canonical without the `\\?\` prefix, which the shell
/// does not take; such a path, or a relative one, is refused.
fn parsing_name(path: &Path) -> Option<Vec<u16>> {
    let text = path.to_str()?;
    if !path.is_absolute()
        || text.starts_with(r"\\?\")
        || text.starts_with(r"\\.\")
        || text.contains('\0')
    {
        return None;
    }
    Some(wide(path.as_os_str()))
}

/// Moves `path` to the Recycle Bin on this thread, or nothing.
fn recycle(path: &Path) -> Result<(), TrashError> {
    let name = parsing_name(path).ok_or(TrashError::Unavailable)?;
    if std::fs::symlink_metadata(path).is_err() {
        return Err(TrashError::Gone);
    }
    let _apartment = Apartment::enter().ok_or(TrashError::Unavailable)?;
    let seen = Arc::new(Seen::default());
    let outcome = move_to_bin(path, &name, &seen);
    if let Some(refusal) = seen.refused.lock().ok().and_then(|r| *r) {
        tracing::info!(
            "not moved to the Recycle Bin, nothing deleted: {}",
            refusal.as_str()
        );
        return Err(TrashError::Unavailable);
    }
    match outcome {
        Ok(true) => {
            if !seen.recycled.load(Ordering::SeqCst) {
                tracing::warn!(
                    "the shell moved an item without naming its place in the Recycle Bin"
                );
            }
            Ok(())
        }
        Ok(false) => Err(gone_or_unavailable(path)),
        Err(e) if not_there(&e) => Err(TrashError::Gone),
        Err(e) => {
            tracing::info!("the Recycle Bin refused an item: {e}");
            Err(gone_or_unavailable(path))
        }
    }
}

/// After a failed move: `Gone` when the path vanished meanwhile, otherwise `Unavailable`.
fn gone_or_unavailable(path: &Path) -> TrashError {
    if std::fs::symlink_metadata(path).is_ok() {
        TrashError::Unavailable
    } else {
        TrashError::Gone
    }
}

/// The shell's operation on the one item: true when it ran to the end and none was aborted. (A refusal of the sink
/// comes back as the error `E_ABORT` of `PerformOperations`; `GetAnyOperationsAborted` stays false then.)
fn move_to_bin(path: &Path, name: &[u16], seen: &Arc<Seen>) -> windows_core::Result<bool> {
    // SAFETY: COM is set up on this thread (`Apartment`); the class is the shell's in-process `FileOperation`.
    let operation: IFileOperation =
        unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER) }?;
    // SAFETY: an interface just created on this thread.
    unsafe {
        operation
            .SetOperationFlags(FOF_ALLOWUNDO | FOF_NO_UI | FOFX_EARLYFAILURE | FOFX_RECYCLEONDELETE)
    }?;
    // SAFETY: `name` is a NUL-terminated wide string alive for the call.
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None) }?;
    let sink: IFileOperationProgressSink = OnlyToTheBin {
        path: path.to_path_buf(),
        seen: Arc::clone(seen),
    }
    .into();
    // SAFETY: the operation and the sink are interfaces of this thread; the sink is told about every item.
    let cookie = unsafe { operation.Advise(&sink) }?;
    // SAFETY: as above; the one item is all that is queued.
    let performed = unsafe { operation.DeleteItem(&item, None) }.and_then(|()| {
        // SAFETY: as above.
        unsafe { operation.PerformOperations() }
    });
    // SAFETY: as above.
    let aborted = unsafe { operation.GetAnyOperationsAborted() }.map(windows_core::BOOL::as_bool);
    // SAFETY: the cookie `Advise` returned.
    let _ = unsafe { operation.Unadvise(cookie) };
    performed?;
    Ok(!aborted.unwrap_or(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A folder of the test in the temporary folder (canonical, as the companion's paths are), removed when dropped.
    struct Folder(PathBuf);

    impl Folder {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("devtabd-recycle-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(devtab_companion_api::platform::canonicalize(&dir).unwrap())
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Where an item went in its volume's Recycle Bin, read from the bin's own files: `$Recycle.Bin\<SID>\$I…`
    /// records the original path, `$R…` with the same suffix is the item.
    fn in_bin(original: &Path) -> Option<(PathBuf, PathBuf)> {
        let root = volume_root(original).ok()?;
        let root = PathBuf::from(String::from_utf16_lossy(
            &root[..root.iter().position(|&c| c == 0)?],
        ));
        let bin = root
            .join("$Recycle.Bin")
            .join(&super::super::my_facts()?.user);
        let want = original.to_str()?.to_lowercase();
        std::fs::read_dir(&bin)
            .ok()?
            .filter_map(Result::ok)
            .find_map(|entry| {
                let name = entry.file_name();
                let suffix = name.to_str()?.strip_prefix("$I")?.to_owned();
                let info = std::fs::read(entry.path()).ok()?;
                (original_path(&info)?.to_lowercase() == want)
                    .then(|| (entry.path(), bin.join(format!("$R{suffix}"))))
            })
    }

    /// Takes the item of `original` out of the bin again (the test's own items only), if it is there.
    fn take_out(original: &Path) {
        if let Some((record, item)) = in_bin(original) {
            let _ = std::fs::remove_dir_all(&item);
            let _ = std::fs::remove_file(&item);
            let _ = std::fs::remove_file(record);
        }
    }

    /// The original path an `$I…` file records: version 2 (Windows 10 and later) has its length in characters at 24
    /// and the path at 28; version 1 (Vista to 8.1) 260 characters at 24.
    fn original_path(info: &[u8]) -> Option<String> {
        let version = u64::from_le_bytes(info.get(..8)?.try_into().ok()?);
        let (start, chars) = match version {
            2 => (
                28,
                usize::try_from(u32::from_le_bytes(info.get(24..28)?.try_into().ok()?)).ok()?,
            ),
            1 => (24, 260),
            _ => return None,
        };
        let units: Vec<u16> = info
            .get(start..start + chars * 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .take_while(|&c| c != 0)
            .collect();
        String::from_utf16(&units).ok()
    }

    #[test]
    fn a_record_of_the_bin_names_the_original_path_in_both_versions() {
        let path: Vec<u8> = "D:\\a\\b.txt\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let mut v2 = [2u64.to_le_bytes(), 7u64.to_le_bytes(), 0u64.to_le_bytes()].concat();
        v2.extend_from_slice(&11u32.to_le_bytes());
        v2.extend_from_slice(&path);
        assert_eq!(original_path(&v2).as_deref(), Some(r"D:\a\b.txt"));
        let mut v1 = [1u64.to_le_bytes(), 7u64.to_le_bytes(), 0u64.to_le_bytes()].concat();
        v1.extend_from_slice(&path);
        v1.resize(24 + 520, 0);
        assert_eq!(original_path(&v1).as_deref(), Some(r"D:\a\b.txt"));
        assert_eq!(original_path(&[3, 0, 0, 0, 0, 0, 0, 0]), None);
    }

    #[test]
    fn a_file_and_a_folder_go_to_the_recycle_bin_and_are_found_there() {
        let dir = Folder::new("both");
        let file = dir.0.join("recycled.txt");
        std::fs::write(&file, "to the Recycle Bin\n").unwrap();
        let folder = dir.0.join("recycled-folder");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("inner.txt"), "inside\n").unwrap();

        RecycleBin.trash(&file).unwrap();
        assert!(!file.exists());
        let (_, item) = in_bin(&file).expect("the file is in the Recycle Bin");
        assert_eq!(
            std::fs::read_to_string(&item).unwrap(),
            "to the Recycle Bin\n"
        );
        take_out(&file);

        RecycleBin.trash(&folder).unwrap();
        assert!(!folder.exists());
        let (_, item) = in_bin(&folder).expect("the folder is in the Recycle Bin");
        assert_eq!(
            std::fs::read_to_string(item.join("inner.txt")).unwrap(),
            "inside\n"
        );
        take_out(&folder);
        assert!(in_bin(&file).is_none() && in_bin(&folder).is_none());
    }

    /// A drive letter made with `subst` (`DefineDosDeviceW`, no administrator needed) for the test's folder, removed
    /// when dropped. The shell recycles nothing on such a drive: it would delete for good.
    struct Subst(Vec<u16>, Vec<u16>);

    impl Subst {
        fn new(target: &Path) -> Self {
            use windows_sys::Win32::Storage::FileSystem::{DefineDosDeviceW, GetLogicalDrives};
            // SAFETY: plain call.
            let used = unsafe { GetLogicalDrives() };
            // Not Z: to the tests of `terminal::path_worker`, in this process too, it is no drive of this computer.
            let letter = (b'M'..=b'Y')
                .rev()
                .find(|l| used & (1 << (l - b'A')) == 0)
                .expect("a free drive letter");
            let device = wide(OsStr::new(&format!("{}:", char::from(letter))));
            let target = wide(target.as_os_str());
            // SAFETY: NUL-terminated names.
            assert_ne!(
                unsafe { DefineDosDeviceW(0, device.as_ptr(), target.as_ptr()) },
                0
            );
            Self(device, target)
        }

        fn path(&self, rel: &str) -> PathBuf {
            let device = String::from_utf16_lossy(&self.0[..2]);
            PathBuf::from(format!(r"{device}\{rel}"))
        }
    }

    impl Drop for Subst {
        fn drop(&mut self) {
            use windows_sys::Win32::Storage::FileSystem::{
                DDD_EXACT_MATCH_ON_REMOVE, DDD_REMOVE_DEFINITION, DefineDosDeviceW,
            };
            // SAFETY: the names the drive was made with.
            unsafe {
                DefineDosDeviceW(
                    DDD_REMOVE_DEFINITION | DDD_EXACT_MATCH_ON_REMOVE,
                    self.0.as_ptr(),
                    self.1.as_ptr(),
                )
            };
        }
    }

    #[test]
    fn what_the_bin_cannot_take_is_refused_and_nothing_is_deleted() {
        let dir = Folder::new("refused");
        std::fs::write(dir.0.join("kept.txt"), "kept\n").unwrap();
        std::fs::create_dir(dir.0.join("kept-folder")).unwrap();
        std::fs::write(dir.0.join("kept-folder").join("a.txt"), "a\n").unwrap();
        std::fs::write(dir.0.join("kept-folder").join("b.txt"), "b\n").unwrap();
        let drive = Subst::new(&dir.0);
        assert!(drive.path("kept.txt").exists());
        for rel in ["kept.txt", "kept-folder"] {
            assert_eq!(
                RecycleBin.trash(&drive.path(rel)),
                Err(TrashError::Unavailable),
                "{rel}"
            );
        }
        drop(drive);
        assert_eq!(
            std::fs::read_to_string(dir.0.join("kept.txt")).unwrap(),
            "kept\n"
        );
        for name in ["a.txt", "b.txt"] {
            assert!(dir.0.join("kept-folder").join(name).exists(), "{name}");
        }
    }

    #[test]
    fn a_file_larger_than_its_bin_is_refused_and_stays() {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::System::IO::DeviceIoControl;
        /// `FSCTL_SET_SPARSE`: the file's zeros take no room on the disk.
        const FSCTL_SET_SPARSE: u32 = 0x0009_00c4;
        let dir = Folder::new("large");
        // The shell writes the bin's settings of a volume when it first uses that bin: one small item first.
        let small = dir.0.join("small.txt");
        std::fs::write(&small, "x").unwrap();
        RecycleBin.trash(&small).unwrap();
        take_out(&small);
        let bin = Bin::of(&dir.0).expect("the bin's settings of the temporary folder's volume");
        assert!(!bin.turned_off && bin.capacity > 0, "{bin:?}");
        let large = dir.0.join("large.bin");
        let file = std::fs::File::create(&large).unwrap();
        let mut returned = 0u32;
        // SAFETY: an open file handle; the control code takes no buffers.
        let sparse = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &raw mut returned,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(
            sparse, 0,
            "the temporary folder's volume makes sparse files (NTFS)"
        );
        file.set_len(bin.capacity + 1).unwrap();
        drop(file);
        // Refused for its size: the shell would recycle a file of the bin's size, and delete this one for good.
        assert_eq!(bin_takes(&large), Err(Refusal::TooLarge));
        assert_eq!(RecycleBin.trash(&large), Err(TrashError::Unavailable));
        assert_eq!(std::fs::metadata(&large).unwrap().len(), bin.capacity + 1);
        take_out(&large);
    }

    #[test]
    fn the_size_of_a_folder_is_its_files_and_counting_stops_past_the_limit() {
        let dir = Folder::new("size");
        std::fs::create_dir_all(dir.0.join("a/b")).unwrap();
        std::fs::write(dir.0.join("one"), [0u8; 10]).unwrap();
        std::fs::write(dir.0.join("a/two"), [0u8; 20]).unwrap();
        std::fs::write(dir.0.join("a/b/three"), [0u8; 30]).unwrap();
        assert_eq!(size_up_to(&dir.0, u64::MAX), Some(60));
        assert_eq!(size_up_to(&dir.0.join("a/two"), u64::MAX), Some(20));
        assert!(size_up_to(&dir.0, 15).is_some_and(|n| n > 15 && n <= 60));
        assert_eq!(size_up_to(&dir.0.join("missing"), u64::MAX), None);
        let bin = Bin {
            turned_off: false,
            capacity: 60,
        };
        assert_eq!(bin.takes(Some(60)), Ok(()));
        assert_eq!(bin.takes(Some(61)), Err(Refusal::TooLarge));
        assert_eq!(bin.takes(None), Err(Refusal::Unknown));
        let off = Bin {
            turned_off: true,
            ..bin
        };
        assert_eq!(off.takes(Some(1)), Err(Refusal::TurnedOff));
    }

    #[test]
    fn a_missing_path_is_gone_and_a_device_path_is_refused() {
        let dir = Folder::new("missing");
        assert_eq!(
            RecycleBin.trash(&dir.0.join("missing.txt")),
            Err(TrashError::Gone)
        );
        std::fs::write(dir.0.join("here.txt"), "x").unwrap();
        let verbatim = PathBuf::from(format!(r"\\?\{}", dir.0.join("here.txt").display()));
        assert_eq!(RecycleBin.trash(&verbatim), Err(TrashError::Unavailable));
        assert_eq!(
            RecycleBin.trash(Path::new("here.txt")),
            Err(TrashError::Unavailable)
        );
        assert!(dir.0.join("here.txt").exists());
    }
}
