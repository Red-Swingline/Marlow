//! The work behind the screen. The threads share one `Shared`: the feeder reads
//! and decodes the open book ahead of time (`Feed::step`), the sound thread runs
//! `Deck::fill`, the librarian makes cards and saves places, the finder looks
//! books up, and the web thread takes uploads. The screen only ever leaves notes for them.
use crate::{
    feed::{Ask, Line, Tap},
    folder,
    limit::Limiter,
    options,
    m4b::Chapter,
    player::RATE,
    meta::{self, Found},
    shelf::{self, Card, Looked},
    stretch::{Stretch, HOP},
    tongue::Tongue,
    web::{Conn, Server, Store},
    Host,
};
use alloc::{format, string::String, sync::Arc, vec, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicU8, Ordering::Relaxed};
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
pub(crate) type Mutex<T> = SpinMutex<T, Nap>;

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
    /// How much louder, in dB.
    pub boost: AtomicU32,
    /// The language on the screen, for the upload page.
    pub tongue: AtomicU8,
    /// Time left in output samples, or NO_TIMER or CHAPTER_END.
    pub sleep: AtomicI64,
    /// Between the feeder and the sound thread; also which book is open.
    pub(crate) line: Mutex<Line>,
    /// Close the open book; false again once it is closed.
    pub(crate) shut: AtomicBool,
    // From the sound thread
    pub at: AtomicU64,
    pub ended: AtomicBool,
    pub slept: AtomicBool,
    /// Times the sound had to wait for the feeder, other than after a jump.
    pub dry: AtomicU32,
    /// The least sound that was ready while playing, in ms at normal speed.
    pub least: AtomicU32,
    // The library
    pub cards: Mutex<Vec<Arc<Card>>>,
    /// Whether the list on the card lacks something. It is deleted before a
    /// change and written again when things are quiet, so it is never wrong.
    /// Held while the list is written or deleted.
    stale: Mutex<bool>,
    /// When the last change was.
    changed: AtomicU64,
    pub scanned: AtomicBool,
    pub look_again: AtomicBool,
    /// Covers the screen would like, and the ones that have come.
    pub want: Mutex<Vec<String>>,
    pub covers: Mutex<Vec<(String, Vec<u8>)>>,
    pub places: Mutex<Option<Vec<u8>>>,
    /// The bookmarks, to be saved.
    pub marks: Mutex<Option<Vec<u8>>>,
    /// A book to delete, and whether that worked.
    pub(crate) erase: Mutex<Option<String>>,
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
        s.least.store(u32::MAX, Relaxed);
        s.look_again.store(true, Relaxed);
        s.online.store(true, Relaxed);
        s
    }
    pub fn open(&self, name: &str, at: u64) {
        let mut q = self.line.lock();
        q.ask(Ask::Open(name.into(), at));
        self.ended.store(false, Relaxed);
        self.at.store(at, Relaxed);
    }
    /// Deletes a book. It must not be the open one, unless `close`.
    pub fn erase(&self, name: &str, close: bool) {
        if close {
            self.play.store(false, Relaxed);
            let mut q = self.line.lock();
            q.ask(Ask::Shut);
            self.shut.store(true, Relaxed);
        }
        *self.erase.lock() = Some(name.into());
    }
    pub fn go(&self, at: u64) {
        let mut q = self.line.lock();
        (q.go, q.nudge) = (Some(at), 0);
    }
    pub fn nudge(&self, seconds: i64) {
        self.line.lock().nudge += seconds;
    }
    pub fn now(&self) -> Option<Arc<Now>> {
        self.line.lock().now.clone()
    }
}

/// Owned by the sound thread.
#[derive(Default)]
pub struct Deck {
    tap: Tap,
    stretch: Stretch,
    mix: Vec<f32>,
    limit: Limiter,
    /// Eases in and out so pausing doesn't click.
    level: f32,
    /// Pairs to wait for before going on.
    hold: usize,
}

impl Deck {
    /// The book's sample being heard.
    fn heard(&self) -> u64 {
        let rate = self.tap.now.as_ref().map_or(0, |n| n.rate) as u64;
        self.tap.at().saturating_sub(self.stretch.behind() as u64 * rate / RATE as u64)
    }
    fn fresh(&mut self) {
        self.stretch.reset();
        self.limit.reset();
        (self.level, self.hold) = (0.0, 0);
    }

