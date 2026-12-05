//! When an attachment gets its next frame of output: small pieces of a PTY's output (often a line each) that come
//! within `COALESCE_MS` go as one frame of at most `FRAME_DATA_BYTES`, never more than the attachment's credit.

use super::TerminalLimits;

/// What an attachment does next with its unsent output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Send this many bytes now.
    Send(usize),
    /// Wait until this time of the supervisor's clock (or new bytes).
    WaitUntil(u64),
    /// Nothing to send: wait for output.
    WaitData,
    /// No credit: wait for an acknowledgement.
    WaitCredit,
}

/// `pending` — bytes not yet sent; `first_unsent_at` — when the first of them came (the supervisor's clock);
/// `credit` — what the attachment may still be sent.
pub fn coalesce(
    now_ms: u64,
    pending: u64,
    first_unsent_at: Option<u64>,
    credit: u64,
    limits: &TerminalLimits,
) -> Decision {
    let frame = limits.frame_data_bytes as u64;
    let send = |n: u64| Decision::Send(usize::try_from(n).unwrap_or(limits.frame_data_bytes));
    if pending == 0 {
        return Decision::WaitData;
    }
    if credit == 0 {
        return Decision::WaitCredit;
    }
    if pending >= frame {
        return send(frame.min(credit));
    }
    let due = first_unsent_at
        .unwrap_or(now_ms)
        .saturating_add(limits.coalesce_ms);
    if now_ms >= due {
        send(pending.min(credit))
    } else {
        Decision::WaitUntil(due)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesce_rules() {
        let limits = TerminalLimits::default();
        let first = 1_000;
        let cases = [
            (first, 0, 300_000, Decision::WaitData),
            (first, 100, 0, Decision::WaitCredit),
            (first, 70_000, 300_000, Decision::Send(65_536)),
            (first, 70_000, 10, Decision::Send(10)),
            (first + 3, 100, 300_000, Decision::WaitUntil(first + 4)),
            (first + 4, 100, 300_000, Decision::Send(100)),
            (first + 4, 100, 40, Decision::Send(40)),
            (first, 65_536, 300_000, Decision::Send(65_536)),
        ];
        for (now, pending, credit, expected) in cases {
            assert_eq!(
                coalesce(now, pending, Some(first), credit, &limits),
                expected,
                "now {now}, pending {pending}, credit {credit}"
            );
        }
    }
}
