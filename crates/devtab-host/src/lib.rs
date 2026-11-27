//! `devtab-host`, the Native Messaging relay. Chrome starts it for each `connectNative` port with the caller's
//! origin as the first argument; it checks the origin, connects to the supervisor's `browser.sock` — asking launchd
//! to start the supervisor if it is not running — and forwards frames both ways. It has no policy: the supervisor
//! decides everything; the relay only refuses frames above Chrome's 1 MiB limit.

#![forbid(unsafe_code)]

pub mod frames;
pub mod origin;
pub mod start;
