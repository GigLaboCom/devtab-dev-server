//! The check through the seam: every row of the table of §1.3, in both orders, and the guard of §3 step 4.
//!
//! The world is two sources on reserved names serving the same signed releases ([`World::https`]); one row breaks the
//! first source of the order in its way, and the test reads what was asked, what was offered and from where.

use std::sync::Arc;

use super::*;
use crate::testing::{Release, Response, Scripted, Signer, World, https_endpoints, wanted};
use crate::transport::TransportError;

const ORDERS: [Source; 2] = [Source::Auto, Source::Github];

fn world() -> World {
    World::https(vec![
        Release::new("0.2.0", Platform::LinuxX64, b"the archive of 0.2.0"),
        Release::new("0.2.0", Platform::MacosAarch64, b"the mac archive of 0.2.0"),
    ])
}

/// The address of `source`'s first request: the manifest or the release list.
fn first_request(world: &World, source: SourceId) -> Url {
    match source {
        SourceId::Service => world.endpoints.manifest_url().unwrap(),
        SourceId::Github => world
            .endpoints
            .releases_url(Limits::default().per_page)
            .unwrap(),
    }
}

/// How many requests went to `source`'s hosts (GitHub's API, download and object hosts are GitHub's).
fn asked_of(transport: &Scripted, source: SourceId) -> usize {
    match source {
        SourceId::Service => transport.asked_host("releases.example"),
        SourceId::Github => {
            transport.asked_host("api.github.example")
                + transport.asked_host("github.example")
                + transport.asked_host("objects.github.example")
        }
    }
}

fn check(world: &World, source: Source, transport: &Arc<Scripted>) -> Outcome {
    world
        .updater(source, transport.clone())
        .check(&wanted("0.1.1", Platform::LinuxX64))
}

/// A row of the table where the first source fails and the second answers: the offer comes from the second, the
/// reason is said, and both were asked.
fn assert_fell_over(world: &World, source: Source, transport: &Arc<Scripted>, reason: Reason) {
    let [first, second] = source.order();
    let outcome = check(world, source, transport);
    let offer = outcome
        .offer()
        .unwrap_or_else(|| panic!("{source:?} {reason}: {outcome:?}"));
    assert_eq!(offer.source, second, "{source:?} {reason}");
    assert_eq!(offer.version, Version::new(0, 2, 0));
    assert_eq!(offer.fell_over, Some(reason), "{source:?}");
    assert_eq!(outcome.fell_over(), Some(reason));
    assert_eq!(
        outcome.asked,
        [
            Asked {
                source: first,
                failed: Some(reason)
            },
            Asked {
                source: second,
                failed: None
            }
        ]
    );
    assert_eq!(outcome.answered_by(), Some(second));
}

/// Row 1: no connection in its time, no answer in its time, a name not resolved, a connection refused, TLS failed —
/// as the transport reports them; nothing waits on the clock.
#[test]
fn a_source_that_cannot_be_reached_is_left_for_the_other() {
    let world = world();
    for source in ORDERS {
        let [first, _] = source.order();
        for (error, reason) in [
            (TransportError::Timeout, Reason::Timeout),
            (TransportError::Dns, Reason::Dns),
            (TransportError::Connection, Reason::Connection),
            (TransportError::Tls, Reason::Tls),
        ] {
            let transport = Arc::new(Scripted::of(&world.routes()));
            transport.fail(first_request(&world, first).as_str(), error);
            assert_fell_over(&world, source, &transport, reason);
        }
    }
}

