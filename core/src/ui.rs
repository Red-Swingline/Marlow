//! The screens. Everything is drawn from scratch each frame; what can be
//! touched is noted down while drawing.
use crate::{
    headset::{Headset, Press},
    draw::*,
    engine::*,
    meta::{self, Found},
    options::{self, Mark, Options, END, NIGHTS},
    order::{self, By, Shelves, HEAD, NO_AUTHOR, NO_SERIES, ROW},
    shelf::{self, Card, Looked, Place, COVER},
    tongue::{Tongue, NAMES},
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
/// How long before the next book starts by itself.
const PAUSE: u64 = 15_000_000;
/// It doesn't if nobody has touched anything for so long.
const ASLEEP: u64 = 3 * 3600 * 1_000_000;
/// Remembers that the question about headphones was asked.
const ASKED: &str = "headset.txt";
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
    /// Minutes after midnight, if the machine knows.
    pub clock: Option<u32>,
    /// Whether the system passes on the buttons of headphones, if it can say.
    pub headset: Option<bool>,
    /// Bluetooth headphones are connected.
    pub phones: bool,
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
    Options,
    /// A book has ended.
    Done,
    /// May we turn on the buttons of headphones?
    Headset,
}

/// What can be done after a book.
#[derive(Clone, Copy, PartialEq)]
enum After {
    Next,
    Delete,
    Library,
}

/// The book that has just ended.
struct Finished {
    name: String,
    next: Option<Arc<Card>>,
    at: u64,
    /// The next one starts by itself soon.
    counting: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Key(u32),
    Item(usize),
    /// A way to lay out the library.
    Tab(By),
    Road,
}

