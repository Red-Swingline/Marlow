//! The screens. Everything is drawn from scratch each frame; what can be
//! touched is noted down while drawing.
use crate::{
    headset::{Headset, Press},
    draw::*,
    engine::*,
    meta::{self, Found},
    order::{self, By, Shelves, HEAD, ROW},
    shelf::{self, Card, Looked, Place, COVER},
    Host,
};
use alloc::{format, string::String, sync::Arc, vec, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

pub const A: u32 = 1;
pub const B: u32 = 1 << 1;
pub const X: u32 = 1 << 2;
pub const Y: u32 = 1 << 3;
pub const L: u32 = 1 << 4;
pub const R: u32 = 1 << 5;
pub const ZL: u32 = 1 << 6;
pub const ZR: u32 = 1 << 7;
pub const PLUS: u32 = 1 << 8;
pub const MINUS: u32 = 1 << 9;
pub const LEFT: u32 = 1 << 10;
pub const RIGHT: u32 = 1 << 11;
pub const UP: u32 = 1 << 12;
pub const DOWN: u32 = 1 << 13;
const REPEATS: u32 = LEFT | RIGHT | UP | DOWN | ZL | ZR;

const NIGHT: Rgba = rgb(0x0a0f20);
const DUSK: Rgba = rgb(0x1c2850);
const INK: Rgba = rgb(0xe6ebf8);
const DIM: Rgba = rgb(0x97a3c4);
const FAINT: Rgba = rgb(0x33406a);
const LAMP: Rgba = rgb(0xffc35a);
const WARN: Rgba = rgb(0xff9a86);

/// Remembers how the library was laid out.
const VIEW: &str = "shelf.txt";
/// Covers kept ready to draw.
pub const SLOTS: usize = 30;
const CELL: f32 = 180.0;
const PITCH: f32 = 204.0;
const GRID_X: f32 = 432.0;
const GRID_Y: f32 = 112.0;
/// How long the way back is offered after a jump.
const BACK: u64 = 20_000_000;
const ROAD: f32 = 556.0;
const ROAD_X: f32 = 100.0;
const ROAD_W: f32 = 1020.0;

#[derive(Default, Clone, Copy)]
pub struct Input {
    pub held: u32,
    pub touch: Option<(f32, f32)>,
    /// 0 to 100, or below 0 if there is none.
    pub battery: f32,
    pub charging: bool,
    pub ip: [u8; 4],
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen {
    Library,
    Player,
    Chapters,
    Details,
    Delete,
    Find,
    Add,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Key(u32),
    Item(usize),
    /// A way to lay out the library.
    Tab(By),
    Road,
}

/// Room for one cover.
#[derive(Default, Clone)]
struct Slot {
    /// Whose cover; empty if free.
    name: String,
    /// When it was last on screen or about to be, and which of the two.
    wanted: u64,
    soon: bool,
    /// When it came on screen.
    since: u64,
    /// When the cover came; 0 is not yet.
    came: u64,
}

pub struct App {
    pub canvas: Canvas,
    pub screen: Screen,
    pub quit: bool,
    /// The screen should be off.
    pub dark: bool,
    /// Ask the person to type: a heading, and what is there already.
    pub ask: Option<(String, String)>,
    places: Vec<Place>,
    saved_at: u64,
    unsaved: bool,
    cards: Vec<Arc<Card>>,
    /// What the library shows of them; `focus` is a place in it.
    shelves: Shelves,
    by: By,
    /// Only books with these words, unless empty.
    only: String,
    /// A big letter that shows for a moment.
    big: Option<(String, u64)>,
    focus: usize,
    scroll: f32,
    open: String,
    paused_at: u64,
    headset: Headset,
    note: Option<(String, u64)>,
    // Lists on the other screens
    pick: usize,
    lines: usize,
    about: String,
    from: Screen,
    words: String,
    hits: Option<Result<Vec<Found>, String>>,
    // Hands
    was: u32,
    again: u64,
    now: u64,
    before: u64,
    moved: u64,
    touching: Option<((f32, f32), (f32, f32), bool)>,
    acts: Vec<([f32; 4], Act)>,
    /// Where on the road the car is held.
    drag: Option<f32>,
    /// Where the last jump was from, and when it was.
    back: Option<(u64, u64)>,
    /// The library as it last came, to see when it changes.
    seen: Vec<Arc<Card>>,
    slots: Vec<Slot>,
    drive: f32,
    input: Input,
}

fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}
fn long(seconds: u64) -> String {
    let m = ((seconds + 30) / 60).max(1);
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}
fn bytes(n: u64) -> String {
    if n >= 1_000_000_000 { format!("{:.1} GB", n as f64 / 1e9) } else { format!("{} MB", (n / 1_000_000).max(1)) }
}
/// The same book as another kind of file.
fn twins(a: &Card, b: &Card) -> bool {
    a.title == b.title && a.kind() != b.kind()
}
/// A finger higher up moves the car more slowly, for finding an exact place.
fn fine(y: f32) -> f32 {
    match ROAD - y { d if d < 90.0 => 1.0, d if d < 220.0 => 0.25, _ => 0.05 }
}
/// Steady nonsense from a number, 0 to 1.
fn dice(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9e3779b9) ^ 0x5bd1e995;
    x = (x ^ x >> 15).wrapping_mul(0x85ebca6b);
    x = (x ^ x >> 13).wrapping_mul(0xc2b2ae35);
    ((x ^ x >> 16) & 0xffff) as f32 / 65535.0
}

impl App {
    pub fn new(host: &impl Host, s: &Shared) -> Self {
        let places = shelf::load_places(host);
        s.online.store(host.load("offline").is_none_or(|b| b.is_empty()), Relaxed);
        App {
            canvas: Canvas::default(),
            screen: Screen::Library,
            quit: false,
            dark: false,
            ask: None,
            places,
            saved_at: 0,
            unsaved: false,
            cards: vec![],
            shelves: Shelves::default(),
            by: host.load(VIEW).and_then(|b| By::ALL.into_iter().find(|v| v.name().as_bytes() == b)).unwrap_or_default(),
            only: String::new(),
            big: None,
            focus: 0,
            scroll: 0.0,
            open: String::new(),
            paused_at: 0,
            headset: Headset::default(),
            note: None,
            pick: 0,
            lines: 0,
            about: String::new(),
            from: Screen::Library,
            words: String::new(),
            hits: None,
            was: 0,
            again: 0,
            now: 0,
            before: 0,
            moved: 0,
            touching: None,
            acts: vec![],
            drag: None,
            back: None,
            slots: vec![Slot::default(); SLOTS],
            seen: Vec::new(),
            drive: 0.0,
            input: Input::default(),
        }
    }

    /// Whether anything needs the machine kept awake.
    pub fn busy(&self, s: &Shared) -> bool {
        s.play.load(Relaxed) || s.web_on.load(Relaxed)
    }
    /// Nothing is moving quickly, so fewer frames will do.
    pub fn calm(&self) -> bool {
        self.now.saturating_sub(self.moved) > 1_500_000
    }

    /// Someone finished typing; None if they changed their mind.
    pub fn typed(&mut self, s: &Shared, words: Option<String>) {
        let words = words.map(|w| String::from(w.trim()));
        if self.screen == Screen::Library {
            if let Some(w) = words {
                self.only = w;
                self.arrange();
                self.focus = 0;
            }
        } else if let Some(w) = words.filter(|w| !w.is_empty()) {
            self.search(s, w);
        }
        self.moved = self.now;
    }
    fn search(&mut self, s: &Shared, words: String) {
        *s.answer.lock() = None;
        *s.asked.lock() = Some(words.clone());
        (self.words, self.hits, self.pick, self.scroll) = (words, None, 0, 0.0);
    }

    fn place(&self, name: &str) -> Option<&Place> {
        self.places.iter().find(|p| p.name == name)
    }
    fn card(&self, name: &str) -> Option<&Arc<Card>> {
        self.cards.iter().find(|c| c.name == name)
    }

    /// Copies where the sound thread is into the open book's place.
    fn note_place(&mut self, s: &Shared) {
        let Some(now) = s.now().filter(|n| n.name == self.open) else { return };
        let (at, speed) = (s.at.load(Relaxed).min(now.length), s.speed.load(Relaxed));
        let done = s.ended.load(Relaxed) || at + 20 * now.rate as u64 >= now.length;
        if let Some(p) = self.places.iter_mut().find(|p| p.name == self.open) {
            let new = Place { at, speed, done, length: now.length, rate: now.rate, ..p.clone() };
            if new != *p {
                *p = new;
                self.unsaved = true;
            }
        }
    }
    fn save(&mut self, s: &Shared) {
        if self.unsaved {
            *s.places.lock() = Some(shelf::write_places(&self.places));
            (self.unsaved, self.saved_at) = (false, self.now);
        }
    }
    /// The last thing before the app closes.
    pub fn close(&mut self, s: &Shared, host: &impl Host) {
        self.note_place(s);
        *s.places.lock() = None;
        host.save(shelf::PLACES, &shelf::write_places(&self.places));
    }

