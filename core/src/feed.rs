//! Reading ahead. The feeder thread is the only one that reads the open book:
//! it decodes some seconds in advance into a `Line`, and the sound thread
//! takes the finished sound from there. So a slow card is not heard.
use crate::{engine::*, folder::{self, Whole}, m4b::Error, player::{Player, RATE}, shelf, Host};
use alloc::{collections::VecDeque, string::String, sync::Arc, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

/// Stereo pairs in a piece, 85 ms.
const PIECE: usize = 4096;
/// Pairs to keep ready: 16 seconds at normal speed. Filled in one go when
/// half of it is gone, so the card and the processor can rest in between.
pub const FULL: usize = 16 * RATE as usize;

pub(crate) enum Ask {
    Open(String, u64),
    Go(u64),
    Shut,
}

struct Piece {
    /// The book's sample it starts at.
    at: u64,
    sound: Vec<f32>,
}

/// What the two threads share. Its lock is only held to move things in and out.
#[derive(Default)]
pub(crate) struct Line {
    /// Goes up with every jump and every new book. Whatever was made for an
    /// older turn is thrown away.
    turn: u64,
    from: u64,
    ask: Option<Ask>,
    /// Where the screen wants to go in this book, and seconds to move, added
    /// up until the sound thread sees them.
    pub go: Option<u64>,
    pub nudge: i64,
    pub now: Option<Arc<Now>>,
    pieces: VecDeque<Piece>,
    /// The book ends with the last piece.
    last: bool,
    /// Used pieces, to fill again.
    spare: Vec<Vec<f32>>,
}
impl Line {
    pub fn ask(&mut self, a: Ask) {
        self.from = match a { Ask::Open(_, at) | Ask::Go(at) => at, Ask::Shut => 0 };
        if !matches!(a, Ask::Go(_)) {
            self.now = None;
            (self.go, self.nudge) = (None, 0);
        }
        self.ask = Some(a);
        self.turn += 1;
        self.last = false;
        while let Some(p) = self.pieces.pop_front() {
            self.spare.push(p.sound);
        }
    }
}

/// Owned by the feeder thread.
pub struct Feed<H: Host> {
    player: Option<Player<Whole<H::File>>>,
    turn: u64,
    full: bool,
}
impl<H: Host> Default for Feed<H> {
    fn default() -> Self {
        Feed { player: None, turn: 0, full: false }
    }
}
impl<H: Host> Feed<H> {
    /// Does what was asked, or makes one more piece. False when there is
    /// nothing to do for now.
    pub fn step(&mut self, s: &Shared, host: &H) -> bool {
        let (ask, turn) = {
            let mut q = s.line.lock();
            (q.ask.take(), q.turn)
        };
        if let Some(ask) = ask {
            (self.turn, self.full) = (turn, false);
            if let Ask::Go(at) = ask {
                if let Some(p) = &mut self.player {
                    p.seek(at);
                }
                return true;
            }
            self.player = None; // give the memory back first
            {
                let q = s.line.lock();
                if q.turn == turn {
                    s.shut.store(false, Relaxed);
                }
            }
            if let Ask::Open(name, at) = ask {
                self.open(s, host, name, at);
            }
            return true;
        }
        let Some(p) = &mut self.player else { return false };
        let mut sound = {
            let mut q = s.line.lock();
            let ready = q.pieces.len() * PIECE;
            if q.turn != self.turn {
                return true;
            }
            self.full = ready >= if self.full { FULL / 2 } else { FULL };
            if q.last || self.full {
                return false;
            }
            q.spare.pop().unwrap_or_default()
        };
        sound.resize(PIECE * 2, 0.0);
        let at = p.at();
        p.render(&mut sound);
        let mut q = s.line.lock();
        if q.turn == self.turn {
            q.last = p.ended;
            q.pieces.push_back(Piece { at, sound });
        } else {
            q.spare.push(sound);
        }
        true
    }

    fn open(&mut self, s: &Shared, host: &H, name: String, at: u64) {
        self.player = folder::source(host, &name).and_then(|mut f| {
            let b = shelf::open(host, &name, &mut f);
            if matches!(b, Err(Error::NeedsScan)) {
                // Its index is gone: have the librarian make the card again.
                host.save(&shelf::key(&name, f.size), b"");
                s.cards.lock().retain(|c| c.name != name);
                s.look_again.store(true, Relaxed);
            }
            Player::new(b.ok()?, f).ok()
        });
        let Some(p) = &mut self.player else { return };
        p.seek(at);
        let now = Arc::new(Now { name, rate: p.book.rate, length: p.book.length(), chapters: p.book.chapters.clone() });
        let mut q = s.line.lock();
        if q.turn == self.turn {
            q.now = Some(now);
        }
    }
}

/// The sound thread's end of the line.
#[derive(Default)]
pub(crate) struct Tap {
    pub turn: u64,
    pub now: Option<Arc<Now>>,
    /// The piece being used, and how many of its pairs have been.
    piece: Vec<f32>,
    used: usize,
    at: u64,
    pub ended: bool,
}
impl Tap {
    /// Catches up with the line: whether it has moved elsewhere, and, once
    /// the book is open, where to go in it and how far to move.
    pub fn look(&mut self, s: &Shared) -> (bool, Option<u64>, i64) {
        let mut q = s.line.lock();
        let moved = q.turn != self.turn;
        if moved {
            self.moved(&mut q);
        }
        if self.now.is_none() {
            self.now = q.now.clone();
        }
        if self.now.is_none() {
            return (moved, None, 0);
        }
        (moved, q.go.take(), core::mem::take(&mut q.nudge))
    }
    fn moved(&mut self, q: &mut Line) {
        (self.turn, self.at, self.used, self.ended) = (q.turn, q.from, 0, false);
        self.now = q.now.clone();
        let old = core::mem::take(&mut self.piece);
        if !old.is_empty() {
            q.spare.push(old);
        }
    }
    /// Jumps, unless another book was opened meanwhile.
    pub fn jump(&mut self, s: &Shared, to: u64) {
        let mut q = s.line.lock();
        if q.turn == self.turn {
            q.ask(Ask::Go(to));
            self.moved(&mut q);
            s.at.store(to, Relaxed);
            s.ended.store(false, Relaxed);
        }
    }
    /// Does `f` only if the screen hasn't opened something else.
    pub fn still(&self, s: &Shared, f: impl FnOnce()) {
        let q = s.line.lock();
        if q.turn == self.turn {
            f();
        }
    }
    /// Pairs ready to use, and whether the book ends with them.
    pub fn ready(&self, s: &Shared) -> (usize, bool) {
        let q = s.line.lock();
        (q.pieces.len() * PIECE + self.piece.len() / 2 - self.used, q.last)
    }
    /// The book's sample that comes next.
    pub fn at(&self) -> u64 {
        let Some(n) = &self.now else { return self.at };
        (self.at + self.used as u64 * n.rate as u64 / RATE as u64).min(n.length)
    }
    /// Fills `out`; silence once there is no more.
    pub fn read(&mut self, s: &Shared, mut out: &mut [f32]) {
        while !out.is_empty() {
            let rest = &self.piece[self.used * 2..];
            if rest.is_empty() {
                let mut q = s.line.lock();
                let next = if q.turn == self.turn { q.pieces.pop_front() } else { None };
                let Some(p) = next else {
                    self.ended = q.last && q.turn == self.turn;
                    drop(q);
                    return out.fill(0.0);
                };
                let old = core::mem::replace(&mut self.piece, p.sound);
                if !old.is_empty() {
                    q.spare.push(old);
                }
                (self.at, self.used) = (p.at, 0);
                continue;
            }
            let n = rest.len().min(out.len());
            out[..n].copy_from_slice(&rest[..n]);
            out = &mut out[n..];
            self.used += n / 2;
        }
    }
}