/// Row 2: 5xx, 429, GitHub's 403 with its limit spent — and any other status but 200.
#[test]
fn a_source_that_answers_an_error_is_left_for_the_other() {
    let world = world();
    for source in ORDERS {
        let [first, _] = source.order();
        for (response, reason) in [
            (Response::status(503), Reason::Http(503)),
            (Response::status(500), Reason::Http(500)),
            (Response::status(502), Reason::Http(502)),
            (Response::status(429), Reason::RateLimited),
            (Response::rate_limited(), Reason::RateLimited),
            (Response::status(403), Reason::Http(403)),
            (Response::status(401), Reason::Http(401)),
        ] {
            let transport = Arc::new(Scripted::of(&world.routes()));
            transport.route(first_request(&world, first).as_str(), response);
            assert_fell_over(&world, source, &transport, reason);
        }
    }
}

/// Row 3: 404 of the manifest (the slug not registered) or of the list.
#[test]
fn a_source_without_its_manifest_is_left_for_the_other() {
    let world = world();
    for source in ORDERS {
        let [first, _] = source.order();
        let transport = Arc::new(Scripted::of(&world.routes()));
        transport.route(first_request(&world, first).as_str(), Response::status(404));
        assert_fell_over(&world, source, &transport, Reason::Http(404));
    }
}

