//! Where the update asks, and in which order (spec §1, §5.1).
//!
//! - **The addresses** ([`Endpoints`]): the release service's origin, the GitHub API's list of the companion
//!   repository's releases, and the allow-list of hosts either may send this program to. A request goes only to a host
//!   of the list and only over https ([`Endpoints::allows`]).
//! - **What a release build asks** is what it was built with (the owner's decision of 2026-12-11): the release
//!   service's base in `DEVTAB_UPDATE_SERVICE_URL` and the repository in `DEVTAB_UPDATE_GITHUB_REPO`, read at compile
//!   time ([`Built`], checked by the build script: `crate::build_input`). The source names neither. A build with
//!   neither asks nothing ([`Refusal::NoAddresses`]); a build with one has that source alone. A debug build may instead
//!   be pointed at a loopback server through `DEVTAB_UPDATE_BASE`, and at nothing else ([`Endpoints::chosen`]).
//! - **The order** ([`Source`]): `auto` asks the release service first and GitHub when it fails; `github` the other
//!   way round. `DEVTAB_UPDATE_SOURCE` overrides `[update] source` of `config.toml` ([`SourceSetting::resolve`]).
//! - **The limits** ([`Limits`]): the most of a body read, how many releases GitHub lists, how many redirects GitHub may
//!   take.

use crate::build_input;
use crate::{Platform, Refusal, SLUG, Url};

/// GitHub's API, where the list of releases is asked.
pub const GITHUB_API: &str = "api.github.com";

/// The hosts GitHub may send a request to (spec §1.4): its API, the release download address, and the hosts that
/// address redirects to.
pub const GITHUB_HOSTS: [&str; 4] = [
    GITHUB_API,
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// The variable that points a debug build at a loopback server: `http://127.0.0.1:<port>` or `http://localhost:<port>`
/// (asked as `127.0.0.1`). A release build never reads it.
pub const BASE_VARIABLE: &str = "DEVTAB_UPDATE_BASE";

/// The variable that chooses the order of the sources: `auto` or `github` (spec §5.1).
pub const SOURCE_VARIABLE: &str = "DEVTAB_UPDATE_SOURCE";

/// The path of the GitHub release list under a loopback base: the test server answers it as GitHub's API would.
pub const LOOPBACK_RELEASES: &str = "/github/releases";

/// What this build was given for its production addresses: what `devtab update status` and the documents can name
/// ("the host the build was given") without the source naming it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    /// The release service's host (and port, when not 443), from `DEVTAB_UPDATE_SERVICE_URL`; `None`: no service.
    pub service_host: Option<String>,
    /// `<owner>/<name>` from `DEVTAB_UPDATE_GITHUB_REPO`; `None`: no GitHub.
    pub repository: Option<String>,
}

impl Built {
    /// What this build was compiled with. The build script refused anything else, so a value here is a good one; one
    /// that is not would read as absent.
    pub fn this() -> Built {
        Built::of(
            option_env!("DEVTAB_UPDATE_SERVICE_URL"),
            option_env!("DEVTAB_UPDATE_GITHUB_REPO"),
        )
    }

    /// What `service` and `repository` say, each `None` when absent, empty or not good.
    pub fn of(service: Option<&str>, repository: Option<&str>) -> Built {
        let service_host = given(service)
            .and_then(|value| build_input::service_origin(value).ok())
            .map(|origin| origin.trim_start_matches("https://").to_owned());
        let repository = given(repository)
            .and_then(|value| build_input::github_repository(value).ok())
            .map(str::to_owned);
        Built {
            service_host,
            repository,
        }
    }

    /// Whether the build has neither source.
    pub fn is_empty(&self) -> bool {
        self.service_host.is_none() && self.repository.is_none()
    }
}

/// A value that is set and not empty.
fn given(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

/// One host of the allow-list: its name and port.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Host {
    name: String,
    port: u16,
}

