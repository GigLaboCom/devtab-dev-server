//! `devtab-probe`: a development tool that talks to the companion exactly as the extension's page does — it starts
//! the relay the way Chrome starts it, names the extension's origin, sends the page's frames and prints what the
//! page would get — and runs scenarios of the owner's probes with a report. It is not part of a release.
//!
//! Layers, each replaceable on its own:
//!
//! - [`port`]: the relay as a child process, frames, chunks — the page's side of the contract only;
//! - [`target`]: which companion (an isolated one in a temporary home, or the installed one);
//! - [`scenario`]: the scenario trait, its context ([`scenario::Cx`]: calls, checks, questions, projects) and the
//!   registry; [`scenarios`] the built-in ones, [`declarative`] those written as TOML files;
//! - [`contract`]: every answer checked against `contract/companion-api-v1/`;
//! - [`runner`] and [`report`]: running and the `.md` / `.json` report, through [`redact`].

#![forbid(unsafe_code)]

pub mod ask;
pub mod contract;
pub mod declarative;
pub mod fixture;
pub mod port;
pub mod redact;
pub mod report;
pub mod runner;
pub mod scenario;
pub mod scenarios;
pub mod shell;
pub mod target;
