//! Secrets (§5.3, decided: shown read-only) and files that run code (§5.4: marked, not refused). Both lists are
//! data — the second in `protected.toml`; names are compared folded (§5.2а), so `.ENV` is a secret and `ID_RSA`
//! too.
//!
//! A file is a secret by its name only: the built-in patterns ([`SECRET_NAMES`]) less the built-in exceptions
//! ([`NOT_SECRET_NAMES`], templates without values), plus the person's own patterns and less the person's own
//! exceptions (`[secrets]` in `config.toml`, `devtab secrets`; never the page). [`SecretNames`] is that effective
//! list, and every rule that asks whether a name is a secret asks it: the read flag, the write policy, the
//! companion's copies, the places of open files, links.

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

/// Built-in exceptions: templates that hold names without values, committed on purpose. They match `.env.*` and are
/// not secrets.
pub const NOT_SECRET_NAMES: &[&str] = &[
    ".env.example",
    ".env.sample",
    ".env.template",
    ".env.dist",
    ".env.*.example",
];

/// Longest pattern of the person's own, in characters.
pub const MAX_PATTERN_CHARS: usize = 128;
/// Most patterns in each of the person's lists.
pub const MAX_PATTERNS: usize = 100;

/// Why a pattern the person typed is refused, in words for the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadPattern(pub &'static str);

/// Checks a name pattern the person typed (for either list): the same syntax as the built-in list — a file name,
/// `*` standing for any run of characters, at most one. Returns it trimmed, as it is stored.
pub fn check_pattern(raw: &str) -> Result<String, BadPattern> {
    let p = raw.trim();
    if p.is_empty() {
        return Err(BadPattern("the pattern is empty"));
    }
    if p.chars().count() > MAX_PATTERN_CHARS {
        return Err(BadPattern("the pattern is longer than 128 characters"));
    }
    if p.chars()
        .any(|c| c.is_control() || super::fold::is_deceptive(c))
    {
        return Err(BadPattern(
            "the pattern has control or invisible characters",
        ));
    }
    if p.contains('/') || p.contains('\\') {
        return Err(BadPattern(
            "the pattern names a file, not a path: no / or \\ (a secret is a secret in any folder)",
        ));
    }
    if p.matches('*').count() > 1 {
        return Err(BadPattern("the pattern has more than one `*`"));
    }
    if p == "*" || p == "." || p == ".." {
        return Err(BadPattern(
            "the pattern would match every name; give at least one character besides `*`",
        ));
    }
    Ok(p.to_owned())
}

/// The effective list of secret names: the built-in patterns, the person's own, and the exceptions of both. Which
/// wins, from the first: the person's exceptions, the person's patterns, the built-in exceptions, the built-in
/// patterns — so `.env.example` is not a secret, `devtab secrets add .env.example` makes it one again, and an
/// exception of the person's own un-secrets any name. The person's patterns are kept folded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecretNames {
    names: Vec<String>,
    except: Vec<String>,
}

impl SecretNames {
    /// The built-in list with the person's patterns and exceptions (as `config.toml` holds them).
    pub fn new(names: &[String], except: &[String]) -> Self {
        Self {
            names: names.iter().map(|p| fold(p)).collect(),
            except: except.iter().map(|p| fold(p)).collect(),
        }
    }

    /// Whether a file name is a secret.
    pub fn is_secret(&self, name: &str) -> bool {
        let name = fold(name);
        let hit = |p: &str| matches(p, &name);
        if self.except.iter().any(|p| hit(p)) {
            return false;
        }
        if self.names.iter().any(|p| hit(p)) {
            return true;
        }
        !NOT_SECRET_NAMES.iter().any(|p| hit(p)) && SECRET_NAMES.iter().any(|p| hit(p))
    }
}

/// Whether two name patterns (folded, at most one `*` each) match a name in common.
pub fn overlap(a: &str, b: &str) -> bool {
    match (a.split_once('*'), b.split_once('*')) {
        (None, None) => a == b,
        (None, Some(_)) => matches(b, a),
        (Some(_), None) => matches(a, b),
        (Some((ha, ta)), Some((hb, tb))) => {
            (ha.starts_with(hb) || hb.starts_with(ha)) && (ta.ends_with(tb) || tb.ends_with(ta))
        }
    }
}

/// The built-in patterns a pattern of the person's would un-secret as an exception: those it shares a name with,
/// unless the pattern is a built-in exception already.
pub fn unsecrets(pattern: &str) -> Vec<&'static str> {
    let p = fold(pattern);
    if NOT_SECRET_NAMES.contains(&p.as_str()) {
        return Vec::new();
    }
    SECRET_NAMES
        .iter()
        .copied()
        .filter(|b| overlap(&p, b))
        .collect()
}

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

    fn is_secret(name: &str) -> bool {
        SecretNames::default().is_secret(name)
    }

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
    fn templates_are_not_secrets_and_the_lists_are_data() {
        for s in [
            ".env.example",
            ".ENV.Example",
            ".env.sample",
            ".env.template",
            ".env.dist",
            ".env.production.example",
        ] {
            assert!(!is_secret(s), "{s}");
        }
        for s in [
            ".env.prod",
            ".env.local",
            ".env.example.local",
            ".env.examples",
        ] {
            assert!(is_secret(s), "{s}");
        }
        for p in SECRET_NAMES.iter().chain(NOT_SECRET_NAMES) {
            assert_eq!(check_pattern(p).as_deref(), Ok(*p));
            assert_eq!(fold(p), *p, "built-in patterns are written folded");
        }
        // Every built-in exception takes something away from a built-in pattern (none is idle).
        for e in NOT_SECRET_NAMES {
            assert!(SECRET_NAMES.iter().any(|b| overlap(e, b)), "{e}");
        }
    }

    #[test]
    fn the_person_s_patterns_and_exceptions_come_in_their_order() {
        let list = SecretNames::new(
            &["*.Vault".into(), ".env.example".into()],
            &["public.vault".into(), ".env".into()],
        );
        assert!(list.is_secret("prod.VAULT"));
        assert!(
            !list.is_secret("Public.vault"),
            "your exception wins over your pattern"
        );
        assert!(
            list.is_secret(".env.example"),
            "your pattern wins over a built-in exception"
        );
        assert!(
            !list.is_secret(".env"),
            "your exception wins over a built-in pattern"
        );
        assert!(list.is_secret(".env.local"));
        assert!(!list.is_secret(".env.sample"));
    }

    #[test]
    fn patterns_are_checked_as_the_built_in_ones_are_written() {
        assert_eq!(check_pattern("  *.vault "), Ok("*.vault".to_owned()));
        for bad in [
            "",
            "   ",
            "*",
            "..",
            "a/b",
            "conf\\x",
            "*.a*",
            "a\u{1}b",
            "a\u{202E}b",
            &"x".repeat(129),
        ] {
            assert!(check_pattern(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn overlap_and_what_an_exception_un_secrets() {
        assert!(overlap(".env", ".env"));
        assert!(overlap("*.pem", "server.pem"));
        assert!(overlap(".env*", ".env.*"));
        assert!(overlap("prod*", "*.key"));
        assert!(!overlap("*.txt", "*.key"));
        assert!(!overlap("readme.md", ".env.*"));
        assert_eq!(unsecrets(".ENV"), [".env"]);
        assert_eq!(unsecrets("prod.key"), ["*.key"]);
        assert!(unsecrets("public.vault").is_empty());
        assert!(
            unsecrets(".env.example").is_empty(),
            "a built-in exception already"
        );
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
