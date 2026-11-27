//! The environment of the companion's own git (§6.3): captured once from the person's login shell, at a moment
//! the person chose (`devtab init`, `devtab env capture`, or the page's request after the window). Composing it
//! for git (the supervisor's variables last, forbidden names, per-project additions) comes with the companion's
//! own git, in a later version.

pub mod capture;
