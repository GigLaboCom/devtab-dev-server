//! Whether a newer companion exists, proved; and its archive fetched and held to what was signed.
//!
//! Every archive of a release has a **statement**: eight lines that bind its channel, version, platform, format, file
//! name, size and sha256 ([`statement`]), signed with Ed25519 by a key compiled into this program ([`keys`];
//! `dtc1:<key id>:<signature>`). Two places serve the same statement and signature:
//!
//! - **the release service** ([`service`]): its manifest carries the signature as each file's `sig`, and this program
//!   rebuilds the statement from the manifest's own fields — it never reads one from there;
//! - **GitHub Releases** ([`github`]): each archive has `<archive>.update` beside it, the statement and a ninth line
//!   `sig …` ([`update_file`]); the file must name that archive and its version.
//!
//! The same code verifies both. [`Updater::check`] asks the sources in the order the setting chooses ([`Source`],
//! `DEVTAB_UPDATE_SOURCE`) and leaves the first for the second only when it fails ([`Reason`]) or announces a newer
//! version that does not verify — never when it answers that nothing is newer. Only after the signature does the
//! program say that a version exists. [`Updater::download`] checks the free space and fetches the offer into
//! `<state>/updates/<version>/<file>.part`, held to the statement's size and sha256 as it streams, renamed into place
//! only when it is the statement's, and fetched from the other source when it is not. [`UpdateState`] is
//! `update-state.json`.
//!
//! Every request is a bare `GET` with `User-Agent: devtab-companion` and `Accept`, to a host of the allow-list over
//! https ([`Endpoints`]). The production addresses are the build's input (`DEVTAB_UPDATE_SERVICE_URL`,
//! `DEVTAB_UPDATE_GITHUB_REPO`: [`build_input`], [`Built`]); a build given neither asks nothing
//! ([`Refusal::NoAddresses`]), as a build with no key ([`Refusal::NoKeys`]); a build given one has that source alone.
//!
//! # A leaf
//!
//! Nothing here knows the supervisor. The crate is handed the running version, the platform, what `update-state.json`
//! says, the free space of a folder and the network's settings; it hands back an [`Outcome`], a [`Refusal`] or a
//! [`DownloadError`] in a machine's terms, and the callers word them. Its requests go through one seam
//! ([`Transport`]): [`Http`] is the real one (blocking, run on the caller's own thread), tests put their own in its
//! place.
//!
//! # What none of this proves
//!
//! That the version offered is the newest there is: whoever holds a source can withhold a release. The callers say
//! when the last check succeeded, never "the newest version there is".

#![forbid(unsafe_code)]

pub mod build_input;
pub mod check;
pub mod download;
pub mod endpoints;
pub mod fetch;
pub mod github;
pub mod install;
pub mod keys;
pub mod service;
pub mod settings;
pub mod state;
pub mod statement;
pub mod transport;
pub mod update_file;

#[cfg(any(test, feature = "test-support"))]
pub mod testing;

#[cfg(test)]
mod e2e;

pub use check::{Asked, Guard, Held, Offer, Outcome, Refused, Updater, Verdict, Wanted};
pub use download::{DownloadError, Downloaded, Fault};
pub use endpoints::{Built, Endpoints, Limits, Source, SourceFrom, SourceId, SourceSetting};
pub use fetch::Reason;
pub use keys::{KeyId, Keyring, PublicKey};
pub use reqwest::Url;
pub use semver::Version;
pub use state::{StateError, UpdateState};
pub use statement::{Malformed, Signature, Statement};
pub use transport::{Accept, Http, Network, Proxy, Reply, Transport, TransportError};

/// The `User-Agent` of every request, fixed: no version, no system, nothing that tells one installation from another
/// (spec §6).
pub const USER_AGENT: &str = "devtab-companion";

/// The companion's name on the release service: its manifest is `<service>/downloads/devtab-companion`.
pub const SLUG: &str = "devtab-companion";

/// The one channel this version reads (spec §10, question 7: `stable` only in the first version). A statement on
/// another channel is not offered, and a prerelease version is not looked at.
pub const CHANNEL: &str = "stable";

/// The platform an archive is built for, as the release service keys it (`<os>-<arch>`) and the statement's
/// `platform` line says it. The release workflow builds these five (`.github/workflows/release.yml`, its matrix).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    MacosAarch64,
    MacosX64,
    LinuxAarch64,
    LinuxX64,
    WindowsX64,
}

impl Platform {
    /// Every platform a release is built for.
    pub const ALL: [Platform; 5] = [
        Platform::MacosAarch64,
        Platform::MacosX64,
        Platform::LinuxAarch64,
        Platform::LinuxX64,
        Platform::WindowsX64,
    ];

