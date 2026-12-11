//! Source A: the release service's manifest (spec §1.1).
//!
//! `GET <service>/downloads/devtab-companion`, read with serde. What is read and covered by the signature: each
//! version's `version` and `channel`, each file's `os`, `arch`, `format`, `filename`, `size`, `sha256` and `sig`.
//! What is read and not signed: the file's `url`, which must equal the address this program builds
//! ([`crate::Endpoints::artifact_url`]) — a manifest may not choose the host. Every other field the service serves
//! (`latest_version`, `latest_by_platform`, `status`, the dates, …) is ignored, and unknown fields are allowed, so the
//! service may grow without this program refusing it.
//!
//! The candidates: versions on [`crate::CHANNEL`] strictly above the running one, no prerelease, newest first; in
//! each, the file of this platform **and** its format, never another. The statement is rebuilt from those fields and
//! verified ([`verify`]).

use serde::Deserialize;

use crate::check::Verified;
use crate::endpoints::Endpoints;
use crate::fetch::Reason;
use crate::keys::Keyring;
use crate::statement::{self, Signature, Statement};
use crate::{CHANNEL, Platform, Rejected, Version};

/// The manifest, as far as this program reads it.
#[derive(Debug, Clone, Deserialize)]
pub struct Served {
    pub versions: Vec<Announced>,
}

/// One version the service lists.
#[derive(Debug, Clone, Deserialize)]
pub struct Announced {
    pub version: String,
    /// Absent when the version was published without one: not on [`CHANNEL`], not looked at.
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// One file of a version.
#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub os: String,
    pub arch: String,
    pub format: String,
    pub filename: String,
    #[serde(default)]
    pub url: Option<String>,
    pub size: u64,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub sig: Option<String>,
}

/// Read a manifest's bytes: not JSON or not this shape is `bad-body`, never a guess.
pub fn parse(bytes: &[u8]) -> Result<Served, Reason> {
    serde_json::from_slice(bytes).map_err(|_| Reason::BadBody)
}

/// A version announced for this platform, not yet verified.
pub(crate) struct Candidate<'a> {
    pub version: Version,
    announced: &'a Announced,
    asset: &'a Asset,
}

/// The versions on [`CHANNEL`] strictly above `running`, without a prerelease, each with this platform's file in
/// its format, newest first; a version listed twice counts once.
pub(crate) fn candidates<'a>(
    served: &'a Served,
    platform: Platform,
    running: &Version,
) -> Vec<Candidate<'a>> {
    let mut found: Vec<Candidate<'a>> = Vec::new();
    for announced in &served.versions {
        if announced.channel.as_deref() != Some(CHANNEL) {
            continue;
        }
        let Ok(version) = Version::parse(&announced.version) else {
            continue;
        };
        if !version.pre.is_empty()
            || version <= *running
            || found.iter().any(|c| c.version == version)
        {
            continue;
        }
        let Some(asset) = announced.assets.iter().find(|asset| {
            asset.os == platform.os()
                && asset.arch == platform.arch()
                && asset.format == platform.format().token()
        }) else {
            continue;
        };
        found.push(Candidate {
            version,
            announced,
            asset,
        });
    }
    found.sort_by(|a, b| b.version.cmp(&a.version));
    found
}

