//! The languages of the page's editor, as the last page named them in `hello.languages` (D34, D62): the list a
//! scratch's language is chosen from in the menu bar's New Scratch… (`scratch-languages`, as `devtab scratch
//! languages` asks). The page is the source of truth; the companion keeps the last list it was sent, on disk
//! (`scratch-languages.json`, 0600), so that the menu bar can show it while no page is open, and gives its built-in
//! table (`scratch::builtin_languages`) until a page has named its languages.
//!
//! A list that breaks a rule or a limit (`scratch::check_languages`) is not kept, and the one before stays; the
//! connection goes on. The file's extension of a scratch on disk still comes from the built-in table
//! (`scratch::extension_of`): a scratch already written must not change its file name under the page.

use devtab_companion_api::limits::Limits;
use devtab_companion_api::scratch::{
    ScratchLanguage, ScratchLanguagesShown, ScratchLanguagesSource, builtin_languages,
    check_languages,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// The shape of the file; another version is read as no file.
const STORE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    version: u32,
    /// When a page sent it (ms since the epoch).
    received: u64,
    /// The version of that page's extension.
    extension: String,
    languages: Vec<ScratchLanguage>,
}

/// The last list a page sent, read from its file the first time it is needed.
pub struct ScratchLanguages {
    path: PathBuf,
    state: Mutex<Loaded>,
}

/// The file not read yet, or what it held (`None`: no list a page sent).
enum Loaded {
    NotRead,
    Read(Option<Stored>),
}

impl ScratchLanguages {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            state: Mutex::new(Loaded::NotRead),
        }
    }

    fn with<R>(&self, limits: &Limits, f: impl FnOnce(&mut Option<Stored>) -> R) -> R {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(*state, Loaded::NotRead) {
            *state = Loaded::Read(
                std::fs::read_to_string(&self.path)
                    .ok()
                    .and_then(|t| serde_json::from_str::<Stored>(&t).ok())
                    .filter(|s| s.version == STORE_VERSION)
                    // A file edited by hand, or kept under other limits, is read only if the rules still hold.
                    .filter(|s| check(&s.languages, limits).is_ok()),
            );
        }
        match &mut *state {
            Loaded::Read(stored) => f(stored),
            Loaded::NotRead => f(&mut None),
        }
    }

    /// A page of extension `extension` named its languages in `hello`: kept, on disk too, when the list holds to
    /// the rules; otherwise the sentence of what is wrong, and the list before stays.
    pub fn saw(
        &self,
        extension: &str,
        languages: Vec<ScratchLanguage>,
        now: u64,
        limits: &Limits,
    ) -> Result<(), String> {
        check(&languages, limits)?;
        self.with(limits, |stored| {
            let next = Stored {
                version: STORE_VERSION,
                received: now,
                extension: extension.to_owned(),
                languages,
            };
            let text = serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?;
            *stored = Some(next);
            crate::dirs::write_private(&self.path, text.as_bytes())
                .map_err(|e| format!("scratch-languages.json was not written: {e}"))
        })
    }

    /// What `scratch-languages` answers: the last list a page sent, or the built-in one.
    pub fn shown(&self, limits: &Limits) -> ScratchLanguagesShown {
        self.with(limits, |stored| match stored {
            Some(s) => ScratchLanguagesShown {
                source: ScratchLanguagesSource::Page,
                received: Some(s.received),
                extension: Some(s.extension.clone()),
                languages: s.languages.clone(),
            },
            None => ScratchLanguagesShown {
                source: ScratchLanguagesSource::BuiltIn,
                received: None,
                extension: None,
                languages: builtin_languages(),
            },
        })
    }
}

fn check(languages: &[ScratchLanguage], limits: &Limits) -> Result<(), String> {
    check_languages(
        languages,
        limits.max_scratch_languages,
        limits.max_scratch_language_label_chars,
        limits.max_scratch_language_extensions,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // test code
mod tests {
    use super::*;

    fn language(id: &str, label: &str) -> ScratchLanguage {
        ScratchLanguage {
            id: id.into(),
            label: label.into(),
            extensions: vec![id.into()],
        }
    }

    #[test]
    fn the_built_in_list_until_a_page_names_one_then_the_last_list_also_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("dt-langs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scratch-languages.json");
        let limits = Limits::default();
        let store = ScratchLanguages::new(path.clone());
        let shown = store.shown(&limits);
        assert_eq!(shown.source, ScratchLanguagesSource::BuiltIn);
        assert_eq!(shown.languages, builtin_languages());
        assert!(!path.exists());

        let list = vec![language("text", "Texte brut"), language("zig", "Zig")];
        store.saw("1.5.0", list.clone(), 1_000, &limits).unwrap();
        let shown = store.shown(&limits);
        assert_eq!(shown.source, ScratchLanguagesSource::Page);
        assert_eq!(shown.received, Some(1_000));
        assert_eq!(shown.extension.as_deref(), Some("1.5.0"));
        assert_eq!(shown.languages, list);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        // A list that breaks a rule is refused with its reason; the one before stays.
        let e = store
            .saw("1.5.1", vec![language("Bad Id", "x")], 2_000, &limits)
            .unwrap_err();
        assert!(e.contains("not a language id"), "{e}");
        assert_eq!(store.shown(&limits).languages, list);

        // Another supervisor reads the file.
        let again = ScratchLanguages::new(path.clone());
        assert_eq!(again.shown(&limits).languages, list);

        // A file that is not understood is no list.
        std::fs::write(&path, "{").unwrap();
        let broken = ScratchLanguages::new(path);
        assert_eq!(
            broken.shown(&limits).source,
            ScratchLanguagesSource::BuiltIn
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
