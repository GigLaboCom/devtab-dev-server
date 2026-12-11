//! The release statement and its Ed25519 signature (spec §2.1).
//!
//! A signature over a whole manifest is impossible: the release service assembles that document on every read. What
//! is signed is one short statement per archive, eight lines that bind everything this program acts on:
//!
//! ```text
//! devtab-companion-update 1
//! channel stable
//! version 0.2.0
//! platform macos-aarch64
//! format tar.gz
//! file devtab-0.2.0-macos-arm64.tar.gz
//! size 41234567
//! sha256 <64 lowercase hex digits>
//! ```
//!
//! UTF-8, these eight lines in this order, one space after the name, each line ending in `\n` (the last one too), no
//! other white space, no empty line. Those bytes are what is signed. From the release service the program builds the
//! statement from the manifest's fields ([`Statement::text`]); from GitHub it reads the eight lines of the `.update`
//! file and holds them to the one form ([`Statement::parse`]: they must be exactly what [`Statement::text`] would
//! write). A field changed is a different text, and the signature no longer holds.
//!
//! `tests/fixtures/update/statement.txt` with its test below holds the form; the release's shell script that writes a
//! statement is held to the same file.

use ring::signature::{ED25519, UnparsedPublicKey};

use crate::keys::{KeyId, Keyring};
use crate::{Rejected, Version};

/// The first line: what the statement is, and the version of its format.
pub const HEADER: &str = "devtab-companion-update 1";

/// What a signature starts with: the companion's own form of `sig`.
pub const SIG_PREFIX: &str = "dtc1";

/// The seven lines after the header, in their order.
const NAMES: [&str; 7] = [
    "channel", "version", "platform", "format", "file", "size", "sha256",
];

/// One archive's statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub channel: String,
    pub version: String,
    pub platform: String,
    pub format: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

/// Why a statement cannot be made, or read: the archive carrying it is refused, rather than a statement written that
/// two archives could share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Malformed {
    /// The first line is not [`HEADER`]: another format, or another product's.
    Header,
    /// Not the eight lines of the one form: a line missing, added or out of order, a name misspelt, a space too many,
    /// no `\n` at the end, a size not written as plain decimal digits.
    Form,
    /// Empty, or carrying white space, a control character or anything outside printable ASCII.
    Token(&'static str),
    /// Not a plain base name: empty, `.` or `..`, a `/` or `\`, white space or a control character.
    File,
    /// Not a semantic version.
    Version,
    /// Not 64 lowercase hex digits.
    Sha256,
}

impl std::fmt::Display for Malformed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Malformed::Header => write!(f, "the first line is not {HEADER}"),
            Malformed::Form => f.write_str("not the eight lines of the statement's form"),
            Malformed::Token(name) => {
                write!(f, "the {name} field is empty or not one printable word")
            }
            Malformed::File => f.write_str("the file is not a plain base name"),
            Malformed::Version => f.write_str("the version is not a semantic version"),
            Malformed::Sha256 => f.write_str("the sha256 is not 64 lowercase hex digits"),
        }
    }
}

impl Statement {
    /// The statement's exact bytes, or the field that cannot be stated.
    pub fn text(&self) -> Result<String, Malformed> {
        token("channel", &self.channel)?;
        token("version", &self.version)?;
        token("platform", &self.platform)?;
        token("format", &self.format)?;
        Version::parse(&self.version).map_err(|_| Malformed::Version)?;
        if !is_base_name(&self.file) {
            return Err(Malformed::File);
        }
        if crate::unhex::<32>(&self.sha256).is_none() {
            return Err(Malformed::Sha256);
        }
        Ok(format!(
            "{HEADER}\nchannel {}\nversion {}\nplatform {}\nformat {}\nfile {}\nsize {}\nsha256 {}\n",
            self.channel,
            self.version,
            self.platform,
            self.format,
            self.file,
            self.size,
            self.sha256,
        ))
    }

