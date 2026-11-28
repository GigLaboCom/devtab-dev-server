//! Forwarding: first the relay's own frame naming the extension's origin, then Chrome's frames to the socket
//! unchanged, the supervisor's frames to Chrome after checking the 1 MiB limit (the supervisor chunks long answers;
//! a frame above the limit would make Chrome drop the port).

use devtab_companion_api::envelope::{RelayFrame, ServerFrame};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::frames::{read_frame, write_frame};
use std::io::{Read, Write};

/// Tells the supervisor the origin the relay checked, as the connection's first frame.
pub fn send_origin(socket: &mut impl Write, origin: &str, max: usize) -> std::io::Result<()> {
    let frame = serde_json::to_vec(&RelayFrame::Relay {
        origin: origin.to_owned(),
    })
    .map_err(std::io::Error::other)?;
    write_frame(socket, &frame, max)
}

/// An `error` frame without a call id, serialised.
pub fn error_frame(code: ErrorCode, message: &str) -> Vec<u8> {
    serde_json::to_vec(&ServerFrame::Error {
        id: None,
        error: ErrorBody::new(code, message),
    })
    .unwrap_or_default()
}

/// Whether a frame is an `error` without a call id: the supervisor's last word before it closes.
pub fn is_final_error(frame: &[u8]) -> bool {
    matches!(
        serde_json::from_slice::<ServerFrame>(frame),
        Ok(ServerFrame::Error { id: None, .. })
    )
}

/// How the supervisor's side ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// The supervisor closed after telling why.
    Told,
    /// The socket ended or failed without a word.
    Lost,
    /// Chrome's side (stdout) is gone.
    BrowserGone,
}

/// Copies the supervisor's frames to Chrome until the socket ends.
pub fn pump_to_browser(socket: &mut impl Read, out: &mut impl Write, out_max: usize) -> Ended {
    let mut told = false;
    loop {
        match read_frame(socket, 16 << 20) {
            Ok(Some(frame)) => {
                let fits = frame.len() <= out_max;
                told = fits && is_final_error(&frame);
                let frame = if fits {
                    frame
                } else {
                    error_frame(
                        ErrorCode::Internal,
                        "an answer was larger than the browser accepts",
                    )
                };
                if write_frame(out, &frame, out_max).is_err() {
                    return Ended::BrowserGone;
                }
            }
            Ok(None) | Err(_) => return if told { Ended::Told } else { Ended::Lost },
        }
    }
}

/// Copies Chrome's frames to the supervisor until Chrome closes the port.
pub fn pump_to_supervisor(input: &mut impl Read, socket: &mut impl Write, in_max: usize) {
    while let Ok(Some(frame)) = read_frame(input, in_max) {
        if write_frame(socket, &frame, in_max).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn framed(bodies: &[&[u8]]) -> Vec<u8> {
        let mut buf = Vec::new();
        for b in bodies {
            write_frame(&mut buf, b, usize::MAX >> 1).unwrap();
        }
        buf
    }

    #[test]
    fn frames_up_to_one_mebibyte_pass_and_larger_ones_become_an_error() {
        let big = vec![b'x'; (1 << 20) + 1];
        let input = framed(&[br#"{"type":"result","id":1,"result":{}}"#, &big]);
        let mut out = Vec::new();
        assert_eq!(
            pump_to_browser(&mut input.as_slice(), &mut out, 1 << 20),
            Ended::Lost
        );
        let mut r = out.as_slice();
        assert_eq!(
            read_frame(&mut r, 1 << 20).unwrap().unwrap(),
            br#"{"type":"result","id":1,"result":{}}"#
        );
        let second = read_frame(&mut r, 1 << 20).unwrap().unwrap();
        assert!(String::from_utf8(second).unwrap().contains("\"internal\""));
    }

    #[test]
    fn a_final_error_means_the_supervisor_told_why() {
        let input = framed(&[&error_frame(ErrorCode::UnsupportedVersion, "x")]);
        assert_eq!(
            pump_to_browser(&mut input.as_slice(), &mut Vec::new(), 1 << 20),
            Ended::Told
        );
    }

    #[test]
    fn chrome_frames_are_forwarded_unchanged() {
        let input = framed(&[br#"{"type":"hello","extension":"1","api":[1]}"#]);
        let mut socket = Vec::new();
        pump_to_supervisor(&mut input.as_slice(), &mut socket, 64 << 20);
        assert_eq!(socket, input);
    }

    #[test]
    fn the_origin_goes_first_as_the_relay_s_own_frame() {
        let mut socket = Vec::new();
        send_origin(&mut socket, "chrome-extension://abc/", 1 << 20).unwrap();
        let mut r = socket.as_slice();
        assert_eq!(
            read_frame(&mut r, 1 << 20).unwrap().unwrap(),
            br#"{"type":"relay","origin":"chrome-extension://abc/"}"#
        );
    }
}