impl Host {
    /// `name` or `name:port`; a name without a port is https's 443.
    fn parse(text: &str) -> Option<Host> {
        let url = Url::parse(&format!("https://{text}/")).ok()?;
        if url.path() != "/" || !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        Some(Host {
            name: url.host_str()?.to_owned(),
            port: url.port_or_known_default()?,
        })
    }

    fn is_loopback(&self) -> bool {
        matches!(self.name.as_str(), "127.0.0.1" | "localhost")
    }
}

/// The addresses a check asks and a download fetches from: one source or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    service: Option<Url>,
    releases: Option<Url>,
    hosts: Vec<Host>,
    /// Plain http is allowed: a loopback base only.
    plain: bool,
}

impl Endpoints {
    /// The addresses of `service` (an origin), `releases` (the GitHub list, no query) and the allow-list `hosts`; at
    /// least one of the two. `None` unless each address given is on the list, carries no user, query or fragment, and
    /// is https — or, with `plain`, http on loopback hosts only.
    pub(crate) fn new(
        service: Option<&str>,
        releases: Option<&str>,
        hosts: &[&str],
        plain: bool,
    ) -> Option<Endpoints> {
        let hosts: Vec<Host> = hosts
            .iter()
            .map(|host| Host::parse(host))
            .collect::<Option<_>>()?;
        if hosts.is_empty() || (plain && !hosts.iter().all(Host::is_loopback)) {
            return None;
        }
        let parse = |text: Option<&str>| match text {
            Some(text) => Url::parse(text).ok().map(Some),
            None => Some(None),
        };
        let endpoints = Endpoints {
            service: parse(service)?,
            releases: parse(releases)?,
            hosts,
            plain,
        };
        if endpoints.service.is_none() && endpoints.releases.is_none() {
            return None;
        }
        let origin = endpoints
            .service
            .as_ref()
            .is_none_or(|url| url.path() == "/");
        for url in endpoints.service.iter().chain(&endpoints.releases) {
            if !endpoints.allows(url) || url.query().is_some() || url.fragment().is_some() {
                return None;
            }
        }
        origin.then_some(endpoints)
    }

    /// The production addresses: what this build was compiled with ([`Built::this`]), or
    /// [`Refusal::NoAddresses`] when it has neither.
    pub fn production() -> Result<Endpoints, Refusal> {
        Endpoints::of_built(
            option_env!("DEVTAB_UPDATE_SERVICE_URL"),
            option_env!("DEVTAB_UPDATE_GITHUB_REPO"),
        )
    }

    /// The addresses of a build given `service` (`DEVTAB_UPDATE_SERVICE_URL`) and `repository`
    /// (`DEVTAB_UPDATE_GITHUB_REPO`): the service's origin and host; GitHub's API list of the repository's releases
    /// and GitHub's hosts. Neither: [`Refusal::NoAddresses`]. A value that is not one (which the build script refuses
    /// before this could run): [`Refusal::BadAddress`].
    pub fn of_built(service: Option<&str>, repository: Option<&str>) -> Result<Endpoints, Refusal> {
        let bad = |name: &str, why: &str| Refusal::BadAddress(format!("{name}: {why}"));
        let origin = given(service)
            .map(build_input::service_origin)
            .transpose()
            .map_err(|why| bad(build_input::SERVICE_VARIABLE, why))?;
        let repository = given(repository)
            .map(build_input::github_repository)
            .transpose()
            .map_err(|why| bad(build_input::REPOSITORY_VARIABLE, why))?;
        if origin.is_none() && repository.is_none() {
            return Err(Refusal::NoAddresses);
        }
        let mut hosts: Vec<&str> = Vec::new();
        if let Some(origin) = &origin {
            hosts.push(origin.trim_start_matches("https://"));
        }
        let releases = repository
            .map(|repository| format!("https://{GITHUB_API}/repos/{repository}/releases"));
        if releases.is_some() {
            hosts.extend(GITHUB_HOSTS);
        }
        Endpoints::new(origin.as_deref(), releases.as_deref(), &hosts, false)
            .ok_or_else(|| bad("the addresses", "not usable"))
    }

