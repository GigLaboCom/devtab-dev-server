//! A program's request for the cursor's position, answered where no terminal can: by the companion for a page's
//! session no page that can type shows, and by `devtab run` when its input or output is not a terminal.

use std::borrow::Cow;

/// A program's request for the cursor's position (`CSI 6 n`). Windows's pseudo console sends one first and shows
/// nothing the program writes until it is answered.
pub const CURSOR_REQUEST: &[u8] = b"\x1b[6n";

/// The answer given for a terminal while none that can answer is there: the first row and column, as tmux and screen
/// answer for theirs.
pub const CURSOR_ANSWER: &[u8] = b"\x1b[1;1R";

/// Finds the requests for the cursor's position in a program's output, across reads.
#[derive(Default)]
pub struct CursorRequests {
    /// The end of the last read that may begin a request: kept back until the next read tells.
    held: Vec<u8>,
}

impl CursorRequests {
    /// What of `data` goes on, and how many requests to answer. With `answer`, each whole request is taken out of the
    /// output: it is answered here, and a terminal that shows the output later must not answer it again (PowerShell
    /// reads a second answer as F3, which eats the next key). Without, a request stays for the terminal that shows
    /// the output to answer. A piece at the end that may begin a request waits for the next read.
    pub fn pass<'a>(&mut self, data: &'a [u8], answer: bool) -> (Cow<'a, [u8]>, usize) {
        let ends_open = (1..CURSOR_REQUEST.len()).any(|k| data.ends_with(&CURSOR_REQUEST[..k]));
        let whole = answer
            && data
                .windows(CURSOR_REQUEST.len())
                .any(|w| w == CURSOR_REQUEST);
        // Most output (colours too) has neither: it goes as it came.
        if self.held.is_empty() && !ends_open && !whole {
            return (Cow::Borrowed(data), 0);
        }
        let mut all = std::mem::take(&mut self.held);
        all.extend_from_slice(data);
        let mut out = Vec::with_capacity(all.len());
        let mut asked = 0;
        let mut i = 0;
        while i < all.len() {
            let Some(at) = all[i..].iter().position(|&b| b == CURSOR_REQUEST[0]) else {
                out.extend_from_slice(&all[i..]);
                break;
            };
            out.extend_from_slice(&all[i..i + at]);
            i += at;
            let rest = &all[i..];
            if rest.starts_with(CURSOR_REQUEST) {
                if answer {
                    asked += 1;
                } else {
                    out.extend_from_slice(CURSOR_REQUEST);
                }
                i += CURSOR_REQUEST.len();
            } else if CURSOR_REQUEST.starts_with(rest) {
                self.held = rest.to_vec();
                break;
            } else {
                out.push(all[i]);
                i += 1;
            }
        }
        (Cow::Owned(out), asked)
    }

    /// What was kept back, once no read follows.
    pub fn rest(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Passes `pieces` one read each; what goes into the ring and how many requests were answered.
    fn pass_all(pieces: &[&[u8]], answer: bool) -> (Vec<u8>, usize) {
        let mut requests = CursorRequests::default();
        let mut out = Vec::new();
        let mut asked = 0;
        for piece in pieces {
            let (data, n) = requests.pass(piece, answer);
            out.extend_from_slice(&data);
            asked += n;
        }
        out.extend(requests.rest());
        (out, asked)
    }

    #[test]
    fn cursor_requests_are_found_across_reads() {
        let whole: &[u8] = b"ab\x1b[6ncd";
        // Cut anywhere, the one request is answered once and the rest of the output is kept, in order.
        for cut in 0..=whole.len() {
            let (front, back) = whole.split_at(cut);
            assert_eq!(
                pass_all(&[front, back], true),
                (b"abcd".to_vec(), 1),
                "cut at {cut}"
            );
            assert_eq!(
                pass_all(&[front, back], false),
                (whole.to_vec(), 0),
                "cut at {cut}"
            );
        }
        // One byte a read.
        let bytes: Vec<&[u8]> = whole.chunks(1).collect();
        assert_eq!(pass_all(&bytes, true), (b"abcd".to_vec(), 1));
        // Two requests, each answered.
        assert_eq!(pass_all(&[b"\x1b[6n\x1b[6nx"], true), (b"x".to_vec(), 2));
        // Not the request: other reports, a private one, colours, a request cut by another sequence.
        for other in [
            &b"\x1b[5n"[..],
            b"\x1b[?6n",
            b"\x1b[16n",
            b"\x1b[66n",
            b"\x1b[6m",
            b"\x1b[31m",
            b"\x1b[\x1b[6x",
        ] {
            assert_eq!(pass_all(&[other], true), (other.to_vec(), 0), "{other:?}");
        }
        // A start of one that the program ends without: kept back, then given at the end.
        let mut requests = CursorRequests::default();
        let (data, asked) = requests.pass(b"ok\x1b[", true);
        assert_eq!((&*data, asked), (&b"ok"[..], 0));
        assert_eq!(requests.rest(), b"\x1b[");
        // Plain output, colours too, passes without a copy; so does a request no one but the page answers.
        for (plain, answer) in [
            (&b"plain"[..], true),
            (b"\x1b[31mred\x1b[m", true),
            (b"\x1b[6nx", false),
        ] {
            let (data, _) = CursorRequests::default().pass(plain, answer);
            assert!(matches!(data, Cow::Borrowed(_)), "{plain:?}");
        }
    }
}
