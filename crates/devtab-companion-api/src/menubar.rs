//! The menu bar program's own settings (`menubar.toml` in the state folder, D57): its system-wide shortcuts. The
//! program's settings window writes the file; `devtab menubar status` reads it. The supervisor never reads it: a
//! shortcut is the menu bar's business, and what a shortcut does is a request `devtab` has too (`open`,
//! `scratch-new`).
//!
//! # A shortcut, three spellings
//!
//! * **The file's** — `CmdOrCtrl+Alt+O`, the accelerator spelling of the tray's crates (`muda`, `global-hotkey`):
//!   modifiers in a fixed order, then the key. Never localised and never the system's: `CmdOrCtrl` is ⌘ on macOS and
//!   Ctrl elsewhere, so a file copied between systems names the same keys.
//! * **The window's** — the keystroke the window hears while it records, and the symbols it paints (⌥ ⌘ O): the
//!   menu bar program's own (`devtab-menubar`).
//! * **The system's** — a key position and modifier bits, which is what `global-hotkey` registers: on macOS Carbon's
//!   `RegisterEventHotKey`, matched on the physical key, so a person on another layout presses the key they recorded.
//!
//! # What a shortcut needs
//!
//! ⌘ or ⌃ (Ctrl elsewhere): a system-wide `O` or `Shift+O` would take a letter away from every application, and
//! since macOS 15 the system refuses a shortcut of ⌥ or ⌥⇧ alone to a program like this one. A shortcut Chrome, macOS
//! or the DevTab.Dev page already uses is accepted but named ([`known_use`]): registered, it is taken from them in
//! every application.
//!
//! Origin: adapted from the shortcut value and its spellings of an earlier GPUI menu bar application by the same author (FSL-1.1-ALv2), carried
//! here under this repository's licence.

use serde::Deserialize;
use std::fmt;
use std::path::Path;

/// The file's name in the state folder (`Layout::menu_bar_settings`).
pub const MENU_BAR_SETTINGS: &str = "menubar.toml";

/// The shortcut "Open File in DevTab.Dev…" until the person says otherwise: ⌃⌥⌘O on macOS (Ctrl+Alt+O elsewhere,
/// where ⌃ and the command key are one). The ⌃⌥⌘ family takes nothing from the page (it never binds ⌃ on a Mac) nor
/// from Chrome (none of its shortcuts on a Mac), and macOS uses only ⌃⌥⌘8, ⌃⌥⌘, and ⌃⌥⌘. of it. Not written to the file: an absent key is what means "nobody answered", so a later default follows a later build,
/// and an empty value (the field cleared) is an answer that stays.
pub const DEFAULT_OPEN_FILE: Hotkey = Hotkey {
    command: true,
    control: true,
    alt: true,
    shift: false,
    key: Key::Letter('o'),
};

/// The shortcut "New Scratch" until the person says otherwise: ⌃⌥⌘N, of the same family as [`DEFAULT_OPEN_FILE`]
/// and as free (Chrome's split view is ⌥⌘N, without ⌃; the page's new scratch is ⌥⇧⌘N).
pub const DEFAULT_NEW_SCRATCH: Hotkey = Hotkey {
    command: true,
    control: true,
    alt: true,
    shift: false,
    key: Key::Letter('n'),
};

/// A key that is not a modifier, named by position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// `a`–`z`, lowercase. The file spells it in capitals.
    Letter(char),
    /// `0`–`9` on the main row.
    Digit(char),
    /// `F1`–`F24`.
    Function(u8),
    Named(Named),
}

/// Every key that has a name rather than a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Named {
    Space,
    Enter,
    Tab,
    Escape,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Backquote,
    Minus,
    Equal,
    BracketLeft,
    BracketRight,
    Backslash,
    Semicolon,
    Quote,
    Comma,
    Period,
    Slash,
}

