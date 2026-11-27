//! Secrets (§5.3, decided: shown read-only) and files that run code (§5.4: marked, not refused). Both lists are
//! data; names are compared folded (§5.2а), so `.ENV` is a secret and `ID_RSA` too.

use super::fold::fold;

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

/// Paths of files that run without an explicit build step or change what git runs. A pattern ending in `/` is a
/// folder: everything under it is marked. Patterns without `/` match the file name anywhere.
pub const PROTECTED: &[&str] = &[
    ".githooks/",
    ".husky/",
    ".gitattributes",
    ".gitmodules",
    ".pre-commit-config.yaml",
    "lefthook.yml",
    ".lefthook.yml",
    "lint-staged.config.*",
    ".lintstagedrc*",
    ".openidea/",
    ".idea/",
    ".vscode/tasks.json",
    ".vscode/settings.json",
    ".devcontainer/",
    "devcontainer.json",
    ".envrc",
    ".tool-versions",
    ".mise.toml",
    "mise.toml",
    ".nvmrc",
    ".node-version",
    ".python-version",
    ".ruby-version",
    ".cargo/config.toml",
    ".cargo/config",
    "rust-toolchain",
    "rust-toolchain.toml",
    "package.json",
    "pyproject.toml",
    "commitlint.config.*",
    ".commitlintrc*",
    ".czrc",
    "node_modules/",
];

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

/// Whether a project-relative path is marked as running code.
pub fn is_protected(rel: &str) -> bool {
    let segments: Vec<String> = rel.split('/').filter(|s| !s.is_empty()).map(fold).collect();
    let Some(name) = segments.last() else {
        return false;
    };
    PROTECTED.iter().any(|p| {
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
    })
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
