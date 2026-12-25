//! Firefox for an opening no connected page took: the address of the extension's pages there, whether Firefox is the
//! browser to start, and its command line. The Chromium browsers are in `crate::browser`, which asks here first.
//!
//! The extension's pages have an address of their own in every Firefox profile (`moz-extension://<uuid>/`), so the
//! companion cannot make it from the extension's id as in Chrome. The page names it in `hello.address`; an address of
//! exactly that shape, from a connection whose extension the relay checked, is kept in `firefox.json`. Nothing of
//! Firefox's own folders is read. The command line is Firefox's executable and one argument, that address with the
//! route the companion adds: no profile, since Firefox chooses it. When Firefox opens another profile than the page's,
//! the extension of that one connects as Firefox starts, and it is told of the opening instead
//! (`Supervisor::start_browser_for`).
//!
//! Which browser: the one the person set (`devtab browser set`: a Chromium one in `config.toml`, Firefox here); else
//! the one whose page was the last to connect, once a page of Firefox ever did. What only some browser profiles hold
//! is opened in a browser of theirs. As long as no page of Firefox has connected, nothing here is consulted.
//!
//! `firefox.json` is apart from `browser.json` and `config.toml` because an earlier companion refuses a browser it does
//! not know in either, the whole file with it; it leaves this one alone. It changes only by adding fields, and the
//! ones this version does not know are kept.

use crate::browser::{Choice, How, Problem, Roots, is_executable, valid_install};
use crate::state::{Supervisor, lock};
use devtab_companion_api::admin::{BrowserKind, DetectedBrowser, ExtensionChannel};
use devtab_companion_api::firefox::{EXTENSION_ID, data_folder, valid_address};
use devtab_companion_api::{EXTENSION_PAGE, OPEN_ROUTE, SCRATCH_ROUTE};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

const VERSION: u32 = 1;
/// At most this many addresses are kept, the last ones named.
const MAX_PAGES: usize = 16;

/// The address of the extension's pages in one Firefox profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub address: String,
    /// The install number its page named with it, which browser profile it is (`crate::profiles`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
    pub seen_ms: u64,
}

/// `devtab browser set --browser firefox`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    /// Its executable (absolute); unset: the one in the applications folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
}

/// `firefox.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    version: u32,
    /// The most recent first.
    #[serde(default)]
    pages: Vec<Page>,
    /// Whether the last page to connect, of any browser, was Firefox's.
    #[serde(default)]
    last: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chosen: Option<Setting>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            version: VERSION,
            pages: Vec::new(),
            last: false,
            chosen: None,
            other: Map::new(),
        }
    }
}

/// What the companion knows of Firefox, kept in `firefox.json`.
pub struct FirefoxMemory {
    path: PathBuf,
    state: Mutex<Option<Stored>>,
}

impl FirefoxMemory {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            state: Mutex::new(None),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut Stored) -> R) -> R {
        let mut state = lock(&self.state);
        let stored = state.get_or_insert_with(|| {
            let mut read = std::fs::read_to_string(&self.path)
                .ok()
                .and_then(|t| serde_json::from_str::<Stored>(&t).ok())
                .filter(|s| s.version == VERSION)
                .unwrap_or_default();
            read.pages.retain(|p| valid_address(&p.address));
            read
        });
        f(stored)
    }

    fn save(&self, stored: &Stored) -> io::Result<()> {
        let text = serde_json::to_string_pretty(stored).map_err(io::Error::other)?;
        crate::dirs::write_private(&self.path, text.as_bytes())
    }

    /// A page of Firefox at `address` connected. Written when that says something new: another address, another
    /// number, or another page or browser than the last one.
    pub fn connected(&self, address: &str, install: Option<&str>, now: u64) {
        self.with(|s| {
            let known = s.pages.iter().position(|p| p.address == address);
            let install = install
                .map(str::to_owned)
                .or_else(|| known.and_then(|at| s.pages[at].install.clone()));
            let same = s.last && known == Some(0) && s.pages[0].install == install;
            if let Some(at) = known {
                s.pages.remove(at);
            }
            s.pages.insert(
                0,
                Page {
                    address: address.to_owned(),
                    install,
                    seen_ms: now,
                },
            );
            s.pages.truncate(MAX_PAGES);
            s.last = true;
            if !same && let Err(e) = self.save(s) {
                tracing::warn!("firefox.json cannot be written: {e}");
            }
        });
    }

    /// A page of another browser connected: it is the last one now.
    pub fn other_connected(&self) {
        self.with(|s| {
            if s.last {
                s.last = false;
                if let Err(e) = self.save(s) {
                    tracing::warn!("firefox.json cannot be written: {e}");
                }
            }
        });
    }

    /// The addresses known, the last named first.
    pub fn pages(&self) -> Vec<Page> {
        self.with(|s| s.pages.clone())
    }

    /// Whether the last page to connect was Firefox's.
    pub fn last(&self) -> bool {
        self.with(|s| s.last)
    }

    /// Set when the person chose Firefox.
    pub fn setting(&self) -> Option<Setting> {
        self.with(|s| s.chosen.clone())
    }

    pub fn set(&self, chosen: Option<Setting>) -> io::Result<()> {
        self.with(|s| {
            let next = Stored {
                chosen,
                ..s.clone()
            };
            self.save(&next)?;
            *s = next;
            Ok(())
        })
    }
}

