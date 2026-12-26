//! The menu bar program's own settings (`menubar.toml` in the state folder, D57): its system-wide shortcuts, and the
//! languages last chosen in its window of New Scratch… (D62), the recent ones it offers first. The
//! program's settings window writes the file; `devtab menubar status` reads it. The supervisor never reads it: a
//! shortcut is the menu bar's business, and what a shortcut does is a request `devtab` has too (`open`,
//! `scratch-new`).
//!
//! # A shortcut, three spellings
//!
//! * **The file's** — `CmdOrCtrl+Ctrl+Alt+O`, the accelerator spelling of the tray's crates (`muda`, `global-hotkey`):
//!   modifiers in a fixed order, then the key. Never localised; the words are the system's ([`System`]).
//! * **The window's** — the keystroke the window hears while it records, and the symbols it paints (⌥ ⌘ O): the
//!   menu bar program's own (`devtab-menubar`).
//! * **The system's** — a key position and modifier bits, which is what `global-hotkey` registers: on macOS Carbon's
//!   `RegisterEventHotKey`, matched on the physical key, so a person on another layout presses the key they recorded.
//!
//! # The keys, on each system
//!
//! A [`Hotkey`] is the keys a person holds: Control, Alt, Shift and the system key (⌘ on macOS, Super on Linux, Win
//! on Windows — GPUI's `platform`), and one more key. Every keyboard has those four, so the value means the same keys
//! on every system; only the words of the file differ. In the file, `Ctrl` is Control, `Alt` (`Option`) is Alt,
//! `Shift` is Shift and `Super` (`Cmd`, `Command`, `Meta`, `Win`) is the system key, on every system; `CmdOrCtrl` is
//! ⌘ on macOS and Control elsewhere, the accelerator's word for "the key of copy and paste". macOS writes ⌘ as
//! `CmdOrCtrl`, as it always has; Linux and Windows write Control as `Ctrl` and the system key as `Super`.
//!
//! **One key, two words.** On Linux and Windows `CmdOrCtrl` and `Ctrl` are one key, Control; on macOS `CmdOrCtrl` and
//! `Super` are one key, ⌘. A value that names one key twice — `CmdOrCtrl+Ctrl+Alt+O`, written on a Mac, read on
//! Linux — is not read as a shortcut there ([`NotAShortcut::SameKeyTwice`]): kept in the file, registered nowhere,
//! and the settings window and `devtab menubar status` say why, so the person records it again. Folding the two words
//! into one would quietly register other keys than the ones recorded (`Ctrl+Alt+O` for ⌃⌥⌘O), which may be another
//! program's. A value that names `Ctrl` alone on Linux is Control, as it says.
//!
//! # What a shortcut needs
//!
//! Control or the system key: a system-wide `O` or `Shift+O` would take a letter away from every application, and
//! since macOS 15 the system refuses a shortcut of ⌥ or ⌥⇧ alone to a program like this one. A shortcut Chrome, the
//! system or the DevTab.Dev page already uses is accepted but named ([`known_use`]): registered, it is taken from them
//! in every application.
//!
//! Origin: adapted from the shortcut value and its spellings of an earlier GPUI menu bar application by the same author (FSL-1.1-ALv2), carried
//! here under this repository's licence.

mod taken;

use crate::later::names;
use serde::Deserialize;
use std::fmt;
use std::path::Path;

/// The file's name in the state folder (`Layout::menu_bar_settings`).
pub const MENU_BAR_SETTINGS: &str = "menubar.toml";

/// The shortcut "Open File in DevTab.Dev…" until the person says otherwise: Control, Alt and the system key with O —
/// ⌃⌥⌘O on macOS, Ctrl+Alt+Super+O on Linux, Ctrl+Alt+Win+O on Windows, the same three keys on every keyboard.
///
/// Three modifiers, so that nothing in use gives way: on macOS the ⌃⌥⌘ family takes nothing from the page (it never
/// binds ⌃ on a Mac) nor from Chrome (none of its shortcuts on a Mac), and macOS uses only ⌃⌥⌘8, ⌃⌥⌘, and ⌃⌥⌘. of it.
/// On Linux and Windows Control is the page's and Chrome's key, and Ctrl+Alt+Shift is the page's own family (its
/// Ctrl+Alt+Shift+O and +N), so the third key is the system key: neither GNOME, KDE Plasma nor Windows has a default
/// with Control, Alt and the system key together (KDE's one, Meta+Ctrl+Alt+Shift+Space, has four), Chrome and the
/// page never bind the system key, and Windows's own Ctrl+Alt is `AltGr` on many layouts, which with the system key
/// held types nothing. The shortcuts of those systems are the lists in `menubar/taken.rs`.
///
/// Not written to the file: an absent key is what means "nobody answered", so a later default follows a later build,
/// and an empty value (the field cleared) is an answer that stays.
pub const DEFAULT_OPEN_FILE: Hotkey = Hotkey {
    control: true,
    alt: true,
    shift: false,
    system: true,
    key: Key::Letter('o'),
};

/// The shortcut "New Scratch" until the person says otherwise: Control, Alt and the system key with N (⌃⌥⌘N,
/// Ctrl+Alt+Super+N, Ctrl+Alt+Win+N), of the same family as [`DEFAULT_OPEN_FILE`] and as free (Chrome's split view on
/// a Mac is ⌥⌘N, without ⌃; the page's new scratch is ⌥⇧⌘N, Ctrl+Alt+Shift+N elsewhere).
pub const DEFAULT_NEW_SCRATCH: Hotkey = Hotkey {
    control: true,
    alt: true,
    shift: false,
    system: true,
    key: Key::Letter('n'),
};

/// The system a shortcut is pressed on: how the file's words name its keys, how a person reads them, and whose
/// shortcuts are already there. A value rather than only `cfg!`, so that the tests read and write every system's
/// shortcuts on any machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum System {
    MacOs,
    /// Linux, and every other Unix desktop: the same keyboard.
    Linux,
    Windows,
}

