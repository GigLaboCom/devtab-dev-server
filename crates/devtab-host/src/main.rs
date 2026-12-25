//! `devtab-host`: the Native Messaging relay. The browser starts it; it is not meant to be run by hand.

use devtab_companion_api::errors::ErrorCode;
use devtab_companion_api::frames::write_frame;
use devtab_companion_api::layout::{BROWSER_SOCKET, Layout};
use devtab_companion_api::limits::Limits;
use devtab_host::frames::{Ended, Fed, error_frame, pump_to_browser, pump_to_supervisor};
use devtab_host::{origin, start};
use std::io::Write as _;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set when the browser closed the port: the socket's end that follows is not the supervisor's doing.
static BROWSER_CLOSED: AtomicBool = AtomicBool::new(false);

fn tell(code: ErrorCode, message: &str) {
    let mut out = std::io::stdout().lock();
    let _ = write_frame(&mut out, &error_frame(code, message), 1 << 20);
    let _ = out.flush();
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "devtab-host — the DevTab.Dev companion's Native Messaging relay.\n\nThe browser starts it for the \
             extension; it is not run by hand. It forwards the extension's frames to the companion (devtabd).\nRegister it with \
             `devtab install-host`; see `devtab help install-host`."
        );
        return ExitCode::SUCCESS;
    }
    let Some(layout) = Layout::from_env() else {
        tell(
            ErrorCode::NotRunning,
            "the companion cannot find its state folder",
        );
        return ExitCode::from(1);
    };
    let caller = origin::from_args(&args);
    if !origin::is_allowed(caller, &origin::registered(&layout)) {
        tell(
            ErrorCode::PeerNotAllowed,
            "this extension is not allowed to use the companion",
        );
        return ExitCode::from(3);
    }
    let Some(socket) = start::connect(&layout, BROWSER_SOCKET) else {
        tell(
            ErrorCode::NotRunning,
            "the companion is not running; run `devtab doctor`",
        );
        return ExitCode::from(1);
    };
    let limits = Limits::default();
    let in_max = usize::try_from(limits.relay_max_in_bytes).unwrap_or(64 << 20);
    let out_max = usize::try_from(limits.relay_max_out_bytes).unwrap_or(1 << 20);
    let Ok(mut to_socket) = socket.try_clone() else {
        tell(ErrorCode::NotRunning, "the companion's socket failed");
        return ExitCode::from(1);
    };
    // The origin it checked (in Firefox the id), before any frame of the extension: the supervisor binds what it
    // offers to one extension (an opening's token) to it.
    if caller.is_some_and(|c| {
        devtab_host::frames::send_origin(&mut to_socket, c.name(), in_max).is_err()
    }) {
        tell(ErrorCode::NotRunning, "the companion's socket failed");
        return ExitCode::from(1);
    }
    let _ = std::thread::Builder::new()
        .name("to-supervisor".into())
        .spawn(move || {
            match pump_to_supervisor(&mut std::io::stdin().lock(), &mut to_socket, in_max) {
                // The browser closed the port: the relay's work is done.
                Fed::BrowserClosed => {
                    BROWSER_CLOSED.store(true, Ordering::SeqCst);
                    let _ = to_socket.shutdown(std::net::Shutdown::Both);
                    std::process::exit(0);
                }
                // The supervisor closed its end, perhaps right after its last frame (a request above its limit is
                // refused that way while the relay still writes it): that frame must still reach the browser, so the
                // relay ends when the copy towards it does, not here.
                Fed::SupervisorGone => {
                    let _ = to_socket.shutdown(std::net::Shutdown::Write);
                }
            }
        });
    let mut from_socket = socket;
    match pump_to_browser(&mut from_socket, &mut std::io::stdout().lock(), out_max) {
        Ended::Lost if BROWSER_CLOSED.load(Ordering::SeqCst) => ExitCode::SUCCESS,
        Ended::Lost => {
            tell(
                ErrorCode::NotRunning,
                "the companion stopped; run `devtab doctor`",
            );
            ExitCode::from(1)
        }
        Ended::Told | Ended::BrowserGone => ExitCode::SUCCESS,
    }
}