/// Firefox's arguments for the page at `address` on an opening's `token`: one, or `None` when a part has not its shape.
pub fn command_line(address: &str, token: &str) -> Option<Vec<String>> {
    crate::open_files::valid_token(token)
        .then(|| page(address, OPEN_ROUTE, token))
        .flatten()
}

/// The arguments for the page itself, or on a scratch.
pub fn home_command_line(address: &str, scratch: Option<&str>) -> Option<Vec<String>> {
    match scratch {
        None => page(address, "", ""),
        Some(id) => devtab_companion_api::scratch::valid_id(id)
            .then(|| page(address, SCRATCH_ROUTE, id))
            .flatten(),
    }
}

fn page(address: &str, route: &str, what: &str) -> Option<Vec<String>> {
    valid_address(address).then(|| vec![format!("{address}{EXTENSION_PAGE}{route}{what}")])
}

impl Supervisor {
    /// A page connected through a relay that named `origin`, with what it said in `hello`. An address counts only from
    /// the extension's own id in Firefox, and only in its exact shape: it goes into Firefox's command line.
    pub fn saw_page(&self, origin: &str, install: Option<&str>, address: Option<&str>) {
        if origin != EXTENSION_ID {
            self.firefox.other_connected();
            if address.is_some() {
                tracing::warn!("hello.address was not kept: the page is not Firefox's");
            }
            return;
        }
        match address {
            Some(address) if valid_address(address) => self.firefox.connected(
                address,
                install.filter(|i| valid_install(i)),
                self.clock.now_ms(),
            ),
            Some(_) => {
                tracing::warn!("hello.address was not kept: it is not an address of Firefox's");
            }
            None => {}
        }
    }

    /// Whether an opening may go to Firefox: unless the person asked for the development extension of the Chromium
    /// browsers (Firefox has one id for every build).
    pub(crate) fn firefox_takes(&self) -> bool {
        lock(&self.config).browser.extension != Some(ExtensionChannel::Dev)
            || self.firefox.setting().is_some()
    }

    /// What an opening would start in Firefox: `None` when no page of it is known (of the browser profiles that hold
    /// it: `holding`, their install numbers), or Firefox is not where it should be, unless the person chose Firefox —
    /// then why it cannot be started.
    pub(crate) fn firefox_choice(
        &self,
        roots: &Roots,
        holding: Option<&[String]>,
    ) -> Option<Result<Choice, Problem>> {
        let setting = self.firefox.setting();
        let pages = self.firefox.pages();
        let of_holder = |p: &&Page| {
            holding.is_none_or(|numbers| p.install.as_ref().is_some_and(|i| numbers.contains(i)))
        };
        // As for the other browsers: with no page of the holders known, a setting's browser opens what it can.
        let page = pages
            .iter()
            .find(of_holder)
            .or(setting.as_ref().and(pages.first()));
        let exe = match setting.as_ref().and_then(|s| s.path.clone()) {
            Some(path) => is_executable(&path).then_some(path),
            None => roots.found_executable(BrowserKind::Firefox),
        };
        match (page, exe) {
            (Some(page), Some(exe)) => Some(Ok(Choice {
                kind: BrowserKind::Firefox,
                exe,
                data: data_folder(&roots.home).unwrap_or_else(|| roots.data(BrowserKind::Firefox)),
                folder: None,
                id: EXTENSION_ID.to_owned(),
                address: Some(page.address.clone()),
                holding: None,
                how: if setting.is_some() {
                    How::Setting
                } else {
                    How::LastConnected
                },
            })),
            _ if setting.is_none() => None,
            (_, None) => Some(Err(Problem::BrowserNotFound(BrowserKind::Firefox))),
            (None, _) => Some(Err(Problem::FirefoxPageUnknown)),
        }
    }

