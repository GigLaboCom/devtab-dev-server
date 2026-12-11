//! Source B: GitHub Releases of the companion's repository (spec §1.2).
//!
//! `GET <api>/repos/<owner>/<repository>/releases?per_page=20` with `Accept: application/vnd.github+json` and no
//! token — none is ever taken or sent, from `gh`, the environment or anywhere. Drafts are not listed without one: what
//! is not published is not seen.
//!
//! From each release, this platform's two files by name: the archive `devtab-<version>-<os>-<arch>.<ext>`
//! ([`crate::Platform::archive_name`]) and `<archive>.update` beside it. **The tag and the pre-release mark decide
//! nothing**: the version comes from the archive's name only to find the files and order them, and is then held to the
//! signed statement — the channel and the version are the statement's. The `.update` file is fetched through
//! `browser_download_url` (GitHub answers 302 to its download hosts, which must be on the list) and read
//! ([`crate::update_file`]); its statement must name this archive and its version.

use serde::Deserialize;

use crate::check::Verified;
use crate::endpoints::Endpoints;
use crate::fetch::{Fetch, Reason, Redirects};
use crate::keys::Keyring;
use crate::statement;
use crate::transport::Accept;
use crate::update_file::UpdateFile;
use crate::{Platform, Rejected, Url, Version};

/// The suffix of the file that carries an archive's statement and signature.
pub const UPDATE_SUFFIX: &str = ".update";

/// One release, as far as this program reads it. Its tag, name, notes and marks are not read.
#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// One file of a release.
#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
}

/// Read the release list's bytes: not JSON or not a list of releases is `bad-body`.
pub fn parse(bytes: &[u8]) -> Result<Vec<Release>, Reason> {
    serde_json::from_slice(bytes).map_err(|_| Reason::BadBody)
}

/// This platform's archive of a version, and its `.update` file when the release has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub version: Version,
    pub archive: String,
    pub archive_url: String,
    pub update_url: Option<String>,
}

/// This platform's archives whose name carries a version strictly above `running` without a prerelease, newest
/// first; a version listed twice counts once (the release listed first).
pub(crate) fn candidates(
    releases: &[Release],
    platform: Platform,
    running: &Version,
) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = Vec::new();
    for release in releases {
        for asset in &release.assets {
            let Some(version) = platform.version_in(&asset.name) else {
                continue;
            };
            if !version.pre.is_empty()
                || version <= *running
                || found.iter().any(|c| c.version == version)
            {
                continue;
            }
            let update = format!("{}{UPDATE_SUFFIX}", asset.name);
            found.push(Candidate {
                version,
                archive: asset.name.clone(),
                archive_url: asset.browser_download_url.clone(),
                update_url: release
                    .assets
                    .iter()
                    .find(|other| other.name == update)
                    .map(|other| other.browser_download_url.clone()),
            });
        }
    }
    found.sort_by(|a, b| b.version.cmp(&a.version));
    found
}

/// The address of `asset` in the list when it may be opened, else [`Rejected::NotOurUrl`].
pub(crate) fn allowed(url: &str, endpoints: &Endpoints) -> Result<Url, Rejected> {
    Url::parse(url)
        .ok()
        .filter(|url| endpoints.allows(url))
        .ok_or(Rejected::NotOurUrl)
}

/// One candidate proved, or why it is not; `Err` when the source failed while its `.update` file was fetched.
///
/// The steps of §3: the `.update` file's statement in its one form (1), its signature by a key of `keyring` (2), its
/// platform, format and channel this installation's (3), and its `file` and `version` the archive's.
pub(crate) fn verify(
    candidate: &Candidate,
    platform: Platform,
    keyring: &Keyring,
    fetch: &Fetch<'_>,
) -> Result<Result<Verified, Rejected>, Reason> {
    let Some(update_url) = &candidate.update_url else {
        return Ok(Err(Rejected::NoUpdateFile));
    };
    let (Ok(archive_url), Ok(update_url)) = (
        allowed(&candidate.archive_url, fetch.endpoints),
        allowed(update_url, fetch.endpoints),
    ) else {
        return Ok(Err(Rejected::NotOurUrl));
    };
    let bytes = fetch.small(&update_url, Accept::Bytes, Redirects::Listed)?;
    Ok(read(&bytes, candidate, platform, keyring, archive_url))
}

