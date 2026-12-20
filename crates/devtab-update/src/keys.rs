//! The public keys a release statement may be signed by (spec §2.3).
//!
//! Two at once from the first release that carries them: the working key and a backup (or the next one), so that a
//! key can be replaced without losing an installation. A key's id is the first 8 bytes of the sha256 of its raw 32
//! bytes, as 16 lowercase hex digits.
//!
//! The table below is the program's; the same keys are committed as PEM under `crates/devtab-update/keys/`
//! (`<role>-<id>.pem`), which is what the release workflow verifies a served statement with, through OpenSSL — an
//! implementation apart from this one. `the_compiled_in_keys_are_the_committed_ones` holds the two equal. The owner
//! makes the pair; no private key is ever in this repository.
//!
//! **Until then the table is empty, and a build with an empty table does not check for updates**:
//! [`crate::Updater`] refuses with [`crate::Refusal::NoKeys`] before any request. It never believes anything instead.
//!
//! Rotation takes one release ahead: release N carries the next key beside the current one, N+1 signs with the next,
//! N+2 drops the old.

use std::fmt;

use sha2::{Digest as _, Sha256};

// BEGIN KEYS — each entry is (role, key id, the raw 32-byte public key in lowercase hex), and keys/<role>-<id>.pem is
// the same key as PEM. Roles: working, next, backup.
const COMPILED: &[(&str, &str, &str)] = &[
    (
        "working",
        "5b8d8c94efa6f5b3",
        "9e9ffe6df4ae615185359231bbb43791a81fd557c322a9cacfe226b2c2cb7a36",
    ),
    (
        "backup",
        "61f576be6c4a834f",
        "0aa325ae6ab7ab5c80ecc6d68c9cbef0ebaedf1ed5de0bce2bea5ae32784ed4c",
    ),
];
// END KEYS

/// The DER prefix of an Ed25519 `SubjectPublicKeyInfo` (RFC 8410): what `openssl pkey -pubout` writes before the 32
/// bytes of the key.
const SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

/// The first 8 bytes of the sha256 of a raw public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyId([u8; 8]);

impl KeyId {
    /// The id of `raw`.
    pub fn of(raw: &[u8; 32]) -> KeyId {
        let digest = Sha256::digest(raw);
        let mut id = [0; 8];
        id.copy_from_slice(&digest[..8]);
        KeyId(id)
    }

    /// 16 lowercase hex digits, and nothing else.
    pub fn parse(text: &str) -> Option<KeyId> {
        crate::unhex::<8>(text).map(KeyId)
    }
}

impl fmt::Display for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&crate::hex(&self.0))
    }
}

/// An Ed25519 public key and its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    id: KeyId,
    raw: [u8; 32],
}

/// A PEM that is not one Ed25519 public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAKey;

impl fmt::Display for NotAKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not an Ed25519 public key in PEM")
    }
}

impl std::error::Error for NotAKey {}

impl PublicKey {
    /// The key whose raw bytes are `raw`.
    pub fn new(raw: [u8; 32]) -> PublicKey {
        PublicKey {
            id: KeyId::of(&raw),
            raw,
        }
    }

    /// The key in `-----BEGIN PUBLIC KEY-----`, as OpenSSL writes it.
    pub fn from_pem(pem: &str) -> Result<PublicKey, NotAKey> {
        let body: String = pem
            .lines()
            .map(str::trim)
            .skip_while(|line| *line != "-----BEGIN PUBLIC KEY-----")
            .skip(1)
            .take_while(|line| *line != "-----END PUBLIC KEY-----")
            .collect();
        let der = devtab_companion_api::base64::decode(&body).ok_or(NotAKey)?;
        let raw = der.strip_prefix(&SPKI_PREFIX[..]).ok_or(NotAKey)?;
        Ok(PublicKey::new(raw.try_into().map_err(|_| NotAKey)?))
    }

