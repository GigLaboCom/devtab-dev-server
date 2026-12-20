//! The helper end to end in a temporary state folder, with a stand-in service manager, supervisor and clock: the
//! installation in each way of swapping, every way back, every refusal, a helper that dies at each point and what the
//! next start makes of it, the hand-over. Nothing waits: the clock moves when the helper pauses.

use std::cell::RefCell;

use super::*;
use crate::install::swap::{Folders, System};
use crate::testing::install::{Behaviour, HERE, Home, ManualClock, World};

const PID: u32 = 4242;

/// A file system without the exchange: the link mode.
struct NoExchange;

impl Folders for NoExchange {
    fn exchange(&self, _a: &Path, _b: &Path) -> Result<(), sys::Exchange> {
        Err(sys::Exchange::Unsupported)
    }

    fn symlink(&self, target: &Path, link: &Path) -> io::Result<()> {
        sys::symlink(target, link)
    }
}

/// The ways of swapping this system has, as a mode and the file system it runs on: the exchange and the link mode
/// where links and the exchange are (macOS, Linux), program by program everywhere (Windows' own).
fn ways() -> Vec<(Mode, &'static dyn Folders)> {
    if cfg!(unix) {
        vec![
            (Mode::Exchange, &System),
            (Mode::Link, &NoExchange),
            (Mode::Files, &System),
        ]
    } else {
        vec![(Mode::Files, &System)]
    }
}

/// 0.1.1 installed, 0.2.0 prepared and handed over by the supervisor `PID`.
fn handed_over(label: &str) -> (Home, Offer) {
    let home = Home::installed(label, "0.1.1", true);
    let offer = home.prepared("0.2.0", HERE);
    home.handed_over(&offer, "0.1.1", PID);
    (home, offer)
}

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn never(_: Point) -> bool {
    false
}

fn run(
    home: &Home,
    world: &World<'_>,
    clock: &ManualClock,
    mode: Mode,
    folders: &dyn Folders,
) -> Result<Applied, ApplyError> {
    let seams = Seams {
        service: world,
        supervisor: world,
        clock,
        folders,
    };
    apply(&home.layout, &v("0.2.0"), mode, &seams, &mut never)
}

fn state(home: &Home) -> UpdateState {
    UpdateState::read(&home.layout.root).unwrap()
}

#[test]
fn an_update_is_installed_and_the_old_bin_kept() {
    for (mode, folders) in ways() {
        let (home, _) = handed_over("apply-ok");
        let world = World::new(&home, Behaviour::Healthy, "0.1.1", "0.2.0", PID).handed_over();
        let clock = ManualClock::new(1_000_000);
        assert_eq!(
            run(&home, &world, &clock, mode, folders).unwrap(),
            Applied::Installed {
                version: v("0.2.0")
            },
            "{mode:?}"
        );
        assert_eq!(home.working().as_deref(), Some("0.2.0"));
        assert_eq!(home.live().as_deref(), Some("0.2.0"));
        let previous = home.layout.bin_previous();
        assert_eq!(marker(&previous).as_deref(), Some("0.1.1"), "{mode:?}");
        match mode {
            Mode::Exchange | Mode::Files => {
                assert!(!fs::symlink_metadata(&previous).unwrap().is_symlink());
            }
            Mode::Link => {
                assert_eq!(
                    fs::read_link(home.layout.bin()).unwrap(),
                    Path::new("versions/0.2.0/bin")
                );
                assert_eq!(
                    fs::read_link(&previous).unwrap(),
                    Path::new("versions/0.1.1/bin")
                );
            }
        }
        let names: Vec<String> = fs::read_dir(home.layout.bin())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            !names
                .iter()
                .any(|n| n.contains(".old-") || n.contains(".failed-")),
            "{names:?}"
        );
        assert_eq!(state(&home).highest_installed, Some(v("0.2.0")));
        assert_eq!(Job::read(&home.layout, &v("0.2.0")).unwrap(), None);
        assert!(!home.layout.updates().join("0.2.0").exists());
        assert_eq!(
            *world.calls.borrow(),
            ["restart-companion", "restart-menu-bar", "refresh-helpers"]
        );
        assert_eq!(clock.paused.get(), 0, "the new version answered at once");
    }
}

