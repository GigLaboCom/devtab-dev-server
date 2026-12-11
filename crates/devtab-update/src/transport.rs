//! The seam every request goes through, and the real transport behind it.
//!
//! [`Transport`] is one `GET` and nothing more: no redirect followed, no retry, no cookie, no header but `Accept`
//! and `User-Agent`. What may be asked — the hosts, the scheme, the redirects a source may take, how much of a body
//! is read — is decided above it ([`crate::fetch`]), so that a test's own transport, or a later one, cannot widen it.
//!
//! [`Http`] is reqwest's blocking client over rustls with ring and the system's trust store
//! (`rustls-platform-verifier`), as the server's own HTTP client is built. Blocking because the supervisor's work runs
//! on threads of its own, not in an async runtime: a check is one call on the caller's thread. It must not be made or
//! dropped inside a tokio runtime (reqwest's blocking client runs one of its own).

use std::io::{self, Read};
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{ACCEPT, CONTENT_LENGTH, LOCATION};

use crate::endpoints::Endpoints;
use crate::{Refusal, USER_AGENT, Url};

/// What a request accepts: the only header it carries besides `User-Agent` (spec §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accept {
    /// The release service's manifest.
    Json,
    /// GitHub's API.
    GithubJson,
    /// An archive or a `.update` file.
    Bytes,
}

impl Accept {
    pub fn value(self) -> &'static str {
        match self {
            Accept::Json => "application/json",
            Accept::GithubJson => "application/vnd.github+json",
            Accept::Bytes => "application/octet-stream",
        }
    }
}

/// An answer's head, and its body to read.
pub struct Reply {
    pub status: u16,
    /// `Location`, for a redirect.
    pub location: Option<String>,
    /// `x-ratelimit-remaining`, which tells GitHub's exhausted limit from another 403.
    pub rate_limit_remaining: Option<String>,
    /// `Content-Length`, when the answer announces one.
    pub length: Option<u64>,
    /// The body. A read that times out fails with [`io::ErrorKind::TimedOut`].
    pub body: Box<dyn Read + Send>,
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reply")
            .field("status", &self.status)
            .field("location", &self.location)
            .field("rate_limit_remaining", &self.rate_limit_remaining)
            .field("length", &self.length)
            .finish_non_exhaustive()
    }
}

/// Why a request had no answer at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportError {
    /// The connection took longer than its time to open, or the answer than its time to come.
    Timeout,
    /// The host's name could not be resolved.
    Dns,
    /// Refused, reset, unreachable.
    Connection,
    /// The secure connection failed: a certificate the system does not trust, a protocol error.
    Tls,
}

/// One `GET` of a URL the layer above has allowed, with `Accept` and `User-Agent: devtab-companion` and nothing else;
/// no redirect followed.
pub trait Transport: Send + Sync {
    fn get(&self, url: &Url, accept: Accept) -> Result<Reply, TransportError>;
}

impl<T: Transport + ?Sized> Transport for Arc<T> {
    fn get(&self, url: &Url, accept: Accept) -> Result<Reply, TransportError> {
        (**self).get(url, accept)
    }
}

/// A proxy for the update's requests: what the environment `devtab env capture` keeps names (`HTTPS_PROXY` or
/// `ALL_PROXY`, and `NO_PROXY`). Never used for a loopback base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proxy {
    /// `http://`, `https://` or `socks5://` and the proxy's address.
    pub url: String,
    /// `NO_PROXY`: the hosts asked directly.
    pub no_proxy: Option<String>,
}

impl Proxy {
    /// The proxy an environment's variables name: `HTTPS_PROXY` or `ALL_PROXY`, and `NO_PROXY`, in either case;
    /// none when neither is set. The caller hands the environment snapshot `devtab env capture` keeps, never the
    /// process's own.
    pub fn from_vars(vars: Option<&std::collections::BTreeMap<String, String>>) -> Option<Proxy> {
        let get = |names: &[&str]| {
            names.iter().find_map(|name| {
                vars.and_then(|v| v.get(*name))
                    .filter(|v| !v.trim().is_empty())
                    .cloned()
            })
        };
        get(&["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]).map(|url| Proxy {
            url,
            no_proxy: get(&["NO_PROXY", "no_proxy"]),
        })
    }
}

/// The network's settings, as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    /// How long a connection may take to open (spec §1.3: 10 s).
    pub connect_timeout: Duration,
    /// How long an answer may take to come once asked, and each read of a body (spec §1.3: 30 s).
    pub response_timeout: Duration,
    /// The proxy, when the environment names one. The process's own proxy variables are never read: `devtabd` is
    /// started by the service manager and has none, and what it uses is said here.
    pub proxy: Option<Proxy>,
}

impl Default for Network {
    fn default() -> Self {
        Network {
            connect_timeout: Duration::from_secs(10),
            response_timeout: Duration::from_secs(30),
            proxy: None,
        }
    }
}

/// The real transport.
pub struct Http {
    client: reqwest::blocking::Client,
}

