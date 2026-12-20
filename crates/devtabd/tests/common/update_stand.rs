//! The update's scripted system for the supervisor's tests (`Supervisor::set_update_system`): signed releases served
//! by a scripted transport (never a network), the archives and checks of `devtab_update::testing`, a hand-over and an
//! exit that are only recorded, notifications that are only recorded.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use devtab_companion_api::layout::Layout;
use devtab_companion_api::updates::UpdateBuilt;
use devtab_update::check::Offer;
use devtab_update::install::apply::HandOverError;
use devtab_update::install::prepare::{self, PrepareError, Prepared};
use devtab_update::install::{NeverInstalls, Team, unpack};
use devtab_update::settings::Settings;
use devtab_update::testing::install::{FakeChecks, HERE, archive, release_entries};
use devtab_update::testing::{Release, Scripted, World};
use devtab_update::{Network, Platform, Refusal, Updater, Version};
use devtabd::state::Supervisor;
use devtabd::update::UpdateSystem;

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

/// The scripted system: what is served, this program's facts, what was handed over, told and left with.
pub struct Stand {
    pub world: Mutex<World>,
    pub online: AtomicBool,
    pub release: AtomicBool,
    pub running: Mutex<Version>,
    pub never: Mutex<Option<NeverInstalls>>,
    pub transports: Mutex<Vec<Arc<Scripted>>>,
    pub handed: Mutex<Vec<Version>>,
    pub told: Mutex<Vec<String>>,
    pub left: Mutex<Vec<u8>>,
    pub free: std::sync::atomic::AtomicU64,
    /// The helper cannot be started.
    pub helper_fails: AtomicBool,
}

impl Stand {
    pub fn new(versions: &[&str]) -> Arc<Stand> {
        Arc::new(Stand {
            world: Mutex::new(World::https(releases(versions))),
            online: AtomicBool::new(true),
            release: AtomicBool::new(true),
            running: Mutex::new(v("0.1.1")),
            never: Mutex::new(None),
            transports: Mutex::new(Vec::new()),
            handed: Mutex::new(Vec::new()),
            told: Mutex::new(Vec::new()),
            left: Mutex::new(Vec::new()),
            free: std::sync::atomic::AtomicU64::new(u64::MAX),
            helper_fails: AtomicBool::new(false),
        })
    }

    /// The sources serve these versions from now on (signed by the same key).
    pub fn serve(&self, versions: &[&str]) {
        self.world.lock().unwrap().releases = releases(versions);
    }

    /// How many requests the sources got.
    pub fn requests(&self) -> usize {
        self.transports
            .lock()
            .unwrap()
            .iter()
            .map(|t| t.asked().len())
            .sum()
    }

    pub fn handed(&self) -> Vec<Version> {
        self.handed.lock().unwrap().clone()
    }

    pub fn told(&self) -> Vec<String> {
        self.told.lock().unwrap().clone()
    }

    pub fn left(&self) -> Vec<u8> {
        self.left.lock().unwrap().clone()
    }
}

pub fn releases(versions: &[&str]) -> Vec<Release> {
    versions
        .iter()
        .map(|version| {
            Release::new(
                version,
                HERE,
                &archive(&release_entries(version, HERE), HERE),
            )
        })
        .collect()
}

impl UpdateSystem for Stand {
    fn running(&self) -> Version {
        self.running.lock().unwrap().clone()
    }

    fn platform(&self) -> Result<Platform, Refusal> {
        Ok(HERE)
    }

    fn release(&self) -> bool {
        self.release.load(Ordering::SeqCst)
    }

    fn source_variable(&self) -> Option<String> {
        None
    }

    fn updater(&self, settings: &Settings, _network: &Network) -> Result<Updater, Refusal> {
        let world = self.world.lock().unwrap();
        let transport = Arc::new(if self.online.load(Ordering::SeqCst) {
            Scripted::of(&world.routes())
        } else {
            Scripted::new()
        });
        self.transports.lock().unwrap().push(transport.clone());
        Ok(world.updater(settings.source.source, transport))
    }

    fn built(&self) -> UpdateBuilt {
        UpdateBuilt {
            release: true,
            service: Some("releases.example".into()),
            github: Some("owner/companion".into()),
            keys: 1,
            loopback: None,
        }
    }

    fn never_installs(&self, _layout: &Layout) -> Option<NeverInstalls> {
        self.never.lock().unwrap().clone()
    }

    fn free_bytes(&self, _path: &std::path::Path) -> std::io::Result<u64> {
        Ok(self.free.load(Ordering::SeqCst))
    }

    fn prepare(
        &self,
        layout: &Layout,
        offer: &Offer,
        archive: &std::path::Path,
    ) -> Result<Prepared, PrepareError> {
        let checks = FakeChecks {
            signed: std::cell::RefCell::new(Vec::new()),
            ran: std::cell::RefCell::default(),
            unsigned: Vec::new(),
        };
        prepare::prepare(
            layout,
            offer,
            archive,
            &Team::NotNeeded,
            &checks,
            unpack::Limits::default(),
        )
    }

    fn hand_over(
        &self,
        _layout: &Layout,
        offer: &Offer,
        _from: &Version,
    ) -> Result<u8, HandOverError> {
        if self.helper_fails.load(Ordering::SeqCst) {
            return Err(HandOverError::Helper(std::io::Error::other(
                "the helper did not start",
            )));
        }
        self.handed.lock().unwrap().push(offer.version.clone());
        Ok(75)
    }

    fn notify(&self, _title: &str, body: &str) {
        self.told.lock().unwrap().push(body.to_owned());
    }

    fn chance(&self, _span: u64) -> u64 {
        0
    }

    fn leave(&self, _sup: &Supervisor, code: u8) {
        self.left.lock().unwrap().push(code);
    }
}

/// A harness whose update is a stand serving `versions`, in `mode` (`[update] mode`, the default without).
pub fn harness(label: &str, versions: &[&str], mode: Option<&str>) -> (super::Harness, Arc<Stand>) {
    let h = super::Harness::with_config(label, |c| c.update.mode = mode.map(str::to_owned));
    let stand = Stand::new(versions);
    h.sup.set_update_system(stand.clone());
    (h, stand)
}
