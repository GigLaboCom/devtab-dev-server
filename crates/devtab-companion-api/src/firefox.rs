//! The extension in Firefox: its id, the shape of its pages' address, and where Firefox reads the manifests of
//! Native Messaging hosts. What Chromium browsers have beside it: [`crate::STORE_EXTENSION_IDS`],
//! [`crate::layout::extension_origin`], `platform::BROWSERS`.
//!
//! Firefox differs in three ways. An extension is named by the id its manifest gives (`browser_specific_settings.gecko.id`),
//! the same in every browser profile, and a host's manifest lists such ids as `allowed_extensions`. The host gets two
//! arguments, the path of its manifest and that id, where Chrome passes the extension's origin. And the extension's
//! pages have an address of their own in every browser profile, `moz-extension://<uuid>/`, which only the extension
//! knows: a page says it in `hello.address`.

use crate::NATIVE_HOST_NAME;
use crate::layout::Layout;
use crate::platform::{FIREFOX_DATA_IN_HOME, FIREFOX_HOSTS_IN_HOME};
use std::path::{Path, PathBuf};

/// The extension's id in Firefox. This is the one place: the manifest `devtab init` writes for Firefox, the callers
/// the relay lets in and the pages an opening is given to all follow it. It is in no file of the state folder as an
/// allowed one: `host.toml` says only that the manifest was written.
pub const EXTENSION_ID: &str = "extension@devtab.dev";

/// Whether `address` is the address of an extension's pages in Firefox, exactly `moz-extension://<uuid>/`: 32
/// lowercase hexadecimal digits in groups of 8, 4, 4, 4 and 12. Nothing of another shape is kept or given to Firefox.
pub fn valid_address(address: &str) -> bool {
    let Some(uuid) = address
        .strip_prefix("moz-extension://")
        .and_then(|rest| rest.strip_suffix('/'))
    else {
        return false;
    };
    uuid.len() == 36
        && uuid.bytes().enumerate().all(|(at, b)| match at {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// Firefox's folder of profiles in the home folder `home`, the first that exists: Firefox was started by this person.
/// Nothing in it is read.
pub fn data_folder(home: &Path) -> Option<PathBuf> {
    FIREFOX_DATA_IN_HOME
        .iter()
        .map(|dir| home.join(dir))
        .find(|dir| dir.is_dir())
}

/// Whether this person started a Firefox from a Snap (Linux): the system asks them before it starts the relay for it.
/// It may be there beside another Firefox.
pub fn from_snap(home: &Path) -> bool {
    FIREFOX_DATA_IN_HOME
        .iter()
        .any(|dir| dir.starts_with("snap/") && home.join(dir).is_dir())
}

/// The file of the manifest for Firefox: on macOS and Linux in the folder Firefox reads, beside its folder of
/// profiles; on Windows in the state folder, named to Firefox by a registry key
/// (`platform::FIREFOX_HOSTS_IN_REGISTRY`). Its name is the same as in every browser.
pub fn manifest_file(layout: &Layout) -> PathBuf {
    let folder = if cfg!(windows) {
        layout.root.join(FIREFOX_HOSTS_IN_HOME)
    } else {
        layout.home.join(FIREFOX_HOSTS_IN_HOME)
    };
    folder.join(format!("{NATIVE_HOST_NAME}.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: &str = "moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/";

    #[test]
    fn an_address_is_a_uuid_in_lowercase_and_nothing_more() {
        assert!(valid_address(ADDRESS));
        for bad in [
            "",
            "moz-extension://",
            "moz-extension:///",
            // No end, a page, a query, another case, another scheme, another separator, a shorter group.
            "moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b",
            "moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/src/app/index.html",
            "moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/?/",
            "moz-extension://0F8E7D6C-5b4a-4938-8271-605f4e3d2c1b/",
            "chrome-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/",
            "moz-extension://0f8e7d6c05b4a-4938-8271-605f4e3d2c1b/",
            "moz-extension://0f8e7d6-5b4a-4938-8271-605f4e3d2c1b/",
            "moz-extension://{0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b}/",
            " moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/",
            "-moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/",
            "moz-extension://0f8e7d6c-5b4a-4938-8271-605f4e3d2c1b/\n",
            "https://example.com/",
        ] {
            assert!(!valid_address(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_id_has_a_shape_firefox_takes_and_is_no_chromium_id() {
        // The form of an address of mail, as Firefox asks of an id that is not a UUID.
        let (name, host) = EXTENSION_ID.split_once('@').unwrap();
        for part in [name, host] {
            assert!(
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)),
                "{EXTENSION_ID}"
            );
        }
        assert!(!crate::layout::valid_extension_id(EXTENSION_ID));
    }

    #[test]
    fn the_manifest_is_where_firefox_reads_it_and_the_profiles_folder_shows_firefox() {
        let home = std::env::temp_dir().join(format!("devtab-firefox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let layout = Layout::for_home(&home);
        let file = manifest_file(&layout);
        #[cfg(target_os = "macos")]
        assert_eq!(
            file,
            home.join(
                "Library/Application Support/Mozilla/NativeMessagingHosts/dev.devtab.companion.json"
            )
        );
        #[cfg(target_os = "linux")]
        assert_eq!(
            file,
            home.join(".mozilla/native-messaging-hosts/dev.devtab.companion.json")
        );
        #[cfg(target_os = "windows")]
        assert_eq!(
            file,
            layout
                .root
                .join(r"NativeMessagingHosts\firefox\dev.devtab.companion.json")
        );
        // Not in a Chromium browser's place, and Firefox is there by its folder of profiles only: the folder of the
        // manifests, which `devtab init` makes, says nothing.
        assert_eq!(data_folder(&home), None);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        assert_eq!(data_folder(&home), None);
        for dir in FIREFOX_DATA_IN_HOME.iter().rev() {
            std::fs::create_dir_all(home.join(dir)).unwrap();
            assert_eq!(data_folder(&home), Some(home.join(dir)));
            // The Snap's own folders come last, so they are the first ones here.
            assert_eq!(from_snap(&home), cfg!(target_os = "linux"), "{dir}");
        }
        std::fs::remove_dir_all(&home).unwrap();
    }
}