impl System {
    /// Every system.
    pub const ALL: [System; 3] = [System::MacOs, System::Linux, System::Windows];

    /// The system this build runs on.
    pub const CURRENT: System = if cfg!(target_os = "macos") {
        System::MacOs
    } else if cfg!(target_os = "windows") {
        System::Windows
    } else {
        System::Linux
    };

    /// Its name, in a sentence.
    pub fn name(self) -> &'static str {
        match self {
            System::MacOs => "macOS",
            System::Linux => "Linux",
            System::Windows => "Windows",
        }
    }

    /// The four modifiers as a person reads them here, in the order they are shown: Control, Alt, Shift, the system
    /// key (macOS's ⌃⌥⇧⌘; Ctrl+Alt+Shift+Super on Linux, as GNOME and KDE name them; Win on Windows).
    pub fn modifier_names(self) -> [&'static str; 4] {
        match self {
            System::MacOs => ["⌃", "⌥", "⇧", "⌘"],
            System::Linux => ["Ctrl", "Alt", "Shift", "Super"],
            System::Windows => ["Ctrl", "Alt", "Shift", "Win"],
        }
    }

    /// Which of the four modifiers a word of the file names here (0 Control, 1 Alt, 2 Shift, 3 the system key);
    /// `None` for a word that is not a modifier. Without case.
    fn modifier(self, word: &str) -> Option<usize> {
        let is = |words: &[&str]| words.iter().any(|w| w.eq_ignore_ascii_case(word));
        if is(&[
            "CmdOrCtrl",
            "CommandOrControl",
            "CmdOrControl",
            "CommandOrCtrl",
        ]) {
            Some(if self == System::MacOs {
                SYSTEM
            } else {
                CONTROL
            })
        } else if is(&["Ctrl", "Control"]) {
            Some(CONTROL)
        } else if is(&["Alt", "Option"]) {
            Some(ALT)
        } else if is(&["Shift"]) {
            Some(SHIFT)
        } else if is(&["Super", "Cmd", "Command", "Meta", "Win"]) {
            Some(SYSTEM)
        } else {
            None
        }
    }
}

const CONTROL: usize = 0;
const ALT: usize = 1;
const SHIFT: usize = 2;
const SYSTEM: usize = 3;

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

/// A shortcut: the modifiers held and the key pressed with them. The keys themselves, the same on every system
/// (see "The keys, on each system" above); [`Hotkey::spelled_on`] and [`Hotkey::read`] are the file's words for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(clippy::struct_excessive_bools)] // four modifiers
pub struct Hotkey {
    /// Control: ⌃ on macOS, Ctrl elsewhere.
    pub control: bool,
    /// Alt: ⌥ on macOS.
    pub alt: bool,
    /// Shift: never enough on its own.
    pub shift: bool,
    /// The system key: ⌘ on macOS, Super on Linux, Win on Windows.
    pub system: bool,
    pub key: Key,
}

/// Why a value of the file is not a shortcut on this system: said under the field and by `devtab menubar status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotAShortcut {
    /// Not modifiers and then one key, joined by `+`: no key, two keys, a key before a modifier, an empty part.
    Malformed,
    /// A word that is neither a modifier nor a key this build knows (`Hyper`, `é`, `F25`).
    Unknown(String),
    /// Two words for one key of this system, or one word twice: `CmdOrCtrl` with `Ctrl` on Linux and Windows
    /// (Control both), with `Super` on macOS (⌘ both). Most often a shortcut recorded on another system.
    SameKeyTwice {
        first: String,
        second: String,
        /// The key both name, as a person reads it on `system`.
        key: &'static str,
        system: System,
    },
    /// Neither Control nor the system key: Alt or Shift alone are not enough.
    NeedsModifier(System),
}

impl fmt::Display for NotAShortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotAShortcut::Malformed => {
                f.write_str("a shortcut is modifiers and then one key, joined by +")
            }
            NotAShortcut::Unknown(word) => write!(f, "{word:?} is not a key this program knows"),
            NotAShortcut::SameKeyTwice {
                first,
                second,
                key,
                system,
            } if first.eq_ignore_ascii_case(second) => {
                write!(f, "it names {first:?} twice ({key} on {})", system.name())
            }
            NotAShortcut::SameKeyTwice {
                first,
                second,
                key,
                system,
            } => write!(
                f,
                "{first:?} and {second:?} are one key on {} ({key}); it was written for another system, where they \
                 are two: record the shortcut again",
                system.name()
            ),
            NotAShortcut::NeedsModifier(system) => {
                let [control, alt, shift, key] = system.modifier_names();
                write!(
                    f,
                    "it needs {control} or {key}: {alt} or {shift} alone are not enough"
                )
            }
        }
    }
}

impl Hotkey {
    /// Whether the system may be asked for it: Control or the system key in it (Alt or Shift alone are not enough).
    pub fn usable(self) -> bool {
        self.control || self.system
    }

    /// The shortcut the file names on this system; `None` for one this build cannot use ([`Hotkey::read`] says why).
    pub fn parse(text: &str) -> Option<Self> {
        Self::read(System::CURRENT, text).ok()
    }

    /// The shortcut the file names on `system`, or why it is none. Case and spaces around `+` do not matter;
    /// modifiers in any order; a key before a modifier, two keys or none are refused, and so is one key named twice
    /// (see "One key, two words" above).
    pub fn read(system: System, text: &str) -> Result<Self, NotAShortcut> {
        let mut held: [Option<&str>; 4] = [None; 4];
        let mut key = None;
        for token in text.split('+') {
            let token = token.trim();
            if key.is_some() || token.is_empty() {
                return Err(NotAShortcut::Malformed);
            }
            if let Some(index) = system.modifier(token) {
                if let Some(first) = held[index] {
                    return Err(NotAShortcut::SameKeyTwice {
                        first: first.to_owned(),
                        second: token.to_owned(),
                        key: system.modifier_names()[index],
                        system,
                    });
                }
                held[index] = Some(token);
            } else {
                key =
                    Some(Key::parse(token).ok_or_else(|| NotAShortcut::Unknown(token.to_owned()))?);
            }
        }
        let chord = Hotkey {
            control: held[CONTROL].is_some(),
            alt: held[ALT].is_some(),
            shift: held[SHIFT].is_some(),
            system: held[SYSTEM].is_some(),
            key: key.ok_or(NotAShortcut::Malformed)?,
        };
        if chord.usable() {
            Ok(chord)
        } else {
            Err(NotAShortcut::NeedsModifier(system))
        }
    }