    /// A server on this machine's loopback address that answers as both sources: the release service at its root,
    /// GitHub's release list at [`LOOPBACK_RELEASES`]. What a test serves from, and what a debug build's live check
    /// points at.
    pub fn loopback(port: u16) -> Endpoints {
        Endpoints {
            service: Some(loopback_url(port, "/")),
            releases: Some(loopback_url(port, LOOPBACK_RELEASES)),
            hosts: vec![Host {
                name: "127.0.0.1".to_owned(),
                port,
            }],
            plain: true,
        }
    }

    /// The addresses this build uses, given what `DEVTAB_UPDATE_BASE` holds.
    ///
    /// A release build answers [`Endpoints::production`] whatever the variable holds. A debug build answers the
    /// variable when it names a loopback server ([`Endpoints::loopback`]), refuses anything else
    /// ([`Refusal::BaseRefused`]) so that a typo never reaches a real host, and answers production without it.
    pub fn chosen(variable: Option<&str>) -> Result<Endpoints, Refusal> {
        Endpoints::chosen_in(variable, cfg!(debug_assertions))
    }

    fn chosen_in(variable: Option<&str>, debug_build: bool) -> Result<Endpoints, Refusal> {
        match variable.map(str::trim) {
            Some(value) if debug_build && !value.is_empty() => loopback_port(value)
                .map(Endpoints::loopback)
                .ok_or_else(|| Refusal::BaseRefused(value.to_owned())),
            _ => Endpoints::production(),
        }
    }

    /// Whether `url` may be opened: https (http only on a loopback base), no user or password, a host of the list.
    pub fn allows(&self, url: &Url) -> bool {
        let scheme = url.scheme() == "https" || (self.plain && url.scheme() == "http");
        let (Some(name), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
            return false;
        };
        scheme
            && url.username().is_empty()
            && url.password().is_none()
            && self
                .hosts
                .iter()
                .any(|host| host.name == name && host.port == port)
    }

    /// Whether plain http is allowed: a loopback base.
    pub fn plain(&self) -> bool {
        self.plain
    }

    /// Whether `source` is one of these addresses'.
    pub fn has(&self, source: SourceId) -> bool {
        match source {
            SourceId::Service => self.service.is_some(),
            SourceId::Github => self.releases.is_some(),
        }
    }

    /// The release service's manifest: `<service>/downloads/devtab-companion`; `None` without the service.
    pub fn manifest_url(&self) -> Option<Url> {
        self.under_service(&format!("downloads/{SLUG}"))
    }

    /// A file's address on the release service, built by this program and never read from the manifest:
    /// `<service>/devtab-companion/<version>/<platform>/<file>`; `None` without the service.
    pub fn artifact_url(&self, version: &str, platform: Platform, file: &str) -> Option<Url> {
        self.under_service(&format!("{SLUG}/{version}/{}/{file}", platform.id()))
    }

    /// GitHub's list of releases, the newest first: `<releases>?per_page=<n>`; `None` without GitHub.
    pub fn releases_url(&self, per_page: u8) -> Option<Url> {
        let mut url = self.releases.clone()?;
        url.set_query(Some(&format!("per_page={per_page}")));
        Some(url)
    }

    /// The host a person is told a source is: the release service's, or GitHub's API's; `None` when it is not one
    /// of these addresses'.
    pub fn host(&self, source: SourceId) -> Option<&str> {
        match source {
            SourceId::Service => self.service.as_ref(),
            SourceId::Github => self.releases.as_ref(),
        }
        .and_then(Url::host_str)
    }

    fn under_service(&self, path: &str) -> Option<Url> {
        // The origin ends in `/` (Endpoints::new); a path of plain segments joins under it.
        self.service.as_ref()?.join(path).ok()
    }
}

fn loopback_url(port: u16, path: &str) -> Url {
    // A literal address and a port: always an address.
    Url::parse(&format!("http://127.0.0.1:{port}{path}"))
        .unwrap_or_else(|_| unreachable!("a loopback address is an address"))
}