/// One candidate proved, or why it is not: its statement built from the manifest's fields (§3 step 1), its address
/// the one built here, its signature by a key of `keyring` (step 2), its platform, format and channel this
/// installation's and its file the platform's archive of that version (step 3).
pub(crate) fn verify(
    candidate: &Candidate<'_>,
    platform: Platform,
    keyring: &Keyring,
    endpoints: &Endpoints,
) -> Result<Verified, Rejected> {
    let Candidate {
        version,
        announced,
        asset,
    } = candidate;
    let sha256 = asset.sha256.as_deref().ok_or(Rejected::NoSha256)?;
    let sig = asset.sig.as_deref().ok_or(Rejected::NoSignature)?;
    let statement = Statement {
        channel: announced.channel.clone().unwrap_or_default(),
        version: announced.version.clone(),
        platform: format!("{}-{}", asset.os, asset.arch),
        format: asset.format.clone(),
        file: asset.filename.clone(),
        size: asset.size,
        sha256: sha256.to_owned(),
    };
    let text = statement.text().map_err(Rejected::Malformed)?;
    // Built here from the fields the statement covers, and compared with what the manifest says.
    let location = endpoints
        .artifact_url(&announced.version, platform, &asset.filename)
        .ok_or(Rejected::NotOurUrl)?;
    if asset.url.as_deref() != Some(location.as_str()) {
        return Err(Rejected::NotOurUrl);
    }
    let signature = Signature::parse(sig).ok_or(Rejected::SignatureForm)?;
    let key = statement::verify(&text, &signature, keyring)?;
    Verified::checked(statement, version, platform, key, location)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Release, Signer, https_endpoints};

    fn served(json: &str) -> Served {
        parse(json.as_bytes()).expect("a manifest")
    }

    fn first(
        json: &str,
        signer: &Signer,
        platform: Platform,
        running: &str,
    ) -> Result<Verified, Rejected> {
        let served = served(json);
        let candidates = candidates(&served, platform, &Version::parse(running).unwrap());
        let candidate = candidates.first().expect("a candidate");
        verify(candidate, platform, &signer.keyring(), &https_endpoints())
    }

    #[test]
    fn a_signed_file_of_this_platform_verifies() {
        let signer = Signer::new();
        let release = Release::new("0.2.0", Platform::LinuxX64, b"the archive");
        let json = signer.manifest(&https_endpoints(), std::slice::from_ref(&release));
        let verified = first(&json, &signer, Platform::LinuxX64, "0.1.1").expect("verified");
        assert_eq!(verified.version, Version::new(0, 2, 0));
        assert_eq!(verified.statement, release.statement());
        assert_eq!(verified.key, signer.id());
        assert_eq!(
            verified.location.as_str(),
            "https://releases.example/devtab-companion/0.2.0/linux-x64/devtab-0.2.0-linux-x86_64.tar.gz"
        );
    }

    /// The service before its first publish: `versions: []` — nothing newer, not a failure.
    #[test]
    fn an_empty_manifest_has_no_candidate() {
        let json = r#"{"slug":"devtab-companion","updated_at":"2026-12-01T00:00:00Z","latest_by_platform":{},"versions":[]}"#;
        assert!(candidates(&served(json), Platform::LinuxX64, &Version::new(0, 1, 1)).is_empty());
    }

    /// The service's other fields are read past, not refused.
    #[test]
    fn the_services_other_fields_are_ignored() {
        let signer = Signer::new();
        let json = signer.manifest(
            &https_endpoints(),
            &[Release::new("0.2.0", Platform::MacosAarch64, b"x")],
        );
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value["latest_version"] = "9.9.9".into();
        value["format_preference"] = serde_json::json!({"macos-aarch64": ["tar.gz"]});
        value["versions"][0]["status"] = "complete".into();
        value["versions"][0]["released_at"] = "2026-12-01T00:00:00Z".into();
        value["versions"][0]["assets"][0]["built_at"] = "2026-12-01T00:00:00Z".into();
        assert!(first(&value.to_string(), &signer, Platform::MacosAarch64, "0.1.1").is_ok());
    }

    #[test]
    fn a_wrong_shape_is_a_bad_body() {
        for body in [
            &b"{}"[..],
            b"<html>captive portal</html>",
            br#"{"versions":[{"version":"0.2.0","assets":[{"os":"macos"}]}]}"#,
            br#"{"versions":{}}"#,
            b"",
        ] {
            assert_eq!(parse(body).err(), Some(Reason::BadBody), "{body:?}");
        }
    }

    /// Only stable, only strictly newer, no prerelease, only this platform in its format; newest first. Red by taking
    /// the first file, another format, or `>=`.
    #[test]
    fn only_newer_stable_versions_of_this_platform_are_candidates() {
        let signer = Signer::new();
        let endpoints = https_endpoints();
        let mut releases = vec![
            Release::new("0.1.1", Platform::LinuxX64, b"same"),
            Release::new("0.1.0", Platform::LinuxX64, b"older"),
            Release::new("0.3.0", Platform::LinuxX64, b"newest"),
            Release::new("0.2.0", Platform::LinuxX64, b"newer"),
            Release::new("0.4.0-beta.1", Platform::LinuxX64, b"pre"),
            Release::new("0.5.0", Platform::LinuxAarch64, b"another platform"),
            Release::new("0.5.0", Platform::MacosX64, b"another os"),
        ];
        let mut beta = Release::new("0.6.0", Platform::LinuxX64, b"beta");
        beta.channel = "beta".into();
        releases.push(beta);
        let json = signer.manifest(&endpoints, &releases);
        let read = served(&json);
        let found: Vec<String> = candidates(&read, Platform::LinuxX64, &Version::new(0, 1, 1))
            .iter()
            .map(|c| c.version.to_string())
            .collect();
        assert_eq!(found, ["0.3.0", "0.2.0"]);

        // A version without a channel is not looked at; a file of the platform in another format is not used.
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        for entry in value["versions"].as_array_mut().unwrap() {
            if entry["version"] == "0.3.0" {
                entry.as_object_mut().unwrap().remove("channel");
            }
            if entry["version"] == "0.2.0" {
                entry["assets"][0]["format"] = "zip".into();
            }
        }
        let read = served(&value.to_string());
        assert!(candidates(&read, Platform::LinuxX64, &Version::new(0, 1, 1)).is_empty());
    }

    /// Each field of the statement, changed alone in the manifest, breaks the signature. Red by dropping a line from
    /// the statement.
    #[test]
    fn a_changed_field_breaks_the_signature() {
        type Change = fn(&mut serde_json::Value);
        let signer = Signer::new();
        let endpoints = https_endpoints();
        let release = Release::new("0.2.0", Platform::MacosAarch64, b"the archive");
        let original: serde_json::Value =
            serde_json::from_str(&signer.manifest(&endpoints, std::slice::from_ref(&release)))
                .unwrap();
        let changes: [(&str, Change); 4] = [
            ("size", |v| {
                v["versions"][0]["assets"][0]["size"] = 12.into();
            }),
            ("sha256", |v| {
                v["versions"][0]["assets"][0]["sha256"] = "0".repeat(64).into();
            }),
            ("version", |v| {
                v["versions"][0]["version"] = "0.2.1".into();
                v["versions"][0]["assets"][0]["filename"] =
                    "devtab-0.2.1-macos-arm64.tar.gz".into();
                v["versions"][0]["assets"][0]["url"] = https_endpoints()
                    .artifact_url(
                        "0.2.1",
                        Platform::MacosAarch64,
                        "devtab-0.2.1-macos-arm64.tar.gz",
                    )
                    .unwrap()
                    .as_str()
                    .into();
            }),
            ("file", |v| {
                v["versions"][0]["assets"][0]["filename"] =
                    "devtab-0.2.0-macos-arm64-b.tar.gz".into();
                v["versions"][0]["assets"][0]["url"] = https_endpoints()
                    .artifact_url(
                        "0.2.0",
                        Platform::MacosAarch64,
                        "devtab-0.2.0-macos-arm64-b.tar.gz",
                    )
                    .unwrap()
                    .as_str()
                    .into();
            }),
        ];
        for (field, change) in changes {
            let mut value = original.clone();
            change(&mut value);
            assert_eq!(
                first(&value.to_string(), &signer, Platform::MacosAarch64, "0.1.1"),
                Err(Rejected::BadSignature(signer.id())),
                "{field}"
            );
        }
        // The channel: a beta statement's signature served as stable.
        let mut value = original.clone();
        let mut beta = release.statement();
        beta.channel = "beta".into();
        value["versions"][0]["assets"][0]["sig"] = signer.sign_text(&beta.text().unwrap()).into();
        assert_eq!(
            first(&value.to_string(), &signer, Platform::MacosAarch64, "0.1.1"),
            Err(Rejected::BadSignature(signer.id()))
        );
        // The platform: the same file re-labelled for Intel does not verify there either.
        let mut value = original.clone();
        value["versions"][0]["assets"][0]["arch"] = "x64".into();
        value["versions"][0]["assets"][0]["url"] = endpoints
            .artifact_url("0.2.0", Platform::MacosX64, &release.file())
            .unwrap()
            .as_str()
            .into();
        assert_eq!(
            first(&value.to_string(), &signer, Platform::MacosX64, "0.1.1"),
            Err(Rejected::BadSignature(signer.id()))
        );
    }

    /// A file whose `url` names another host, plain http, or nothing, is refused before anything is asked of it.
    #[test]
    fn a_file_whose_url_is_not_built_here_is_refused() {
        let signer = Signer::new();
        let release = Release::new("0.2.0", Platform::LinuxX64, b"x");
        let json = signer.manifest(&https_endpoints(), std::slice::from_ref(&release));
        let path = format!("devtab-companion/0.2.0/linux-x64/{}", release.file());
        for url in [
            serde_json::json!(format!("https://evil.example/{path}")),
            serde_json::json!(format!("http://releases.example/{path}")),
            serde_json::json!(format!("https://releases.example/{path}?x=1")),
            serde_json::Value::Null,
        ] {
            let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
            value["versions"][0]["assets"][0]["url"] = url.clone();
            assert_eq!(
                first(&value.to_string(), &signer, Platform::LinuxX64, "0.1.1"),
                Err(Rejected::NotOurUrl),
                "{url}"
            );
        }
    }

    /// A file without its signature or its hash is refused by name; a signature in another form, a key not held, a
    /// field that cannot be stated, and a signed file that is not the platform's archive of its version too.
    #[test]
    fn every_refusal_of_a_served_file_is_named() {
        let signer = Signer::new();
        let stranger = Signer::new();
        let endpoints = https_endpoints();
        let release = Release::new("0.2.0", Platform::LinuxX64, b"x");
        let json = signer.manifest(&endpoints, std::slice::from_ref(&release));
        let check = |value: &serde_json::Value| {
            first(&value.to_string(), &signer, Platform::LinuxX64, "0.1.1")
        };
        let base: serde_json::Value = serde_json::from_str(&json).unwrap();

        for (field, why) in [
            ("sig", Rejected::NoSignature),
            ("sha256", Rejected::NoSha256),
        ] {
            let mut value = base.clone();
            value["versions"][0]["assets"][0]
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert_eq!(check(&value), Err(why), "{field}");
        }
        let mut value = base.clone();
        value["versions"][0]["assets"][0]["sig"] = "xyz1:0011223344556677:AAAA".into();
        assert_eq!(check(&value), Err(Rejected::SignatureForm));

        let mut value = base.clone();
        value["versions"][0]["assets"][0]["sig"] = stranger
            .sign_text(&release.statement().text().unwrap())
            .into();
        assert_eq!(check(&value), Err(Rejected::UnknownKey(stranger.id())));

        let mut value = base.clone();
        value["versions"][0]["assets"][0]["sha256"] = "AB".repeat(32).into();
        assert_eq!(
            check(&value),
            Err(Rejected::Malformed(crate::Malformed::Sha256))
        );

        // Signed, but not named as script/package names this platform's archive of 0.2.0.
        let mut renamed = release.clone();
        renamed.name = Some("devtab-companion.tar.gz".into());
        let json = signer.manifest(&endpoints, &[renamed]);
        assert_eq!(
            first(&json, &signer, Platform::LinuxX64, "0.1.1"),
            Err(Rejected::NotThisFile)
        );
    }
}