    /// Fills `out` with stereo pairs at 48 kHz. Never waits for the card.
    pub fn fill(&mut self, s: &Shared, out: &mut [i16]) {
        let (moved, go, nudge) = self.tap.look(s);
        if moved {
            self.fresh();
        }
        let Some(now) = self.tap.now.clone() else { return out.fill(0) };
        let rate = now.rate as u64;

        if go.is_some() || nudge != 0 {
            let from = go.unwrap_or_else(|| self.heard());
            let to = (from as i64).saturating_add(nudge.saturating_mul(rate as i64)).clamp(0, now.length as i64 - 1);
            self.tap.jump(s, to as u64);
            self.fresh();
        }

        let playing = s.play.load(Relaxed);
        if !playing && self.level == 0.0 {
            let at = self.heard();
            self.tap.still(s, || s.at.store(at, Relaxed));
            return out.fill(0);
        }
        let speed = s.speed.load(Relaxed).clamp(50, 300) as f32 / 100.0;
        // Everything this call can take, so the sound never stops halfway.
        let need = (((out.len() / 2 / HOP + 2) as f32 * speed) as usize + 9) * HOP;
        let (ready, last) = self.tap.ready(s);
        if self.level > 0.0 {
            s.least.fetch_min((ready / (RATE as usize / 1000)) as u32, Relaxed);
        }
        if !last && ready < need.max(self.hold) {
            if playing && self.level > 0.0 {
                s.dry.fetch_add(1, Relaxed);
                self.hold = RATE as usize; // one longer wait, not many short ones
            }
            self.level = 0.0;
            return out.fill(0);
        }
        self.hold = 0;
        self.mix.resize(out.len(), 0.0);
        let tap = &mut self.tap;
        self.stretch.fill(speed, &mut self.mix, |b| tap.read(s, b));
        self.limit.run(libm::powf(10.0, s.boost.load(Relaxed) as f32 / 20.0), &mut self.mix);
        let at = self.heard();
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
                self.tap.still(s, || {
                    s.play.store(false, Relaxed);
                    s.sleep.store(NO_TIMER, Relaxed);
                    s.slept.store(true, Relaxed);
                });
                self.level = 0.0;
                if chapter {
                    let end = now.chapter_end(now.chapter_at(s.at.load(Relaxed))).min(now.length - 1);
                    self.tap.jump(s, end);
                    return self.fresh();
                }
            } else if !chapter {
                // The screen may have changed the timer meanwhile; then its word stands.
                let _ = s.sleep.compare_exchange(left, left - frames, Relaxed, Relaxed);
            }
        }
        let done = self.tap.ended && at + rate >= now.length.saturating_sub(rate);
        self.tap.still(s, || {
            if done {
                s.play.store(false, Relaxed);
                s.ended.store(true, Relaxed);
            }
            s.at.store(if done { now.length } else { at }, Relaxed);
        });
    }
}

fn save_places<H: Host>(s: &Shared, host: &H) -> bool {
    let (places, marks) = (s.places.lock().take(), s.marks.lock().take());
    let any = places.is_some() || marks.is_some();
    if let Some(b) = places {
        host.save(shelf::PLACES, &b);
    }
    if let Some(b) = marks {
        host.save(options::MARKS, &b);
    }
    any
}