impl Named {
    /// Every named key.
    pub const ALL: [Named; 26] = [
        Self::Space,
        Self::Enter,
        Self::Tab,
        Self::Escape,
        Self::Backspace,
        Self::Delete,
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::Home,
        Self::End,
        Self::PageUp,
        Self::PageDown,
        Self::Insert,
        Self::Backquote,
        Self::Minus,
        Self::Equal,
        Self::BracketLeft,
        Self::BracketRight,
        Self::Backslash,
        Self::Semicolon,
        Self::Quote,
        Self::Comma,
        Self::Period,
        Self::Slash,
    ];

    /// The spelling in the file: one `global-hotkey` and `muda` parse (the menu bar program's tests prove it).
    pub fn spelling(self) -> &'static str {
        match self {
            Self::Space => "Space",
            Self::Enter => "Enter",
            Self::Tab => "Tab",
            Self::Escape => "Escape",
            Self::Backspace => "Backspace",
            Self::Delete => "Delete",
            Self::Up => "Up",
            Self::Down => "Down",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PageUp",
            Self::PageDown => "PageDown",
            Self::Insert => "Insert",
            Self::Backquote => "Backquote",
            Self::Minus => "Minus",
            Self::Equal => "Equal",
            Self::BracketLeft => "BracketLeft",
            Self::BracketRight => "BracketRight",
            Self::Backslash => "Backslash",
            Self::Semicolon => "Semicolon",
            Self::Quote => "Quote",
            Self::Comma => "Comma",
            Self::Period => "Period",
            Self::Slash => "Slash",
        }
    }

    /// The spelling in a keystroke as GPUI reports it (lowercase names, the character for punctuation).
    pub fn keystroke_key(self) -> &'static str {
        match self {
            Self::Space => "space",
            Self::Enter => "enter",
            Self::Tab => "tab",
            Self::Escape => "escape",
            Self::Backspace => "backspace",
            Self::Delete => "delete",
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::Home => "home",
            Self::End => "end",
            Self::PageUp => "pageup",
            Self::PageDown => "pagedown",
            Self::Insert => "insert",
            Self::Backquote => "`",
            Self::Minus => "-",
            Self::Equal => "=",
            Self::BracketLeft => "[",
            Self::BracketRight => "]",
            Self::Backslash => "\\",
            Self::Semicolon => ";",
            Self::Quote => "'",
            Self::Comma => ",",
            Self::Period => ".",
            Self::Slash => "/",
        }
    }

    /// The character the key gives with Shift on a US layout, for the punctuation keys: a keystroke reports ⇧7 as
    /// `&` with Shift folded in, and the recorder unfolds it. US only, honestly: another layout's shifted symbols
    /// are refused as keys that cannot be named rather than guessed.
    fn shifted(self) -> Option<char> {
        Some(match self {
            Self::Backquote => '~',
            Self::Minus => '_',
            Self::Equal => '+',
            Self::BracketLeft => '{',
            Self::BracketRight => '}',
            Self::Backslash => '|',
            Self::Semicolon => ':',
            Self::Quote => '"',
            Self::Comma => '<',
            Self::Period => '>',
            Self::Slash => '?',
            _ => return None,
        })
    }
}

impl Key {
    /// The spelling in the file.
    pub fn spelling(self) -> String {
        match self {
            Self::Letter(letter) => letter.to_ascii_uppercase().to_string(),
            Self::Digit(digit) => digit.to_string(),
            Self::Function(number) => format!("F{number}"),
            Self::Named(named) => named.spelling().to_owned(),
        }
    }

    /// The spelling in a keystroke.
    pub fn keystroke_key(self) -> String {
        match self {
            Self::Letter(letter) => letter.to_string(),
            Self::Digit(digit) => digit.to_string(),
            Self::Function(number) => format!("f{number}"),
            Self::Named(named) => named.keystroke_key().to_owned(),
        }
    }

