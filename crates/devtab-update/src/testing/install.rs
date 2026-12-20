//! What a test of the installation needs: a temporary home with an installed `bin`, release archives in the layout
//! `script/package` makes (`.tar.gz`, and the deflated `.zip` of Windows) with hostile entries where a test wants
//! them, stand-in programs that say their version, and the seams of the helper — a clock that moves when the helper
//! pauses, a service manager and a supervisor that answer as the test says. Nothing here runs a system tool but the
//! stand-in programs (`#!/bin/sh` scripts), and only where a test runs them for real.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use devtab_companion_api::layout::Layout;
use sha2::{Digest as _, Sha256};

use super::TempDir;
use crate::check::Offer;
use crate::endpoints::SourceId;
use crate::install::apply::{Answer, Asked, Clock, Service, Supervisor};
use crate::install::job::{Job, Step};
use crate::install::prepare::SystemCheck;
use crate::install::swap::{self, VERSION_MARKER};
use crate::install::sys;
use crate::keys::PublicKey;
use crate::statement::Statement;
use crate::{CHANNEL, Platform, Version};

/// The platform whose archives this machine's tests install: Windows' layout (programs `.exe`, no link) on Windows,
/// Linux's elsewhere (which of the unix layouts does not matter to the installation).
pub const HERE: Platform = if cfg!(windows) {
    Platform::WindowsX64
} else {
    Platform::LinuxX64
};

/// The programs' suffix of [`HERE`].
pub fn exe() -> &'static str {
    crate::install::prepare::exe(HERE)
}

/// A stand-in program: a shell script that prints `<name> <version>`.
pub fn program(name: &str, version: &str) -> Vec<u8> {
    format!("#!/bin/sh\necho '{name} {version}'\n").into_bytes()
}

/// The version line a stand-in program prints, read from its file (what [`FakeChecks`] answers).
fn says(path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    text.split('\'')
        .nth(1)
        .map(str::to_owned)
        .ok_or_else(|| "not a stand-in program".to_owned())
}

/// One entry of a test archive, with its path inside the archive.
#[derive(Debug, Clone)]
pub enum Entry {
    Folder(String),
    File(String, Vec<u8>, bool),
    Link(String, String),
    /// A tar entry of this type byte (a device, a FIFO, a hard link…), or a zip entry it cannot express.
    Other(String, u8),
}

impl Entry {
    fn path(&self) -> &str {
        match self {
            Entry::Folder(p) | Entry::File(p, _, _) | Entry::Link(p, _) | Entry::Other(p, _) => p,
        }
    }
}

/// The archive `script/package` makes for `platform` and `version`, as entries.
pub fn release_entries(version: &str, platform: Platform) -> Vec<Entry> {
    let top = platform
        .archive_name(version)
        .trim_end_matches(&format!(".{}", platform.format().token()))
        .to_owned();
    let exe = crate::install::prepare::exe(platform);
    let mut entries = vec![
        Entry::Folder(format!("{top}/")),
        Entry::Folder(format!("{top}/bin/")),
    ];
    for name in ["devtabd", "devtab", "devtab-host", "devtab-open"] {
        entries.push(Entry::File(
            format!("{top}/bin/{name}{exe}"),
            program(name, version),
            true,
        ));
    }
    if platform == Platform::WindowsX64 {
        entries.push(Entry::File(
            format!("{top}/bin/devtab-git.exe"),
            program("devtab", version),
            true,
        ));
    } else {
        entries.push(Entry::Link(
            format!("{top}/bin/devtab-git"),
            "devtab".to_owned(),
        ));
    }
    entries.push(Entry::Folder(format!(
        "{top}/bin/licenses/openidea-server/"
    )));
    for name in ["LICENSE", "NOTICE", "THIRD_PARTY_LICENSES.md"] {
        entries.push(Entry::File(
            format!("{top}/bin/licenses/openidea-server/{name}"),
            b"licence".to_vec(),
            false,
        ));
    }
    for name in ["LICENSE.md", "README.md", "CHANGELOG.md"] {
        entries.push(Entry::File(
            format!("{top}/{name}"),
            b"text".to_vec(),
            false,
        ));
    }
    entries
}

