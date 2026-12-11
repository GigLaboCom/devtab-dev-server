//! The check: both sources in the setting's order, the fall-over, and what it ends with (spec §1.3, §3 steps 1–4).
//!
//! | What happened at the first source | Ask the second? |
//! |---|---|
//! | no connection in 10 s or no answer in 30 s, the name not resolved, the connection refused, TLS failed | yes |
//! | HTTP 5xx, 429; GitHub's 403 with its limit spent; any other status but 200 | yes |
//! | 404 of the manifest or the list | yes |
//! | the body not JSON or not its shape, or over 256 KiB | yes |
//! | a newer version whose statement did not verify, or by a key not held | yes, and `update-refused` |
//! | the answer read, no verified version newer | **no**: that is the check's result |
//!
//! A downloaded file that is not its statement's is fetched again from the other source ([`crate::download`]).
//!
//! In each source, the candidates newest first: the first that verifies (steps 1–3) and passes the guard against a
//! downgrade (step 4: strictly above the running version and not below `highest_installed`) is its offer. One below
//! `highest_installed` is held back and the search ends there; one this installation rolled back is passed over by an
//! automatic check and offered by one the person asks for. When both sources answer, the newer offer wins, the first
//! source's on a tie.
//!
//! A build given one source only (`DEVTAB_UPDATE_SERVICE_URL` or `DEVTAB_UPDATE_GITHUB_REPO` alone) asks that one
//! whatever the setting's order: there is nothing to fall over to, so its failure is the check's failure and a
//! version it announced that did not verify is refused and said, with nothing offered in its place but a lower
//! verified one of the same source.

use std::sync::Arc;

use crate::endpoints::{Endpoints, Limits, Source, SourceId};
use crate::fetch::{Fetch, Reason, Redirects};
use crate::keys::{KeyId, Keyring};
use crate::statement::Statement;
use crate::transport::{Accept, Http, Network, Transport};
use crate::{CHANNEL, Platform, Refusal, Rejected, Url, Version, github, service};

/// What a check looks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// This program's version: only a version strictly above it is news.
    pub running: Version,
    /// This installation's platform; its format is the platform's ([`Platform::format`]), no other.
    pub platform: Platform,
    /// The highest version this installation installed itself (`update-state.json`): nothing below it is offered.
    pub highest_installed: Option<Version>,
    /// The versions this installation rolled back (`update-state.json`, `refused_versions`).
    pub rolled_back: Vec<Version>,
    /// A check of the clock, not one the person asked for: it passes over a version rolled back.
    pub automatic: bool,
}

/// A version verified by steps 1–3, before the guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verified {
    pub statement: Statement,
    pub version: Version,
    pub sha256: [u8; 32],
    pub key: KeyId,
    /// Where its source serves the archive.
    pub location: Url,
}

impl Verified {
    /// Step 3 and the archive's identity, on a statement whose signature holds: its platform and format this
    /// installation's, its channel one this installation reads, its version `version`, and its file the platform's
    /// archive of that version.
    pub(crate) fn checked(
        statement: Statement,
        version: &Version,
        platform: Platform,
        key: KeyId,
        location: Url,
    ) -> Result<Verified, Rejected> {
        if statement.platform != platform.id() || statement.format != platform.format().token() {
            return Err(Rejected::Platform);
        }
        if statement.channel != CHANNEL {
            return Err(Rejected::Channel);
        }
        if statement.version != version.to_string()
            || statement.file != platform.archive_name(&statement.version)
        {
            return Err(Rejected::NotThisFile);
        }
        let sha256 = statement.sha256_bytes().map_err(Rejected::Malformed)?;
        Ok(Verified {
            statement,
            version: version.clone(),
            sha256,
            key,
            location,
        })
    }
}

