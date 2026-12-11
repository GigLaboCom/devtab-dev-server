//! What a test of the update needs and a release never has: key pairs made at run time, a release service's manifest,
//! a GitHub release list and `.update` files signed with them, a transport that answers from a table
//! ([`Scripted`]: the seam, for failures no loopback server can give without waiting — a timeout, a name not
//! resolved), and a server on the loopback address that records every request ([`Server`]).
//!
//! Compiled for this crate's tests, and for another crate's tests through the `test-support` feature, which only a
//! `[dev-dependencies]` entry turns on, so no build that ships carries it. No private key is ever committed:
//! [`Signer::new`] makes one each time. The hosts are reserved names (`*.example`) and the loopback address; nothing
//! here reaches a real host.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{self, BufRead as _, BufReader, Read, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use sha2::{Digest as _, Sha256};

use crate::check::{Updater, Wanted};
use crate::endpoints::{Endpoints, Limits, Source};
use crate::keys::{KeyId, Keyring, PublicKey};
use crate::statement::{Signature, Statement};
use crate::transport::{Accept, Reply, Transport, TransportError};
use crate::update_file::UpdateFile;
use crate::{CHANNEL, Platform, Url, Version};

pub mod install;

/// An Ed25519 key pair made for one test.
pub struct Signer {
    pair: Ed25519KeyPair,
    public: PublicKey,
}

impl Default for Signer {
    fn default() -> Self {
        Self::new()
    }
}

impl Signer {
    pub fn new() -> Signer {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).expect("a key pair");
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("its own pkcs8");
        let raw: [u8; 32] = pair.public_key().as_ref().try_into().expect("32 bytes");
        Signer {
            pair,
            public: PublicKey::new(raw),
        }
    }

    pub fn id(&self) -> KeyId {
        self.public.id()
    }

    pub fn public(&self) -> PublicKey {
        self.public.clone()
    }

    /// A keyring holding this key alone.
    pub fn keyring(&self) -> Keyring {
        Keyring::of([self.public()])
    }

    /// `text`'s signature, as `sig` carries it.
    pub fn sign_text(&self, text: &str) -> String {
        let signed = self.pair.sign(text.as_bytes());
        let bytes: [u8; 64] = signed.as_ref().try_into().expect("64 bytes");
        Signature::new(self.id(), bytes).to_text()
    }

    /// The `.update` file of `release`.
    pub fn update_file(&self, release: &Release) -> String {
        let statement = release.statement();
        let signature = Signature::parse(&self.sign_text(&statement.text().expect("a statement")))
            .expect("a signature");
        UpdateFile::text_of(&statement, &signature).expect("a statement")
    }

    /// The release service's manifest of `releases`, every file signed, at the addresses `endpoints` builds: one entry
    /// per version, in the order first named.
    pub fn manifest(&self, endpoints: &Endpoints, releases: &[Release]) -> String {
        let mut versions: Vec<serde_json::Value> = Vec::new();
        for release in releases {
            let statement = release.statement();
            let asset = serde_json::json!({
                "os": release.platform.os(),
                "arch": release.platform.arch(),
                "format": release.platform.format().token(),
                "filename": release.file(),
                "url": endpoints
                    .artifact_url(&release.version, release.platform, &release.file())
                    .map(|url| url.to_string()),
                "size": release.bytes.len(),
                "sha256": statement.sha256,
                "sig": self.sign_text(&statement.text().expect("a statement")),
                "built_at": "2026-12-01T00:00:00.000Z",
            });
            match versions
                .iter_mut()
                .find(|entry| entry["version"] == release.version.as_str())
            {
                Some(entry) => entry["assets"].as_array_mut().expect("assets").push(asset),
                None => versions.push(serde_json::json!({
                    "version": release.version,
                    "released_at": "2026-12-01T00:00:00.000Z",
                    "channel": release.channel,
                    "status": "complete",
                    "assets": [asset],
                })),
            }
        }
        serde_json::json!({
            "slug": crate::SLUG,
            "updated_at": "2026-12-01T00:00:00.000Z",
            "latest_by_platform": {},
            "versions": versions,
        })
        .to_string()
    }
}

/// One archive of a test release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub platform: Platform,
    pub channel: String,
    pub bytes: Vec<u8>,
    /// A name other than the one `script/package` gives, for a test of that.
    pub name: Option<String>,
}

impl Release {
    pub fn new(version: &str, platform: Platform, bytes: &[u8]) -> Release {
        Release {
            version: version.to_owned(),
            platform,
            channel: CHANNEL.to_owned(),
            bytes: bytes.to_vec(),
            name: None,
        }
    }