    /// The key the file names; `None` for a spelling this build does not know. Without case: a person may have
    /// edited the file.
    fn parse(spelling: &str) -> Option<Self> {
        let mut letters = spelling.chars();
        match (letters.next(), letters.next()) {
            (Some(letter), None) if letter.is_ascii_alphabetic() => {
                return Some(Self::Letter(letter.to_ascii_lowercase()));
            }
            (Some(digit), None) if digit.is_ascii_digit() => return Some(Self::Digit(digit)),
            _ => {}
        }
        if let Some(number) = spelling
            .strip_prefix(['F', 'f'])
            .and_then(|rest| rest.parse::<u8>().ok())
        {
            return (1..=24).contains(&number).then_some(Self::Function(number));
        }
        Named::ALL
            .into_iter()
            .find(|named| named.spelling().eq_ignore_ascii_case(spelling))
            .map(Self::Named)
    }

    /// The key behind a keystroke's `key`, and whether Shift was already folded into the character it came as.
    pub fn from_keystroke_key(key: &str) -> Option<(Self, bool)> {
        let mut characters = key.chars();
        if let (Some(character), None) = (characters.next(), characters.next()) {
            if character.is_ascii_lowercase() {
                return Some((Self::Letter(character), false));
            }
            if character.is_ascii_uppercase() {
                return Some((Self::Letter(character.to_ascii_lowercase()), true));
            }
            if character.is_ascii_digit() {
                return Some((Self::Digit(character), false));
            }
            if let Some(digit) = ")!@#$%^&*(".find(character) {
                let digit = char::from(b'0' + u8::try_from(digit).ok()?);
                return Some((Self::Digit(digit), true));
            }
            if let Some(named) = Named::ALL
                .into_iter()
                .find(|named| named.shifted() == Some(character))
            {
                return Some((Self::Named(named), true));
            }
        }
        if let Some(number) = key
            .strip_prefix('f')
            .and_then(|rest| rest.parse::<u8>().ok())
        {
            return (1..=24)
                .contains(&number)
                .then_some((Self::Function(number), false));
        }
        Named::ALL
            .into_iter()
            .find(|named| named.keystroke_key() == key)
            .map(|named| (Self::Named(named), false))
    }
}

/// A shortcut: the modifiers held and the key pressed with them. `command` is ⌘ on macOS and Ctrl elsewhere;
/// `control` is ⌃, a modifier of its own only on macOS (elsewhere a stored `Ctrl` reads as `command`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(clippy::struct_excessive_bools)] // four modifiers
pub struct Hotkey {
    /// `CmdOrCtrl`.
    pub command: bool,
    /// `Ctrl`: ⌃ on macOS.
    pub control: bool,
    /// `Alt`: ⌥ on macOS.
    pub alt: bool,
    /// `Shift`: never enough on its own.
    pub shift: bool,
    pub key: Key,
}

impl Hotkey {
    /// Whether the system may be asked for it: ⌘ or ⌃ in it (⌥ or Shift alone are not enough).
    pub fn usable(self) -> bool {
        self.command || self.control
    }

    /// The shortcut the file names; `None` for one this build cannot use. Case and spaces around `+` do not
    /// matter; modifiers in any order; a key before a modifier, two keys or none are refused.
    pub fn parse(text: &str) -> Option<Self> {
        let mut chord = Hotkey {
            command: false,
            control: false,
            alt: false,
            shift: false,
            key: Key::Named(Named::Space),
        };
        let mut key = None;
        for token in text.split('+') {
            let token = token.trim();
            if key.is_some() || token.is_empty() {
                return None;
            }
            if token.eq_ignore_ascii_case("CmdOrCtrl")
                || token.eq_ignore_ascii_case("CommandOrControl")
            {
                chord.command = true;
            } else if token.eq_ignore_ascii_case("Ctrl") || token.eq_ignore_ascii_case("Control") {
                if cfg!(target_os = "macos") {
                    chord.control = true;
                } else {
                    chord.command = true;
                }
            } else if token.eq_ignore_ascii_case("Alt") || token.eq_ignore_ascii_case("Option") {
                chord.alt = true;
            } else if token.eq_ignore_ascii_case("Shift") {
                chord.shift = true;
            } else {
                key = Some(Key::parse(token)?);
            }
        }
        chord.key = key?;
        chord.usable().then_some(chord)
    }