/// A verified version this installation may fetch: every field the download is held to, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub version: Version,
    pub platform: Platform,
    /// The signed statement: the file's name, size and sha256 among it.
    pub statement: Statement,
    pub sha256: [u8; 32],
    /// The key that signed it.
    pub key: KeyId,
    /// The source it came from, remembered in `update-state.json` and shown.
    pub source: SourceId,
    /// Where that source serves the archive: the address this program built (the release service), or the release's
    /// on a host of the list (GitHub).
    pub location: Url,
    /// Why the source before it was left, when the offer came from the second: "from GitHub (the release service did
    /// not answer)".
    pub fell_over: Option<Reason>,
}

impl Offer {
    /// The archive's name.
    pub fn file(&self) -> &str {
        &self.statement.file
    }

    /// The archive's size in bytes.
    pub fn size(&self) -> u64 {
        self.statement.size
    }
}

/// What a check ended with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// A newer version, verified.
    Offer(Box<Offer>),
    /// The source answered, and no verified version is newer: a result, not a failure.
    NothingNewer { source: SourceId },
    /// Every source asked failed; the next tick tries again.
    Failed,
}

/// One source asked, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub source: SourceId,
    /// Why it was left (or, the last asked, why it gave nothing): a failure, or [`Reason::Refused`] when a newer
    /// version it announced did not verify. `None`: it answered.
    pub failed: Option<Reason>,
}

/// A newer version a source announced that did not verify: a line `update-refused` of the journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub version: Version,
    pub source: SourceId,
    pub why: Rejected,
}

/// Why a verified version is held back by the guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Guard {
    /// Below the highest version this installation installed itself (shown, never passed by hand either).
    BelowHighestInstalled(Version),
    /// This installation rolled it back; an automatic check passes it over.
    RolledBack,
}

impl Guard {
    /// The word of the journal's `update-refused` line.
    pub fn code(&self) -> &'static str {
        match self {
            Guard::BelowHighestInstalled(_) => "downgrade",
            Guard::RolledBack => "rolled-back",
        }
    }
}

/// A verified version newer than the running one that the guard holds back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub version: Version,
    pub source: SourceId,
    pub why: Guard,
}

/// A check's result: the verdict, and what the journal and the status need to say about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub verdict: Verdict,
    /// The sources asked, in order: one when the first answered, two when it was left.
    pub asked: Vec<Asked>,
    /// Newer versions refused, newest first within each source.
    pub refused: Vec<Refused>,
    /// The newest verified version the guard held back, if any.
    pub held: Option<Held>,
}

impl Outcome {
    /// As `devtab update --check` shows it, for the running version `running`.
    pub fn shown(&self, running: String) -> devtab_companion_api::updates::UpdateChecked {
        use devtab_companion_api::updates::{UpdateAsked, UpdateChecked, UpdatePassed};
        let (verdict, version) = match &self.verdict {
            Verdict::Offer(offer) => ("newer", Some(offer.version.to_string())),
            Verdict::NothingNewer { .. } => ("nothing-newer", None),
            Verdict::Failed => ("failed", None),
        };
        UpdateChecked {
            running,
            verdict: verdict.into(),
            version,
            source: self.answered_by().map(|s| s.key().into()),
            fell_over: self.fell_over().map(|r| r.code()),
            asked: self
                .asked
                .iter()
                .map(|a| UpdateAsked {
                    source: a.source.key().into(),
                    failed: a.failed.map(|r| r.code()),
                })
                .collect(),
            refused: self
                .refused
                .iter()
                .map(|r| UpdatePassed {
                    version: r.version.to_string(),
                    source: r.source.key().into(),
                    why: r.why.code().into(),
                })
                .collect(),
            held: self.held.as_ref().map(|h| UpdatePassed {
                version: h.version.to_string(),
                source: h.source.key().into(),
                why: h.why.code().into(),
            }),
            ..UpdateChecked::default()
        }
    }

    pub fn offer(&self) -> Option<&Offer> {
        match &self.verdict {
            Verdict::Offer(offer) => Some(&**offer),
            _ => None,
        }
    }

