//! `refusals`: what the page gets when it asks for what it may not have — another extension's origin at the relay,
//! a folder outside the trusted ones, `..`, absolute paths, symlinks out of the project and into `.git`, unknown
//! projects and methods, parameters the contract does not have; and a trusted folder (`devtab trust`) adding at
//! once.

use crate::port::Hello;
use crate::scenario::{Cx, Flow, Kind, Meta, OrFail, Scenario, shell_quote};
use crate::target::OTHER_EXTENSION_ID;
use serde_json::json;
use std::time::Duration;

pub struct Refusals;

impl Scenario for Refusals {
    fn meta(&self) -> Meta {
        Meta::new(
            "refusals",
            None,
            Kind::Auto,
            "another extension's origin at the relay; a folder outside the trusted ones; `..`; symlinks out and into .git; unknown project, method, field; a trusted folder",
        )
        .methods(&["project.requestAdd", "file.read", "tree.list", "locations.list"])
        .needs(&["server"])
        .tags(&["security"])
        .changes()
    }

    #[allow(clippy::too_many_lines)] // a scenario's steps, in their order
    fn run(&self, cx: &mut Cx) -> Flow<()> {
        // Another extension: the relay refuses before it connects.
        let other = devtab_companion_api::layout::extension_origin(OTHER_EXTENSION_ID);
        let mut port = cx.new_port_as(&other)?;
        let hello = port.hello("probe", &[1], None, Duration::from_secs(10));
        cx.cover_hello(&hello);
        cx.check(
            "another extension's origin is peer-not-allowed",
            matches!(&hello, Hello::Error(e) if e.code.as_str() == "peer-not-allowed"),
            format!("{hello:?}").chars().take(160).collect::<String>(),
        );
        let code = port.exit_code(Duration::from_secs(5));
        cx.check("the relay exits 3", code == Some(3), format!("{code:?}"));
        drop(port);

        // A project with symlinks.
        let repo = cx.repo("guarded")?;
        repo.write("src/app.txt", "app\n").or_fail()?;
        repo.commit_all("First").or_fail()?;
        let outside = cx.folder("outside")?;
        std::fs::write(outside.join("secret.txt"), "not for the page\n").or_fail()?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("secret.txt"), repo.root.join("link-out"))
                .or_fail()?;
            std::os::unix::fs::symlink(".git/config", repo.root.join("link-git")).or_fail()?;
        }
        let p = cx.add(&repo, false)?;
        cx.err(
            "file.read",
            json!({"project": p, "path": "link-out"}),
            "outside-project",
        )?;
        cx.err(
            "file.read",
            json!({"project": p, "path": "link-git"}),
            "protected-path",
        )?;
        cx.err(
            "file.read",
            json!({"project": p, "path": ".GIT/config"}),
            "protected-path",
        )?;
        cx.err(
            "file.read",
            json!({"project": p, "path": "src/../../x"}),
            "invalid-path",
        )?;
        cx.err(
            "file.read",
            json!({"project": p, "path": "/etc/hosts"}),
            "invalid-path",
        )?;
        cx.err(
            "file.read",
            json!({"project": p, "path": "src\\app.txt"}),
            "invalid-path",
        )?;
        cx.err(
            "tree.list",
            json!({"project": "p_nosuchproj", "path": ""}),
            "not-found",
        )?;
        cx.err("no.such.method", json!({}), "unknown-method")?;
        cx.err(
            "file.read",
            json!({"project": p, "path": "src/app.txt", "extra": 1}),
            "invalid-params",
        )?;
        cx.err(
            "file.save",
            json!({"project": p, "path": "src/app.txt", "baseHash": "x", "text": "y"}),
            "not-mine",
        )?;

        // A folder outside every trusted folder: never added at once, and the answer is the same whether the folder
        // is a repository, a plain folder or nothing at all (it does not tell what exists).
        let stray = cx.repo("stray")?;
        stray.write("a.txt", "a\n").or_fail()?;
        stray.commit_all("First").or_fail()?;
        let plain = cx.folder("not-a-repo")?;
        let missing = cx.target.work.join("no-such-folder");
        let mut codes = Vec::new();
        for path in [stray.root.clone(), plain.clone(), missing.clone()] {
            let ex = cx.call("project.requestAdd", json!({"path": path}))?;
            codes.push(ex.error_code().unwrap_or("result"));
        }
        cx.check(
            "outside the trusted folders nothing is added at once",
            !codes.contains(&"result"),
            codes.join(", "),
        );
        cx.check(
            "a repository, a plain folder and nothing at all get the same answer",
            codes.windows(2).all(|w| w[0] == w[1]),
            codes.join(", "),
        );

        // A trusted folder: the person trusts it in a terminal, the page adds a project inside it at once.
        let trusted = cx.folder("trusted")?;
        let inner = crate::fixture::Repo::init(&trusted, "inner").or_fail()?;
        inner.write("a.txt", "a\n").or_fail()?;
        inner.commit_all("First").or_fail()?;
        let undo = format!("devtab untrust {}", shell_quote(&trusted.to_string_lossy()));
        cx.person(
            &["trust", ".", "--name", "ProbeTrusted"],
            &trusted,
            Some(undo.clone()),
        )?;
        let locations = cx.ok("locations.list", json!({}))?;
        cx.check(
            "locations.list shows the trusted folder",
            locations.to_string().contains("ProbeTrusted"),
            "",
        );
        let added = cx.ok("project.requestAdd", json!({"path": inner.root}))?;
        // Inside it, every refusal of a folder is the same not-found.
        let plain_inside = trusted.join("plain");
        std::fs::create_dir_all(&plain_inside).or_fail()?;
        cx.err(
            "project.requestAdd",
            json!({"path": plain_inside}),
            "not-found",
        )?;
        cx.err(
            "project.requestAdd",
            json!({"path": trusted.join("nothing-here")}),
            "not-found",
        )?;
        cx.check(
            "a project inside is added at once, writable via location",
            added["class"] == "mine" && added["via"] == "location",
            format!("class {}, via {}", added["class"], added["via"]),
        );
        if cx.target.is_isolated() {
            let out = cx.devtab(&["untrust", "ProbeTrusted"], &cx.target.home.clone());
            cx.check(
                "devtab untrust takes it back",
                out.code == 0,
                out.text().trim(),
            );
            let doctor = cx.devtab(&["doctor"], &cx.target.home.clone());
            cx.check(
                "the server still trusts nothing",
                doctor.text().contains("server trust list: empty"),
                "",
            );
        }
        Ok(())
    }
}
