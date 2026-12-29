//! The work behind the screen. Three threads share one `Shared`: the sound
//! thread runs `Deck::fill`, the librarian reads books and saves places, and
//! the web thread takes uploads. The screen only ever leaves notes for them.
use crate::{
    m4b::{Chapter, Error},
    player::{Player, RATE},
    meta::{self, Found},
    shelf::{self, Card, Looked},
    stretch::Stretch,
    web::{safe_name, Conn, Server, Store},
    Host, Source,
};
use alloc::{format, string::String, sync::Arc, vec, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use spin::{mutex::spin::SpinMutex, relax::RelaxStrategy, Once};

/// How a thread naps while another holds a lock. On the Switch a thread that
/// only spins would keep a less important one on its core from ever letting go.
pub static NAP: Once<fn()> = Once::new();
pub struct Nap;
impl RelaxStrategy for Nap {
    fn relax() {
        match NAP.get() {
            Some(nap) => nap(),
            None => core::hint::spin_loop(),
        }
    }
}
type Mutex<T> = SpinMutex<T, Nap>;

/// The sleep timer's last seconds fade out.
const FADE: i64 = 20 * RATE as i64;
pub const NO_TIMER: i64 = -1;
pub const CHAPTER_END: i64 = -2;

#[derive(Default)]
pub struct Shared {
    pub quit: AtomicBool,
    // To the sound thread
    pub play: AtomicBool,
    pub speed: AtomicU32,
    /// Seconds to move, added up until it is done.
    nudge: AtomicI64,
    /// Where to go, plus one; 0 is nowhere.
    go: AtomicU64,
    /// Time left in output samples, or NO_TIMER or CHAPTER_END.
    pub sleep: AtomicI64,
    open: Mutex<Option<(String, u64)>>,
    /// Close the open book; false again once it is closed.
    shut: AtomicBool,
    // From the sound thread
    pub at: AtomicU64,
    pub ended: AtomicBool,
    pub slept: AtomicBool,
    pub now: Mutex<Option<Arc<Now>>>,
    // The library
    pub cards: Mutex<Vec<Arc<Card>>>,
    pub scanned: AtomicBool,
    pub look_again: AtomicBool,
    /// Covers the screen would like, and the ones that have come.
    pub want: Mutex<Vec<String>>,
    pub covers: Mutex<Vec<(String, Vec<u8>)>>,
    pub places: Mutex<Option<Vec<u8>>>,
    /// A book to delete, and whether that worked.
    erase: Mutex<Option<String>>,
    pub erased: Mutex<Option<bool>>,
    /// Look books up online.
    pub online: AtomicBool,
    /// A search typed on the screen, and its answer; Err says what went wrong.
    pub asked: Mutex<Option<String>>,
    pub answer: Mutex<Option<Result<Vec<Found>, String>>>,
    /// Failed lookups in a row, and when to try again on our own.
    fails: AtomicU32,
    /// Why the last lookup failed.
    pub trouble: Mutex<Option<String>>,
    retry_at: AtomicU64,
    /// The details chosen for a book.
    pub picked: Mutex<Option<(String, Found)>>,
    // Uploads
    pub web_on: AtomicBool,
    pub pin: AtomicU32,
    pub uploads: Mutex<Vec<Upload>>,
}

/// The open book.
pub struct Now {
    pub name: String,
    pub rate: u32,
    pub length: u64,
    pub chapters: Vec<Chapter>,
}
impl Now {
    pub fn chapter_at(&self, at: u64) -> usize {
        self.chapters.partition_point(|c| c.start <= at).saturating_sub(1)
    }
    pub fn chapter_end(&self, i: usize) -> u64 {
        self.chapters.get(i + 1).map_or(self.length, |c| c.start)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Upload {
    pub name: String,
    pub got: u64,
    pub size: u64,
    pub done: bool,
}

impl Shared {
    pub fn new() -> Self {
        let s = Shared::default();
        s.speed.store(100, Relaxed);
        s.sleep.store(NO_TIMER, Relaxed);
        s.look_again.store(true, Relaxed);
        s.online.store(true, Relaxed);
        s
    }
    pub fn open(&self, name: &str, at: u64) {
        self.go.store(0, Relaxed);
        self.nudge.store(0, Relaxed);
        self.ended.store(false, Relaxed);
        *self.now.lock() = None;
        self.at.store(at, Relaxed);
        *self.open.lock() = Some((name.into(), at));
    }
    /// Deletes a book. It must not be the open one, unless `close`.
    pub fn erase(&self, name: &str, close: bool) {
        if close {
            self.play.store(false, Relaxed);
            *self.open.lock() = None;
            self.shut.store(true, Relaxed);
        }
        *self.erase.lock() = Some(name.into());
    }
    pub fn go(&self, at: u64) {
        self.nudge.store(0, Relaxed);
        self.go.store(at + 1, Relaxed);
    }
    pub fn nudge(&self, seconds: i64) {
        self.nudge.fetch_add(seconds, Relaxed);
    }
    pub fn now(&self) -> Option<Arc<Now>> {
        self.now.lock().clone()
    }
}

/// Owned by the sound thread.
pub struct Deck<H: Host> {
    player: Option<Player<H::File>>,
    now: Option<Arc<Now>>,
    stretch: Stretch,
    mix: Vec<f32>,
    /// Eases in and out so pausing doesn't click.
    level: f32,
}
impl<H: Host> Default for Deck<H> {
    fn default() -> Self {
        Deck { player: None, now: None, stretch: Stretch::default(), mix: Vec::new(), level: 0.0 }
    }
}

impl<H: Host> Deck<H> {
    /// Fills `out` with stereo pairs at 48 kHz. Never waits for the screen.
    pub fn fill(&mut self, s: &Shared, host: &H, out: &mut [i16]) {
        if s.shut.load(Relaxed) {
            (self.player, self.now, self.level) = (None, None, 0.0);
            self.stretch.reset();
            *s.now.lock() = None;
            s.shut.store(false, Relaxed);
        }
        let new = s.open.try_lock().and_then(|mut o| o.take());
        if let Some((name, at)) = new {
            self.player = None; // give the memory back first
            self.level = 0.0;
            self.stretch.reset();
            let p = host.open(&name).and_then(|mut f| {
                let b = shelf::open(host, &name, &mut f);
                if matches!(b, Err(Error::NeedsScan)) {
                    // Its index is gone: have the librarian make the card again.
                    host.save(&shelf::key(&name, f.len()), b"");
                    s.cards.lock().retain(|c| c.name != name);
                    s.look_again.store(true, Relaxed);
                }
                Player::new(b.ok()?, f).ok()
            });
            self.now = p.as_ref().map(|p| {
                Arc::new(Now { name, rate: p.book.rate, length: p.book.length(), chapters: p.book.chapters.clone() })
            });
            self.player = p;
            if let Some(p) = &mut self.player {
                p.seek(at);
            }
            *s.now.lock() = self.now.clone();
        }
        let (Some(p), Some(now)) = (&mut self.player, &self.now) else { return out.fill(0) };
        let rate = now.rate as u64;
        let heard = |p: &Player<H::File>, st: &Stretch| p.at().saturating_sub(st.behind() as u64 * rate / RATE as u64);

        let go = s.go.swap(0, Relaxed);
        let nudge = s.nudge.swap(0, Relaxed);
        if go != 0 || nudge != 0 {
            let from = if go != 0 { go - 1 } else { heard(p, &self.stretch) };
            let to = (from as i64).saturating_add(nudge.saturating_mul(rate as i64)).clamp(0, now.length as i64 - 1);
            p.seek(to as u64);
            s.at.store(to as u64, Relaxed);
            self.stretch.reset();
            self.level = 0.0;
            s.ended.store(false, Relaxed);
        }

        let playing = s.play.load(Relaxed);
        if !playing && self.level == 0.0 {
            s.at.store(heard(p, &self.stretch), Relaxed);
            return out.fill(0);
        }
        self.mix.resize(out.len(), 0.0);
        let speed = s.speed.load(Relaxed).clamp(50, 300) as f32 / 100.0;
        self.stretch.fill(speed, &mut self.mix, |b| p.render(b));
        let at = heard(p, &self.stretch);
        let frames = (out.len() / 2) as i64;

        let mut left = s.sleep.load(Relaxed);
        let chapter = left == CHAPTER_END;
        if chapter {
            // Uses the chapter this piece began in, so it can't slip past.
            let c = now.chapter_at(s.at.load(Relaxed));
            left = (now.chapter_end(c).saturating_sub(at) as f32 / rate as f32 * RATE as f32 / speed) as i64;
        }
        let timed = left >= 0;
        let step = 1.0 / (RATE as f32 * 0.03);
        for (i, (o, m)) in out.chunks_exact_mut(2).zip(self.mix.chunks_exact(2)).enumerate() {
            self.level = if playing { (self.level + step).min(1.0) } else { (self.level - step).max(0.0) };
            // End of a chapter is a natural stop, so only fade its last half second.
            let fade = if chapter { RATE as i64 / 2 } else { FADE };
            let night = if timed { ((left - i as i64) as f32 / fade as f32).clamp(0.0, 1.0) } else { 1.0 };
            for (o, m) in o.iter_mut().zip(m) {
                *o = (m * self.level * night * 32767.0) as i16;
            }
        }
        if timed && playing {
            if left <= frames {
                s.play.store(false, Relaxed);
                s.sleep.store(NO_TIMER, Relaxed);
                s.slept.store(true, Relaxed);
                self.level = 0.0;
                if chapter {
                    p.seek(now.chapter_end(now.chapter_at(s.at.load(Relaxed))).min(now.length - 1));
                    self.stretch.reset();
                }
            } else if !chapter {
                // The screen may have changed the timer meanwhile; then its word stands.
                let _ = s.sleep.compare_exchange(left, left - frames, Relaxed, Relaxed);
            }
        }
        if p.ended && at + rate >= now.length.saturating_sub(rate) {
            s.play.store(false, Relaxed);
            s.ended.store(true, Relaxed);
            s.at.store(now.length, Relaxed);
            return;
        }
        s.at.store(heard(p, &self.stretch), Relaxed);
    }
}

fn save_places<H: Host>(s: &Shared, host: &H) -> bool {
    let b = s.places.lock().take();
    b.is_some_and(|b| {
        host.save(shelf::PLACES, &b);
        true
    })
}

/// The librarian: finds books, makes their cards, saves places. Returns
/// whether there may be more to do right away.
pub fn librarian<H: Host>(s: &Shared, host: &H) -> bool {
    if errand(s, host) {
        return true;
    }
    if s.look_again.swap(false, Relaxed) {
        let mut names = host.list();
        names.retain(|n| safe_name(n).is_some());
        s.cards.lock().retain(|c| names.contains(&c.name));
        let known: Vec<String> = s.cards.lock().iter().map(|c| c.name.clone()).collect();
        for n in names.into_iter().filter(|n| !known.contains(n)) {
            if s.quit.load(Relaxed) {
                return false;
            }
            while errand(s, host) {} // a big library takes a while
            let Some(mut f) = host.open(&n) else { continue };
            let size = f.len();
            let key = shelf::key(&n, size);
            let mut card = match host.load(&key).and_then(|b| shelf::unpack(&n, &b)) {
                Some((c, _)) => c,
                None => {
                    let made = shelf::make_card(host, &n, &mut f, &mut || {
                        while errand(s, host) {}
                        !s.quit.load(Relaxed)
                    });
                    let Some((c, px)) = made else { continue };
                    host.save(&key, &shelf::pack(&c, &px));
                    c
                }
            };
            card.size = size;
            s.cards.lock().push(Arc::new(card));
        }
        s.scanned.store(true, Relaxed);
        return true;
    }
    false
}

/// Deletes a book and what Marlow kept about it, except its place.
fn erase<H: Host>(s: &Shared, host: &H, name: &str) -> bool {
    // The card can't delete an open file, so the sound thread closes it first.
    for _ in 0..40 {
        if !s.shut.load(Relaxed) {
            break;
        }
        host.rest();
    }
    let Some(size) = host.open(name).map(|mut f| f.len()) else { return false };
    // Another thread may be reading it for a moment.
    let gone = safe_name(name).is_some() && (0..20).any(|i| {
        if i > 0 {
            host.rest();
        }
        host.delete_book(name)
    });
    if gone {
        s.cards.lock().retain(|c| c.name != name);
        host.delete_own(&shelf::key(name, size));
        host.delete_own(&shelf::index_key(name, size));
    }
    gone
}

/// The small jobs that can't wait for a long one: places, deleting, covers.
fn errand<H: Host>(s: &Shared, host: &H) -> bool {
    if save_places(s, host) {
        return true;
    }
    let name = s.erase.lock().take();
    if let Some(name) = name {
        let gone = erase(s, host, &name);
        *s.erased.lock() = Some(gone);
        return true;
    }
    let want = s.want.lock().pop();
    if let Some(name) = want {
        let px = host.open(&name).and_then(|mut f| {
            let b = host.load(&shelf::key(&name, f.len()))?;
            shelf::unpack(&name, &b).map(|c| c.1)
        });
        // Sent even when empty, so the screen stops asking.
        s.covers.lock().push((name, px.map(|p| shelf::rgba(&p)).unwrap_or_default()));
        return true;
    }
    false
}

const ODD: &str = "it sent something Marlow can't read";

/// Microseconds to wait after failure `n`: 30 s, doubling up to 32 min.
fn wait(n: u32) -> u64 {
    30_000_000 << n.min(6)
}

/// Looks books up in Audible's catalog: first whatever the screen asked for,
/// then any book that has no details yet. Returns false when there is nothing
/// to do, or no internet, so try again later.
pub fn finder<H: Host>(s: &Shared, host: &H) -> bool {
    let picked = s.picked.lock().take();
    if let Some((name, found)) = picked {
        let card = s.cards.lock().iter().find(|c| c.name == name).cloned();
        if let Some(c) = card {
            put_details(s, host, &c, Some(found));
        }
        return true;
    }
    let asked = s.asked.lock().take();
    if let Some(words) = asked {
        let found = host.fetch(&meta::search(&words), 1 << 20).and_then(|p| meta::list(&p).ok_or_else(|| ODD.into()));
        *s.trouble.lock() = found.as_ref().err().cloned();
        if found.is_ok() {
            s.fails.store(0, Relaxed);
            s.retry_at.store(0, Relaxed);
        }
        // A newer question may have come meanwhile; its answer is on the way.
        if s.asked.lock().is_none() {
            *s.answer.lock() = Some(found);
        }
        return true;
    }
    if !s.online.load(Relaxed) || !s.scanned.load(Relaxed) || host.micros() < s.retry_at.load(Relaxed) {
        return false;
    }
    let next = s.cards.lock().iter().find(|c| c.problem.is_none() && c.looked == Looked::NotYet).cloned();
    let Some(card) = next else { return false };
    let mut found = None;
    for url in meta::searches(&card) {
        // No page, or not the catalog's kind (a hotel's sign-in page, say).
        let f = host.fetch(&url, 1 << 20).and_then(|p| meta::choose(&card, &p).ok_or_else(|| ODD.into()));
        *s.trouble.lock() = f.as_ref().err().cloned();
        let Ok(f) = f else {
            let n = s.fails.fetch_add(1, Relaxed);
            s.retry_at.store(host.micros() + wait(n), Relaxed);
            return false;
        };
        s.fails.store(0, Relaxed);
        found = f;
        if found.is_some() {
            break;
        }
    }
    put_details(s, host, &card, found);
    true
}

fn put_details<H: Host>(s: &Shared, host: &H, card: &Card, found: Option<Found>) {
    let mut new = card.clone();
    new.looked = Looked::Nothing;
    let art = found.and_then(|f| f.fill(&mut new));
    if let Some(size) = host.open(&card.name).map(|mut f| f.len()) {
        let key = shelf::key(&card.name, size);
        let mut px = host.load(&key).and_then(|b| shelf::unpack(&card.name, &b)).map(|c| c.1).unwrap_or_default();
        if !new.cover {
            if let Some(p) = art.and_then(|u| host.fetch(&u, 4 << 20).ok()).and_then(|b| shelf::picture(&b)) {
                (px, new.cover) = (p, true);
            }
        }
        host.save(&key, &shelf::pack(&new, &px));
    }
    if let Some(c) = s.cards.lock().iter_mut().find(|c| c.name == card.name) {
        *c = Arc::new(new);
    }
}

/// Where uploads come from. `next` waits a moment for a browser that has
/// something to say.
pub trait Net {
    type Conn: Conn;
    fn next(&mut self) -> Option<Self::Conn>;
}

/// Tells the screen how each upload is going.
struct Watch<'a, S>(S, &'a Shared);
impl<S: Store> Store for Watch<'_, S> {
    fn size(&mut self, n: &str) -> Option<u64> {
        self.0.size(n)
    }
    fn free(&mut self) -> u64 {
        self.0.free()
    }
    fn append(&mut self, part: &str, d: &[u8]) -> bool {
        let ok = self.0.append(part, d);
        let told = (|| {
            let (name, tail) = part.strip_suffix(".part")?.rsplit_once('.')?;
            Some((name, tail.split_once('-')?.0.parse::<u64>().ok()?))
        })();
        if let (true, Some((name, size))) = (ok, told) {
            let got = self.0.size(part).unwrap_or(0);
            let mut u = self.1.uploads.lock();
            match u.iter_mut().find(|u| u.name == name) {
                Some(u) => (u.got, u.size, u.done) = (got, size, false),
                None => u.push(Upload { name: name.into(), got, size, done: false }),
            }
        }
        ok
    }
    fn finish(&mut self, part: &str, name: &str) -> Result<(), &'static str> {
        let r = self.0.finish(part, name);
        let mut u = self.1.uploads.lock();
        match r {
            Ok(()) => {
                u.iter_mut().filter(|u| u.name == name).for_each(|u| u.done = true);
                self.1.look_again.store(true, Relaxed);
            }
            Err(_) => u.retain(|u| u.name != name),
        }
        r
    }
}

/// The web thread, while uploads are on. Returns when they are turned off.
pub fn serve<H: Host>(s: &Shared, host: &H, net: &mut impl Net, mut store: impl FnMut() -> alloc::boxed::Box<dyn Store>) {
    let new_pin = || {
        let pin = (host.random() % 1_000_000) as u32;
        s.pin.store(pin, Relaxed);
        Server::new(format!("{pin:06}"))
    };
    let mut server = new_pin();
    let mut buf = vec![0u8; 1 << 20];
    while s.web_on.load(Relaxed) && !s.quit.load(Relaxed) {
        if let Some(mut c) = net.next() {
            server.handle(&mut c, &mut Watch(store(), s), &mut buf);
            if server.locked() {
                server = new_pin();
            }
        }
    }
}
impl Store for alloc::boxed::Box<dyn Store> {
    fn size(&mut self, n: &str) -> Option<u64> { (**self).size(n) }
    fn free(&mut self) -> u64 { (**self).free() }
    fn append(&mut self, n: &str, d: &[u8]) -> bool { (**self).append(n, d) }
    fn finish(&mut self, p: &str, n: &str) -> Result<(), &'static str> { (**self).finish(p, n) }
}