    /// The service's key, the path segment of a file's address there, and the statement's `platform` line.
    pub fn id(self) -> &'static str {
        match self {
            Platform::MacosAarch64 => "macos-aarch64",
            Platform::MacosX64 => "macos-x64",
            Platform::LinuxAarch64 => "linux-aarch64",
            Platform::LinuxX64 => "linux-x64",
            Platform::WindowsX64 => "windows-x64",
        }
    }

    /// The manifest's `os`.
    pub fn os(self) -> &'static str {
        match self {
            Platform::MacosAarch64 | Platform::MacosX64 => "macos",
            Platform::LinuxAarch64 | Platform::LinuxX64 => "linux",
            Platform::WindowsX64 => "windows",
        }
    }

    /// The manifest's `arch`: `aarch64` or `x64`.
    pub fn arch(self) -> &'static str {
        match self {
            Platform::MacosAarch64 | Platform::LinuxAarch64 => "aarch64",
            Platform::MacosX64 | Platform::LinuxX64 | Platform::WindowsX64 => "x64",
        }
    }

    /// The architecture as the archive's name spells it (`script/package`): `arm64` or `x86_64`.
    pub fn archive_arch(self) -> &'static str {
        match self {
            Platform::MacosAarch64 | Platform::LinuxAarch64 => "arm64",
            Platform::MacosX64 | Platform::LinuxX64 | Platform::WindowsX64 => "x86_64",
        }
    }

    /// The archive's format: `tar.gz`, and `zip` on Windows (`script/package`). No other format is used for a
    /// platform, and there is no fallback to another.
    pub fn format(self) -> Format {
        match self {
            Platform::WindowsX64 => Format::Zip,
            _ => Format::TarGz,
        }
    }

    /// The archive's name as `script/package` writes it: `devtab-<version>-<os>-<arch>.<ext>`.
    pub fn archive_name(self, version: &str) -> String {
        format!(
            "devtab-{version}-{}-{}.{}",
            self.os(),
            self.archive_arch(),
            self.format().token()
        )
    }

    /// The version in `name` when `name` is this platform's archive name for it, else `None`.
    pub fn version_in(self, name: &str) -> Option<Version> {
        let suffix = format!(
            "-{}-{}.{}",
            self.os(),
            self.archive_arch(),
            self.format().token()
        );
        let text = name
            .strip_prefix("devtab-")?
            .strip_suffix(suffix.as_str())?;
        let version = Version::parse(text).ok()?;
        (version.to_string() == text).then_some(version)
    }

    /// The platform of a program built for `os` and `arch`, spelled as `std::env::consts` spells them; `None` where
    /// no release is built. Pure, so that every platform's answer is a test on any of them.
    pub fn of(os: &str, arch: &str) -> Option<Platform> {
        match (os, arch) {
            ("macos", "aarch64") => Some(Platform::MacosAarch64),
            ("macos", "x86_64") => Some(Platform::MacosX64),
            ("linux", "aarch64") => Some(Platform::LinuxAarch64),
            ("linux", "x86_64") => Some(Platform::LinuxX64),
            ("windows", "x86_64") => Some(Platform::WindowsX64),
            _ => None,
        }
    }

    /// This program's platform, or [`Refusal::NoBuild`].
    pub fn this() -> Result<Platform, Refusal> {
        Platform::of(std::env::consts::OS, std::env::consts::ARCH).ok_or(Refusal::NoBuild)
    }
}

/// The kind of file an archive is: the statement's and the manifest's `format`, and the archive's extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    TarGz,
    Zip,
}

impl Format {
    pub fn token(self) -> &'static str {
        match self {
            Format::TarGz => "tar.gz",
            Format::Zip => "zip",
        }
    }
}

/// Why nothing is asked at all: each is decided before any request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// This build carries no public key: it could not tell a signed release from a forged one, so it asks nothing
    /// and offers nothing (spec §2.3).
    NoKeys,
    /// This build was given neither the release service's base (`DEVTAB_UPDATE_SERVICE_URL`) nor the repository
    /// (`DEVTAB_UPDATE_GITHUB_REPO`): nothing is asked.
    NoAddresses,
    /// A production address that is not one: not https, a base with a path, query or credentials, a repository
    /// that is not `<owner>/<name>`. The build script refuses it first; this is the same check where the crate reads
    /// it.
    BadAddress(String),
    /// A debug build was pointed through `DEVTAB_UPDATE_BASE` at something other than `http` on a loopback address
    /// with a port: refused, so that a test never reaches a real host by a typo.
    BaseRefused(String),
    /// No release is built for this system and architecture.
    NoBuild,
    /// The client could not be made: the system's trust store could not be read, or the proxy the environment names
    /// is not an address.
    Client(String),
}