    /// The archive's name.
    pub fn file(&self) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| self.platform.archive_name(&self.version))
    }

    pub fn sha256(&self) -> [u8; 32] {
        Sha256::digest(&self.bytes)[..]
            .try_into()
            .expect("32 bytes")
    }

    /// Its statement.
    pub fn statement(&self) -> Statement {
        Statement {
            channel: self.channel.clone(),
            version: self.version.clone(),
            platform: self.platform.id().to_owned(),
            format: self.platform.format().token().to_owned(),
            file: self.file(),
            size: u64::try_from(self.bytes.len()).expect("a size"),
            sha256: crate::hex(&self.sha256()),
        }
    }
}

/// Addresses on reserved names, as production's will be shaped: the release service, GitHub's API, its download host
/// and the host it redirects a download to.
pub fn https_endpoints() -> Endpoints {
    https_endpoints_of(true, true)
}

const TEST_SERVICE: &str = "https://releases.example";
const TEST_RELEASES: &str = "https://api.github.example/repos/owner/companion/releases";
const TEST_HOSTS: [&str; 4] = [
    "releases.example",
    "api.github.example",
    "github.example",
    "objects.github.example",
];

/// [`https_endpoints`] with the release service, GitHub, or both: a build given one source or both.
pub fn https_endpoints_of(service: bool, github: bool) -> Endpoints {
    Endpoints::new(
        service.then_some(TEST_SERVICE),
        github.then_some(TEST_RELEASES),
        &TEST_HOSTS,
        false,
    )
    .expect("the test's addresses")
}

/// Both sources serving the same releases, signed by one key.
pub struct World {
    pub endpoints: Endpoints,
    pub signer: Signer,
    pub releases: Vec<Release>,
    /// Where GitHub's release list says a file is (`browser_download_url`), and where that address redirects.
    downloads: Url,
    objects: Url,
}

impl World {
    /// On [`https_endpoints`], for [`Scripted`].
    pub fn https(releases: Vec<Release>) -> World {
        World {
            endpoints: https_endpoints(),
            signer: Signer::new(),
            releases,
            downloads: Url::parse("https://github.example/owner/companion/releases/download/")
                .unwrap(),
            objects: Url::parse("https://objects.github.example/assets/").unwrap(),
        }
    }

    /// On a loopback server's `port`, as `DEVTAB_UPDATE_BASE` points a debug build at it.
    pub fn loopback(port: u16, releases: Vec<Release>) -> World {
        World {
            endpoints: Endpoints::loopback(port),
            signer: Signer::new(),
            releases,
            downloads: Url::parse(&format!("http://127.0.0.1:{port}/download/")).unwrap(),
            objects: Url::parse(&format!("http://127.0.0.1:{port}/objects/")).unwrap(),
        }
    }

    /// This world as a build given `source` alone sees it (for [`World::https`]): the other source's addresses are
    /// not in its endpoints, though its routes are still served.
    #[must_use]
    pub fn only(mut self, source: crate::SourceId) -> World {
        self.endpoints = https_endpoints_of(
            source == crate::SourceId::Service,
            source == crate::SourceId::Github,
        );
        self
    }

    /// GitHub's `browser_download_url` of the file `name` of `version`'s release.
    pub fn download_url(&self, version: &str, name: &str) -> Url {
        self.downloads.join(&format!("v{version}/{name}")).unwrap()
    }

    /// Where GitHub redirects the download of `name`.
    pub fn objects_url(&self, name: &str) -> Url {
        self.objects.join(name).unwrap()
    }

    /// The release service's file of `release`.
    pub fn service_url(&self, release: &Release) -> Url {
        self.service_endpoints()
            .artifact_url(&release.version, release.platform, &release.file())
            .unwrap()
    }

    /// The addresses that hold the release service even when this world's build does not ask it.
    fn service_endpoints(&self) -> Endpoints {
        if self.endpoints.plain() {
            self.endpoints.clone()
        } else {
            https_endpoints()
        }
    }

    /// GitHub's release list of the releases: one release per version, the newest first, each with its archives,
    /// their `.update` files and `SHA256SUMS`.
    pub fn release_list(&self) -> String {
        let mut versions: Vec<&str> = Vec::new();
        for release in &self.releases {
            if !versions.contains(&release.version.as_str()) {
                versions.push(&release.version);
            }
        }
        versions.sort_by(|a, b| Version::parse(b).unwrap().cmp(&Version::parse(a).unwrap()));
        let list: Vec<serde_json::Value> = versions
            .iter()
            .map(|version| {
                let mut assets = Vec::new();
                for release in self.releases.iter().filter(|r| r.version == *version) {
                    let update = format!("{}.update", release.file());
                    assets.push(self.asset(version, &release.file(), release.bytes.len()));
                    assets.push(self.asset(
                        version,
                        &update,
                        self.signer.update_file(release).len(),
                    ));
                }
                assets.push(self.asset(version, "SHA256SUMS", 100));
                serde_json::json!({
                    "url": format!("https://api.github.example/repos/owner/companion/releases/{}", version.len()),
                    "tag_name": format!("v{version}"),
                    "name": format!("v{version}"),
                    "draft": false,
                    "prerelease": false,
                    "body": "The notes of this version.",
                    "assets": assets,
                })
            })
            .collect();
        serde_json::Value::Array(list).to_string()
    }