    /// The file's spelling on `system`: modifiers in a fixed order, then the key. macOS: `CmdOrCtrl` (⌘), `Ctrl`
    /// (⌃), `Alt`, `Shift` — as it always was; Linux and Windows: `Ctrl`, `Alt`, `Shift`, `Super`. Each reads back as
    /// the same keys on its own system, and `global-hotkey` and `muda` parse both.
    pub fn spelled_on(self, system: System) -> String {
        let words = match system {
            System::MacOs => [
                (self.system, "CmdOrCtrl"),
                (self.control, "Ctrl"),
                (self.alt, "Alt"),
                (self.shift, "Shift"),
            ],
            System::Linux | System::Windows => [
                (self.control, "Ctrl"),
                (self.alt, "Alt"),
                (self.shift, "Shift"),
                (self.system, "Super"),
            ],
        };
        let mut s = String::new();
        for (on, word) in words {
            if on {
                s.push_str(word);
                s.push('+');
            }
        }
        s.push_str(&self.key.spelling());
        s
    }

    /// The shortcut as a person reads it on this system.
    pub fn symbols(self) -> String {
        self.symbols_on(System::CURRENT)
    }

    /// The shortcut as a person reads it on `system`: `⌃⌥⌘O` on macOS, `Ctrl+Alt+Super+O` on Linux,
    /// `Ctrl+Alt+Win+O` on Windows.
    pub fn symbols_on(self, system: System) -> String {
        let names = system.modifier_names();
        let joint = if system == System::MacOs { "" } else { "+" };
        let mut s = String::new();
        for (on, name) in [self.control, self.alt, self.shift, self.system]
            .into_iter()
            .zip(names)
        {
            if on {
                s.push_str(name);
                s.push_str(joint);
            }
        }
        s.push_str(&self.key.spelling());
        s
    }
}

/// The file's spelling on this system.
impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.spelled_on(System::CURRENT))
    }
}

/// Whose shortcut `chord` already is on this system (`Chrome`, `macOS`, `GNOME`, `the DevTab.Dev page`, …), if it
/// is one of theirs.
pub fn known_use(chord: Hotkey) -> Option<&'static str> {
    known_use_on(System::CURRENT, chord)
}

/// Whose shortcut `chord` already is on `system`.
pub fn known_use_on(system: System, chord: Hotkey) -> Option<&'static str> {
    taken::lists(system)
        .iter()
        .find(|(_, list)| {
            list.iter()
                .any(|text| Hotkey::read(system, text) == Ok(chord))
        })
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
    /// A value this build cannot use here (edited by hand, a later build's, or written on another system): no
    /// shortcut, and said so ([`Shortcut::problem`]).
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

    /// Why an unreadable value is no shortcut on this system; `None` for every other setting.
    pub fn problem(&self) -> Option<NotAShortcut> {
        match self {
            Shortcut::Unreadable(raw) => Hotkey::read(System::CURRENT, raw).err(),
            _ => None,
        }
    }

    fn from_value(system: System, value: Option<&str>) -> Self {
        match value.map(str::trim) {
            None => Shortcut::Default,
            Some("") => Shortcut::Off,
            Some(text) => Hotkey::read(system, text)
                .map_or_else(|_| Shortcut::Unreadable(text.to_owned()), Shortcut::Set),
        }
    }
}

/// The menu bar program's settings.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MenuBarSettings {
    /// "Open a file in DevTab.Dev": the system's window to choose a file, then the file on the page as
    /// `devtab open` opens it.
    pub open_file: Shortcut,
    /// "New Scratch…": a window to choose the scratch's language, then an empty scratch on disk and the page on it,
    /// as `devtab scratch new --language` does.
    pub new_scratch: Shortcut,
    /// The languages chosen last in the window of New Scratch…, the latest first, at most [`MAX_RECENT_LANGUAGES`]:
    /// ids only (`[new-scratch] recent`).
    pub recent_languages: Vec<String>,
    /// The tray icon's look (`[tray] icon`): Automatic unless the person chose another ([`TrayIconStyle`]).
    pub tray_icon: TrayIconStyle,
    /// What a later version wrote in the file, by section: written back as it was.
    pub later: toml::Table,
}

/// The tray icon's look, as the person chose it in the settings window (`[tray] icon` in the file) — the setting of
/// the owner's earlier tray application, carried over with its values and its default:
///
/// * **Automatic** (`auto`, the default): what the program picks by itself — the template image on macOS (the system
///   paints it for the menu bar), a white or black silhouette by the taskbar's theme on Windows, and on Linux white
///   on GNOME (its top bar is dark in the light theme too) and elsewhere by the desktop's colour scheme.
/// * **White** / **Black** (`white`, `black`): that silhouette whatever the theme — Linux and Windows only, for a
///   panel whose colour nothing reports (a light GNOME panel, a KDE panel themed apart from the colour scheme).
/// * **Colour** (`colour`): the companion's own colour icon, readable on any panel.
///
/// A value this system does not offer (White or Black written on a Mac), or does not know, counts as Automatic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayIconStyle {
    #[default]
    Auto,
    White,
    Black,
    Colour,
}

impl TrayIconStyle {
    /// Every style, in the order of the settings window.
    pub const ALL: [TrayIconStyle; 4] = [
        TrayIconStyle::Auto,
        TrayIconStyle::White,
        TrayIconStyle::Black,
        TrayIconStyle::Colour,
    ];

