//! The production addresses a release build is given at compile time, checked (the owner's decision of 2026-12-11: an
//! input of the build, so the source names neither the release service's host nor the repository's owner).
//!
//! - `DEVTAB_UPDATE_SERVICE_URL`: the release service's base, `https://<host>[:<port>]` with at most a final `/` — no
//!   path, query, fragment or credentials. The manifest's address is built from it and the slug `devtab-companion`.
//! - `DEVTAB_UPDATE_GITHUB_REPO`: the companion's repository on GitHub, `<owner>/<name>`.
//! - `DEVTAB_RELEASE`: `1` in the release workflow's build (spec §8: it turns the updater's installation on); unset,
//!   empty or `0` in every other build — `packaging/install-dev.*`, `cargo run`, the tests —, which never installs
//!   itself (spec §4.4).
//!
//! Shared, as it stands, by the build script (`build.rs`), which fails the build on a value that is not one, and by
//! the crate, which reads the values with `option_env!` and checks them again before it uses them. An empty value is
//! no value: that source is not in the build. Only the standard library: the build script has no dependencies.

/// The release service's base URL.
pub const SERVICE_VARIABLE: &str = "DEVTAB_UPDATE_SERVICE_URL";

/// The companion's repository on GitHub, `<owner>/<name>`.
pub const REPOSITORY_VARIABLE: &str = "DEVTAB_UPDATE_GITHUB_REPO";

/// Whether this is the release workflow's build.
pub const RELEASE_VARIABLE: &str = "DEVTAB_RELEASE";

/// Whether `value` of `DEVTAB_RELEASE` makes a release build: `1` yes; empty or `0` no; anything else is not a value.
pub fn release(value: &str) -> Result<bool, &'static str> {
    match value {
        "1" => Ok(true),
        "" | "0" => Ok(false),
        _ => Err("not 1 (a release build) or 0 (any other)"),
    }
}

/// The service's origin, `https://<host>[:<port>]` (the host in lowercase, no final `/`), or why `value` is not a base.
pub fn service_origin(value: &str) -> Result<String, &'static str> {
    let rest = value
        .strip_prefix("https://")
        .ok_or("not an https URL (https://<host>)")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains(['/', '?', '#', '@', '\\']) || rest.chars().any(char::is_whitespace) {
        return Err("a base URL has no path, query, fragment or credentials");
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (rest, None),
    };
    if let Some(port) = port
        && (!port.bytes().all(|b| b.is_ascii_digit())
            || !port.parse::<u32>().is_ok_and(|p| (1..=65_535).contains(&p)))
    {
        return Err("the port is not a number from 1 to 65535");
    }
    let labels: Vec<&str> = host.split('.').collect();
    let label = |label: &&str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    if host.len() > 253 || labels.len() < 2 || !labels.iter().all(label) {
        return Err("the host is not a name of lowercase letters, digits, hyphens and dots");
    }
    Ok(format!("https://{rest}"))
}

/// `<owner>/<name>` as GitHub allows them (owner: letters, digits and inner hyphens, at most 39; name: letters,
/// digits, `.`, `_`, `-`, at most 100, not `.` or `..`), or why `value` is not one.
pub fn github_repository(value: &str) -> Result<&str, &'static str> {
    let (owner, name) = value.split_once('/').ok_or("not <owner>/<name>")?;
    let owner_ok = !owner.is_empty()
        && owner.len() <= 39
        && !owner.starts_with('-')
        && !owner.ends_with('-')
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !owner_ok {
        return Err("the owner is not a GitHub account's name");
    }
    let name_ok = !name.is_empty()
        && name.len() <= 100
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !name_ok {
        return Err("the name is not a GitHub repository's name");
    }
    Ok(value)
}
