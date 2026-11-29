//! The supervisor's client of the pinned `OpenIDEA` server.
//!
//! The server is built from `OpenIDEA`'s source at one commit (`pin`) and runs inside `devtabd` (`devtab-server`),
//! with an explicit environment (`setup`) and always in its restricted mode (nothing is ever trusted). It speaks
//! JSON-RPC 2.0 with `Content-Length` framing over a channel: in memory inside `devtabd`, stdio for the tests' server
//! processes (`stdio`). This crate sends only the commands of [`commands::Command`]: there is no way to send a
//! command by name, and commands that grant trust or execute anything are not in the enum.

#![forbid(unsafe_code)]

pub mod commands;
pub mod handshake;
pub mod pin;
pub mod rpc;
pub mod setup;
pub mod stdio;
pub mod types;

pub use commands::{AbsPath, Command, Window};
pub use rpc::{Client, Protocol, ServerError, StreamItem};
