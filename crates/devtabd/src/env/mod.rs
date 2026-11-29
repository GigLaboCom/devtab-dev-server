//! The environment of the companion's own git (§6.3): captured once from the person's login shell, at a moment
//! the person chose (`devtab init`, `devtab env capture`, or the page's request after the window), and composed
//! for every run of git with what the person added and what the supervisor sets itself (`compose`).

//!
//! `inherited` keeps the environment `devtabd` was started with: the process's own is the server's (D51).

pub mod capture;
pub mod compose;
pub mod inherited;
