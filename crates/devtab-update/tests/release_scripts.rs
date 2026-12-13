//! The release's shell scripts and this crate are one form. What `scripts/release/update/statement.sh` writes and
//! `sign.sh` signs is read and verified here by the crate's own code (`Statement`, `UpdateFile`, `statement::verify`),
//! for every platform and its format; the table `scripts/release/update-keys.sh` writes is the one the crate reads, and
//! a key it makes signs what that table verifies.
//!
//! The scripts run in a stand-in tree under `.state/test-tmp/` — their own copies, beside keys made for the run and
//! removed with it; nothing is written into the repository. They need bash and OpenSSL 3 or newer, and the key script
//! python3. Without OpenSSL 3 (or python3) a test says so on stderr and passes; on Windows, where the release's scripts
//! never run, too. `scripts/release/update/selftest.sh` runs the rest of them (publishing and reading back).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)] // test code

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use devtab_update::Platform;
use devtab_update::keys::{KeyId, Keyring, PublicKey};
use devtab_update::statement::{self, Signature, Statement};
use devtab_update::update_file::UpdateFile;
use sha2::{Digest as _, Sha256};

const PASSWORD: &str = "release-scripts-test-password";
const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/update/statement.txt");

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A stand-in tree: `root/` holds copies of the scripts and of `keys.rs`, beside it the private keys. Removed on drop.
struct Tree(PathBuf);

