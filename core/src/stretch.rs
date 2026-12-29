//! Changes speed without changing pitch: cuts the sound into short pieces and
//! lays them closer together, choosing each cut so the waves line up (WSOLA).
use alloc::{vec, vec::Vec};

/// New sound per step, 15 ms at 48 kHz. Pieces are twice as long.
pub const HOP: usize = 720;
/// How far a cut may move to find a good match, 10 ms.
const REACH: usize = 480;

pub struct Stretch {
    /// Stereo pairs waiting; `at` is where the last piece carries on.
    wait: Vec<f32>,
    at: usize,
    ideal: f64,
    out: Vec<f32>,
    sent: usize,
    fresh: bool,
    fade: Vec<f32>,
}

impl Default for Stretch {
    fn default() -> Self {
        let fade = (0..HOP)
            .map(|i| 0.5 - 0.5 * libm::cosf((i as f32 + 0.5) / HOP as f32 * core::f32::consts::PI))
            .collect();
        Stretch { wait: Vec::new(), at: 0, ideal: 0.0, out: vec![0.0; HOP * 2], sent: HOP, fresh: true, fade }
    }
}

impl Stretch {
    /// Forget everything, after a jump.
    pub fn reset(&mut self) {
        self.wait.clear();
        (self.at, self.ideal, self.sent, self.fresh) = (0, 0.0, HOP, true);
    }

    /// Pairs taken from the source but not heard yet, near enough.
    pub fn behind(&self) -> usize {
        (self.wait.len() / 2).saturating_sub(self.at) + (HOP - self.sent)
    }

    /// Fills `to` with stereo pairs. `more` fills a buffer with the source.
    pub fn fill(&mut self, speed: f32, to: &mut [f32], mut more: impl FnMut(&mut [f32])) {
        for o in to.chunks_exact_mut(2) {
            if self.sent == HOP {
                self.step(speed, &mut more);
                self.sent = 0;
            }
            o.copy_from_slice(&self.out[self.sent * 2..self.sent * 2 + 2]);
            self.sent += 1;
        }
    }

    fn step(&mut self, speed: f32, more: &mut impl FnMut(&mut [f32])) {
        if self.at > 16 * HOP {
            let cut = self.at - 2 * REACH;
            self.wait.drain(..cut * 2);
            self.at -= cut;
            self.ideal -= cut as f64;
        }
        // At normal speed the pieces join exactly, so nothing is changed.
        let plain = self.fresh || (speed - 1.0).abs() < 0.001;
        self.ideal = if plain { self.at as f64 } else { self.ideal.max(self.at as f64 - 4.0 * HOP as f64) };
        let need = (self.at.max(self.ideal as usize) + REACH + 2 * HOP + 8) * 2;
        if self.wait.len() < need {
            let n = self.wait.len();
            self.wait.resize(need + 2 * HOP, 0.0);
            more(&mut self.wait[n..]);
        }
        let to = if plain { self.at } else { self.best(self.ideal as usize) };
        for i in 0..HOP {
            let f = self.fade[i];
            for c in 0..2 {
                let old = self.wait[(self.at + i) * 2 + c];
                let new = self.wait[(to + i) * 2 + c];
                self.out[i * 2 + c] = old + (new - old) * f;
            }
        }
        self.at = to + HOP;
        self.ideal += HOP as f64 * speed as f64;
        self.fresh = false;
    }

    /// The start near `ideal` that sounds most like what would come next.
    fn best(&self, ideal: usize) -> usize {
        let like = |start: usize, skip: usize| {
            let (mut both, mut size) = (0.0f32, 1e-6f32);
            for i in (0..HOP).step_by(skip) {
                let (a, b) = ((self.at + i) * 2, (start + i) * 2);
                let x = self.wait[a] + self.wait[a + 1];
                let y = self.wait[b] + self.wait[b + 1];
                both += x * y;
                size += y * y;
            }
            both / libm::sqrtf(size)
        };
        let pick = |from: usize, to: usize, by: usize, skip: usize| {
            let mut top = (f32::MIN, from);
            for s in (from..=to).step_by(by) {
                let v = like(s, skip);
                if v > top.0 {
                    top = (v, s);
                }
            }
            top.1
        };
        let near = pick(ideal.saturating_sub(REACH), ideal + REACH, 6, 6);
        pick(near.saturating_sub(6), near + 6, 1, 2)
    }
}
