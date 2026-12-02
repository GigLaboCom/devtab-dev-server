//! What the window of "New Scratch…" shows and does, without drawing it (D62): the languages a scratch can be made
//! in, filtered by what the person typed, the recent ones first; which row is chosen, moved by the arrows or the
//! mouse; and what the window says while the scratch is made and after. The window (`app::picker`) only draws this
//! and hands it the keys, so that it is tested here on every system.
//!
//! The languages are the page's own (D34): the last list a page named when it connected (`scratch-languages`), or
//! the companion's built-in list until one has. The recent ones are the menu bar program's (`menubar.toml`).

use devtab_companion_api::scratch::ScratchLanguage;

/// How a row matched what was typed: the lower, the earlier it is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    /// The name or the id starts with it.
    Start,
    /// A word of the name, or one of the file extensions, starts with it.
    Word,
    /// The name or the id holds it.
    Inside,
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Index into the languages.
    pub index: usize,
    /// One of the recent languages.
    pub recent: bool,
}

/// What the window is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// The person chooses.
    Choosing,
    /// A scratch of this language (its name) is being made; the window waits for the companion's answer.
    Making(String),
    /// It went wrong: the sentence the window shows. The person may choose again.
    Failed(String),
}

/// What the companion answered to the scratch asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Made; `opened`: the page was started on it.
    Made { opened: bool },
    /// Nothing listens on its socket.
    NotRunning,
    /// It refused or failed: its sentence.
    Refused(String),
}

impl Answer {
    /// What the window (and the notification) says of it; `None` when all went well and the window closes.
    pub fn sentence(&self) -> Option<String> {
        match self {
            Answer::Made { opened: true } => None,
            Answer::Made { opened: false } => Some(
                "The scratch was made, but the page did not open: `devtab browser detect`, in a terminal, says \
                 why; `devtab scratch list` shows the scratch."
                    .into(),
            ),
            Answer::NotRunning => Some(
                "The DevTab.Dev companion is not running: start it with `devtab start`, then choose again.".into(),
            ),
            Answer::Refused(why) => Some(format!("DevTab.Dev did not make the scratch: {why}")),
        }
    }

    /// The scratch is on disk (the language counts as chosen, even when the page did not open).
    pub fn made(&self) -> bool {
        matches!(self, Answer::Made { .. })
    }
}

/// The window's model.
#[derive(Debug, Clone)]
pub struct Picker {
    languages: Vec<ScratchLanguage>,
    recent: Vec<String>,
    query: String,
    rows: Vec<Row>,
    selected: usize,
    stage: Stage,
}

/// Lowercase, for matching without case.
fn folded(text: &str) -> String {
    text.to_lowercase()
}

/// The keys of the Russian layout and the Latin letters on the same keys (the Mac's QWERTY), lowercase: a person
/// who forgot to switch the layout types `ыйд` for `sql`.
const RUSSIAN_KEYS: [(char, char); 33] = [
    ('й', 'q'),
    ('ц', 'w'),
    ('у', 'e'),
    ('к', 'r'),
    ('е', 't'),
    ('н', 'y'),
    ('г', 'u'),
    ('ш', 'i'),
    ('щ', 'o'),
    ('з', 'p'),
    ('х', '['),
    ('ъ', ']'),
    ('ф', 'a'),
    ('ы', 's'),
    ('в', 'd'),
    ('а', 'f'),
    ('п', 'g'),
    ('р', 'h'),
    ('о', 'j'),
    ('л', 'k'),
    ('д', 'l'),
    ('ж', ';'),
    ('э', '\''),
    ('я', 'z'),
    ('ч', 'x'),
    ('с', 'c'),
    ('м', 'v'),
    ('и', 'b'),
    ('т', 'n'),
    ('ь', 'm'),
    ('б', ','),
    ('ю', '.'),
    ('ё', '`'),
];

/// What was typed as the same keys on the Latin layout, when any of it is a Russian letter.
fn other_layout(query: &str) -> Option<String> {
    let mut changed = false;
    let latin = query
        .chars()
        .map(|c| match RUSSIAN_KEYS.iter().find(|(r, _)| *r == c) {
            Some((_, l)) => {
                changed = true;
                *l
            }
            None => c,
        })
        .collect();
    changed.then_some(latin)
}

/// How `language` matches `query` (already folded and not empty), if it does.
fn matching(language: &ScratchLanguage, query: &str) -> Option<Match> {
    let label = folded(&language.label);
    if label.starts_with(query) || language.id.starts_with(query) {
        return Some(Match::Start);
    }
    let words = label
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());
    let mut extensions = language.extensions.iter();
    if words.clone().any(|w| w.starts_with(query))
        || extensions.any(|e| e.starts_with(query.trim_start_matches('.')))
    {
        return Some(Match::Word);
    }
    (label.contains(query) || language.id.contains(query)).then_some(Match::Inside)
}

