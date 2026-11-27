//! Length-prefixed frames: a `u32` length in native byte order, then that many bytes of UTF-8 JSON. This is how
//! Chrome frames Native Messaging; the relay, the supervisor's sockets and the command line use the same framing,
//! so the relay forwards frames without looking into them.

use std::io::{self, Read, Write};

/// Reads one frame of at most `max` bytes. `Ok(None)` is a clean end of stream before a frame started.
pub fn read_frame(reader: &mut impl Read, max: usize) -> io::Result<Option<Vec<u8>>> {
    let mut prefix = [0u8; 4];
    let mut got = 0;
    while got < prefix.len() {
        match reader.read(&mut prefix[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "end of stream inside a frame prefix",
                ));
            }
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let len = u32::from_ne_bytes(prefix) as usize;
    if len > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            FrameTooLarge { len, max },
        ));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    Ok(Some(body))
}

/// Writes one frame; refuses a body longer than `max` bytes.
pub fn write_frame(writer: &mut impl Write, body: &[u8], max: usize) -> io::Result<()> {
    if body.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            FrameTooLarge {
                len: body.len(),
                max,
            },
        ));
    }
    let len = u32::try_from(body.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "frame too long"))?;
    let mut out = Vec::with_capacity(body.len() + 4);
    out.extend_from_slice(&len.to_ne_bytes());
    out.extend_from_slice(body);
    writer.write_all(&out)?;
    writer.flush()
}

/// A frame above its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameTooLarge {
    pub len: usize,
    pub max: usize,
}

impl std::fmt::Display for FrameTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "frame of {} bytes is above the limit of {} bytes",
            self.len, self.max
        )
    }
}

impl std::error::Error for FrameTooLarge {}

/// Whether an I/O error is a frame above its limit.
pub fn is_too_large(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(<dyn std::error::Error + Send + Sync>::is::<FrameTooLarge>)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_round_trips_in_native_byte_order() {
        let mut buf = Vec::new();
        write_frame(&mut buf, br#"{"a":1}"#, 100).unwrap();
        assert_eq!(&buf[..4], &7u32.to_ne_bytes());
        let mut r = buf.as_slice();
        assert_eq!(read_frame(&mut r, 100).unwrap().unwrap(), br#"{"a":1}"#);
        assert!(read_frame(&mut r, 100).unwrap().is_none());
    }

    #[test]
    fn frames_above_the_limit_are_refused_both_ways() {
        let mut buf = Vec::new();
        let err = write_frame(&mut buf, &[b'x'; 11], 10).unwrap_err();
        assert!(is_too_large(&err));
        write_frame(&mut buf, &[b'x'; 11], 11).unwrap();
        let err = read_frame(&mut buf.as_slice(), 10).unwrap_err();
        assert!(is_too_large(&err));
    }

    #[test]
    fn a_truncated_frame_is_an_error() {
        let mut buf = Vec::new();
        write_frame(&mut buf, b"hello", 10).unwrap();
        buf.truncate(6);
        assert!(read_frame(&mut buf.as_slice(), 10).is_err());
        assert!(read_frame(&mut [1u8, 0].as_slice(), 10).is_err());
    }
}
