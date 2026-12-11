//! Where the update asks, and in which order (spec §1, §5.1).
//!
//! - **The addresses** ([`Endpoints`]): the release service's origin, the GitHub API's list of this repository's
//!   releases, and the allow-list of hosts either may send this program to. A request goes only to a host of the list
//!   and only over https ([`Endpoints::allows`]). A release build has one set, [`PRODUCTION`], and no way to change it;
//!   a debug build may be pointed at a loopback server through `DEVTAB_UPDATE_BASE` and at nothing else
//!   ([`Endpoints::chosen`]) — that is how the tests and a live check of a debug build run.
//! - **The order** ([`Source`]): `auto` asks the release service first and GitHub when it fails; `github` the other
//!   way round. `DEVTAB_UPDATE_SOURCE` overrides `[update] source` of `config.toml` ([`SourceSetting::resolve`]).
//! - **The limits** ([`Limits`]): the most of a body read, how many releases GitHub lists, how many redirects GitHub may
//!   take.

use crate::{Platform, Refusal, SLUG, Url};

/// The production addresses, as a release build asks them (spec §1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Production {
    /// The release service's origin (`https://<host>`): the manifest is `<origin>/downloads/devtab-companion`, a file
    /// `<origin>/devtab-companion/<version>/<platform>/<file>`.
    pub service: &'static str,
    /// The GitHub API's list of the companion repository's releases (`https://<api host>/repos/<owner>/<repository>/
    /// releases`), without a query.
    pub releases: &'static str,
    /// Every host either source may send this program to: the service's, GitHub's API and download hosts and the
    /// hosts GitHub redirects a download to.
    pub hosts: &'static [&'static str],
}

// BEGIN PRODUCTION — the one place the production addresses are set. Not set yet: whether the public repository may
// name the release service's host and the companion repository's owner is the owner's decision. Until it is set, a
// release build asks nothing and offers nothing (`Refusal::NoAddresses`), as without a key.
pub const PRODUCTION: Option<Production> = None;
// END PRODUCTION

/// The variable that points a debug build at a loopback server: `http://127.0.0.1:<port>` or `http://localhost:<port>`
/// (asked as `127.0.0.1`). A release build never reads it.
pub const BASE_VARIABLE: &str = "DEVTAB_UPDATE_BASE";

/// The variable that chooses the order of the sources: `auto` or `github` (spec §5.1).
pub const SOURCE_VARIABLE: &str = "DEVTAB_UPDATE_SOURCE";

/// The path of the GitHub release list under a loopback base: the test server answers it as GitHub's API would.
pub const LOOPBACK_RELEASES: &str = "/github/releases";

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

/// The addresses a check asks and a download fetches from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    service: Url,
    releases: Url,
    hosts: Vec<Host>,
    /// Plain http is allowed: a loopback base only.
    plain: bool,
}

impl Endpoints {
    /// The addresses of `service` (an origin), `releases` (the GitHub list, no query) and the allow-list `hosts`.
    /// `None` unless both addresses are on the list, carry no user, query or fragment, and are https — or, with
    /// `plain`, http on loopback hosts only.
    pub(crate) fn new(
        service: &str,
        releases: &str,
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
        let endpoints = Endpoints {
            service: Url::parse(service).ok()?,
            releases: Url::parse(releases).ok()?,
            hosts,
            plain,
        };
        let plain_origin = endpoints.service.path() == "/";
        for url in [&endpoints.service, &endpoints.releases] {
            if !endpoints.allows(url) || url.query().is_some() || url.fragment().is_some() {
                return None;
            }
        }
        plain_origin.then_some(endpoints)
    }

    /// The production addresses, or [`Refusal::NoAddresses`] while [`PRODUCTION`] is not set.
    pub fn production() -> Result<Endpoints, Refusal> {
        let production = PRODUCTION.as_ref().ok_or(Refusal::NoAddresses)?;
        Endpoints::new(
            production.service,
            production.releases,
            production.hosts,
            false,
        )
        .ok_or(Refusal::NoAddresses)
    }