    /// Read a statement's eight lines: exactly the bytes [`Statement::text`] writes for it, or a refusal.
    pub fn parse(text: &str) -> Result<Statement, Malformed> {
        let mut lines = text.split_inclusive('\n');
        let header = lines.next().unwrap_or_default();
        if header.strip_suffix('\n').unwrap_or(header) != HEADER {
            return Err(Malformed::Header);
        }
        let mut values = [""; 7];
        for (value, name) in values.iter_mut().zip(NAMES) {
            *value = lines
                .next()
                .and_then(|line| line.strip_suffix('\n'))
                .and_then(|line| line.strip_prefix(name))
                .and_then(|rest| rest.strip_prefix(' '))
                .ok_or(Malformed::Form)?;
        }
        if lines.next().is_some() {
            return Err(Malformed::Form);
        }
        let [channel, version, platform, format, file, size, sha256] = values;
        let statement = Statement {
            channel: channel.to_owned(),
            version: version.to_owned(),
            platform: platform.to_owned(),
            format: format.to_owned(),
            file: file.to_owned(),
            size: size.parse().map_err(|_| Malformed::Form)?,
            sha256: sha256.to_owned(),
        };
        // One text, one statement: `size 007`, `size +7`, a missing final `\n` are refused here.
        if statement.text()? != text {
            return Err(Malformed::Form);
        }
        Ok(statement)
    }

    /// The version, parsed.
    pub fn version(&self) -> Result<Version, Malformed> {
        Version::parse(&self.version).map_err(|_| Malformed::Version)
    }

    /// The sha256's 32 bytes.
    pub fn sha256_bytes(&self) -> Result<[u8; 32], Malformed> {
        crate::unhex::<32>(&self.sha256).ok_or(Malformed::Sha256)
    }
}

/// One printable word of ASCII.
fn token(name: &'static str, value: &str) -> Result<(), Malformed> {
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_graphic()) {
        Ok(())
    } else {
        Err(Malformed::Token(name))
    }
}

/// A file's name with nothing of a path in it.
pub(crate) fn is_base_name(file: &str) -> bool {
    !file.is_empty()
        && file != "."
        && file != ".."
        && !file
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_whitespace() || c.is_control())
}

/// A signature as the manifest's `sig` and the `.update` file's ninth line carry it: `dtc1:<key id, 16 lowercase
/// hex>:<standard base64 of the 64 bytes>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    key: KeyId,
    bytes: [u8; 64],
}

impl Signature {
    /// A signature by `key`.
    pub fn new(key: KeyId, bytes: [u8; 64]) -> Signature {
        Signature { key, bytes }
    }

    /// The key it names.
    pub fn key(&self) -> KeyId {
        self.key
    }

    /// Read `dtc1:<16 lowercase hex>:<86 base64 characters>==` and nothing else — the form the release service admits
    /// (`^dtc1:[0-9a-f]{16}:[A-Za-z0-9+/]{86}==$`), its last character's spare bits zero.
    pub fn parse(text: &str) -> Option<Signature> {
        let mut parts = text.split(':');
        let (Some(prefix), Some(id), Some(body), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return None;
        };
        if prefix != SIG_PREFIX || body.len() != 88 || !body.ends_with("==") {
            return None;
        }
        let key = KeyId::parse(id)?;
        let bytes: [u8; 64] = devtab_companion_api::base64::decode(body)?
            .try_into()
            .ok()?;
        Some(Signature { key, bytes })
    }

    /// The form the manifest and the `.update` file carry.
    pub fn to_text(&self) -> String {
        format!(
            "{SIG_PREFIX}:{}:{}",
            self.key,
            devtab_companion_api::base64::encode(&self.bytes)
        )
    }
}

