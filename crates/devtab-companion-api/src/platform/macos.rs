//! macOS: the state in `~/Library/Application Support`, a launchd agent in `~/Library/LaunchAgents`, browsers'
//! Native Messaging hosts in their profile folders under `~/Library/Application Support`.

/// The companion's state folder, relative to the home folder.
pub const STATE_IN_HOME: &str = "Library/Application Support/DevTab.Dev";
/// Where the supervisor's agent file goes, relative to the home folder.
pub const AGENT_DIR_IN_HOME: &str = "Library/LaunchAgents";
/// The program that loads the agent and asks it to start the supervisor.
pub const SERVICE_MANAGER: &str = "/bin/launchctl";
/// The folder holding the browsers' profile folders, relative to the home folder.
pub const BROWSER_PROFILES_IN_HOME: &str = "Library/Application Support";
/// Browsers and their profile folders inside [`BROWSER_PROFILES_IN_HOME`].
pub const BROWSERS: &[(&str, &str)] = &[
    ("Google Chrome", "Google/Chrome"),
    ("Google Chrome Beta", "Google/Chrome Beta"),
    ("Google Chrome Canary", "Google/Chrome Canary"),
    ("Chromium", "Chromium"),
    ("Brave", "BraveSoftware/Brave-Browser"),
    ("Microsoft Edge", "Microsoft Edge"),
];
/// Browsers in a sandbox that cannot start a Native Messaging host (Linux: Snap, Flatpak): none here.
pub const SANDBOXED_BROWSERS: &[(&str, &str)] = &[];
/// The folder inside a browser's profile folder that holds host manifests.
pub const NATIVE_HOSTS_DIR: &str = "NativeMessagingHosts";
/// Firefox's folders of profiles, relative to the home folder: Firefox counts as installed for this person when one
/// exists. Not one of [`BROWSERS`]: Firefox reads the manifests elsewhere and in a form of its own.
pub const FIREFOX_DATA_IN_HOME: &[&str] = &["Library/Application Support/Firefox"];
/// The folder Firefox reads a person's host manifests from, relative to the home folder.
pub const FIREFOX_HOSTS_IN_HOME: &str = "Library/Application Support/Mozilla/NativeMessagingHosts";
/// The menu bar program inside its application bundle, relative to the folder of the companion's binaries (the
/// state folder's `bin/`, or the build's `target/<profile>/`): the bundle gives its notifications a name and an icon.
pub const MENU_BAR_IN_BIN: &str =
    "helpers.noindex/DevTab.Dev Companion.app/Contents/MacOS/devtab-menubar";
/// Where the menu bar program's icon is, as the person reads it.
pub const MENU_BAR_PLACE: &str = "menu bar";

/// Folders the system guards from a program in the background (macOS's privacy controls, TCC): the first use of a
/// file inside them by the supervisor, a launchd agent, asks the person to allow it, or is refused until allowed in
/// System Settings, Privacy & Security, Files and Folders. Relative to the home folder, with how to name each.
/// `devtab scratch dir` warns when the scratches' folder is inside one.
pub const SYSTEM_GUARDED_IN_HOME: &[(&str, &str)] = &[
    ("Desktop", "the Desktop folder"),
    ("Documents", "the Documents folder"),
    ("Downloads", "the Downloads folder"),
    ("Library/Mobile Documents", "iCloud Drive"),
    (
        "Library/CloudStorage",
        "a cloud storage folder (File Provider)",
    ),
];
/// Absolute folders the system guards the same way: other volumes (removable and network ones).
pub const SYSTEM_GUARDED: &[(&str, &str)] =
    &[("/Volumes", "another volume (removable or network)")];

/// The bundle identifier of a browser's application: what a helper the person just started (the "Open With"
/// helper, the menu bar program after its window to choose a file) yields its activation to, so that the browser
/// can come in front.
pub fn browser_bundle_id(kind: crate::admin::BrowserKind) -> &'static str {
    use crate::admin::BrowserKind;
    match kind {
        BrowserKind::Chrome => "com.google.Chrome",
        BrowserKind::Edge => "com.microsoft.edgemac",
        BrowserKind::Brave => "com.brave.Browser",
        BrowserKind::Vivaldi => "com.vivaldi.Vivaldi",
        BrowserKind::Chromium => "org.chromium.Chromium",
        BrowserKind::Firefox => "org.mozilla.firefox",
    }
}

/// The service manager as the person reads it, and its program's name.
pub const SERVICE_MANAGER_NAME: &str = "launchd";
pub const SERVICE_TOOL: &str = "launchctl";
/// What the service manager calls the supervisor's registration.
pub const AGENT_KIND: &str = "launchd agent";
/// The file name of an agent `label`, inside [`AGENT_DIR_IN_HOME`].
pub fn agent_file_name(label: &str) -> String {
    format!("{label}.plist")
}