/// The link mode's second update switches the link and keeps the version before as `bin.previous`; the one before
/// that goes.
#[cfg(unix)]
#[test]
fn a_second_update_in_the_link_mode_switches_the_link() {
    let (home, _) = handed_over("apply-link-twice");
    let world = World::new(&home, Behaviour::Healthy, "0.1.1", "0.2.0", PID).handed_over();
    run(&home, &world, &ManualClock::new(0), Mode::Link, &NoExchange).unwrap();
    let offer = home.prepared("0.3.0", HERE);
    home.handed_over(&offer, "0.2.0", PID);
    let world = World::new(&home, Behaviour::Healthy, "0.2.0", "0.3.0", PID).handed_over();
    let clock = ManualClock::new(0);
    let seams = Seams {
        service: &world,
        supervisor: &world,
        clock: &clock,
        folders: &NoExchange,
    };
    assert_eq!(
        apply(&home.layout, &v("0.3.0"), Mode::Link, &seams, &mut never).unwrap(),
        Applied::Installed {
            version: v("0.3.0")
        }
    );
    assert_eq!(
        fs::read_link(home.layout.bin()).unwrap(),
        Path::new("versions/0.3.0/bin")
    );
    assert_eq!(
        fs::read_link(home.layout.bin_previous()).unwrap(),
        Path::new("versions/0.2.0/bin")
    );
    assert!(!home.layout.versions().join("0.1.1").exists());
    assert_eq!(state(&home).highest_installed, Some(v("0.3.0")));
}

/// The new version never answers: after the health wait on the clock the old one is back, the service started again, and
/// the version refused, so that an automatic check passes it over. Red by keeping a version that does not answer.
#[test]
fn a_version_that_does_not_answer_is_rolled_back_and_refused() {
    for (mode, folders) in ways() {
        let (home, _) = handed_over("apply-unhealthy");
        let world =
            World::new(&home, Behaviour::NewNeverAnswers, "0.1.1", "0.2.0", PID).handed_over();
        let clock = ManualClock::new(1_000_000);
        assert_eq!(
            run(&home, &world, &clock, mode, folders).unwrap(),
            Applied::RolledBack {
                version: v("0.2.0"),
                reason: Rollback::NotHealthy
            },
            "{mode:?}"
        );
        assert_eq!(clock.paused.get(), HEALTH_WAIT_MS);
        assert_eq!(home.working().as_deref(), Some("0.1.1"), "{mode:?}");
        assert_eq!(
            *world.calls.borrow(),
            ["restart-companion", "restart-companion"]
        );
        let state = state(&home);
        assert_eq!(state.refused_versions.len(), 1);
        assert_eq!(state.refused_versions[0].version, v("0.2.0"));
        assert_eq!(state.refused_versions[0].reason, "not-healthy");
        assert_eq!(state.refused_versions[0].at_ms, 1_000_000 + HEALTH_WAIT_MS);
        assert_eq!(
            state.wanted(v("0.1.1"), HERE, true).rolled_back,
            [v("0.2.0")]
        );
        assert_eq!(state.highest_installed, None);
        assert!(!home.layout.versions().join("0.2.0").exists());
        assert_eq!(Job::read(&home.layout, &v("0.2.0")).unwrap(), None);
    }
}

/// The service manager refuses the restart: back to the old version, refused with that reason.
#[test]
fn a_restart_the_service_manager_refuses_is_rolled_back() {
    for (mode, folders) in ways() {
        let (home, _) = handed_over("apply-restart");
        let world = World::new(&home, Behaviour::RestartFails, "0.1.1", "0.2.0", PID).handed_over();
        let outcome = run(&home, &world, &ManualClock::new(0), mode, folders).unwrap();
        assert!(
            matches!(
                &outcome,
                Applied::RolledBack {
                    reason: Rollback::RestartFailed(_),
                    ..
                }
            ),
            "{mode:?} {outcome:?}"
        );
        assert_eq!(home.working().as_deref(), Some("0.1.1"));
        assert_eq!(state(&home).refused_versions[0].reason, "restart-failed");
    }
}