impl Refusal {
    /// The word of the journal and of `devtab update --check --json`.
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::NoKeys => "no-keys",
            Refusal::NoAddresses => "no-addresses",
            Refusal::BadAddress(_) => "bad-address",
            Refusal::BaseRefused(_) => "base-refused",
            Refusal::NoBuild => "no-build",
            Refusal::Client(_) => "client",
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NoKeys => f.write_str("this build carries no update key"),
            Refusal::NoAddresses => f.write_str("this build has no update addresses"),
            Refusal::BadAddress(why) => write!(f, "this build's update address is not one: {why}"),
            Refusal::BaseRefused(value) => write!(
                f,
                "DEVTAB_UPDATE_BASE is not http on a loopback address with a port: {value}"
            ),
            Refusal::NoBuild => f.write_str("no release is built for this system"),
            Refusal::Client(why) => write!(f, "the update's client could not be made: {why}"),
        }
    }
}

impl std::error::Error for Refusal {}

/// Why a version a source announced for this installation is not offered. The journal's `update-refused` names
/// [`Rejected::code`]; a refusal of the first source makes the check ask the second (spec §1.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejected {
    /// The release service: the file's `url` is absent or is not the address this program builds. GitHub: the
    /// archive's or its `.update`'s address is not https on a host of the list. Refused before any request: a source
    /// may not send this computer elsewhere.
    NotOurUrl,
    /// The release service: the file carries no `sha256`.
    NoSha256,
    /// The release service: the file carries no `sig`.
    NoSignature,
    /// GitHub: the archive has no `.update` beside it — a release published without the update's secrets. Nothing to
    /// offer and nothing forged: not journaled as a refusal, and no reason to ask the other source.
    NoUpdateFile,
    /// GitHub: the `.update` file is not the statement's eight lines and a ninth `sig …`.
    UpdateForm,
    /// The signature is not `dtc1:<16 hex>:<base64 of 64 bytes>`.
    SignatureForm,
    /// A field cannot be stated, or (GitHub) the statement is not in its one form.
    Malformed(Malformed),
    /// Signed by a key this program does not hold.
    UnknownKey(KeyId),
    /// The signature does not verify with the key it names.
    BadSignature(KeyId),
    /// GitHub: the statement's `file` is not the archive's name, or its `version` not the version in that name.
    NotThisFile,
    /// The statement is for another platform or format than this installation's.
    Platform,
    /// The statement is on another channel than the one this installation reads ([`CHANNEL`]). Not journaled as a
    /// refusal: a version of another channel is not for this installation, and is passed over.
    Channel,
}

impl Rejected {
    /// The word of the journal's `update-refused` line (spec §5.5).
    pub fn code(&self) -> &'static str {
        match self {
            Rejected::NotOurUrl => "url",
            Rejected::NoSha256 => "no-sha256",
            Rejected::NoSignature => "no-signature",
            Rejected::NoUpdateFile => "no-update-file",
            Rejected::UpdateForm => "update-form",
            Rejected::SignatureForm => "signature-form",
            Rejected::Malformed(_) => "statement",
            Rejected::UnknownKey(_) => "key",
            Rejected::BadSignature(_) => "signature",
            Rejected::NotThisFile => "file",
            Rejected::Platform => "platform",
            Rejected::Channel => "channel",
        }
    }

    /// Whether this is a refusal of something announced (journaled, and the other source asked), rather than a
    /// version that is not for this installation at all.
    pub fn is_refusal(&self) -> bool {
        !matches!(self, Rejected::NoUpdateFile | Rejected::Channel)
    }
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Rejected::NotOurUrl => f.write_str("its address is not one this program may open"),
            Rejected::NoSha256 => f.write_str("it carries no sha256"),
            Rejected::NoSignature => f.write_str("it carries no signature"),
            Rejected::NoUpdateFile => f.write_str("it has no .update file"),
            Rejected::UpdateForm => f.write_str("its .update file is not in the one form"),
            Rejected::SignatureForm => f.write_str("its signature is not in the dtc1 form"),
            Rejected::Malformed(why) => write!(f, "its statement cannot be made: {why}"),
            Rejected::UnknownKey(key) => {
                write!(
                    f,
                    "it is signed by a key this program does not hold ({key})"
                )
            }
            Rejected::BadSignature(key) => write!(f, "its signature does not verify ({key})"),
            Rejected::NotThisFile => f.write_str("its statement names another file or version"),
            Rejected::Platform => f.write_str("its statement is for another platform or format"),
            Rejected::Channel => f.write_str("its statement is on another channel"),
        }
    }
}

/// The version this program is, as the workspace says.
pub fn running() -> Version {
    // The workspace's version is semver by construction (Cargo refuses anything else); the fallback is unreachable
    // and is the least version.
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}