/// The entries as a `.tar.gz`, names written as given (a hostile `../x` too).
pub fn tar_gz(entries: &[Entry]) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut builder = tar::Builder::new(encoder);
    for entry in entries {
        let mut header = tar::Header::new_ustar();
        let path = entry.path().as_bytes();
        header.as_old_mut().name[..path.len()].copy_from_slice(path);
        let data: &[u8] = match entry {
            Entry::Folder(_) => {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o755);
                &[]
            }
            Entry::File(_, bytes, executable) => {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(if *executable { 0o755 } else { 0o644 });
                bytes
            }
            Entry::Link(_, target) => {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_link_name(target).unwrap();
                header.set_mode(0o777);
                &[]
            }
            Entry::Other(_, kind) => {
                header.set_entry_type(tar::EntryType::new(*kind));
                header.set_mode(0o644);
                &[]
            }
        };
        header.set_size(u64::try_from(data.len()).unwrap());
        header.set_cksum();
        builder.append(&header, data).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

/// The entries as a deflated `.zip`, as Windows' archive is.
pub fn zip(entries: &[Entry]) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for entry in entries {
        match entry {
            Entry::Folder(path) => writer.add_directory(path.clone(), options).unwrap(),
            Entry::File(path, bytes, executable) => {
                let mode = if *executable { 0o755 } else { 0o644 };
                writer
                    .start_file(path.clone(), options.unix_permissions(mode))
                    .unwrap();
                writer.write_all(bytes).unwrap();
            }
            Entry::Link(path, target) => writer
                .add_symlink(path.clone(), target.clone(), options)
                .unwrap(),
            // A zip has no devices, FIFOs or hard links: nothing to write.
            Entry::Other(..) => {}
        }
    }
    writer.finish().unwrap().into_inner()
}

/// The archive of `entries` in `platform`'s format.
pub fn archive(entries: &[Entry], platform: Platform) -> Vec<u8> {
    match platform.format() {
        crate::Format::TarGz => tar_gz(entries),
        crate::Format::Zip => zip(entries),
    }
}

/// The offer of an archive whose bytes are `bytes`, as a check would make it.
pub fn offer_of(version: &str, platform: Platform, bytes: &[u8]) -> Offer {
    let file = platform.archive_name(version);
    let sha256: [u8; 32] = Sha256::digest(bytes)[..].try_into().unwrap();
    Offer {
        version: Version::parse(version).unwrap(),
        platform,
        statement: Statement {
            channel: CHANNEL.to_owned(),
            version: version.to_owned(),
            platform: platform.id().to_owned(),
            format: platform.format().token().to_owned(),
            file,
            size: u64::try_from(bytes.len()).unwrap(),
            sha256: crate::hex(&sha256),
        },
        sha256,
        key: PublicKey::new([7; 32]).id(),
        source: SourceId::Service,
        location: crate::Url::parse("https://releases.example/x").unwrap(),
        fell_over: None,
    }
}

/// A temporary home whose state folder holds an installed `bin`.
pub struct Home {
    _dir: TempDir,
    pub layout: Layout,
}

impl Home {
    /// A home with `version` installed in `bin` (with its marker when `marked`, as an earlier update leaves it).
    pub fn installed(label: &str, version: &str, marked: bool) -> Home {
        let dir = TempDir::new(label);
        let layout = Layout::for_home(dir.path());
        let bin = layout.bin();
        fs::create_dir_all(&bin).unwrap();
        let exe = exe();
        for name in ["devtabd", "devtab", "devtab-host", "devtab-open"] {
            write_program(&bin.join(format!("{name}{exe}")), &program(name, version));
        }
        // `devtab-git`: a link to `devtab` where the system makes one, a copy on Windows (as the archives have it).
        if sys::symlink(Path::new("devtab"), &bin.join("devtab-git")).is_err() {
            write_program(
                &bin.join(format!("devtab-git{exe}")),
                &program("devtab", version),
            );
        }
        if marked {
            fs::write(bin.join(VERSION_MARKER), format!("{version}\n")).unwrap();
        }
        Home { _dir: dir, layout }
    }

