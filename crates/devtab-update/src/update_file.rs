//! The `.update` file GitHub Releases carries beside each archive (spec §2.2): the statement's eight lines, then a
//! ninth `sig dtc1:…` and its `\n`, nothing else.
//!
//! ```text
//! devtab-companion-update 1
//! …the statement's other seven lines…
//! sig dtc1:<key id>:<signature>
//! ```
//!
//! The program splits off the ninth line, verifies the signature over the first eight byte for byte, and then holds
//! the statement to the archive it sits beside ([`crate::github`]): `file` must be the archive's name, `version` the
//! version in that name. The release's signing step writes this file and the release service's `sig` from one
//! signature: one signing per archive, two places.

use crate::Rejected;
use crate::statement::{Malformed, Signature, Statement};

/// A `.update` file, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateFile {
    pub statement: Statement,
    /// The eight lines, byte for byte: what the signature is over.
    pub text: String,
    pub signature: Signature,
}

impl UpdateFile {
    /// Read the bytes of a `.update` file: the statement in its one form, then `sig <signature>\n`, then nothing.
    pub fn parse(bytes: &[u8]) -> Result<UpdateFile, Rejected> {
        let all = std::str::from_utf8(bytes).map_err(|_| Rejected::UpdateForm)?;
        // The end of the eighth line.
        let end = all
            .match_indices('\n')
            .nth(7)
            .map(|(at, _)| at + 1)
            .ok_or(Rejected::UpdateForm)?;
        let (text, ninth) = all.split_at(end);
        let sig = ninth
            .strip_prefix("sig ")
            .and_then(|rest| rest.strip_suffix('\n'))
            .filter(|sig| !sig.contains('\n'))
            .ok_or(Rejected::UpdateForm)?;
        let statement = Statement::parse(text).map_err(Rejected::Malformed)?;
        let signature = Signature::parse(sig).ok_or(Rejected::SignatureForm)?;
        Ok(UpdateFile {
            statement,
            text: text.to_owned(),
            signature,
        })
    }

    /// The bytes of the `.update` file of `statement` signed by `signature`: what the release's signing step writes.
    pub fn text_of(statement: &Statement, signature: &Signature) -> Result<String, Malformed> {
        Ok(format!(
            "{}sig {}\n",
            statement.text()?,
            signature.to_text()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Signer;

    fn statement() -> Statement {
        Statement {
            channel: "stable".into(),
            version: "0.2.0".into(),
            platform: "linux-x64".into(),
            format: "tar.gz".into(),
            file: "devtab-0.2.0-linux-x86_64.tar.gz".into(),
            size: 9,
            sha256: "ab".repeat(32),
        }
    }

    #[test]
    fn a_update_file_is_the_statement_and_a_ninth_line() {
        let signer = Signer::new();
        let text = statement().text().unwrap();
        let signature = Signature::parse(&signer.sign_text(&text)).unwrap();
        let file = UpdateFile::text_of(&statement(), &signature).unwrap();
        assert_eq!(file.lines().count(), 9);
        assert_eq!(file, format!("{text}sig {}\n", signature.to_text()));
        let read = UpdateFile::parse(file.as_bytes()).expect("reads");
        assert_eq!(read.statement, statement());
        assert_eq!(read.text, text);
        assert_eq!(read.signature, signature);
    }

    /// Anything but the nine lines is refused by name: the file's form, the statement's, the signature's.
    #[test]
    fn a_update_file_in_another_form_is_refused() {
        let signer = Signer::new();
        let text = statement().text().unwrap();
        let sig = signer.sign_text(&text);
        let good = format!("{text}sig {sig}\n");
        let short = text.replace("format tar.gz\n", "");
        for (bytes, expected) in [
            // No ninth line, no final newline, a tenth line, a blank line after it, another word.
            (text.clone().into_bytes(), Rejected::UpdateForm),
            (
                format!("{text}sig {sig}").into_bytes(),
                Rejected::UpdateForm,
            ),
            (
                format!("{good}sig {sig}\n").into_bytes(),
                Rejected::UpdateForm,
            ),
            (format!("{good}\n").into_bytes(), Rejected::UpdateForm),
            (
                format!("{text}signature {sig}\n").into_bytes(),
                Rejected::UpdateForm,
            ),
            (
                format!("{text}sig  {sig}\n").into_bytes(),
                Rejected::SignatureForm,
            ),
            (
                format!("{text}sig {sig}\r\n").into_bytes(),
                Rejected::SignatureForm,
            ),
            // Not UTF-8.
            (
                [&text.as_bytes()[..10], &[0xff], &text.as_bytes()[10..]].concat(),
                Rejected::UpdateForm,
            ),
            // A statement missing a line: its signature line is the eighth, and there is no ninth; or a ninth that
            // repeats it, and the statement's eighth line is not `sha256`.
            (
                format!("{short}sig {sig}\n").into_bytes(),
                Rejected::UpdateForm,
            ),
            (
                format!("{short}sig {sig}\nsig {sig}\n").into_bytes(),
                Rejected::Malformed(Malformed::Form),
            ),
            // The signature in another form.
            (
                format!("{text}sig xyz1:{}\n", &sig[5..]).into_bytes(),
                Rejected::SignatureForm,
            ),
            (
                format!(
                    "{}sig {sig}\n",
                    text.replace("version 0.2.0", "version 0.2")
                )
                .into_bytes(),
                Rejected::Malformed(Malformed::Version),
            ),
        ] {
            assert_eq!(
                UpdateFile::parse(&bytes),
                Err(expected),
                "{:?}",
                String::from_utf8_lossy(&bytes)
            );
        }
        assert!(UpdateFile::parse(good.as_bytes()).is_ok());
    }
}
