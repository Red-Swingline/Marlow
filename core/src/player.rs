//! Turns a book into 48 kHz stereo, starting anywhere.
use crate::{
    m4b::{Book, Cursor, FRAME},
    Source,
};
use alloc::{vec, vec::Vec};

pub const RATE: u32 = 48_000;
/// Read this much of the file at a time; about 16 seconds of sound.
const AHEAD: usize = 256 << 10;

pub struct Player<S> {
    pub book: Book,
    src: S,
    dec: aac::Decoder,
    next: Cursor,
    ahead: Vec<u8>,
    ahead_at: u64,
    ahead_len: usize,
    packet: Vec<u8>,
    /// Decoded sound: the last 3 samples of the packet before, then this one.
    left: Vec<f32>,
    right: Vec<f32>,
    /// Where in `left` we are, and how far to move for each output sample.
    pos: f64,
    step: f64,
    /// The book's sample at `left[3]`.
    base: u64,
    pub ended: bool,
    /// Packets that could not be read or decoded.
    pub faults: u32,
}

impl<S: Source> Player<S> {
    pub fn new(book: Book, src: S) -> Result<Self, &'static str> {
        let dec = aac::Decoder::new(&book.config).map_err(|_| "this kind of sound is not supported")?;
        let step = dec.rate as f64 / RATE as f64;
        let mut p = Player {
            next: Cursor::default(),
            src,
            dec,
            ahead: vec![0; AHEAD],
            ahead_at: 0,
            ahead_len: 0,
            packet: Vec::new(),
            left: vec![0.0; FRAME as usize + 3],
            right: vec![0.0; FRAME as usize + 3],
            pos: 0.0,
            step,
            base: 0,
            ended: false,
            faults: 0,
            book,
        };
        p.seek(0);
        Ok(p)
    }

    /// The sample of the book that is playing.
    pub fn at(&self) -> u64 {
        (self.base as i64 + self.pos as i64 - 3).max(0) as u64
    }

    pub fn seek(&mut self, sample: u64) {
        let last = self.book.packets - 1;
        let want = ((sample / FRAME) as usize).min(last);
        // Each packet overlaps the one before, so decode that one first.
        let from = want.saturating_sub(1);
        self.dec.reset();
        self.left.fill(0.0);
        self.right.fill(0.0);
        self.ended = false;
        match self.book.seek(from) {
            Some(c) => self.next = c,
            None => return self.ended = true,
        }
        for _ in from..=want {
            self.fill();
        }
        self.pos = 3.0 + (sample.min(self.book.length() - 1) % FRAME) as f64;
    }

    /// Finds `size` bytes at `at`, from memory if they are there.
    fn load(&mut self, at: u64, size: usize) -> bool {
        self.packet.clear();
        if size > AHEAD {
            return false;
        }
        let have = self.ahead_at..self.ahead_at + self.ahead_len as u64;
        if at < have.start || at + size as u64 > have.end {
            let n = self.src.len().saturating_sub(at).min(AHEAD as u64) as usize;
            self.ahead_len = 0;
            if n < size || !self.src.read_at(at, &mut self.ahead[..n]) {
                return false;
            }
            (self.ahead_at, self.ahead_len) = (at, n);
        }
        let i = (at - self.ahead_at) as usize;
        self.packet.extend_from_slice(&self.ahead[i..i + size]);
        true
    }

    fn fill(&mut self) {
        self.base = self.next.packet as u64 * FRAME;
        let n = FRAME as usize;
        for ch in [&mut self.left, &mut self.right] {
            ch.copy_within(n.., 0);
            ch[3..].fill(0.0);
        }
        let Some((at, size)) = self.book.next(&mut self.next) else {
            self.ended = true;
            return;
        };
        if !self.load(at, size) {
            self.faults += 1;
            return;
        }
        let (done, l, r) = self.dec.decode(&self.packet);
        self.left[3..].copy_from_slice(l);
        self.right[3..].copy_from_slice(r);
        self.faults += done.is_err() as u32;
    }

    /// Fills `out` with stereo pairs; silence after the end.
    pub fn render(&mut self, out: &mut [i16]) {
        for o in out.chunks_exact_mut(2) {
            // Needs one sample behind and two ahead.
            while self.pos >= (FRAME + 1) as f64 && !self.ended {
                self.pos -= FRAME as f64;
                self.fill();
            }
            if self.ended {
                o.fill(0);
                continue;
            }
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            for (o, ch) in o.iter_mut().zip([&self.left, &self.right]) {
                *o = (curve(ch[i - 1], ch[i], ch[i + 1], ch[i + 2], t) * 32767.0) as i16;
            }
            self.pos += self.step;
        }
    }
}

/// A smooth curve from `b` to `c`.
fn curve(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let (p, q) = ((c - a) * 0.5, (d - b) * 0.5);
    let (m, n) = (b - c, p + q);
    (((2.0 * m + n) * t - 3.0 * m - n - p) * t + p) * t + b
}
