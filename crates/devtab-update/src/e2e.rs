//! The real transport against a server on the loopback address, as a debug build pointed there by
//! `DEVTAB_UPDATE_BASE` runs: both sources in both orders, what a request carries (spec §6), a failing source, a
//! closed port, a TLS failure, a body that breaks off. Nothing here waits on the clock: every failure is an answer the
//! server gives at once, or a port that refuses at once.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;

use crate::testing::{Release, Response, Server, Signer, TempDir, World, wanted};
use crate::{
    Accept, DownloadError, Endpoints, Fault, Http, Network, Platform, Reason, Source, SourceId,
    Updater, Url, Verdict,
};

fn serving(server: &Server) -> World {
    let world = World::loopback(
        server.port(),
        vec![Release::new("0.2.0", Platform::LinuxX64, &[5; 100_000])],
    );
    server.routes(&world.routes());
    world
}

fn updater(world: &World, source: Source) -> Updater {
    Updater::with_transport(
        world.signer.keyring(),
        world.endpoints.clone(),
        source,
        std::sync::Arc::new(Http::new(&world.endpoints, &Network::default()).expect("a client")),
        crate::Limits::default(),
    )
    .expect("an updater")
}

#[allow(clippy::unnecessary_wraps)] // the shape of the free space the download is given
fn plenty(_: &std::path::Path) -> std::io::Result<u64> {
    Ok(u64::MAX)
}

/// Both sources, both orders, the check and the download over real connections; the archive lands whole.
#[test]
fn both_sources_check_and_download_in_both_orders() {
    for source in [Source::Auto, Source::Github] {
        let server = Server::start();
        let world = serving(&server);
        let updater = updater(&world, source);
        let outcome = updater.check(&wanted("0.1.1", Platform::LinuxX64));
        let offer = outcome.offer().expect("an offer").clone();
        assert_eq!(offer.source, source.order()[0]);
        let state = TempDir::new("e2e");
        let landed = updater
            .download(
                &offer,
                state.path(),
                &plenty,
                &mut |_, _| {},
                &AtomicBool::new(false),
            )
            .expect("downloaded");
        assert_eq!(landed.source, offer.source);
        assert_eq!(
            std::fs::read(&landed.path).unwrap(),
            world.releases[0].bytes
        );
    }
}

/// §6, as a test: every request the check and the download make is a bare `GET` with `Host`, `User-Agent:
/// devtab-companion` and one `Accept` — no version, no platform, no query but GitHub's `per_page`, no cookie (the
/// service sets one; it never comes back), no body. Red by adding anything to the request.
#[test]
fn every_request_carries_nothing_but_the_get() {
    for source in [Source::Auto, Source::Github] {
        let server = Server::start();
        let world = serving(&server);
        server.route(
            &world.endpoints.manifest_url().unwrap(),
            Response::ok(world.signer.manifest(&world.endpoints, &world.releases))
                .with_header("Set-Cookie", "visitor=1; Path=/"),
        );
        let updater = updater(&world, source);
        let offer = updater
            .check(&wanted("0.1.1", Platform::LinuxX64))
            .offer()
            .cloned()
            .expect("an offer");
        // The other source's list and file too: the first source's file is broken off.
        server.route(
            &match offer.source {
                SourceId::Service => world.service_url(&world.releases[0]),
                SourceId::Github => world.objects_url(&world.releases[0].file()),
            },
            Response::ok(b"short".to_vec()),
        );
        let state = TempDir::new("e2e-request");
        updater
            .download(
                &offer,
                state.path(),
                &plenty,
                &mut |_, _| {},
                &AtomicBool::new(false),
            )
            .expect("from the other source");
        if source == Source::Auto {
            // The service's Set-Cookie came back with nothing: GitHub's requests followed it.
            assert!(
                updater
                    .check(&wanted("0.1.1", Platform::LinuxX64))
                    .offer()
                    .is_some()
            );
        }
        let requests = server.requests();
        assert!(requests.len() >= 5, "{requests:?}");
        let host = format!("127.0.0.1:{}", server.port());
        for request in &requests {
            assert_eq!(request.method, "GET", "{request:?}");
            assert!(request.body.is_empty());
            let accept = if request.target.starts_with("/downloads/") {
                Accept::Json
            } else if request.target.starts_with("/github/releases") {
                assert_eq!(request.target, "/github/releases?per_page=10");
                Accept::GithubJson
            } else {
                assert!(!request.target.contains('?'), "{}", request.target);
                Accept::Bytes
            };
            let mut headers = request.headers.clone();
            headers.sort();
            assert_eq!(
                headers,
                [
                    ("accept".to_owned(), accept.value().to_owned()),
                    ("host".to_owned(), host.clone()),
                    ("user-agent".to_owned(), "devtab-companion".to_owned()),
                ],
                "{}",
                request.target
            );
        }
    }
}

