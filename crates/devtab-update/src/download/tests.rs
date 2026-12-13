//! Steps 5 and 6 through the seam: the free space, the `.part`, the size and the sha256 as the bytes stream, and the
//! same file from the other source when the first's is not the statement's (the sixth row of §1.3), in both orders.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::*;
use crate::endpoints::Source;
use crate::testing::{Release, Response, Scripted, TempDir, World, wanted};
use crate::transport::TransportError;
use crate::{Platform, Url};

const ORDERS: [Source; 2] = [Source::Auto, Source::Github];

fn world() -> World {
    World::https(vec![Release::new(
        "0.2.0",
        Platform::LinuxX64,
        &[7; 300_000],
    )])
}

#[allow(clippy::unnecessary_wraps)] // the shape of the free space the download is given
fn plenty(_: &Path) -> io::Result<u64> {
    Ok(u64::MAX)
}

/// The offer the check makes in `source`'s order, from its first source.
fn offer(world: &World, source: Source, transport: &Arc<Scripted>) -> Offer {
    let offer = world
        .updater(source, transport.clone())
        .check(&wanted("0.1.1", Platform::LinuxX64))
        .offer()
        .cloned()
        .expect("an offer");
    assert_eq!(offer.source, source.order()[0]);
    offer
}

/// Where `source` serves the archive's bytes, after GitHub's redirect.
fn bytes_url(world: &World, source: SourceId) -> Url {
    match source {
        SourceId::Service => world.service_url(&world.releases[0]),
        SourceId::Github => world.objects_url(&world.releases[0].file()),
    }
}

fn download(
    world: &World,
    source: Source,
    transport: &Arc<Scripted>,
    offer: &Offer,
    state: &Path,
) -> Result<Downloaded, DownloadError> {
    world.updater(source, transport.clone()).download(
        offer,
        state,
        &plenty,
        &mut |_, _| {},
        &AtomicBool::new(false),
    )
}

fn nothing_left(state: &Path, offer: &Offer) {
    let into = place(state, offer);
    assert!(!into.exists(), "{}", into.display());
    assert!(!part_of(&into).exists());
}

#[test]
fn a_verified_download_lands_whole_in_its_place() {
    let world = world();
    for source in ORDERS {
        let state = TempDir::new("download-whole");
        let transport = Arc::new(Scripted::of(&world.routes()));
        let offer = offer(&world, source, &transport);
        let mut seen = Vec::new();
        let landed = world
            .updater(source, transport.clone())
            .download(
                &offer,
                state.path(),
                &plenty,
                &mut |got, total| seen.push((got, total)),
                &AtomicBool::new(false),
            )
            .expect("downloaded");
        let into = state
            .path()
            .join("updates")
            .join("0.2.0")
            .join("devtab-0.2.0-linux-x86_64.tar.gz");
        assert_eq!(
            landed,
            Downloaded {
                path: into.clone(),
                source: source.order()[0],
                failed: Vec::new(),
            }
        );
        assert_eq!(fs::read(&into).unwrap(), world.releases[0].bytes);
        assert!(!part_of(&into).exists());
        assert_eq!(seen.last(), Some(&(300_000, 300_000)));
        let meta = fs::metadata(&into).unwrap();
        assert_eq!(
            devtab_companion_api::platform::mode_bits(&meta) & 0o777,
            0o600
        );
        // Asked again: what is there is the statement's, and nothing is fetched.
        let before = transport.asked().len();
        let again = download(&world, source, &transport, &offer, state.path()).expect("kept");
        assert_eq!(again.path, into);
        assert_eq!(transport.asked().len(), before);
    }
}

/// Step 5: three times the archive must be free on the state folder's volume, or nothing is asked. Red by checking
/// once the size.
#[test]
fn too_little_free_space_is_disk_low_before_any_request() {
    let world = world();
    let state = TempDir::new("download-disk");
    let transport = Arc::new(Scripted::of(&world.routes()));
    let offer = offer(&world, Source::Auto, &transport);
    let before = transport.asked().len();
    let updater = world.updater(Source::Auto, transport.clone());
    let expected = state.path().to_path_buf();
    let free_space = |free: u64| {
        let expected = expected.clone();
        move |path: &Path| -> io::Result<u64> {
            assert_eq!(path, expected);
            Ok(free)
        }
    };
    assert_eq!(
        updater.download(
            &offer,
            state.path(),
            &free_space(899_999),
            &mut |_, _| {},
            &AtomicBool::new(false)
        ),
        Err(DownloadError::DiskLow {
            need: 900_000,
            free: 899_999
        })
    );
    assert_eq!(transport.asked().len(), before);
    assert!(!state.path().join(UPDATES_DIR).exists());
    assert_eq!(
        updater.download(
            &offer,
            state.path(),
            &|_: &Path| -> io::Result<u64> {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            },
            &mut |_, _| {},
            &AtomicBool::new(false)
        ),
        Err(DownloadError::FreeSpace(io::ErrorKind::PermissionDenied))
    );
    assert!(
        updater
            .download(
                &offer,
                state.path(),
                &free_space(900_000),
                &mut |_, _| {},
                &AtomicBool::new(false)
            )
            .is_ok()
    );
}