    /// Why the first source was left for the second, when it was.
    pub fn fell_over(&self) -> Option<Reason> {
        match self.asked.as_slice() {
            [first, _] => first.failed,
            _ => None,
        }
    }

    /// The source whose answer the check rests on: the offer's, or the one that answered; `None` when both failed.
    pub fn answered_by(&self) -> Option<SourceId> {
        match &self.verdict {
            Verdict::Offer(offer) => Some(offer.source),
            Verdict::NothingNewer { source } => Some(*source),
            Verdict::Failed => None,
        }
    }
}

/// What one source answered.
#[derive(Debug, Default)]
struct Answer {
    offer: Option<Offer>,
    refused: Vec<Refused>,
    held: Option<Held>,
}

/// The check and the download, with this build's keys, addresses, order, transport and limits.
pub struct Updater {
    pub(crate) keyring: Keyring,
    pub(crate) endpoints: Endpoints,
    /// The setting's order, of the sources these addresses have: one or two.
    pub(crate) order: Vec<SourceId>,
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) limits: Limits,
}

impl Updater {
    /// The updater of this build: `keyring` (normally [`Keyring::compiled`]), the addresses `DEVTAB_UPDATE_BASE`
    /// chooses in a debug build and production in a release build ([`Endpoints::chosen`]), the order of `source`, and
    /// the real transport. Refused, before anything is asked, without a key ([`Refusal::NoKeys`]) or without
    /// addresses ([`Refusal::NoAddresses`]).
    pub fn new(
        keyring: Keyring,
        base: Option<&str>,
        source: Source,
        network: &Network,
    ) -> Result<Updater, Refusal> {
        if keyring.is_empty() {
            return Err(Refusal::NoKeys);
        }
        let endpoints = Endpoints::chosen(base)?;
        let transport = Http::new(&endpoints, network)?;
        Updater::with_transport(
            keyring,
            endpoints,
            source,
            Arc::new(transport),
            Limits::default(),
        )
    }

    /// An updater over another transport and limits: the tests', or a later one.
    pub fn with_transport(
        keyring: Keyring,
        endpoints: Endpoints,
        source: Source,
        transport: Arc<dyn Transport>,
        limits: Limits,
    ) -> Result<Updater, Refusal> {
        if keyring.is_empty() {
            return Err(Refusal::NoKeys);
        }
        let order = source
            .order()
            .into_iter()
            .filter(|source| endpoints.has(*source))
            .collect();
        Ok(Updater {
            keyring,
            endpoints,
            order,
            transport,
            limits,
        })
    }

    pub fn endpoints(&self) -> &Endpoints {
        &self.endpoints
    }

    /// The sources in the order they are asked: the setting's, of those the build has.
    pub fn order(&self) -> &[SourceId] {
        &self.order
    }

