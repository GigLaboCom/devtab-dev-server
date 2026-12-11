//! What the update needs from outside the supervisor, behind one seam ([`UpdateSystem`]): the network (the updater
//! of this build's keys and addresses), the facts of this program (its version, its build, whether it installs
//! itself), the free space, the system's checks of a new version, the helper started apart, a message for the
//! person, chance (the schedule's spread) and the exit. [`SystemUpdates`] is the real one; tests put a scripted one
//! in its place (`Supervisor::set_update_system`) and never reach a network, a service manager or the screen.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

use devtab_companion_api::layout::Layout;
use devtab_companion_api::updates::UpdateBuilt;
use devtab_update::check::Offer;
use devtab_update::install::apply::{self, Detached, HandOverError};
use devtab_update::install::prepare::{self, PrepareError, Prepared};
use devtab_update::install::{
    Build, NeverInstalls, Situation, TEST_RELEASE_VARIABLE, Team, may_install, sys, unpack,
};
use devtab_update::keys::TEST_KEY_VARIABLE;
use devtab_update::settings::Settings;
use devtab_update::{Built, Keyring, Network, Platform, Refusal, Updater, Version};

use crate::state::Supervisor;

/// A debug build's stand-in for its own version, as `status` says it and the update reads it, for the test that
/// installs a "newer" version made of this build's programs. A release build never reads it.
pub const TEST_VERSION_VARIABLE: &str = "DEVTAB_TEST_COMPANION_VERSION";

/// How long the supervisor waits for its helper to take the helper's lock before it gives the hand-over up.
pub const TAKE_OVER_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// What the update needs from outside.
pub trait UpdateSystem: Send + Sync {
    /// The running version.
    fn running(&self) -> Version;
    /// This program's platform.
    fn platform(&self) -> Result<Platform, Refusal>;
    /// Whether this build checks by itself: the release workflow's, or a debug build standing in for one.
    fn release(&self) -> bool;
    /// `DEVTAB_UPDATE_SOURCE` of the environment the supervisor was started with.
    fn source_variable(&self) -> Option<String>;
    /// The updater of `settings`' order over `network`: this build's keys and addresses (a debug build's
    /// stand-ins), the real transport. Refused before anything is asked.
    fn updater(&self, settings: &Settings, network: &Network) -> Result<Updater, Refusal>;
    /// What the build was given, as `devtab update status` shows it.
    fn built(&self) -> UpdateBuilt;
    /// Why this installation never installs a version itself, or `None`.
    fn never_installs(&self, layout: &Layout) -> Option<NeverInstalls>;
    /// The bytes free for this user on the volume of `path`.
    fn free_bytes(&self, path: &Path) -> io::Result<u64>;
    /// Steps 7–8 of §3: the archive unpacked and checked into `versions/<version>/`.
    fn prepare(
        &self,
        layout: &Layout,
        offer: &Offer,
        archive: &Path,
    ) -> Result<Prepared, PrepareError>;
    /// The job written and the helper started apart; the code to leave with.
    fn hand_over(
        &self,
        layout: &Layout,
        offer: &Offer,
        from: &Version,
    ) -> Result<u8, HandOverError>;
    /// A system notification for the person (the menu bar program posts it).
    fn notify(&self, title: &str, body: &str);
    /// A number below `span` (at least 1), by chance: the spread of the schedule.
    fn chance(&self, span: u64) -> u64;
    /// The supervisor ends with `code` after its clean stop. Tests record it instead.
    fn leave(&self, sup: &Supervisor, code: u8);
}

/// The real one.
pub struct SystemUpdates;

/// A variable of the environment `devtabd` was started with, in a debug build only.
fn debug_var(name: &str) -> Option<OsString> {
    cfg!(debug_assertions)
        .then(|| crate::env::inherited::var_os(name))
        .flatten()
}

/// The stand-in of a release build (`DEVTAB_UPDATE_TEST_RELEASE`), as the supervisor was started with it.
fn stand_in() -> Option<OsString> {
    crate::env::inherited::var_os(TEST_RELEASE_VARIABLE)
}

/// This program's version: the workspace's, or in a debug build the stand-in [`TEST_VERSION_VARIABLE`] names.
pub fn companion_version() -> String {
    debug_var(TEST_VERSION_VARIABLE)
        .and_then(|v| v.into_string().ok())
        .filter(|v| Version::parse(v).is_ok())
        .unwrap_or_else(|| devtab_companion_api::COMPANION_VERSION.to_owned())
}

/// The running program's Apple team, asked once (`codesign` runs).
fn own_team() -> Team {
    static TEAM: OnceLock<Team> = OnceLock::new();
    TEAM.get_or_init(sys::own_team).clone()
}