/// The sixth row of §1.3: a file whose bytes are not the statement's — another sha256, longer (announced or not),
/// shorter, broken off — is deleted, and the same file is fetched from the other source and held to the same
/// statement. Red by keeping the first source's file, or by not asking the other.
#[test]
fn a_file_that_is_not_the_statements_is_fetched_from_the_other_source() {
    let world = world();
    let real = world.releases[0].bytes.clone();
    let mut flipped = real.clone();
    flipped[1000] ^= 1;
    let mut longer = real.clone();
    longer.extend_from_slice(&[7; 10]);
    let shorter = real[..299_999].to_vec();
    for source in ORDERS {
        let [first, second] = source.order();
        for (response, fault) in [
            (Response::ok(flipped.clone()), Fault::Sha256),
            (Response::ok(longer.clone()), Fault::Longer),
            (Response::chunked(longer.clone()), Fault::Longer),
            (Response::ok(shorter.clone()), Fault::Shorter),
            (
                Response::ok(shorter.clone()).breaking(io::ErrorKind::ConnectionReset),
                Fault::Reason(Reason::Connection),
            ),
            (
                Response::ok(shorter.clone()).breaking(io::ErrorKind::TimedOut),
                Fault::Reason(Reason::Timeout),
            ),
            (Response::status(503), Fault::Reason(Reason::Http(503))),
        ] {
            let state = TempDir::new("download-other");
            let transport = Arc::new(Scripted::of(&world.routes()));
            let offer = offer(&world, source, &transport);
            transport.route(bytes_url(&world, first).as_str(), response);
            let landed = download(&world, source, &transport, &offer, state.path())
                .unwrap_or_else(|e| panic!("{source:?} {fault:?}: {e}"));
            assert_eq!(landed.source, second, "{source:?} {fault:?}");
            assert_eq!(landed.failed, [(first, fault)], "{source:?}");
            assert_eq!(fs::read(&landed.path).unwrap(), real);
            assert!(!part_of(&landed.path).exists());
            assert!(transport.was_asked(bytes_url(&world, second).as_str()));
        }
    }
}

/// Neither source gives the statement's bytes: the download fails with each source's fault, and nothing is left.
#[test]
fn neither_source_with_the_statements_bytes_is_a_failed_download() {
    let world = world();
    for source in ORDERS {
        let [first, second] = source.order();
        let state = TempDir::new("download-none");
        let transport = Arc::new(Scripted::of(&world.routes()));
        let offer = offer(&world, source, &transport);
        transport.route(
            bytes_url(&world, first).as_str(),
            Response::ok(b"forged".to_vec()),
        );
        transport.fail(bytes_url(&world, second).as_str(), TransportError::Timeout);
        assert_eq!(
            download(&world, source, &transport, &offer, state.path()),
            Err(DownloadError::Failed(vec![
                (first, Fault::Shorter),
                (second, Fault::Reason(Reason::Timeout)),
            ]))
        );
        nothing_left(state.path(), &offer);
    }
}

/// The other source does not list the file (GitHub), or its list cannot be had: said, nothing left.
#[test]
fn the_other_source_without_the_file_is_said() {
    let world = world();
    let state = TempDir::new("download-missing");
    let transport = Arc::new(Scripted::of(&world.routes()));
    let offer = offer(&world, Source::Auto, &transport);
    transport.route(
        bytes_url(&world, SourceId::Service).as_str(),
        Response::status(404),
    );
    transport.route(
        world.endpoints.releases_url(10).unwrap().as_str(),
        Response::ok("[]"),
    );
    assert_eq!(
        download(&world, Source::Auto, &transport, &offer, state.path()),
        Err(DownloadError::Failed(vec![
            (SourceId::Service, Fault::Reason(Reason::Http(404))),
            (SourceId::Github, Fault::Missing),
        ]))
    );
    transport.route(
        world.endpoints.releases_url(10).unwrap().as_str(),
        Response::rate_limited(),
    );
    assert_eq!(
        download(&world, Source::Auto, &transport, &offer, state.path()),
        Err(DownloadError::Failed(vec![
            (SourceId::Service, Fault::Reason(Reason::Http(404))),
            (SourceId::Github, Fault::Reason(Reason::RateLimited)),
        ]))
    );
    // The list names the file at an address off the list: never asked.
    let mut value: serde_json::Value = serde_json::from_str(&world.release_list()).unwrap();
    value[0]["assets"][0]["browser_download_url"] = "https://evil.example/devtab.tar.gz".into();
    transport.route(
        world.endpoints.releases_url(10).unwrap().as_str(),
        Response::ok(value.to_string()),
    );
    assert_eq!(
        download(&world, Source::Auto, &transport, &offer, state.path()),
        Err(DownloadError::Failed(vec![
            (SourceId::Service, Fault::Reason(Reason::Http(404))),
            (SourceId::Github, Fault::Reason(Reason::Host)),
        ]))
    );
    assert_eq!(transport.asked_host("evil.example"), 0);
    nothing_left(state.path(), &offer);
    assert_eq!(Fault::Missing.code(), "missing");
    assert_eq!(Fault::Sha256.code(), "sha256");
    assert_eq!(Fault::Longer.code(), "longer");
    assert_eq!(Fault::Shorter.code(), "shorter");
    assert_eq!(Fault::Reason(Reason::Http(404)).code(), "http-404");
}