    /// What the settings window offers on `system`: on macOS a fixed white or black would only be worse than the
    /// template image the system paints.
    pub fn offered_on(system: System) -> &'static [TrayIconStyle] {
        match system {
            System::MacOs => &[TrayIconStyle::Auto, TrayIconStyle::Colour],
            System::Linux | System::Windows => &Self::ALL,
        }
    }

    /// The style in effect on `system`: one it does not offer is Automatic.
    #[must_use]
    pub fn on(self, system: System) -> TrayIconStyle {
        if Self::offered_on(system).contains(&self) {
            self
        } else {
            TrayIconStyle::Auto
        }
    }

    /// The value in the file.
    pub fn key(self) -> &'static str {
        match self {
            TrayIconStyle::Auto => "auto",
            TrayIconStyle::White => "white",
            TrayIconStyle::Black => "black",
            TrayIconStyle::Colour => "colour",
        }
    }

    /// The settings window's word.
    pub fn label(self) -> &'static str {
        match self {
            TrayIconStyle::Auto => "Automatic",
            TrayIconStyle::White => "White",
            TrayIconStyle::Black => "Black",
            TrayIconStyle::Colour => "Colour",
        }
    }

    /// A value of the file; `color` is `colour`; anything else is no style (Automatic is then used).
    pub fn parse(text: &str) -> Option<TrayIconStyle> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" | "automatic" => Some(TrayIconStyle::Auto),
            "white" => Some(TrayIconStyle::White),
            "black" => Some(TrayIconStyle::Black),
            "colour" | "color" => Some(TrayIconStyle::Colour),
            _ => None,
        }
    }
}

/// How many recent languages the window of New Scratch… keeps and offers first.
pub const MAX_RECENT_LANGUAGES: usize = 5;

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
            ShortcutAction::NewScratch => "New Scratch…",
        }
    }
}

#[derive(Deserialize)]
struct FileShape {
    #[serde(default)]
    shortcuts: ShortcutsShape,
    #[serde(default, rename = "new-scratch")]
    new_scratch: NewScratchShape,
    #[serde(default)]
    tray: TrayShape,
}

#[derive(Deserialize, Default)]
struct TrayShape {
    /// Anything but a known string is Automatic.
    #[serde(default)]
    icon: Option<toml::Value>,
}

#[derive(Deserialize, Default)]
struct NewScratchShape {
    /// Anything but a list of strings is no list; a string that is not a language id is dropped.
    #[serde(default)]
    recent: Option<toml::Value>,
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
    /// The settings in `text` (the file's contents) on this system. Unknown keys are left alone (a later build's).
    pub fn parse(text: &str) -> Result<Self, Unreadable> {
        Self::parse_on(System::CURRENT, text)
    }

    /// The settings in `text` as `system` reads them.
    pub fn parse_on(system: System, text: &str) -> Result<Self, Unreadable> {
        let shape: FileShape =
            toml::from_str(text).map_err(|e| Unreadable(e.message().to_owned()))?;
        let tray_icon = shape
            .tray
            .icon
            .as_ref()
            .and_then(toml::Value::as_str)
            .and_then(TrayIconStyle::parse);
        let mut later = toml::from_str::<toml::Table>(text).unwrap_or_default();
        for (section, known) in [
            ("shortcuts", names::<ShortcutsShape>()),
            ("new-scratch", names::<NewScratchShape>()),
            ("tray", names::<TrayShape>()),
        ] {
            let Some(table) = later.get_mut(section).and_then(toml::Value::as_table_mut) else {
                continue;
            };
            table.retain(|key, value| {
                // An icon's name this version does not know, until the person chooses another.
                !known.contains(&key)
                    || (section == "tray" && tray_icon.is_none() && value.is_str())
            });
            if table.is_empty() {
                later.remove(section);
            }
        }
        let mut recent = Vec::new();
        if let Some(toml::Value::Array(values)) = shape.new_scratch.recent {
            for language in values.iter().filter_map(toml::Value::as_str) {
                remember_in(&mut recent, language, false);
            }
        }
        Ok(Self {
            open_file: Shortcut::from_value(system, shape.shortcuts.open_file.as_deref()),
            new_scratch: Shortcut::from_value(system, shape.shortcuts.new_scratch.as_deref()),
            recent_languages: recent,
            tray_icon: tray_icon.unwrap_or_default(),
            later,
        })
    }

