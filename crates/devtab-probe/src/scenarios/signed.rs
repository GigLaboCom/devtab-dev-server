//! `commit-signed` (Д3): commits with `commit.gpgSign` as the page makes them — `gpg.format = ssh` with a key file,
//! through an ssh agent, and with an agent that lacks the key (what the page gets when signing cannot work); GPG
//! with a key without a passphrase. Keys are throwaway ones, made by the scenario in the run's folder; the person's
//! own keys and agent are never used (the isolated companion sees an agent socket of the run's).

use crate::fixture::{Repo, which};
use crate::scenario::{Cx, Flow, Kind, Meta, OrFail, Scenario};
use serde_json::{Value, json};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct CommitSigned;

impl Scenario for CommitSigned {
    fn meta(&self) -> Meta {
        Meta::new(
            "commit-signed",
            Some("Д3"),
            Kind::Auto,
            "commits with commit.gpgSign: ssh with a key file, through an agent, an agent without the key (signing-failed); GPG; throwaway keys only",
        )
        .methods(&["git.commit", "git.identity"])
        .needs(&["server", "git", "ssh-keygen or gpg"])
        .tags(&["git", "signing"])
        .changes()
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let mut ran = false;
        if which("ssh-keygen").is_some() {
            ran = true;
            ssh(cx)?;
        } else {
            cx.note("skipped: ssh-keygen is not on this system");
        }
        if which("gpg").is_some() {
            if cx.target.is_isolated() {
                ran = true;
                gpg(cx)?;
            } else {
                cx.note(
                    "GPG is checked only in the isolated home (a throwaway keyring of its own)",
                );
            }
        } else {
            cx.note("skipped: gpg is not on this system");
        }
        if ran {
            Ok(())
        } else {
            cx.skip("neither ssh-keygen nor gpg is on this system")
        }
    }
}

fn signed_commit(cx: &mut Cx, project: &str, repo: &Repo, n: u32) -> Flow<crate::port::Exchange> {
    repo.write("notes.txt", format!("change {n}\n")).or_fail()?;
    let (_, expect) = cx.expect_for(project, &["notes.txt"])?;
    let opts = crate::port::CallOpts {
        timeout: Duration::from_secs(60),
        cancel_after: None,
    };
    cx.call_with(
        "git.commit",
        json!({"project": project, "message": format!("Probe: signed {n}"), "runHooks": true, "selection": [{"path": "notes.txt"}], "expect": expect}),
        opts,
    )
}

fn has_signature(repo: &Repo) -> Flow<bool> {
    Ok(repo
        .git(&["cat-file", "commit", "HEAD"])
        .or_fail()?
        .contains("-----BEGIN SSH SIGNATURE-----")
        || repo
            .git(&["cat-file", "commit", "HEAD"])
            .or_fail()?
            .contains("-----BEGIN PGP SIGNATURE-----"))
}