    /// Firefox in `devtab browser detect`: when it is there, a page of it is known, or the person chose it.
    pub(crate) fn firefox_detected(&self, roots: &Roots) -> Option<DetectedBrowser> {
        let setting = self.firefox.setting();
        let known = !self.firefox.pages().is_empty();
        let folder = data_folder(&roots.home);
        if folder.is_none() && !known && setting.is_none() {
            return None;
        }
        let exe = match setting.and_then(|s| s.path) {
            Some(path) => is_executable(&path).then_some(path),
            None => roots.found_executable(BrowserKind::Firefox),
        };
        Some(DetectedBrowser {
            kind: BrowserKind::Firefox,
            data_folder: self.display(&folder.unwrap_or_else(|| roots.data(BrowserKind::Firefox))),
            executable: exe.map(|e| self.display(&e)),
            profiles: Vec::new(),
            by_name: false,
            closed: false,
            page_known: Some(known),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/";
    const TWO: &str = "moz-extension://1a2b3c4d-0000-4000-8000-0123456789ab/";
    const TOKEN: &str = "0123456789abcdef0123456789abcdef";
    const INSTALL: &str = "3f2a9c1e-77b4-4c1d-9e0f-5a6b7c8d9e0f";

    fn memory(label: &str) -> (PathBuf, FirefoxMemory) {
        let dir =
            std::env::temp_dir().join(format!("devtabd-firefox-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("firefox.json");
        (file.clone(), FirefoxMemory::new(file))
    }

    #[test]
    fn the_command_line_is_one_argument_made_of_checked_parts() {
        assert_eq!(
            command_line(ONE, TOKEN).unwrap(),
            [format!("{ONE}src/app/index.html#/projects/open/{TOKEN}")]
        );
        assert_eq!(
            home_command_line(ONE, None).unwrap(),
            [format!("{ONE}src/app/index.html")]
        );
        assert_eq!(
            home_command_line(ONE, Some("s_abcdefgh23")).unwrap(),
            [format!(
                "{ONE}src/app/index.html#/projects/scratches/s_abcdefgh23"
            )]
        );
        for bad in [
            "https://example.com/",
            "--headless",
            "moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/x/",
            "",
        ] {
            assert!(command_line(bad, TOKEN).is_none(), "{bad}");
            assert!(home_command_line(bad, None).is_none(), "{bad}");
        }
        assert!(command_line(ONE, "0123").is_none());
        assert!(home_command_line(ONE, Some("../x")).is_none());
    }

    #[test]
    fn the_last_address_comes_first_and_the_file_is_written_only_for_something_new() {
        let (file, memory) = memory("last");
        assert!(memory.pages().is_empty() && !memory.last());
        // Another browser before any page of Firefox: nothing to say, no file.
        memory.other_connected();
        assert!(!file.exists());
        memory.connected(ONE, Some(INSTALL), 1_000);
        memory.connected(TWO, None, 2_000);
        let addresses =
            |m: &FirefoxMemory| m.pages().into_iter().map(|p| p.address).collect::<Vec<_>>();
        assert_eq!(addresses(&memory), [TWO, ONE]);
        // The same page again: the time only, which is not worth a write.
        let before = std::fs::read(&file).unwrap();
        memory.connected(TWO, None, 3_000);
        assert_eq!(memory.pages()[0].seen_ms, 3_000);
        assert_eq!(std::fs::read(&file).unwrap(), before);
        // The first again, without its number: the number stays.
        memory.connected(ONE, None, 4_000);
        assert_eq!(memory.pages()[0].install.as_deref(), Some(INSTALL));
        // Read again by the next start, with whose page was last.
        let again = FirefoxMemory::new(file.clone());
        assert_eq!(addresses(&again), [ONE, TWO]);
        assert!(again.last());
        again.other_connected();
        assert!(!FirefoxMemory::new(file.clone()).last());
        // Only so many are kept.
        for n in 0..40 {
            memory.connected(
                &format!("moz-extension://00000000-0000-4000-8000-0000000000{n:02}/"),
                None,
                5_000 + n,
            );
        }
        assert_eq!(memory.pages().len(), MAX_PAGES);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_file_changed_by_hand_gives_no_other_address_and_unknown_fields_stay() {
        let (file, memory) = memory("hand");
        std::fs::write(
            &file,
            format!(
                r#"{{"version":1,"pages":[{{"address":"--profile","seenMs":1}},{{"address":"{ONE}","seenMs":1}}],
                    "chosen":{{"path":"/x/firefox"}},"later":{{"a":1}}}}"#
            ),
        )
        .unwrap();
        assert_eq!(memory.pages().len(), 1);
        assert_eq!(memory.pages()[0].address, ONE);
        assert_eq!(
            memory.setting().unwrap().path,
            Some(PathBuf::from("/x/firefox"))
        );
        memory.set(None).unwrap();
        let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["later"], serde_json::json!({"a": 1}));
        assert!(written.get("chosen").is_none());
        // Not a file of this shape: as none.
        std::fs::write(&file, "{\"version\":2}").unwrap();
        assert!(FirefoxMemory::new(file.clone()).pages().is_empty());
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