/// The bytes of lowercase hex `text` of exactly `N` bytes; `None` for anything else (capitals included).
pub(crate) fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    let text = text.as_bytes();
    if text.len() != N * 2 {
        return None;
    }
    let mut out = [0; N];
    for (i, pair) in text.chunks(2).enumerate() {
        out[i] = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names `script/package` gives (`devtab-<version>-<os>-<arch>.<ext>`, arch `arm64` | `x86_64`, ext `tar.gz`
    /// or `zip` on Windows) beside the keys of the release service (`<os>-<arch>`, arch `aarch64` | `x64`).
    #[test]
    fn platforms_are_the_services_keys_and_the_archives_names() {
        let table = [
            (
                Platform::MacosAarch64,
                "macos-aarch64",
                "devtab-0.2.0-macos-arm64.tar.gz",
            ),
            (
                Platform::MacosX64,
                "macos-x64",
                "devtab-0.2.0-macos-x86_64.tar.gz",
            ),
            (
                Platform::LinuxAarch64,
                "linux-aarch64",
                "devtab-0.2.0-linux-arm64.tar.gz",
            ),
            (
                Platform::LinuxX64,
                "linux-x64",
                "devtab-0.2.0-linux-x86_64.tar.gz",
            ),
            (
                Platform::WindowsX64,
                "windows-x64",
                "devtab-0.2.0-windows-x86_64.zip",
            ),
        ];
        for (platform, id, archive) in table {
            assert_eq!(platform.id(), id);
            assert_eq!(format!("{}-{}", platform.os(), platform.arch()), id);
            assert_eq!(platform.archive_name("0.2.0"), archive);
            assert_eq!(platform.version_in(archive), Some(Version::new(0, 2, 0)));
        }
        assert_eq!(Platform::ALL.len(), table.len());
        assert_eq!(Format::TarGz.token(), "tar.gz");
        assert_eq!(Format::Zip.token(), "zip");
    }

    /// A name of another platform, another format, or a version that is not one exactly as written, is not this
    /// platform's archive.
    #[test]
    fn only_this_platforms_archive_name_carries_a_version() {
        let mac = Platform::MacosAarch64;
        assert_eq!(
            mac.version_in("devtab-0.3.0-beta.1-macos-arm64.tar.gz"),
            Some(Version::parse("0.3.0-beta.1").unwrap())
        );
        for name in [
            "devtab-0.2.0-macos-x86_64.tar.gz",
            "devtab-0.2.0-linux-arm64.tar.gz",
            "devtab-0.2.0-macos-arm64.zip",
            "devtab-0.2.0-macos-arm64.tar.gz.update",
            "devtab-0.2-macos-arm64.tar.gz",
            "devtab-00.2.0-macos-arm64.tar.gz",
            "devtab-v0.2.0-macos-arm64.tar.gz",
            "Devtab-0.2.0-macos-arm64.tar.gz",
            "devtab--macos-arm64.tar.gz",
            "SHA256SUMS",
        ] {
            assert_eq!(mac.version_in(name), None, "{name}");
        }
    }

    /// Every system a release is built for has its platform; every other is refused before anything is asked.
    #[test]
    fn a_system_without_a_release_is_refused() {
        for (os, arch, platform) in [
            ("macos", "aarch64", Some(Platform::MacosAarch64)),
            ("macos", "x86_64", Some(Platform::MacosX64)),
            ("linux", "aarch64", Some(Platform::LinuxAarch64)),
            ("linux", "x86_64", Some(Platform::LinuxX64)),
            ("windows", "x86_64", Some(Platform::WindowsX64)),
            ("windows", "aarch64", None),
            ("freebsd", "x86_64", None),
            ("linux", "riscv64", None),
        ] {
            assert_eq!(Platform::of(os, arch), platform, "{os} {arch}");
        }
        // This machine is one of them.
        assert!(Platform::this().is_ok());
        assert_eq!(
            Platform::of("freebsd", "x86_64").ok_or(Refusal::NoBuild),
            Err(Refusal::NoBuild)
        );
    }

    #[test]
    fn hex_round_trips_and_refuses_capitals() {
        assert_eq!(hex(&[0x00, 0x9f, 0xff]), "009fff");
        assert_eq!(unhex::<3>("009fff"), Some([0x00, 0x9f, 0xff]));
        assert_eq!(unhex::<3>("009FFF"), None);
        assert_eq!(unhex::<3>("009ff"), None);
        assert_eq!(unhex::<3>("009fffaa"), None);
        assert_eq!(unhex::<1>("g0"), None);
    }

    #[test]
    fn the_running_version_is_the_workspaces() {
        assert_eq!(running().to_string(), env!("CARGO_PKG_VERSION"));
    }
}