    /// The shortcut as a person reads it on this system: `⌃⌥⌘O` on macOS, `Ctrl+Alt+O` elsewhere.
    pub fn symbols(self) -> String {
        let mut s = String::new();
        if cfg!(target_os = "macos") {
            for (on, sign) in [
                (self.control, "⌃"),
                (self.alt, "⌥"),
                (self.shift, "⇧"),
                (self.command, "⌘"),
            ] {
                if on {
                    s.push_str(sign);
                }
            }
            s.push_str(&self.key.spelling());
        } else {
            for (on, word) in [
                (self.command, "Ctrl+"),
                (self.alt, "Alt+"),
                (self.shift, "Shift+"),
            ] {
                if on {
                    s.push_str(word);
                }
            }
            s.push_str(&self.key.spelling());
        }
        s
    }
}

/// The file's spelling: modifiers in a fixed order, then the key.
impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.command {
            f.write_str("CmdOrCtrl+")?;
        }
        if self.control {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        f.write_str(&self.key.spelling())
    }
}

/// Shortcuts others already use, in the file's spelling (macOS), with whose they are: registered system-wide, a
/// shortcut is taken from them in every application, so the settings window says so. Only shortcuts with ⌘ or ⌃
/// (the others cannot be recorded). Data, from Chrome's and macOS's published lists and the page's defaults.
const TAKEN: &[(&str, &[&str])] = &[
    (
        "Chrome",
        &[
            "CmdOrCtrl+T",
            "CmdOrCtrl+N",
            "CmdOrCtrl+W",
            "CmdOrCtrl+Q",
            "CmdOrCtrl+L",
            "CmdOrCtrl+F",
            "CmdOrCtrl+G",
            "CmdOrCtrl+P",
            "CmdOrCtrl+R",
            "CmdOrCtrl+D",
            "CmdOrCtrl+Y",
            "CmdOrCtrl+O",
            "CmdOrCtrl+E",
            "CmdOrCtrl+Comma",
            "CmdOrCtrl+0",
            "CmdOrCtrl+1",
            "CmdOrCtrl+2",
            "CmdOrCtrl+3",
            "CmdOrCtrl+4",
            "CmdOrCtrl+5",
            "CmdOrCtrl+6",
            "CmdOrCtrl+7",
            "CmdOrCtrl+8",
            "CmdOrCtrl+9",
            "CmdOrCtrl+Shift+N",
            "CmdOrCtrl+Shift+W",
            "CmdOrCtrl+Shift+T",
            "CmdOrCtrl+Shift+BracketLeft",
            "CmdOrCtrl+Shift+BracketRight",
            "CmdOrCtrl+Shift+B",
            "CmdOrCtrl+Shift+O",
            "CmdOrCtrl+Shift+D",
            "CmdOrCtrl+Shift+A",
            "CmdOrCtrl+Shift+M",
            "CmdOrCtrl+Shift+J",
            "CmdOrCtrl+Shift+H",
            "CmdOrCtrl+Shift+F",
            "CmdOrCtrl+Shift+Backspace",
            "CmdOrCtrl+Alt+B",
            "CmdOrCtrl+Alt+I",
            "CmdOrCtrl+Alt+J",
            "CmdOrCtrl+Alt+C",
            "CmdOrCtrl+Alt+U",
            "CmdOrCtrl+Alt+L",
            "CmdOrCtrl+Alt+N",
            "CmdOrCtrl+Alt+Left",
            "CmdOrCtrl+Alt+Right",
            "CmdOrCtrl+Ctrl+F",
            "Ctrl+Tab",
            "Ctrl+Shift+Tab",
        ],
    ),
    (
        "macOS",
        &[
            "CmdOrCtrl+Space",
            "CmdOrCtrl+Ctrl+Space",
            "CmdOrCtrl+Ctrl+Q",
            "CmdOrCtrl+Ctrl+D",
            "CmdOrCtrl+Alt+D",
            "CmdOrCtrl+Alt+Escape",
            "CmdOrCtrl+Shift+3",
            "CmdOrCtrl+Shift+4",
            "CmdOrCtrl+Shift+5",
            "CmdOrCtrl+Shift+6",
            "CmdOrCtrl+Shift+Slash",
            "CmdOrCtrl+Shift+L",
            "CmdOrCtrl+Shift+Y",
            "CmdOrCtrl+Ctrl+Alt+8",
            "CmdOrCtrl+Ctrl+Alt+Comma",
            "CmdOrCtrl+Ctrl+Alt+Period",
            "CmdOrCtrl+Tab",
        ],
    ),
    (
        "the DevTab.Dev page",
        &[
            "CmdOrCtrl+K",
            "CmdOrCtrl+Shift+K",
            "CmdOrCtrl+Shift+E",
            "CmdOrCtrl+Shift+X",
            "CmdOrCtrl+Shift+Comma",
            "CmdOrCtrl+Shift+1",
            "CmdOrCtrl+Shift+2",
            "CmdOrCtrl+Shift+9",
            "CmdOrCtrl+Alt+Shift+H",
            "CmdOrCtrl+Alt+Shift+L",
            "CmdOrCtrl+Alt+Shift+N",
            "CmdOrCtrl+Alt+Shift+S",
            "CmdOrCtrl+Alt+Shift+R",
            "CmdOrCtrl+Alt+Shift+Backspace",
            "CmdOrCtrl+Alt+Shift+F",
            "CmdOrCtrl+Alt+Shift+O",
            "CmdOrCtrl+Alt+Shift+D",
            "CmdOrCtrl+Alt+Shift+Up",
            "CmdOrCtrl+Alt+Shift+Down",
            "CmdOrCtrl+Enter",
            "CmdOrCtrl+S",
            "CmdOrCtrl+Shift+S",
        ],
    ),
];

