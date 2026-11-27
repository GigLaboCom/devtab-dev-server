//! The supervisor's client of the pinned `openidea-server`.
//!
//! The server is an external binary, verified against `pins/openidea-server.toml` before it runs, started with an
//! explicit environment and always in its restricted mode (nothing is ever trusted). It speaks JSON-RPC 2.0 with
//! `Content-Length` framing over stdio. This crate sends only the commands of [`commands::Command`]: there is no
//! way to send a command by name, and commands that grant trust or execute anything are not in the enum.

#![forbid(unsafe_code)]

pub mod commands;
pub mod handshake;
pub mod pin;
pub mod rpc;
pub mod spawn;
pub mod types;

pub use commands::{AbsPath, Command, Window};
pub use rpc::{Client, Protocol, ServerError, StreamItem};