    /// The raw 32 bytes in lowercase hex: the form a line of the table carries.
    pub fn from_hex(text: &str) -> Option<PublicKey> {
        crate::unhex::<32>(text).map(PublicKey::new)
    }

    /// The key as OpenSSL writes it.
    pub fn to_pem(&self) -> String {
        let mut der = SPKI_PREFIX.to_vec();
        der.extend_from_slice(&self.raw);
        format!(
            "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
            devtab_companion_api::base64::encode(&der)
        )
    }

    pub fn id(&self) -> KeyId {
        self.id
    }

    pub fn raw(&self) -> &[u8; 32] {
        &self.raw
    }
}

/// The variable of a debug build's test key ([`Keyring::chosen`]).
pub const TEST_KEY_VARIABLE: &str = "DEVTAB_UPDATE_TEST_KEY";

/// The keys a signature may be by. Nothing else is ever trusted, and an id not here is refused: there is no "first
/// key" to fall back to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keyring {
    keys: Vec<PublicKey>,
}

impl Keyring {
    /// The keys compiled into this program: none until the owner has made the pair.
    pub fn compiled() -> Keyring {
        Keyring::of(COMPILED.iter().filter_map(|(_, id, raw)| {
            let key = PublicKey::from_hex(raw)?;
            // The test below keeps a key that does not match its id from shipping; such a key is not trusted even so.
            (Some(key.id()) == KeyId::parse(id)).then_some(key)
        }))
    }

    /// The keys this program trusts: the compiled ones; in a debug build, the one public key `test_key` names
    /// instead (`DEVTAB_UPDATE_TEST_KEY`, 64 hex), for the tests that run the real programs against a loopback
    /// stand-in signed by a key made for the run. A release build never reads it.
    pub fn chosen(test_key: Option<&str>) -> Keyring {
        Keyring::chosen_in(test_key, cfg!(debug_assertions))
    }

    pub(crate) fn chosen_in(test_key: Option<&str>, debug: bool) -> Keyring {
        match test_key.map(str::trim).and_then(PublicKey::from_hex) {
            Some(key) if debug => Keyring::of([key]),
            _ => Keyring::compiled(),
        }
    }

    /// Exactly these keys.
    pub fn of(keys: impl IntoIterator<Item = PublicKey>) -> Keyring {
        let mut ring = Keyring::default();
        for key in keys {
            if ring.get(key.id).is_none() {
                ring.keys.push(key);
            }
        }
        ring
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// The key with id `id`, if this ring holds it.
    pub fn get(&self, id: KeyId) -> Option<&PublicKey> {
        self.keys.iter().find(|key| key.id == id)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;
    use crate::statement::{Signature, verify};
    use crate::testing::Signer;

    /// Every `keys/<role>-<id>.pem` committed, as `(role, id, raw hex)`; none while the folder is not there.
    fn committed() -> BTreeSet<(String, String, String)> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("keys");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return BTreeSet::new();
        };
        let mut found = BTreeSet::new();
        for entry in entries {
            let path = entry.expect("a directory entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("pem") {
                continue;
            }
            let stem = path.file_stem().and_then(|s| s.to_str()).expect("a name");
            let (role, id) = stem.split_once('-').expect("<role>-<id>.pem");
            let key = PublicKey::from_pem(&std::fs::read_to_string(&path).expect("readable"))
                .expect("an Ed25519 public key");
            assert_eq!(
                key.id().to_string(),
                id,
                "{} is named for another key",
                path.display()
            );
            found.insert((role.to_owned(), id.to_owned(), crate::hex(key.raw())));
        }
        found
    }