/// A source that answers 503, or a body over the limit sent without a length, is left for the other over a real
/// connection; a source whose file breaks off mid-way is left for the other's file.
#[test]
fn a_failing_source_is_left_over_a_real_connection() {
    let server = Server::start();
    let world = serving(&server);
    server.route(
        &world.endpoints.manifest_url().unwrap(),
        Response::status(503),
    );
    let outcome = updater(&world, Source::Auto).check(&wanted("0.1.1", Platform::LinuxX64));
    let offer = outcome.offer().expect("GitHub's offer");
    assert_eq!(
        (offer.source, offer.fell_over),
        (SourceId::Github, Some(Reason::Http(503)))
    );

    let mut long = b"[".to_vec();
    long.resize(1024 * 1024 + 10, b' ');
    server.route(
        &world.endpoints.releases_url(10).unwrap(),
        Response::chunked(long),
    );
    server.routes(&world.service_routes());
    let outcome = updater(&world, Source::Github).check(&wanted("0.1.1", Platform::LinuxX64));
    let offer = outcome.offer().expect("the service's offer").clone();
    assert_eq!(
        (offer.source, offer.fell_over),
        (SourceId::Service, Some(Reason::BadBody))
    );

    // The service's file announces more than it sends and closes: broken off, so GitHub's is fetched — whose list
    // is over the limit now, so the download fails with both faults.
    server.route(
        &world.service_url(&world.releases[0]),
        Response::ok(vec![5; 50_000]).breaking(std::io::ErrorKind::ConnectionReset),
    );
    let state = TempDir::new("e2e-broken");
    assert_eq!(
        updater(&world, Source::Github).download(
            &offer,
            state.path(),
            &plenty,
            &mut |_, _| {},
            &AtomicBool::new(false)
        ),
        Err(DownloadError::Failed(vec![
            (SourceId::Service, Fault::Reason(Reason::Connection)),
            (SourceId::Github, Fault::Reason(Reason::BadBody)),
        ]))
    );
}

/// A port nothing listens on refuses at once: both sources fail as `connection`, and the check failed.
#[test]
fn a_closed_port_is_a_connection_failure() {
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let world = World::loopback(port, Vec::new());
    let outcome = updater(&world, Source::Auto).check(&wanted("0.1.1", Platform::LinuxX64));
    assert_eq!(outcome.verdict, Verdict::Failed);
    assert!(
        outcome
            .asked
            .iter()
            .all(|a| a.failed == Some(Reason::Connection)),
        "{outcome:?}"
    );
}

/// https to a server that answers in plain text: the secure connection fails, and says so. The server reads the
/// client's first bytes and answers at once.
#[test]
fn a_secure_connection_that_fails_is_tls() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut hello = [0; 512];
            let _ = stream.read(&mut hello);
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
        }
    });
    let endpoints = Endpoints::new(
        Some(&format!("https://127.0.0.1:{port}")),
        Some(&format!("https://127.0.0.1:{port}/github/releases")),
        &[&format!("127.0.0.1:{port}")],
        false,
    )
    .unwrap();
    let updater = Updater::with_transport(
        Signer::new().keyring(),
        endpoints.clone(),
        Source::Auto,
        std::sync::Arc::new(Http::new(&endpoints, &Network::default()).unwrap()),
        crate::Limits::default(),
    )
    .unwrap();
    let outcome = updater.check(&wanted("0.1.1", Platform::LinuxX64));
    server.join().unwrap();
    assert_eq!(outcome.verdict, Verdict::Failed);
    assert!(
        outcome.asked.iter().all(|a| a.failed == Some(Reason::Tls)),
        "{outcome:?}"
    );
}

/// A client of production-shaped addresses refuses plain http even before the allow-list would: reqwest's own wall.
#[test]
fn a_client_of_https_addresses_does_not_speak_plain_http() {
    let server = Server::start();
    let endpoints = crate::testing::https_endpoints();
    let http = Http::new(&endpoints, &Network::default()).unwrap();
    let url = Url::parse(&format!("http://127.0.0.1:{}/x", server.port())).unwrap();
    assert!(crate::Transport::get(&http, &url, Accept::Bytes).is_err());
    assert_eq!(server.connections(), 0);
}