    /// Lays the library out again, staying on the same book.
    fn arrange(&mut self) {
        let keep = self.shelves.books.get(self.focus).map(|c| c.name.clone());
        self.shelves = order::arrange(&self.cards, &self.places, self.by, &self.only);
        self.focus = keep.and_then(|k| self.find_book(&k)).unwrap_or(0);
        self.acts.clear(); // what was drawn may not be there any more
        self.moved = self.now;
    }
    fn find_book(&self, name: &str) -> Option<usize> {
        self.shelves.books.iter().position(|c| c.name == name)
    }
    fn view(&mut self, host: &impl Host, by: By) {
        if by != self.by {
            self.by = by;
            host.save(VIEW, by.name().as_bytes());
            self.arrange();
            // Series are what was asked for, so not among the books without.
            if by == By::Series && self.shelves.books.get(self.focus).is_some_and(|c| c.series.is_empty()) {
                self.focus = 0;
            }
        }
    }

    fn start(&mut self, s: &Shared, name: &str) {
        let Some(card) = self.card(name).cloned() else { return };
        if let Some(why) = card.problem {
            self.note = Some((format!("{why}."), self.now));
            return;
        }
        if self.open != name || s.ended.load(Relaxed) {
            self.note_place(s);
            let turn = self.places.iter().map(|p| p.turn).max().unwrap_or(0) + 1;
            let speed = s.speed.load(Relaxed);
            let i = self.places.iter().position(|p| p.name == name).unwrap_or_else(|| {
                self.places.push(Place { name: name.into(), at: 0, length: card.length, rate: card.rate.max(1), speed, done: false, turn });
                self.places.len() - 1
            });
            let p = &mut self.places[i];
            if p.done {
                (p.at, p.done) = (0, false);
            }
            p.turn = turn;
            // A few seconds back, to pick up the thread.
            s.speed.store(p.speed, Relaxed);
            s.open(name, p.at.saturating_sub(5 * p.rate as u64));
            self.back = None;
            self.open = name.into();
            self.unsaved = true;
            self.save(s);
        }
        s.play.store(true, Relaxed);
        self.go(Screen::Player);
    }

    fn go(&mut self, to: Screen) {
        if to == Screen::Library {
            // Forget which one was picked: the current book is first again.
            if self.screen == Screen::Player {
                self.arrange();
                self.focus = self.find_book(&self.open).unwrap_or(0);
            }
        }
        (self.screen, self.pick, self.lines, self.scroll) = (to, 0, 0, 0.0);
    }

    /// Goes somewhere in the book, and remembers where from. Of several jumps
    /// in a row it is the first that counts.
    fn jump(&mut self, s: &Shared, to: u64) {
        let from = self.way_back().unwrap_or(s.at.load(Relaxed));
        self.back = Some((from, self.now));
        s.go(to);
    }
    fn way_back(&self) -> Option<u64> {
        self.back.filter(|b| self.now - b.1 < BACK).map(|b| b.0)
    }

    /// The list of button changes from Bluetooth headphones; see headset.rs.
    /// It works on any screen and doesn't wake a dark one.
    pub fn headset(&mut self, s: &Shared, list: &[[u64; 2]]) {
        let mut all = Vec::new();
        self.headset.look(list, |p| all.push(p));
        for p in all {
            if s.now().is_none() {
                continue;
            }
            match p {
                Press::Toggle => self.toggle(s),
                Press::Next => s.nudge(30),
                Press::Back => s.nudge(-30),
            }
        }
    }

    fn toggle(&mut self, s: &Shared) {
        if s.ended.load(Relaxed) {
            let name = self.open.clone();
            return self.start(s, &name);
        }
        if s.play.fetch_xor(true, Relaxed) {
            self.paused_at = self.now;
            self.note_place(s);
            self.save(s);
        } else if self.now - self.paused_at > 60_000_000 {
            s.nudge(-5);
        }
    }

    fn sleep_next(&self, s: &Shared) {
        let m = 60 * 48_000;
        let left = s.sleep.load(Relaxed);
        let next = match left {
            NO_TIMER => 15 * m,
            CHAPTER_END => NO_TIMER,
            l => [15, 30, 45, 60].iter().map(|x| x * m).find(|x| *x > l + m / 2).unwrap_or(CHAPTER_END),
        };
        s.sleep.store(next, Relaxed);
    }

    fn details(&mut self, name: &str, from: Screen) {
        self.about = name.into();
        self.go(Screen::Details);
        self.from = from;
    }

    fn press(&mut self, s: &Shared, host: &impl Host, k: u32) {
        let step = |n: usize, len: usize, down: bool| if down { (n + 1).min(len.saturating_sub(1)) } else { n.saturating_sub(1) };
        match self.screen {
            Screen::Library => {
                let n = self.shelves.books.len();
                let name = self.shelves.books.get(self.focus).map(|c| c.name.clone());
                match k {
                    LEFT => self.focus = step(self.focus, n, false),
                    RIGHT => self.focus = step(self.focus, n, true),
                    UP | DOWN => self.focus = self.shelves.down(self.focus, if k == DOWN { 1 } else { -1 }),
                    ZL | ZR => {
                        self.focus = self.shelves.skip(self.focus, k == ZR);
                        if self.by == By::Title && n > 0 {
                            self.big = Some((self.shelves.mark(self.focus).into(), self.now));
                        }
                    }
                    L | R => {
                        let to = (self.by as usize + if k == R { 1 } else { By::ALL.len() - 1 }) % By::ALL.len();
                        self.view(host, By::ALL[to]);
                    }
                    MINUS => self.ask = Some(("Title, author, narrator or series".into(), self.only.clone())),
                    B if !self.only.is_empty() => {
                        self.only.clear();
                        self.arrange();
                    }
                    A => if let Some(n) = name { self.start(s, &n) },
                    X => if let Some(n) = name { self.details(&n, Screen::Library) },
                    Y => {
                        s.uploads.lock().clear();
                        s.web_on.store(true, Relaxed);
                        self.go(Screen::Add);
                    }
                    B if !self.open.is_empty() => self.go(Screen::Player),
                    PLUS => self.quit = true,
                    _ => {}
                }
            }
            Screen::Player => {
                let parts = s.now().is_none_or(|n| n.chapters.len() > 1);
                let speed = s.speed.load(Relaxed);
                match k {
                    A => self.toggle(s),
                    B => self.go(Screen::Library),
                    LEFT => s.nudge(-30),
                    RIGHT => s.nudge(30),
                    L if !parts => s.nudge(-300),
                    R if !parts => s.nudge(300),
                    L | R => if let Some(n) = s.now() {
                        let at = s.at.load(Relaxed);
                        let i = n.chapter_at(at);
                        // Back goes to this chapter's start first, like any player.
                        let late = at > n.chapters[i].start + 4 * n.rate as u64;
                        let to = if k == R { i + 1 } else if late { i } else { i.saturating_sub(1) };
                        if let Some(c) = n.chapters.get(to) { self.jump(s, c.start) }
                    },
                    ZL => s.speed.store(speed.saturating_sub(10).max(50), Relaxed),
                    ZR => s.speed.store((speed + 10).min(300), Relaxed),
                    Y => self.sleep_next(s),
                    X => self.dark = true,
                    MINUS => {
                        self.go(Screen::Chapters);
                        self.pick = s.now().map_or(0, |n| n.chapter_at(s.at.load(Relaxed)));
                    }
                    UP => { let n = self.open.clone(); self.details(&n, Screen::Player) }
                    DOWN => if let Some(to) = self.way_back() {
                        // Pressed again, it goes there once more.
                        self.back = Some((s.at.load(Relaxed), self.now));
                        s.go(to);
                    },
                    PLUS => self.quit = true,
                    _ => {}
                }
            }
            Screen::Chapters => {
                let now = s.now();
                let n = now.as_ref().map_or(0, |n| n.chapters.len());
                match k {
                    UP | DOWN => self.pick = step(self.pick, n, k == DOWN),
                    LEFT => self.pick = self.pick.saturating_sub(8),
                    RIGHT => self.pick = (self.pick + 8).min(n.saturating_sub(1)),
                    A => {
                        if let Some(c) = now.as_ref().and_then(|n| n.chapters.get(self.pick)) { self.jump(s, c.start) }
                        self.go(Screen::Player);
                    }
                    B | MINUS => self.go(Screen::Player),
                    _ => {}
                }
            }
            Screen::Details => match k {
                UP | DOWN => self.lines = if k == DOWN { self.lines + 3 } else { self.lines.saturating_sub(3) },
                A => { let n = self.about.clone(); self.start(s, &n) }
                B => { let f = self.from; self.go(f) }
                Y => if let Some(c) = self.card(&self.about).cloned() {
                    self.go(Screen::Find);
                    self.search(s, meta::ask_for(&c));
                },
                X => self.screen = Screen::Delete,
                _ => {}
            },
            // Starts on "Keep it", so nothing goes by pressing one button twice.
            Screen::Delete => match k {
                LEFT | RIGHT => self.pick = (k == RIGHT) as usize,
                A if self.pick == 1 => {
                    let name = self.about.clone();
                    let close = self.open == name;
                    if close {
                        self.note_place(s);
                        self.save(s);
                        self.open = String::new();
                    }
                    s.erase(&name, close);
                    self.go(Screen::Library);
                }
                A | B => (self.screen, self.pick) = (Screen::Details, 0),
                _ => {}
            },
            Screen::Find => match k {
                UP | DOWN => self.pick = step(self.pick, self.hits.as_ref().and_then(|h| h.as_ref().ok()).map_or(0, |h| h.len()), k == DOWN),
                A => if let Some(Ok(h)) = &self.hits {
                    if let Some(f) = h.get(self.pick) {
                        *s.picked.lock() = Some((self.about.clone(), f.clone()));
                        self.note = Some(("Details updated.".into(), self.now));
                        self.screen = Screen::Details;
                        self.lines = 0;
                    }
                },
                X | Y => self.ask = Some(("Title, author or Audible ID".into(), self.words.clone())),
                B => { self.screen = Screen::Details; self.lines = 0 }
                _ => {}
            },
            Screen::Add => match k {
                X => {
                    let off = s.online.fetch_xor(true, Relaxed);
                    host.save("offline", if off { b"1" } else { b"" });
                }
                B | A => {
                    s.web_on.store(false, Relaxed);
                    self.go(Screen::Library);
                }
                PLUS => self.quit = true,
                _ => {}
            },
        }
    }