fn ssh(cx: &mut Cx) -> Flow<()> {
    let keys = cx.folder("keys")?;
    let key = keys.join("id_probe");
    let out = crate::target::run(
        Command::new("ssh-keygen")
            .args([
                "-q",
                "-t",
                "ed25519",
                "-N",
                "",
                "-C",
                "probe@example.invalid",
                "-f",
            ])
            .arg(&key),
    );
    cx.ensure(
        "a throwaway ssh key is made",
        out.code == 0,
        out.text().trim(),
    )?;
    let repo = cx.repo("signed-ssh")?;
    repo.write("notes.txt", "first\n").or_fail()?;
    repo.commit_all("First").or_fail()?;
    repo.git(&["config", "gpg.format", "ssh"]).or_fail()?;
    repo.git(&["config", "commit.gpgSign", "true"]).or_fail()?;
    repo.git(&["config", "user.signingKey", &key.to_string_lossy()])
        .or_fail()?;
    let p = cx.add(&repo, true)?;
    let id = cx.ok("git.identity", json!({"project": p}))?;
    cx.note(format!("git.identity: {id}"));

    // A key file without a passphrase.
    let ex = signed_commit(cx, &p, &repo, 1)?;
    cx.check(
        "ssh signing with a key file: the commit is made",
        ex.result().is_some(),
        ex.summary(),
    );
    cx.check("…and signed", has_signature(&repo)?, "");

    // Through an agent: the public key names it, the agent holds it.
    let Some(socket) = cx.target.agent_socket() else {
        cx.note("signing through an agent is checked only in the isolated home (the companion's agent there is the run's)");
        return Ok(());
    };
    let mut agent = Agent::start(&socket).or_fail()?;
    let add = crate::target::run(
        Command::new("ssh-add")
            .arg(&key)
            .env("SSH_AUTH_SOCK", &socket),
    );
    cx.ensure(
        "the key is added to the run's agent",
        add.code == 0,
        add.text().trim(),
    )?;
    let public = std::fs::read_to_string(key.with_extension("pub")).or_fail()?;
    repo.git(&[
        "config",
        "user.signingKey",
        &format!("key::{}", public.trim()),
    ])
    .or_fail()?;
    let ex = signed_commit(cx, &p, &repo, 2)?;
    cx.check(
        "ssh signing through the agent: the commit is made and signed",
        ex.result().is_some() && has_signature(&repo)?,
        ex.summary(),
    );

    // The agent lost the key: what the page gets.
    let del = crate::target::run(
        Command::new("ssh-add")
            .arg("-D")
            .env("SSH_AUTH_SOCK", &socket),
    );
    cx.record_command("ssh-add -D", &del, crate::scenario::StepStatus::Info);
    let before = repo.head().or_fail()?;
    let ex = signed_commit(cx, &p, &repo, 3)?;
    cx.check(
        "without the key in the agent: signing-failed",
        ex.error_code() == Some("signing-failed"),
        ex.summary(),
    );
    if let Some(e) = ex.error() {
        cx.note(format!(
            "what the page is told: {} — output {}",
            e.message,
            e.data.clone().unwrap_or(Value::Null)["output"]
        ));
    }
    cx.check(
        "nothing was committed",
        repo.head().or_fail()? == before,
        "",
    );
    agent.stop();

    // No agent at all.
    let ex = signed_commit(cx, &p, &repo, 4)?;
    cx.check(
        "with no agent listening: signing-failed",
        ex.error_code() == Some("signing-failed"),
        ex.summary(),
    );
    Ok(())
}

fn gpg(cx: &mut Cx) -> Flow<()> {
    let gnupg = cx.target.home.join(".gnupg");
    std::fs::create_dir_all(&gnupg).or_fail()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gnupg, std::fs::Permissions::from_mode(0o700)).or_fail()?;
    }
    let out = crate::target::run(
        Command::new("gpg")
            .args([
                "--batch",
                "--passphrase",
                "",
                "--quick-gen-key",
                "Probe <probe@example.invalid>",
                "ed25519",
                "sign",
                "never",
            ])
            .env("GNUPGHOME", &gnupg),
    );
    cx.ensure(
        "a throwaway GPG key is made in the isolated home",
        out.code == 0,
        out.text().trim(),
    )?;
    let list = crate::target::run(
        Command::new("gpg")
            .args(["--batch", "--with-colons", "--list-secret-keys"])
            .env("GNUPGHOME", &gnupg),
    );
    let fpr = list
        .stdout
        .lines()
        .find_map(|l| {
            l.strip_prefix("fpr:")
                .map(|r| r.trim_matches(':').to_owned())
        })
        .unwrap_or_default();
    let repo = cx.repo("signed-gpg")?;
    repo.write("notes.txt", "first\n").or_fail()?;
    repo.commit_all("First").or_fail()?;
    repo.git(&["config", "commit.gpgSign", "true"]).or_fail()?;
    repo.git(&["config", "user.signingKey", &fpr]).or_fail()?;
    let p = cx.add(&repo, true)?;
    let ex = signed_commit(cx, &p, &repo, 1)?;
    cx.check(
        "GPG signing with a key without a passphrase: signed",
        ex.result().is_some() && has_signature(&repo)?,
        ex.summary(),
    );
    let _ = crate::target::run(
        Command::new("gpgconf")
            .args(["--kill", "gpg-agent"])
            .env("GNUPGHOME", &gnupg),
    );
    Ok(())
}

/// An ssh agent of the run's, listening on `socket`.
struct Agent {
    child: Option<Child>,
}

impl Agent {
    fn start(socket: &Path) -> Result<Self, String> {
        let _ = std::fs::remove_file(socket);
        let child = Command::new("ssh-agent")
            .arg("-D")
            .arg("-a")
            .arg(socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start ssh-agent: {e}"))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !socket.exists() {
            if Instant::now() > deadline {
                return Err("ssh-agent did not listen".to_owned());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(Self { child: Some(child) })
    }

    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.stop();
    }
}