    /// A language was chosen in the window of New Scratch…: first among the recent ones, once, the oldest beyond
    /// [`MAX_RECENT_LANGUAGES`] dropped. A string that is not a language id is not kept.
    pub fn remember_language(&mut self, language: &str) {
        remember_in(&mut self.recent_languages, language, true);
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

    /// The file's contents for these settings on this system. A setting left at its default is not written.
    pub fn to_text(&self) -> String {
        self.to_text_on(System::CURRENT)
    }

    /// The file's contents for these settings, in `system`'s words.
    pub fn to_text_on(&self, system: System) -> String {
        let mut text = format!(
            "# The DevTab.Dev menu bar program's settings, written by its Settings window.\n\
             # `devtab menubar status` shows them. A shortcut is spelled like {}; \"\" is none;\n\
             # without the line, the program's default.\n\n[shortcuts]\n",
            DEFAULT_OPEN_FILE.spelled_on(system)
        );
        for action in ShortcutAction::ALL {
            let value = match self.shortcut(action) {
                Shortcut::Default => continue,
                Shortcut::Off => String::new(),
                Shortcut::Set(chord) => chord.spelled_on(system),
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
        if !self.recent_languages.is_empty() {
            // Language ids only (`scratch::valid_language`), so nothing in them needs escaping.
            let list: Vec<String> = self
                .recent_languages
                .iter()
                .map(|l| format!("\"{l}\""))
                .collect();
            text.push_str(
                "\n# The languages chosen last in New Scratch…, the latest first.\n[new-scratch]\nrecent = [",
            );
            text.push_str(&list.join(", "));
            text.push_str("]\n");
        }
        if self.tray_icon != TrayIconStyle::Auto {
            text.push_str(
                "\n# The tray icon: auto (the default), white, black (Linux and Windows) or colour.\n[tray]\nicon = \"",
            );
            text.push_str(self.tray_icon.key());
            text.push_str("\"\n");
        }
        self.with_later(text)
    }

    /// The file's contents with what a later version wrote: the first lines, then every section without its comments.
    fn with_later(&self, text: String) -> String {
        if self.later.is_empty() {
            return text;
        }
        let Ok(mut all) = toml::from_str::<toml::Table>(&text) else {
            return text;
        };
        for (section, value) in &self.later {
            match (all.get_mut(section), value) {
                (Some(toml::Value::Table(ours)), toml::Value::Table(later)) => {
                    for (key, value) in later {
                        ours.entry(key.clone()).or_insert_with(|| value.clone());
                    }
                }
                (Some(_), _) => {}
                (None, value) => {
                    all.insert(section.clone(), value.clone());
                }
            }
        }
        let head: String = text
            .split_inclusive('\n')
            .take_while(|line| line.starts_with('#'))
            .collect();
        match toml::to_string(&all) {
            Ok(all) => format!("{head}\n{all}"),
            Err(_) => text,
        }
    }

    /// Writes the file at `path` (0600), through a temporary file in the same folder and a rename.
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write as _;
        let folder = path
            .parent()
            .ok_or_else(|| std::io::Error::other("the settings file has no folder"))?;
        std::fs::create_dir_all(folder)?;
        let temporary = folder.join(format!(".{MENU_BAR_SETTINGS}.{}", std::process::id()));
        let _ = std::fs::remove_file(&temporary);
        let mut file = crate::platform::with_mode(
            std::fs::OpenOptions::new().write(true).create_new(true),
            0o600,
        )
        .open(&temporary)?;
        file.write_all(self.to_text().as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&temporary);
        })
    }
}

