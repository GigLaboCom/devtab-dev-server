//! The extension's ids in the browsers' stores ([`STORE_EXTENSION_IDS`]) and the development ids beside them: which
//! origins the Native Messaging host allows.

use crate::STORE_EXTENSION_IDS;
use crate::layout::extension_origin;

/// A debug build takes the ids from this variable (separated by commas; empty: none) instead of
/// [`STORE_EXTENSION_IDS`], for the tests that run the real programs. A release build never reads it.
pub const TEST_VAR: &str = "DEVTAB_TEST_STORE_IDS";

/// The ids of the extension in the browsers' stores.
pub fn ids() -> Vec<String> {
    if cfg!(debug_assertions)
        && let Ok(list) = std::env::var(TEST_VAR)
    {
        return list
            .split(',')
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
    }
    STORE_EXTENSION_IDS
        .iter()
        .map(|id| (*id).to_owned())
        .collect()
}

/// Whether `origin` is the one of an id in `store`.
pub fn is_store_origin(store: &[String], origin: &str) -> bool {
    store.iter().any(|id| extension_origin(id) == origin)
}

/// The origins the Native Messaging host allows: the stores' (`store`, [`ids`]) and beside them the development ones —
/// `given`, the one asked for now, or else those allowed already (`had`), so that neither kind removes the other.
/// With no store id only `given` counts: nothing when none is given, and the caller leaves the host as it is.
pub fn origins_to_allow(store: &[String], given: Option<&str>, had: &[String]) -> Vec<String> {
    let mut origins: Vec<String> = store.iter().map(|id| extension_origin(id)).collect();
    let dev: Vec<String> = match given {
        Some(origin) if !is_store_origin(store, origin) => vec![origin.to_owned()],
        _ if store.is_empty() => Vec::new(),
        _ => had.to_vec(),
    };
    for origin in dev {
        if !origins.contains(&origin) {
            origins.push(origin);
        }
    }
    origins
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::valid_extension_id;

    const CHROME: &str = "cccccccccccccccccccccccccccccccc";
    const EDGE: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    const DEV: &str = "chrome-extension://dddddddddddddddddddddddddddddddd/";
    const OTHER_DEV: &str = "chrome-extension://oooooooooooooooooooooooooooooooo/";

    fn store(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn origins(list: &[&str]) -> Vec<String> {
        list.iter().map(|o| (*o).to_owned()).collect()
    }

    #[test]
    fn each_id_of_a_store_is_an_extension_id_and_named_once() {
        for (n, id) in STORE_EXTENSION_IDS.iter().enumerate() {
            assert!(valid_extension_id(id), "{id}");
            assert!(!STORE_EXTENSION_IDS[..n].contains(id), "{id} twice");
        }
    }

    #[test]
    fn without_a_store_id_only_the_id_given_is_allowed() {
        let had = origins(&[DEV]);
        assert_eq!(
            origins_to_allow(&[], Some(OTHER_DEV), &had),
            origins(&[OTHER_DEV])
        );
        assert!(origins_to_allow(&[], None, &had).is_empty());
    }

    #[test]
    fn the_stores_ids_and_a_development_id_stand_beside_each_other() {
        let (chrome, edge) = (extension_origin(CHROME), extension_origin(EDGE));
        let one = store(&[CHROME]);
        let both = store(&[CHROME, EDGE]);
        assert_eq!(origins_to_allow(&one, None, &[]), origins(&[&chrome]));
        // The second store's id does not push out the first's.
        assert_eq!(
            origins_to_allow(&both, None, &origins(&[&chrome])),
            origins(&[&chrome, &edge])
        );
        // A development id allowed before (an older companion knew no other) stays when none is given…
        assert_eq!(
            origins_to_allow(&one, None, &origins(&[DEV])),
            origins(&[&chrome, DEV])
        );
        assert_eq!(
            origins_to_allow(&both, None, &origins(&[&chrome, DEV])),
            origins(&[&chrome, &edge, DEV])
        );
        // …and when the id given is a store's; one given joins the stores' and takes the place of the one before it.
        assert_eq!(
            origins_to_allow(&one, Some(&chrome), &origins(&[DEV])),
            origins(&[&chrome, DEV])
        );
        assert_eq!(
            origins_to_allow(&one, Some(OTHER_DEV), &origins(&[&chrome, DEV])),
            origins(&[&chrome, OTHER_DEV])
        );
    }
}
