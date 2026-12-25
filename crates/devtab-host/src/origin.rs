//! Who started the relay (a second check after the browser's own of `allowed_origins` or `allowed_extensions`, a
//! guard, not authentication).

use devtab_companion_api::layout::{HostConfig, Layout};
use devtab_companion_api::{NATIVE_HOST_NAME, firefox};
use std::path::Path;

/// The extension that asked for the relay, as the browser's arguments name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller<'a> {
    /// A Chromium browser passes the extension's origin, `chrome-extension://<id>/`.
    Origin(&'a str),
    /// Firefox passes the path of the manifest it read and the extension's id.
    Firefox { manifest: &'a str, id: &'a str },
}

impl<'a> Caller<'a> {
    /// What the relay tells the supervisor: the origin, or the id in Firefox (an extension's origin there differs in
    /// every browser profile, and Firefox does not pass it).
    pub fn name(self) -> &'a str {
        match self {
            Caller::Origin(origin) => origin,
            Caller::Firefox { id, .. } => id,
        }
    }
}

/// The caller the arguments name: the `chrome-extension://…/` one anywhere among them (Chrome adds others, such as
/// `--parent-window=` on Windows), or Firefox's two, exactly — the path of a manifest named after the companion's
/// host, then the id.
pub fn from_args(args: &[String]) -> Option<Caller<'_>> {
    if let Some(origin) = args.iter().find(|a| a.starts_with("chrome-extension://")) {
        return Some(Caller::Origin(origin));
    }
    let [manifest, id] = args else {
        return None;
    };
    let ours = Path::new(manifest)
        .file_name()
        .is_some_and(|name| name == format!("{NATIVE_HOST_NAME}.json").as_str());
    ours.then_some(Caller::Firefox { manifest, id })
}

/// What `devtab install-host` registered (`host.toml`): nothing when the file is missing or cannot be read.
pub fn registered(layout: &Layout) -> HostConfig {
    std::fs::read_to_string(layout.host_config())
        .ok()
        .and_then(|t| toml::from_str::<HostConfig>(&t).ok())
        .unwrap_or_default()
}

/// Whether the caller is exactly an allowed one (no prefixes, no patterns): a Chromium browser's origin is one of
/// those `host.toml` allows; in Firefox the id is the extension's, and the manifest is one `devtab install-host` wrote
/// — so that nothing is let in before the person registered Firefox, nor after they took it back.
pub fn is_allowed(caller: Option<Caller<'_>>, host: &HostConfig) -> bool {
    match caller {
        None => false,
        Some(Caller::Origin(origin)) => host.allowed_origins.iter().any(|a| a == origin),
        Some(Caller::Firefox { manifest, id }) => {
            id == firefox::EXTENSION_ID
                && host
                    .manifests
                    .iter()
                    .any(|written| same_file(written, Path::new(manifest)))
        }
    }
}

/// Whether two paths name one file: the same path, or the same once symlinks are followed (a home folder reached
/// through one).
fn same_file(a: &Path, b: &Path) -> bool {
    use devtab_companion_api::platform::canonicalize;
    a == b || matches!((canonicalize(a), canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| (*a).to_owned()).collect()
    }

    /// The path of a manifest on this system (it need not exist: the same path is the same file).
    fn manifest() -> String {
        let folder = if cfg!(windows) { r"C:\h\m" } else { "/h/m" };
        Path::new(folder)
            .join(format!("{NATIVE_HOST_NAME}.json"))
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn the_origin_must_match_exactly() {
        let host = HostConfig {
            allowed_origins: vec![ORIGIN.to_owned()],
            ..HostConfig::default()
        };
        assert!(is_allowed(from_args(&args(&[ORIGIN])), &host));
        for bad in [
            "chrome-extension://abcdefghijklmnopabcdefghijklmnoq/",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/x",
        ] {
            assert!(!is_allowed(from_args(&args(&[bad])), &host), "{bad}");
        }
        assert!(!is_allowed(None, &host));
        assert!(!is_allowed(
            from_args(&args(&[ORIGIN])),
            &HostConfig::default()
        ));
        assert_eq!(
            from_args(&args(&["--parent-window=0", "chrome-extension://x/"])),
            Some(Caller::Origin("chrome-extension://x/"))
        );
    }

    #[test]
    fn firefox_is_let_in_with_its_id_and_a_manifest_that_was_written() {
        let written = manifest();
        let host = HostConfig {
            allowed_origins: vec![ORIGIN.to_owned()],
            manifests: vec![written.clone().into()],
            ..HostConfig::default()
        };
        let call = args(&[&written, firefox::EXTENSION_ID]);
        let caller = from_args(&call);
        assert_eq!(caller.unwrap().name(), firefox::EXTENSION_ID);
        assert!(is_allowed(caller, &host));
        // Another id, a part of it, more than it, another case of it, the id of a Chromium browser.
        let ours = firefox::EXTENSION_ID;
        for id in [
            "other@example.com",
            &ours[1..],
            &format!("{ours}.example"),
            &ours.to_uppercase(),
            "abcdefghijklmnopabcdefghijklmnop",
            "",
        ] {
            assert!(
                !is_allowed(from_args(&args(&[&written, id])), &host),
                "{id}"
            );
        }
        // A manifest nobody registered: none written, or another folder's.
        assert!(!is_allowed(caller, &HostConfig::default()));
        let other = if cfg!(windows) {
            r"C:\x\dev.devtab.companion.json"
        } else {
            "/x/dev.devtab.companion.json"
        };
        assert!(!is_allowed(
            from_args(&args(&[other, firefox::EXTENSION_ID])),
            &host
        ));
        // Not Firefox's two arguments: one is missing, one is more, they are the other way round, the file is not the
        // companion's host.
        for not_ours in [
            args(&[&written]),
            args(&[firefox::EXTENSION_ID]),
            args(&[&written, firefox::EXTENSION_ID, "x"]),
            args(&[firefox::EXTENSION_ID, &written]),
            args(&["/h/m/other.json", firefox::EXTENSION_ID]),
            args(&[]),
        ] {
            assert_eq!(from_args(&not_ours), None, "{not_ours:?}");
        }
        // The id is no origin: `host.toml` allowing it does not let a Chromium browser's argument in.
        assert!(!is_allowed(
            Some(Caller::Origin(firefox::EXTENSION_ID)),
            &host
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_home_folder_reached_through_a_symlink_names_the_same_manifest() {
        let dir = std::env::temp_dir().join(format!("devtab-host-origin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        let name = format!("{NATIVE_HOST_NAME}.json");
        std::fs::write(dir.join("real").join(&name), "{}").unwrap();
        let host = HostConfig {
            manifests: vec![dir.join("link").join(&name)],
            ..HostConfig::default()
        };
        let real = dir.join("real").join(&name).to_string_lossy().into_owned();
        assert!(is_allowed(
            from_args(&args(&[&real, firefox::EXTENSION_ID])),
            &host
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
