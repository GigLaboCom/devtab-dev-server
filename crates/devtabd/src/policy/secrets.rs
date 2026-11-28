//! Secrets (§5.3, decided: shown read-only) and files that run code (§5.4: marked, not refused). Both lists are
//! data — the second in `protected.toml`; names are compared folded (§5.2а), so `.ENV` is a secret and `ID_RSA`
//! too.

use super::fold::fold;
use serde::Deserialize;
use std::sync::OnceLock;

/// Name patterns of secret files: `*` stands for any run of characters.
pub const SECRET_NAMES: &[&str] = &[
    ".env",
    ".env.*",
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "*.keystore",
    "*.jks",
    "id_rsa*",
    "id_ed25519*",
    "id_ecdsa*",
    ".npmrc",
    ".pypirc",
    ".netrc",
    ".git-credentials",
    "credentials.json",
    "*.tfvars",
];

/// The rules of files that run code (`protected.toml`, compiled in).
pub const PROTECTED_TOML: &str = include_str!("protected.toml");

/// One rule of `protected.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProtectedRule {
    pub name: String,
    pub why: String,
    pub paths: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtectedFile {
    rule: Vec<ProtectedRule>,
}

/// The rules, parsed once.
///
/// # Panics
/// When the compiled-in `protected.toml` does not parse (a build error, caught by this module's tests).
pub fn protected_rules() -> &'static [ProtectedRule] {
    static RULES: OnceLock<Vec<ProtectedRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        #[allow(clippy::expect_used)]
        let file: ProtectedFile = toml::from_str(PROTECTED_TOML).expect("protected.toml parses");
        file.rule
    })
}

/// Matches a folded name against a pattern with at most one `*`.
fn matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((head, tail)) => {
            name.len() >= head.len() + tail.len() && name.starts_with(head) && name.ends_with(tail)
        }
    }
}

/// Whether a file name is a secret.
pub fn is_secret(name: &str) -> bool {
    let name = fold(name);
    SECRET_NAMES.iter().any(|p| matches(p, &name))
}

/// Whether a project-relative path matches a rule of `protected.toml` (tests; the API marks paths with
/// `WriteRules::marked`, which adds the folder of `core.hooksPath`).
#[cfg(test)]
fn is_protected(rel: &str) -> bool {
    protected_rule(rel).is_some()
}

/// The rule that marks a project-relative path as running code, if any.
pub fn protected_rule(rel: &str) -> Option<&'static ProtectedRule> {
    let segments: Vec<String> = rel.split('/').filter(|s| !s.is_empty()).map(fold).collect();
    segments.last()?;
    protected_rules()
        .iter()
        .find(|r| r.paths.iter().any(|p| path_matches(p, &segments)))
}

/// Whether a path's folded segments match one pattern of `protected.toml`.
fn path_matches(p: &str, segments: &[String]) -> bool {
    let Some(name) = segments.last() else {
        return false;
    };
    if let Some(dir) = p.strip_suffix('/') {
        // A marked folder: the folder itself or anything under it, at any depth.
        segments.iter().any(|s| matches(dir, s))
    } else if p.contains('/') {
        let wanted: Vec<&str> = p.split('/').collect();
        segments.len() >= wanted.len()
            && segments[segments.len() - wanted.len()..]
                .iter()
                .zip(&wanted)
                .all(|(s, w)| matches(w, s))
    } else {
        matches(p, name)
    }
}

/// Whether `rel` lies in the folder `hooks` (a project-relative path, compared folded) — the repository's
/// `core.hooksPath` inside the project.
pub fn in_hooks_path(rel: &str, hooks: &str) -> bool {
    let folded = |s: &str| -> Vec<String> {
        s.split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .map(fold)
            .collect()
    };
    let hooks = folded(hooks);
    let segments = folded(rel);
    !hooks.is_empty() && segments.len() >= hooks.len() && segments[..hooks.len()] == hooks[..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_in_any_case() {
        for s in [
            ".env",
            ".ENV",
            ".env.local",
            "server.pem",
            "ID_RSA",
            "id_ed25519.pub",
            "Credentials.json",
            "x.tfvars",
        ] {
            assert!(is_secret(s), "{s}");
        }
        for s in ["env", "readme.md", "pem", "my.env.txt.bak", "keys"] {
            assert!(!is_secret(s), "{s}");
        }
    }

    #[test]
    fn the_rules_are_data_with_names_and_reasons() {
        let rules = protected_rules();
        assert!(rules.len() >= 7);
        for r in rules {
            assert!(
                !r.name.is_empty() && !r.why.is_empty() && !r.paths.is_empty(),
                "{r:?}"
            );
            for p in &r.paths {
                assert!(p.matches('*').count() <= 1, "{p}");
            }
        }
        assert_eq!(
            protected_rule("web/package.json").unwrap().name,
            "commit-time"
        );
        assert_eq!(protected_rule(".husky/pre-commit").unwrap().name, "hooks");
        assert!(in_hooks_path("tools/Hooks/pre-commit", "./tools/hooks"));
        assert!(!in_hooks_path("tools/hooksx/pre-commit", "tools/hooks"));
    }

    #[test]
    fn protected_paths() {
        for p in [
            ".husky/pre-commit",
            "a/.HUSKY/x/y",
            "package.json",
            "web/package.json",
            ".vscode/settings.json",
            ".lintstagedrc.json",
            "node_modules/x/index.js",
            ".git_hooks_no",
        ] {
            assert_eq!(is_protected(p), !p.ends_with("_no"), "{p}");
        }
        for p in [
            "src/main.rs",
            "Makefile",
            "Cargo.toml",
            "vscode/settings.json",
            "build.rs",
        ] {
            assert!(!is_protected(p), "{p}");
        }
    }
}
