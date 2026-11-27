//! The caller's origin (a second check after Chrome's own `allowed_origins`, a guard, not authentication).

use devtab_companion_api::layout::{HostConfig, Layout};

/// The `chrome-extension://…/` argument Chrome passes (other arguments, such as `--parent-window=` on Windows,
/// are skipped).
pub fn from_args(args: &[String]) -> Option<&str> {
    args.iter()
        .map(String::as_str)
        .find(|a| a.starts_with("chrome-extension://"))
}

/// The origins `devtab install-host` allowed.
pub fn allowed(layout: &Layout) -> Vec<String> {
    std::fs::read_to_string(layout.host_config())
        .ok()
        .and_then(|t| toml::from_str::<HostConfig>(&t).ok())
        .map(|c| c.allowed_origins)
        .unwrap_or_default()
}

/// Whether `origin` is exactly one of the allowed ones (no prefixes, no patterns).
pub fn is_allowed(origin: Option<&str>, allowed: &[String]) -> bool {
    origin.is_some_and(|o| allowed.iter().any(|a| a == o))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_origin_must_match_exactly() {
        let allowed = vec!["chrome-extension://abcdefghijklmnopabcdefghijklmnop/".to_owned()];
        let args = vec!["chrome-extension://abcdefghijklmnopabcdefghijklmnop/".to_owned()];
        assert!(is_allowed(from_args(&args), &allowed));
        for bad in [
            "chrome-extension://abcdefghijklmnopabcdefghijklmnoq/",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/x",
        ] {
            assert!(!is_allowed(Some(bad), &allowed), "{bad}");
        }
        assert!(!is_allowed(None, &allowed));
        assert!(!is_allowed(from_args(&args), &[]));
        assert_eq!(
            from_args(&["--parent-window=0".into(), "chrome-extension://x/".into()]),
            Some("chrome-extension://x/")
        );
    }
}