/// Whether `signature` signs `text` with the key it names, which must be in `keyring` and nowhere else.
pub fn verify(text: &str, signature: &Signature, keyring: &Keyring) -> Result<KeyId, Rejected> {
    let key = keyring
        .get(signature.key)
        .ok_or(Rejected::UnknownKey(signature.key))?;
    UnparsedPublicKey::new(&ED25519, key.raw())
        .verify(text.as_bytes(), &signature.bytes)
        .map(|()| signature.key)
        .map_err(|_| Rejected::BadSignature(signature.key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Signer;

    /// The statement of `tests/fixtures/update/statement.txt`.
    fn fixture() -> Statement {
        Statement {
            channel: "stable".into(),
            version: "0.2.0".into(),
            platform: "macos-aarch64".into(),
            format: "tar.gz".into(),
            file: "devtab-0.2.0-macos-arm64.tar.gz".into(),
            size: 41_234_567,
            sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
        }
    }

    const FIXTURE: &str = include_str!("../../../tests/fixtures/update/statement.txt");

    /// The exact bytes: the form the release's script writes, and what every published signature is over. A space, a
    /// line or an order moved here breaks every one of them. Red by changing anything in the builder.
    #[test]
    fn the_statement_is_eight_lines_in_one_form() {
        let text = fixture().text().expect("a statement");
        assert_eq!(text, FIXTURE);
        assert_eq!(text.lines().count(), 8);
        assert!(text.ends_with("abcdef\n"));
        assert!(!text.contains(" \n") && !text.contains("\n\n"));
        assert_eq!(Statement::parse(FIXTURE), Ok(fixture()));
    }

    /// Every field that could hide a line, or a path, is refused before it is a statement.
    #[test]
    fn a_field_that_could_hide_a_line_is_refused() {
        type Change = fn(&mut Statement);
        let base = fixture();
        let changes: [(Change, Malformed); 11] = [
            (|s| s.file = "a\nsize 1".into(), Malformed::File),
            (|s| s.file = "../devtab.tar.gz".into(), Malformed::File),
            (|s| s.file = "bin\\devtab".into(), Malformed::File),
            (|s| s.file = "devtab 0.2.0.tar.gz".into(), Malformed::File),
            (|s| s.file = "..".into(), Malformed::File),
            (
                |s| s.channel = "stable\nversion 9.9.9".into(),
                Malformed::Token("channel"),
            ),
            (|s| s.platform = String::new(), Malformed::Token("platform")),
            (|s| s.format = "tar gz".into(), Malformed::Token("format")),
            (|s| s.version = "0.2".into(), Malformed::Version),
            (|s| s.sha256 = s.sha256.to_uppercase(), Malformed::Sha256),
            (|s| s.sha256 = "0".repeat(63), Malformed::Sha256),
        ];
        for (change, expected) in changes {
            let mut edited = base.clone();
            change(&mut edited);
            assert_eq!(edited.text(), Err(expected), "{edited:?}");
        }
    }

    /// Reading holds the eight lines to the one form: anything [`Statement::text`] would not write is refused.
    #[test]
    fn a_statement_in_another_form_is_refused() {
        let header = |text: &str| text.replacen(HEADER, "devtab-companion-update 2", 1);
        for (text, expected) in [
            (header(FIXTURE), Malformed::Header),
            (
                FIXTURE.replacen(HEADER, "other-update 1", 1),
                Malformed::Header,
            ),
            (String::new(), Malformed::Header),
            // No final newline.
            (FIXTURE.trim_end().to_owned(), Malformed::Form),
            // A blank line at the end, a line too many, a line missing.
            (format!("{FIXTURE}\n"), Malformed::Form),
            (format!("{FIXTURE}sig x\n"), Malformed::Form),
            (FIXTURE.replace("format tar.gz\n", ""), Malformed::Form),
            // Two lines swapped, a name misspelt, two spaces, a trailing space, carriage returns.
            (
                FIXTURE.replace(
                    "channel stable\nversion 0.2.0\n",
                    "version 0.2.0\nchannel stable\n",
                ),
                Malformed::Form,
            ),
            (FIXTURE.replace("platform ", "Platform "), Malformed::Form),
            (FIXTURE.replace("size ", "size  "), Malformed::Form),
            (
                FIXTURE.replace("format tar.gz\n", "format tar.gz \n"),
                Malformed::Token("format"),
            ),
            (FIXTURE.replace('\n', "\r\n"), Malformed::Header),
            (
                FIXTURE.replace("stable\n", "stable\r\n"),
                Malformed::Token("channel"),
            ),
            // A size that is not plain decimal digits.
            (
                FIXTURE.replace("size 41234567", "size 041234567"),
                Malformed::Form,
            ),
            (
                FIXTURE.replace("size 41234567", "size +41234567"),
                Malformed::Form,
            ),
            (FIXTURE.replace("size 41234567", "size -1"), Malformed::Form),
            // A field that cannot be stated.
            (
                FIXTURE.replace("version 0.2.0", "version 0.2"),
                Malformed::Version,
            ),
            (
                FIXTURE.replace("file devtab-0.2.0", "file ../devtab-0.2.0"),
                Malformed::File,
            ),
        ] {
            assert_eq!(Statement::parse(&text), Err(expected), "{text:?}");
        }
    }

    #[test]
    fn a_signature_round_trips_and_nothing_else_parses() {
        let signer = Signer::new();
        let text = fixture().text().unwrap();
        let sig = signer.sign_text(&text);
        let parsed = Signature::parse(&sig).expect("parses");
        assert_eq!(parsed.to_text(), sig);
        assert_eq!(parsed.key(), signer.id());
        let id = signer.id().to_string();
        let body = &sig[SIG_PREFIX.len() + 1 + 16 + 1..];
        for bad in [
            String::new(),
            "dtc1".to_owned(),
            format!("dtc2:{id}:{body}"),
            format!("DTC1:{id}:{body}"),
            format!("xyz1:{id}:{body}"),
            format!("{sig}:extra"),
            sig[..sig.len() - 2].to_owned(),
            sig.replace("==", "=A"),
            format!("dtc1:{}:{body}", id.to_uppercase()),
            format!("dtc1:{}:{body}", &id[..15]),
            format!(
                "dtc1:{id}:{}",
                body.replacen(|c: char| c.is_ascii_alphanumeric(), "-", 1)
            ),
            // The last character's spare bits set: another text for the same bytes.
            format!("dtc1:{id}:{}B==", &body[..85]),
        ] {
            assert_eq!(Signature::parse(&bad), None, "{bad}");
        }
    }

    /// The signature is the authority: a statement signed by any key but one in the keyring is refused, and so is a
    /// statement changed after it was signed. Red by verifying against any key.
    #[test]
    fn a_statement_signed_by_another_key_or_changed_is_refused() {
        let trusted = Signer::new();
        let stranger = Signer::new();
        let text = fixture().text().unwrap();
        let keyring = trusted.keyring();

        let foreign = Signature::parse(&stranger.sign_text(&text)).unwrap();
        assert_eq!(
            verify(&text, &foreign, &keyring),
            Err(Rejected::UnknownKey(stranger.id()))
        );
        let disguised = Signature::new(trusted.id(), foreign.bytes);
        assert_eq!(
            verify(&text, &disguised, &keyring),
            Err(Rejected::BadSignature(trusted.id()))
        );
        let real = Signature::parse(&trusted.sign_text(&text)).unwrap();
        assert_eq!(verify(&text, &real, &keyring), Ok(trusted.id()));
        let changed = text.replace("size 41234567", "size 41234568");
        assert_eq!(
            verify(&changed, &real, &keyring),
            Err(Rejected::BadSignature(trusted.id()))
        );
        assert_eq!(
            verify(&text, &real, &Keyring::default()),
            Err(Rejected::UnknownKey(trusted.id()))
        );
    }
}