/// Whose shortcut `chord` already is (`Chrome`, `macOS`, `the DevTab.Dev page`), if it is one of theirs.
pub fn known_use(chord: Hotkey) -> Option<&'static str> {
    TAKEN
        .iter()
        .find(|(_, list)| list.iter().any(|text| Hotkey::parse(text) == Some(chord)))
        .map(|(whose, _)| *whose)
}

/// One shortcut's setting as the file holds it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Shortcut {
    /// Nobody answered: the build's default.
    #[default]
    Default,
    /// Cleared: no shortcut.
    Off,
    /// A shortcut the person recorded.
    Set(Hotkey),
    /// A value this build cannot use (edited by hand, or a later build's): no shortcut, and said so.
    Unreadable(String),
}

impl Shortcut {
    /// The shortcut to register, given the build's default.
    pub fn effective(&self, default: Hotkey) -> Option<Hotkey> {
        match self {
            Shortcut::Default => Some(default),
            Shortcut::Set(chord) => Some(*chord),
            Shortcut::Off | Shortcut::Unreadable(_) => None,
        }
    }

    fn from_value(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            None => Shortcut::Default,
            Some("") => Shortcut::Off,
            Some(text) => Hotkey::parse(text)
                .map_or_else(|| Shortcut::Unreadable(text.to_owned()), Shortcut::Set),
        }
    }
}

/// The menu bar program's settings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MenuBarSettings {
    /// "Open a file in DevTab.Dev": the system's window to choose a file, then the file on the page as
    /// `devtab open` opens it.
    pub open_file: Shortcut,
    /// "New Scratch": an empty scratch on disk and the page on it, as `devtab scratch new` does.
    pub new_scratch: Shortcut,
}

/// The menu bar program's actions that have a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutAction {
    OpenFile,
    NewScratch,
}

impl ShortcutAction {
    /// Every action with a shortcut, in the order of the settings window.
    pub const ALL: [ShortcutAction; 2] = [ShortcutAction::OpenFile, ShortcutAction::NewScratch];