    pub(crate) fn fetch(&self) -> Fetch<'_> {
        Fetch {
            transport: &*self.transport,
            endpoints: &self.endpoints,
            limits: &self.limits,
        }
    }

    /// Ask the sources in order for the newest version verified for `wanted`. Blocking: run it on a thread of its own.
    ///
    /// The second source is asked only when the first failed or announced a newer version that did not verify. A build
    /// with one source has no second: its failure is the check's, and its refusals are said without a fall-over.
    pub fn check(&self, wanted: &Wanted) -> Outcome {
        let mut answers: Vec<(SourceId, Result<Answer, Reason>)> = Vec::new();
        for &source in &self.order {
            let answer = self.ask(source, wanted);
            let clean = matches!(&answer, Ok(answer) if answer.refused.is_empty());
            answers.push((source, answer));
            if clean {
                break;
            }
        }
        let asked: Vec<Asked> = answers
            .iter()
            .map(|(source, answer)| Asked {
                source: *source,
                failed: match answer {
                    Err(reason) => Some(*reason),
                    Ok(answer) if !answer.refused.is_empty() => Some(Reason::Refused),
                    Ok(_) => None,
                },
            })
            .collect();
        let all_failed = answers.iter().all(|(_, answer)| answer.is_err());
        let answered = answers
            .iter()
            .rev()
            .find(|(_, answer)| answer.is_ok())
            .map(|(source, _)| *source);
        let mut offer: Option<Offer> = None;
        let mut refused = Vec::new();
        let mut held: Option<Held> = None;
        for (_, answer) in answers {
            let Ok(answer) = answer else { continue };
            refused.extend(answer.refused);
            if let Some(candidate) = answer.offer
                && offer
                    .as_ref()
                    .is_none_or(|best| candidate.version > best.version)
            {
                offer = Some(candidate);
            }
            if let Some(candidate) = answer.held
                && held
                    .as_ref()
                    .is_none_or(|best| candidate.version > best.version)
            {
                held = Some(candidate);
            }
        }
        let first = &asked[0];
        let verdict = match (offer, answered) {
            (Some(mut offer), _) => {
                if offer.source != first.source {
                    offer.fell_over = first.failed;
                }
                Verdict::Offer(Box::new(offer))
            }
            (None, Some(source)) if !all_failed => Verdict::NothingNewer { source },
            (None, _) => Verdict::Failed,
        };
        Outcome {
            verdict,
            asked,
            refused,
            held,
        }
    }

    /// One source's answer, or why it failed.
    fn ask(&self, source: SourceId, wanted: &Wanted) -> Result<Answer, Reason> {
        let fetch = self.fetch();
        let platform = wanted.platform;
        match source {
            SourceId::Service => {
                let url = self.endpoints.manifest_url().ok_or(Reason::Host)?;
                let bytes = fetch.small(&url, Accept::Json, Redirects::None)?;
                let served = service::parse(&bytes)?;
                let candidates = service::candidates(&served, platform, &wanted.running);
                choose(source, wanted, &candidates, |candidate| {
                    (
                        candidate.version.clone(),
                        Ok(service::verify(
                            candidate,
                            platform,
                            &self.keyring,
                            &self.endpoints,
                        )),
                    )
                })
            }
            SourceId::Github => {
                let url = self
                    .endpoints
                    .releases_url(self.limits.per_page)
                    .ok_or(Reason::Host)?;
                let bytes = fetch.small(&url, Accept::GithubJson, Redirects::Listed)?;
                let releases = github::parse(&bytes)?;
                let candidates = github::candidates(&releases, platform, &wanted.running);
                choose(source, wanted, &candidates, |candidate| {
                    (
                        candidate.version.clone(),
                        github::verify(candidate, platform, &self.keyring, &fetch),
                    )
                })
            }
        }
    }
}

/// The candidates of one source, newest first, through verification and the guard.
fn choose<C>(
    source: SourceId,
    wanted: &Wanted,
    candidates: &[C],
    mut verify: impl FnMut(&C) -> (Version, Result<Result<Verified, Rejected>, Reason>),
) -> Result<Answer, Reason> {
    let mut answer = Answer::default();
    for candidate in candidates {
        let (version, verified) = verify(candidate);
        let verified = match verified? {
            Ok(verified) => verified,
            Err(why) => {
                if why.is_refusal() {
                    answer.refused.push(Refused {
                        version,
                        source,
                        why,
                    });
                }
                continue;
            }
        };
        if let Some(highest) = &wanted.highest_installed
            && verified.version < *highest
        {
            answer.held.get_or_insert(Held {
                version: verified.version,
                source,
                why: Guard::BelowHighestInstalled(highest.clone()),
            });
            break;
        }
        if wanted.automatic && wanted.rolled_back.contains(&verified.version) {
            answer.held.get_or_insert(Held {
                version: verified.version,
                source,
                why: Guard::RolledBack,
            });
            continue;
        }
        answer.offer = Some(Offer {
            version: verified.version,
            platform: wanted.platform,
            statement: verified.statement,
            sha256: verified.sha256,
            key: verified.key,
            source,
            location: verified.location,
            fell_over: None,
        });
        break;
    }
    Ok(answer)
}

#[cfg(test)]
mod tests;