/// Asked to stop: nothing left, the other source not asked.
#[test]
fn a_cancelled_download_leaves_nothing() {
    let world = world();
    let state = TempDir::new("download-cancel");
    let transport = Arc::new(Scripted::of(&world.routes()));
    let offer = offer(&world, Source::Auto, &transport);
    assert_eq!(
        world.updater(Source::Auto, transport.clone()).download(
            &offer,
            state.path(),
            &plenty,
            &mut |_, _| {},
            &AtomicBool::new(true)
        ),
        Err(DownloadError::Cancelled)
    );
    nothing_left(state.path(), &offer);
    assert_eq!(transport.asked_host("api.github.example"), 0);
}

/// A state folder that cannot hold the download: a write error, not a reason to ask the other source.
#[test]
fn a_folder_that_cannot_be_written_is_a_write_error() {
    let world = world();
    let state = TempDir::new("download-write");
    let not_a_folder = state.path().join("file");
    fs::write(&not_a_folder, b"x").unwrap();
    let transport = Arc::new(Scripted::of(&world.routes()));
    let offer = offer(&world, Source::Auto, &transport);
    let before = transport.asked().len();
    assert!(matches!(
        download(&world, Source::Auto, &transport, &offer, &not_a_folder),
        Err(DownloadError::Write(_))
    ));
    assert_eq!(transport.asked().len(), before);
}

/// A `.part` left by an earlier run, and a wrong file where the archive goes, are replaced, never trusted.
#[test]
fn what_an_earlier_run_left_is_replaced() {
    let world = world();
    let state = TempDir::new("download-stale");
    let transport = Arc::new(Scripted::of(&world.routes()));
    let offer = offer(&world, Source::Auto, &transport);
    let into = place(state.path(), &offer);
    fs::create_dir_all(into.parent().unwrap()).unwrap();
    fs::write(part_of(&into), b"left over").unwrap();
    fs::write(&into, vec![9; 300_000]).unwrap();
    let landed = download(&world, Source::Auto, &transport, &offer, state.path()).unwrap();
    assert_eq!(fs::read(&landed.path).unwrap(), world.releases[0].bytes);
    assert!(!part_of(&into).exists());
    assert!(transport.was_asked(bytes_url(&world, SourceId::Service).as_str()));
}

/// A build given one source has no other to fetch the file from: the first's fault is the download's.
#[test]
fn a_build_with_one_source_fetches_from_it_alone() {
    for only in [SourceId::Service, SourceId::Github] {
        let world = world().only(only);
        let state = TempDir::new("download-one");
        let transport = Arc::new(Scripted::of(&world.routes()));
        let offer = world
            .updater(Source::Auto, transport.clone())
            .check(&wanted("0.1.1", Platform::LinuxX64))
            .offer()
            .cloned()
            .expect("an offer");
        assert_eq!(offer.source, only);
        transport.route(
            bytes_url(&world, only).as_str(),
            Response::ok(vec![1; 300_000]),
        );
        assert_eq!(
            download(&world, Source::Auto, &transport, &offer, state.path()),
            Err(DownloadError::Failed(vec![(only, Fault::Sha256)]))
        );
        assert!(!transport.was_asked(bytes_url(&world, only.other()).as_str()));
        assert_eq!(
            transport.asked_host(if only == SourceId::Service {
                "api.github.example"
            } else {
                "releases.example"
            }),
            0
        );
        nothing_left(state.path(), &offer);
    }
}

#[test]
fn a_download_error_says_what_happened() {
    assert_eq!(
        DownloadError::Failed(vec![
            (SourceId::Service, Fault::Sha256),
            (SourceId::Github, Fault::Reason(Reason::Timeout)),
        ])
        .to_string(),
        "no source gave the signed file (service: sha256, github: timeout)"
    );
    assert_eq!(
        DownloadError::DiskLow { need: 3, free: 1 }.to_string(),
        "3 bytes must be free, 1 are"
    );
}