    /// The key in the file.
    pub fn key(self) -> &'static str {
        match self {
            ShortcutAction::OpenFile => "open-file",
            ShortcutAction::NewScratch => "new-scratch",
        }
    }

    /// The build's default.
    pub fn default_chord(self) -> Hotkey {
        match self {
            ShortcutAction::OpenFile => DEFAULT_OPEN_FILE,
            ShortcutAction::NewScratch => DEFAULT_NEW_SCRATCH,
        }
    }

    /// The menu item's words.
    pub fn label(self) -> &'static str {
        match self {
            ShortcutAction::OpenFile => "Open File in DevTab.Dev…",
            ShortcutAction::NewScratch => "New Scratch",
        }
    }
}

#[derive(Deserialize)]
struct FileShape {
    #[serde(default)]
    shortcuts: ShortcutsShape,
}

#[derive(Deserialize, Default)]
struct ShortcutsShape {
    #[serde(default, rename = "open-file")]
    open_file: Option<String>,
    #[serde(default, rename = "new-scratch")]
    new_scratch: Option<String>,
}

/// Why the file could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable(pub String);

impl MenuBarSettings {
    /// The settings in `text` (the file's contents). Unknown keys are left alone (a later build's).
    pub fn parse(text: &str) -> Result<Self, Unreadable> {
        let shape: FileShape =
            toml::from_str(text).map_err(|e| Unreadable(e.message().to_owned()))?;
        Ok(Self {
            open_file: Shortcut::from_value(shape.shortcuts.open_file.as_deref()),
            new_scratch: Shortcut::from_value(shape.shortcuts.new_scratch.as_deref()),
        })
    }

    /// The setting of one action.
    pub fn shortcut(&self, action: ShortcutAction) -> &Shortcut {
        match action {
            ShortcutAction::OpenFile => &self.open_file,
            ShortcutAction::NewScratch => &self.new_scratch,
        }
    }

    /// The same, to change.
    pub fn shortcut_mut(&mut self, action: ShortcutAction) -> &mut Shortcut {
        match action {
            ShortcutAction::OpenFile => &mut self.open_file,
            ShortcutAction::NewScratch => &mut self.new_scratch,
        }
    }

    /// The shortcut in effect for one action: none when another action's shortcut in effect is the same chord and
    /// comes first (one chord, one action; the settings window says so).
    pub fn effective(&self, action: ShortcutAction) -> Option<Hotkey> {
        let chord = self.shortcut(action).effective(action.default_chord())?;
        let earlier = ShortcutAction::ALL
            .iter()
            .take_while(|a| **a != action)
            .any(|a| self.shortcut(*a).effective(a.default_chord()) == Some(chord));
        (!earlier).then_some(chord)
    }