/// The helper waits for the supervisor that handed over to be gone — one started again in its place is not it — and
/// gives up after a minute on the clock, having changed nothing.
#[test]
fn the_helper_waits_for_the_supervisor_that_handed_over() {
    let (home, _) = handed_over("apply-stays");
    let world = World::new(&home, Behaviour::Healthy, "0.1.1", "0.2.0", PID);
    let clock = ManualClock::new(0);
    assert!(matches!(
        run(&home, &world, &clock, sys::swap_mode(), &System),
        Err(ApplyError::SupervisorStays)
    ));
    assert_eq!(clock.paused.get(), GONE_WAIT_MS);
    assert_eq!(home.working().as_deref(), Some("0.1.1"));
    assert_eq!(
        Job::read(&home.layout, &v("0.2.0")).unwrap().unwrap().step,
        Step::HandedOver
    );

    // The service manager started the old program again after it left: another pid, so the helper goes on.
    let world = World::new(&home, Behaviour::Healthy, "0.1.1", "0.2.0", PID + 1);
    assert!(matches!(
        run(
            &home,
            &world,
            &ManualClock::new(0),
            sys::swap_mode(),
            &System
        ),
        Ok(Applied::Installed { .. })
    ));
}

/// No job, an archive that is no longer the signed one, a version not prepared: nothing is touched.
#[test]
fn the_helper_refuses_before_anything_changes() {
    let home = Home::installed("apply-nojob", "0.1.1", true);
    let world = World::new(&home, Behaviour::Healthy, "0.1.1", "0.2.0", PID).handed_over();
    assert!(matches!(
        run(
            &home,
            &world,
            &ManualClock::new(0),
            sys::swap_mode(),
            &System
        ),
        Err(ApplyError::NoJob)
    ));

    let (home, offer) = handed_over("apply-sha");
    let archive = crate::download::place(&home.layout.root, &offer);
    let mut bytes = fs::read(&archive).unwrap();
    bytes[10] ^= 1;
    fs::write(&archive, bytes).unwrap();
    let world = World::new(&home, Behaviour::Healthy, "0.1.1", "0.2.0", PID).handed_over();
    assert!(matches!(
        run(
            &home,
            &world,
            &ManualClock::new(0),
            sys::swap_mode(),
            &System
        ),
        Err(ApplyError::Sha256)
    ));
    assert_eq!(home.working().as_deref(), Some("0.1.1"));

    let (home, _) = handed_over("apply-unprepared");
    fs::remove_file(prepared_bin(&home.layout, &v("0.2.0")).join(swap::VERSION_MARKER)).unwrap();
    let world = World::new(&home, Behaviour::Healthy, "0.1.1", "0.2.0", PID).handed_over();
    assert!(matches!(
        run(
            &home,
            &world,
            &ManualClock::new(0),
            sys::swap_mode(),
            &System
        ),
        Err(ApplyError::NotPrepared)
    ));
    assert_eq!(home.working().as_deref(), Some("0.1.1"));
    assert!(world.calls.borrow().is_empty());
    for error in [
        ApplyError::NoJob,
        ApplyError::Sha256,
        ApplyError::NotPrepared,
        ApplyError::SupervisorStays,
    ] {
        assert!(!error.to_string().is_empty());
    }
}

/// Runs the helper to the `n`th time it reaches `point`, where it "dies".
fn die_at(home: &Home, mode: Mode, folders: &dyn Folders, point: Point, n: usize) {
    let world = World::new(home, Behaviour::Healthy, "0.1.1", "0.2.0", PID).handed_over();
    let clock = ManualClock::new(0);
    let seams = Seams {
        service: &world,
        supervisor: &world,
        clock: &clock,
        folders,
    };
    let mut seen = 0;
    let mut stop = |p: Point| {
        if p == point {
            seen += 1;
        }
        p == point && seen == n
    };
    let result = apply(&home.layout, &v("0.2.0"), mode, &seams, &mut stop);
    assert!(
        matches!(result, Err(ApplyError::Stopped(p)) if p == point),
        "{mode:?} {point}: {result:?}"
    );
}

/// What the next start finds, the service manager having started whatever `bin` holds.
fn next_start(home: &Home, folders: &dyn Folders, running: &str) -> Recovered {
    recover(&home.layout, &v(running), folders, 5).unwrap()
}

