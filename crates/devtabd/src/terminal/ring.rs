//! The ring of a session's output: its last bytes, numbered from the session's start ("offsets"), so that a viewer
//! asks from where it stopped and a new one replays what is kept. Memory is taken as the output comes, up to the
//! capacity, never all of it for an empty session.

/// The last `capacity` bytes of output with their offsets: `start` is the offset of the first byte kept, `end` the
/// offset after the last one.
#[derive(Debug)]
pub struct Ring {
    capacity: usize,
    /// The bytes kept; once it holds `capacity` bytes it is written round, the oldest byte at `head`.
    buf: Vec<u8>,
    head: usize,
    end: u64,
}

/// The least the ring takes at once when it grows: small outputs do not reallocate on every piece.
const FIRST_GROWTH: usize = 4096;

impl Ring {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            buf: Vec::new(),
            head: 0,
            end: 0,
        }
    }

    /// Appends output; the oldest bytes give way when the ring is full.
    pub fn push(&mut self, bytes: &[u8]) {
        self.end += bytes.len() as u64;
        let bytes = &bytes[bytes.len().saturating_sub(self.capacity)..];
        if self.buf.len() < self.capacity {
            let fits = (self.capacity - self.buf.len()).min(bytes.len());
            self.grow(self.buf.len() + fits);
            self.buf.extend_from_slice(&bytes[..fits]);
            self.write_round(&bytes[fits..]);
        } else {
            self.write_round(bytes);
        }
    }

    /// Skips `bytes` offsets that have no data (a gap in a mirror's copy): what was kept goes, since what follows no
    /// longer continues it.
    pub fn skip(&mut self, bytes: u64) {
        self.end += bytes;
        self.buf = Vec::new();
        self.head = 0;
    }

    pub fn start(&self) -> u64 {
        self.end - self.buf.len() as u64
    }

    pub fn end(&self) -> u64 {
        self.end
    }

    /// Bytes from `from` (clamped to start), at most `max`; the offset they begin at.
    pub fn read(&self, from: u64, max: usize) -> (u64, Vec<u8>) {
        let from = from.clamp(self.start(), self.end);
        let skip = usize::try_from(from - self.start()).unwrap_or(usize::MAX);
        let take = usize::try_from(self.end - from)
            .unwrap_or(usize::MAX)
            .min(max);
        let mut out = Vec::with_capacity(take);
        let len = self.buf.len();
        let first = (self.head + skip) % len.max(1);
        let until_wrap = (len - first).min(take);
        out.extend_from_slice(&self.buf[first..first + until_wrap]);
        out.extend_from_slice(&self.buf[..take - until_wrap]);
        (from, out)
    }

    /// Keeps the last `keep` bytes and frees the rest (an exited session).
    pub fn trim_to(&mut self, keep: usize) {
        let keep = keep.min(self.buf.len());
        let (_, last) = self.read(self.end - keep as u64, keep);
        self.buf = last;
        self.buf.shrink_to_fit();
        self.head = 0;
        self.capacity = self.capacity.min(keep.max(1));
    }

    /// The memory the ring holds: its allocation, not its length.
    pub fn heap_bytes(&self) -> usize {
        self.buf.capacity()
    }

    fn grow(&mut self, needed: usize) {
        if needed > self.buf.capacity() {
            let target = needed
                .max(self.buf.capacity().saturating_mul(2))
                .max(FIRST_GROWTH)
                .min(self.capacity);
            self.buf.reserve_exact(target - self.buf.len());
        }
    }

    /// Overwrites the oldest bytes of a full ring.
    fn write_round(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let room = self.buf.len() - self.head;
            let n = room.min(bytes.len());
            self.buf[self.head..self.head + n].copy_from_slice(&bytes[..n]);
            self.head = (self.head + n) % self.buf.len();
            bytes = &bytes[n..];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_keeps_the_last_bytes() {
        let mut ring = Ring::new(10);
        for b in 0..25u8 {
            ring.push(&[b]);
        }
        assert_eq!((ring.start(), ring.end()), (15, 25));
        assert_eq!(ring.read(0, 100), (15, (15..25).collect::<Vec<u8>>()));
        assert_eq!(ring.read(20, 3), (20, vec![20, 21, 22]));
        assert_eq!(ring.read(25, 3), (25, vec![]));
    }

    #[test]
    fn ring_grows_as_written() {
        let mut ring = Ring::new(4 * 1024 * 1024);
        ring.push(&[7; 1000]);
        assert!(ring.heap_bytes() <= 8192, "{}", ring.heap_bytes());
        assert_eq!(ring.read(0, 2000).1.len(), 1000);
    }

    #[test]
    fn a_piece_larger_than_the_ring_keeps_its_end() {
        let mut ring = Ring::new(4);
        ring.push(&[1, 2]);
        ring.push(&[3, 4, 5, 6, 7, 8]);
        assert_eq!(ring.read(0, 10), (4, vec![5, 6, 7, 8]));
        ring.push(&[9]);
        assert_eq!(ring.read(0, 10), (5, vec![6, 7, 8, 9]));
    }

    #[test]
    fn trimming_keeps_the_last_bytes_and_frees_the_rest() {
        let mut ring = Ring::new(1000);
        let bytes: Vec<u8> = (0..=255).cycle().take(1500).collect();
        ring.push(&bytes);
        ring.trim_to(100);
        assert_eq!((ring.start(), ring.end()), (1400, 1500));
        assert_eq!(ring.read(0, 1000).1, bytes[1400..].to_vec());
        assert!(ring.heap_bytes() <= 100);
        ring.push(&[1, 2]);
        assert_eq!((ring.start(), ring.end()), (1402, 1502));
    }

    #[test]
    fn a_skip_moves_the_offsets_without_data() {
        let mut ring = Ring::new(100);
        ring.push(&[1; 10]);
        ring.skip(5);
        assert_eq!((ring.start(), ring.end()), (15, 15));
        ring.push(&[2; 3]);
        assert_eq!(ring.read(0, 10), (15, vec![2; 3]));
    }
}