    fn asset(&self, version: &str, name: &str, size: usize) -> serde_json::Value {
        serde_json::json!({
            "name": name,
            "label": "",
            "content_type": "application/octet-stream",
            "state": "uploaded",
            "size": size,
            "download_count": 0,
            "browser_download_url": self.download_url(version, name).as_str(),
        })
    }

    /// The release service's answers: the manifest and each file.
    pub fn service_routes(&self) -> Vec<(Url, Response)> {
        let service = self.service_endpoints();
        let mut routes = vec![(
            service.manifest_url().unwrap(),
            Response::ok(self.signer.manifest(&service, &self.releases)),
        )];
        for release in &self.releases {
            routes.push((
                self.service_url(release),
                Response::ok(release.bytes.clone()),
            ));
        }
        routes
    }

    /// GitHub's answers: the release list, and each archive and `.update` file through a redirect.
    pub fn github_routes(&self) -> Vec<(Url, Response)> {
        let mut routes = vec![(
            self.service_endpoints()
                .releases_url(Limits::default().per_page)
                .unwrap(),
            Response::ok(self.release_list()),
        )];
        for release in &self.releases {
            let update = format!("{}.update", release.file());
            for (name, body) in [
                (release.file(), release.bytes.clone()),
                (
                    update.clone(),
                    self.signer.update_file(release).into_bytes(),
                ),
            ] {
                let objects = self.objects_url(&name);
                routes.push((
                    self.download_url(&release.version, &name),
                    Response::redirect(objects.as_str()),
                ));
                routes.push((objects, Response::ok(body)));
            }
        }
        routes
    }

    /// Both sources' answers.
    pub fn routes(&self) -> Vec<(Url, Response)> {
        let mut routes = self.service_routes();
        routes.extend(self.github_routes());
        routes
    }

    /// An updater with this world's key and addresses, the order of `source`, over `transport`.
    pub fn updater(&self, source: Source, transport: Arc<dyn Transport>) -> Updater {
        Updater::with_transport(
            self.signer.keyring(),
            self.endpoints.clone(),
            source,
            transport,
            Limits::default(),
        )
        .expect("an updater")
    }
}

/// What an automatic check of `platform` running `running` looks for, with nothing installed by an update yet.
pub fn wanted(running: &str, platform: Platform) -> Wanted {
    Wanted {
        running: Version::parse(running).unwrap(),
        platform,
        highest_installed: None,
        rolled_back: Vec::new(),
        automatic: true,
    }
}

/// A canned answer.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Sent without a length: the client learns it only by reading.
    pub chunked: bool,
    /// The body breaks off after its bytes with this error ([`Scripted`]); a [`Server`] announces more bytes than it
    /// sends and closes.
    pub breaks: Option<io::ErrorKind>,
}

impl Response {
    pub fn ok(body: impl Into<Vec<u8>>) -> Response {
        Response {
            status: 200,
            headers: Vec::new(),
            body: body.into(),
            chunked: false,
            breaks: None,
        }
    }

    /// A 200 with no length announced.
    pub fn chunked(body: impl Into<Vec<u8>>) -> Response {
        Response {
            chunked: true,
            ..Response::ok(body)
        }
    }

    pub fn status(status: u16) -> Response {
        Response {
            status,
            ..Response::ok(Vec::new())
        }
    }

    pub fn redirect(location: &str) -> Response {
        Response::status(302).with_header("Location", location)
    }

    /// GitHub's 403 when the limit of requests without a token is spent.
    pub fn rate_limited() -> Response {
        Response::status(403)
            .with_header("x-ratelimit-remaining", "0")
            .with_header("x-ratelimit-limit", "60")
    }

    #[must_use]
    pub fn with_header(mut self, name: &str, value: &str) -> Response {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// The body breaks off after its bytes.
    #[must_use]
    pub fn breaking(mut self, kind: io::ErrorKind) -> Response {
        self.breaks = Some(kind);
        self
    }

    fn header(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }
}

/// A body that gives its bytes and then, maybe, an error.
struct Body {
    bytes: io::Cursor<Vec<u8>>,
    breaks: Option<io::ErrorKind>,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.bytes.read(buf)? {
            0 => match self.breaks {
                Some(kind) => Err(io::Error::from(kind)),
                None => Ok(0),
            },
            read => Ok(read),
        }
    }
}

