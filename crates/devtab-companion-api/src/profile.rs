//! Browser profiles as the companion knows them: one companion serves the DevTab.Dev extension of several browser
//! profiles, and each has its own set of projects and scratches. A profile is recognised by the install number of
//! `hello` ([`crate::envelope::ClientFrame::Hello`]), which the page says of itself: this is a convenience for one
//! person, not a wall between two. Rights (a project's class, pushes, trusted folders, the terminal's position) and
//! the local history belong to a folder or to the companion, whichever profile holds the folder.
//!
//! A profile has a name: the person's (the extension's settings, `devtab profile rename`) or one the companion made
//! from the install number (`DevTabDev-3f2a`). The page and the companion both keep it with the time it was given,
//! and of two the later counts.

use crate::scratch::{BadName, judge_name};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What the names the companion makes start with; 4 characters of the install number's hash follow (6 when another
/// profile has that name).
pub const DEFAULT_NAME: &str = "DevTabDev-";

/// Whether `id` has the shape of a profile's id: `b_` and 10 base32 characters.
pub fn valid_id(id: &str) -> bool {
    id.len() == 12
        && id.starts_with("b_")
        && id[2..]
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
}

/// Checks a profile's name by the rules of a scratch's: 1 to `max` characters; no control, invisible or
/// bidirectional character, none of `/ \ : * ? " < > |`; no space or dot at either end. The sentence says what is
/// wrong.
pub fn check_name(name: &str, max: u64) -> Result<(), &'static str> {
    judge_name(name, max).map_err(|bad| match bad {
        BadName::Empty => "a profile's name is not empty",
        BadName::TooLong => "a profile's name is longer than limits.maxProfileNameChars",
        BadName::Characters => {
            "a profile's name holds no control, invisible or bidirectional character and none of / \\ : * ? \" < > |"
        }
        BadName::Ends => "a profile's name starts and ends with neither a space nor a dot",
    })
}

/// `hello.profile`: the page can ask the person which profile it is, and the name the person gave it in the page's
/// settings, if any.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HelloProfile {
    /// The name the person gave this profile (see `limits.maxProfileNameChars` and the rules of names); absent when
    /// they gave none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// When it was given (ms since the epoch): of the page's name and the companion's, the later counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_ms: Option<u64>,
}

/// A page's own profile: the answer of `profile.choose` and `profile.setName`, the data of `profiles.changed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnProfile {
    /// The companion's id: `b_` and 10 base32 characters.
    #[schemars(regex(pattern = r"^b_[a-z2-7]{10}$"))]
    pub id: String,
    /// The name in effect. When `named` is true and `namedMs` is later than the page's, the page keeps this one.
    pub name: String,
    /// The person gave the name; false: the companion made it from the install number.
    pub named: bool,
    /// When the person gave it (ms since the epoch); 0 when `named` is false.
    pub named_ms: u64,
}

/// A profile a page may continue as, in `welcome.profile` while none is chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileChoice {
    #[schemars(regex(pattern = r"^b_[a-z2-7]{10}$"))]
    pub id: String,
    pub name: String,
    /// How many projects and scratches it holds.
    pub projects: u32,
    pub scratches: u32,
    /// When a page of it was last connected (ms since the epoch).
    pub seen_ms: u64,
}

/// `welcome.profile`: which profile the companion takes this page for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "kebab-case", deny_unknown_fields)]
pub enum WelcomeProfile {
    /// The page's profile.
    Chosen(OwnProfile),
    /// The install number is new and there are other profiles: ask the person, then call `profile.choose`. Until
    /// then the methods of projects, scratches and the terminal answer `profile-not-chosen`.
    Choose { profiles: Vec<ProfileChoice> },
    /// The companion could not read which projects and scratches belong to which profile: their methods answer
    /// `internal`, never a shorter list (`companion.state.problems` says why).
    Unavailable,
}

/// A project of a profile, as `profiles.list` gives it: enough to offer it for `profile.addProject`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileProject {
    pub id: String,
    /// The folder's name.
    pub name: String,
    /// The folder, `~/…`.
    pub display_path: String,
}

/// One profile of `profiles.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileSummary {
    #[schemars(regex(pattern = r"^b_[a-z2-7]{10}$"))]
    pub id: String,
    pub name: String,
    /// The person gave the name; false: the companion made it.
    pub named: bool,
    /// When the person gave it (ms since the epoch); 0 when `named` is false.
    pub named_ms: u64,
    /// When a page of it was last connected (ms since the epoch); now, while one is.
    pub seen_ms: u64,
    /// Its projects, in the order they were added to the companion.
    pub projects: Vec<ProfileProject>,
    /// How many scratches it holds.
    pub scratches: u32,
}

/// `profiles.list`: the profiles the companion knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfilesList {
    /// The id of the page's own profile; absent before the choice, and for a page that named no install number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^b_[a-z2-7]{10}$"))]
    pub profile: Option<String>,
    pub profiles: Vec<ProfileSummary>,
}

/// `profile.choose` parameters: the profile to continue as, or none for a new, empty one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileChooseParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^b_[a-z2-7]{10}$"))]
    pub profile: Option<String>,
}

/// `profile.setName` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileSetNameParams {
    /// The new name (see `limits.maxProfileNameChars` and the rules of names).
    pub name: String,
}

/// One profile as `devtab profile list` shows it, and as the other commands of `devtab profile` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileLine {
    pub id: String,
    pub name: String,
    pub seen_ms: u64,
    pub projects: u32,
    pub scratches: u32,
    /// A page of it is connected now.
    pub connected: bool,
    /// What `devtab add`, `devtab scratch new`, the menu bar and "Open With" use when no profile is named.
    pub target: bool,
    /// It is so because the person chose it with `devtab profile use`.
    pub used: bool,
}

/// What `devtab profile clear` did: what only this profile held stays in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileCleared {
    pub profile: ProfileLine,
    /// The projects (`~/…`) and scratches (names) taken out of the profile: another profile holds each.
    pub projects: Vec<String>,
    pub scratches: Vec<String>,
    /// The ones no other profile holds, left in it.
    pub projects_left: Vec<String>,
    pub scratches_left: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_follows_the_rules_of_a_scratchs() {
        for good in ["Work", "DevTabDev-3f2a", "два слова", "a.b"] {
            assert_eq!(check_name(good, 100), Ok(()), "{good}");
        }
        for bad in ["", " a", "a.", "a/b", "a\u{202e}b", "a\nb"] {
            assert!(check_name(bad, 100).is_err(), "{bad:?}");
        }
        assert!(check_name("abc", 2).is_err());
    }

    #[test]
    fn ids_have_their_shape() {
        assert!(valid_id("b_abcdefgh23"));
        for bad in [
            "b_abcdefgh2",
            "p_abcdefgh23",
            "b_abcdefgh01",
            "b_ABCDEFGH23",
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_welcome_names_its_state() {
        let chosen = WelcomeProfile::Chosen(OwnProfile {
            id: "b_abcdefgh23".into(),
            name: "Work".into(),
            named: true,
            named_ms: 5,
        });
        let text = serde_json::to_string(&chosen).unwrap();
        assert_eq!(
            text,
            r#"{"state":"chosen","id":"b_abcdefgh23","name":"Work","named":true,"namedMs":5}"#
        );
        assert_eq!(
            serde_json::from_str::<WelcomeProfile>(&text).unwrap(),
            chosen
        );
        assert_eq!(
            serde_json::to_string(&WelcomeProfile::Unavailable).unwrap(),
            r#"{"state":"unavailable"}"#
        );
    }
}
