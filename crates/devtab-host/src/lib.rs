//! `devtab-host`, the Native Messaging relay. The browser starts it for each `connectNative` port and names the caller
//! in the arguments (Chrome the extension's origin, Firefox the manifest and the extension's id); it checks them,
//! connects to the supervisor's `browser.sock` — asking launchd
//! to start the supervisor if it is not running — and forwards frames both ways. It has no policy: the supervisor
//! decides everything; the relay only refuses frames above Chrome's 1 MiB limit.

#![forbid(unsafe_code)]

pub mod frames;
pub mod origin;
pub mod start;