/// The port of `http://127.0.0.1:<port>` or `http://localhost:<port>` (a trailing slash allowed), and nothing else.
fn loopback_port(value: &str) -> Option<u16> {
    let rest = value.strip_prefix("http://")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let port = ["127.0.0.1:", "localhost:"]
        .iter()
        .find_map(|host| rest.strip_prefix(host))?;
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    (port != 0).then_some(port)
}

/// One of the two sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceId {
    /// The release service (spec §1.1).
    Service,
    /// GitHub Releases of the companion's repository (spec §1.2).
    Github,
}

impl SourceId {
    /// The word `update-state.json` and the journal use.
    pub fn key(self) -> &'static str {
        match self {
            SourceId::Service => "service",
            SourceId::Github => "github",
        }
    }

    pub fn parse(text: &str) -> Option<SourceId> {
        match text {
            "service" => Some(SourceId::Service),
            "github" => Some(SourceId::Github),
            _ => None,
        }
    }

    /// The other source.
    #[must_use]
    pub fn other(self) -> SourceId {
        match self {
            SourceId::Service => SourceId::Github,
            SourceId::Github => SourceId::Service,
        }
    }
}

/// The setting `[update] source` and `DEVTAB_UPDATE_SOURCE`: which source is asked first. Both are always asked when
/// the first fails (spec §10, question 2: no "one source only" in the first version).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Source {
    /// The release service, then GitHub.
    #[default]
    Auto,
    /// GitHub, then the release service.
    Github,
}

impl Source {
    /// The value as the file and the variable spell it.
    pub fn key(self) -> &'static str {
        match self {
            Source::Auto => "auto",
            Source::Github => "github",
        }
    }

    /// `auto` or `github`, in any case, white space around allowed; `None` for anything else.
    pub fn parse(text: &str) -> Option<Source> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Source::Auto),
            "github" => Some(Source::Github),
            _ => None,
        }
    }

    /// The sources in the order they are asked.
    pub fn order(self) -> [SourceId; 2] {
        match self {
            Source::Auto => [SourceId::Service, SourceId::Github],
            Source::Github => [SourceId::Github, SourceId::Service],
        }
    }
}

/// Where the value of [`Source`] came from, as `devtab update status` shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFrom {
    /// `DEVTAB_UPDATE_SOURCE`.
    Env,
    /// `[update] source` of `config.toml`.
    Config,
    /// Neither: `auto`.
    Default,
}

impl SourceFrom {
    pub fn key(self) -> &'static str {
        match self {
            SourceFrom::Env => "env",
            SourceFrom::Config => "config",
            SourceFrom::Default => "default",
        }
    }
}

/// The order of the sources, where it came from, and a value that was not understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSetting {
    pub source: Source,
    pub from: SourceFrom,
    /// The value that decided and was neither `auto` nor `github`: the journal warns of it, and the source is `auto`
    /// (spec §5.1).
    pub unknown: Option<String>,
}

impl SourceSetting {
    /// The setting, given `DEVTAB_UPDATE_SOURCE` and `[update] source`: the variable when it is set and not empty,
    /// else the file's value, else `auto`. The value that decides and is not understood gives `auto` and is kept in
    /// [`SourceSetting::unknown`].
    pub fn resolve(variable: Option<&str>, config: Option<&str>) -> SourceSetting {
        fn present(value: Option<&str>) -> Option<&str> {
            value.map(str::trim).filter(|v| !v.is_empty())
        }
        let (value, from) = match (present(variable), present(config)) {
            (Some(value), _) => (value, SourceFrom::Env),
            (None, Some(value)) => (value, SourceFrom::Config),
            (None, None) => {
                return SourceSetting {
                    source: Source::Auto,
                    from: SourceFrom::Default,
                    unknown: None,
                };
            }
        };
        match Source::parse(value) {
            Some(source) => SourceSetting {
                source,
                from,
                unknown: None,
            },
            None => SourceSetting {
                source: Source::Auto,
                from,
                unknown: Some(value.to_owned()),
            },
        }
    }
}

