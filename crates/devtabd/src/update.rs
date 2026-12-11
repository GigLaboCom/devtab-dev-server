//! The supervisor's side of an update's installation (`devtab_update::install`): the entry points the update's clock,
//! modes and quiet moment will call (they are not built yet), with this program's own facts filled in — its version,
//! its pid, its program file, whether the service manager started it, its build, its Apple team.
//!
//! - [`never_installs`]: whether this installation installs an update itself at all (spec §4.4), and why not;
//! - [`prepare`]: steps 7–8 of §3 on a downloaded archive (the version is then ready);
//! - [`hand_over`]: the job written, the helper `devtab update apply <version>` started apart from this process; the
//!   supervisor then ends with the code it returns ([`devtab_update::install::EXIT_RESTART_FOR_UPDATE`]), after the
//!   pages were told (`companion.restarting`, a later step);
//! - [`at_start`]: what a helper that died left, finished, and older leftovers removed — first thing at every start.

use std::path::Path;

use devtab_companion_api::COMPANION_VERSION;
use devtab_companion_api::layout::Layout;
use devtab_update::Version;
use devtab_update::check::Offer;
use devtab_update::install::apply::{self, Detached, HandOverError, Recovered};
use devtab_update::install::prepare::{self, PrepareError, Prepared};
use devtab_update::install::{Build, NeverInstalls, Situation, may_install, swap, sys, unpack};

/// This program's version.
fn running() -> Version {
    Version::parse(COMPANION_VERSION).unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// Why this installation never installs an update itself, or `None` when it does: a release build, running from the
/// state folder's `bin`, started by the service manager, which can write its folder (and on macOS signed by a team).
pub fn never_installs(layout: &Layout) -> Option<NeverInstalls> {
    let program = std::env::current_exe().unwrap_or_default();
    may_install(&Situation {
        layout,
        build: Build::this(),
        program: &program,
        service_manager: crate::admin::started_by_service_manager(),
        team: sys::own_team(),
    })
    .err()
}

/// Steps 7–8 of §3 on `archive`, the downloaded file of `offer`: unpacked and checked into `versions/<version>/`.
pub fn prepare(layout: &Layout, offer: &Offer, archive: &Path) -> Result<Prepared, PrepareError> {
    prepare::prepare(
        layout,
        offer,
        archive,
        &sys::own_team(),
        &sys::Checks,
        unpack::Limits::default(),
    )
}

/// Why the supervisor did not hand over: it never installs, or the hand-over failed. Nothing changed either way.
#[derive(Debug)]
pub enum NotHandedOver {
    Never(NeverInstalls),
    Failed(HandOverError),
}

/// Hands the prepared `offer` over to the helper; the code to end with, or why not.
pub fn hand_over(layout: &Layout, offer: &Offer) -> Result<u8, NotHandedOver> {
    if let Some(never) = never_installs(layout) {
        return Err(NotHandedOver::Never(never));
    }
    apply::hand_over(layout, offer, &running(), std::process::id(), &Detached)
        .map_err(NotHandedOver::Failed)
}

/// What a helper left, finished, first thing at every start (`at_ms` the supervisor's clock).
pub fn at_start(layout: &Layout, at_ms: u64) -> std::io::Result<Recovered> {
    apply::recover(layout, &running(), &swap::System, at_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests' build is a development build: it never installs, and hands nothing over.
    #[test]
    fn a_development_build_never_hands_over() {
        let home =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.state/test-tmp/update-hand-over");
        let layout = Layout::for_home(&home);
        assert_eq!(never_installs(&layout), Some(NeverInstalls::Development));
        let platform = devtab_update::Platform::MacosAarch64;
        let offer = Offer {
            version: Version::new(0, 2, 0),
            platform,
            statement: devtab_update::Statement {
                channel: devtab_update::CHANNEL.to_owned(),
                version: "0.2.0".to_owned(),
                platform: platform.id().to_owned(),
                format: platform.format().token().to_owned(),
                file: platform.archive_name("0.2.0"),
                size: 1,
                sha256: "0".repeat(64),
            },
            sha256: [0; 32],
            key: devtab_update::PublicKey::new([7; 32]).id(),
            source: devtab_update::SourceId::Service,
            location: devtab_update::Url::parse("https://releases.example/x").unwrap(),
            fell_over: None,
        };
        assert!(matches!(
            hand_over(&layout, &offer),
            Err(NotHandedOver::Never(NeverInstalls::Development))
        ));
        assert!(!layout.root.exists());
        assert_eq!(at_start(&layout, 0).unwrap(), Recovered::Nothing);
    }
}