/// Puts `language` among the recent ones: first when `front` (a new choice), else last (read from the file, in its
/// order); never twice, never more than [`MAX_RECENT_LANGUAGES`], never a string that is not a language id.
fn remember_in(recent: &mut Vec<String>, language: &str, front: bool) {
    if !crate::scratch::valid_language(language) {
        return;
    }
    if front {
        recent.retain(|l| l != language);
        recent.insert(0, language.to_owned());
    } else if !recent.iter().any(|l| l == language) {
        recent.push(language.to_owned());
    }
    recent.truncate(MAX_RECENT_LANGUAGES);
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // test code
mod tests {
    use super::*;

    const MAC: System = System::MacOs;
    const LINUX: System = System::Linux;
    const WINDOWS: System = System::Windows;
    const PCS: [System; 2] = [System::Linux, System::Windows];

    fn read(system: System, text: &str) -> Hotkey {
        Hotkey::read(system, text).unwrap_or_else(|e| panic!("{text} on {system:?}: {e}"))
    }

    /// Every combination of the four modifiers, with or without Control or the system key.
    fn every_modifier_set(key: Key) -> Vec<Hotkey> {
        (0..16u8)
            .map(|bits| Hotkey {
                control: bits & 1 != 0,
                alt: bits & 2 != 0,
                shift: bits & 4 != 0,
                system: bits & 8 != 0,
                key,
            })
            .collect()
    }

    #[test]
    fn a_shortcut_reads_back_as_it_was_written_on_each_system_in_any_case_and_order() {
        for text in [
            "CmdOrCtrl+Alt+O",
            "CmdOrCtrl+Ctrl+Alt+Shift+F12",
            "Ctrl+Alt+Space",
            "CmdOrCtrl+Shift+Slash",
            "CmdOrCtrl+7",
        ] {
            assert_eq!(read(MAC, text).spelled_on(MAC), text);
        }
        for system in PCS {
            for text in [
                "Ctrl+Alt+O",
                "Ctrl+Alt+Shift+Super+F12",
                "Alt+Super+Space",
                "Ctrl+Shift+Slash",
                "Ctrl+7",
                "Super+Period",
            ] {
                assert_eq!(read(system, text).spelled_on(system), text, "{system:?}");
            }
        }
        for (text, mac, pc) in [
            (
                " shift + cmdorctrl + o ",
                "CmdOrCtrl+Shift+O",
                "Ctrl+Shift+O",
            ),
            (
                "Option+CommandOrControl+pageup",
                "CmdOrCtrl+Alt+PageUp",
                "Ctrl+Alt+PageUp",
            ),
            ("win+control+o", "CmdOrCtrl+Ctrl+O", "Ctrl+Super+O"),
            ("Meta+Alt+N", "CmdOrCtrl+Alt+N", "Alt+Super+N"),
        ] {
            assert_eq!(read(MAC, text).spelled_on(MAC), mac);
            for system in PCS {
                assert_eq!(read(system, text).spelled_on(system), pc, "{system:?}");
            }
        }
        // Every usable chord, spelled on a system, is the same keys read there again.
        for system in System::ALL {
            for key in [
                Key::Letter('o'),
                Key::Digit('7'),
                Key::Function(12),
                Key::Named(Named::Backslash),
            ] {
                for chord in every_modifier_set(key) {
                    let spelled = chord.spelled_on(system);
                    if chord.usable() {
                        assert_eq!(Hotkey::read(system, &spelled), Ok(chord), "{spelled}");
                    } else {
                        assert_eq!(
                            Hotkey::read(system, &spelled),
                            Err(NotAShortcut::NeedsModifier(system)),
                            "{spelled}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_shortcut_needs_control_or_the_system_key_and_exactly_one_known_key() {
        for system in System::ALL {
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
                "Hyper+O",
                "",
            ] {
                assert_eq!(Hotkey::read(system, text).ok(), None, "{text:?}");
            }
            assert_eq!(
                Hotkey::read(system, "Alt+Shift+O"),
                Err(NotAShortcut::NeedsModifier(system))
            );
            assert_eq!(
                Hotkey::read(system, "Hyper+O"),
                Err(NotAShortcut::Unknown("Hyper".into()))
            );
            assert_eq!(
                Hotkey::read(system, "O+CmdOrCtrl"),
                Err(NotAShortcut::Malformed)
            );
        }
        assert_eq!(
            NotAShortcut::NeedsModifier(MAC).to_string(),
            "it needs ⌃ or ⌘: ⌥ or ⇧ alone are not enough"
        );
        assert_eq!(
            NotAShortcut::NeedsModifier(LINUX).to_string(),
            "it needs Ctrl or Super: Alt or Shift alone are not enough"
        );
    }

    /// `CmdOrCtrl` and `Ctrl` are two keys on a Mac and one elsewhere; `CmdOrCtrl` and `Super` the other way round.
    /// A value naming one key twice is refused, with the reason, on the system where they are one.
    #[test]
    fn one_key_named_twice_is_refused_where_two_words_are_one_key() {
        for system in PCS {
            let refused = Hotkey::read(system, "CmdOrCtrl+Ctrl+Alt+O").unwrap_err();
            assert_eq!(
                refused,
                NotAShortcut::SameKeyTwice {
                    first: "CmdOrCtrl".into(),
                    second: "Ctrl".into(),
                    key: "Ctrl",
                    system,
                }
            );
            assert!(
                refused.to_string().contains("record the shortcut again"),
                "{refused}"
            );
            // A Mac's ⌘ shortcut is Control here, as `CmdOrCtrl` promises; a Mac's ⌃ one is Control too.
            assert_eq!(
                read(system, "CmdOrCtrl+Shift+E"),
                read(system, "Ctrl+Shift+E")
            );
            assert_eq!(
                read(system, "Ctrl+Alt+Space").spelled_on(system),
                "Ctrl+Alt+Space"
            );
        }
        assert!(matches!(
            Hotkey::read(MAC, "CmdOrCtrl+Super+O"),
            Err(NotAShortcut::SameKeyTwice { key: "⌘", .. })
        ));
        // Two keys on a Mac.
        assert_eq!(read(MAC, "CmdOrCtrl+Ctrl+Alt+O").symbols_on(MAC), "⌃⌥⌘O");
        for system in System::ALL {
            assert!(
                matches!(
                    Hotkey::read(system, "Alt+alt+Ctrl+O"),
                    Err(NotAShortcut::SameKeyTwice { .. })
                ),
                "{system:?}"
            );
        }
        // The default family, written on Linux, is the same keys on a Mac; written on a Mac, refused on Linux.
        assert_eq!(
            read(MAC, &DEFAULT_OPEN_FILE.spelled_on(LINUX)),
            DEFAULT_OPEN_FILE
        );
        assert!(Hotkey::read(LINUX, &DEFAULT_OPEN_FILE.spelled_on(MAC)).is_err());
    }

    #[test]
    fn the_defaults_are_three_modifiers_the_same_keys_on_every_system_and_nobody_s() {
        for default in [DEFAULT_OPEN_FILE, DEFAULT_NEW_SCRATCH] {
            assert!(default.usable());
            let held = [default.control, default.alt, default.shift, default.system];
            assert_eq!(held.iter().filter(|on| **on).count(), 3);
            for system in System::ALL {
                assert_eq!(
                    Hotkey::read(system, &default.spelled_on(system)),
                    Ok(default)
                );
                assert_eq!(known_use_on(system, default), None, "{system:?}");
            }
        }
        assert_ne!(DEFAULT_OPEN_FILE, DEFAULT_NEW_SCRATCH);
        for (system, spelled, symbols) in [
            (MAC, "CmdOrCtrl+Ctrl+Alt+O", "⌃⌥⌘O"),
            (LINUX, "Ctrl+Alt+Super+O", "Ctrl+Alt+Super+O"),
            (WINDOWS, "Ctrl+Alt+Super+O", "Ctrl+Alt+Win+O"),
        ] {
            assert_eq!(DEFAULT_OPEN_FILE.spelled_on(system), spelled);
            assert_eq!(DEFAULT_OPEN_FILE.symbols_on(system), symbols);
        }
        assert_eq!(DEFAULT_NEW_SCRATCH.symbols_on(MAC), "⌃⌥⌘N");
        assert_eq!(DEFAULT_NEW_SCRATCH.symbols_on(LINUX), "Ctrl+Alt+Super+N");
        // Ctrl+Alt+Shift, the other family of three on Linux and Windows, is the page's (its O and N): not a default.
        assert_eq!(
            read(LINUX, "Ctrl+Alt+Shift+O"),
            Hotkey {
                shift: true,
                system: false,
                ..DEFAULT_OPEN_FILE
            }
        );
        assert_eq!(
            known_use_on(LINUX, read(LINUX, "Ctrl+Alt+Shift+O")),
            Some("the DevTab.Dev page")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn on_macos_the_file_says_cmd_or_ctrl_for_command_and_the_symbols_are_the_mac_s() {
        assert_eq!(System::CURRENT, MAC);
        assert_eq!(DEFAULT_OPEN_FILE.to_string(), "CmdOrCtrl+Ctrl+Alt+O");
        assert_eq!(DEFAULT_OPEN_FILE.symbols(), "⌃⌥⌘O");
        assert_eq!(DEFAULT_NEW_SCRATCH.to_string(), "CmdOrCtrl+Ctrl+Alt+N");
        assert_eq!(
            Hotkey::parse("CmdOrCtrl+Ctrl+Alt+O"),
            Some(DEFAULT_OPEN_FILE)
        );
        assert_eq!(
            known_use(Hotkey::parse("CmdOrCtrl+Alt+D").unwrap()),
            Some("macOS")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn on_linux_the_file_says_ctrl_and_super_and_a_mac_s_two_keys_are_refused() {
        assert_eq!(System::CURRENT, LINUX);
        assert_eq!(DEFAULT_OPEN_FILE.to_string(), "Ctrl+Alt+Super+O");
        assert_eq!(DEFAULT_OPEN_FILE.symbols(), "Ctrl+Alt+Super+O");
        assert_eq!(DEFAULT_NEW_SCRATCH.to_string(), "Ctrl+Alt+Super+N");
        assert_eq!(Hotkey::parse("Ctrl+Alt+Super+O"), Some(DEFAULT_OPEN_FILE));
        assert_eq!(Hotkey::parse("CmdOrCtrl+Ctrl+Alt+O"), None);
        assert_eq!(known_use(Hotkey::parse("Super+L").unwrap()), Some("GNOME"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn on_windows_the_file_says_ctrl_and_super_and_the_symbols_say_win() {
        assert_eq!(System::CURRENT, WINDOWS);
        assert_eq!(DEFAULT_OPEN_FILE.to_string(), "Ctrl+Alt+Super+O");
        assert_eq!(DEFAULT_OPEN_FILE.symbols(), "Ctrl+Alt+Win+O");
    }

    #[test]
    fn shortcuts_of_chrome_the_systems_and_the_page_are_named_on_their_system() {
        for system in System::ALL {
            for (whose, list) in taken::lists(system) {
                for text in *list {
                    assert!(
                        Hotkey::read(system, text).is_ok(),
                        "{whose} on {system:?}: {text}"
                    );
                }
            }
        }
        for (system, text, whose) in [
            (MAC, "CmdOrCtrl+Alt+I", Some("Chrome")),
            (MAC, "CmdOrCtrl+Alt+D", Some("macOS")),
            (MAC, "CmdOrCtrl+Alt+Shift+O", Some("the DevTab.Dev page")),
            (MAC, "CmdOrCtrl+Ctrl+Alt+E", None),
            (LINUX, "Ctrl+Shift+I", Some("Chrome")),
            (LINUX, "Super+L", Some("GNOME")),
            (LINUX, "Ctrl+Super+T", Some("KDE Plasma")),
            (LINUX, "Ctrl+Alt+Shift+N", Some("the DevTab.Dev page")),
            (LINUX, "Ctrl+Alt+Super+E", None),
            (WINDOWS, "Super+E", Some("Windows")),
            (WINDOWS, "Ctrl+Super+O", Some("Windows")),
            (WINDOWS, "Ctrl+Alt+Shift+O", Some("the DevTab.Dev page")),
            (WINDOWS, "Ctrl+Alt+Super+E", None),
        ] {
            assert_eq!(
                known_use_on(system, read(system, text)),
                whose,
                "{system:?} {text}"
            );
        }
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
        for system in System::ALL {
            let parse = |text: &str| MenuBarSettings::parse_on(system, text).unwrap();
            assert_eq!(parse("").open_file, Shortcut::Default);
            assert_eq!(
                parse("[shortcuts]\nopen-file = \"\"\n").open_file,
                Shortcut::Off
            );
            let set = parse("[shortcuts]\nopen-file = \"CmdOrCtrl+Shift+E\"\n");
            assert_eq!(
                set.open_file.effective(DEFAULT_OPEN_FILE),
                Some(read(system, "CmdOrCtrl+Shift+E"))
            );
            let bad = parse("[shortcuts]\nopen-file = \"Shift+E\"\n");
            assert_eq!(bad.open_file, Shortcut::Unreadable("Shift+E".into()));
            assert_eq!(bad.open_file.effective(DEFAULT_OPEN_FILE), None);
            assert!(MenuBarSettings::parse_on(system, "[shortcuts\n").is_err());
            // A later build's keys are no error.
            assert!(
                MenuBarSettings::parse_on(
                    system,
                    "[shortcuts]\nlater = \"Alt+N\"\n[other]\nx = 1\n"
                )
                .is_ok()
            );
            // "New Scratch" reads the same way.
            let both =
                parse("[shortcuts]\nopen-file = \"\"\nnew-scratch = \"CmdOrCtrl+Shift+E\"\n");
            assert_eq!(both.open_file, Shortcut::Off);
            assert_eq!(
                both.effective(ShortcutAction::NewScratch),
                Some(read(system, "CmdOrCtrl+Shift+E"))
            );
        }
        assert_eq!(
            MenuBarSettings::default().effective(ShortcutAction::NewScratch),
            Some(DEFAULT_NEW_SCRATCH)
        );
        // A Mac's file on Linux: the ⌃⌥⌘ value is kept and registers nothing; the Mac reads it as it was.
        let mac_file = "[shortcuts]\nopen-file = \"CmdOrCtrl+Ctrl+Alt+P\"\n";
        let on_linux = MenuBarSettings::parse_on(LINUX, mac_file).unwrap();
        assert_eq!(
            on_linux.open_file,
            Shortcut::Unreadable("CmdOrCtrl+Ctrl+Alt+P".into())
        );
        assert_eq!(on_linux.effective(ShortcutAction::OpenFile), None);
        assert!(
            on_linux
                .to_text_on(LINUX)
                .contains("open-file = \"CmdOrCtrl+Ctrl+Alt+P\"\n"),
            "kept as it was"
        );
        assert_eq!(
            MenuBarSettings::parse_on(MAC, mac_file).unwrap().open_file,
            Shortcut::Set(read(MAC, "CmdOrCtrl+Ctrl+Alt+P"))
        );
        assert_eq!(
            Shortcut::Unreadable("Shift+E".into()).problem(),
            Some(NotAShortcut::NeedsModifier(System::CURRENT))
        );
        assert_eq!(Shortcut::Off.problem(), None);
    }

    #[test]
    fn every_setting_written_in_a_system_s_words_reads_back_there() {
        let all = [
            Shortcut::Default,
            Shortcut::Off,
            Shortcut::Set(DEFAULT_OPEN_FILE),
            Shortcut::Set(read(MAC, "CmdOrCtrl+Alt+Backslash")),
            Shortcut::Unreadable("Hyper+\"O\"".into()),
        ];
        for system in System::ALL {
            for (open_file, new_scratch) in all.iter().zip(all.iter().rev()) {
                let settings = MenuBarSettings {
                    open_file: open_file.clone(),
                    new_scratch: new_scratch.clone(),
                    recent_languages: Vec::new(),
                    tray_icon: TrayIconStyle::Auto,
                    later: toml::Table::new(),
                };
                assert_eq!(
                    MenuBarSettings::parse_on(system, &settings.to_text_on(system)),
                    Ok(settings),
                    "{system:?}"
                );
            }
        }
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
    }

    #[test]
    fn written_and_read_again_every_setting_is_the_same_and_the_file_is_private() {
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
                recent_languages: vec!["python".into(), "text".into()],
                tray_icon: TrayIconStyle::Auto,
                later: toml::Table::new(),
            };
            settings.write(&path).unwrap();
            assert_eq!(MenuBarSettings::read(&path).unwrap(), settings);
            let mode = crate::platform::mode_bits(&std::fs::metadata(&path).unwrap());
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_recent_languages_are_the_latest_first_once_each_at_most_five_and_ids_only() {
        let mut s = MenuBarSettings::default();
        for l in [
            "text", "python", "rust", "python", "Bad Id", "go", "sql", "json",
        ] {
            s.remember_language(l);
        }
        assert_eq!(s.recent_languages, ["json", "sql", "go", "python", "rust"]);
        let text = s.to_text_on(System::MacOs);
        assert!(
            text.contains(
                "[new-scratch]\nrecent = [\"json\", \"sql\", \"go\", \"python\", \"rust\"]"
            ),
            "{text}"
        );
        assert_eq!(MenuBarSettings::parse(&text).unwrap(), s);
        // A file edited by hand: what is not a language id, a repeat and the sixth are dropped; a list of another
        // kind is no list; the shortcuts are read all the same.
        let read = MenuBarSettings::parse(
            "[new-scratch]\nrecent = [\"go\", 3, \"Go Lang\", \"go\", \"a\", \"b\", \"c\", \"d\", \"e\"]\n",
        )
        .unwrap();
        assert_eq!(read.recent_languages, ["go", "a", "b", "c", "d"]);
        let read = MenuBarSettings::parse(
            "[new-scratch]\nrecent = \"go\"\n[shortcuts]\nopen-file = \"\"\n",
        )
        .unwrap();
        assert!(read.recent_languages.is_empty());
        assert_eq!(read.open_file, Shortcut::Off);
        // None chosen yet: no section.
        assert!(
            !MenuBarSettings::default()
                .to_text()
                .contains("new-scratch]")
        );
    }

    #[test]
    fn the_tray_icon_is_automatic_unless_the_file_names_a_style_this_system_offers() {
        assert_eq!(MenuBarSettings::default().tray_icon, TrayIconStyle::Auto);
        for (text, style) in [
            ("[tray]\nicon = \"white\"\n", TrayIconStyle::White),
            ("[tray]\nicon = \"Black\"\n", TrayIconStyle::Black),
            ("[tray]\nicon = \"color\"\n", TrayIconStyle::Colour),
            ("[tray]\nicon = \"auto\"\n", TrayIconStyle::Auto),
            ("[tray]\nicon = \"pink\"\n", TrayIconStyle::Auto),
            ("[tray]\nicon = 3\n", TrayIconStyle::Auto),
            ("", TrayIconStyle::Auto),
        ] {
            assert_eq!(
                MenuBarSettings::parse_on(LINUX, text).unwrap().tray_icon,
                style,
                "{text}"
            );
        }
        assert_eq!(TrayIconStyle::White.on(MAC), TrayIconStyle::Auto);
        assert_eq!(TrayIconStyle::Black.on(MAC), TrayIconStyle::Auto);
        assert_eq!(TrayIconStyle::Colour.on(MAC), TrayIconStyle::Colour);
        for system in PCS {
            for style in TrayIconStyle::ALL {
                assert_eq!(style.on(system), style);
            }
        }
    }

    #[test]
    fn what_a_later_version_wrote_stays_in_the_file() {
        let file = "top = 1\n\n[shortcuts]\nopen-file = \"\"\nfind = \"Ctrl+F\"\n\n[tray]\nicon = \"pink\"\n\n\
                    [windows.open]\nwidth = 3\n";
        let mut s = MenuBarSettings::parse_on(LINUX, file).unwrap();
        assert_eq!(
            (&s.open_file, s.tray_icon),
            (&Shortcut::Off, TrayIconStyle::Auto)
        );
        s.remember_language("go");
        let text = s.to_text_on(LINUX);
        assert!(text.starts_with("# The DevTab.Dev menu bar"), "{text}");
        let written: toml::Table = toml::from_str(&text).unwrap();
        let mut want: toml::Table = toml::from_str(file).unwrap();
        want.insert("new-scratch".into(), toml::toml! { recent = ["go"] }.into());
        assert_eq!(written, want);
        assert_eq!(MenuBarSettings::parse_on(LINUX, &text).unwrap(), s);
        // The person chose an icon this version has.
        s.tray_icon = TrayIconStyle::White;
        let read = MenuBarSettings::parse_on(LINUX, &s.to_text_on(LINUX)).unwrap();
        assert_eq!(read.tray_icon, TrayIconStyle::White);
        assert!(!read.later.contains_key("tray"));
    }

    #[test]
    fn a_tray_icon_style_is_written_only_when_not_the_default_and_read_back() {
        let mut s = MenuBarSettings::default();
        assert!(!s.to_text_on(WINDOWS).contains("[tray]"));
        for style in TrayIconStyle::ALL {
            s.tray_icon = style;
            let text = s.to_text_on(WINDOWS);
            assert_eq!(text.contains("[tray]"), style != TrayIconStyle::Auto);
            assert_eq!(MenuBarSettings::parse_on(WINDOWS, &text).unwrap(), s);
            assert_eq!(TrayIconStyle::parse(style.key()), Some(style));
        }
    }
}