impl Picker {
    /// The window as it opens: every language, the recent ones first, the first row chosen.
    pub fn new(languages: Vec<ScratchLanguage>, recent: Vec<String>) -> Self {
        let mut picker = Self {
            languages,
            recent,
            query: String::new(),
            rows: Vec::new(),
            selected: 0,
            stage: Stage::Choosing,
        };
        picker.filter();
        picker
    }

    /// Another list of languages (the companion's answer came after the window opened): the same query, the same
    /// language chosen if it is still listed.
    pub fn set_languages(&mut self, languages: Vec<ScratchLanguage>) {
        let chosen = self.chosen().map(|l| l.id.clone());
        self.languages = languages;
        self.filter();
        if let Some(id) = chosen
            && let Some(at) = self
                .rows
                .iter()
                .position(|r| self.languages[r.index].id == id)
        {
            self.selected = at;
        }
    }

    /// What was typed changed: the rows again, the first one chosen. A failure said before is forgotten.
    pub fn set_query(&mut self, query: &str) {
        if self.query == query {
            return;
        }
        query.clone_into(&mut self.query);
        self.selected = 0;
        if matches!(self.stage, Stage::Failed(_)) {
            self.stage = Stage::Choosing;
        }
        self.filter();
    }

    fn filter(&mut self) {
        let query = folded(self.query.trim());
        let latin = other_layout(&query);
        let recent_at = |id: &str| self.recent.iter().position(|r| r == id);
        let mut rows: Vec<(Match, usize, usize)> = self
            .languages
            .iter()
            .enumerate()
            .filter_map(|(index, language)| {
                let how = if query.is_empty() {
                    Match::Start
                } else {
                    // The text as typed first; the same keys on the Latin layout after it.
                    match matching(language, &query) {
                        Some(how) => how,
                        None => matching(language, latin.as_deref()?)?,
                    }
                };
                // Recent ones first within each kind of match, the latest first; the others in the page's order.
                let rank = recent_at(&language.id).unwrap_or(usize::MAX);
                Some((how, rank, index))
            })
            .collect();
        rows.sort_unstable();
        self.rows = rows
            .into_iter()
            .map(|(_, rank, index)| Row {
                index,
                recent: rank != usize::MAX,
            })
            .collect();
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The language of a row.
    pub fn language(&self, row: &Row) -> &ScratchLanguage {
        &self.languages[row.index]
    }

    /// The chosen row's position in [`Picker::rows`].
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The chosen language: `None` when nothing matches.
    pub fn chosen(&self) -> Option<&ScratchLanguage> {
        self.rows
            .get(self.selected)
            .map(|r| &self.languages[r.index])
    }

    /// The arrow up: the row above, the last from the first.
    pub fn up(&mut self) {
        if !self.rows.is_empty() {
            self.selected = self.selected.checked_sub(1).unwrap_or(self.rows.len() - 1);
        }
    }

    /// The arrow down: the row below, the first from the last.
    pub fn down(&mut self) {
        if !self.rows.is_empty() {
            self.selected = (self.selected + 1) % self.rows.len();
        }
    }

    /// A row chosen by the mouse.
    pub fn select(&mut self, at: usize) {
        if at < self.rows.len() {
            self.selected = at;
        }
    }

    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// Enter (or a click): the language to make a scratch in, and the window waits for the answer; `None` when
    /// nothing is chosen or a scratch is already being made.
    pub fn choose(&mut self) -> Option<String> {
        if matches!(self.stage, Stage::Making(_)) {
            return None;
        }
        let language = self.chosen()?.clone();
        self.stage = Stage::Making(language.label);
        Some(language.id)
    }

    /// The companion answered: `true` when the window closes (all went well); otherwise it says why and the
    /// person may choose again.
    pub fn answered(&mut self, answer: &Answer) -> bool {
        match answer.sentence() {
            None => true,
            Some(sentence) => {
                self.stage = Stage::Failed(sentence);
                false
            }
        }
    }

    /// The window loses the keyboard: `true` when it closes (as a palette does), not while it waits for the
    /// companion — the browser takes the keyboard while the page opens.
    pub fn closes_on_blur(&self) -> bool {
        !matches!(self.stage, Stage::Making(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use devtab_companion_api::scratch::builtin_languages;

    fn ids(p: &Picker) -> Vec<&str> {
        p.rows().iter().map(|r| p.language(r).id.as_str()).collect()
    }

    #[test]
    fn opened_every_language_is_listed_the_recent_ones_first_the_latest_first_then_the_page_s_order()
     {
        let p = Picker::new(builtin_languages(), Vec::new());
        assert_eq!(ids(&p).len(), builtin_languages().len());
        assert_eq!(ids(&p)[..3], ["text", "bash", "c"]);
        assert_eq!(p.chosen().unwrap().id, "text");

        let p = Picker::new(
            builtin_languages(),
            vec!["rust".into(), "gone".into(), "python".into()],
        );
        let listed = ids(&p);
        assert_eq!(listed[..3], ["rust", "python", "text"]);
        // Each language once; one no longer in the list is not shown.
        assert_eq!(listed.len(), builtin_languages().len());
        assert!(!listed.contains(&"gone"));
        assert!(p.rows()[0].recent && p.rows()[1].recent && !p.rows()[2].recent);
        assert_eq!(p.chosen().unwrap().id, "rust");
    }

    #[test]
    fn typing_filters_by_name_id_word_and_extension_without_case_the_best_matches_first() {
        let mut p = Picker::new(builtin_languages(), vec!["javascript".into()]);
        p.set_query("ty");
        assert_eq!(ids(&p), ["typescript"]);
        // A name's start before a word's start before the inside; a recent one first within each.
        p.set_query("s");
        let listed = ids(&p);
        assert_eq!(listed[..3], ["bash", "sql", "swift"]);
        assert!(listed.contains(&"javascript"));
        p.set_query("SCRIPT");
        assert_eq!(ids(&p), ["javascript", "typescript"]);
        // A word of the name: "TSX / JSX".
        p.set_query("jsx");
        assert_eq!(ids(&p), ["tsx"]);
        // An extension, with or without its dot.
        p.set_query(".rs");
        assert_eq!(ids(&p), ["rust"]);
        p.set_query("yml");
        assert!(
            ids(&p).is_empty(),
            "the built-in list knows only one extension each"
        );
        p.set_query("  py ");
        assert_eq!(ids(&p), ["python"]);
        p.set_query("plain");
        assert_eq!(ids(&p), ["text"]);
        // The Russian layout left on: the same keys.
        p.set_query("ыйд");
        assert_eq!(ids(&p), ["sql"]);
        p.set_query("Кгые");
        assert_eq!(ids(&p), ["rust"]);
        p.set_query("zzz");
        assert!(p.rows().is_empty());
        assert_eq!(p.chosen(), None);
        assert_eq!(p.choose(), None);
        assert_eq!(p.stage(), &Stage::Choosing);
    }

    #[test]
    fn the_arrows_move_the_chosen_row_round_and_typing_chooses_the_first_again() {
        let mut p = Picker::new(builtin_languages(), Vec::new());
        p.up();
        assert_eq!(p.chosen().unwrap().id, "yaml");
        p.down();
        p.down();
        assert_eq!(p.chosen().unwrap().id, "bash");
        p.select(4);
        assert_eq!(p.chosen().unwrap().id, "csharp");
        p.select(999);
        assert_eq!(p.chosen().unwrap().id, "csharp");
        p.set_query("c");
        assert_eq!(p.selected(), 0);
        assert_eq!(p.chosen().unwrap().id, "c");
    }

    #[test]
    fn a_list_from_the_page_after_opening_keeps_the_query_and_the_chosen_language() {
        let mut p = Picker::new(builtin_languages(), Vec::new());
        p.set_query("t");
        p.down();
        let chosen = p.chosen().unwrap().id.clone();
        let mut list = builtin_languages();
        list.insert(
            0,
            ScratchLanguage {
                id: "terraform".into(),
                label: "Terraform".into(),
                extensions: vec!["tf".into()],
            },
        );
        p.set_languages(list);
        assert_eq!(p.query(), "t");
        assert_eq!(p.chosen().unwrap().id, chosen);
        assert!(ids(&p).contains(&"terraform"));
    }

    #[test]
    fn enter_makes_a_scratch_once_and_the_answer_closes_the_window_or_says_why() {
        let mut p = Picker::new(builtin_languages(), Vec::new());
        p.set_query("py");
        assert_eq!(p.choose().as_deref(), Some("python"));
        assert_eq!(p.stage(), &Stage::Making("Python".into()));
        // Waiting: a second Enter sends nothing, and losing the keyboard to the browser does not close it.
        assert_eq!(p.choose(), None);
        assert!(!p.closes_on_blur());
        assert!(p.answered(&Answer::Made { opened: true }));

        for (answer, words) in [
            (Answer::NotRunning, "`devtab start`"),
            (Answer::Made { opened: false }, "`devtab browser detect`"),
            (
                Answer::Refused("the companion keeps 200 scratches at most".into()),
                "200 scratches",
            ),
        ] {
            let mut p = Picker::new(builtin_languages(), Vec::new());
            p.choose();
            assert!(!p.answered(&answer));
            let Stage::Failed(sentence) = p.stage().clone() else {
                panic!("{:?}", p.stage());
            };
            assert!(sentence.contains(words), "{sentence}");
            assert!(p.closes_on_blur());
            // The person may choose again; typing forgets the failure.
            p.set_query("go");
            assert_eq!(p.stage(), &Stage::Choosing);
            assert_eq!(p.choose().as_deref(), Some("go"));
        }
        assert!(Answer::Made { opened: false }.made());
        assert!(!Answer::NotRunning.made());
    }
}