/// What a check reads at most, as data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most of the release service's manifest or a `.update` file read: a body over it is a source that failed
    /// (`bad-body`), never a truncated parse. 256 KiB (spec §1.3).
    pub body: u64,
    /// The most of GitHub's release list read: 1 MiB. A release in the list takes 15–25 KB (its files, each with
    /// its uploader, and its notes), so 256 KiB would overflow after about ten releases; the main session's default
    /// (2026-12-11), not the specification's number.
    pub list_body: u64,
    /// How many releases GitHub lists, the newest first: 10 (the main session's default; the specification says 20).
    /// Only the newest matter: a check takes the newest verified version above the running one.
    pub per_page: u8,
    /// How many redirects GitHub may take a request through, each to a host of the list, https only (spec §1.3: two).
    /// The release service takes none.
    pub redirects: u8,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            body: 256 * 1024,
            list_body: 1024 * 1024,
            per_page: 10,
            redirects: 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{https_endpoints, https_endpoints_of};

    #[test]
    fn the_addresses_are_the_services_and_githubs_shape() {
        let endpoints = https_endpoints();
        assert_eq!(
            endpoints.manifest_url().unwrap().as_str(),
            "https://releases.example/downloads/devtab-companion"
        );
        assert_eq!(
            endpoints
                .artifact_url(
                    "0.2.0",
                    Platform::MacosAarch64,
                    "devtab-0.2.0-macos-arm64.tar.gz"
                )
                .unwrap()
                .as_str(),
            "https://releases.example/devtab-companion/0.2.0/macos-aarch64/devtab-0.2.0-macos-arm64.tar.gz"
        );
        assert_eq!(
            endpoints.releases_url(20).unwrap().as_str(),
            "https://api.github.example/repos/owner/companion/releases?per_page=20"
        );
        assert_eq!(endpoints.host(SourceId::Service), Some("releases.example"));
        assert_eq!(endpoints.host(SourceId::Github), Some("api.github.example"));
        let loopback = Endpoints::loopback(8080);
        assert_eq!(
            loopback.manifest_url().unwrap().as_str(),
            "http://127.0.0.1:8080/downloads/devtab-companion"
        );
        assert_eq!(
            loopback.releases_url(20).unwrap().as_str(),
            "http://127.0.0.1:8080/github/releases?per_page=20"
        );
        // One source: the other's addresses are none.
        let service = https_endpoints_of(true, false);
        assert!(service.has(SourceId::Service) && !service.has(SourceId::Github));
        assert_eq!(service.releases_url(20), None);
        assert_eq!(service.host(SourceId::Github), None);
        let github = https_endpoints_of(false, true);
        assert!(github.has(SourceId::Github) && !github.has(SourceId::Service));
        assert_eq!(github.manifest_url(), None);
        assert_eq!(
            github.artifact_url(
                "0.2.0",
                Platform::LinuxX64,
                "devtab-0.2.0-linux-x86_64.tar.gz"
            ),
            None
        );
    }

    /// Only https, only hosts of the list, no user in an address; plain http only on a loopback base. Red by
    /// comparing the host alone, or by allowing http.
    #[test]
    fn only_the_hosts_of_the_list_over_https_are_opened() {
        let endpoints = https_endpoints();
        for allowed in [
            "https://releases.example/devtab-companion/0.2.0/x",
            "https://github.example/owner/companion/releases/download/v0.2.0/devtab-0.2.0-linux-x86_64.tar.gz",
            "https://objects.github.example/abc?sig=1",
            "https://RELEASES.example/x",
            "https://releases.example:443/x",
        ] {
            assert!(endpoints.allows(&Url::parse(allowed).unwrap()), "{allowed}");
        }
        for refused in [
            "http://releases.example/x",
            "https://releases.example:8443/x",
            "https://releases.example.evil.example/x",
            "https://evil.example/releases.example",
            "https://user@releases.example/x",
            "https://user:pass@releases.example/x",
            "ftp://releases.example/x",
            "file:///etc/passwd",
            "https://127.0.0.1/x",
        ] {
            assert!(
                !endpoints.allows(&Url::parse(refused).unwrap()),
                "{refused}"
            );
        }
        let loopback = Endpoints::loopback(8080);
        assert!(loopback.allows(&Url::parse("http://127.0.0.1:8080/x").unwrap()));
        assert!(!loopback.allows(&Url::parse("http://127.0.0.1:8081/x").unwrap()));
        assert!(!loopback.allows(&Url::parse("http://releases.example/x").unwrap()));
        assert!(loopback.plain() && !endpoints.plain());
    }

    /// The addresses must be on their own list, https, and an origin for the service; plain http only for loopback
    /// hosts; at least one source.
    #[test]
    fn addresses_off_their_own_list_are_refused() {
        let hosts = &["releases.example", "api.github.example"][..];
        let list = "https://api.github.example/repos/owner/companion/releases";
        let query = format!("{list}?per_page=1");
        for (service, releases, hosts, plain) in [
            (Some("https://other.example"), Some(list), hosts, false),
            (
                Some("https://releases.example"),
                Some("https://api.other.example/r"),
                hosts,
                false,
            ),
            (Some("http://releases.example"), Some(list), hosts, false),
            (
                Some("https://releases.example/sub"),
                Some(list),
                hosts,
                false,
            ),
            (
                Some("https://releases.example"),
                Some(query.as_str()),
                hosts,
                false,
            ),
            (Some("https://releases.example"), Some(list), &[][..], false),
            (
                Some("http://releases.example"),
                Some("http://api.github.example/r"),
                hosts,
                true,
            ),
            (
                Some("https://releases.example"),
                Some(list),
                &["releases.example/path"][..],
                false,
            ),
            (None, None, hosts, false),
        ] {
            assert_eq!(
                Endpoints::new(service, releases, hosts, plain),
                None,
                "{service:?} {releases:?} {hosts:?}"
            );
        }
        assert!(
            Endpoints::new(Some("https://releases.example/"), Some(list), hosts, false).is_some()
        );
        assert!(Endpoints::new(None, Some(list), hosts, false).is_some());
        assert!(Endpoints::new(Some("https://releases.example"), None, hosts, false).is_some());
    }

    /// The owner's decision of 2026-12-11: the production addresses are the build's input. Given as data here, never
    /// read from the test run's environment: neither is a refusal; one is that source alone; both are both; the
    /// service's host and GitHub's four hosts make the list, nothing else.
    #[test]
    fn the_production_addresses_are_what_the_build_was_given() {
        assert_eq!(Endpoints::of_built(None, None), Err(Refusal::NoAddresses));
        assert_eq!(
            Endpoints::of_built(Some(""), None),
            Err(Refusal::NoAddresses)
        );

        let service = Endpoints::of_built(Some("https://releases.example"), None).unwrap();
        assert!(service.has(SourceId::Service) && !service.has(SourceId::Github));
        assert_eq!(
            service.manifest_url().unwrap().as_str(),
            "https://releases.example/downloads/devtab-companion"
        );
        assert!(service.allows(&Url::parse("https://releases.example/x").unwrap()));
        assert!(!service.allows(&Url::parse("https://api.github.com/x").unwrap()));

        let github = Endpoints::of_built(None, Some("owner/companion")).unwrap();
        assert!(github.has(SourceId::Github) && !github.has(SourceId::Service));
        assert_eq!(
            github.releases_url(20).unwrap().as_str(),
            "https://api.github.com/repos/owner/companion/releases?per_page=20"
        );
        for host in GITHUB_HOSTS {
            assert!(
                github.allows(&Url::parse(&format!("https://{host}/x")).unwrap()),
                "{host}"
            );
        }
        assert!(!github.allows(&Url::parse("https://releases.example/x").unwrap()));

        let both = Endpoints::of_built(
            Some("https://releases.example:8443/"),
            Some("owner/companion"),
        )
        .unwrap();
        assert!(both.has(SourceId::Service) && both.has(SourceId::Github));
        assert_eq!(
            both.manifest_url().unwrap().as_str(),
            "https://releases.example:8443/downloads/devtab-companion"
        );
        assert!(!both.plain());
        assert_eq!(both.hosts.len(), 1 + GITHUB_HOSTS.len());

        // What the build shows: the host it was given, the repository, or none.
        assert_eq!(
            Built::of(
                Some("https://releases.example:8443/"),
                Some("owner/companion")
            ),
            Built {
                service_host: Some("releases.example:8443".to_owned()),
                repository: Some("owner/companion".to_owned()),
            }
        );
        assert!(Built::of(None, Some("")).is_empty());
        assert!(Built::of(Some("http://releases.example"), Some("no-slash")).is_empty());
        // This build's own: whatever it was given, it agrees with its production addresses.
        let built = Built::this();
        match Endpoints::production() {
            Ok(endpoints) => {
                assert_eq!(
                    endpoints.host(SourceId::Service).is_some(),
                    built.service_host.is_some()
                );
                assert_eq!(endpoints.has(SourceId::Github), built.repository.is_some());
            }
            Err(refusal) => {
                assert_eq!(refusal, Refusal::NoAddresses);
                assert!(built.is_empty());
            }
        }
    }

    /// A value that is not a base or a repository is refused by name (the build script refuses it first, with the same
    /// check). Red by taking any string.
    #[test]
    fn a_production_address_that_is_not_one_is_refused() {
        for service in [
            "http://releases.example",
            "releases.example",
            "https://releases.example/path",
            "https://releases.example/?q=1",
            "https://releases.example#x",
            "https://user@releases.example",
            "https://user:pass@releases.example",
            "https://RELEASES.example",
            "https://releases",
            "https://releases..example",
            "https://-releases.example",
            "https://releases.example:0",
            "https://releases.example:70000",
            "https://releases.example:",
            "https://releases.example:+1",
            " https://releases.example",
            "https://releases.example ",
            "https://releases.example//",
            "https://releases.example\\x",
        ] {
            assert!(
                matches!(Endpoints::of_built(Some(service), None), Err(Refusal::BadAddress(why)) if why.starts_with("DEVTAB_UPDATE_SERVICE_URL")),
                "{service:?}"
            );
            assert!(build_input::service_origin(service).is_err(), "{service:?}");
        }
        for repository in [
            "companion",
            "owner/",
            "/companion",
            "owner/companion/extra",
            "-owner/companion",
            "owner-/companion",
            "own er/companion",
            "owner/compa nion",
            "owner/..",
            "owner/.",
            "owner/compan!on",
            "https://github.com/owner/companion",
            &"o".repeat(40),
        ] {
            assert!(
                matches!(Endpoints::of_built(None, Some(repository)), Err(Refusal::BadAddress(why)) if why.starts_with("DEVTAB_UPDATE_GITHUB_REPO")),
                "{repository:?}"
            );
        }
        for (good, origin) in [
            ("https://releases.example", "https://releases.example"),
            ("https://releases.example/", "https://releases.example"),
            (
                "https://releases.example:8443",
                "https://releases.example:8443",
            ),
            ("https://a-b.c1.example", "https://a-b.c1.example"),
        ] {
            assert_eq!(build_input::service_origin(good), Ok(origin.to_owned()));
        }
        for good in ["owner/companion", "Own-er1/devtab.dev_server-2", "o/c"] {
            assert_eq!(build_input::github_repository(good), Ok(good));
        }
        assert_eq!(
            Refusal::BadAddress("x".into()).to_string(),
            "this build's update address is not one: x"
        );
    }

    /// A release build answers production whatever the variable says; a debug build takes loopback and refuses
    /// everything else. Red by reading the variable in every build.
    #[test]
    fn a_base_is_honoured_only_in_a_debug_build_and_only_on_loopback() {
        let production = Endpoints::production();
        for value in [
            "http://127.0.0.1:8080",
            "http://evil.example",
            "https://evil.example",
        ] {
            assert_eq!(
                Endpoints::chosen_in(Some(value), false),
                production,
                "{value}"
            );
        }
        for (value, port) in [
            ("http://127.0.0.1:8080/", 8080),
            ("http://localhost:9", 9),
            (" http://127.0.0.1:7 ", 7),
        ] {
            assert_eq!(
                Endpoints::chosen_in(Some(value), true),
                Ok(Endpoints::loopback(port)),
                "{value}"
            );
        }
        for value in [
            "http://evil.example:80",
            "https://127.0.0.1:8080",
            "http://127.0.0.2:8080",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://127.0.0.1:+80",
            "http://127.0.0.1:8080/path",
            "http://127.0.0.1.evil.example:8080",
            "http://[::1]:8080",
        ] {
            assert_eq!(
                Endpoints::chosen_in(Some(value), true),
                Err(Refusal::BaseRefused(value.trim().to_owned())),
                "{value}"
            );
        }
        assert_eq!(Endpoints::chosen_in(None, true), production);
        assert_eq!(Endpoints::chosen_in(Some("  "), true), production);
        assert_eq!(
            Endpoints::chosen(Some("http://127.0.0.1:8080")),
            if cfg!(debug_assertions) {
                Ok(Endpoints::loopback(8080))
            } else {
                production
            }
        );
    }

    #[test]
    fn the_order_follows_the_setting() {
        assert_eq!(Source::Auto.order(), [SourceId::Service, SourceId::Github]);
        assert_eq!(
            Source::Github.order(),
            [SourceId::Github, SourceId::Service]
        );
        assert_eq!(Source::default(), Source::Auto);
        for source in [Source::Auto, Source::Github] {
            assert_eq!(Source::parse(source.key()), Some(source));
        }
        for id in [SourceId::Service, SourceId::Github] {
            assert_eq!(SourceId::parse(id.key()), Some(id));
            assert_eq!(id.other().other(), id);
        }
        assert_eq!(Source::parse(" GitHub "), Some(Source::Github));
        assert_eq!(Source::parse("releases"), None);
        assert_eq!(SourceId::parse("Service"), None);
    }

    /// The variable overrides the file; an empty variable is not set; a value not understood is `auto` and said.
    #[test]
    fn the_variable_overrides_the_file_and_an_unknown_value_is_auto() {
        let setting = |source, from, unknown: Option<&str>| SourceSetting {
            source,
            from,
            unknown: unknown.map(str::to_owned),
        };
        for (variable, config, expected) in [
            (None, None, setting(Source::Auto, SourceFrom::Default, None)),
            (
                Some("github"),
                None,
                setting(Source::Github, SourceFrom::Env, None),
            ),
            (
                Some("auto"),
                Some("github"),
                setting(Source::Auto, SourceFrom::Env, None),
            ),
            (
                None,
                Some("github"),
                setting(Source::Github, SourceFrom::Config, None),
            ),
            (
                Some(""),
                Some("github"),
                setting(Source::Github, SourceFrom::Config, None),
            ),
            (
                Some("githb"),
                Some("github"),
                setting(Source::Auto, SourceFrom::Env, Some("githb")),
            ),
            (
                None,
                Some("releases"),
                setting(Source::Auto, SourceFrom::Config, Some("releases")),
            ),
        ] {
            assert_eq!(
                SourceSetting::resolve(variable, config),
                expected,
                "{variable:?} {config:?}"
            );
        }
        assert_eq!(SourceFrom::Env.key(), "env");
        assert_eq!(SourceFrom::Config.key(), "config");
        assert_eq!(SourceFrom::Default.key(), "default");
    }

    #[test]
    fn the_limits_are_the_defaults() {
        let limits = Limits::default();
        assert_eq!(limits.body, 262_144);
        assert_eq!(limits.list_body, 1_048_576);
        assert_eq!(limits.per_page, 10);
        assert_eq!(limits.redirects, 2);
    }
}