/// The commands (arguments of [`SERVICE_MANAGER`]) for `action` on the agent `label` of the user `uid` whose agent
/// file is `file`, in order.
pub fn service_commands(
    action: super::ServiceAction,
    label: &str,
    uid: u32,
    file: &str,
) -> Vec<Vec<String>> {
    use super::ServiceAction as A;
    let target = format!("gui/{uid}/{label}");
    vec![match action {
        A::Loaded => vec!["print".into(), target],
        A::Load => vec!["bootstrap".into(), format!("gui/{uid}"), file.into()],
        A::Start => vec!["kickstart".into(), target],
        A::Restart => vec!["kickstart".into(), "-k".into(), target],
        A::Unload => vec!["bootout".into(), target],
    }]
}

/// The commands to run after an agent's file was written while the agent is loaded: none, launchd reads the file only
/// when the agent is loaded (`bootstrap`).
pub fn reload_commands() -> Vec<Vec<String>> {
    Vec::new()
}

/// Who keeps a browser's data folder closed to the companion, as a sentence names it at its start.
pub const DATA_CLOSED_BY: &str = "macOS";

/// The file manager and its menu of "Open With", as the companion's sentences name them.
pub const FILE_MANAGER: &str = "Finder";
pub const OPEN_WITH_MENU: &str = "Finder's Open With";

/// How many bytes of a program [`program_build`] reads: a Mach-O program's header and load commands come first and
/// are a few kilobytes.
pub const PROGRAM_HEAD: u64 = 256 * 1024;

/// The build of a program from its first bytes `head` (at most [`PROGRAM_HEAD`]): the UUID of a 64-bit Mach-O
/// program (`LC_UUID`), which the linker derives from the program's content, so the same build gives the same UUID
/// and another build another one, as `dwarfdump --uuid` shows it; `None` when `head` is not such a program (a
/// universal one included) or names no UUID.
pub fn program_build(head: &[u8]) -> Option<String> {
    use std::fmt::Write as _;
    const MH_MAGIC_64: u32 = 0xfeed_facf;
    const LC_UUID: u32 = 0x1b;
    const HEADER: usize = 32;
    let word = |at: usize| -> Option<u32> {
        let bytes = head.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    if word(0)? != MH_MAGIC_64 {
        return None;
    }
    let mut at = HEADER;
    for _ in 0..word(16)? {
        let size = usize::try_from(word(at.checked_add(4)?)?).ok()?;
        if word(at)? == LC_UUID {
            let uuid = head.get(at.checked_add(8)?..at.checked_add(24)?)?;
            let mut text = String::with_capacity(36);
            for (i, b) in uuid.iter().enumerate() {
                if matches!(i, 4 | 6 | 8 | 10) {
                    text.push('-');
                }
                let _ = write!(text, "{b:02X}");
            }
            return Some(text);
        }
        if size < 8 {
            return None;
        }
        at = at.checked_add(size)?;
    }
    None
}

#[cfg(test)]
mod build_tests {
    use super::program_build;

    /// A 64-bit Mach-O header with the load commands `commands` (command, its bytes after the first eight).
    fn program(commands: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(0xfeed_facf_u32.to_le_bytes());
        out.extend([0; 12]);
        out.extend(u32::try_from(commands.len()).unwrap().to_le_bytes());
        out.extend([0; 12]);
        for (cmd, body) in commands {
            out.extend(cmd.to_le_bytes());
            out.extend(u32::try_from(body.len() + 8).unwrap().to_le_bytes());
            out.extend(body);
        }
        out
    }

    #[test]
    fn the_build_is_the_uuid_the_linker_wrote_after_other_commands() {
        let uuid: Vec<u8> = (1..=16).collect();
        let head = program(&[(0x19, vec![0; 64]), (0x1b, uuid)]);
        assert_eq!(
            program_build(&head).as_deref(),
            Some("01020304-0506-0708-090A-0B0C0D0E0F10")
        );
    }

    #[test]
    fn no_build_without_a_uuid_or_for_what_is_not_a_thin_64_bit_program() {
        assert_eq!(program_build(&program(&[(0x19, vec![0; 64])])), None);
        assert_eq!(program_build(b"#!/bin/sh\necho\n"), None);
        assert_eq!(program_build(&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2]), None);
        assert_eq!(program_build(&[]), None);
        // A command claiming fewer bytes than its own header, and one running past the bytes read.
        let mut short = program(&[(0x19, vec![0; 8]), (0x1b, vec![7; 16])]);
        short[36..40].copy_from_slice(&4_u32.to_le_bytes());
        assert_eq!(program_build(&short), None);
        let cut = program(&[(0x1b, vec![7; 16])]);
        assert_eq!(program_build(&cut[..cut.len() - 1]), None);
    }

    #[test]
    fn this_test_program_has_a_build() {
        let head = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let head = &head[..head.len().min(256 * 1024)];
        assert!(program_build(head).is_some_and(|b| b.len() == 36));
    }
}