/// The exchange: at every point `bin` works, and the next start installs what runs or finds nothing swapped.
#[cfg(unix)]
#[test]
fn a_helper_that_dies_mid_exchange_leaves_a_working_bin() {
    for (point, n, outcome) in [
        (
            "after-gone",
            1,
            Recovered::NotSwapped {
                version: v("0.2.0"),
            },
        ),
        (
            "before-exchange",
            1,
            Recovered::NotSwapped {
                version: v("0.2.0"),
            },
        ),
        (
            "after-exchange",
            1,
            Recovered::Installed {
                version: v("0.2.0"),
            },
        ),
        (
            "after-restart",
            1,
            Recovered::Installed {
                version: v("0.2.0"),
            },
        ),
    ] {
        let (home, _) = handed_over("apply-die-exchange");
        die_at(&home, Mode::Exchange, &System, point, n);
        let running = home.working().expect("a working bin");
        assert_eq!(next_start(&home, &System, &running), outcome, "{point}");
        assert_eq!(home.working().as_deref(), Some(running.as_str()), "{point}");
        if matches!(outcome, Recovered::Installed { .. }) {
            assert_eq!(
                marker(&home.layout.bin_previous()).as_deref(),
                Some("0.1.1"),
                "{point}"
            );
            assert_eq!(state(&home).highest_installed, Some(v("0.2.0")));
        } else {
            assert_eq!(
                marker(&prepared_bin(&home.layout, &v("0.2.0"))).as_deref(),
                Some("0.2.0"),
                "{point}"
            );
        }
        assert_eq!(Job::find(&home.layout).unwrap(), None);
    }
}

/// A helper that dies while it takes a version back, at every point before the old one is started again: the next start
/// ends the installation as that helper would have — one refusal, with the helper's own reason and time, and never an
/// installed version — and the start after it finds nothing more. Red by a refusal written again as "interrupted".
#[test]
fn a_helper_that_dies_on_its_way_back_leaves_one_refusal() {
    const FAILED_AT: u64 = 1_000_000;
    for (mode, folders) in ways() {
        for (behaviour, reason, at_ms) in [
            (
                Behaviour::NewNeverAnswers,
                Rollback::NotHealthy,
                FAILED_AT + HEALTH_WAIT_MS,
            ),
            (
                Behaviour::RestartFails,
                Rollback::RestartFailed("the service manager said no".to_owned()),
                FAILED_AT,
            ),
        ] {
            for (point, recorded, found) in [
                ("back-swapped", false, true),
                ("back-refused", true, true),
                ("back-dropped", true, false),
            ] {
                let case = format!("{mode:?} {reason:?} {point}");
                let (home, _) = handed_over("apply-die-back");
                let world = World::new(&home, behaviour, "0.1.1", "0.2.0", PID).handed_over();
                let clock = ManualClock::new(FAILED_AT);
                let seams = Seams {
                    service: &world,
                    supervisor: &world,
                    clock: &clock,
                    folders,
                };
                let died = apply(&home.layout, &v("0.2.0"), mode, &seams, &mut |p| p == point);
                assert!(
                    matches!(died, Err(ApplyError::Stopped(p)) if p == point),
                    "{case}: {died:?}"
                );
                // The old programs are back before the version is refused, and it is refused before the old one starts.
                assert_eq!(home.working().as_deref(), Some("0.1.1"), "{case}");
                assert_eq!(*world.calls.borrow(), ["restart-companion"], "{case}");
                let refused = state(&home).refused_versions;
                assert_eq!(refused.len(), usize::from(recorded), "{case}");

                let expected = if found {
                    Recovered::RolledBack {
                        version: v("0.2.0"),
                        reason: reason.clone(),
                    }
                } else {
                    Recovered::Nothing
                };
                assert_eq!(next_start(&home, folders, "0.1.1"), expected, "{case}");
                let ended = state(&home);
                assert_eq!(ended.refused_versions.len(), 1, "{case}");
                assert_eq!(ended.refused_versions[0].version, v("0.2.0"), "{case}");
                assert_eq!(ended.refused_versions[0].reason, reason.code(), "{case}");
                assert_eq!(ended.refused_versions[0].at_ms, at_ms, "{case}");
                assert_eq!(ended.highest_installed, None, "{case}");
                assert_eq!(home.working().as_deref(), Some("0.1.1"), "{case}");
                assert_eq!(Job::find(&home.layout).unwrap(), None, "{case}");
                assert!(!home.layout.versions().join("0.2.0").exists(), "{case}");

                assert_eq!(next_start(&home, folders, "0.1.1"), Recovered::Nothing);
                assert_eq!(state(&home), ended, "{case}");
            }
        }
    }
}