    /// `version` of `platform` downloaded to `updates/<version>/` and prepared in `versions/<version>/`, as
    /// [`crate::install::prepare::prepare`] leaves it; its offer.
    pub fn prepared(&self, version: &str, platform: Platform) -> Offer {
        let bytes = archive(&release_entries(version, platform), platform);
        let offer = offer_of(version, platform, &bytes);
        let archive = crate::download::place(&self.layout.root, &offer);
        fs::create_dir_all(archive.parent().unwrap()).unwrap();
        fs::write(&archive, &bytes).unwrap();
        crate::install::prepare::prepare(
            &self.layout,
            &offer,
            &archive,
            &crate::install::Team::NotNeeded,
            &FakeChecks::default(),
            crate::install::unpack::Limits::default(),
        )
        .expect("prepared");
        offer
    }

    /// The job of handing `offer` over from `from`, the supervisor `pid`, written.
    pub fn handed_over(&self, offer: &Offer, from: &str, pid: u32) -> Job {
        let job = Job {
            version: offer.version.clone(),
            from: Version::parse(from).unwrap(),
            file: offer.file().to_owned(),
            sha256: offer.statement.sha256.clone(),
            supervisor_pid: pid,
            step: Step::HandedOver,
            mode: None,
            replaced: Vec::new(),
            added: Vec::new(),
            refused: None,
        };
        job.write(&self.layout).unwrap();
        job
    }

    /// The version `bin` works as: what its `devtabd` and `devtab` say (both the same), through a link; `None` when
    /// there is no working `bin`.
    pub fn working(&self) -> Option<String> {
        let bin = self.layout.bin();
        let exe = exe();
        let daemon = says(&bin.join(format!("devtabd{exe}"))).ok()?;
        let cli = says(&bin.join(format!("devtab{exe}"))).ok()?;
        let version = daemon.strip_prefix("devtabd ")?.to_owned();
        (cli == format!("devtab {version}")).then_some(version)
    }

    /// The version `bin`'s marker says.
    pub fn live(&self) -> Option<String> {
        swap::live_version(&self.layout)
    }
}

fn write_program(path: &Path, bytes: &[u8]) {
    let mut file = devtab_companion_api::platform::with_mode(
        fs::OpenOptions::new().write(true).create_new(true),
        0o755,
    )
    .open(path)
    .unwrap();
    file.write_all(bytes).unwrap();
}

/// The system's checks, answered from the stand-in programs' files; signatures recorded, refused for the files named.
#[derive(Default)]
pub struct FakeChecks {
    pub signed: RefCell<Vec<(PathBuf, String)>>,
    /// The programs asked for their version, in order.
    pub ran: RefCell<Vec<PathBuf>>,
    pub unsigned: Vec<String>,
}

impl SystemCheck for FakeChecks {
    fn version_line(&self, program: &Path) -> Result<String, String> {
        self.ran.borrow_mut().push(program.to_path_buf());
        says(program)
    }

    fn signature(&self, file: &Path, team: &str) -> Result<(), String> {
        self.signed
            .borrow_mut()
            .push((file.to_path_buf(), team.to_owned()));
        let name = file.file_name().unwrap().to_string_lossy();
        if self.unsigned.iter().any(|n| *n == name) {
            Err("not signed by the team".to_owned())
        } else {
            Ok(())
        }
    }
}

/// A clock that stands still until the helper pauses, and then moves by the pause.
pub struct ManualClock {
    now: Cell<u64>,
    pub paused: Cell<u64>,
}