    /// The settings in the file at `path`; the defaults when there is none.
    pub fn read(path: &Path) -> Result<Self, Unreadable> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Unreadable(e.to_string())),
        }
    }

    /// The file's contents for these settings. A setting left at its default is not written.
    pub fn to_text(&self) -> String {
        let mut text = String::from(
            "# The DevTab.Dev menu bar program's settings, written by its Settings window.\n\
             # `devtab menubar status` shows them. A shortcut is spelled like CmdOrCtrl+Ctrl+Alt+O; \"\" is none;\n\
             # without the line, the program's default.\n\n[shortcuts]\n",
        );
        for action in ShortcutAction::ALL {
            let value = match self.shortcut(action) {
                Shortcut::Default => continue,
                Shortcut::Off => String::new(),
                Shortcut::Set(chord) => chord.to_string(),
                Shortcut::Unreadable(raw) => raw.clone(),
            };
            // A TOML basic string: the value is a shortcut's spelling, but an unreadable one is kept as it was.
            let escaped: String = value
                .chars()
                .flat_map(|c| match c {
                    '"' => vec!['\\', '"'],
                    '\\' => vec!['\\', '\\'],
                    c if c.is_control() => Vec::new(),
                    c => vec![c],
                })
                .collect();
            text.push_str(action.key());
            text.push_str(" = \"");
            text.push_str(&escaped);
            text.push_str("\"\n");
        }
        text
    }

    /// Writes the file at `path` (0600), through a temporary file in the same folder and a rename.
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let folder = path
            .parent()
            .ok_or_else(|| std::io::Error::other("the settings file has no folder"))?;
        std::fs::create_dir_all(folder)?;
        let temporary = folder.join(format!(".{MENU_BAR_SETTINGS}.{}", std::process::id()));
        let _ = std::fs::remove_file(&temporary);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(self.to_text().as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&temporary);
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // test code
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_reads_back_as_it_was_written_in_any_case_and_order() {
        for text in [
            "CmdOrCtrl+Alt+O",
            "CmdOrCtrl+Ctrl+Alt+Shift+F12",
            "Ctrl+Alt+Space",
            "CmdOrCtrl+Shift+Slash",
            "CmdOrCtrl+7",
        ] {
            let chord = Hotkey::parse(text).unwrap();
            assert_eq!(chord.to_string(), text);
        }
        assert_eq!(
            Hotkey::parse(" shift + cmdorctrl + o ")
                .unwrap()
                .to_string(),
            "CmdOrCtrl+Shift+O"
        );
        assert_eq!(
            Hotkey::parse("Option+CommandOrControl+pageup")
                .unwrap()
                .to_string(),
            "CmdOrCtrl+Alt+PageUp"
        );
    }

    #[test]
    fn a_shortcut_needs_command_or_control_and_exactly_one_known_key() {
        for text in [
            "O",
            "Shift+O",
            "Alt+O",
            "Alt+Shift+Space",
            "CmdOrCtrl",
            "CmdOrCtrl+O+P",
            "O+CmdOrCtrl",
            "CmdOrCtrl+F25",
            "CmdOrCtrl+é",
            "CmdOrCtrl++O",
            "",
        ] {
            assert_eq!(Hotkey::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_default_is_usable_and_spelled_with_three_modifiers() {
        assert!(DEFAULT_OPEN_FILE.usable());
        let spelled = DEFAULT_OPEN_FILE.to_string();
        if cfg!(target_os = "macos") {
            assert_eq!(spelled, "CmdOrCtrl+Ctrl+Alt+O");
            assert_eq!(DEFAULT_OPEN_FILE.symbols(), "⌃⌥⌘O");
        }
        assert_eq!(Hotkey::parse(&spelled), Some(DEFAULT_OPEN_FILE));
    }

    #[test]
    fn shortcuts_of_chrome_macos_and_the_page_are_named_and_the_default_is_nobody_s() {
        for (_, list) in TAKEN {
            for text in *list {
                assert!(Hotkey::parse(text).is_some(), "{text}");
            }
        }
        assert_eq!(known_use(DEFAULT_OPEN_FILE), None);
        let p = |t: &str| Hotkey::parse(t).unwrap();
        assert_eq!(known_use(p("CmdOrCtrl+Alt+I")), Some("Chrome"));
        assert_eq!(known_use(p("CmdOrCtrl+Alt+D")), Some("macOS"));
        assert_eq!(
            known_use(p("CmdOrCtrl+Alt+Shift+O")),
            Some("the DevTab.Dev page")
        );
        assert_eq!(known_use(p("CmdOrCtrl+Ctrl+Alt+E")), None);
    }

    #[test]
    fn a_keystroke_key_with_shift_folded_in_is_unfolded() {
        assert_eq!(Key::from_keystroke_key("&"), Some((Key::Digit('7'), true)));
        assert_eq!(
            Key::from_keystroke_key("?"),
            Some((Key::Named(Named::Slash), true))
        );
        assert_eq!(Key::from_keystroke_key("O"), Some((Key::Letter('o'), true)));
        assert_eq!(
            Key::from_keystroke_key("pagedown"),
            Some((Key::Named(Named::PageDown), false))
        );
        assert_eq!(
            Key::from_keystroke_key("f3"),
            Some((Key::Function(3), false))
        );
        assert_eq!(Key::from_keystroke_key("é"), None);
        for named in Named::ALL {
            assert_eq!(
                Key::from_keystroke_key(named.keystroke_key()),
                Some((Key::Named(named), false))
            );
            assert_eq!(Key::parse(named.spelling()), Some(Key::Named(named)));
        }
    }

    #[test]
    fn the_file_without_a_line_means_the_default_an_empty_one_none_and_a_bad_one_is_kept_and_said()
    {
        assert_eq!(
            MenuBarSettings::parse("").unwrap().open_file,
            Shortcut::Default
        );
        assert_eq!(
            MenuBarSettings::parse("[shortcuts]\nopen-file = \"\"\n")
                .unwrap()
                .open_file,
            Shortcut::Off
        );
        let set =
            MenuBarSettings::parse("[shortcuts]\nopen-file = \"CmdOrCtrl+Shift+E\"\n").unwrap();
        assert_eq!(
            set.open_file
                .effective(DEFAULT_OPEN_FILE)
                .unwrap()
                .to_string(),
            "CmdOrCtrl+Shift+E"
        );
        let bad = MenuBarSettings::parse("[shortcuts]\nopen-file = \"Shift+E\"\n").unwrap();
        assert_eq!(bad.open_file, Shortcut::Unreadable("Shift+E".into()));
        assert_eq!(bad.open_file.effective(DEFAULT_OPEN_FILE), None);
        assert!(MenuBarSettings::parse("[shortcuts\n").is_err());
        // A later build's keys are no error.
        assert!(MenuBarSettings::parse("[shortcuts]\nlater = \"Alt+N\"\n[other]\nx = 1\n").is_ok());
        // "New Scratch" reads the same way.
        let both = MenuBarSettings::parse(
            "[shortcuts]\nopen-file = \"\"\nnew-scratch = \"CmdOrCtrl+Shift+E\"\n",
        )
        .unwrap();
        assert_eq!(both.open_file, Shortcut::Off);
        assert_eq!(
            both.effective(ShortcutAction::NewScratch)
                .unwrap()
                .to_string(),
            "CmdOrCtrl+Shift+E"
        );
        assert_eq!(
            MenuBarSettings::default().effective(ShortcutAction::NewScratch),
            Some(DEFAULT_NEW_SCRATCH)
        );
    }

    #[test]
    fn one_chord_works_one_action_the_first() {
        let mut s = MenuBarSettings {
            new_scratch: Shortcut::Set(DEFAULT_OPEN_FILE),
            ..MenuBarSettings::default()
        };
        assert_eq!(
            s.effective(ShortcutAction::OpenFile),
            Some(DEFAULT_OPEN_FILE)
        );
        assert_eq!(s.effective(ShortcutAction::NewScratch), None);
        s.open_file = Shortcut::Off;
        assert_eq!(
            s.effective(ShortcutAction::NewScratch),
            Some(DEFAULT_OPEN_FILE)
        );
        assert_ne!(DEFAULT_OPEN_FILE, DEFAULT_NEW_SCRATCH);
        assert_eq!(known_use(DEFAULT_NEW_SCRATCH), None);
        if cfg!(target_os = "macos") {
            assert_eq!(DEFAULT_NEW_SCRATCH.to_string(), "CmdOrCtrl+Ctrl+Alt+N");
            assert_eq!(DEFAULT_NEW_SCRATCH.symbols(), "⌃⌥⌘N");
        }
    }

    #[test]
    fn written_and_read_again_every_setting_is_the_same_and_the_file_is_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder =
            std::env::temp_dir().join(format!("dt-menubar-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let path = folder.join(MENU_BAR_SETTINGS);
        assert_eq!(
            MenuBarSettings::read(&path).unwrap(),
            MenuBarSettings::default()
        );
        let all = [
            Shortcut::Default,
            Shortcut::Off,
            Shortcut::Set(Hotkey::parse("CmdOrCtrl+Alt+Backslash").unwrap()),
            Shortcut::Unreadable("Hyper+\"O\"".into()),
        ];
        for (open_file, new_scratch) in all.iter().zip(all.iter().rev()) {
            let settings = MenuBarSettings {
                open_file: open_file.clone(),
                new_scratch: new_scratch.clone(),
            };
            settings.write(&path).unwrap();
            assert_eq!(MenuBarSettings::read(&path).unwrap(), settings);
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