/// The old version runs while the new one is in `bin` (the helper died before the restart, and the service manager
/// started the old program again before the swap): the next start swaps back and refuses the version.
#[cfg(unix)]
#[test]
fn the_old_version_running_over_a_new_bin_is_swapped_back() {
    let (home, _) = handed_over("apply-die-old");
    die_at(&home, Mode::Exchange, &System, "after-exchange", 1);
    assert_eq!(home.working().as_deref(), Some("0.2.0"));
    assert_eq!(
        next_start(&home, &System, "0.1.1"),
        Recovered::RolledBack {
            version: v("0.2.0"),
            reason: Rollback::Interrupted
        }
    );
    assert_eq!(home.working().as_deref(), Some("0.1.1"));
    assert_eq!(state(&home).refused_versions[0].reason, "interrupted");
}

/// The link mode: the one moment without `bin` is between the conversion's two renames; the next start (or the
/// helper's way back) puts a link to the old version there.
#[cfg(unix)]
#[test]
fn a_helper_that_dies_mid_link_leaves_a_working_bin_but_for_the_conversions_window() {
    for (point, outcome) in [
        (
            "before-exchange",
            Recovered::NotSwapped {
                version: v("0.2.0"),
            },
        ),
        (
            "link-window",
            Recovered::NotSwapped {
                version: v("0.2.0"),
            },
        ),
        (
            "after-link",
            Recovered::Installed {
                version: v("0.2.0"),
            },
        ),
        (
            "after-restart",
            Recovered::Installed {
                version: v("0.2.0"),
            },
        ),
    ] {
        let (home, _) = handed_over("apply-die-link");
        die_at(&home, Mode::Link, &NoExchange, point, 1);
        let running = home.working().unwrap_or_else(|| {
            assert_eq!(point, "link-window");
            "0.1.1".to_owned()
        });
        assert_eq!(next_start(&home, &NoExchange, &running), outcome, "{point}");
        assert_eq!(home.working().as_deref(), Some(running.as_str()), "{point}");
        if matches!(outcome, Recovered::Installed { .. }) {
            assert_eq!(
                fs::read_link(home.layout.bin_previous()).unwrap(),
                Path::new("versions/0.1.1/bin")
            );
        }
        assert!(!home.layout.root.join("bin.next").exists(), "{point}");
    }
}

/// Program by program (Windows): between renaming a program aside and putting the new one in its place that one
/// program is missing; at every other point `bin` works. The next start puts back what was renamed aside.
#[test]
fn a_helper_that_dies_mid_files_is_put_back() {
    // Every entry of the new bin is placed; those the old bin had too are renamed aside first.
    let (counted, _) = handed_over("apply-files-count");
    let names: Vec<_> = fs::read_dir(prepared_bin(&counted.layout, &v("0.2.0")))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let placed = names.len();
    let asides = names
        .iter()
        .filter(|name| fs::symlink_metadata(counted.layout.bin().join(name)).is_ok())
        .count();
    for (point, count) in [("after-aside", asides), ("after-place", placed)] {
        for n in 1..=count {
            let (home, _) = handed_over("apply-die-files");
            die_at(&home, Mode::Files, &System, point, n);
            let outcome = next_start(&home, &System, "0.1.1");
            assert_eq!(
                outcome,
                Recovered::RolledBack {
                    version: v("0.2.0"),
                    reason: Rollback::Interrupted
                },
                "{point} {n}"
            );
            assert_eq!(home.working().as_deref(), Some("0.1.1"), "{point} {n}");
            assert_eq!(home.live().as_deref(), Some("0.1.1"), "{point} {n}");
        }
    }
    // All of them in place, the helper dead before the restart: the new version runs at the next start.
    let (home, _) = handed_over("apply-die-files-end");
    die_at(&home, Mode::Files, &System, "after-restart", 1);
    assert_eq!(
        next_start(&home, &System, "0.2.0"),
        Recovered::Installed {
            version: v("0.2.0")
        }
    );
    assert_eq!(home.working().as_deref(), Some("0.2.0"));
}