/// The lines of the options screen.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Boost,
    Night,
    From,
    To,
    Next,
    Headset,
    Language,
    About,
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
    options: Options,
    /// The Switch's language, and the one on the screen.
    system: Tongue,
    tongue: Tongue,
    marks: Vec<Mark>,
    /// The chapters screen shows the bookmarks.
    marked: bool,
    finished: Option<Finished>,
    was_ended: bool,
    /// A finished book that may be deleted, to ask about once.
    offer: Option<String>,
    /// The delete screen was opened to ask that, or after a book.
    offering: bool,
    /// The night timer was turned off for this night.
    night_off: bool,
    /// When this screen came.
    shown: u64,
    /// When someone last did anything.
    touched: u64,
    /// Not asked yet about the buttons of headphones, and changed since the start.
    ask_headset: bool,
    headset_set: bool,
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
/// A choice of the night timer.
fn night(l: Tongue, minutes: u32) -> String {
    if minutes == END { l.say("end of chapter").into() } else { format!("{minutes} min") }
}
fn hour(l: Tongue, h: u32) -> String {
    if l != Tongue::default() {
        return format!("{h}:00");
    }
    format!("{} {}", (h + 11) % 12 + 1, if h < 12 { "AM" } else { "PM" })
}
fn bytes(l: Tongue, n: u64) -> String {
    if n >= 1_000_000_000 { l.number(format!("{:.1} {}", n as f64 / 1e9, l.say("GB"))) } else { format!("{} {}", (n / 1_000_000).max(1), l.say("MB")) }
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
        let options = Options::load(host);
        let system = Tongue::from_code(&host.language());
        let tongue = options.tongue(system);
        s.tongue.store(tongue.0, Relaxed);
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
            options,
            system,
            tongue,
            marks: shelf::load_whole(host, options::MARKS, options::read_marks),
            marked: false,
            finished: None,
            was_ended: false,
            offer: None,
            offering: false,
            night_off: false,
            shown: 0,
            touched: 0,
            ask_headset: host.load(ASKED).is_none(),
            headset_set: false,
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
        s.play.load(Relaxed) || s.web_on.load(Relaxed) || self.finished.as_ref().is_some_and(|f| f.counting)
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
        let (at, speed, boost) = (s.at.load(Relaxed).min(now.length), s.speed.load(Relaxed), s.boost.load(Relaxed));
        // The last seconds don't matter; of a very short one, fewer.
        let rest = (20 * now.rate as u64).min(now.length / 20);
        let done = s.ended.load(Relaxed) || at + rest >= now.length;
        if let Some(p) = self.places.iter_mut().find(|p| p.name == self.open) {
            let new = Place { at, speed, boost, done, length: now.length, rate: now.rate, ..p.clone() };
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
        let marks = s.marks.lock().take();
        if let Some(b) = marks {
            host.save(options::MARKS, &b);
        }
        if self.screen == Screen::Options {
            host.save(Options::FILE, self.options.text().as_bytes());
        }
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
            self.note = Some((format!("{}.", self.tongue.say(why)), self.now));
            return;
        }
        if self.open != name || s.ended.load(Relaxed) {
            self.note_place(s);
            let turn = self.places.iter().map(|p| p.turn).max().unwrap_or(0) + 1;
            let speed = s.speed.load(Relaxed);
            let i = self.places.iter().position(|p| p.name == name).unwrap_or_else(|| {
                self.places.push(Place { name: name.into(), at: 0, length: card.length, rate: card.rate.max(1), speed, boost: 0, done: false, turn });
                self.places.len() - 1
            });
            let p = &mut self.places[i];
            if p.done {
                (p.at, p.done) = (0, false);
            }
            p.turn = turn;
            // A few seconds back, to pick up the thread.
            s.speed.store(p.speed, Relaxed);
            s.boost.store(p.boost, Relaxed);
            s.open(name, p.at.saturating_sub(5 * p.rate as u64));
            (self.back, self.finished, self.was_ended) = (None, None, false);
            self.open = name.into();
            self.unsaved = true;
            self.save(s);
        }
        s.play.store(true, Relaxed);
        self.go(Screen::Player);
    }

    fn go(&mut self, to: Screen) {
        if to == Screen::Library {
            // A book ended with nobody looking: ask now, once.
            let offer = self.offer.take_if(|n| *n != self.open).filter(|n| self.card(n).is_some());
            if let Some(n) = offer {
                self.arrange();
                return self.ask_delete(n);
            }
            // Forget which one was picked: the current book is first again.
            if self.screen == Screen::Player {
                self.arrange();
                self.focus = self.find_book(&self.open).unwrap_or(0);
            }
        }
        (self.screen, self.pick, self.lines, self.scroll) = (to, 0, 0, 0.0);
        self.shown = self.now;
    }

    /// Whether to delete a book that has ended.
    fn ask_delete(&mut self, name: String) {
        self.about = name;
        self.go(Screen::Delete);
        self.offering = true;
    }

    /// The open book has just come to its end.
    fn finish(&mut self, s: &Shared) {
        let Some(card) = self.card(&self.open).cloned() else { return };
        self.note_place(s);
        self.save(s);
        let next = order::next(&self.cards, &self.places, &card);
        // Only where it isn't in the way of something else.
        let here = self.dark || matches!(self.screen, Screen::Player | Screen::Chapters | Screen::Options);
        let counting = here && next.is_some() && self.options.next && self.now - self.touched < ASLEEP;
        self.offer = Some(card.name.clone());
        self.finished = Some(Finished { name: card.name.clone(), next, at: self.now, counting });
        if here {
            self.go(Screen::Done);
        } else {
            self.note = Some((self.tongue.fill("Finished: {0}", &[&card.title]), self.now));
        }
    }
    fn after(&self) -> Vec<After> {
        match &self.finished {
            Some(Finished { next: Some(_), .. }) => vec![After::Next, After::Library, After::Delete],
            _ => vec![After::Library, After::Delete],
        }
    }
    fn play_next(&mut self, s: &Shared) {
        let Some(next) = self.finished.as_ref().and_then(|f| f.next.clone()) else { return };
        // A series is mostly read by the same voice, recorded as loudly.
        let (new, boost) = (self.place(&next.name).is_none(), s.boost.load(Relaxed));
        self.start(s, &next.name);
        if new {
            s.boost.store(boost, Relaxed);
        }
    }

    /// After the question about deleting: with the series, if there is more.
    fn go_on(&mut self, s: &Shared) {
        let next = self.finished.as_ref().filter(|_| self.offering).and_then(|f| f.next.clone());
        match next.filter(|n| self.card(&n.name).is_some()) {
            Some(_) if self.options.next => self.play_next(s),
            Some(_) => self.leave(),
            None => self.go(Screen::Library),
        }
    }

    /// Starts the night's sleep timer if it is time for it.
    fn night(&mut self, s: &Shared) {
        let Some(clock) = self.input.clock.filter(|_| self.options.night != 0) else { return };
        if !self.options.is_night(clock) {
            self.night_off = false;
        } else if !self.night_off && s.play.load(Relaxed) && s.sleep.load(Relaxed) == NO_TIMER {
            let m = self.options.night;
            s.sleep.store(if m == END { CHAPTER_END } else { m as i64 * 60 * 48_000 }, Relaxed);
            self.note = Some((self.tongue.fill("Good night. Sleep timer: {0}.", &[&night(self.tongue, m)]), self.now));
        }
    }

    fn bookmark(&mut self, s: &Shared) {
        let Some(now) = s.now() else { return };
        let (at, near) = (s.at.load(Relaxed).min(now.length), 3 * now.rate as u64);
        let t = clock(at / now.rate.max(1) as u64);
        if !self.marks.iter().any(|m| m.name == now.name && m.at.abs_diff(at) < near) {
            self.marks.push(Mark { name: now.name.clone(), at });
            self.save_marks(s);
        }
        self.note = Some((self.tongue.fill("Bookmark at {0}", &[&t]), self.now));
    }
    fn save_marks(&self, s: &Shared) {
        *s.marks.lock() = Some(options::write_marks(&self.marks));
    }
    /// The open book's bookmarks in order, as places in `marks`.
    fn marks_here(&self) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.marks.len()).filter(|i| self.marks[*i].name == self.open).collect();
        v.sort_by_key(|i| self.marks[*i].at);
        v
    }

    /// Turns the buttons of headphones on, from the next start of the Switch.
    fn allow_headset(&mut self, host: &impl Host) {
        let ok = host.settings().and_then(|b| {
            let new = options::allow_headset(&b)?;
            (b.is_empty() || host.save("system_settings.bak", &b)).then_some(())?;
            host.save_settings(new.as_bytes()).then_some(())
        });
        self.headset_set = ok.is_some();
        self.note = Some((self.tongue.say(if ok.is_some() { "Done. Restart the Switch to finish." } else { "Couldn't change Atmosphère's settings file." }).into(), self.now));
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
        if !all.is_empty() {
            self.touched = self.now;
        }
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
            if self.finished.as_ref().is_some_and(|f| f.next.is_some()) {
                return self.play_next(s);
            }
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

    fn sleep_next(&mut self, s: &Shared) {
        let m = 60 * 48_000;
        let left = s.sleep.load(Relaxed);
        let next = match left {
            NO_TIMER => 15 * m,
            CHAPTER_END => NO_TIMER,
            l => [15, 30, 45, 60].iter().map(|x| x * m).find(|x| *x > l + m / 2).unwrap_or(CHAPTER_END),
        };
        s.sleep.store(next, Relaxed);
        self.night_off = next == NO_TIMER;
    }

    fn details(&mut self, name: &str, from: Screen) {
        self.about = name.into();
        self.go(Screen::Details);
        self.from = from;
    }

    fn press(&mut self, s: &Shared, host: &impl Host, k: u32) {
        let step = |n: usize, len: usize, down: bool| if down { (n + 1).min(len.saturating_sub(1)) } else { n.saturating_sub(1) };
        // These come by themselves; a press meant for something else is no answer.
        if matches!(self.screen, Screen::Done | Screen::Headset) && self.now - self.shown < 700_000 {
            return;
        }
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
                    MINUS => self.ask = Some((self.tongue.say("Title, author, narrator or series").into(), self.only.clone())),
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
                        self.marked = false;
                        self.pick = s.now().map_or(0, |n| n.chapter_at(s.at.load(Relaxed)));
                    }
                    UP => self.go(Screen::Options),
                    DOWN => if let Some(to) = self.way_back() {
                        // Pressed again, it goes there once more.
                        self.back = Some((s.at.load(Relaxed), self.now));
                        s.go(to);
                    } else {
                        self.bookmark(s);
                    },
                    PLUS => self.quit = true,
                    _ => {}
                }
            }
            Screen::Chapters if matches!(k, L | R) => {
                self.marked = !self.marked;
                self.pick = if self.marked { 0 } else { s.now().map_or(0, |n| n.chapter_at(s.at.load(Relaxed))) };
            }
            Screen::Chapters if self.marked => {
                let all = self.marks_here();
                let mark = all.get(self.pick).copied();
                match k {
                    UP | DOWN => self.pick = step(self.pick, all.len(), k == DOWN),
                    LEFT => self.pick = self.pick.saturating_sub(8),
                    RIGHT => self.pick = (self.pick + 8).min(all.len().saturating_sub(1)),
                    A => if let Some(i) = mark {
                        let at = self.marks[i].at;
                        self.jump(s, at);
                        self.go(Screen::Player);
                    },
                    X => if let Some(i) = mark {
                        self.marks.remove(i);
                        self.save_marks(s);
                        self.pick = self.pick.min(all.len().saturating_sub(2));
                    },
                    Y => self.bookmark(s),
                    B | MINUS => self.go(Screen::Player),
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
                X => (self.screen, self.offering) = (Screen::Delete, false),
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
                    self.go_on(s);
                }
                // Asked at the end of the book: back means back to that.
                B if self.offering && self.finished.is_some() => self.go(Screen::Done),
                A | B if self.offering => self.go_on(s),
                A | B => (self.screen, self.pick) = (Screen::Details, 0),
                _ => {}
            },
            Screen::Done => {
                let all = self.after();
                match k {
                    UP | DOWN => self.pick = step(self.pick, all.len(), k == DOWN),
                    A => {
                        self.offer = None;
                        match all[self.pick.min(all.len() - 1)] {
                            After::Next => self.play_next(s),
                            After::Library => self.leave(),
                            After::Delete => {
                                let name = self.finished.as_ref().map(|f| f.name.clone()).unwrap_or_default();
                                self.ask_delete(name);
                            }
                        }
                    }
                    B => {
                        self.offer = None;
                        self.leave();
                    }
                    PLUS => self.quit = true,
                    _ => {}
                }
            }
            Screen::Headset => match k {
                LEFT | RIGHT => self.pick = (k == RIGHT) as usize,
                A | B => {
                    if k == A && self.pick == 1 {
                        self.allow_headset(host);
                    }
                    self.go(self.from);
                }
                _ => {}
            },
            Screen::Options => {
                let rows = self.rows();
                let row = rows[self.pick.min(rows.len() - 1)];
                match k {
                    UP | DOWN => self.pick = step(self.pick, rows.len(), k == DOWN),
                    LEFT | RIGHT | A => self.set(s, host, row, k),
                    B => {
                        host.save(Options::FILE, self.options.text().as_bytes());
                        self.go(Screen::Player);
                    }
                    _ => {}
                }
            }
            Screen::Find => match k {
                UP | DOWN => self.pick = step(self.pick, self.hits.as_ref().and_then(|h| h.as_ref().ok()).map_or(0, |h| h.len()), k == DOWN),
                A => if let Some(Ok(h)) = &self.hits {
                    if let Some(f) = h.get(self.pick) {
                        *s.picked.lock() = Some((self.about.clone(), f.clone()));
                        self.note = Some((self.tongue.say("Details updated.").into(), self.now));
                        self.screen = Screen::Details;
                        self.lines = 0;
                    }
                },
                X | Y => self.ask = Some((self.tongue.say("Title, author or Audible ID").into(), self.words.clone())),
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

    /// From the end of a book back to the library, where the next one is picked.
    fn leave(&mut self) {
        let next = self.finished.as_ref().and_then(|f| f.next.as_ref().map(|c| c.name.clone()));
        self.go(Screen::Library);
        self.arrange();
        self.focus = next.and_then(|n| self.find_book(&n)).or(self.find_book(&self.open)).unwrap_or(0);
    }

    fn rows(&self) -> Vec<Row> {
        let mut v = vec![Row::Boost, Row::Night];
        if self.options.night != 0 {
            v.extend([Row::From, Row::To]);
        }
        v.push(Row::Next);
        if self.input.headset.is_some() {
            v.push(Row::Headset);
        }
        v.extend([Row::Language, Row::About]);
        v
    }
    fn set(&mut self, s: &Shared, host: &impl Host, row: Row, k: u32) {
        // A goes on and starts again at the end; the arrows stop there.
        let turn = |i: usize, n: usize| match k {
            LEFT => i.saturating_sub(1),
            RIGHT => (i + 1).min(n - 1),
            _ => (i + 1) % n,
        };
        let hour = |h: u32| (h + if k == LEFT { 23 } else { 1 }) % 24;
        let o = &mut self.options;
        match row {
            Row::Boost => {
                let i = turn(s.boost.load(Relaxed) as usize / 3, 5);
                s.boost.store(i as u32 * 3, Relaxed);
            }
            Row::Night => {
                let i = NIGHTS.iter().position(|n| *n == o.night).unwrap_or(0);
                o.night = NIGHTS[turn(i, NIGHTS.len())];
                self.night_off = false;
            }
            Row::From => o.from = hour(o.from),
            Row::To => o.to = hour(o.to),
            Row::Next => o.next = !o.next,
            Row::Headset => if k == A && self.input.headset == Some(false) && !self.headset_set {
                self.go(Screen::Headset);
                self.from = Screen::Options;
            },
            Row::Language => {
                o.tongue = turn(o.tongue as usize, NAMES.len() + 1) as u32;
                self.tongue = o.tongue(self.system);
                s.tongue.store(self.tongue.0, Relaxed);
            }
            Row::About => if k == A {
                host.save(Options::FILE, o.text().as_bytes());
                let n = self.open.clone();
                self.details(&n, Screen::Player);
            },
        }
    }

    fn act(&mut self, s: &Shared, host: &impl Host, a: Act) {
        match (a, self.screen) {
            (Act::Key(k), _) => self.press(s, host, k),
            // The first tap chooses, the second one opens.
            (Act::Item(i), Screen::Library) if i != self.focus => self.focus = i,
            (Act::Item(i), Screen::Find | Screen::Delete | Screen::Options | Screen::Done | Screen::Headset) if i != self.pick => self.pick = i,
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
            (self.moved, self.touched) = (self.now, self.now);
        }
        if self.dark {
            // The press that wakes the screen does nothing else.
            if i.held != 0 && down != 0 || started {
                self.dark = false;
            }
            self.touching = i.touch.map(|t| (t, t, true));
            return;
        }
        if down != 0 || started {
            // Someone is there, and will choose.
            if let Some(f) = &mut self.finished {
                f.counting = false;
            }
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
                Screen::Delete | Screen::Done | Screen::Headset => {}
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
            self.note = Some((self.tongue.say(if gone { "Deleted." } else { "Couldn't delete it." }).into(), self.now));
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

        // The one time this is asked: when headphones are first there.
        let asking = self.ask_headset && input.phones && input.headset == Some(false);
        if asking && !self.dark && self.touching.is_none() && input.touch.is_none() && input.held == 0 && matches!(self.screen, Screen::Library | Screen::Player) {
            self.ask_headset = false;
            if host.settings().is_some() {
                host.save(ASKED, b"asked");
                let from = self.screen;
                (self.screen, self.pick, self.from, self.shown) = (Screen::Headset, 0, from, self.now);
                self.acts.clear();
                self.moved = self.now;
            }
        }
        self.hands(s, host);
        let ended = s.ended.load(Relaxed) && !self.open.is_empty();
        if ended && !self.was_ended {
            self.finish(s);
        }
        self.was_ended = ended;
        if self.finished.as_ref().is_some_and(|f| f.counting && self.now - f.at > PAUSE) {
            self.play_next(s);
        }
        // Not while it is being set.
        if self.screen != Screen::Options {
            self.night(s);
        }
        let playing = s.play.load(Relaxed);
        if s.slept.swap(false, Relaxed) {
            self.paused_at = self.now;
            self.note = Some((self.tongue.say("Sleep timer: stopped here.").into(), self.now));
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
            Screen::Options => self.settings(s),
            Screen::Done => self.done(s),
            Screen::Headset => self.may_we(),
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
        let all: Vec<_> = all.iter().map(|h| (h.0, self.tongue.say(h.1), h.2)).collect();
        // Smaller if another language needs more room.
        let mut size = 20.0;
        while size > 14.0 && self.hints_at(&all, size, false) > W - 60.0 {
            size -= 1.0;
        }
        self.hints_at(&all, size, true);
    }
    /// How wide they are, after drawing them if asked to.
    fn hints_at(&mut self, all: &[(&str, &str, u32)], size: f32, draw: bool) -> f32 {
        let c = &mut self.canvas;
        let wide = |c: &Canvas, k: &str| (c.width(Face::Bold, 17.0, k) + 16.0).max(28.0);
        let last = size * 1.3;
        let gap = |what: &str| if what.is_empty() { 5.0 } else { last };
        let words = |c: &Canvas, what: &str| if what.is_empty() { 0.0 } else { 9.0 + c.width(Face::Plain, size, what) };
        let total: f32 = all.iter().map(|h| wide(c, h.0) + words(c, h.1) + gap(h.1)).sum::<f32>() - last;
        if !draw {
            return total;
        }
        let mut x = (W - total) / 2.0;
        for (k, what, key) in all {
            let (w, from) = (wide(c, k), x);
            c.round(x, 666.0, w, 28.0, 14.0, FAINT);
            c.text(Face::Bold, 17.0, x + (w - c.width(Face::Bold, 17.0, k)) / 2.0, 686.0, INK, k);
            x += w;
            if !what.is_empty() {
                x = c.text(Face::Plain, size, x + 9.0, 687.0, DIM, what);
            }
            let side = gap(what) / 2.0;
            self.acts.push(([from - side, 648.0, x - from + side * 2.0, 72.0], Act::Key(*key)));
            x += gap(what);
        }
        total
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
            return (self.tongue.say(why).into(), 0.0);
        }
        let rate = card.rate.max(1) as u64;
        match self.place(&card.name) {
            Some(p) if p.done => (self.tongue.say("Finished").into(), 1.0),
            Some(p) if p.at > 0 => {
                let left = card.length.saturating_sub(p.at) / rate * 100 / p.speed.max(1) as u64;
                (self.tongue.fill("{0} left", &[&long(left)]), p.at as f32 / card.length.max(1) as f32)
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
            c.text(Face::Plain, 26.0, 100.0, 236.0, DIM, self.tongue.say("Audiobooks for the long way home."));
            let t = if s.scanned.load(Relaxed) { "Nothing to listen to yet. Press Y to add a book from your phone or computer." } else { "Looking for your books…" };
            let t = self.tongue.say(t);
            c.text(Face::Plain, c.fit(Face::Plain, 26.0, t, W - 200.0), 100.0, 330.0, INK, t);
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
                let h = if h == NO_AUTHOR || h == NO_SERIES { self.tongue.say(h) } else { h };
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
            let t = c.clip(Face::Title, 34.0, &self.tongue.fill("Nothing here matches “{0}”.", &[&self.only]), 780.0);
            c.text(Face::Title, 34.0, GRID_X, 190.0, INK, &t);
            c.text(Face::Plain, 23.0, GRID_X, 230.0, DIM, self.tongue.say("It looks in titles, authors, narrators and series."));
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
        for t in [&card.author, &self.tongue.series(&card.series)] {
            if !t.is_empty() {
                let t = c.clip(Face::Plain, 21.0, t, 330.0);
                c.text(Face::Plain, 21.0, 60.0, y, DIM, &t);
                y += 28.0;
            }
        }
        c.text(Face::Bold, 24.0, 60.0, y + 8.0, if card.problem.is_some() { WARN } else { LAMP }, &left);
        let x = 60.0 + c.width(Face::Bold, 24.0, &left) + 16.0;
        c.text(Face::Plain, 19.0, x, y + 7.0, DIM, self.tongue.say(&card.kind()));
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
            let name = self.tongue.say(by.name());
            let (on, w) = (by == self.by, c.width(Face::Bold, 20.0, name) + 28.0);
            if on {
                c.round(x, 38.0, w, 34.0, 17.0, LAMP);
            }
            c.text(Face::Bold, 20.0, x + 14.0, 62.0, if on { NIGHT } else { DIM }, name);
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
        let by = if card.narrator.is_empty() { card.author.clone() } else { self.tongue.fill("{0}, read by {1}", &[&card.author, &card.narrator]) };
        for t in [&by, &self.tongue.series(&card.series)] {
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
                let name = if name.is_empty() { self.tongue.fill("Part {0}", &[&format!("{}", i + 1)]) } else { name.clone() };
                let name = c.clip(Face::Bold, 31.0, &name, room);
                c.text(Face::Bold, 31.0, x, y, LAMP, &name);
                y += 32.0;
                let left = n.chapter_end(i).saturating_sub(at) / rate * 100 / speed;
                c.text(Face::Plain, 21.0, x, y, DIM, &self.tongue.fill("Chapter {0} of {1}, {2} left in it", &[&format!("{}", i + 1), &format!("{}", n.chapters.len()), &clock(left)]));
            }
            None => { c.text(Face::Plain, 26.0, x, y, DIM, self.tongue.say("Opening…")); }
        }
        // What is set: speed and the sleep timer.
        let sleep = match s.sleep.load(Relaxed) {
            NO_TIMER => None,
            CHAPTER_END => Some(String::from(self.tongue.say("Sleep at chapter end"))),
            l => Some(self.tongue.fill("Sleep in {0}", &[&if l < 60 * 48_000 { clock(l as u64 / 48_000) } else { long(l as u64 / 48_000) }])),
        };
        let boost = s.boost.load(Relaxed);
        let mut cx = x;
        let chips = [
            (self.tongue.number(format!("{}.{}×", speed / 100, speed / 10 % 10)), speed != 100, ZR),
            (sleep.clone().unwrap_or(self.tongue.say("No sleep timer").into()), sleep.is_some(), Y),
            (self.tongue.say(if playing { "Playing" } else if s.ended.load(Relaxed) { "Finished" } else { "Paused" }).into(), !playing, A),
            (if boost > 0 { format!("+{boost} dB") } else { String::new() }, true, UP),
            (self.tongue.say("Options").into(), false, UP),
        ];
        let last = chips.len() - 1;
        let all: f32 = chips.iter().filter(|t| !t.0.is_empty()).map(|t| c.width(Face::Bold, 19.0, &t.0) + 42.0).sum::<f32>() + 8.0;
        let size = libm::floorf(19.0 * ((room + 50.0) / all).min(1.0));
        for (i, (t, on, key)) in chips.into_iter().enumerate() {
            if t.is_empty() {
                continue;
            }
            // The way to the options is the only one that says which button.
            let mark = if i == last { 20.0 } else { 0.0 };
            let w = c.width(Face::Bold, size, &t) + 30.0 + mark;
            c.round(cx, 372.0, w, 34.0, 17.0, if on { alpha(LAMP, 0.2) } else { alpha(FAINT, 0.55) });
            if mark > 0.0 {
                c.shape(&[(cx + 14.0, 393.0), (cx + 28.0, 393.0), (cx + 21.0, 384.0)], DIM);
            }
            c.text(Face::Bold, size, cx + 15.0 + mark, 395.5, if on { LAMP } else { DIM }, &t);
            self.acts.push(([cx - 5.0, 360.0, w + 10.0, 58.0], Act::Key(key)));
            cx += w + 12.0;
        }
        if self.drag.is_some() {
            // What is under the finger, above it where it can be seen.
            let name = now.as_ref().filter(|n| n.chapters.len() > 1).map(|n| {
                let i = n.chapter_at(at);
                if n.chapters[i].title.is_empty() { self.tongue.fill("Part {0}", &[&format!("{}", i + 1)]) } else { n.chapters[i].title.clone() }
            });
            let slow = self.touching.map_or(1.0, |t| fine(t.1 .1));
            let time = format!("{}{}", clock(at / rate), if slow == 1.0 { "" } else { self.tongue.say(if slow > 0.1 { "  slow" } else { "  very slow" }) });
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
            let t = self.tongue.fill("Back to {0}", &[&clock(t.0 / rate)]);
            let w = c.width(Face::Bold, 20.0, &t) + 76.0;
            let bx = (W - w) / 2.0;
            c.round(bx, ROAD + 24.0, w, 36.0, 18.0, alpha(FAINT, a));
            c.shape(&[(bx + 20.0, ROAD + 37.0), (bx + 36.0, ROAD + 37.0), (bx + 28.0, ROAD + 48.0)], alpha(LAMP, a));
            c.text(Face::Bold, 20.0, bx + 50.0, ROAD + 49.0, alpha(INK, a), &t);
            self.acts.push(([bx - 10.0, ROAD + 36.0, w + 20.0, 46.0], Act::Key(DOWN)));
        } else if now.is_some() && self.note.is_none() {
            let t = self.tongue.say("Bookmark");
            let w = c.width(Face::Bold, 18.0, t) + 58.0;
            let bx = (W - w) / 2.0;
            c.shape(&[(bx + 14.0, ROAD + 34.0), (bx + 28.0, ROAD + 34.0), (bx + 21.0, ROAD + 43.0)], DIM);
            c.text(Face::Bold, 18.0, bx + 40.0, ROAD + 45.0, DIM, t);
            self.acts.push(([bx - 10.0, ROAD + 36.0, w + 20.0, 46.0], Act::Key(DOWN)));
        }
        // Bookmarks are flags beside the road.
        for i in self.marks_here() {
            let x = ROAD_X + ROAD_W * (self.marks[i].at as f64 / len as f64) as f32;
            let c = &mut self.canvas;
            c.rect(x - 1.0, ROAD + 3.0, 2.0, 15.0, LAMP);
            c.shape(&[(x, ROAD + 8.0), (x + 9.0, ROAD + 12.5), (x, ROAD + 17.0)], LAMP);
        }
        let c = &mut self.canvas;
        c.text(Face::Bold, 22.0, ROAD_X, ROAD + 46.0, INK, &clock(at / rate));
        let t = self.tongue.fill("{0} to go", &[&long(len.saturating_sub(at) / rate * 100 / speed)]);
        let t = if s.ended.load(Relaxed) { self.tongue.say("Home.").into() } else { t };
        c.text(Face::Bold, 22.0, ROAD_X + ROAD_W - c.width(Face::Bold, 22.0, &t), ROAD + 46.0, INK, &t);
        self.hints(&[
            ("A", if playing { "Pause" } else { "Play" }, A), ("‹", "", LEFT), ("›", "30 s", RIGHT), ("L", "", L), ("R", if now.as_ref().is_some_and(|n| n.chapters.len() < 2) { "5 min" } else { "Chapter" }, R),
            ("ZL", "", ZL), ("ZR", "Speed", ZR), ("Y", "Sleep", Y), ("X", "Screen off", X), ("−", "Chapters", MINUS), ("B", "Library", B),
        ]);
    }

    fn heading(&mut self, t: &str, under: &str) {
        let c = &mut self.canvas;
        let t = self.tongue.say(t);
        c.text(Face::Title, c.fit(Face::Title, 38.0, t, 1000.0), 100.0, 80.0, INK, t);
        let u = c.clip(Face::Plain, 22.0, under, 1000.0);
        c.text(Face::Plain, 22.0, 100.0, 112.0, DIM, &u);
    }

    fn chapters(&mut self, s: &Shared) {
        let Some(n) = s.now() else { return self.go(Screen::Player) };
        let title = self.card(&n.name).map(|c| c.title.clone()).unwrap_or_default();
        self.heading(if self.marked { "Bookmarks" } else { "Chapters" }, &title);
        let tabs = [("Chapters", !self.marked), ("Bookmarks", self.marked)].map(|t| (self.tongue.say(t.0), t.1));
        let mut tx = W - 90.0 - tabs.iter().map(|t| self.canvas.width(Face::Bold, 19.0, t.0) + 40.0).sum::<f32>();
        for (t, on) in tabs {
            let c = &mut self.canvas;
            let w = c.width(Face::Bold, 19.0, t) + 30.0;
            c.round(tx, 50.0, w, 34.0, 17.0, if on { LAMP } else { alpha(FAINT, 0.55) });
            c.text(Face::Bold, 19.0, tx + 15.0, 73.5, if on { NIGHT } else { DIM }, t);
            if !on {
                self.acts.push(([tx, 36.0, w, 62.0], Act::Key(R)));
            }
            tx += w + 10.0;
        }
        if self.marked {
            return self.bookmarks(&n);
        }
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
            let name = if name.is_empty() { self.tongue.fill("Part {0}", &[&format!("{}", i + 1)]) } else { name.clone() };
            let name = c.clip(Face::Plain, 25.0, &name, 860.0);
            c.text(Face::Plain, 25.0, 108.0, y + 36.0, col, &name);
            let t = clock((n.chapter_end(i) - n.chapters[i].start) / n.rate.max(1) as u64);
            c.text(Face::Plain, 22.0, W - 108.0 - c.width(Face::Plain, 22.0, &t), y + 36.0, DIM, &t);
            self.acts.push(([84.0, y, W - 168.0, 61.0], Act::Item(i)));
        }
        self.hints(&[("A", "Go there", A), ("‹", "", LEFT), ("›", "Page", RIGHT), ("L", "", L), ("R", "Bookmarks", R), ("B", "Back", B)]);
    }

    fn bookmarks(&mut self, n: &Now) {
        let all = self.marks_here();
        self.pick = self.pick.min(all.len().saturating_sub(1));
        let top = self.pick.saturating_sub(4).min(all.len().saturating_sub(8));
        for (row, i) in (top..all.len().min(top + 8)).enumerate() {
            let y = 144.0 + row as f32 * 61.0;
            let at = self.marks[all[i]].at.min(n.length);
            let c = &mut self.canvas;
            if i == self.pick {
                c.round(84.0, y, W - 168.0, 55.0, 8.0, alpha(DUSK, 1.0));
                c.rect(84.0, y + 10.0, 4.0, 35.0, LAMP);
            }
            let k = n.chapter_at(at);
            let name = &n.chapters[k].title;
            let name = if name.is_empty() { self.tongue.fill("Part {0}", &[&format!("{}", k + 1)]) } else { name.clone() };
            let rate = n.rate.max(1) as u64;
            let name = if n.chapters.len() < 2 { String::from(self.tongue.say("Bookmark")) } else { self.tongue.fill("{0}, {1} in", &[&name, &clock((at - n.chapters[k].start) / rate)]) };
            let name = c.clip(Face::Plain, 25.0, &name, 860.0);
            c.text(Face::Plain, 25.0, 108.0, y + 36.0, INK, &name);
            let t = clock(at / rate);
            c.text(Face::Plain, 22.0, W - 108.0 - c.width(Face::Plain, 22.0, &t), y + 36.0, DIM, &t);
            self.acts.push(([84.0, y, W - 168.0, 61.0], Act::Item(i)));
        }
        if all.is_empty() {
            self.canvas.text(Face::Plain, 25.0, 100.0, 200.0, DIM, self.tongue.say("None in this book yet. Press Y here, or Down while listening."));
            return self.hints(&[("Y", "Add one here", Y), ("L", "", L), ("R", "Chapters", R), ("B", "Back", B)]);
        }
        self.hints(&[("A", "Go there", A), ("X", "Remove", X), ("Y", "Add one here", Y), ("L", "", L), ("R", "Chapters", R), ("B", "Back", B)]);
    }

    fn settings(&mut self, s: &Shared) {
        let title = self.card(&self.open).map(|c| c.title.clone()).unwrap_or_default();
        self.heading("Options", &title);
        let rows = self.rows();
        self.pick = self.pick.min(rows.len() - 1);
        let (o, l) = (self.options.clone(), self.tongue);
        // One less than it takes to reach the line below.
        let tall = (448.0 / rows.len() as f32).min(62.0);
        for (i, row) in rows.iter().enumerate() {
            let y = 140.0 + i as f32 * tall;
            let (name, value, arrows) = match row {
                Row::Boost => ("Volume boost, for this book", match s.boost.load(Relaxed) { 0 => String::from("Off"), b => format!("+{b} dB") }, true),
                Row::Night => ("Sleep timer that starts itself at night", if o.night == 0 { "Off".into() } else { night(l, o.night) }, true),
                Row::From => ("Night begins", hour(l, o.from), true),
                Row::To => ("Night ends", hour(l, o.to), true),
                Row::Next => ("Next book in the series", if o.next { "Starts by itself" } else { "Asks first" }.into(), true),
                Row::Headset => ("Buttons on Bluetooth headphones", if self.input.headset == Some(true) { "On" } else if self.headset_set { "On after a restart" } else { "Off" }.into(), false),
                Row::Language => ("Language", match NAMES.get((o.tongue as usize).wrapping_sub(1)) {
                    Some(n) => String::from(*n),
                    None => l.fill("{0} (the Switch's)", &[NAMES[self.system.0 as usize]]),
                }, true),
                Row::About => ("About this book", String::new(), false),
            };
            let (name, value) = (l.say(name), l.say(&value));
            let on = i == self.pick;
            let c = &mut self.canvas;
            if on {
                c.round(84.0, y, W - 168.0, tall - 6.0, 8.0, DUSK);
                c.rect(84.0, y + 10.0, 4.0, tall - 26.0, LAMP);
            }
            let line = y + tall / 2.0 + 5.0;
            c.text(Face::Plain, 25.0, 108.0, line, INK, name);
            let w = c.width(Face::Bold, 24.0, value);
            let right = W - 144.0;
            c.text(Face::Bold, 24.0, right - w, line, if on { LAMP } else { DIM }, value);
            self.acts.push(([84.0, y, W - 168.0, tall], Act::Item(i)));
            if on && arrows {
                let c = &mut self.canvas;
                let m = y + tall / 2.0 - 3.0;
                c.shape(&[(right - w - 26.0, m), (right - w - 16.0, m - 8.0), (right - w - 16.0, m + 8.0)], LAMP);
                c.shape(&[(right + 26.0, m), (right + 16.0, m - 8.0), (right + 16.0, m + 8.0)], LAMP);
                self.acts.push(([right - w - 60.0, y, 60.0, tall], Act::Key(LEFT)));
                self.acts.push(([right, y, 60.0, tall], Act::Key(RIGHT)));
            }
        }
        let say = match rows[self.pick] {
            Row::Boost => "Makes a quiet recording louder. Loud parts are held back, so nothing crackles.".into(),
            Row::Night | Row::From | Row::To => match self.input.clock {
                Some(t) => l.fill("Starts when you listen at night, unless a timer is already on. The Switch's clock says {0}.", &[&format!("{}:{:02}", t / 60, t % 60)]),
                None => "The Switch doesn't know what time it is, so this can't work now.".into(),
            },
            Row::Next => "When a book ends. It never does so if nothing was pressed for three hours.".into(),
            Row::Headset if self.input.headset == Some(true) || self.headset_set => "Play and pause, and 30 seconds back or on.".into(),
            Row::Headset => "Press A to turn them on.".into(),
            Row::Language | Row::About => String::new(),
        };
        let say = l.say(&say);
        let size = self.canvas.fit(Face::Plain, 20.0, say, W - 200.0);
        self.canvas.text(Face::Plain, size, 100.0, 616.0, DIM, say);
        self.hints(&[("‹", "", LEFT), ("›", "Change", RIGHT), ("B", "Back", B)]);
    }

    /// Two or more answers in a row, the picked one lit.
    fn answers(&mut self, all: &[&str], y: f32, warn: usize) {
        let mut x = 450.0;
        for (i, t) in all.iter().enumerate() {
            let t = self.tongue.say(t);
            let c = &mut self.canvas;
            let w = c.width(Face::Bold, 25.0, t) + 64.0;
            let on = i == self.pick;
            c.round(x, y, w, 58.0, 29.0, if !on { alpha(FAINT, 0.55) } else if i == warn { WARN } else { LAMP });
            c.text(Face::Bold, 25.0, x + 32.0, y + 37.0, if on { NIGHT } else { DIM }, t);
            self.acts.push(([x, y - 10.0, w, 78.0], Act::Item(i)));
            x += w + 22.0;
        }
    }

    fn done(&mut self, s: &Shared) {
        let Some((name, next, at, counting)) = self.finished.as_ref().map(|f| (f.name.clone(), f.next.clone(), f.at, f.counting)) else { return self.go(Screen::Library) };
        let Some(card) = self.card(&name).cloned() else { return self.go(Screen::Library) };
        self.cover(s, &card, 100.0, 80.0, 300.0, 1.0);
        let all = self.after();
        self.pick = self.pick.min(all.len() - 1);
        let (x, room) = (450.0, W - 450.0 - 100.0);
        let c = &mut self.canvas;
        c.text(Face::Title, 38.0, x, 110.0, INK, self.tongue.say("Home. You finished this one."));
        let mut y = 160.0;
        for l in c.wrap(Face::Bold, 26.0, &card.title, room, 2) {
            c.text(Face::Bold, 26.0, x, y, LAMP, &l);
            y += 34.0;
        }
        if let Some(n) = &next {
            let t = c.clip(Face::Bold, 24.0, &self.tongue.fill("Next: {0}", &[&n.title]), room);
            c.text(Face::Bold, 24.0, x, y + 8.0, INK, &t);
            let t = if counting { "It starts by itself. Press any button to stop that." } else { "It waits for you." };
            let t = self.tongue.say(t);
            c.text(Face::Plain, c.fit(Face::Plain, 23.0, t, room), x, y + 40.0, DIM, t);
            if counting {
                // A ring that empties around the seconds.
                let left = PAUSE.saturating_sub(self.now - at);
                let (mx, my, part) = (250.0, 488.0, left as f32 / PAUSE as f32);
                let mut ring = |part: f32, color| {
                    let at = |i: f32, r: f32| {
                        let a = core::f32::consts::TAU * i.min(part * 72.0) / 72.0;
                        (mx - r * libm::sinf(a), my - r * libm::cosf(a))
                    };
                    for i in 0..libm::ceilf(part * 72.0) as i32 {
                        let (i, j) = (i as f32, i as f32 + 1.0);
                        c.shape(&[at(i, 78.0), at(j, 78.0), at(j, 90.0), at(i, 90.0)], color);
                    }
                };
                ring(1.0, FAINT);
                ring(part, LAMP);
                let t = format!("{}", left.div_ceil(1_000_000));
                c.text(Face::Bold, 96.0, mx - c.width(Face::Bold, 96.0, &t) / 2.0, my + 34.0, LAMP, &t);
            }
        } else if !card.series.is_empty() {
            c.text(Face::Plain, 23.0, x, y + 8.0, DIM, self.tongue.say("There is no later book of this series here to go on with."));
        }
        for (i, a) in all.iter().enumerate() {
            let t = match a {
                After::Next => self.tongue.fill("Play {0}", &[next.as_ref().map_or("", |n| &n.title[..])]),
                After::Library => self.tongue.say("Keep it, and go to the library").into(),
                After::Delete => self.tongue.fill("Delete it and free {0}", &[&bytes(self.tongue, card.size)]),
            };
            let c = &mut self.canvas;
            let t = c.clip(Face::Bold, 25.0, &t, room - 64.0);
            let (w, y, on) = (c.width(Face::Bold, 25.0, &t) + 64.0, 300.0 + i as f32 * 76.0, i == self.pick);
            c.round(x, y, w, 58.0, 29.0, if on { LAMP } else { alpha(FAINT, 0.55) });
            c.text(Face::Bold, 25.0, x + 32.0, y + 37.0, if on { NIGHT } else { DIM }, &t);
            self.acts.push(([x, y - 8.0, w, 74.0], Act::Item(i)));
        }
        self.hints(&[("A", "Choose", A), ("B", "Library", B)]);
    }

    fn may_we(&mut self) {
        let room = W - 450.0 - 100.0;
        let c = &mut self.canvas;
        // Headphones.
        let at = |i: f32, r: f32| {
            let a = core::f32::consts::PI * i / 32.0;
            (250.0 - r * libm::cosf(a), 232.0 - r * libm::sinf(a))
        };
        for i in 0..32 {
            // Each overlaps the next, so no seams show.
            let (i, j) = (i as f32, i as f32 + 1.4);
            c.shape(&[at(i, 96.0), at(i, 112.0), at(j, 112.0), at(j, 96.0)], LAMP);
        }
        c.round(126.0, 214.0, 46.0, 92.0, 20.0, LAMP);
        c.round(328.0, 214.0, 46.0, 92.0, 20.0, LAMP);
        let t = self.tongue.say("Use the buttons on your headphones?");
        c.text(Face::Title, c.fit(Face::Title, 38.0, t, room), 450.0, 110.0, INK, t);
        let say = "The Switch ignores the pause button on Bluetooth headphones unless a system setting is on. Marlow can add that setting to Atmosphère's settings file on the SD card.\n\nIt applies to the whole Switch, from the next restart. This is only asked once; you can change your mind under Options while listening.";
        for (i, l) in c.wrap(Face::Plain, 23.0, self.tongue.say(say), room, 11).iter().enumerate() {
            c.text(Face::Plain, 23.0, 450.0, 160.0 + i as f32 * 32.0, DIM, l);
        }
        self.answers(&["No thanks", "Turn them on"], 520.0, usize::MAX);
        self.hints(&[("‹", "", LEFT), ("›", "Choose", RIGHT), ("A", if self.pick == 1 { "Turn them on" } else { "No thanks" }, A)]);
    }

    fn about(&mut self, s: &Shared) {
        let Some(card) = self.card(&self.about).cloned() else { return self.go(Screen::Library) };
        self.cover(s, &card, 100.0, 80.0, 300.0, 1.0);
        let (left, part) = self.left(&card);
        let c = &mut self.canvas;
        let mut y = 420.0;
        let rate = card.rate.max(1) as u64;
        let read = if card.narrator.is_empty() { String::new() } else { self.tongue.fill("Read by {0}", &[&card.narrator]) };
        let file = format!("{}, {}", self.tongue.say(&card.kind()), bytes(self.tongue, card.size));
        for t in [&card.author, &read, &self.tongue.series(&card.series), &card.year, &long(card.length / rate), &file] {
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
            self.tongue.say(match (card.looked, s.online.load(Relaxed)) {
                (Looked::Nothing, _) => "No match in Audible's catalog. Press Y to look for it yourself.",
                (Looked::NotYet, true) => "Not looked up yet. Marlow keeps trying while there is internet; press Y to search now.",
                _ => "No description. Press Y to look for one.",
            })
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
        c.text(Face::Title, 38.0, x, 110.0, INK, self.tongue.say(if self.offering { "You finished this one. Delete it?" } else { "Delete this book?" }));
        let mut y = 160.0;
        for l in c.wrap(Face::Bold, 26.0, &card.title, room, 2) {
            c.text(Face::Bold, 26.0, x, y, LAMP, &l);
            y += 34.0;
        }
        let l = self.tongue;
        let what = if card.name.ends_with('/') {
            "This deletes all its MP3s from the SD card. It can't be undone.\nYour place is kept, in case you add the same folder again."
        } else {
            "This deletes the file from the SD card. It can't be undone.\nYour place is kept, in case you add the same file again."
        };
        let mut say = format!("{}, {}\n\n{}", l.say(&card.kind()), bytes(l, card.size), l.say(what));
        if let Some(kind) = twin {
            say.push('\n');
            say += &l.fill("Your {0} copy stays.", &[l.say(&kind)]);
        }
        for l in c.wrap(Face::Plain, 23.0, &say, room, 9) {
            c.text(Face::Plain, 23.0, x, y, DIM, &l);
            y += 32.0;
        }
        self.answers(&["Keep it", "Delete"], y.max(440.0), 1);
        self.hints(&[("‹", "", LEFT), ("›", "Choose", RIGHT), ("A", if pick == 1 { "Delete" } else { "Keep it" }, A), ("B", "Back", B)]);
    }

    fn find(&mut self) {
        let Some(card) = self.card(&self.about).cloned() else { return self.go(Screen::Library) };
        let ours = meta::minutes(&card);
        self.heading("Which book is this?", &self.tongue.fill("Your file runs {0}. The right one should be about as long.", &[&long(ours as u64 * 60)]));
        let c = &mut self.canvas;
        c.round(100.0, 134.0, W - 200.0, 50.0, 25.0, alpha(FAINT, 0.6));
        let t = c.clip(Face::Plain, 24.0, &self.words, W - 300.0);
        c.text(Face::Plain, 24.0, 126.0, 167.0, INK, &t);
        self.acts.push(([100.0, 124.0, W - 200.0, 70.0], Act::Key(X)));
        let failed;
        let say = match &self.hits {
            None => Some("Looking in Audible's catalog…"),
            Some(Err(why)) => {
                failed = self.tongue.fill("Couldn't search Audible: {0}.", &[&self.tongue.why(why)]);
                Some(&failed[..])
            }
            Some(Ok(h)) if h.is_empty() => Some("Nothing found. Press X to try other words, or the Audible ID (it starts with B0)."),
            _ => None,
        };
        if let Some(t) = say {
            for (i, l) in c.wrap(Face::Plain, 25.0, self.tongue.say(t), W - 200.0, 4).iter().enumerate() {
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
                let by = if f.narrator.is_empty() { f.author.clone() } else { self.tongue.fill("{0}, read by {1}", &[&f.author, &f.narrator]) };
                let by = c.clip(Face::Plain, 20.0, &by, 800.0);
                c.text(Face::Plain, 20.0, 108.0, y + 62.0, DIM, &by);
                let same = f.minutes > 0 && f.minutes.abs_diff(ours) <= (ours / 100).max(3);
                let t = if f.minutes == 0 { String::new() } else { long(f.minutes as u64 * 60) };
                c.text(Face::Bold, 22.0, W - 108.0 - c.width(Face::Bold, 22.0, &t), y + 34.0, if same { LAMP } else { DIM }, &t);
                if same {
                    let t = self.tongue.say("same length");
                    c.text(Face::Plain, 18.0, W - 108.0 - c.width(Face::Plain, 18.0, t), y + 62.0, LAMP, t);
                }
                self.acts.push(([84.0, y, W - 168.0, 88.0], Act::Item(i)));
            }
        }
        self.hints(&[("A", "Use this one", A), ("X", "Search for something else", X), ("B", "Back", B)]);
    }

    fn add(&mut self, s: &Shared) {
        self.heading("Add books", self.tongue.say("From a phone or computer on the same Wi-Fi."));
        let l = self.tongue;
        let ip = self.input.ip;
        let pin = s.pin.load(Relaxed);
        let c = &mut self.canvas;
        let x = 500.0;
        if ip == [0; 4] {
            let t = l.say("The Switch isn't on Wi-Fi. Connect it in System Settings, then come back.");
            c.text(Face::Plain, c.fit(Face::Plain, 26.0, t, W - 200.0), 100.0, 220.0, WARN, t);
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
                c.text(Face::Plain, 20.0, 100.0, 150.0 + side + 30.0, DIM, l.say("Scan with your phone's camera"));
            }
            c.text(Face::Plain, 22.0, x, 176.0, DIM, l.say("or open this in a browser"));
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
            let t = if u.done { l.say("Here").into() } else { format!("{:.0}%", f * 100.0) };
            c.text(Face::Bold, 21.0, W - 100.0 - c.width(Face::Bold, 21.0, &t), y, if u.done { LAMP } else { DIM }, &t);
            c.rect(x, y + 12.0, W - 100.0 - x, 4.0, FAINT);
            c.rect(x, y + 12.0, (W - 100.0 - x) * f, 4.0, LAMP);
            y += 52.0;
        }
        let on = s.online.load(Relaxed);
        let trouble = s.trouble.lock().clone().filter(|_| on);
        if let Some(why) = trouble {
            let t = l.fill("Couldn't look books up: {0}.", &[&l.why(&why)]);
            for (i, l) in c.wrap(Face::Plain, 20.0, &t, W - 200.0, 2).iter().enumerate() {
                c.text(Face::Plain, 20.0, 100.0, 550.0 + i as f32 * 26.0, WARN, l);
            }
        }
        let t = l.say(if on {
            "Book details: on. Titles and authors are sent to Audible (Amazon) to find narrators and descriptions."
        } else {
            "Book details: off. Nothing is sent to Audible unless you search yourself."
        });
        c.text(Face::Plain, c.fit(Face::Plain, 20.0, t, W - 200.0), 100.0, 612.0, DIM, t);
        self.hints(&[("B", "Done", B), ("X", if on { "Turn book details off" } else { "Turn book details on" }, X)]);
    }
}
