//! The product's links of this build — the site, the companion's source on GitHub, where a problem is reported — as
//! the build was given them (`links_input.rs`; the build script refused a value that is not a link). A link the build
//! lacks is `None`, and whatever would show it is not shown: the last line of `devtab --help` and of `devtab status`,
//! the menu bar's "Website", "Source on GitHub" and "Report a Problem". From the source comes the release of this
//! version, what `devtab about` names as what is new in it.

use crate::links_input;

/// The links, each `None` when the build has no value for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Links {
    pub site: Option<&'static str>,
    pub source: Option<&'static str>,
    pub issues: Option<&'static str>,
}

/// A value as the build gave it: an empty one, or one the build script would have refused, is none.
fn given(value: Option<&'static str>) -> Option<&'static str> {
    value.filter(|v| !v.is_empty() && links_input::link(v).is_ok())
}

impl Links {
    /// This build's links.
    pub fn built() -> Self {
        Self {
            site: given(option_env!("DEVTAB_LINK_SITE")),
            source: given(option_env!("DEVTAB_LINK_SOURCE")),
            issues: given(option_env!("DEVTAB_LINK_ISSUES")),
        }
    }

    /// The GitHub release of `version` in the companion's repository (the source): the tag `v<version>`, whose notes
    /// are that version's section of CHANGELOG.md (`.github/workflows/release.yml`). None without the source.
    pub fn release(&self, version: &str) -> Option<String> {
        self.source
            .map(|source| format!("{}/releases/tag/v{version}", source.trim_end_matches('/')))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_or_refused_value_is_no_link() {
        assert_eq!(given(None), None);
        assert_eq!(given(Some("")), None);
        assert_eq!(given(Some("https://example.com/")), None);
        assert_eq!(
            given(Some("https://devtab.dev/")),
            Some("https://devtab.dev/")
        );
    }

    #[test]
    fn the_release_of_a_version_is_its_tag_in_the_source() {
        let source = |source| Links {
            source,
            ..Links::default()
        };
        assert_eq!(source(None).release("1.2.3"), None);
        for repository in [
            "https://github.com/owner/name",
            "https://github.com/owner/name/",
        ] {
            assert_eq!(
                source(Some(repository)).release("1.2.3").as_deref(),
                Some("https://github.com/owner/name/releases/tag/v1.2.3")
            );
        }
    }
}