/// The seam's stand-in: answers from a table by the whole address, fails where told to, records every request.
#[derive(Default)]
pub struct Scripted {
    routes: Mutex<HashMap<String, Result<Response, TransportError>>>,
    asked: Mutex<Vec<(String, Accept)>>,
}

impl Scripted {
    pub fn new() -> Scripted {
        Scripted::default()
    }

    /// Answering `routes`.
    pub fn of(routes: &[(Url, Response)]) -> Scripted {
        let scripted = Scripted::new();
        for (url, response) in routes {
            scripted.route(url.as_str(), response.clone());
        }
        scripted
    }

    /// Answer `url` with `response` from now on.
    pub fn route(&self, url: &str, response: Response) {
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(url.to_owned(), Ok(response));
    }

    /// Fail `url` with `error` from now on, as the real transport reports it.
    pub fn fail(&self, url: &str, error: TransportError) {
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(url.to_owned(), Err(error));
    }

    /// Every request so far: the address and what it accepted.
    pub fn asked(&self) -> Vec<(String, Accept)> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn was_asked(&self, url: &str) -> bool {
        self.asked().iter().any(|(asked, _)| asked == url)
    }

    /// How many requests went to `host`.
    pub fn asked_host(&self, host: &str) -> usize {
        self.asked()
            .iter()
            .filter(|(url, _)| Url::parse(url).unwrap().host_str() == Some(host))
            .count()
    }
}

impl Transport for Scripted {
    fn get(&self, url: &Url, accept: Accept) -> Result<Reply, TransportError> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((url.as_str().to_owned(), accept));
        let found = self
            .routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(url.as_str())
            .cloned()
            .unwrap_or_else(|| Ok(Response::status(404)));
        let response = found?;
        Ok(Reply {
            status: response.status,
            location: response.header("location"),
            rate_limit_remaining: response.header("x-ratelimit-remaining"),
            length: (!response.chunked).then(|| u64::try_from(response.body.len()).unwrap()),
            body: Box::new(Body {
                bytes: io::Cursor::new(response.body),
                breaks: response.breaks,
            }),
        })
    }
}

/// One request as it reached the [`Server`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    /// The path and query, as sent.
    pub target: String,
    /// Every header, its name lowercased, in the order sent.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A server on `127.0.0.1` that answers from a table by path and query, one connection at a time, keeps every
/// request, and stops when dropped.
pub struct Server {
    port: u16,
    connections: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<Request>>>,
    routes: Arc<Mutex<HashMap<String, Response>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let port = listener.local_addr().expect("an address").port();
        let connections = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let routes = Arc::new(Mutex::new(HashMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (connections, requests, routes, stop) = (
                connections.clone(),
                requests.clone(),
                routes.clone(),
                stop.clone(),
            );
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    connections.fetch_add(1, Ordering::SeqCst);
                    let _ = answer(stream, &requests, &routes);
                }
            })
        };
        Server {
            port,
            connections,
            requests,
            routes,
            stop,
            thread: Some(thread),
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Answer `url`'s path and query with `response` from now on.
    pub fn route(&self, url: &Url, response: Response) {
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(target_of(url), response);
    }

    pub fn routes(&self, routes: &[(Url, Response)]) {
        for (url, response) in routes {
            self.route(url, response.clone());
        }
    }

    /// How many connections were accepted.
    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    /// Every request so far.
    pub fn requests(&self) -> Vec<Request> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accepting thread, which then sees the stop.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn target_of(url: &Url) -> String {
    match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    }
}

fn answer(
    stream: TcpStream,
    requests: &Mutex<Vec<Request>>,
    routes: &Mutex<HashMap<String, Response>>,
) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or_default().to_owned();
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.trim_end().split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Request {
            method,
            target: target.clone(),
            headers,
            body,
        });
    let response = routes
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&target)
        .cloned()
        .unwrap_or_else(|| Response::status(404));
    let mut stream = stream;
    let mut head = format!(
        "HTTP/1.1 {} Answer\r\nConnection: close\r\n",
        response.status
    );
    if response.chunked {
        head.push_str("Transfer-Encoding: chunked\r\n");
    } else {
        let announced = response.body.len() + if response.breaks.is_some() { 100 } else { 0 };
        let _ = write!(head, "Content-Length: {announced}\r\n");
    }
    for (name, value) in &response.headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    if response.chunked {
        for chunk in response.body.chunks(16 * 1024) {
            stream.write_all(format!("{:x}\r\n", chunk.len()).as_bytes())?;
            stream.write_all(chunk)?;
            stream.write_all(b"\r\n")?;
        }
        stream.write_all(b"0\r\n\r\n")?;
    } else {
        stream.write_all(&response.body)?;
    }
    stream.flush()
}

/// A folder for one test under the repository's ignored `.state/test-tmp/`, removed when dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.state/test-tmp")
            .join(format!(
                "update-{label}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a temporary folder");
        TempDir(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
