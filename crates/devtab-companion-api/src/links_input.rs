//! The product's links a build is given at compile time, checked: an input of the build, so the source names none of
//! them (the release workflow sets them, `.github/workflows/release.yml`; `docs/development.md`).
//!
//! - `DEVTAB_LINK_SITE`: the product's site.
//! - `DEVTAB_LINK_SOURCE`: the companion's source on GitHub.
//! - `DEVTAB_LINK_ISSUES`: where a problem is reported.
//!
//! A link is `https://` on one of [`HOSTS`], without credentials, a port, a query or a fragment (no tracking label).
//! An empty value is no value: that link is not in the build, and whatever would show it is not shown.
//!
//! Shared, as it stands, by the build script (`build.rs`), which fails the build on a value that is not a link, and by
//! the crate (`links.rs`), which reads the values with `option_env!`. Only the standard library: the build script has
//! no dependencies.

/// The product's site.
pub const SITE_VARIABLE: &str = "DEVTAB_LINK_SITE";

/// The companion's source on GitHub.
pub const SOURCE_VARIABLE: &str = "DEVTAB_LINK_SOURCE";

/// Where a problem is reported.
pub const ISSUES_VARIABLE: &str = "DEVTAB_LINK_ISSUES";

/// Every link's variable.
pub const VARIABLES: [&str; 3] = [SITE_VARIABLE, SOURCE_VARIABLE, ISSUES_VARIABLE];

/// The hosts a link may lead to: the product's site and GitHub.
pub const HOSTS: [&str; 2] = ["devtab.dev", "github.com"];

/// `value` when it is a link this build may carry, or why it is not one.
pub fn link(value: &str) -> Result<&str, &'static str> {
    let rest = value
        .strip_prefix("https://")
        .ok_or("not an https URL (https://<host>/…)")?;
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("a link has no spaces");
    }
    if value.contains(['?', '#']) {
        return Err("a link has no query or fragment (no tracking label)");
    }
    let host = rest.split('/').next().unwrap_or_default();
    if host.contains(['@', '\\']) {
        return Err("a link has no credentials");
    }
    if host.contains(':') {
        return Err("a link has no port");
    }
    if !HOSTS.contains(&host) {
        return Err("the host is not one of the product's (devtab.dev, github.com)");
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_https_on_a_known_host_and_nothing_else() {
        for good in [
            "https://devtab.dev",
            "https://devtab.dev/",
            "https://github.com/owner/repo",
            "https://github.com/owner/repo/issues",
        ] {
            assert_eq!(link(good), Ok(good), "{good}");
        }
        for (bad, why) in [
            ("http://devtab.dev", "https"),
            ("https://example.com/", "host"),
            ("https://devtab.dev.example.com/", "host"),
            ("https://user@devtab.dev/", "credentials"),
            ("https://devtab.dev:8443/", "port"),
            ("https://devtab.dev/?ref=cli", "query"),
            ("https://devtab.dev/#top", "query"),
            ("https://devtab.dev/a b", "spaces"),
            ("devtab.dev", "https"),
        ] {
            let refused = link(bad).unwrap_err();
            assert!(refused.contains(why), "{bad}: {refused}");
        }
    }
}