impl ManualClock {
    pub fn new(now: u64) -> ManualClock {
        ManualClock {
            now: Cell::new(now),
            paused: Cell::new(0),
        }
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.now.get()
    }

    fn pause(&self, ms: u64) {
        self.now.set(self.now.get() + ms);
        self.paused.set(self.paused.get() + ms);
    }
}

/// How the stand-in service and supervisor behave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Behaviour {
    /// Every version that `bin` holds starts and answers.
    Healthy,
    /// The new version never answers; the old one does once it is back in `bin`.
    NewNeverAnswers,
    /// The new version takes the question and never answers it; the old one does once it is back in `bin`.
    NewIsSilent,
    /// The new version answers, but its server never runs (it would end soon after).
    NewServerNeverRuns,
    /// The service manager refuses to restart.
    RestartFails,
}

/// The service manager and the supervisor of one test: the supervisor that handed over answers until the service is
/// restarted, then what `bin` holds answers as the behaviour says.
pub struct World<'a> {
    pub home: &'a Home,
    pub behaviour: Behaviour,
    pub new_version: String,
    answering: RefCell<Asked>,
    pub calls: RefCell<Vec<String>>,
    /// The new version rewrites `config.toml` when it starts, as a new format would.
    rewrites: bool,
}

impl<'a> World<'a> {
    pub fn new(home: &'a Home, behaviour: Behaviour, old: &str, new: &str, pid: u32) -> World<'a> {
        World {
            home,
            behaviour,
            new_version: new.to_owned(),
            answering: RefCell::new(Asked::Answered(Answer {
                version: old.to_owned(),
                pid,
                server_running: true,
            })),
            calls: RefCell::new(Vec::new()),
            rewrites: false,
        }
    }

    /// The new version rewrites `config.toml` when it starts.
    #[must_use]
    pub fn rewriting(mut self) -> World<'a> {
        self.rewrites = true;
        self
    }

    /// The supervisor that handed over has ended (as it does right after handing over).
    #[must_use]
    pub fn handed_over(self) -> World<'a> {
        *self.answering.borrow_mut() = Asked::Nobody;
        self
    }

    /// The supervisor that handed over is still there and answers nothing any more.
    #[must_use]
    pub fn gone_silent(self) -> World<'a> {
        *self.answering.borrow_mut() = Asked::Silent;
        self
    }
}

impl Service for World<'_> {
    fn restart_companion(&self) -> Result<(), String> {
        self.calls.borrow_mut().push("restart-companion".to_owned());
        if self.behaviour == Behaviour::RestartFails {
            return Err("the service manager said no".to_owned());
        }
        let running = self.home.working();
        if self.rewrites && running.as_deref() == Some(self.new_version.as_str()) {
            std::fs::write(self.home.layout.config(), "version = 2\n").unwrap();
        }
        let answers = match (&running, self.behaviour) {
            (Some(v), Behaviour::NewNeverAnswers) if *v == self.new_version => Asked::Nobody,
            (Some(v), Behaviour::NewIsSilent) if *v == self.new_version => Asked::Silent,
            (Some(v), _) => Asked::Answered(Answer {
                version: v.clone(),
                pid: 9000 + u32::try_from(self.calls.borrow().len()).unwrap(),
                server_running: !(self.behaviour == Behaviour::NewServerNeverRuns
                    && *v == self.new_version),
            }),
            (None, _) => Asked::Nobody,
        };
        *self.answering.borrow_mut() = answers;
        Ok(())
    }

    fn restart_menu_bar(&self) {
        self.calls.borrow_mut().push("restart-menu-bar".to_owned());
    }

    fn refresh_helpers(&self) {
        self.calls.borrow_mut().push("refresh-helpers".to_owned());
    }
}

impl Supervisor for World<'_> {
    fn ask(&self) -> Asked {
        self.answering.borrow().clone()
    }
}

/// The sha256 of `bytes`, hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    crate::hex(&Sha256::digest(bytes)[..])
}