    fn act(&mut self, s: &Shared, host: &impl Host, a: Act) {
        match (a, self.screen) {
            (Act::Key(k), _) => self.press(s, host, k),
            // The first tap chooses, the second one opens.
            (Act::Item(i), Screen::Library) if i != self.focus => self.focus = i,
            (Act::Item(i), Screen::Find | Screen::Delete) if i != self.pick => self.pick = i,
            (Act::Item(i), Screen::Chapters) => { self.pick = i; self.press(s, host, A) }
            (Act::Tab(by), _) => self.view(host, by),
            (Act::Item(_), _) => self.press(s, host, A),
            (Act::Road, _) => {}
        }
    }

    fn hands(&mut self, s: &Shared, host: &impl Host) {
        let i = self.input;
        let mut down = i.held & !self.was;
        if down != 0 {
            self.again = self.now + 400_000;
        } else if i.held & REPEATS != 0 && self.now > self.again {
            down = i.held & REPEATS;
            self.again = self.now + 110_000;
        }
        self.was = i.held;
        let started = i.touch.is_some() && self.touching.is_none();
        if down != 0 || i.touch.is_some() {
            self.moved = self.now;
        }
        if self.dark {
            // The press that wakes the screen does nothing else.
            if i.held != 0 && down != 0 || started {
                self.dark = false;
            }
            self.touching = i.touch.map(|t| (t, t, true));
            return;
        }
        for b in 0..14 {
            if down >> b & 1 != 0 {
                self.press(s, host, 1 << b);
            }
        }
        let hit = |acts: &[([f32; 4], Act)], (x, y): (f32, f32)| {
            acts.iter().rev().find(|(r, _)| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3]).map(|a| a.1)
        };
        match (i.touch, self.touching) {
            (Some(t), None) => {
                self.touching = Some((t, t, false));
                if hit(&self.acts, t) == Some(Act::Road) {
                    self.drag = Some(t.0);
                }
            }
            (Some(t), Some((from, last, spent))) => {
                if let Some(x) = self.drag {
                    self.drag = Some((x + (t.0 - last.0) * fine(t.1)).clamp(ROAD_X, ROAD_X + ROAD_W));
                } else if spent || libm::fabsf(t.1 - from.1) > 16.0 {
                    self.slide(last.1 - t.1);
                    self.touching = Some((from, t, true));
                    return;
                }
                self.touching = Some((from, t, spent));
            }
            (None, Some((_, last, spent))) => {
                self.touching = None;
                if let (Some(x), Some(n)) = (self.drag.take(), s.now()) {
                    let f = ((x - ROAD_X) / ROAD_W).clamp(0.0, 1.0);
                    self.jump(s, ((n.length as f64 * f as f64) as u64).min(n.length - 1));
                } else if let (false, Some(a)) = (spent, hit(&self.acts, last)) {
                    self.act(s, host, a);
                }
            }
            _ => {}
        }
    }
    /// A finger moved up by `d`: moves the list under it.
    fn slide(&mut self, d: f32) {
        self.scroll += d;
        let (lines, row) = ((self.scroll / 30.0) as i32, match self.screen { Screen::Library => ROW, Screen::Chapters => 60.0, _ => 92.0 });
        if self.screen == Screen::Details {
            self.lines = (self.lines as i32 + lines).max(0) as usize;
            self.scroll -= lines as f32 * 30.0;
            return;
        }
        let rows = (self.scroll / row) as i32;
        if rows != 0 {
            self.scroll -= rows as f32 * row;
            match self.screen {
                Screen::Library => self.focus = self.shelves.down(self.focus, rows),
                Screen::Delete => {}
                _ => self.pick = (self.pick as i32 + rows).max(0) as usize,
            }
        }
    }

    pub fn frame(&mut self, s: &Shared, host: &impl Host, input: &Input) {
        self.before = self.now;
        self.now = host.micros();
        self.input = *input;
        self.canvas.begin();

        // News from the other threads. If one is busy with a list, next time.
        if let Some(all) = s.cards.try_lock() {
            let same = all.len() == self.seen.len() && all.iter().zip(&self.seen).all(|(a, b)| Arc::ptr_eq(a, b));
            let new = (!same).then(|| all.clone());
            drop(all);
            if let Some(new) = new {
                let first = self.cards.is_empty();
                (self.cards, self.seen) = (new.clone(), new);
                self.arrange();
                if first {
                    self.focus = 0;
                }
                self.moved = self.now;
            }
        }
        if let Some(a) = s.answer.try_lock().and_then(|mut a| a.take()) {
            if self.screen == Screen::Find {
                self.hits = Some(a);
                self.moved = self.now;
            }
        }
        if let Some(gone) = s.erased.try_lock().and_then(|mut e| e.take()) {
            self.note = Some((if gone { "Deleted." } else { "Couldn't delete it." }.into(), self.now));
        }
        let came = s.covers.try_lock().map(|mut c| core::mem::take(&mut *c)).unwrap_or_default();
        for (name, rgba) in came {
            if let Some(i) = self.slots.iter().position(|x| x.name == name) {
                if rgba.len() == COVER * COVER * 4 {
                    let side = COVER as u32;
                    self.canvas.patches.push(Patch { texture: i as u32 + 2, x: 0, y: 0, w: side, h: side, rgba });
                    self.slots[i].came = self.now;
                    self.moved = self.now;
                }
            }
        }

        self.hands(s, host);
        let playing = s.play.load(Relaxed);
        if s.slept.swap(false, Relaxed) {
            self.paused_at = self.now;
            self.note = Some(("Sleep timer: stopped here.".into(), self.now));
            self.note_place(s);
            self.save(s);
        }
        self.note_place(s);
        if self.now - self.saved_at > 5_000_000 || s.ended.load(Relaxed) {
            self.save(s);
        }
        if playing {
            self.drive += (self.now - self.before).min(200_000) as f32 / 1e6 * s.speed.load(Relaxed) as f32 / 100.0;
        }
        if self.dark {
            return;
        }

        self.acts.clear();
        self.sky();
        match self.screen {
            Screen::Library => self.library(s),
            Screen::Player => self.player(s),
            Screen::Chapters => self.chapters(s),
            Screen::Details => self.about(s),
            Screen::Delete => self.delete(s),
            Screen::Find => self.find(),
            Screen::Add => self.add(s),
        }
        self.tidy_wants(s);
        if let Some((t, at)) = &self.note {
            let age = (self.now - at) as f32 / 1e6;
            let t = t.clone();
            if age > 4.0 {
                self.note = None;
            } else {
                let a = ((4.0 - age) * 2.0).min(1.0);
                let w = self.canvas.width(Face::Bold, 22.0, &t) + 48.0;
                self.canvas.round((W - w) / 2.0, 598.0, w, 46.0, 23.0, alpha(LAMP, a));
                self.canvas.text(Face::Bold, 22.0, (W - w) / 2.0 + 24.0, 629.0, alpha(NIGHT, a), &t);
            }
        }
    }

    // ---- pieces

    fn sky(&mut self) {
        let c = &mut self.canvas;
        c.shade(0.0, 0.0, W, H, [rgb(0x070b18), rgb(0x070b18), rgb(0x121a36), rgb(0x121a36)]);
    }

    /// Covers on their way, and here.
    pub fn covers(&self) -> (usize, usize) {
        let on = |came: bool| self.slots.iter().filter(|e| e.wanted == self.now && !e.soon && (e.came != 0) == came).count();
        (on(false), on(true))
    }

    /// After drawing: forgets covers that have scrolled away before they came,
    /// and puts the ones on screen first (the last in line is the next to go).
    fn tidy_wants(&mut self, s: &Shared) {
        let mut want = s.want.lock();
        if want.is_empty() {
            return;
        }
        let slots = &mut self.slots;
        want.retain(|n| {
            let Some(e) = slots.iter_mut().find(|e| e.name == *n) else { return false };
            let keep = e.wanted == self.now;
            if !keep {
                *e = Slot::default();
            }
            keep
        });
        // The newest on screen has the longest to be looked at. Of those that
        // came together, the first in the library goes first.
        let cards = &self.shelves.books;
        want.sort_by_cached_key(|n| {
            let (soon, since) = slots.iter().find(|e| e.name == *n).map_or((true, 0), |e| (e.soon, e.since));
            (!soon, since, core::cmp::Reverse(cards.iter().position(|c| c.name == *n)))
        });
    }

    /// The slot a book's cover is in, or will be. `soon` is for one that is
    /// not on screen yet: it is fetched after the others.
    fn slot(&mut self, s: &Shared, card: &Card, soon: bool) -> Option<usize> {
        if !card.cover {
            return None;
        }
        let i = self.slots.iter().position(|e| e.name == card.name).or_else(|| {
            // Take the slot that has been out of sight longest.
            let i = (0..SLOTS).min_by_key(|i| self.slots[*i].wanted)?;
            if self.slots[i].wanted >= self.before && self.slots[i].wanted != 0 {
                return None;
            }
            self.slots[i] = Slot { name: card.name.clone(), ..Slot::default() };
            s.want.lock().push(card.name.clone());
            Some(i)
        })?;
        let e = &mut self.slots[i];
        // The same cover can be on screen twice.
        let was = e.soon || e.wanted < self.before || e.wanted == 0;
        e.soon = soon && (e.soon || e.wanted != self.now);
        if was && !e.soon {
            e.since = self.now;
        }
        e.wanted = self.now;
        Some(i)
    }

    fn cover(&mut self, s: &Shared, card: &Card, x: f32, y: f32, side: f32, a: f32) {
        let slot = self.slot(s, card, false).filter(|i| self.slots[*i].came != 0);
        let here = slot.map_or(0.0, |i| ((self.now - self.slots[i].came) as f32 / 180_000.0).min(1.0));
        if here < 1.0 {
            self.cloth(card, x, y, side, a);
        }
        if let Some(i) = slot {
            if here < 1.0 {
                self.moved = self.now;
            }
            self.canvas.picture(i as u32 + 2, x, y, side, side, alpha([255; 4], a * here));
        }
    }

    /// Stands in for a cover: its average colour, or a plain cloth cover with
    /// the title on it if there is none.
    fn cloth(&mut self, card: &Card, x: f32, y: f32, side: f32, a: f32) {
        if card.cover {
            let [r, g, b] = card.tint;
            let (top, low) = ([r, g, b, 255], [r / 4 * 3, g / 4 * 3, b / 4 * 3, 255]);
            return self.canvas.shade(x, y, side, side, [alpha(top, a), alpha(top, a), alpha(low, a), alpha(low, a)]);
        }
        let c = &mut self.canvas;
        c.shade(x, y, side, side, [alpha(DUSK, a), alpha(DUSK, a), alpha(rgb(0x141d3c), a), alpha(rgb(0x141d3c), a)]);
        c.rect(x + side * 0.06, y, side * 0.012, side, alpha(FAINT, a));
        let size = (side * 0.1).max(16.0);
        let lines = c.wrap(Face::Title, size, &card.title, side * 0.76, 4);
        let mut ly = y + side * 0.24;
        for l in lines {
            c.text(Face::Title, size, x + side * 0.14, ly, alpha(INK, a), &l);
            ly += size * 1.25;
        }
    }

    /// Buttons and what they do, along the bottom. Each can be touched. A
    /// button with no words shares those of the next one.
    fn hints(&mut self, all: &[(&str, &str, u32)]) {
        const SIZE: f32 = 20.0;
        let c = &mut self.canvas;
        let wide = |c: &Canvas, k: &str| (c.width(Face::Bold, 17.0, k) + 16.0).max(28.0);
        let gap = |what: &str| if what.is_empty() { 5.0 } else { 26.0 };
        let words = |c: &Canvas, what: &str| if what.is_empty() { 0.0 } else { 9.0 + c.width(Face::Plain, SIZE, what) };
        let total: f32 = all.iter().map(|h| wide(c, h.0) + words(c, h.1) + gap(h.1)).sum::<f32>() - 26.0;
        let mut x = (W - total) / 2.0;
        for (k, what, key) in all {
            let (w, from) = (wide(c, k), x);
            c.round(x, 666.0, w, 28.0, 14.0, FAINT);
            c.text(Face::Bold, 17.0, x + (w - c.width(Face::Bold, 17.0, k)) / 2.0, 686.0, INK, k);
            x += w;
            if !what.is_empty() {
                x = c.text(Face::Plain, SIZE, x + 9.0, 687.0, DIM, what);
            }
            let side = gap(what) / 2.0;
            self.acts.push(([from - side, 648.0, x - from + side * 2.0, 72.0], Act::Key(*key)));
            x += gap(what);
        }
    }

    fn battery(&mut self) {
        let i = self.input;
        if i.battery < 0.0 {
            return;
        }
        let t = format!("{:.0}%", i.battery);
        let c = &mut self.canvas;
        let x = W - 60.0 - c.width(Face::Plain, 20.0, &t);
        let low = i.battery < 15.0 && !i.charging;
        c.text(Face::Plain, 20.0, x, 62.0, if low { WARN } else { DIM }, &t);
        c.round(x - 44.0, 47.0, 32.0, 16.0, 4.0, FAINT);
        c.rect(x - 11.0, 51.5, 3.0, 7.0, FAINT);
        let fill = if i.charging { LAMP } else if low { WARN } else { DIM };
        c.round(x - 42.0, 49.0, 28.0 * (i.battery / 100.0).clamp(0.08, 1.0), 12.0, 2.5, fill);
    }

    /// "4 h 10 min left", at the book's own speed.
    fn left(&self, card: &Card) -> (String, f32) {
        if let Some(why) = card.problem {
            return (why.into(), 0.0);
        }
        let rate = card.rate.max(1) as u64;
        match self.place(&card.name) {
            Some(p) if p.done => ("Finished".into(), 1.0),
            Some(p) if p.at > 0 => {
                let left = card.length.saturating_sub(p.at) / rate * 100 / p.speed.max(1) as u64;
                (format!("{} left", long(left)), p.at as f32 / card.length.max(1) as f32)
            }
            _ => (long(card.length / rate), 0.0),
        }
    }

    // ---- screens

    fn library(&mut self, s: &Shared) {
        if self.cards.is_empty() {
            self.scene(0.12, &[], false, 0.0);
            let c = &mut self.canvas;
            c.text(Face::Title, 60.0, 100.0, 190.0, INK, "Marlow");
            c.text(Face::Plain, 26.0, 100.0, 236.0, DIM, "Audiobooks for the long way home.");
            let t = if s.scanned.load(Relaxed) { "Nothing to listen to yet. Press Y to add a book from your phone or computer." } else { "Looking for your books…" };
            c.text(Face::Plain, 26.0, 100.0, 330.0, INK, t);
            return self.hints(&[("Y", "Add books", Y), ("+", "Quit", PLUS)]);
        }
        let (cards, rows) = (self.shelves.books.clone(), self.shelves.rows.clone());
        // Keeps the row before in sight, and ends with the last two.
        let top = |r: usize| rows.get(r).map_or(0.0, |x| x.y - if x.head.is_some() { HEAD } else { 0.0 });
        let row = self.shelves.row(self.focus);
        let want = (top(row) - ROW).min(top(rows.len().saturating_sub(1)) - ROW).max(0.0);
        let t = if self.touching.is_some() { want } else { self.scroll };
        self.scroll = t + (want - t) * 0.22;
        if libm::fabsf(want - self.scroll) < 0.5 { self.scroll = want } else { self.moved = self.now }
        let from_top = GRID_Y - self.scroll;
        for r in &rows {
            if let (Some(h), true) = (&r.head, (-ROW..H + ROW).contains(&(from_top + r.y))) {
                let c = &mut self.canvas;
                let y = from_top + r.y - 18.0;
                let a = ((y - 96.0) / 16.0).clamp(0.0, 1.0); // gone before it slips under the tabs
                let t = c.clip(Face::Title, 24.0, h, 640.0);
                let x = c.text(Face::Title, 24.0, GRID_X, y, alpha(INK, a), &t);
                c.rect(x + 16.0, y - 8.0, (W - 60.0 - x - 16.0).max(0.0), 1.0, alpha(FAINT, a));
            }
        }
        for (i, r, card) in rows.iter().flat_map(|r| (r.first..r.first + r.count).map(move |i| (i, r))).map(|(i, r)| (i, r, &cards[i])) {
            let (x, y) = (GRID_X + (i - r.first) as f32 * PITCH, from_top + r.y);
            if y < -ROW || y > H {
                if y > -2.0 * ROW && y < H + ROW {
                    self.slot(s, card, true); // one row ahead
                }
                continue;
            }
            if i == self.focus {
                self.canvas.glow(x + CELL / 2.0, y + CELL / 2.0, CELL * 0.95, alpha(LAMP, 0.28));
                self.canvas.round(x - 5.0, y - 5.0, CELL + 10.0, CELL + 10.0, 7.0, LAMP);
            }
            self.cover(s, card, x, y, CELL, if card.problem.is_some() { 0.45 } else { 1.0 });
            let (_, f) = self.left(card);
            let twin = self.cards.iter().any(|o| twins(o, card));
            let c = &mut self.canvas;
            if twin {
                let (t, w) = (card.kind(), c.width(Face::Bold, 16.0, &card.kind()) + 18.0);
                c.round(x + CELL - w - 6.0, y + 6.0, w, 26.0, 13.0, alpha(NIGHT, 0.88));
                c.text(Face::Bold, 16.0, x + CELL - w + 3.0, y + 25.0, INK, &t);
            }
            if f > 0.0 {
                c.rect(x, y + CELL + 10.0, CELL, 3.0, FAINT);
                c.rect(x, y + CELL + 10.0, (CELL * f).max(3.0), 3.0, LAMP);
            }
            let t = c.clip(Face::Plain, 18.0, &card.title, CELL);
            c.text(Face::Plain, 18.0, x, y + CELL + 34.0, if i == self.focus { INK } else { DIM }, &t);
            self.acts.push(([x, y.max(90.0), CELL, CELL + 40.0], Act::Item(i)));
        }
        // Top and bottom, over whatever scrolls under them.
        let c = &mut self.canvas;
        let (a, b) = (rgb(0x080c1a), alpha(rgb(0x080c1a), 0.0));
        c.rect(400.0, 0.0, W - 400.0, 84.0, a);
        c.shade(400.0, 84.0, W - 400.0, 18.0, [a, a, b, b]);
        let (a, b) = (rgb(0x111832), alpha(rgb(0x111832), 0.0));
        c.rect(400.0, 646.0, W - 400.0, 74.0, a);
        c.shade(400.0, 616.0, W - 400.0, 30.0, [b, b, a, a]);

        c.text(Face::Title, 40.0, 60.0, 68.0, INK, "Marlow");
        self.battery();
        self.tabs(cards.len());
        if let Some((t, at)) = &self.big {
            let age = (self.now - at) as f32 / 1e6;
            let (t, a) = (t.clone(), ((0.9 - age) * 4.0).clamp(0.0, 1.0));
            if a > 0.0 {
                let c = &mut self.canvas;
                let x = GRID_X + (3.0 * PITCH + CELL) / 2.0;
                c.round(x - 70.0, 290.0, 140.0, 140.0, 28.0, alpha(NIGHT, 0.9 * a));
                c.text(Face::Title, 84.0, x - c.width(Face::Title, 84.0, &t) / 2.0, 389.0, alpha(LAMP, a), &t);
                self.moved = self.now;
            } else {
                self.big = None;
            }
        }
        let Some(card) = cards.get(self.focus).cloned() else {
            let c = &mut self.canvas;
            let t = c.clip(Face::Title, 34.0, &format!("Nothing here matches “{}”.", self.only), 780.0);
            c.text(Face::Title, 34.0, GRID_X, 190.0, INK, &t);
            c.text(Face::Plain, 23.0, GRID_X, 230.0, DIM, "It looks in titles, authors, narrators and series.");
            return self.hints(&[("−", "Search again", MINUS), ("B", "Show all", B), ("Y", "Add books", Y), ("+", "Quit", PLUS)]);
        };
        self.cover(s, &card, 60.0, 112.0, 312.0, 1.0);
        let (left, _) = self.left(&card);
        let c = &mut self.canvas;
        let mut y = 464.0;
        for l in c.wrap(Face::Title, 27.0, &card.title, 330.0, 2) {
            c.text(Face::Title, 27.0, 60.0, y, INK, &l);
            y += 33.0;
        }
        for t in [&card.author, &card.series] {
            if !t.is_empty() {
                let t = c.clip(Face::Plain, 21.0, t, 330.0);
                c.text(Face::Plain, 21.0, 60.0, y, DIM, &t);
                y += 28.0;
            }
        }
        c.text(Face::Bold, 24.0, 60.0, y + 8.0, if card.problem.is_some() { WARN } else { LAMP }, &left);
        let x = 60.0 + c.width(Face::Bold, 24.0, &left) + 16.0;
        c.text(Face::Plain, 19.0, x, y + 7.0, DIM, &card.kind());
        let started = self.place(&card.name).is_some_and(|p| p.at > 0 && !p.done);
        let mut h = vec![("A", if started { "Carry on" } else { "Listen" }, A), ("X", "Details", X), ("−", "Search", MINUS), ("Y", "Add books", Y)];
        match self.by {
            By::Recent => {}
            By::Title => h.extend([("ZL", "", ZL), ("ZR", "Letter", ZR)]),
            by => h.extend([("ZL", "", ZL), ("ZR", by.name(), ZR)]),
        }
        if !self.only.is_empty() {
            h.push(("B", "Show all", B));
        } else if !self.open.is_empty() {
            h.push(("B", if s.play.load(Relaxed) { "Now playing" } else { "Back to the book" }, B));
        }
        h.push(("+", "Quit", PLUS));
        self.hints(&h);
    }

    /// The ways to lay out the library, and what is being searched for.
    fn tabs(&mut self, n: usize) {
        let c = &mut self.canvas;
        let mut x = GRID_X;
        let key = |c: &mut Canvas, x: f32, k: &str| {
            c.round(x, 42.0, 28.0, 26.0, 8.0, FAINT);
            c.text(Face::Bold, 16.0, x + 14.0 - c.width(Face::Bold, 16.0, k) / 2.0, 61.0, INK, k);
        };
        key(c, x, "L");
        x += 40.0;
        for by in By::ALL {
            let (on, w) = (by == self.by, c.width(Face::Bold, 20.0, by.name()) + 28.0);
            if on {
                c.round(x, 38.0, w, 34.0, 17.0, LAMP);
            }
            c.text(Face::Bold, 20.0, x + 14.0, 62.0, if on { NIGHT } else { DIM }, by.name());
            self.acts.push(([x, 20.0, w, 64.0], Act::Tab(by)));
            x += w + 4.0;
        }
        key(c, x + 8.0, "R");
        if !self.only.is_empty() {
            let t = c.clip(Face::Plain, 20.0, &format!("“{}”", self.only), 190.0);
            let x = c.text(Face::Plain, 20.0, x + 62.0, 62.0, INK, &t);
            c.text(Face::Plain, 20.0, x + 10.0, 62.0, DIM, &format!("{n}"));
        }
    }

    /// The drive home: hills, a road with a post for each chapter, the car
    /// where you are, and the house at the end of the book.
    fn scene(&mut self, f: f32, posts: &[f32], playing: bool, a: f32) {
        let (t, c) = (self.drive, &mut self.canvas);
        for i in 0..70u32 {
            let (x, y) = (dice(i) * W, dice(i + 900) * 400.0);
            let b = 0.12 + 0.4 * dice(i + 300) * dice(i + 71);
            c.rect(x, y, 1.6, 1.6, alpha(INK, b));
        }
        c.shade(0.0, 380.0, W, ROAD - 380.0, [alpha(DUSK, 0.0), alpha(DUSK, 0.0), alpha(DUSK, 0.75), alpha(DUSK, 0.75)]);
        for (deep, base, tall, col) in [(0.25f32, 0.0f32, 92.0f32, rgb(0x141d3d)), (0.6, 40.0, 58.0, rgb(0x0e1530))] {
            let slip = f * 900.0 * deep + base * 7.0;
            let top = |x: f32| {
                let u = (x + slip) * 0.0052;
                ROAD - tall * (0.55 + 0.28 * libm::sinf(u) + 0.17 * libm::sinf(u * 2.7 + 1.3 + base))
            };
            let step = W / 80.0;
            for i in 0..80 {
                let x = i as f32 * step;
                let (l, r) = (top(x), top(x + step));
                c.batch(0);
                let v = c.point(x, l, col);
                c.point(x + step, r, col);
                c.point(x + step, ROAD + 1.0, col);
                c.point(x, ROAD + 1.0, col);
                c.tri([v, v + 1, v + 2]);
                c.tri([v, v + 2, v + 3]);
            }
        }
        c.rect(0.0, ROAD, W, H - ROAD, rgb(0x090d1c));
        c.rect(0.0, ROAD, W, 13.0, rgb(0x1d2647));
        let car = ROAD_X + ROAD_W * f;
        // Lane marks ahead; behind, the road already travelled.
        let mut x = car + 34.0;
        while x < ROAD_X + ROAD_W - 6.0 {
            c.rect(x, ROAD + 5.5, 12.0, 2.0, alpha(INK, 0.38));
            x += 26.0;
        }
        c.rect(ROAD_X, ROAD + 5.0, (car - ROAD_X - 24.0).max(0.0), 3.0, LAMP);
        let gap = ROAD_W / posts.len().max(1) as f32;
        for p in posts {
            let x = ROAD_X + ROAD_W * p;
            let past = *p <= f;
            let tall = if gap > 9.0 { 15.0 } else { 9.0 };
            c.rect(x - 1.0, ROAD - tall, 2.0, tall, if past { alpha(LAMP, 0.6) } else { rgb(0x4a5a8c) });
            if gap > 9.0 {
                c.rect(x - 2.0, ROAD - tall, 4.0, 3.5, if past { LAMP } else { DIM });
            }
        }
        // Home. Its light reaches further the closer you are.
        let (hx, hy) = (ROAD_X + ROAD_W + 48.0, ROAD);
        c.glow(hx, hy - 20.0, 60.0 + 130.0 * f, alpha(LAMP, 0.25 + 0.35 * f));
        let wall = rgb(0x1b2445);
        c.rect(hx + 12.0, hy - 58.0, 8.0, 20.0, wall);
        c.shape(&[(hx - 32.0, hy - 34.0), (hx, hy - 60.0), (hx + 32.0, hy - 34.0)], rgb(0x2a3663));
        c.rect(hx - 26.0, hy - 34.0, 52.0, 34.0, wall);
        c.rect(hx - 18.0, hy - 27.0, 13.0, 13.0, LAMP);
        c.rect(hx + 5.0, hy - 27.0, 13.0, 27.0, alpha(LAMP, 0.55 + 0.45 * f));
        if a <= 0.0 {
            return;
        }
        // The car, lights on.
        let y = ROAD + 3.0 + if playing { 0.7 * libm::sinf(t * 9.0) } else { 0.0 };
        if playing {
            let reach = (hx - 26.0 - car).clamp(30.0, 190.0);
            c.beam((car + 22.0, y - 11.0), (car + reach, y - 30.0), (car + reach, y + 9.0), alpha(LAMP, 0.55));
            c.glow(car + 23.0, y - 11.0, 16.0, alpha(LAMP, 0.7));
        }
        let paint = rgb(0xd9e0f2);
        c.shape(&[(car - 13.0, y - 16.0), (car - 7.0, y - 27.0), (car + 7.0, y - 27.0), (car + 14.0, y - 16.0)], paint);
        c.shape(&[(car - 9.0, y - 17.0), (car - 5.0, y - 24.5), (car - 0.8, y - 24.5), (car - 0.8, y - 17.0)], NIGHT);
        c.shape(&[(car + 1.2, y - 17.0), (car + 1.2, y - 24.5), (car + 6.0, y - 24.5), (car + 10.5, y - 17.0)], NIGHT);
        c.round(car - 23.0, y - 17.5, 46.0, 13.0, 4.5, paint);
        c.rect(car - 23.0, y - 14.0, 3.0, 4.0, rgb(0xff5a4a));
        for w in [-13.0, 13.0] {
            c.disc(car + w, y - 4.0, 5.6, rgb(0x05070f));
            c.disc(car + w, y - 4.0, 2.4, DIM);
        }
    }

    fn player(&mut self, s: &Shared) {
        let Some(card) = self.card(&self.open).cloned() else { return self.go(Screen::Library) };
        let now = s.now().filter(|n| n.name == self.open);
        let rate = card.rate.max(1) as u64;
        let len = card.length.max(1);
        let playing = s.play.load(Relaxed);
        let mut at = s.at.load(Relaxed).min(len);
        if let Some(x) = self.drag {
            at = (len as f64 * ((x - ROAD_X) / ROAD_W).clamp(0.0, 1.0) as f64) as u64;
        }
        let f = (at as f64 / len as f64) as f32;
        let posts: Vec<f32> = now.iter().flat_map(|n| &n.chapters).skip(1).map(|c| (c.start as f64 / len as f64) as f32).collect();
        self.scene(f, &posts, playing, 1.0);
        self.acts.push(([ROAD_X - 40.0, ROAD - 50.0, ROAD_W + 80.0, 84.0], Act::Road));
        self.battery();
        self.canvas.rect(97.0, 77.0, 326.0, 326.0, alpha(INK, 0.1));
        self.cover(s, &card, 100.0, 80.0, 320.0, 1.0);
        self.acts.push(([100.0, 80.0, 320.0, 320.0], Act::Key(A)));
        let c = &mut self.canvas;
        let (x, room) = (464.0, W - 464.0 - 100.0);
        let mut y = 126.0;
        let size = if c.width(Face::Title, 46.0, &card.title) > room { 38.0 } else { 46.0 };
        for l in c.wrap(Face::Title, size, &card.title, room, 2) {
            c.text(Face::Title, size, x, y, INK, &l);
            y += size * 1.2;
        }
        y -= size * 0.42;
        let by = if card.narrator.is_empty() { card.author.clone() } else { format!("{}, read by {}", card.author, card.narrator) };
        for t in [&by, &card.series] {
            if !t.is_empty() {
                let t = c.clip(Face::Plain, 23.0, t, room);
                c.text(Face::Plain, 23.0, x, y + 10.0, DIM, &t);
                y += 31.0;
            }
        }
        let speed = s.speed.load(Relaxed).max(1) as u64;
        let mut y = (y + 58.0).max(288.0);
        match &now {
            // One long file: its time and what is left are on the road below.
            Some(n) if n.chapters.len() < 2 => {}
            Some(n) => {
                let i = n.chapter_at(at);
                let name = &n.chapters[i].title;
                let name = if name.is_empty() { format!("Part {}", i + 1) } else { name.clone() };
                let name = c.clip(Face::Bold, 31.0, &name, room);
                c.text(Face::Bold, 31.0, x, y, LAMP, &name);
                y += 32.0;
                let left = n.chapter_end(i).saturating_sub(at) / rate * 100 / speed;
                c.text(Face::Plain, 21.0, x, y, DIM, &format!("Chapter {} of {}, {} left in it", i + 1, n.chapters.len(), clock(left)));
            }
            None => { c.text(Face::Plain, 26.0, x, y, DIM, "Opening…"); }
        }
        // What is set: speed and the sleep timer.
        let sleep = match s.sleep.load(Relaxed) {
            NO_TIMER => None,
            CHAPTER_END => Some(String::from("Sleep at the end of this chapter")),
            l => Some(format!("Sleep in {}", if l < 60 * 48_000 { clock(l as u64 / 48_000) } else { long(l as u64 / 48_000) })),
        };
        let mut cx = x;
        for (t, on, key) in [
            (format!("{}.{}×", speed / 100, speed / 10 % 10), speed != 100, ZR),
            (sleep.clone().unwrap_or("No sleep timer".into()), sleep.is_some(), Y),
            (if playing { "Playing".into() } else if s.ended.load(Relaxed) { "Finished".into() } else { "Paused".into() }, !playing, A),
        ] {
            let w = c.width(Face::Bold, 19.0, &t) + 30.0;
            c.round(cx, 372.0, w, 34.0, 17.0, if on { alpha(LAMP, 0.2) } else { alpha(FAINT, 0.55) });
            c.text(Face::Bold, 19.0, cx + 15.0, 395.5, if on { LAMP } else { DIM }, &t);
            self.acts.push(([cx - 5.0, 360.0, w + 10.0, 58.0], Act::Key(key)));
            cx += w + 12.0;
        }
        if self.drag.is_some() {
            // What is under the finger, above it where it can be seen.
            let name = now.as_ref().filter(|n| n.chapters.len() > 1).map(|n| {
                let i = n.chapter_at(at);
                if n.chapters[i].title.is_empty() { format!("Part {}", i + 1) } else { n.chapters[i].title.clone() }
            });
            let slow = self.touching.map_or(1.0, |t| fine(t.1 .1));
            let time = format!("{}{}", clock(at / rate), if slow == 1.0 { "" } else if slow > 0.1 { "  slow" } else { "  very slow" });
            let name = c.clip(Face::Bold, 24.0, name.as_deref().unwrap_or(""), 420.0);
            let (h, wide) = (if name.is_empty() { 44.0 } else { 74.0 }, c.width(Face::Bold, 24.0, &name).max(c.width(Face::Bold, 21.0, &time)) + 44.0);
            let mid = ROAD_X + ROAD_W * f;
            let bx = (mid - wide / 2.0).clamp(40.0, W - 40.0 - wide);
            let by = ROAD - 52.0 - h;
            c.round(bx, by, wide, h, 16.0, LAMP);
            c.shape(&[(mid - 9.0, by + h - 1.0), (mid + 9.0, by + h - 1.0), (mid, by + h + 9.0)], LAMP);
            c.text(Face::Bold, 24.0, bx + (wide - c.width(Face::Bold, 24.0, &name)) / 2.0, by + 32.0, NIGHT, &name);
            c.text(Face::Bold, 21.0, bx + (wide - c.width(Face::Bold, 21.0, &time)) / 2.0, by + h - 15.0, alpha(NIGHT, 0.75), &time);
        } else if let Some(t) = self.back.filter(|b| self.now - b.1 < BACK) {
            let left = (BACK - (self.now - t.1)) as f32 / 1e6;
            let a = (left * 2.0).min(1.0);
            let t = format!("Back to {}", clock(t.0 / rate));
            let w = c.width(Face::Bold, 20.0, &t) + 76.0;
            let bx = (W - w) / 2.0;
            c.round(bx, ROAD + 24.0, w, 36.0, 18.0, alpha(FAINT, a));
            c.shape(&[(bx + 20.0, ROAD + 37.0), (bx + 36.0, ROAD + 37.0), (bx + 28.0, ROAD + 48.0)], alpha(LAMP, a));
            c.text(Face::Bold, 20.0, bx + 50.0, ROAD + 49.0, alpha(INK, a), &t);
            self.acts.push(([bx - 10.0, ROAD + 36.0, w + 20.0, 46.0], Act::Key(DOWN)));
        }
        c.text(Face::Bold, 22.0, ROAD_X, ROAD + 46.0, INK, &clock(at / rate));
        let t = format!("{} to go", long(len.saturating_sub(at) / rate * 100 / speed));
        let t = if s.ended.load(Relaxed) { "Home.".into() } else { t };
        c.text(Face::Bold, 22.0, ROAD_X + ROAD_W - c.width(Face::Bold, 22.0, &t), ROAD + 46.0, INK, &t);
        self.hints(&[
            ("A", if playing { "Pause" } else { "Play" }, A), ("‹", "", LEFT), ("›", "30 s", RIGHT), ("L", "", L), ("R", if now.as_ref().is_some_and(|n| n.chapters.len() < 2) { "5 min" } else { "Chapter" }, R),
            ("ZL", "", ZL), ("ZR", "Speed", ZR), ("Y", "Sleep", Y), ("X", "Screen off", X), ("−", "Chapters", MINUS), ("B", "Library", B),
        ]);
    }

    fn heading(&mut self, t: &str, under: &str) {
        let c = &mut self.canvas;
        let t = c.clip(Face::Title, 38.0, t, 1000.0);
        c.text(Face::Title, 38.0, 100.0, 80.0, INK, &t);
        let u = c.clip(Face::Plain, 22.0, under, 1000.0);
        c.text(Face::Plain, 22.0, 100.0, 112.0, DIM, &u);
    }

    fn chapters(&mut self, s: &Shared) {
        let Some(n) = s.now() else { return self.go(Screen::Player) };
        let title = self.card(&n.name).map(|c| c.title.clone()).unwrap_or_default();
        self.heading("Chapters", &title);
        let here = n.chapter_at(s.at.load(Relaxed));
        self.pick = self.pick.min(n.chapters.len() - 1);
        let top = self.pick.saturating_sub(4).min(n.chapters.len().saturating_sub(8));
        for (row, i) in (top..n.chapters.len().min(top + 8)).enumerate() {
            let y = 144.0 + row as f32 * 61.0;
            let c = &mut self.canvas;
            if i == self.pick {
                c.round(84.0, y, W - 168.0, 55.0, 8.0, alpha(DUSK, 1.0));
                c.rect(84.0, y + 10.0, 4.0, 35.0, LAMP);
            }
            let col = if i == here { LAMP } else if i < here { DIM } else { INK };
            let name = &n.chapters[i].title;
            let name = if name.is_empty() { format!("Part {}", i + 1) } else { name.clone() };
            let name = c.clip(Face::Plain, 25.0, &name, 860.0);
            c.text(Face::Plain, 25.0, 108.0, y + 36.0, col, &name);
            let t = clock((n.chapter_end(i) - n.chapters[i].start) / n.rate.max(1) as u64);
            c.text(Face::Plain, 22.0, W - 108.0 - c.width(Face::Plain, 22.0, &t), y + 36.0, DIM, &t);
            self.acts.push(([84.0, y, W - 168.0, 61.0], Act::Item(i)));
        }
        self.hints(&[("A", "Go there", A), ("‹", "", LEFT), ("›", "Page", RIGHT), ("B", "Back", B)]);
    }

    fn about(&mut self, s: &Shared) {
        let Some(card) = self.card(&self.about).cloned() else { return self.go(Screen::Library) };
        self.cover(s, &card, 100.0, 80.0, 300.0, 1.0);
        let (left, part) = self.left(&card);
        let c = &mut self.canvas;
        let mut y = 420.0;
        let rate = card.rate.max(1) as u64;
        let read = if card.narrator.is_empty() { String::new() } else { format!("Read by {}", card.narrator) };
        let file = format!("{}, {}", card.kind(), bytes(card.size));
        for t in [&card.author, &read, &card.series, &card.year, &long(card.length / rate), &file] {
            if t.is_empty() { continue }
            for l in c.wrap(Face::Plain, 20.0, t, 300.0, 2) {
                c.text(Face::Plain, 20.0, 100.0, y, DIM, &l);
                y += 26.0;
            }
        }
        if part > 0.0 {
            c.text(Face::Bold, 22.0, 100.0, y + 8.0, LAMP, &left);
        }
        let (x, room) = (450.0, W - 450.0 - 100.0);
        let mut y = 110.0;
        for l in c.wrap(Face::Title, 38.0, &card.title, room, 2) {
            c.text(Face::Title, 38.0, x, y, INK, &l);
            y += 46.0;
        }
        let text = if !card.about.is_empty() { &card.about[..] } else {
            match (card.looked, s.online.load(Relaxed)) {
                (Looked::Nothing, _) => "No match in Audible's catalog. Press Y to look for it yourself.",
                (Looked::NotYet, true) => "Not looked up yet. Marlow keeps trying while there is internet; press Y to search now.",
                _ => "No description. Press Y to look for one.",
            }
        };
        let all = c.wrap(Face::Plain, 23.0, &text.replace('\n', "\n\n"), room, 200);
        let fit = ((630.0 - y) / 32.0) as usize;
        self.lines = self.lines.min(all.len().saturating_sub(fit));
        for l in all.iter().skip(self.lines).take(fit) {
            c.text(Face::Plain, 23.0, x, y + 8.0, INK, l);
            y += 32.0;
        }
        if self.lines + fit < all.len() {
            c.shade(x, 580.0, room, 50.0, [alpha(rgb(0x10172f), 0.0), alpha(rgb(0x10172f), 0.0), rgb(0x10172f), rgb(0x10172f)]);
        }
        self.hints(&[("A", "Listen", A), ("Y", "Find details", Y), ("X", "Delete", X), ("B", "Back", B)]);
    }

    fn delete(&mut self, s: &Shared) {
        let Some(card) = self.card(&self.about).cloned() else { return self.go(Screen::Library) };
        self.cover(s, &card, 100.0, 80.0, 300.0, 1.0);
        let twin = self.cards.iter().find(|o| twins(o, &card)).map(|o| o.kind());
        let pick = self.pick;
        let (x, room) = (450.0, W - 450.0 - 100.0);
        let c = &mut self.canvas;
        c.text(Face::Title, 38.0, x, 110.0, INK, "Delete this book?");
        let mut y = 160.0;
        for l in c.wrap(Face::Bold, 26.0, &card.title, room, 2) {
            c.text(Face::Bold, 26.0, x, y, LAMP, &l);
            y += 34.0;
        }
        let (what, same) = if card.name.ends_with('/') { ("all its MP3s", "folder") } else { ("the file", "file") };
        let mut say = format!("{}, {}\n\nThis deletes {what} from the SD card. It can't be undone.\nYour place is kept, in case you add the same {same} again.", card.kind(), bytes(card.size));
        if let Some(kind) = twin {
            say += &format!("\nYour {kind} copy stays.");
        }
        for l in c.wrap(Face::Plain, 23.0, &say, room, 9) {
            c.text(Face::Plain, 23.0, x, y, DIM, &l);
            y += 32.0;
        }
        let mut bx = x;
        for (i, t) in ["Keep it", "Delete"].into_iter().enumerate() {
            let w = c.width(Face::Bold, 25.0, t) + 64.0;
            let on = i == pick;
            c.round(bx, 440.0, w, 58.0, 29.0, if !on { alpha(FAINT, 0.55) } else if i == 1 { WARN } else { LAMP });
            c.text(Face::Bold, 25.0, bx + 32.0, 477.0, if on { NIGHT } else { DIM }, t);
            self.acts.push(([bx, 430.0, w, 78.0], Act::Item(i)));
            bx += w + 22.0;
        }
        self.hints(&[("‹", "", LEFT), ("›", "Choose", RIGHT), ("A", if pick == 1 { "Delete" } else { "Keep it" }, A), ("B", "Back", B)]);
    }

    fn find(&mut self) {
        let Some(card) = self.card(&self.about).cloned() else { return self.go(Screen::Library) };
        let ours = meta::minutes(&card);
        self.heading("Which book is this?", &format!("Your file runs {}. The right one should be about as long.", long(ours as u64 * 60)));
        let c = &mut self.canvas;
        c.round(100.0, 134.0, W - 200.0, 50.0, 25.0, alpha(FAINT, 0.6));
        let t = c.clip(Face::Plain, 24.0, &self.words, W - 300.0);
        c.text(Face::Plain, 24.0, 126.0, 167.0, INK, &t);
        self.acts.push(([100.0, 124.0, W - 200.0, 70.0], Act::Key(X)));
        let failed;
        let say = match &self.hits {
            None => Some("Looking in Audible's catalog…"),
            Some(Err(why)) => {
                failed = format!("Couldn't search Audible: {why}.");
                Some(&failed[..])
            }
            Some(Ok(h)) if h.is_empty() => Some("Nothing found. Press X to try other words, or the Audible ID (it starts with B0)."),
            _ => None,
        };
        if let Some(t) = say {
            for (i, l) in c.wrap(Face::Plain, 25.0, t, W - 200.0, 4).iter().enumerate() {
                c.text(Face::Plain, 25.0, 100.0, 250.0 + i as f32 * 34.0, DIM, l);
            }
        }
        if let Some(Ok(h)) = &self.hits {
            self.pick = self.pick.min(h.len().saturating_sub(1));
            let top = self.pick.saturating_sub(2).min(h.len().saturating_sub(5));
            for (row, (i, f)) in h.iter().enumerate().skip(top).take(5).enumerate() {
                let y = 200.0 + row as f32 * 88.0;
                if i == self.pick {
                    c.round(84.0, y, W - 168.0, 82.0, 8.0, DUSK);
                    c.rect(84.0, y + 14.0, 4.0, 54.0, LAMP);
                }
                let t = c.clip(Face::Bold, 25.0, &f.title, 800.0);
                c.text(Face::Bold, 25.0, 108.0, y + 34.0, INK, &t);
                let by = if f.narrator.is_empty() { f.author.clone() } else { format!("{}, read by {}", f.author, f.narrator) };
                let by = c.clip(Face::Plain, 20.0, &by, 800.0);
                c.text(Face::Plain, 20.0, 108.0, y + 62.0, DIM, &by);
                let same = f.minutes > 0 && f.minutes.abs_diff(ours) <= (ours / 100).max(3);
                let t = if f.minutes == 0 { String::new() } else { long(f.minutes as u64 * 60) };
                c.text(Face::Bold, 22.0, W - 108.0 - c.width(Face::Bold, 22.0, &t), y + 34.0, if same { LAMP } else { DIM }, &t);
                if same {
                    c.text(Face::Plain, 18.0, W - 108.0 - c.width(Face::Plain, 18.0, "same length"), y + 62.0, LAMP, "same length");
                }
                self.acts.push(([84.0, y, W - 168.0, 88.0], Act::Item(i)));
            }
        }
        self.hints(&[("A", "Use this one", A), ("X", "Search for something else", X), ("B", "Back", B)]);
    }

    fn add(&mut self, s: &Shared) {
        self.heading("Add books", "From a phone or computer on the same Wi-Fi.");
        let ip = self.input.ip;
        let pin = s.pin.load(Relaxed);
        let c = &mut self.canvas;
        let x = 500.0;
        if ip == [0; 4] {
            c.text(Face::Plain, 26.0, 100.0, 220.0, WARN, "The Switch isn't on Wi-Fi. Connect it in System Settings, then come back.");
        } else {
            let site = format!("{}.{}.{}.{}:8080", ip[0], ip[1], ip[2], ip[3]);
            // The PIN goes after a #, which browsers keep to themselves.
            let (mut a, mut b) = ([0u8; 512], [0u8; 512]);
            use qrcodegen_no_heap::{QrCode, QrCodeEcc, Version};
            if let Ok(q) = QrCode::encode_text(&format!("http://{site}/#{pin:06}"), &mut a, &mut b, QrCodeEcc::Medium, Version::MIN, Version::new(6), None, true) {
                let n = q.size();
                let one = libm::floorf(300.0 * 1.5 / (n + 8) as f32) / 1.5;
                let side = one * (n + 8) as f32;
                c.rect(100.0, 150.0, side, side, [255; 4]);
                for y in 0..n {
                    for x in 0..n {
                        if q.get_module(x, y) {
                            c.rect(100.0 + (x + 4) as f32 * one, 150.0 + (y + 4) as f32 * one, one, one, rgb(0));
                        }
                    }
                }
                c.text(Face::Plain, 20.0, 100.0, 150.0 + side + 30.0, DIM, "Scan with your phone's camera");
            }
            c.text(Face::Plain, 22.0, x, 176.0, DIM, "or open this in a browser");
            c.text(Face::Bold, 40.0, x, 220.0, INK, &format!("http://{site}"));
            c.text(Face::Plain, 22.0, x, 272.0, DIM, "PIN");
            c.text(Face::Bold, 40.0, x, 316.0, LAMP, &format!("{:03} {:03}", pin / 1000, pin % 1000));
        }
        let ups = s.uploads.lock().clone();
        let mut y = 376.0;
        for u in ups.iter().rev().take(4) {
            let t = c.clip(Face::Plain, 21.0, u.name.rsplit_once('.').map_or(&u.name[..], |n| n.0), 500.0);
            c.text(Face::Plain, 21.0, x, y, INK, &t);
            let f = u.got as f32 / u.size.max(1) as f32;
            let t = if u.done { "Here".into() } else { format!("{:.0}%", f * 100.0) };
            c.text(Face::Bold, 21.0, W - 100.0 - c.width(Face::Bold, 21.0, &t), y, if u.done { LAMP } else { DIM }, &t);
            c.rect(x, y + 12.0, W - 100.0 - x, 4.0, FAINT);
            c.rect(x, y + 12.0, (W - 100.0 - x) * f, 4.0, LAMP);
            y += 52.0;
        }
        let on = s.online.load(Relaxed);
        let trouble = s.trouble.lock().clone().filter(|_| on);
        if let Some(why) = trouble {
            let t = format!("Couldn't look books up: {why}.");
            for (i, l) in c.wrap(Face::Plain, 20.0, &t, W - 200.0, 2).iter().enumerate() {
                c.text(Face::Plain, 20.0, 100.0, 550.0 + i as f32 * 26.0, WARN, l);
            }
        }
        c.text(Face::Plain, 20.0, 100.0, 612.0, DIM, if on {
            "Book details: on. Titles and authors are sent to Audible (Amazon) to find narrators and descriptions."
        } else {
            "Book details: off. Nothing is sent to Audible unless you search yourself."
        });
        self.hints(&[("B", "Done", B), ("X", if on { "Turn book details off" } else { "Turn book details on" }, X)]);
    }
}