/// The team a new version is held to: the running program's; none for a debug build standing in for a release.
fn team() -> Team {
    if Build::stands_in(stand_in().as_deref()) {
        Team::NotNeeded
    } else {
        own_team()
    }
}

impl UpdateSystem for SystemUpdates {
    fn running(&self) -> Version {
        Version::parse(&companion_version()).unwrap_or_else(|_| Version::new(0, 0, 0))
    }

    fn platform(&self) -> Result<Platform, Refusal> {
        Platform::this()
    }

    fn release(&self) -> bool {
        Build::with_stand_in(stand_in().as_deref()) == Build::Release
    }

    fn source_variable(&self) -> Option<String> {
        crate::env::inherited::var(devtab_update::endpoints::SOURCE_VARIABLE)
    }

    fn updater(&self, settings: &Settings, network: &Network) -> Result<Updater, Refusal> {
        let key = debug_var(TEST_KEY_VARIABLE).and_then(|v| v.into_string().ok());
        let base =
            debug_var(devtab_update::endpoints::BASE_VARIABLE).and_then(|v| v.into_string().ok());
        Updater::new(
            Keyring::chosen(key.as_deref()),
            base.as_deref(),
            settings.source.source,
            network,
        )
    }

    fn built(&self) -> UpdateBuilt {
        let base =
            debug_var(devtab_update::endpoints::BASE_VARIABLE).and_then(|v| v.into_string().ok());
        let key = debug_var(TEST_KEY_VARIABLE).and_then(|v| v.into_string().ok());
        built_of(
            &Built::this(),
            Build::released(),
            Keyring::chosen(key.as_deref()).len(),
            base.as_deref(),
        )
    }

    fn never_installs(&self, layout: &Layout) -> Option<NeverInstalls> {
        let program = std::env::current_exe().unwrap_or_default();
        may_install(&Situation {
            layout,
            build: Build::with_stand_in(stand_in().as_deref()),
            program: &program,
            service_manager: crate::admin::started_by_service_manager(),
            team: team(),
        })
        .err()
    }

    fn free_bytes(&self, path: &Path) -> io::Result<u64> {
        crate::sys::free_bytes(path)
    }

    fn prepare(
        &self,
        layout: &Layout,
        offer: &Offer,
        archive: &Path,
    ) -> Result<Prepared, PrepareError> {
        prepare::prepare(
            layout,
            offer,
            archive,
            &team(),
            &sys::Checks,
            unpack::Limits::default(),
        )
    }

    fn hand_over(
        &self,
        layout: &Layout,
        offer: &Offer,
        from: &Version,
    ) -> Result<u8, HandOverError> {
        // The helper gets the environment the supervisor was started with, not its server's.
        let launch = Detached {
            env: Some(crate::env::inherited::vars()),
        };
        let code = apply::hand_over(layout, offer, from, std::process::id(), &launch)?;
        // Leave only once the helper works: a supervisor started again meanwhile then leaves the job to it.
        if apply::helper_took_over(layout, &offer.version, TAKE_OVER_WAIT) {
            Ok(code)
        } else {
            Err(HandOverError::Helper(io::Error::other(
                "the helper did not start",
            )))
        }
    }

    fn notify(&self, title: &str, body: &str) {
        crate::sys::notify(title, body);
    }

    fn chance(&self, span: u64) -> u64 {
        let mut bytes = [0u8; 8];
        let _ = crate::sys::random_bytes(&mut bytes);
        u64::from_le_bytes(bytes) % span.max(1)
    }

    fn leave(&self, sup: &Supervisor, code: u8) {
        // `companion.restarting` and the last answers reach the pages first.
        if !sup.hub.written_within(std::time::Duration::from_secs(2)) {
            tracing::warn!(
                "update: a page's frames were not all written before the companion left"
            );
        }
        crate::leave(sup, code);
    }
}

/// What the build was given: the release workflow's build or not, the release service's host, the repository, how
/// many keys, a debug build's loopback stand-in (`DEVTAB_UPDATE_BASE`, its port).
pub fn built_of(built: &Built, release: bool, keys: usize, base: Option<&str>) -> UpdateBuilt {
    let loopback = base
        .and_then(|b| devtab_update::Url::parse(b.trim()).ok())
        .filter(|url| matches!(url.host_str(), Some("127.0.0.1" | "localhost")))
        .and_then(|url| url.port());
    UpdateBuilt {
        release,
        service: built.service_host.clone(),
        github: built.repository.clone(),
        keys,
        loopback,
    }
}