/// The librarian: finds books, makes their cards, saves places. Returns
/// whether there may be more to do right away.
pub fn librarian<H: Host>(s: &Shared, host: &H) -> bool {
    if errand(s, host) {
        return true;
    }
    if s.look_again.swap(false, Relaxed) {
        let mut all = host.list("");
        folder::rescue(host, &mut all);
        let names = folder::books(all);
        let here = |n: &String| names.binary_search(n).is_ok();
        let first = !s.scanned.load(Relaxed) && s.cards.lock().is_empty();
        if first {
            // Show what was here last time at once, then check it.
            match host.load(shelf::LIST).and_then(|b| shelf::unpack_list(&b)) {
                Some(list) => *s.cards.lock() = list.into_iter().filter(|c| here(&c.name)).map(Arc::new).collect(),
                None => stale(s, host),
            }
        }
        s.cards.lock().retain(|c| here(&c.name));
        let mut known: Vec<(String, u64)> = s.cards.lock().iter().map(|c| (c.name.clone(), c.size)).collect();
        known.sort_unstable();
        for n in &names {
            if s.quit.load(Relaxed) {
                return false;
            }
            while errand(s, host) {} // a big library takes a while
            let had = known.binary_search_by(|k| k.0.cmp(n)).ok().map(|i| known[i].1);
            if had.is_some() && !first {
                continue;
            }
            let Some(f) = folder::source(host, n) else { continue };
            let size = f.size;
            if had == Some(size) {
                continue;
            }
            // New, or another file under the same name.
            stale(s, host);
            s.cards.lock().retain(|c| c.name != *n);
            let card = match shelf::load_card(host, n, size) {
                Some(c) => c,
                None => {
                    let made = shelf::make_card(host, n, f, &mut || {
                        while errand(s, host) {}
                        !s.quit.load(Relaxed)
                    });
                    let Some((c, px)) = made else { continue };
                    if c.problem != Some(shelf::NO_ROOM) {
                        shelf::save_card(host, &c, &px);
                    }
                    c
                }
            };
            s.cards.lock().push(Arc::new(card));
        }
        s.scanned.store(true, Relaxed);
        return true;
    }
    if host.micros() > s.changed.load(Relaxed) + 3_000_000 {
        save_list(s, host);
    }
    false
}

/// Call before and after changing a card.
fn stale<H: Host>(s: &Shared, host: &H) {
    let mut stale = s.stale.lock();
    if !*stale {
        host.delete_own(shelf::LIST);
        // In case the power went during a save.
        host.delete_own(&format!("{}.new", shelf::LIST));
        *stale = true;
    }
    s.changed.store(host.micros(), Relaxed);
}

/// Writes the list if it needs it. Also call it as the app closes, when the
/// other threads have stopped.
pub fn save_list<H: Host>(s: &Shared, host: &H) {
    let mut stale = s.stale.lock();
    if *stale && s.scanned.load(Relaxed) {
        let all = s.cards.lock().clone();
        *stale = !host.save(shelf::LIST, &shelf::pack_list(all.iter().map(|c| &**c)));
        s.changed.store(host.micros(), Relaxed);
    }
}

/// Deletes a book and what Marlow kept about it, except its place.
fn erase<H: Host>(s: &Shared, host: &H, name: &str) -> bool {
    // The card can't delete an open file, so the feeder closes it first.
    for _ in 0..40 {
        if !s.shut.load(Relaxed) {
            break;
        }
        host.rest();
    }
    let Some(size) = folder::source(host, name).map(|f| f.size) else { return false };
    // Another thread may be reading it for a moment.
    let delete = |name: &str| (0..20).any(|i| {
        if i > 0 {
            host.rest();
        }
        host.delete_book(name)
    });
    let gone = if name.ends_with('/') {
        let (files, pictures) = folder::members(host, name);
        // The rest of the folder is not ours; it stays, and so does the folder.
        let gone = files.iter().all(|f| delete(f));
        if gone && host.list(name).len() == pictures.len() {
            pictures.iter().for_each(|p| { host.delete_book(p); });
            let mut dirs: Vec<&str> = files.iter().chain(&pictures).filter_map(|f| Some(&f[..=f.rfind('/')?])).collect();
            dirs.sort_unstable();
            dirs.dedup();
            // The inner ones first.
            dirs.iter().rev().for_each(|d| { host.delete_book(d); });
            host.delete_book(name);
        }
        gone
    } else {
        delete(name)
    };
    if gone {
        s.cards.lock().retain(|c| c.name != name);
        stale(s, host);
        host.delete_own(&shelf::cover_key(name, size));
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
        let size = s.cards.lock().iter().find(|c| c.name == name).map(|c| c.size);
        let px = size.and_then(|n| shelf::load_cover(host, &name, n));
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
    let mut px = Vec::new();
    if !new.cover {
        if let Some(p) = art.and_then(|u| host.fetch(&u, 4 << 20).ok()).and_then(|b| shelf::picture(&b)) {
            (new.cover, new.tint) = (true, shelf::tint(&p));
            px = p;
        }
    }
    // The book may have been deleted meanwhile.
    if !s.cards.lock().iter().any(|c| c.name == card.name) {
        return;
    }
    stale(s, host);
    shelf::save_card(host, &new, &px);
    if let Some(c) = s.cards.lock().iter_mut().find(|c| c.name == card.name) {
        *c = Arc::new(new);
    }
    stale(s, host);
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
            server.tongue = Tongue(s.tongue.load(Relaxed));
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