#[derive(Default)]
struct Launches {
    calls: RefCell<Vec<(PathBuf, Vec<String>)>>,
    fail: bool,
}

impl Launch for Launches {
    fn launch(&self, program: &Path, args: &[String]) -> io::Result<()> {
        self.calls
            .borrow_mut()
            .push((program.to_path_buf(), args.to_vec()));
        if self.fail {
            Err(io::Error::other("no"))
        } else {
            Ok(())
        }
    }
}

/// The supervisor's side: the job, the helper `devtab update apply <version>`, and the code to leave with.
#[test]
fn the_supervisor_hands_over_to_its_helper() {
    let home = Home::installed("hand-over", "0.1.1", true);
    let offer = home.prepared("0.2.0", HERE);
    let launches = Launches::default();
    assert_eq!(
        hand_over(&home.layout, &offer, &v("0.1.1"), PID, &launches).unwrap(),
        EXIT_RESTART_FOR_UPDATE
    );
    assert_eq!(
        *launches.calls.borrow(),
        [(
            helper_program(&home.layout, &v("0.2.0")),
            vec!["update".to_owned(), "apply".to_owned(), "0.2.0".to_owned()]
        )]
    );
    if sys::HELPER_COPIED {
        assert!(
            helper_program(&home.layout, &v("0.2.0")).is_file(),
            "the copy beside the download"
        );
    } else {
        assert_eq!(
            helper_program(&home.layout, &v("0.2.0")),
            home.layout.bin().join("devtab")
        );
    }
    let job = Job::read(&home.layout, &v("0.2.0")).unwrap().unwrap();
    assert_eq!(
        (job.step, job.supervisor_pid, job.from.clone()),
        (Step::HandedOver, PID, v("0.1.1"))
    );
    assert_eq!(job.sha256, offer.statement.sha256);

    // The helper cannot be started: no job is left.
    let failing = Launches {
        fail: true,
        ..Launches::default()
    };
    assert!(matches!(
        hand_over(&home.layout, &offer, &v("0.1.1"), PID, &failing),
        Err(HandOverError::Helper(_))
    ));
    assert_eq!(Job::read(&home.layout, &v("0.2.0")).unwrap(), None);

    // A version not prepared is not handed over.
    let other = crate::testing::install::offer_of("0.3.0", HERE, b"x");
    assert!(matches!(
        hand_over(&home.layout, &other, &v("0.1.1"), PID, &launches),
        Err(HandOverError::NotPrepared)
    ));
    assert_eq!(Job::read(&home.layout, &v("0.3.0")).unwrap(), None);
}

/// At a start without a job, leftovers go and nothing else changes; a job only handed over is dropped and the
/// version stays prepared.
#[test]
fn a_start_without_an_installation_under_way_tidies() {
    let home = Home::installed("recover-none", "0.1.1", true);
    fs::write(home.layout.bin().join("devtabd.old-0.1.0"), "x").unwrap();
    assert_eq!(next_start(&home, &System, "0.1.1"), Recovered::Nothing);
    assert!(!home.layout.bin().join("devtabd.old-0.1.0").exists());

    let (home, _) = handed_over("recover-handed");
    assert_eq!(
        next_start(&home, &System, "0.1.1"),
        Recovered::NotSwapped {
            version: v("0.2.0")
        }
    );
    assert_eq!(
        marker(&prepared_bin(&home.layout, &v("0.2.0"))).as_deref(),
        Some("0.2.0")
    );
    for (reason, code) in [
        (Rollback::NotHealthy, "not-healthy"),
        (Rollback::RestartFailed(String::new()), "restart-failed"),
        (Rollback::SwapFailed(String::new()), "swap-failed"),
        (Rollback::Interrupted, "interrupted"),
    ] {
        assert_eq!(reason.code(), code);
    }
}

/// A version that takes the question and never answers it is not healthy: the health wait ends without its answer.
#[test]
fn a_silent_version_is_rolled_back() {
    let (home, _) = handed_over("apply-silent");
    let world = World::new(&home, Behaviour::NewIsSilent, "0.1.1", "0.2.0", PID).handed_over();
    let clock = ManualClock::new(0);
    let outcome = run(&home, &world, &clock, sys::swap_mode(), &System).unwrap();
    assert_eq!(
        outcome,
        Applied::RolledBack {
            version: v("0.2.0"),
            reason: Rollback::NotHealthy
        }
    );
    assert_eq!(clock.paused.get(), HEALTH_WAIT_MS);
    assert_eq!(home.working().as_deref(), Some("0.1.1"));
}