impl Http {
    /// A client for `endpoints`: https only unless they are a loopback base, no redirect followed, no retry, no
    /// compression asked for, no proxy but the one `network` names (and none for loopback).
    pub fn new(endpoints: &Endpoints, network: &Network) -> Result<Http, Refusal> {
        let tls = tls_config().map_err(|e| Refusal::Client(e.to_string()))?;
        let mut builder = reqwest::blocking::Client::builder()
            .tls_backend_preconfigured(tls)
            .https_only(!endpoints.plain())
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .referer(false)
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_proxy()
            .user_agent(USER_AGENT)
            .connect_timeout(network.connect_timeout)
            .timeout(network.response_timeout);
        if let (Some(proxy), false) = (&network.proxy, endpoints.plain()) {
            let mut via =
                reqwest::Proxy::all(&proxy.url).map_err(|e| Refusal::Client(e.to_string()))?;
            if let Some(no_proxy) = &proxy.no_proxy {
                via = via.no_proxy(reqwest::NoProxy::from_string(no_proxy));
            }
            builder = builder.proxy(via);
        }
        let client = builder
            .build()
            .map_err(|e| Refusal::Client(e.to_string()))?;
        Ok(Http { client })
    }
}

/// rustls with ring and the operating system's trust store, as the server's HTTP client sets it up.
fn tls_config() -> Result<rustls::ClientConfig, rustls::Error> {
    use rustls_platform_verifier::BuilderVerifierExt as _;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()?
        .with_no_client_auth())
}

impl Transport for Http {
    fn get(&self, url: &Url, accept: Accept) -> Result<Reply, TransportError> {
        let response = self
            .client
            .get(url.clone())
            .header(ACCEPT, accept.value())
            .send()
            .map_err(|error| classify(&error))?;
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        Ok(Reply {
            status: response.status().as_u16(),
            location: header(LOCATION.as_str()),
            rate_limit_remaining: header("x-ratelimit-remaining"),
            length: header(CONTENT_LENGTH.as_str()).and_then(|value| value.trim().parse().ok()),
            body: Box::new(Body(response)),
        })
    }
}

/// A body whose read that timed out says so as [`io::ErrorKind::TimedOut`].
struct Body(reqwest::blocking::Response);

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf).map_err(|error| {
            let timed_out = error.kind() == io::ErrorKind::TimedOut
                || error
                    .get_ref()
                    .and_then(|inner| inner.downcast_ref::<reqwest::Error>())
                    .is_some_and(reqwest::Error::is_timeout);
            if timed_out {
                io::Error::new(io::ErrorKind::TimedOut, error)
            } else {
                error
            }
        })
    }
}

/// What reqwest's error was, in the update's terms.
fn classify(error: &reqwest::Error) -> TransportError {
    if error.is_timeout() {
        TransportError::Timeout
    } else if error.is_dns() {
        TransportError::Dns
    } else if is_tls(error) {
        TransportError::Tls
    } else {
        TransportError::Connection
    }
}

/// Whether a rustls error is in `error`'s chain: itself, a source, or the error an `io::Error` wraps (hyper's connector
/// wraps rustls's error in an `io::Error` inside another, and an `io::Error`'s `source` skips the one it wraps).
fn is_tls(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut next = vec![error];
    // A chain is short; the bound only keeps a cycle from running forever.
    for _ in 0..32 {
        let Some(error) = next.pop() else {
            return false;
        };
        if error.is::<rustls::Error>() {
            return true;
        }
        if let Some(inner) = error
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref)
        {
            next.push(inner);
        }
        next.extend(error.source());
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_timeouts_are_the_specifications() {
        let network = Network::default();
        assert_eq!(network.connect_timeout, Duration::from_secs(10));
        assert_eq!(network.response_timeout, Duration::from_secs(30));
        assert_eq!(network.proxy, None);
    }

    #[test]
    fn a_request_accepts_one_type() {
        assert_eq!(Accept::Json.value(), "application/json");
        assert_eq!(Accept::GithubJson.value(), "application/vnd.github+json");
        assert_eq!(Accept::Bytes.value(), "application/octet-stream");
    }

    /// A rustls error is a TLS failure wherever it sits in the chain; another error is not.
    #[test]
    fn a_rustls_error_in_the_chain_is_tls() {
        let tls = rustls::Error::InvalidMessage(rustls::InvalidMessage::InvalidContentType);
        let wrapped = io::Error::new(io::ErrorKind::InvalidData, tls.clone());
        // As hyper's connector reports it: an io::Error around an io::Error around rustls's.
        let twice = io::Error::other(io::Error::new(io::ErrorKind::InvalidData, tls.clone()));
        assert!(is_tls(&tls));
        assert!(is_tls(&wrapped));
        assert!(is_tls(&twice));
        assert!(!is_tls(&io::Error::from(io::ErrorKind::ConnectionRefused)));
        assert!(!is_tls(&io::Error::other(io::Error::from(
            io::ErrorKind::ConnectionReset
        ))));
    }

    /// A proxy that is not an address is refused when the client is made, not at the first request.
    #[test]
    fn a_proxy_that_is_not_an_address_is_refused() {
        let endpoints = crate::testing::https_endpoints();
        let network = Network {
            proxy: Some(Proxy {
                url: "not a proxy".into(),
                no_proxy: None,
            }),
            ..Network::default()
        };
        assert!(matches!(
            Http::new(&endpoints, &network),
            Err(Refusal::Client(_))
        ));
        let network = Network {
            proxy: Some(Proxy {
                url: "http://proxy.example:3128".into(),
                no_proxy: Some("localhost".into()),
            }),
            ..Network::default()
        };
        assert!(Http::new(&endpoints, &network).is_ok());
    }
}
