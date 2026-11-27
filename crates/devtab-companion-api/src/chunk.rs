//! Chunking (§4.3): a message longer than the frame limit becomes a JSON string cut at character boundaries, so
//! that each `chunk` frame, envelope included and measured after JSON escaping, stays within the limit. The
//! extension joins `data` by `seq` and parses the result.

use crate::envelope::ServerFrame;

/// Bytes a character takes inside a JSON string as `serde_json` writes it.
fn escaped_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        c if (c as u32) < 0x20 => 6,
        c => c.len_utf8(),
    }
}

/// Serialised frames for `message` (one serialised frame): the message itself when it fits in `max_frame` bytes,
/// otherwise `chunk` frames each of at most `max_frame` bytes.
///
/// # Panics
/// When `max_frame` is too small to hold a chunk envelope with one character (below 128 bytes).
pub fn split(message: &str, id: Option<u64>, max_frame: usize) -> Vec<String> {
    if message.len() <= max_frame {
        return vec![message.to_owned()];
    }
    assert!(max_frame >= 128, "frame limit too small for chunking");
    // The envelope with empty data and the widest `seq` this message can need.
    let widest = ServerFrame::Chunk {
        id,
        seq: message.len() as u64,
        last: false,
        data: String::new(),
    };
    let overhead = serde_json::to_string(&widest).map_or(max_frame, |s| s.len());
    let budget = max_frame - overhead;
    let mut frames = Vec::new();
    let mut piece = String::new();
    let mut used = 0;
    for c in message.chars() {
        let len = escaped_len(c);
        if used + len > budget {
            frames.push(std::mem::take(&mut piece));
            used = 0;
        }
        piece.push(c);
        used += len;
    }
    frames.push(piece);
    let count = frames.len();
    frames
        .into_iter()
        .enumerate()
        .map(|(seq, data)| {
            let frame = ServerFrame::Chunk {
                id,
                seq: seq as u64,
                last: seq + 1 == count,
                data,
            };
            serde_json::to_string(&frame).unwrap_or_default()
        })
        .collect()
}

/// Joins `chunk` frames back into the message (the extension does the same).
#[derive(Debug, Default)]
pub struct Reassembler {
    next: u64,
    buffer: String,
}

/// What a chunk frame did to the reassembler.
#[derive(Debug, PartialEq, Eq)]
pub enum Joined {
    /// More chunks are needed.
    Pending,
    /// The message is complete.
    Done(String),
}

impl Reassembler {
    /// Adds one chunk; a `seq` out of order is an error.
    pub fn push(&mut self, seq: u64, last: bool, data: &str) -> Result<Joined, String> {
        if seq != self.next {
            return Err(format!("chunk {seq} arrived, {} expected", self.next));
        }
        self.buffer.push_str(data);
        if last {
            self.next = 0;
            return Ok(Joined::Done(std::mem::take(&mut self.buffer)));
        }
        self.next += 1;
        Ok(Joined::Pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(message: &str, max: usize) -> Vec<String> {
        let frames = split(message, Some(7), max);
        let mut r = Reassembler::default();
        let mut out = None;
        for f in &frames {
            assert!(f.len() <= max, "frame of {} bytes over {max}", f.len());
            if frames.len() == 1 {
                out = Some(f.clone());
                break;
            }
            let ServerFrame::Chunk {
                seq, last, data, ..
            } = serde_json::from_str(f).unwrap()
            else {
                panic!()
            };
            if let Joined::Done(m) = r.push(seq, last, &data).unwrap() {
                out = Some(m);
            }
        }
        assert_eq!(out.unwrap(), message);
        frames
    }

    #[test]
    fn small_messages_are_not_chunked() {
        assert_eq!(roundtrip("{\"a\":1}", 900).len(), 1);
    }

    #[test]
    fn a_message_one_byte_over_the_limit_takes_two_frames() {
        let body = "x".repeat(1000 - 11);
        let m = format!("{{\"text\":\"{body}\"}}");
        assert_eq!(m.len(), 1000);
        assert_eq!(roundtrip(&m, 1000).len(), 1);
        let m2 = format!("{{\"text\":\"{body}y\"}}");
        assert_eq!(roundtrip(&m2, 1000).len(), 2);
    }

    #[test]
    fn multibyte_characters_and_escapes_survive_every_boundary() {
        let unit = "a\u{e9}\u{4e2d}\u{1f600}\"\\\n\u{1}";
        for shift in 0..4 {
            for max in [128, 129, 200, 257, 1000] {
                let m = format!("{}{}", "z".repeat(shift), unit.repeat(300));
                roundtrip(&m, max);
            }
        }
    }

    #[test]
    fn the_worst_case_of_escaping_stays_within_the_limit() {
        let m = "\u{1}".repeat(50_000);
        roundtrip(&m, 900 * 1024);
        roundtrip(&m, 4096);
    }

    #[test]
    fn a_missing_chunk_is_an_error() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(0, false, "a").unwrap(), Joined::Pending);
        assert!(r.push(2, true, "c").is_err());
    }

    #[test]
    fn a_three_megabyte_message_is_chunked_under_900_kib() {
        let m = format!("{{\"text\":\"{}\"}}", "\u{436}ab\u{4e2d}".repeat(450_000));
        assert!(m.len() > 3_000_000);
        let frames = roundtrip(&m, 900 * 1024);
        assert!(frames.len() >= 4);
    }
}