    /// A server on this machine's loopback address that answers as both sources: the release service at its root,
    /// GitHub's release list at [`LOOPBACK_RELEASES`]. What a test serves from, and what a debug build's live check
    /// points at.
    pub fn loopback(port: u16) -> Endpoints {
        Endpoints {
            service: loopback_url(port, "/"),
            releases: loopback_url(port, LOOPBACK_RELEASES),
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

    /// The release service's manifest: `<service>/downloads/devtab-companion`.
    pub fn manifest_url(&self) -> Url {
        self.under_service(&format!("downloads/{SLUG}"))
    }

    /// A file's address on the release service, built by this program and never read from the manifest:
    /// `<service>/devtab-companion/<version>/<platform>/<file>`.
    pub fn artifact_url(&self, version: &str, platform: Platform, file: &str) -> Url {
        self.under_service(&format!("{SLUG}/{version}/{}/{file}", platform.id()))
    }

    /// GitHub's list of releases, the newest first: `<releases>?per_page=<n>`.
    pub fn releases_url(&self, per_page: u8) -> Url {
        let mut url = self.releases.clone();
        url.set_query(Some(&format!("per_page={per_page}")));
        url
    }

    /// The host a person is told a source is: the release service's, or GitHub's API's.
    pub fn host(&self, source: SourceId) -> &str {
        let url = match source {
            SourceId::Service => &self.service,
            SourceId::Github => &self.releases,
        };
        url.host_str().unwrap_or_default()
    }

    fn under_service(&self, path: &str) -> Url {
        // The origin ends in `/` (Endpoints::new); a path of plain segments joins under it.
        self.service
            .join(path)
            .unwrap_or_else(|_| self.service.clone())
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
    /// The most of a manifest, a release list or a `.update` file read: a body over it is a source that failed
    /// (`bad-body`), never a truncated parse. 256 KiB (spec §1.3).
    pub body: u64,
    /// How many releases GitHub lists, the newest first (spec §1.2: 20).
    pub per_page: u8,
    /// How many redirects GitHub may take a request through, each to a host of the list, https only (spec §1.3: two).
    /// The release service takes none.
    pub redirects: u8,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            body: 256 * 1024,
            per_page: 20,
            redirects: 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn https() -> Endpoints {
        Endpoints::new(
            "https://releases.example",
            "https://api.github.example/repos/owner/companion/releases",
            &[
                "releases.example",
                "api.github.example",
                "github.example",
                "objects.github.example",
            ],
            false,
        )
        .expect("endpoints")
    }

    #[test]
    fn the_addresses_are_the_services_and_githubs_shape() {
        let endpoints = https();
        assert_eq!(
            endpoints.manifest_url().as_str(),
            "https://releases.example/downloads/devtab-companion"
        );
        assert_eq!(
            endpoints
                .artifact_url(
                    "0.2.0",
                    Platform::MacosAarch64,
                    "devtab-0.2.0-macos-arm64.tar.gz"
                )
                .as_str(),
            "https://releases.example/devtab-companion/0.2.0/macos-aarch64/devtab-0.2.0-macos-arm64.tar.gz"
        );
        assert_eq!(
            endpoints.releases_url(20).as_str(),
            "https://api.github.example/repos/owner/companion/releases?per_page=20"
        );
        assert_eq!(endpoints.host(SourceId::Service), "releases.example");
        assert_eq!(endpoints.host(SourceId::Github), "api.github.example");
        let loopback = Endpoints::loopback(8080);
        assert_eq!(
            loopback.manifest_url().as_str(),
            "http://127.0.0.1:8080/downloads/devtab-companion"
        );
        assert_eq!(
            loopback.releases_url(20).as_str(),
            "http://127.0.0.1:8080/github/releases?per_page=20"
        );
    }

    /// Only https, only hosts of the list, no user in an address; plain http only on a loopback base. Red by
    /// comparing the host alone, or by allowing http.
    #[test]
    fn only_the_hosts_of_the_list_over_https_are_opened() {
        let endpoints = https();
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
    /// hosts.
    #[test]
    fn addresses_off_their_own_list_are_refused() {
        let hosts = &["releases.example", "api.github.example"][..];
        let list = "https://api.github.example/repos/owner/companion/releases";
        for (service, releases, hosts, plain) in [
            ("https://other.example", list, hosts, false),
            (
                "https://releases.example",
                "https://api.other.example/r",
                hosts,
                false,
            ),
            ("http://releases.example", list, hosts, false),
            ("https://releases.example/sub", list, hosts, false),
            (
                "https://releases.example",
                &format!("{list}?per_page=1"),
                hosts,
                false,
            ),
            ("https://releases.example", list, &[][..], false),
            (
                "http://releases.example",
                "http://api.github.example/r",
                hosts,
                true,
            ),
            (
                "https://releases.example",
                list,
                &["releases.example/path"][..],
                false,
            ),
        ] {
            assert_eq!(
                Endpoints::new(service, releases, hosts, plain),
                None,
                "{service} {releases} {hosts:?}"
            );
        }
        assert!(Endpoints::new("https://releases.example/", list, hosts, false).is_some());
    }

    /// Until the owner sets them, the production addresses are a refusal; once set, they are https and on their own
    /// list.
    #[test]
    fn the_production_addresses_are_set_in_one_place() {
        match PRODUCTION {
            None => assert_eq!(Endpoints::production(), Err(Refusal::NoAddresses)),
            Some(production) => {
                let endpoints = Endpoints::production().expect("the production addresses");
                assert!(!endpoints.plain());
                assert!(production.service.starts_with("https://"));
                assert!(production.releases.starts_with("https://"));
            }
        }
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
    fn the_limits_are_the_specifications() {
        let limits = Limits::default();
        assert_eq!(limits.body, 262_144);
        assert_eq!(limits.per_page, 20);
        assert_eq!(limits.redirects, 2);
    }
}
