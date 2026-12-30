//! Makes quiet books louder without spoiling the loud parts: each short piece
//! is turned down, smoothly and a moment ahead, just enough to fit.
use crate::player::RATE;

/// Pairs in a piece, 1.3 ms. Everything comes out two pieces late.
const PIECE: usize = 64;
/// How far the sound may come back up in one piece: all the way in 0.3 s.
const RISE: f32 = PIECE as f32 / (RATE as f32 * 0.3);
type Piece = [f32; PIECE * 2];

pub struct Limiter {
    /// The piece coming in, the one that waits to see what follows, and the
    /// one going out.
    new: Piece,
    wait: Piece,
    out: Piece,
    filled: usize,
    /// The most the waiting piece can bear, and what the last one ended with.
    fits: f32,
    last: f32,
    gain: f32,
}
impl Default for Limiter {
    fn default() -> Self {
        let p = [0.0; PIECE * 2];
        Limiter { new: p, wait: p, out: p, filled: 0, fits: 1.0, last: 1.0, gain: 1.0 }
    }
}
impl Limiter {
    pub fn reset(&mut self) {
        *self = Limiter { gain: self.gain, ..Limiter::default() };
    }
    /// Changes the stereo sound in `b`; `gain` is how much louder.
    pub fn run(&mut self, gain: f32, b: &mut [f32]) {
        for o in b.chunks_exact_mut(2) {
            let i = self.filled * 2;
            self.new[i..i + 2].copy_from_slice(o);
            o.copy_from_slice(&self.out[i..i + 2]);
            self.filled += 1;
            if self.filled == PIECE {
                self.filled = 0;
                self.turn(gain);
            }
        }
    }
    fn turn(&mut self, gain: f32) {
        // A change of gain is spread over some pieces, so it doesn't click.
        let from = self.gain;
        self.gain += (gain - from).clamp(-0.05, 0.05);
        let mut top = 0f32;
        for (i, p) in self.new.chunks_exact_mut(2).enumerate() {
            let g = from + (self.gain - from) * i as f32 / PIECE as f32;
            for x in p {
                *x *= g;
                top = top.max(x.abs());
            }
        }
        let fits = if top > 1.0 { 1.0 / top } else { 1.0 };
        // It begins where the last one ended and ends no louder than either it
        // or the next can bear, so no part of it is ever too loud.
        let (start, end) = (self.last, self.fits.min(fits).min(self.last + RISE));
        for (i, p) in self.wait.chunks_exact_mut(2).enumerate() {
            let k = start + (end - start) * i as f32 / PIECE as f32;
            p.iter_mut().for_each(|x| *x *= k);
        }
        (self.last, self.fits) = (end, fits);
        core::mem::swap(&mut self.out, &mut self.wait);
        core::mem::swap(&mut self.wait, &mut self.new);
    }
}