/// The supervisor that handed over and went silent is not gone: nothing is replaced under it, and the helper gives up.
#[test]
fn a_silent_supervisor_is_not_gone() {
    let (home, _) = handed_over("apply-stays-silent");
    let world = World::new(&home, Behaviour::Healthy, "0.1.1", "0.2.0", PID).gone_silent();
    let clock = ManualClock::new(0);
    assert!(matches!(
        run(&home, &world, &clock, sys::swap_mode(), &System),
        Err(ApplyError::SupervisorStays)
    ));
    assert_eq!(clock.paused.get(), GONE_WAIT_MS);
    assert_eq!(home.working().as_deref(), Some("0.1.1"));
    assert!(world.calls.borrow().is_empty());
}

/// A version that answers while its server never runs is not healthy: a supervisor whose server cannot start ends
/// soon after, and the helper could not reach the old one then.
#[test]
fn a_version_whose_server_never_runs_is_rolled_back() {
    let (home, _) = handed_over("apply-no-server");
    let world =
        World::new(&home, Behaviour::NewServerNeverRuns, "0.1.1", "0.2.0", PID).handed_over();
    let clock = ManualClock::new(0);
    let outcome = run(&home, &world, &clock, sys::swap_mode(), &System).unwrap();
    assert_eq!(
        outcome,
        Applied::RolledBack {
            version: v("0.2.0"),
            reason: Rollback::NotHealthy
        }
    );
    assert_eq!(clock.paused.get(), HEALTH_WAIT_MS);
    assert_eq!(HEALTH_WAIT_MS, 120_000);
    assert_eq!(home.working().as_deref(), Some("0.1.1"));
}

/// The new version rewrote `config.toml` as it started; taken back, the old one finds its own file again.
#[test]
fn a_rollback_puts_back_the_files_the_new_version_rewrote() {
    let (home, _) = handed_over("apply-state-back");
    std::fs::write(home.layout.config(), "version = 1\n").unwrap();
    let world = World::new(&home, Behaviour::NewNeverAnswers, "0.1.1", "0.2.0", PID)
        .handed_over()
        .rewriting();
    let outcome = run(
        &home,
        &world,
        &ManualClock::new(0),
        sys::swap_mode(),
        &System,
    )
    .unwrap();
    assert!(matches!(outcome, Applied::RolledBack { .. }), "{outcome:?}");
    assert_eq!(
        std::fs::read_to_string(home.layout.config()).unwrap(),
        "version = 1\n"
    );
    assert!(!home.layout.updates().join("0.2.0").exists());
}

/// A healthy installation keeps the new version's files and leaves no copy behind.
#[test]
fn a_healthy_installation_leaves_nothing_behind() {
    let (home, _) = handed_over("apply-state-gone");
    std::fs::write(home.layout.config(), "version = 1\n").unwrap();
    let world = World::new(&home, Behaviour::Healthy, "0.1.1", "0.2.0", PID)
        .handed_over()
        .rewriting();
    let outcome = run(
        &home,
        &world,
        &ManualClock::new(0),
        sys::swap_mode(),
        &System,
    )
    .unwrap();
    assert!(matches!(outcome, Applied::Installed { .. }), "{outcome:?}");
    assert_eq!(
        std::fs::read_to_string(home.layout.config()).unwrap(),
        "version = 2\n"
    );
    assert!(!home.layout.updates().join("0.2.0").exists());
    assert!(!crate::install::state_before::folder(&home.layout, &v("0.2.0")).exists());
}

/// A helper that died after the restart of a version that did not stay: the next start (the old version) swaps
/// back and puts the files back.
#[test]
fn a_helper_that_died_leaves_the_files_for_the_next_start_to_put_back() {
    let (home, _) = handed_over("apply-state-died");
    std::fs::write(home.layout.config(), "version = 1\n").unwrap();
    die_at(&home, sys::swap_mode(), &System, "after-restart", 1);
    std::fs::write(home.layout.config(), "version = 2\n").unwrap();
    assert_eq!(
        next_start(&home, &System, "0.1.1"),
        Recovered::RolledBack {
            version: v("0.2.0"),
            reason: Rollback::Interrupted
        }
    );
    assert_eq!(
        std::fs::read_to_string(home.layout.config()).unwrap(),
        "version = 1\n"
    );
    assert_eq!(home.working().as_deref(), Some("0.1.1"));
}

