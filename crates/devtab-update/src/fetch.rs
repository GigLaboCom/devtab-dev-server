//! The request layer above the seam: which hosts and schemes, which redirects, how much of a body, and why a source
//! failed ([`Reason`]).
//!
//! - Every address is checked against the allow-list before it is asked ([`crate::Endpoints::allows`]): https, a host
//!   of the list. A source cannot send this program elsewhere.
//! - **Redirects** (spec §1.3): the release service's answers take none — a 3xx is a failure. GitHub's take at most
//!   [`crate::Limits::redirects`], each to a host of the list over https; the next request is the same bare `GET`.
//! - **Bodies** of the manifest, the release list and a `.update` file are read to [`crate::Limits::body`] and no
//!   further: a longer one is `bad-body`, never a truncated parse.

use std::io::{self, Read as _};

use crate::Url;
use crate::endpoints::{Endpoints, Limits, SourceId};
use crate::transport::{Accept, Reply, Transport, TransportError};

/// Why a source was left for the other: a value the journal's `update-check` carries (spec §5.5), and
/// `update-state.json` keeps beside the source of an offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    /// No connection or no answer in its time.
    Timeout,
    /// The host's name was not resolved.
    Dns,
    /// The connection was refused, reset or broke off.
    Connection,
    /// The secure connection failed.
    Tls,
    /// An answer with a status that is not 200 (and not one of those below): `http-503`, `http-404`.
    Http(u16),
    /// 429, or GitHub's 403 with `x-ratelimit-remaining: 0`.
    RateLimited,
    /// A redirect where none is taken, to a host off the list or over plain http, or one too many.
    Redirect,
    /// An address off the list (a GitHub asset's), never asked.
    Host,
    /// Not JSON, not the expected shape (a captive portal, a CDN's error page), or longer than the limit.
    BadBody,
    /// A newer version the source announced did not verify (`update-refused` names why).
    Refused,
}

impl Reason {
    /// The value of the journal and the state file.
    pub fn code(&self) -> String {
        match self {
            Reason::Timeout => "timeout".to_owned(),
            Reason::Dns => "dns".to_owned(),
            Reason::Connection => "connection".to_owned(),
            Reason::Tls => "tls".to_owned(),
            Reason::Http(status) => format!("http-{status}"),
            Reason::RateLimited => "rate-limited".to_owned(),
            Reason::Redirect => "redirect".to_owned(),
            Reason::Host => "host".to_owned(),
            Reason::BadBody => "bad-body".to_owned(),
            Reason::Refused => "refused".to_owned(),
        }
    }

    /// The reason of `code`, as [`Reason::code`] writes it.
    pub fn parse(code: &str) -> Option<Reason> {
        Some(match code {
            "timeout" => Reason::Timeout,
            "dns" => Reason::Dns,
            "connection" => Reason::Connection,
            "tls" => Reason::Tls,
            "rate-limited" => Reason::RateLimited,
            "redirect" => Reason::Redirect,
            "host" => Reason::Host,
            "bad-body" => Reason::BadBody,
            "refused" => Reason::Refused,
            other => {
                let status = other.strip_prefix("http-")?;
                if !status.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                Reason::Http(status.parse().ok()?)
            }
        })
    }

    /// A body that could not be read to its end.
    pub(crate) fn of_read(error: &io::Error) -> Reason {
        if error.kind() == io::ErrorKind::TimedOut {
            Reason::Timeout
        } else {
            Reason::Connection
        }
    }
}

impl From<TransportError> for Reason {
    fn from(error: TransportError) -> Self {
        match error {
            TransportError::Timeout => Reason::Timeout,
            TransportError::Dns => Reason::Dns,
            TransportError::Connection => Reason::Connection,
            TransportError::Tls => Reason::Tls,
        }
    }
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.code())
    }
}

/// The redirects a request may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Redirects {
    /// None: the release service.
    None,
    /// To hosts of the list over https, at most [`Limits::redirects`]: GitHub.
    Listed,
}

impl Redirects {
    pub(crate) fn of(source: SourceId) -> Redirects {
        match source {
            SourceId::Service => Redirects::None,
            SourceId::Github => Redirects::Listed,
        }
    }
}

/// The requests of one check or one download.
pub(crate) struct Fetch<'a> {
    pub transport: &'a dyn Transport,
    pub endpoints: &'a Endpoints,
    pub limits: &'a Limits,
}

