//! Turns a book into 48 kHz stereo, starting anywhere.
use crate::{
    m4b::{Book, Cursor},
    mpeg::{Ahead, Step},
    Source,
};
use alloc::{vec, vec::Vec};

pub const RATE: u32 = 48_000;
/// Read this much of the file at a time; about 16 seconds of sound.
const AHEAD: usize = 256 << 10;

enum Decoder {
    Aac(aac::Decoder),
    Mp3(::mp3::Decoder),
}
/// A jump starts this many packets early. AAC overlaps the one before; an MP3
/// frame may also keep part of its sound in the frames before it: up to 26 of
/// them when they are tiny.
const EARLY: [usize; 2] = [1, 32];

pub struct Player<S> {
    pub book: Book,
    src: S,
    dec: Decoder,
    early: usize,
    next: Cursor,
    ahead: Ahead,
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
        let (dec, rate) = if book.mpeg.is_some() {
            (Decoder::Mp3(::mp3::Decoder::new(book.rate, book.config[0] as usize)), book.rate)
        } else {
            let d = aac::Decoder::new(&book.config).map_err(|_| "this kind of sound is not supported")?;
            let rate = d.rate;
            (Decoder::Aac(d), rate)
        };
        let early = EARLY[book.mpeg.is_some() as usize];
        let (step, frame) = (rate as f64 / RATE as f64, book.frame as usize);
        let mut p = Player {
            next: Cursor::default(),
            src,
            dec,
            early,
            ahead: Ahead::new(AHEAD),
            left: vec![0.0; frame + 3],
            right: vec![0.0; frame + 3],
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
        let frame = self.book.frame;
        let want = ((sample / frame) as usize).min(self.book.packets - 1);
        let from = want.saturating_sub(self.early);
        match &mut self.dec {
            Decoder::Aac(d) => d.reset(),
            Decoder::Mp3(d) => d.reset(),
        }
        self.left.fill(0.0);
        self.right.fill(0.0);
        self.ended = false;
        let to = match &self.book.mpeg {
            Some(x) => Some(x.seek(&mut self.ahead, &mut self.src, from)),
            None => self.book.seek(from),
        };
        match to {
            Some(c) => {
                self.next = c;
                if let Some(x) = &self.book.mpeg {
                    // Joined files may differ in this.
                    self.dec = Decoder::Mp3(::mp3::Decoder::new(self.book.rate, x.channels(&c)));
                }
            }
            None => return self.ended = true,
        }
        let faults = self.faults;
        for i in from..=want {
            self.fill();
            if i < want {
                self.faults = faults; // only there to warm up
            }
        }
        self.pos = 3.0 + (sample.min(self.book.length() - 1) % frame) as f64;
    }

    fn fill(&mut self) {
        self.base = self.next.packet as u64 * self.book.frame;
        let n = self.book.frame as usize;
        for ch in [&mut self.left, &mut self.right] {
            ch.copy_within(n.., 0);
            ch[3..].fill(0.0);
        }
        let found = match &self.book.mpeg {
            Some(_) if self.next.packet >= self.book.packets => Step::End,
            Some(x) => {
                let was = x.channels(&self.next);
                let s = x.next(&mut self.ahead, &mut self.src, &mut self.next);
                let now = x.channels(&self.next);
                if now != was {
                    self.dec = Decoder::Mp3(::mp3::Decoder::new(self.book.rate, now));
                }
                s
            }
            None => self.book.next(&mut self.next).map_or(Step::End, |(at, size)| Step::Frame(at, size)),
        };
        let (at, size) = match found {
            Step::Frame(at, size) => (at, size),
            Step::End => return self.ended = true,
            Step::Unread => return self.faults += 1,
        };
        let Some(packet) = self.ahead.get(&mut self.src, at, size) else {
            self.faults += 1;
            return;
        };
        let (done, l, r) = match &mut self.dec {
            Decoder::Aac(d) => d.decode(packet),
            Decoder::Mp3(d) => d.decode(packet),
        };
        if l.len() == n {
            self.left[3..].copy_from_slice(l);
            self.right[3..].copy_from_slice(r);
        }
        self.faults += done.is_err() as u32;
    }

    /// Fills `out` with stereo pairs; silence after the end.
    pub fn render(&mut self, out: &mut [f32]) {
        for o in out.chunks_exact_mut(2) {
            // Needs one sample behind and two ahead.
            while self.pos >= (self.book.frame + 1) as f64 && !self.ended {
                self.pos -= self.book.frame as f64;
                self.fill();
            }
            if self.ended {
                o.fill(0.0);
                continue;
            }
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            for (o, ch) in o.iter_mut().zip([&self.left, &self.right]) {
                *o = curve(ch[i - 1], ch[i], ch[i + 1], ch[i + 2], t);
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