/// A supervisor that starts while its helper works (the service manager started the old one again right after it
/// left) leaves the job alone; once the helper has ended, the job is its to finish.
#[test]
fn a_start_while_the_helper_works_leaves_the_job_alone() {
    let (home, _) = handed_over("apply-underway");
    let held = crate::install::job::hold_helper_lock(&home.layout).unwrap();
    assert!(crate::install::job::helper_running(&home.layout));
    assert_eq!(
        next_start(&home, &System, "0.1.1"),
        Recovered::Underway {
            version: v("0.2.0")
        }
    );
    assert!(Job::read(&home.layout, &v("0.2.0")).unwrap().is_some());
    drop(held);
    assert!(!crate::install::job::helper_running(&home.layout));
    assert_eq!(
        next_start(&home, &System, "0.1.1"),
        Recovered::NotSwapped {
            version: v("0.2.0")
        }
    );
}

/// A helper that never takes its lock: the supervisor gives the hand-over up and removes the job.
#[test]
fn a_helper_that_never_starts_is_given_up() {
    let (home, _) = handed_over("apply-no-helper");
    assert!(!helper_took_over(
        &home.layout,
        &v("0.2.0"),
        std::time::Duration::ZERO
    ));
    assert_eq!(Job::read(&home.layout, &v("0.2.0")).unwrap(), None);
}

/// Letting go of the helper's lock frees it even while another descriptor of the same open file lives — which is
/// what a program another thread of the process is starting holds, between its fork and its exec (the stress run
/// below counts it): the next start then finishes the job instead of taking it for a helper still at work.
#[test]
fn the_lock_let_go_is_free_while_another_descriptor_of_it_lives() {
    let (home, _) = handed_over("apply-lock-shared");
    let held = crate::install::job::hold_helper_lock(&home.layout).unwrap();
    let copy = held.try_clone().unwrap();
    drop(held);
    assert!(!crate::install::job::helper_running(&home.layout));
    assert_eq!(
        next_start(&home, &System, "0.1.1"),
        Recovered::NotSwapped {
            version: v("0.2.0")
        }
    );
    drop(copy);
}

/// A stress run by hand, not part of the suite: the helper's lock taken and let go again and again while other
/// threads of this process start programs, as the suite's other tests do; it counts how often the lock still looks
/// held right after it was let go. `DEVTAB_LOCK_STRESS_ROUNDS` sets the rounds (20 000 by default),
/// `DEVTAB_LOCK_STRESS_STARTERS` the threads that start programs (8; 0 for none):
/// `cargo test -p devtab-update --lib -- --ignored the_lock_let_go_is_free_while_other_threads_start_programs`.
#[cfg(unix)]
#[test]
#[ignore = "a stress run by hand"]
fn the_lock_let_go_is_free_while_other_threads_start_programs() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let (home, _) = handed_over("apply-lock-stress");
    let rounds: usize = std::env::var("DEVTAB_LOCK_STRESS_ROUNDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(20_000);
    let starting: usize = std::env::var("DEVTAB_LOCK_STRESS_STARTERS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(8);
    let stop = Arc::new(AtomicBool::new(false));
    let starters: Vec<_> = (0..starting)
        .map(|_| {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut started = 0usize;
                while !stop.load(Ordering::SeqCst) {
                    let _ = std::process::Command::new("/usr/bin/true").status();
                    started += 1;
                }
                started
            })
        })
        .collect();
    let mut still_held = 0;
    for _ in 0..rounds {
        let held = crate::install::job::hold_helper_lock(&home.layout).unwrap();
        drop(held);
        if crate::install::job::helper_running(&home.layout) {
            still_held += 1;
        }
    }
    stop.store(true, Ordering::SeqCst);
    let started: usize = starters.into_iter().map(|t| t.join().unwrap()).sum();
    eprintln!(
        "the lock looked held after it was let go {still_held} times in {rounds} rounds ({started} programs started meanwhile)"
    );
    assert_eq!(still_held, 0);
}