impl Tree {
    fn new(label: &str) -> Tree {
        let path = repository()
            .join(".state/test-tmp")
            .join(format!("release-scripts-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let tree = Tree(path);
        let scripts = tree.root().join("scripts/release/update");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::create_dir_all(tree.keys()).unwrap();
        std::fs::create_dir_all(tree.root().join("crates/devtab-update/src")).unwrap();
        for script in ["lib.sh", "statement.sh", "sign.sh"] {
            std::fs::copy(
                repository().join("scripts/release/update").join(script),
                scripts.join(script),
            )
            .unwrap();
        }
        std::fs::copy(
            repository().join("scripts/release/update-keys.sh"),
            tree.root().join("scripts/release/update-keys.sh"),
        )
        .unwrap();
        std::fs::copy(
            repository().join("crates/devtab-update/src/keys.rs"),
            tree.table(),
        )
        .unwrap();
        tree
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn root(&self) -> PathBuf {
        self.0.join("root")
    }

    fn keys(&self) -> PathBuf {
        self.root().join("crates/devtab-update/keys")
    }

    fn table(&self) -> PathBuf {
        self.root().join("crates/devtab-update/src/keys.rs")
    }

    /// `bash <the tree's script> <args>`, with `env` and standard input `input`.
    fn script(&self, script: &str, args: &[&str], env: &[(&str, &str)], input: &str) -> Output {
        let mut command = Command::new("bash");
        command
            .arg(self.root().join("scripts/release").join(script))
            .args(args)
            .env_remove("DEVTAB_UPDATE_SIGNING_KEY_PASSWORD")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in env {
            command.env(name, value);
        }
        let mut child = command.spawn().expect("bash runs");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// OpenSSL 3 or newer, looked for as the scripts look for it (`OPENSSL`, `openssl` on PATH, Homebrew's); `None`, said
/// on stderr, without one or on Windows.
fn openssl() -> Option<String> {
    if cfg!(windows) {
        eprintln!("SKIPPED: the release's scripts run on Linux and macOS runners, not on Windows");
        return None;
    }
    let major = |candidate: &str| {
        let output = Command::new(candidate).arg("version").output().ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        text.strip_prefix("OpenSSL ")?
            .split('.')
            .next()?
            .parse::<u32>()
            .ok()
    };
    let found = std::env::var("OPENSSL")
        .ok()
        .into_iter()
        .chain(
            [
                "openssl",
                "/opt/homebrew/opt/openssl@3/bin/openssl",
                "/usr/local/opt/openssl@3/bin/openssl",
            ]
            .map(String::from),
        )
        .find(|candidate| major(candidate).is_some_and(|major| major >= 3));
    if found.is_none() {
        eprintln!(
            "SKIPPED: no OpenSSL 3 or newer (set OPENSSL=/path/to/openssl): the release's scripts were not held to \
             the crate"
        );
    }
    found
}

fn python3() -> bool {
    let found = Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !found {
        eprintln!("SKIPPED: no python3: update-keys.sh was not held to the crate");
    }
    found
}

fn succeeded(output: &Output, what: &str) -> String {
    assert!(
        output.status.success(),
        "{what} failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).unwrap()
}

/// `openssl <args>` with the test's password in `PW`.
fn run_openssl(openssl: &str, args: &[&str]) -> Vec<u8> {
    let output = Command::new(openssl)
        .args(args)
        .env("PW", PASSWORD)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "openssl {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// An encrypted Ed25519 private key at `path` (as update-keys.sh makes one), and its public half.
fn make_key(openssl: &str, path: &Path) -> PublicKey {
    let path = path.to_str().unwrap();
    run_openssl(
        openssl,
        &[
            "genpkey",
            "-algorithm",
            "ed25519",
            "-aes-256-cbc",
            "-pass",
            "env:PW",
            "-out",
            path,
        ],
    );
    let pem = run_openssl(
        openssl,
        &["pkey", "-in", path, "-passin", "env:PW", "-pubout"],
    );
    PublicKey::from_pem(&String::from_utf8(pem).unwrap()).expect("an Ed25519 public key")
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

/// statement.sh and the fixture: the bytes the Rust builder writes, which every signature is over.
#[test]
fn statement_sh_writes_the_reference_statement() {
    if cfg!(windows) {
        eprintln!("SKIPPED: the release's scripts run on Linux and macOS runners, not on Windows");
        return;
    }
    let tree = Tree::new("fixture");
    let output = tree.script(
        "update/statement.sh",
        &[
            "stable",
            "0.2.0",
            "macos-aarch64",
            "tar.gz",
            "devtab-0.2.0-macos-arm64.tar.gz",
            "41234567",
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        ],
        &[],
        "",
    );
    assert_eq!(succeeded(&output, "statement.sh").as_bytes(), FIXTURE);
}

/// For an archive of each platform, statement.sh writes `Statement::text`, and the `.update` file sign.sh writes is
/// read by `UpdateFile::parse`, is `UpdateFile::text_of`, and verifies with the committed key; a key that is not
/// committed signs nothing. Red by changing a byte of either side's form.
#[test]
fn the_scripts_sign_what_the_crate_verifies() {
    let Some(openssl) = openssl() else {
        return;
    };
    let tree = Tree::new("sign");
    let key = tree.path().join("working.pem");
    let public = make_key(&openssl, &key);
    std::fs::write(
        tree.keys().join(format!("working-{}.pem", public.id())),
        public.to_pem(),
    )
    .unwrap();
    let keyring = Keyring::of([public.clone()]);
    let env = [
        ("OPENSSL", openssl.as_str()),
        ("DEVTAB_UPDATE_SIGNING_KEY_PASSWORD", PASSWORD),
    ];

    for (n, platform) in Platform::ALL.into_iter().enumerate() {
        let name = platform.archive_name("0.3.0");
        let bytes = format!("the archive of {}\n", platform.id()).repeat(n + 3);
        let archive = tree.path().join(&name);
        std::fs::write(&archive, &bytes).unwrap();
        let expected = Statement {
            channel: "stable".into(),
            version: "0.3.0".into(),
            platform: platform.id().into(),
            format: platform.format().token().into(),
            file: name.clone(),
            size: u64::try_from(bytes.len()).unwrap(),
            sha256: hex(&Sha256::digest(bytes.as_bytes())),
        };

        let written = tree.script(
            "update/statement.sh",
            &["stable", "0.3.0", archive.to_str().unwrap()],
            &env,
            "",
        );
        let text = succeeded(&written, "statement.sh");
        assert_eq!(text, expected.text().unwrap(), "{name}");
        let statement_file = tree.path().join(format!("{name}.statement"));
        std::fs::write(&statement_file, &text).unwrap();

        let update = tree.path().join(format!("{name}.update"));
        let signed = tree.script(
            "update/sign.sh",
            &[
                statement_file.to_str().unwrap(),
                key.to_str().unwrap(),
                update.to_str().unwrap(),
            ],
            &env,
            "",
        );
        let sig = succeeded(&signed, "sign.sh");
        let bytes = std::fs::read(&update).unwrap();
        let file = UpdateFile::parse(&bytes).expect("the crate reads the .update file");
        assert_eq!(file.statement, expected, "{name}");
        assert_eq!(file.text, text);
        assert_eq!(
            statement::verify(&file.text, &file.signature, &keyring),
            Ok(public.id()),
            "{name}"
        );
        assert_eq!(
            UpdateFile::text_of(&expected, &file.signature)
                .unwrap()
                .as_bytes(),
            bytes.as_slice()
        );
        assert_eq!(sig, format!("{}\n", file.signature.to_text()));
        assert_eq!(
            Signature::parse(sig.trim_end()).map(|s| s.key()),
            Some(public.id())
        );
    }

    // A key whose public half is not committed: refused, and no .update written.
    let stranger = tree.path().join("stranger.pem");
    make_key(&openssl, &stranger);
    let name = Platform::LinuxX64.archive_name("0.3.0");
    let refused = tree.path().join("refused.update");
    let output = tree.script(
        "update/sign.sh",
        &[
            tree.path()
                .join(format!("{name}.statement"))
                .to_str()
                .unwrap(),
            stranger.to_str().unwrap(),
            refused.to_str().unwrap(),
        ],
        &env,
        "",
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is not committed"));
    assert!(!refused.exists());
}

/// The table update-keys.sh writes into keys.rs is its PEMs, as the crate's own test reads both; the rest of keys.rs
/// is untouched; and a key it made signs what the table verifies.
#[test]
fn update_keys_sh_writes_the_table_the_crate_reads() {
    let Some(openssl) = openssl() else {
        return;
    };
    if !python3() {
        return;
    }
    let tree = Tree::new("keys");
    let (working, backup) = (
        tree.path().join("working.pem"),
        tree.path().join("backup.pem"),
    );
    let output = tree.script(
        "update-keys.sh",
        &[
            "--no-test",
            working.to_str().unwrap(),
            backup.to_str().unwrap(),
        ],
        &[("OPENSSL", openssl.as_str())],
        &format!("{PASSWORD}\n{PASSWORD}\n{PASSWORD}-b\n{PASSWORD}-b\n"),
    );
    succeeded(&output, "update-keys.sh");
    for private in [&working, &backup] {
        let text = std::fs::read_to_string(private).unwrap();
        let first = text.lines().next().unwrap();
        assert!(first.starts_with("-----BEGIN ") && first.contains(" ENCRYPTED PRIVATE "));
    }

    // The committed PEMs, as `keys::tests::committed` reads them.
    let mut committed = BTreeSet::new();
    for entry in std::fs::read_dir(tree.keys()).unwrap() {
        let path = entry.unwrap().path();
        let stem = path.file_stem().unwrap().to_str().unwrap().to_owned();
        let (role, id) = stem.split_once('-').unwrap();
        let key = PublicKey::from_pem(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(key.id(), KeyId::parse(id).unwrap(), "{}", path.display());
        committed.insert((role.to_owned(), id.to_owned(), hex(key.raw())));
    }
    // The table, as the compiler reads it: the string literals of `COMPILED`, three to an entry.
    let table = std::fs::read_to_string(tree.table()).unwrap();
    let start = table.find("const COMPILED").unwrap();
    let end = table.find("// END KEYS").unwrap();
    let literals: Vec<&str> = table[start..end].split('"').skip(1).step_by(2).collect();
    let compiled: BTreeSet<(String, String, String)> = literals
        .chunks(3)
        .map(|entry| (entry[0].into(), entry[1].into(), entry[2].into()))
        .collect();
    assert_eq!(compiled, committed);
    let roles: Vec<&str> = literals.iter().step_by(3).copied().collect();
    assert_eq!(roles, ["working", "backup"]);
    // Only the table changed.
    let original =
        std::fs::read_to_string(repository().join("crates/devtab-update/src/keys.rs")).unwrap();
    let original_start = original.find("const COMPILED").unwrap();
    let original_end = original.find("// END KEYS").unwrap();
    assert_eq!(table[..start], original[..original_start]);
    assert_eq!(table[end..], original[original_end..]);

    // The working key signs; the table's working entry verifies.
    let keyring = Keyring::of(
        literals
            .chunks(3)
            .map(|entry| PublicKey::from_hex(entry[2]).unwrap()),
    );
    let statement = tree.path().join("statement");
    std::fs::write(&statement, FIXTURE).unwrap();
    let update = tree.path().join("fixture.update");
    let signed = tree.script(
        "update/sign.sh",
        &[
            statement.to_str().unwrap(),
            working.to_str().unwrap(),
            update.to_str().unwrap(),
        ],
        &[
            ("OPENSSL", openssl.as_str()),
            ("DEVTAB_UPDATE_SIGNING_KEY_PASSWORD", PASSWORD),
        ],
        "",
    );
    succeeded(&signed, "sign.sh");
    let file = UpdateFile::parse(&std::fs::read(&update).unwrap()).unwrap();
    let working_id = KeyId::parse(literals[1]).unwrap();
    assert_eq!(
        statement::verify(&file.text, &file.signature, &keyring),
        Ok(working_id)
    );
}