    /// The table this program trusts and the PEM files the release workflow verifies with are one set of keys. Red by
    /// editing one byte of either.
    #[test]
    fn the_compiled_in_keys_are_the_committed_ones() {
        let table: BTreeSet<(String, String, String)> = COMPILED
            .iter()
            .map(|(role, id, raw)| ((*role).to_owned(), (*id).to_owned(), (*raw).to_owned()))
            .collect();
        assert_eq!(table, committed());
        for (role, id, raw) in COMPILED {
            assert!(["working", "next", "backup"].contains(role), "role {role}");
            let key = PublicKey::from_hex(raw).expect("32 bytes of hex");
            assert_eq!(key.id().to_string(), *id, "the id of {raw}");
        }
        assert_eq!(Keyring::compiled().len(), COMPILED.len());
    }

    /// Ids come from the table and nowhere else.
    #[test]
    fn an_unknown_key_id_is_refused() {
        let first = PublicKey::new([1; 32]);
        let ring = Keyring::of([first.clone(), first.clone()]);
        assert_eq!(ring.len(), 1);
        assert_eq!(ring.get(first.id()), Some(&first));
        assert_eq!(ring.get(PublicKey::new([2; 32]).id()), None);
        assert_eq!(Keyring::default().get(first.id()), None);
        assert!(Keyring::default().is_empty());
    }

    /// Two keys at once, the working one and the next: a statement signed by either verifies, so that a release can
    /// move to the next key without losing an installation.
    #[test]
    fn two_keys_at_once_verify_each_their_own() {
        let working = Signer::new();
        let next = Signer::new();
        let ring = Keyring::of([working.public(), next.public()]);
        assert_eq!(ring.len(), 2);
        let text = "devtab-companion-update 1\n";
        for signer in [&working, &next] {
            let sig = Signature::parse(&signer.sign_text(text)).unwrap();
            assert_eq!(verify(text, &sig, &ring), Ok(signer.id()));
        }
        let dropped = Keyring::of([next.public()]);
        let sig = Signature::parse(&working.sign_text(text)).unwrap();
        assert_eq!(
            verify(text, &sig, &dropped),
            Err(crate::Rejected::UnknownKey(working.id()))
        );
    }

    #[test]
    fn a_key_round_trips_through_pem_as_openssl_writes_it() {
        // `openssl pkey -pubout` of the public key of RFC 8032's first test vector.
        let pem = "-----BEGIN PUBLIC KEY-----\n\
                   MCowBQYDK2VwAyEA11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=\n\
                   -----END PUBLIC KEY-----\n";
        let key = PublicKey::from_pem(pem).expect("parses");
        assert_eq!(
            crate::hex(key.raw()),
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
        );
        assert_eq!(key.to_pem(), pem);
        assert_eq!(PublicKey::from_hex(&crate::hex(key.raw())), Some(key));
        for bad in [
            "-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----",
            "",
            // An RSA or other key's DER: not the Ed25519 prefix.
            "-----BEGIN PUBLIC KEY-----\nMCowBQYDK2VuAyEA11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=\n-----END PUBLIC KEY-----",
        ] {
            assert_eq!(PublicKey::from_pem(bad), Err(NotAKey), "{bad}");
        }
        assert_eq!(
            KeyId::parse("0011223344556677").map(|id| id.to_string()),
            Some("0011223344556677".to_owned())
        );
        assert_eq!(KeyId::parse("0011223344556677aa"), None);
        assert_eq!(KeyId::parse("001122334455667G"), None);
        assert_eq!(KeyId::parse("00112233445566AA"), None);
    }

    /// A debug build may trust a key made for a test run instead of its own; a release build never does.
    #[test]
    fn only_a_debug_build_takes_a_test_key() {
        let signer = Signer::new();
        let hex = crate::hex(signer.public().raw());
        let debug = Keyring::chosen_in(Some(&hex), true);
        assert_eq!(debug.len(), 1);
        assert!(debug.get(signer.id()).is_some());
        assert_eq!(Keyring::chosen_in(Some(&hex), false), Keyring::compiled());
        assert_eq!(
            Keyring::chosen_in(Some("not a key"), true),
            Keyring::compiled()
        );
        assert_eq!(Keyring::chosen_in(None, true), Keyring::compiled());
    }
}