/// Row 4: a body that is not JSON (a captive portal, a CDN's error page), not the shape, or over 256 KiB — announced
/// or not.
#[test]
fn a_source_whose_body_is_not_its_shape_is_left_for_the_other() {
    let world = world();
    let mut over = br#"{"versions":[]}"#.to_vec();
    over.resize(256 * 1024 + 1, b' ');
    let mut over_list = b"[]".to_vec();
    over_list.resize(1024 * 1024 + 1, b' ');
    for source in ORDERS {
        let [first, _] = source.order();
        let too_long = match first {
            SourceId::Service => over.clone(),
            SourceId::Github => over_list.clone(),
        };
        for response in [
            Response::ok("<html><body>Sign in to the network</body></html>"),
            Response::ok(r#"{"error":"not found"}"#),
            Response::ok(if first == SourceId::Service {
                "[]"
            } else {
                "{}"
            }),
            Response::ok(too_long.clone()),
            Response::chunked(too_long.clone()),
        ] {
            let transport = Arc::new(Scripted::of(&world.routes()));
            transport.route(first_request(&world, first).as_str(), response);
            assert_fell_over(&world, source, &transport, Reason::BadBody);
        }
    }
    // At the limit, a body is read.
    let mut at = br#"{"versions":[]}"#.to_vec();
    at.resize(256 * 1024, b' ');
    let transport = Arc::new(Scripted::of(&world.routes()));
    transport.route(
        world.endpoints.manifest_url().unwrap().as_str(),
        Response::ok(at),
    );
    let outcome = check(&world, Source::Auto, &transport);
    assert_eq!(
        outcome.verdict,
        Verdict::NothingNewer {
            source: SourceId::Service
        }
    );
    // GitHub's list has its own limit, 1 MiB: a list over 256 KiB and at that limit is read.
    let mut long_list = b"[]".to_vec();
    long_list.resize(1024 * 1024, b' ');
    let transport = Arc::new(Scripted::of(&world.routes()));
    transport.route(
        world.endpoints.releases_url(10).unwrap().as_str(),
        Response::ok(long_list),
    );
    let outcome = check(&world, Source::Github, &transport);
    assert_eq!(
        outcome.verdict,
        Verdict::NothingNewer {
            source: SourceId::Github
        }
    );
}

/// The release service's answer that is a redirect (it takes none) is left for GitHub, the redirect not followed.
#[test]
fn a_redirect_of_the_service_is_left_for_the_other() {
    let world = world();
    for source in ORDERS {
        let transport = Arc::new(Scripted::of(&world.routes()));
        transport.route(
            world.endpoints.manifest_url().unwrap().as_str(),
            Response::redirect("https://releases.example/moved"),
        );
        let outcome = check(&world, source, &transport);
        if source == Source::Auto {
            assert_fell_over(&world, source, &transport, Reason::Redirect);
        } else {
            // GitHub answered first: the service was never asked.
            assert_eq!(outcome.asked.len(), 1);
            assert_eq!(asked_of(&transport, SourceId::Service), 0);
        }
        assert!(!transport.was_asked("https://releases.example/moved"));
    }
}

/// Row 5: a newer version whose statement does not verify, or is by a key not held — the other source is asked (the
/// same code verifies it), the refusal is kept for `update-refused`, and a verified version there is the offer.
#[test]
fn a_forged_newer_version_is_refused_and_the_other_source_asked() {
    let world = world();
    let forger = Signer::new();
    let release = &world.releases[0];
    for source in ORDERS {
        let [first, second] = source.order();
        for (forged_by_stranger, why) in [
            (true, Rejected::UnknownKey(forger.id())),
            (false, Rejected::BadSignature(world.signer.id())),
        ] {
            let transport = Arc::new(Scripted::of(&world.routes()));
            match first {
                SourceId::Service => {
                    let mut value: serde_json::Value = serde_json::from_str(
                        &world.signer.manifest(&world.endpoints, &world.releases),
                    )
                    .unwrap();
                    let asset = &mut value["versions"][0]["assets"][0];
                    if forged_by_stranger {
                        asset["sig"] = forger
                            .sign_text(&release.statement().text().unwrap())
                            .into();
                    } else {
                        asset["size"] = 1.into();
                    }
                    transport.route(
                        world.endpoints.manifest_url().unwrap().as_str(),
                        Response::ok(value.to_string()),
                    );
                }
                SourceId::Github => {
                    let mut text = if forged_by_stranger {
                        forger.update_file(release)
                    } else {
                        world.signer.update_file(release)
                    };
                    if !forged_by_stranger {
                        text = text.replace("size 20", "size 21");
                    }
                    transport.route(
                        world
                            .objects_url(&format!("{}.update", release.file()))
                            .as_str(),
                        Response::ok(text),
                    );
                }
            }
            let outcome = check(&world, source, &transport);
            let offer = outcome.offer().expect("the other source's offer");
            assert_eq!(offer.source, second, "{source:?} {why:?}");
            assert_eq!(offer.fell_over, Some(Reason::Refused));
            assert_eq!(
                outcome.refused,
                [Refused {
                    version: Version::new(0, 2, 0),
                    source: first,
                    why: why.clone()
                }],
                "{source:?}"
            );
            assert_eq!(outcome.asked[0].failed, Some(Reason::Refused));
        }
    }
}

/// Both sources forged: nothing is offered, both refusals are kept; both answered, so the check did not fail.
#[test]
fn a_version_forged_at_both_sources_is_never_offered() {
    let mut world = world();
    let forger = Signer::new();
    let genuine = std::mem::replace(&mut world.signer, forger);
    let routes = world.routes();
    world.signer = genuine;
    for source in ORDERS {
        let transport = Arc::new(Scripted::of(&routes));
        let outcome = check(&world, source, &transport);
        assert!(
            matches!(outcome.verdict, Verdict::NothingNewer { .. }),
            "{outcome:?}"
        );
        assert_eq!(outcome.refused.len(), 2);
        assert!(
            outcome
                .refused
                .iter()
                .all(|r| matches!(r.why, Rejected::UnknownKey(_)))
        );
        assert_eq!(
            outcome.asked.iter().map(|a| a.failed).collect::<Vec<_>>(),
            [Some(Reason::Refused), Some(Reason::Refused)]
        );
    }
}

/// A newer forged version above a verified one at the first source: the other source is asked for it; when the other
/// has nothing, the first source's verified version is the offer.
#[test]
fn a_forged_version_above_a_verified_one_asks_the_other_and_keeps_the_verified() {
    let mut world = world();
    world
        .releases
        .push(Release::new("0.3.0", Platform::LinuxX64, b"0.3.0"));
    let forger = Signer::new();
    let newest = world.releases[2].clone();
    for source in ORDERS {
        let [first, second] = source.order();
        let transport = Arc::new(Scripted::of(&world.routes()));
        match first {
            SourceId::Service => {
                let mut value: serde_json::Value =
                    serde_json::from_str(&world.signer.manifest(&world.endpoints, &world.releases))
                        .unwrap();
                value["versions"][1]["assets"][0]["sig"] =
                    forger.sign_text(&newest.statement().text().unwrap()).into();
                transport.route(
                    world.endpoints.manifest_url().unwrap().as_str(),
                    Response::ok(value.to_string()),
                );
            }
            SourceId::Github => transport.route(
                world
                    .objects_url(&format!("{}.update", newest.file()))
                    .as_str(),
                Response::ok(forger.update_file(&newest)),
            ),
        }
        // The other source has 0.3.0 verified: it is the offer.
        let outcome = check(&world, source, &transport);
        let offer = outcome.offer().unwrap();
        assert_eq!(
            (offer.version.to_string(), offer.source),
            ("0.3.0".to_owned(), second)
        );
        // The other source fails: the first's verified 0.2.0 is the offer, from the first.
        transport.fail(
            first_request(&world, second).as_str(),
            TransportError::Timeout,
        );
        let outcome = check(&world, source, &transport);
        let offer = outcome.offer().unwrap();
        assert_eq!(
            (offer.version.to_string(), offer.source),
            ("0.2.0".to_owned(), first)
        );
        assert_eq!(offer.fell_over, None);
        assert_eq!(
            outcome.asked,
            [
                Asked {
                    source: first,
                    failed: Some(Reason::Refused)
                },
                Asked {
                    source: second,
                    failed: Some(Reason::Timeout)
                }
            ]
        );
        assert_eq!(outcome.answered_by(), Some(first));
    }
}

/// The last row: the answer read, nothing verified newer — the result. The other source is never asked. Red by
/// falling over on "nothing newer".
#[test]
fn nothing_newer_is_the_result_and_the_other_source_is_not_asked() {
    let world = world();
    for source in ORDERS {
        let [first, second] = source.order();
        for running in ["0.2.0", "0.3.0"] {
            let transport = Arc::new(Scripted::of(&world.routes()));
            let outcome = world
                .updater(source, transport.clone())
                .check(&wanted(running, Platform::LinuxX64));
            assert_eq!(outcome.verdict, Verdict::NothingNewer { source: first });
            assert_eq!(
                outcome.asked,
                [Asked {
                    source: first,
                    failed: None
                }]
            );
            assert_eq!(asked_of(&transport, second), 0, "{source:?}");
        }
        // A platform with nothing built in this release is nothing newer too.
        let transport = Arc::new(Scripted::of(&world.routes()));
        let outcome = world
            .updater(source, transport.clone())
            .check(&wanted("0.1.1", Platform::WindowsX64));
        assert_eq!(outcome.verdict, Verdict::NothingNewer { source: first });
        assert_eq!(asked_of(&transport, second), 0);
    }
}

/// The first source's verified offer: the other is never asked, and what was asked carried one `Accept` each.
#[test]
fn an_offer_of_the_first_source_asks_nothing_of_the_other() {
    let world = world();
    for source in ORDERS {
        let [first, second] = source.order();
        let transport = Arc::new(Scripted::of(&world.routes()));
        let outcome = check(&world, source, &transport);
        let offer = outcome.offer().unwrap();
        assert_eq!(offer.source, first);
        assert_eq!(offer.fell_over, None);
        assert_eq!(offer.file(), "devtab-0.2.0-linux-x86_64.tar.gz");
        assert_eq!(offer.size(), 20);
        assert_eq!(asked_of(&transport, second), 0);
        let asked = transport.asked();
        match first {
            SourceId::Service => {
                assert_eq!(
                    asked,
                    [(
                        world.endpoints.manifest_url().unwrap().to_string(),
                        Accept::Json
                    )]
                );
                assert_eq!(offer.location, world.service_url(&world.releases[0]));
            }
            SourceId::Github => {
                assert_eq!(asked[0].1, Accept::GithubJson);
                assert!(
                    asked[1..]
                        .iter()
                        .all(|(_, accept)| *accept == Accept::Bytes)
                );
                assert_eq!(
                    offer.location,
                    world.download_url("0.2.0", "devtab-0.2.0-linux-x86_64.tar.gz")
                );
            }
        }
    }
}

/// Both sources fail: the check failed, each reason said, nothing offered.
#[test]
fn both_sources_failing_is_a_failed_check() {
    let world = world();
    for source in ORDERS {
        let [first, second] = source.order();
        let transport = Arc::new(Scripted::of(&world.routes()));
        transport.fail(first_request(&world, first).as_str(), TransportError::Dns);
        transport.route(
            first_request(&world, second).as_str(),
            Response::status(503),
        );
        let outcome = check(&world, source, &transport);
        assert_eq!(outcome.verdict, Verdict::Failed);
        assert_eq!(outcome.answered_by(), None);
        assert_eq!(
            outcome.asked,
            [
                Asked {
                    source: first,
                    failed: Some(Reason::Dns)
                },
                Asked {
                    source: second,
                    failed: Some(Reason::Http(503))
                }
            ]
        );
    }
}

/// The first source fails, the second answers nothing newer: the check succeeded, by the second.
#[test]
fn a_failed_first_source_and_nothing_newer_at_the_second() {
    let world = world();
    for source in ORDERS {
        let [first, second] = source.order();
        let transport = Arc::new(Scripted::of(&world.routes()));
        transport.fail(
            first_request(&world, first).as_str(),
            TransportError::Timeout,
        );
        let outcome = world
            .updater(source, transport.clone())
            .check(&wanted("0.2.0", Platform::LinuxX64));
        assert_eq!(outcome.verdict, Verdict::NothingNewer { source: second });
        assert_eq!(outcome.fell_over(), Some(Reason::Timeout));
    }
}

/// When both sources answer, the newer verified version wins; on a tie, the first source's.
#[test]
fn when_both_answer_the_newer_offer_wins() {
    let mut world = world();
    world
        .releases
        .push(Release::new("0.3.0", Platform::LinuxX64, b"0.3.0"));
    let forger = Signer::new();
    let transport = Arc::new(Scripted::of(&world.routes()));
    // The service forges 0.3.0, so GitHub is asked; GitHub has 0.3.0.
    let mut value: serde_json::Value =
        serde_json::from_str(&world.signer.manifest(&world.endpoints, &world.releases)).unwrap();
    value["versions"][1]["assets"][0]["sig"] = forger
        .sign_text(&world.releases[2].statement().text().unwrap())
        .into();
    transport.route(
        world.endpoints.manifest_url().unwrap().as_str(),
        Response::ok(value.to_string()),
    );
    let outcome = check(&world, Source::Auto, &transport);
    assert_eq!(
        outcome.offer().map(|o| (o.version.to_string(), o.source)),
        Some(("0.3.0".to_owned(), SourceId::Github))
    );
}

/// §3 step 4: a version below the highest this installation installed is held back and said, never offered — by
/// hand either; it is not a reason to ask the other source.
#[test]
fn a_version_below_the_highest_installed_is_held_back() {
    let world = world();
    for source in ORDERS {
        let [first, second] = source.order();
        for automatic in [true, false] {
            let transport = Arc::new(Scripted::of(&world.routes()));
            let mut wanted = wanted("0.1.1", Platform::LinuxX64);
            wanted.highest_installed = Some(Version::new(0, 2, 1));
            wanted.automatic = automatic;
            let outcome = world.updater(source, transport.clone()).check(&wanted);
            assert_eq!(outcome.verdict, Verdict::NothingNewer { source: first });
            assert_eq!(
                outcome.held,
                Some(Held {
                    version: Version::new(0, 2, 0),
                    source: first,
                    why: Guard::BelowHighestInstalled(Version::new(0, 2, 1)),
                })
            );
            assert_eq!(outcome.held.as_ref().unwrap().why.code(), "downgrade");
            assert_eq!(asked_of(&transport, second), 0);
        }
        // Not below it: offered.
        let transport = Arc::new(Scripted::of(&world.routes()));
        let mut wanted = wanted("0.1.1", Platform::LinuxX64);
        wanted.highest_installed = Some(Version::new(0, 2, 0));
        assert!(
            world
                .updater(source, transport)
                .check(&wanted)
                .offer()
                .is_some()
        );
    }
}

/// A version this installation rolled back is passed over by an automatic check and offered by one the person asks
/// for; a lower verified version is offered in its place.
#[test]
fn a_rolled_back_version_waits_for_the_person() {
    let mut world = world();
    world
        .releases
        .push(Release::new("0.3.0", Platform::LinuxX64, b"0.3.0"));
    for source in ORDERS {
        let [first, _] = source.order();
        let transport = Arc::new(Scripted::of(&world.routes()));
        let mut automatic = wanted("0.1.1", Platform::LinuxX64);
        automatic.rolled_back = vec![Version::new(0, 3, 0)];
        let outcome = world.updater(source, transport.clone()).check(&automatic);
        assert_eq!(
            outcome.offer().map(|o| o.version.to_string()),
            Some("0.2.0".to_owned())
        );
        assert_eq!(
            outcome.held,
            Some(Held {
                version: Version::new(0, 3, 0),
                source: first,
                why: Guard::RolledBack,
            })
        );
        assert_eq!(Guard::RolledBack.code(), "rolled-back");
        let by_hand = Wanted {
            automatic: false,
            ..automatic
        };
        let outcome = world.updater(source, transport).check(&by_hand);
        assert_eq!(
            outcome.offer().map(|o| o.version.to_string()),
            Some("0.3.0".to_owned())
        );
        assert_eq!(outcome.held, None);
    }
}

/// A GitHub release published without its `.update` (no secrets) and a version on another channel are not refusals:
/// nothing to journal and no reason to ask the service.
#[test]
fn an_unsigned_github_release_or_another_channel_is_not_a_refusal() {
    let mut world = world();
    let mut beta = Release::new("0.3.0", Platform::LinuxX64, b"beta");
    beta.channel = "beta".into();
    world.releases.push(beta);
    world
        .releases
        .push(Release::new("0.4.0", Platform::LinuxX64, b"unsigned"));
    let transport = Arc::new(Scripted::of(&world.routes()));
    let mut value: serde_json::Value = serde_json::from_str(&world.release_list()).unwrap();
    value[0]["assets"]
        .as_array_mut()
        .unwrap()
        .retain(|asset| !asset["name"].as_str().unwrap().ends_with(".update"));
    transport.route(
        world.endpoints.releases_url(10).unwrap().as_str(),
        Response::ok(value.to_string()),
    );
    let outcome = check(&world, Source::Github, &transport);
    assert_eq!(
        outcome.offer().map(|o| o.version.to_string()),
        Some("0.2.0".to_owned())
    );
    assert!(outcome.refused.is_empty());
    assert_eq!(outcome.asked.len(), 1);
    assert_eq!(asked_of(&transport, SourceId::Service), 0);
}

/// An empty key table asks nothing: no updater, no request. Red by checking without a key.
#[test]
fn without_a_key_nothing_is_asked() {
    let world = world();
    let transport = Arc::new(Scripted::of(&world.routes()));
    let updater = Updater::with_transport(
        Keyring::default(),
        world.endpoints.clone(),
        Source::Auto,
        transport.clone(),
        Limits::default(),
    );
    assert!(matches!(updater, Err(Refusal::NoKeys)));
    // This build's own table: empty until the keys are committed (scripts/release/update-keys.sh), and then never
    // refused for want of a key.
    let compiled = Updater::new(Keyring::compiled(), None, Source::Auto, &Network::default());
    assert_eq!(
        matches!(compiled, Err(Refusal::NoKeys)),
        Keyring::compiled().is_empty()
    );
    assert!(transport.asked().is_empty());
    assert_eq!(
        Refusal::NoKeys.to_string(),
        "this build carries no update key"
    );
}

/// A build given no address asks nothing, with a key or without; a debug build's base that is not loopback is
/// refused, and one that is goes there only. Whatever this test run was built with: the addresses are data here.
#[test]
fn without_addresses_nothing_is_asked() {
    let keys = Signer::new().keyring();
    assert_eq!(Endpoints::of_built(None, None), Err(Refusal::NoAddresses));
    assert_eq!(
        Endpoints::of_built(Some(""), Some("")),
        Err(Refusal::NoAddresses)
    );
    if crate::Built::this().is_empty() {
        assert!(matches!(
            Updater::new(keys.clone(), None, Source::Auto, &Network::default()),
            Err(Refusal::NoAddresses)
        ));
    }
    if cfg!(debug_assertions) {
        assert!(matches!(
            Updater::new(
                keys.clone(),
                Some("https://evil.example"),
                Source::Auto,
                &Network::default()
            ),
            Err(Refusal::BaseRefused(_))
        ));
        let updater = Updater::new(
            keys,
            Some("http://127.0.0.1:9"),
            Source::Github,
            &Network::default(),
        )
        .expect("a loopback updater");
        assert_eq!(updater.endpoints(), &Endpoints::loopback(9));
        assert_eq!(updater.order(), [SourceId::Github, SourceId::Service]);
    }
    assert!(https_endpoints().allows(&Url::parse("https://releases.example/").unwrap()));
}

/// A build given one source asks that one in either order and has nothing to fall over to: its failure is the check's,
/// its refusal is said with no offer, the other source's hosts are never asked. Red by falling over to a source the
/// build was not given.
#[test]
fn a_build_with_one_source_asks_it_alone_and_does_not_fall_over() {
    for only in [SourceId::Service, SourceId::Github] {
        let other = only.other();
        for source in ORDERS {
            // It answers: its offer, the other never asked.
            let world = world().only(only);
            let transport = Arc::new(Scripted::of(&world.routes()));
            let updater = world.updater(source, transport.clone());
            assert_eq!(updater.order(), [only]);
            let outcome = updater.check(&wanted("0.1.1", Platform::LinuxX64));
            assert_eq!(outcome.offer().map(|o| o.source), Some(only));
            assert_eq!(outcome.fell_over(), None);
            assert_eq!(asked_of(&transport, other), 0, "{only:?} {source:?}");

            // It fails: the check failed, nothing else asked.
            let transport = Arc::new(Scripted::of(&world.routes()));
            transport.fail(
                first_request(&world, only).as_str(),
                TransportError::Timeout,
            );
            let outcome = world
                .updater(source, transport.clone())
                .check(&wanted("0.1.1", Platform::LinuxX64));
            assert_eq!(outcome.verdict, Verdict::Failed);
            assert_eq!(
                outcome.asked,
                [Asked {
                    source: only,
                    failed: Some(Reason::Timeout)
                }]
            );
            assert_eq!(asked_of(&transport, other), 0);

            // Its newer version is forged: refused and said, nothing offered, nothing else asked.
            let stranger = Signer::new();
            let mut world = world;
            let genuine = std::mem::replace(&mut world.signer, stranger);
            let routes = world.routes();
            world.signer = genuine;
            let transport = Arc::new(Scripted::of(&routes));
            let outcome = world
                .updater(source, transport.clone())
                .check(&wanted("0.1.1", Platform::LinuxX64));
            assert_eq!(outcome.verdict, Verdict::NothingNewer { source: only });
            assert_eq!(outcome.refused.len(), 1);
            assert_eq!(outcome.asked[0].failed, Some(Reason::Refused));
            assert_eq!(asked_of(&transport, other), 0);
        }
    }
}