impl Fetch<'_> {
    /// `GET` `url` and follow what `redirects` allows, to a 200.
    pub fn get(&self, url: &Url, accept: Accept, redirects: Redirects) -> Result<Reply, Reason> {
        if !self.endpoints.allows(url) {
            return Err(Reason::Host);
        }
        let mut url = url.clone();
        let mut hops = 0;
        loop {
            let reply = self.transport.get(&url, accept)?;
            match reply.status {
                200 => return Ok(reply),
                300..=399 => {
                    if redirects == Redirects::None || hops >= self.limits.redirects {
                        return Err(Reason::Redirect);
                    }
                    let next = reply
                        .location
                        .as_deref()
                        .and_then(|location| url.join(location).ok())
                        .filter(|next| self.endpoints.allows(next))
                        .ok_or(Reason::Redirect)?;
                    hops += 1;
                    url = next;
                }
                429 => return Err(Reason::RateLimited),
                403 if reply.rate_limit_remaining.as_deref().map(str::trim) == Some("0") => {
                    return Err(Reason::RateLimited);
                }
                status => return Err(Reason::Http(status)),
            }
        }
    }

    /// `GET` a small body — a manifest, a release list, a `.update` file — read to its limit and no further: GitHub's
    /// list (the one request that accepts GitHub's JSON) to [`Limits::list_body`], the others to [`Limits::body`].
    pub fn small(
        &self,
        url: &Url,
        accept: Accept,
        redirects: Redirects,
    ) -> Result<Vec<u8>, Reason> {
        let reply = self.get(url, accept, redirects)?;
        let cap = match accept {
            Accept::GithubJson => self.limits.list_body,
            Accept::Json | Accept::Bytes => self.limits.body,
        };
        if reply.length.is_some_and(|length| length > cap) {
            return Err(Reason::BadBody);
        }
        let mut bytes = Vec::new();
        reply
            .body
            .take(cap.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| Reason::of_read(&error))?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > cap {
            return Err(Reason::BadBody);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Response, Scripted, https_endpoints};

    fn fetch<'a>(
        transport: &'a Scripted,
        endpoints: &'a Endpoints,
        limits: &'a Limits,
    ) -> Fetch<'a> {
        Fetch {
            transport,
            endpoints,
            limits,
        }
    }

    #[test]
    fn the_reasons_are_the_journals_words() {
        for (reason, code) in [
            (Reason::Timeout, "timeout"),
            (Reason::Dns, "dns"),
            (Reason::Connection, "connection"),
            (Reason::Tls, "tls"),
            (Reason::Http(503), "http-503"),
            (Reason::Http(404), "http-404"),
            (Reason::RateLimited, "rate-limited"),
            (Reason::Redirect, "redirect"),
            (Reason::Host, "host"),
            (Reason::BadBody, "bad-body"),
            (Reason::Refused, "refused"),
        ] {
            assert_eq!(reason.code(), code);
            assert_eq!(reason.to_string(), code);
            assert_eq!(Reason::parse(code), Some(reason));
        }
        for bad in ["", "http-", "http-x", "http-+1", "http-99999", "Timeout"] {
            assert_eq!(Reason::parse(bad), None, "{bad}");
        }
        for (error, reason) in [
            (TransportError::Timeout, Reason::Timeout),
            (TransportError::Dns, Reason::Dns),
            (TransportError::Connection, Reason::Connection),
            (TransportError::Tls, Reason::Tls),
        ] {
            assert_eq!(Reason::from(error), reason);
        }
        assert_eq!(
            Reason::of_read(&io::Error::from(io::ErrorKind::TimedOut)),
            Reason::Timeout
        );
        assert_eq!(
            Reason::of_read(&io::Error::from(io::ErrorKind::ConnectionReset)),
            Reason::Connection
        );
    }

    /// GitHub's redirects: two hops to hosts of the list are taken, a third is not; plain http or another host is
    /// refused before it is asked. Red by following any redirect.
    #[test]
    fn github_takes_two_redirects_to_hosts_of_the_list_and_no_more() {
        let endpoints = https_endpoints();
        let limits = Limits::default();
        let start = Url::parse("https://github.example/a").unwrap();
        let transport = Scripted::new();
        transport.route(
            "https://github.example/a",
            Response::redirect("https://objects.github.example/b"),
        );
        transport.route("https://objects.github.example/b", Response::redirect("/c"));
        transport.route("https://objects.github.example/c", Response::ok("body"));
        let reply = fetch(&transport, &endpoints, &limits)
            .get(&start, Accept::Bytes, Redirects::Listed)
            .expect("two hops");
        assert_eq!(reply.status, 200);
        assert_eq!(transport.asked().len(), 3);

        // A third hop.
        transport.route("https://objects.github.example/c", Response::redirect("/d"));
        transport.route("https://objects.github.example/d", Response::ok("body"));
        assert_eq!(
            fetch(&transport, &endpoints, &limits)
                .get(&start, Accept::Bytes, Redirects::Listed)
                .unwrap_err(),
            Reason::Redirect
        );
        assert!(!transport.was_asked("https://objects.github.example/d"));

        // To plain http, to another host, with no Location.
        for location in [
            Some("http://objects.github.example/e"),
            Some("https://evil.example/e"),
            None,
        ] {
            let transport = Scripted::new();
            let mut response = Response::status(302);
            if let Some(location) = location {
                response = response.with_header("Location", location);
            }
            transport.route("https://github.example/a", response);
            assert_eq!(
                fetch(&transport, &endpoints, &limits)
                    .get(&start, Accept::Bytes, Redirects::Listed)
                    .unwrap_err(),
                Reason::Redirect,
                "{location:?}"
            );
            assert_eq!(transport.asked().len(), 1, "{location:?}");
        }
    }

    /// The release service's answers take no redirect at all, even to its own host. Red by following it.
    #[test]
    fn the_service_takes_no_redirect() {
        let endpoints = https_endpoints();
        let limits = Limits::default();
        let transport = Scripted::new();
        transport.route(
            endpoints.manifest_url().unwrap().as_str(),
            Response::redirect("https://releases.example/elsewhere"),
        );
        assert_eq!(
            fetch(&transport, &endpoints, &limits)
                .get(
                    &endpoints.manifest_url().unwrap(),
                    Accept::Json,
                    Redirects::None
                )
                .unwrap_err(),
            Reason::Redirect
        );
        assert!(!transport.was_asked("https://releases.example/elsewhere"));
    }

    /// An address off the list is never asked.
    #[test]
    fn an_address_off_the_list_is_never_asked() {
        let endpoints = https_endpoints();
        let limits = Limits::default();
        let transport = Scripted::new();
        for url in ["https://evil.example/x", "http://releases.example/x"] {
            assert_eq!(
                fetch(&transport, &endpoints, &limits)
                    .get(&Url::parse(url).unwrap(), Accept::Bytes, Redirects::Listed)
                    .unwrap_err(),
                Reason::Host
            );
        }
        assert!(transport.asked().is_empty());
    }

    /// 429 and GitHub's exhausted limit are `rate-limited`; another 403, a 404, a 5xx are their status.
    #[test]
    fn statuses_are_named() {
        let endpoints = https_endpoints();
        let limits = Limits::default();
        let url = endpoints.manifest_url().unwrap();
        for (response, reason) in [
            (Response::status(503), Reason::Http(503)),
            (Response::status(500), Reason::Http(500)),
            (Response::status(404), Reason::Http(404)),
            (Response::status(429), Reason::RateLimited),
            (Response::rate_limited(), Reason::RateLimited),
            (Response::status(403), Reason::Http(403)),
            (Response::status(204), Reason::Http(204)),
        ] {
            let transport = Scripted::new();
            transport.route(url.as_str(), response);
            assert_eq!(
                fetch(&transport, &endpoints, &limits)
                    .get(&url, Accept::Json, Redirects::None)
                    .unwrap_err(),
                reason
            );
        }
    }

    /// A small body is read to the limit and no further, whether its length is announced or not. Red by reading to
    /// the end.
    #[test]
    fn a_body_over_the_limit_is_bad() {
        let endpoints = https_endpoints();
        let limits = Limits {
            body: 10,
            list_body: 20,
            ..Limits::default()
        };
        let url = endpoints.manifest_url().unwrap();
        let transport = Scripted::new();
        // The manifest and a `.update` file to `body`; GitHub's list (the one GitHub JSON) to `list_body`.
        for (accept, cap) in [
            (Accept::Json, 10),
            (Accept::Bytes, 10),
            (Accept::GithubJson, 20),
        ] {
            for (body, expected) in [
                (vec![b'x'; cap], Ok(vec![b'x'; cap])),
                (vec![b'x'; cap + 1], Err(Reason::BadBody)),
            ] {
                for response in [Response::ok(body.clone()), Response::chunked(body.clone())] {
                    transport.route(url.as_str(), response);
                    assert_eq!(
                        fetch(&transport, &endpoints, &limits).small(&url, accept, Redirects::None),
                        expected,
                        "{accept:?} {}",
                        body.len()
                    );
                }
            }
        }
        // A body that breaks off, or stops in its time.
        transport.route(
            url.as_str(),
            Response::ok("x").breaking(io::ErrorKind::ConnectionReset),
        );
        assert_eq!(
            fetch(&transport, &endpoints, &limits).small(&url, Accept::Json, Redirects::None),
            Err(Reason::Connection)
        );
        transport.route(
            url.as_str(),
            Response::ok("x").breaking(io::ErrorKind::TimedOut),
        );
        assert_eq!(
            fetch(&transport, &endpoints, &limits).small(&url, Accept::Json, Redirects::None),
            Err(Reason::Timeout)
        );
    }
}