fn read(
    bytes: &[u8],
    candidate: &Candidate,
    platform: Platform,
    keyring: &Keyring,
    archive_url: Url,
) -> Result<Verified, Rejected> {
    let file = UpdateFile::parse(bytes)?;
    let key = statement::verify(&file.text, &file.signature, keyring)?;
    if file.statement.file != candidate.archive {
        return Err(Rejected::NotThisFile);
    }
    Verified::checked(
        file.statement,
        &candidate.version,
        platform,
        key,
        archive_url,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoints::Limits;
    use crate::testing::{Release as Built, Response, Scripted, Signer, World, https_endpoints};

    fn listed(world: &World) -> Vec<Release> {
        parse(world.release_list().as_bytes()).expect("a list")
    }

    #[test]
    fn this_platforms_newer_archives_are_candidates_with_their_update_files() {
        let world = World::https(vec![
            Built::new("0.3.0", Platform::LinuxX64, b"c"),
            Built::new("0.3.0", Platform::MacosAarch64, b"m"),
            Built::new("0.2.0", Platform::LinuxX64, b"b"),
            Built::new("0.1.1", Platform::LinuxX64, b"a"),
            Built::new("0.4.0-beta.1", Platform::LinuxX64, b"p"),
        ]);
        let found = candidates(&listed(&world), Platform::LinuxX64, &Version::new(0, 1, 1));
        let versions: Vec<String> = found.iter().map(|c| c.version.to_string()).collect();
        assert_eq!(versions, ["0.3.0", "0.2.0"]);
        assert_eq!(found[0].archive, "devtab-0.3.0-linux-x86_64.tar.gz");
        assert_eq!(
            found[0].update_url.as_deref(),
            Some(
                world
                    .download_url("0.3.0", "devtab-0.3.0-linux-x86_64.tar.gz.update")
                    .as_str()
            )
        );
    }

    /// The tag, the release's name and its pre-release mark are not read: a release marked pre-release, under any
    /// tag, holding a stable statement is a candidate; its order comes from the archive's name.
    #[test]
    fn the_tag_and_the_prerelease_mark_decide_nothing() {
        let world = World::https(vec![Built::new("0.2.0", Platform::LinuxX64, b"b")]);
        let mut value: serde_json::Value = serde_json::from_str(&world.release_list()).unwrap();
        value[0]["tag_name"] = "nightly".into();
        value[0]["name"] = "9.9.9".into();
        value[0]["prerelease"] = true.into();
        value[0]["draft"] = false.into();
        let releases = parse(value.to_string().as_bytes()).unwrap();
        let found = candidates(&releases, Platform::LinuxX64, &Version::new(0, 1, 1));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].version, Version::new(0, 2, 0));
    }

    #[test]
    fn a_wrong_shape_is_a_bad_body() {
        for body in [
            &b"{}"[..],
            b"<html>",
            br#"[{"assets":[{"name":"x"}]}]"#,
            br#"{"message":"API rate limit exceeded"}"#,
        ] {
            assert_eq!(parse(body).err(), Some(Reason::BadBody), "{body:?}");
        }
        assert!(parse(b"[]").unwrap().is_empty());
    }

    fn verify_first(
        world: &World,
        transport: &Scripted,
    ) -> Result<Result<Verified, Rejected>, Reason> {
        let limits = Limits::default();
        let fetch = Fetch {
            transport,
            endpoints: &world.endpoints,
            limits: &limits,
        };
        let found = candidates(&listed(world), Platform::LinuxX64, &Version::new(0, 1, 1));
        verify(
            &found[0],
            Platform::LinuxX64,
            &world.signer.keyring(),
            &fetch,
        )
    }

    #[test]
    fn a_signed_update_file_verifies_its_archive() {
        let world = World::https(vec![Built::new("0.2.0", Platform::LinuxX64, b"archive")]);
        let transport = Scripted::of(&world.routes());
        let verified = verify_first(&world, &transport).unwrap().expect("verified");
        assert_eq!(verified.statement, world.releases[0].statement());
        assert_eq!(
            verified.location,
            world.download_url("0.2.0", "devtab-0.2.0-linux-x86_64.tar.gz")
        );
        // Only the `.update` file was fetched, through GitHub's redirect.
        let asked = transport.asked();
        assert_eq!(asked.len(), 2);
        assert!(asked[0].0.ends_with(".tar.gz.update"));
        assert!(asked.iter().all(|(_, accept)| *accept == Accept::Bytes));
    }

    /// A candidate without its `.update`, or at an address off the list, is refused before any request.
    #[test]
    fn a_candidate_without_its_file_or_off_the_list_asks_nothing() {
        let release = Built::new("0.2.0", Platform::LinuxX64, b"archive");
        let archive = release.file();
        let update = format!("{archive}{UPDATE_SUFFIX}");
        let world = World::https(vec![release.clone()]);

        // No `.update` beside the archive: published without the update's secrets.
        let mut value: serde_json::Value = serde_json::from_str(&world.release_list()).unwrap();
        value[0]["assets"]
            .as_array_mut()
            .unwrap()
            .retain(|asset| asset["name"] != update.as_str());
        let releases = parse(value.to_string().as_bytes()).unwrap();
        let found = candidates(&releases, Platform::LinuxX64, &Version::new(0, 1, 1));
        let transport = Scripted::new();
        let limits = Limits::default();
        let fetch = Fetch {
            transport: &transport,
            endpoints: &world.endpoints,
            limits: &limits,
        };
        assert_eq!(
            verify(
                &found[0],
                Platform::LinuxX64,
                &world.signer.keyring(),
                &fetch
            ),
            Ok(Err(Rejected::NoUpdateFile))
        );
        assert!(transport.asked().is_empty());

        // An address off the list, for the archive or for its `.update`.
        for field in [archive.as_str(), update.as_str()] {
            let mut value: serde_json::Value = serde_json::from_str(&world.release_list()).unwrap();
            for asset in value[0]["assets"].as_array_mut().unwrap() {
                if asset["name"] == field {
                    asset["browser_download_url"] = format!("https://evil.example/{field}").into();
                }
            }
            let releases = parse(value.to_string().as_bytes()).unwrap();
            let found = candidates(&releases, Platform::LinuxX64, &Version::new(0, 1, 1));
            assert_eq!(
                verify(
                    &found[0],
                    Platform::LinuxX64,
                    &world.signer.keyring(),
                    &fetch
                ),
                Ok(Err(Rejected::NotOurUrl)),
                "{field}"
            );
        }
        assert!(transport.asked().is_empty());
    }

    /// Every refusal of a `.update` file's contents, by name. Red by trusting the file's name, the tag, or another
    /// archive's statement.
    #[test]
    fn every_refusal_of_an_update_file_is_named() {
        let release = Built::new("0.2.0", Platform::LinuxX64, b"archive");
        let update = format!("{}{UPDATE_SUFFIX}", release.file());
        let world = World::https(vec![release.clone()]);
        let update_url = world.download_url("0.2.0", &update);
        let stranger = Signer::new();
        let signed = |statement: &crate::Statement, signer: &Signer| {
            format!(
                "{}sig {}\n",
                statement.text().unwrap(),
                signer.sign_text(&statement.text().unwrap())
            )
        };
        let mut other_file = release.statement();
        other_file.file = "devtab-0.2.0-linux-arm64.tar.gz".into();
        let mut other_version = release.statement();
        other_version.version = "0.2.1".into();
        other_version.file = "devtab-0.2.1-linux-x86_64.tar.gz".into();
        let mut other_platform = release.statement();
        other_platform.platform = "linux-aarch64".into();
        let mut beta = release.statement();
        beta.channel = "beta".into();
        let good = signed(&release.statement(), &world.signer);
        for (body, expected) in [
            (
                signed(&release.statement(), &stranger),
                Rejected::UnknownKey(stranger.id()),
            ),
            (
                good.replace("size 7", "size 8"),
                Rejected::BadSignature(world.signer.id()),
            ),
            (
                good.replace("sig dtc1:", "sig dtc2:"),
                Rejected::SignatureForm,
            ),
            (good.replace("\nsig ", "\nsignature "), Rejected::UpdateForm),
            (
                good.replace("channel stable", "channel  stable"),
                Rejected::Malformed(crate::Malformed::Token("channel")),
            ),
            (
                good.replace("devtab-companion-update 1", "devtab-companion-update 2"),
                Rejected::Malformed(crate::Malformed::Header),
            ),
            (signed(&other_file, &world.signer), Rejected::NotThisFile),
            (signed(&other_version, &world.signer), Rejected::NotThisFile),
            (signed(&other_platform, &world.signer), Rejected::Platform),
            (signed(&beta, &world.signer), Rejected::Channel),
        ] {
            let transport = Scripted::of(&world.routes());
            transport.route(
                world.objects_url(&update).as_str(),
                Response::ok(body.clone()),
            );
            assert_eq!(
                verify_first(&world, &transport),
                Ok(Err(expected)),
                "{body}"
            );
        }

        // The `.update` file could not be had: the source failed.
        let transport = Scripted::of(&world.routes());
        transport.route(update_url.as_str(), Response::status(503));
        assert_eq!(verify_first(&world, &transport), Err(Reason::Http(503)));
        assert!(https_endpoints().allows(&update_url));
    }
}
