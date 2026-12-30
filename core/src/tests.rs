extern crate std;
use crate::web::*;
use alloc::{collections::BTreeMap, format, string::{String, ToString}, vec, vec::Vec};

#[derive(Default)]
struct Card(BTreeMap<String, Vec<u8>>, u64);
impl Store for Card {
    fn size(&mut self, n: &str) -> Option<u64> { self.0.get(n).map(|f| f.len() as u64) }
    fn free(&mut self) -> u64 { self.1 }
    fn append(&mut self, n: &str, d: &[u8]) -> bool { self.0.entry(n.into()).or_default().extend(d); true }
    fn finish(&mut self, p: &str, n: &str) -> Result<(), &'static str> {
        let f = self.0.remove(p).unwrap();
        if f[0] == b'!' { return Err("no") }
        self.0.insert(n.into(), f); Ok(())
    }
}
/// Hands over the request a few bytes at a time.
struct Line(Vec<u8>, usize, usize, Vec<u8>);
impl Conn for Line {
    fn read(&mut self, b: &mut [u8]) -> usize {
        let n = b.len().min(self.2).min(self.0.len() - self.1);
        b[..n].copy_from_slice(&self.0[self.1..self.1 + n]); self.1 += n; n
    }
    fn write(&mut self, b: &[u8]) -> bool { self.3.extend(b); true }
}
fn ask(s: &mut Server, card: &mut Card, req: &[u8], step: usize) -> (u32, String) {
    let mut l = Line(req.to_vec(), 0, step, vec![]);
    s.handle(&mut l, card, &mut vec![0; 9000]);
    let t = String::from_utf8(l.3).unwrap();
    let Some((h, b)) = t.split_once("\r\n\r\n") else { return (0, t) };
    (h[9..12].parse().unwrap(), b.to_string())
}
fn put(name: &str, total: usize, at: usize, claim: usize, body: &[u8]) -> Vec<u8> {
    let mut r = format!("PUT /book?name={name}&size={total}&tag=ab1&at={at} HTTP/1.1\r\nHost: x\r\nX-Pin: 123456\r\nContent-Length: {claim}\r\n\r\n").into_bytes();
    r.extend(body); r
}
fn new() -> (Server, Card) { (Server::new("123456".into()), Card(BTreeMap::new(), 1 << 40)) }

#[test]
fn a_book_arrives_in_pieces_even_when_the_line_drops() {
    let (mut s, mut card) = new();
    let book: Vec<u8> = (0..50_000u32).map(|i| (i * 7 + i / 256) as u8).collect();
    for step in [1, 7, 100_000] {
        card.0.clear();
        assert_eq!(ask(&mut s, &mut card, &put("My%20Book.m4b", 50_000, 0, 20_000, &book[..20_000]), step), (200, "20000".into()));
        // Promises 20000 bytes, and the line drops after 5000.
        assert_eq!(ask(&mut s, &mut card, &put("My%20Book.m4b", 50_000, 20_000, 20_000, &book[20_000..25_000]), step).0, 0);
        assert_eq!(ask(&mut s, &mut card, &put("My%20Book.m4b", 50_000, 40_000, 10_000, &book[40_000..]), step), (416, "25000".into()));
        assert_eq!(ask(&mut s, &mut card, b"GET /book?name=My%20Book.m4b&size=50000&tag=ab1 HTTP/1.1\r\nX-Pin: 123456\r\n\r\n", step), (200, "25000".into()));
        assert_eq!(ask(&mut s, &mut card, &put("My%20Book.m4b", 50_000, 25_000, 25_000, &book[25_000..]), step), (200, "50000".into()));
        assert_eq!(card.0.len(), 1);
        assert!(card.0["My Book.m4b"] == book);
        assert_eq!(ask(&mut s, &mut card, &put("My%20Book.m4b", 50_000, 0, 1, b"x"), step).0, 409);
    }
}

#[test]
fn only_books_and_only_in_the_folder() {
    let (mut s, mut card) = new();
    for bad in ["..%2Fx.m4b", "..%5Cx.m4b", "%2Fx.m4b", "sdmc%3Ax.m4b", "x.nro", "x.m4b%00.nro", ".m4b", "a%0Ab.m4b", "%ff.m4b", "x.m4b.part", "%2", ""] {
        let code = ask(&mut s, &mut card, &put(bad, 3, 0, 3, b"abc"), 99).0;
        assert_eq!(code, 400, "{bad}");
    }
    assert!(card.0.is_empty());
    assert!(safe_name(&(String::from_utf8(vec![b'a'; 300]).unwrap() + ".m4b")).is_none());
    assert!(safe_name("Où est Zoé – 1.M4B").is_some());
    assert_eq!(ask(&mut s, &mut card, &put("x.m4b", 3, 0, 3, b"!bc"), 99), (422, "no".into()));
    assert_eq!(ask(&mut s, &mut card, &put("x.m4b", 5 << 30, 0, 3, b"abc"), 99).0, 413);
    card.1 = 1000;
    assert_eq!(ask(&mut s, &mut card, &put("x.m4b", 3, 0, 3, b"abc"), 99).0, 507);
}

#[test]
fn wrong_pins_lock_the_door() {
    let (mut s, mut card) = new();
    let req = |pin: &str| format!("GET /book?name=a.m4b&size=5&tag=a HTTP/1.1\r\nX-Pin: {pin}\r\n\r\n").into_bytes();
    assert_eq!(ask(&mut s, &mut card, &req("123456"), 9).0, 200);
    for _ in 0..20 { assert_eq!(ask(&mut s, &mut card, b"GET /book HTTP/1.1\r\n\r\n", 9).0, 401) }
    for _ in 0..10 { assert_eq!(ask(&mut s, &mut card, &req("000000"), 9).0, 401) }
    assert!(s.locked());
    assert_eq!(ask(&mut s, &mut card, &req("123456"), 9).0, 403);
    assert_eq!(ask(&mut s, &mut card, b"GET / HTTP/1.1\r\n\r\n", 9).0, 200);
}

#[test]
fn nonsense_is_refused() {
    let (mut s, mut card) = new();
    for bad in [&b"\r\n\r\n"[..], b"GET\r\n\r\n", b"PUT /book?name HTTP/1.1\r\n\r\n", b"PUT / HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
        b"PUT / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n", b"PUT / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n", b"\xff\xfe\r\n\r\n"] {
        assert_eq!(ask(&mut s, &mut card, bad, 3).0, 400);
    }
    assert_eq!(ask(&mut s, &mut card, &vec![b'a'; 20_000], 500).0, 431);
    assert_eq!(ask(&mut s, &mut card, b"DELETE /book HTTP/1.1\r\n\r\n", 500).0, 404);
}

#[test]
fn speed_changes_time_but_not_pitch() {
    use crate::stretch::Stretch;
    // A voice-like buzz at 140 Hz whose loudness comes and goes.
    let sound = |i: usize| {
        let t = i as f64 / 48000.0;
        let v: f64 = (1..12).map(|h| libm::sin(t * 140.0 * h as f64 * 6.283185307) / h as f64).sum();
        (v * (0.2 + 0.1 * libm::sin(t * 9.0))) as f32
    };
    for speed in [0.5f32, 0.8, 1.0, 1.25, 1.7, 2.0, 3.0] {
        let (mut s, mut n) = (Stretch::default(), 0usize);
        let mut out = vec![0f32; 48000 * 2 * 10];
        for part in out.chunks_mut(4096) {
            s.fill(speed, part, |b| for o in b.chunks_exact_mut(2) { o[0] = sound(n); o[1] = o[0]; n += 1 });
        }
        let used = n - s.behind();
        let ratio = used as f32 / 480_000.0;
        assert!((ratio / speed - 1.0).abs() < 0.01, "{speed}: {ratio}");
        // Pitch: the lag that best matches the sound with itself.
        let m: Vec<f32> = out.chunks_exact(2).map(|c| c[0]).skip(96_000).take(24_000).collect();
        let like = |lag: usize| m[lag..].iter().zip(&m).map(|(a, b)| a * b).sum::<f32>();
        let best = (250..480).max_by(|a, b| like(*a).total_cmp(&like(*b))).unwrap();
        assert!((48000.0 / best as f32 - 140.0).abs() < 1.5, "{speed}: {}", 48000.0 / best as f32);
        // Clean joins: no step bigger than the sound itself makes.
        let step = |v: &[f32]| v.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        let plain: Vec<f32> = (0..480_000).map(sound).collect();
        assert!(step(&m) < step(&plain) * 1.3, "{speed}: {} {}", step(&m), step(&plain));
        if speed == 1.0 {
            assert!(out.chunks_exact(2).enumerate().all(|(i, c)| c[0] == sound(i)));
        }
    }
}

#[test]
fn places_survive_the_trip_and_damage_is_noticed() {
    use crate::shelf::*;
    let p = |n: &str, at| Place { name: n.into(), at, length: 900, rate: 44100, speed: 125, boost: 6, done: at == 900, turn: 3 };
    let all = vec![p("Où est Zoé.m4b", 5), p("tab\tin name.m4b", 900)];
    let b = write_places(&all);
    assert_eq!(read_places(&b).unwrap(), all);
    assert_eq!(read_places(&write_places(&[])).unwrap(), vec![]);
    for cut in 0..b.len() { assert!(read_places(&b[..cut]).is_none(), "{cut}") }
}

#[test]
fn cards_survive_the_trip() {
    use crate::shelf::*;
    let c = Card { name: "a.m4b".into(), title: "Título".into(), author: "É".into(), length: 7, rate: 44100, problem: None, cover: true, about: "Long".into(), looked: Looked::Found, ..Card::default() };
    let c = Card { tint: [1, 2, 3], ..c };
    let b = pack(&c);
    assert_eq!(unpack("a.m4b", &b).unwrap(), (c.clone(), vec![]));
    for cut in 0..b.len() { assert!(unpack("a", &b[..cut]).is_none(), "{cut}") }
    // All of them in one file; any damage at all is noticed.
    let all = vec![Card { size: 5 << 32, ..c.clone() }, Card { name: "Où.mp3".into(), problem: Some("Copy-protected"), ..Card::default() }];
    let b = pack_list(all.iter());
    assert_eq!(unpack_list(&b).unwrap(), all);
    assert_eq!(unpack_list(&pack_list([].iter())).unwrap(), vec![]);
    for i in 0..b.len() {
        assert!(unpack_list(&b[..i]).is_none(), "{i}");
        let mut bad = b.clone();
        bad[i] ^= 4;
        assert!(unpack_list(&bad).is_none(), "{i}");
    }
}

/// A card as older versions wrote it, with the cover inside.
fn old_card(title: &str, px: &[u8]) -> Vec<u8> {
    let mut b = b"MRL3".to_vec();
    b.extend([0; 13]);
    b.push(1); // looked up and found
    for w in [title, "", "", "", "", "", ""] {
        b.extend((w.len() as u16).to_le_bytes());
        b.extend(w.as_bytes());
    }
    b.extend(px);
    b
}

#[test]
fn the_library_opens_from_its_list_and_is_put_right() {
    use crate::{engine::*, shelf::*, ui::*, Host};
    use core::sync::atomic::Ordering::Relaxed;
    let d = Disk(Default::default(), Default::default(), 4);
    let px = [200u8, 100, 50].repeat(COVER * COVER);
    d.save(&key("1.m4b", 0), &old_card("Old", &px));
    let start = |d: &Disk| {
        let s = Shared::new();
        s.online.store(false, Relaxed);
        while librarian(&s, d) {}
        s
    };
    let titles = |s: &Shared| { let mut v: Vec<_> = s.cards.lock().iter().map(|c| c.title.clone()).collect(); v.sort(); v };
    let s = start(&d);
    assert_eq!(titles(&s), ["0", "2", "3", "Old"]);
    // The old card was split, and keeps what was looked up.
    let c = unpack("1.m4b", &d.load(&key("1.m4b", 0)).unwrap()).unwrap();
    assert!(c.1.is_empty() && c.0.cover && c.0.tint == [200, 100, 50] && c.0.looked == Looked::Found);
    assert!(d.load(&cover_key("1.m4b", 0)).unwrap() == px);
    save_list(&s, &d);
    // From here the list alone is enough.
    for i in 0..4 { d.delete_own(&key(&format!("{i}.m4b"), 0)) }
    d.1.lock().unwrap().clear();
    let s = start(&d);
    assert_eq!(titles(&s), ["0", "2", "3", "Old"]);
    save_list(&s, &d);
    assert!(d.1.lock().unwrap().is_empty(), "nothing had changed, but it wrote");
    // A book that went, one that came, and one that is another file now.
    let mut list = unpack_list(&d.load(LIST).unwrap()).unwrap();
    list.retain(|c| c.name != "0.m4b");
    list.iter_mut().find(|c| c.name == "2.m4b").unwrap().size = 77;
    list.push(Card { name: "gone.m4b".into(), title: "Gone".into(), ..Card::default() });
    d.save(LIST, &pack_list(list.iter()));
    let s = start(&d);
    assert_eq!(titles(&s), ["0", "2", "3", "Old"]);
    assert!(s.cards.lock().iter().all(|c| c.size == 0));
    assert!(d.load(LIST).is_none(), "a list known to be wrong was left");
    save_list(&s, &d);
    assert_eq!(unpack_list(&d.load(LIST).unwrap()).unwrap().len(), 4);
    // Damaged: every book is still found.
    d.save(&key("1.m4b", 0), &old_card("Old", &px));
    d.save(LIST, b"marlow library 1\nxxxxxxxxxxxxxxxx");
    assert_eq!(titles(&start(&d)).len(), 4);
    // Covers come when they are seen.
    let s = start(&d);
    let mut app = App::new(&d, &s);
    app.frame(&s, &d, &Input::default());
    assert_eq!(*s.want.lock(), ["1.m4b"]);
    while librarian(&s, &d) {}
    app.frame(&s, &d, &Input::default());
    assert!(app.canvas.patches.iter().any(|p| p.texture >= 2 && p.rgba[..4] == [200, 100, 50, 255]));
}

#[test]
fn the_right_edition_or_none() {
    use crate::{meta::*, shelf::*};
    let page = br#"{"products":[
      {"title":"Project Hail Mary","runtime_length_min":"1025","authors":[{"name":"Andy Weir"}],"narrators":[{"name":"William Angiuli"}]},
      {"title":"Summary of Project Hail Mary","runtime_length_min":970},
      {"title":"Project Hail Mary","runtime_length_min":970,"authors":[{"name":"Andy Weir"}],"narrators":[{"name":"Ray Porter"}],"release_date":"2021-05-04",
       "series":[{"title":"Hail","sequence":"1"}],"publisher_summary":"<p>One &amp; two<br>three</p>","product_images":{"500":"https://m.media-amazon.com/images/I/5.jpg"}}]}"#;
    let card = |min: u64| Card { title: "Project Hail Mary: A Novel".into(), rate: 100, length: min * 6000, ..Card::default() };
    let mut c = card(971);
    let art = choose(&c, page).unwrap().unwrap().fill(&mut c);
    assert_eq!((&c.narrator[..], &c.series[..], &c.year[..], &c.about[..]), ("Ray Porter", "Hail, Book 1", "2021", "One & two\nthree"));
    assert_eq!(art.unwrap(), "https://m.media-amazon.com/images/I/5.jpg");
    assert!(choose(&card(500), page).unwrap().is_none());
    assert!(choose(&Card { title: "The Widow".into(), ..card(970) }, page).unwrap().is_none());
    assert!(choose(&c, b"<html>Sign in to Wi-Fi").is_none());
    assert!(choose(&c, b"{}").is_none());
    let u = searches(&Card { author: "A & B".into(), ..card(1) });
    assert!(u.len() == 2 && u[1].ends_with("title=Project%20Hail%20Mary&author=A"), "{u:?}");
    assert_eq!(list(page).unwrap().len(), 3);
    assert_eq!(list(br#"{"product":{"title":"X","runtime_length_min":5}}"#).unwrap()[0].minutes, 5);
    assert!(list(br#"{"product":{"asin":"B000000000"}}"#).unwrap().is_empty());
    assert!(search(" b08g9prs1k ").contains("/B08G9PRS1K?"));
    assert!(search("nightstand").ends_with("keywords=nightstand") && search("Ann Leckie").ends_with("keywords=Ann%20Leckie"));
    assert_eq!(plain("a < b &bogus; &#8217;x  <i>y</i> <"), "a < b &bogus; ’x y <");
}

/// A host with no internet that counts how often it is asked.
struct Cut(core::sync::atomic::AtomicU64, core::sync::atomic::AtomicU32);
struct NoFile;
impl crate::Source for NoFile {
    fn len(&mut self) -> u64 { 0 }
    fn read_at(&mut self, _: u64, _: &mut [u8]) -> bool { false }
}
impl crate::Host for Cut {
    type File = NoFile;
    fn list(&self, _: &str) -> alloc::vec::Vec<alloc::string::String> { alloc::vec![] }
    fn size(&self, _: &str) -> Option<u64> { None }
    fn add(&self, _: &str, _: &[u8]) -> bool { false }
    fn rename_book(&self, _: &str, _: &str) -> bool { false }
    fn open(&self, _: &str) -> Option<NoFile> { None }
    fn load(&self, _: &str) -> Option<alloc::vec::Vec<u8>> { None }
    fn save(&self, _: &str, _: &[u8]) -> bool { true }
    fn delete_book(&self, _: &str) -> bool { false }
    fn delete_own(&self, _: &str) {}
    fn micros(&self) -> u64 { self.0.load(core::sync::atomic::Ordering::Relaxed) }
    fn random(&self) -> u64 { 4 }
    fn fetch(&self, _: &str, _: usize) -> Result<alloc::vec::Vec<u8>, alloc::string::String> {
        self.1.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        Err("cut off".into())
    }
    fn rest(&self) {}
}
#[test]
fn failed_lookups_wait() {
    use core::sync::atomic::Ordering::Relaxed;
    let (h, s) = (Cut(Default::default(), Default::default()), crate::engine::Shared::new());
    s.scanned.store(true, Relaxed);
    let card = crate::shelf::Card { name: "a.m4b".into(), title: "A".into(), ..Default::default() };
    s.cards.lock().push(alloc::sync::Arc::new(card));
    // A day of asking every 50 ms: 6 waits of 30 s to 16 min, then every 32.
    for t in 0..24 * 3600 * 20u64 {
        h.0.store(t * 50_000, Relaxed);
        crate::engine::finder(&s, &h);
    }
    assert!((45..=60).contains(&h.1.load(Relaxed)), "{}", h.1.load(Relaxed));
    // Someone searching doesn't wait, and hears why it failed.
    let n = h.1.load(Relaxed);
    *s.asked.lock() = Some("words".into());
    crate::engine::finder(&s, &h);
    assert_eq!(h.1.load(Relaxed), n + 1);
    assert_eq!(s.answer.lock().take().unwrap().err().unwrap(), "cut off");
}

/// Files in memory, and what was saved in what order.
#[derive(Default)]
struct Disk(std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>>, std::sync::Mutex<Vec<String>>, usize);
impl crate::Host for Disk {
    type File = NoFile;
    fn size(&self, _: &str) -> Option<u64> { None }
    fn add(&self, _: &str, _: &[u8]) -> bool { false }
    fn rename_book(&self, _: &str, _: &str) -> bool { false }
    fn list(&self, _: &str) -> Vec<String> { (0..self.2).map(|i| format!("{i}.m4b")).collect() }
    fn open(&self, _: &str) -> Option<NoFile> { Some(NoFile) }
    fn load(&self, k: &str) -> Option<Vec<u8>> { self.0.lock().unwrap().get(k).cloned() }
    fn save(&self, k: &str, b: &[u8]) -> bool {
        self.0.lock().unwrap().insert(k.into(), b.to_vec());
        self.1.lock().unwrap().push(k.into());
        true
    }
    fn delete_book(&self, k: &str) -> bool { self.1.lock().unwrap().push(format!("delete {k}")); true }
    fn delete_own(&self, k: &str) { self.0.lock().unwrap().remove(k); }
    fn micros(&self) -> u64 { 0 }
    fn random(&self) -> u64 { 4 }
    fn fetch(&self, _: &str, _: usize) -> Result<Vec<u8>, String> { Err("no".into()) }
    fn rest(&self) {}
}
#[test]
fn damaged_places_come_back_from_the_copy() {
    use crate::{shelf::*, Host};
    let place = |at| Place { name: "a.m4b".into(), at, length: 900, rate: 44100, speed: 100, boost: 0, done: false, turn: 1 };
    let (old, new) = (write_places(&[place(5)]), write_places(&[place(7)]));
    let d = Disk::default();
    d.save(PLACES, &old);
    assert_eq!(load_places(&d), [place(5)]);
    // Damaged in every possible place it could be cut, and by one bad byte.
    for cut in 0..new.len() {
        d.save(PLACES, &new[..cut]);
        assert_eq!(load_places(&d), [place(5)], "cut at {cut}");
        assert_eq!(d.load("places.bad").unwrap(), &new[..cut]);
    }
    // The power went between the last two steps of a save.
    d.0.lock().unwrap().remove(PLACES);
    d.save("places.txt.new", &new);
    assert_eq!(load_places(&d), [place(7)]);
    d.save("places.txt.new", &new[..9]);
    assert_eq!(load_places(&d), [place(5)]);
    assert_eq!(load_places(&Disk::default()), []);
}
#[test]
fn places_are_saved_during_a_long_scan() {
    use core::sync::atomic::Ordering::Relaxed;
    let (d, s) = (Disk(Default::default(), Default::default(), 3000), crate::engine::Shared::new());
    std::thread::scope(|t| {
        t.spawn(|| while !s.scanned.load(Relaxed) { crate::engine::librarian(&s, &d); });
        while s.cards.lock().len() < 5 { std::thread::yield_now() }
        *s.places.lock() = Some(b"here".to_vec());
    });
    let order = d.1.lock().unwrap();
    let at = order.iter().position(|k| k == "places.txt").unwrap();
    assert!(at < 2990, "saved after {at} books");
}
#[test]
fn waiting_for_a_lock_naps() {
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static NAPS: AtomicU32 = AtomicU32::new(0);
    crate::engine::NAP.call_once(|| || { NAPS.fetch_add(1, Relaxed); std::thread::yield_now() });
    let s = crate::engine::Shared::new();
    std::thread::scope(|t| {
        let held = s.cards.lock();
        let w = t.spawn(|| s.cards.lock().len());
        while NAPS.load(Relaxed) == 0 { std::thread::yield_now() }
        drop(held);
        assert_eq!(w.join().unwrap(), 0);
    });
}

struct Mem(Vec<u8>);
impl crate::Source for Mem {
    fn len(&mut self) -> u64 { self.0.len() as u64 }
    fn read_at(&mut self, at: u64, b: &mut [u8]) -> bool {
        let Some(s) = self.0.get(at as usize..).and_then(|s| s.get(..b.len())) else { return false };
        b.copy_from_slice(s);
        true
    }
}
/// An empty MPEG 1 frame, 44.1 kHz stereo, with bitrate number `rate`.
fn mp3_frame(rate: u8, pad: bool) -> Vec<u8> {
    let h = [0xff, 0xfb, rate << 4 | (pad as u8) << 1, 0];
    let mut f = vec![0; mp3::head(h).unwrap().size];
    f[..4].copy_from_slice(&h);
    f
}
fn id3(frames: &[(&[u8], Vec<u8>)]) -> Vec<u8> {
    let mut b = vec![];
    for (n, d) in frames {
        b.extend(*n);
        b.extend((d.len() as u32).to_be_bytes());
        b.extend([0, 0]);
        b.extend(d);
    }
    let n = b.len();
    let mut t = b"ID3\x03\0\0".to_vec();
    t.extend([(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127]);
    t.extend(b);
    t
}
#[test]
fn mp3_frames_are_counted_the_same_from_anywhere() {
    use crate::{m4b::*, mpeg::*};
    // Frames of every length, with rubbish after some, as in a damaged file.
    let mut b = id3(&[(b"TIT2", b"\0Name".to_vec())]);
    let mut starts = vec![];
    for i in 0..1000usize {
        if i % 97 == 50 { b.extend(vec![0xff; i % 300]); b.extend([0; 9]) }
        starts.push(b.len() as u64);
        b.extend(mp3_frame((i * 7 % 14 + 1) as u8, i % 3 == 0));
    }
    b.extend(b"TAG"); b.extend([0; 125]);
    let mut m = Mem(b);
    assert_eq!(Book::open(&mut m).err(), Some(Error::NeedsScan));
    assert!(scan(&mut m, &mut || true).is_some());
    let made = scan(&mut m, &mut || true).unwrap();
    let book = Book::open_with(&mut m, Some(&made)).ok().unwrap();
    assert_eq!((book.packets, &book.title[..], book.chapters.len()), (1000, "Name", 1));
    let (x, mut ahead) = (book.mpeg.as_ref().unwrap(), Ahead::new(256 << 10));
    for n in (0..1000).rev() {
        let mut c = x.seek(&mut ahead, &mut m, n);
        let Step::Frame(at, _) = x.next(&mut ahead, &mut m, &mut c) else { panic!("{n}") };
        assert_eq!(at, starts[n], "frame {n}");
    }
    // Another file's index is refused, and so is a broken one.
    m.0.push(0);
    assert_eq!(Book::open_with(&mut m, Some(&made)).err(), Some(Error::NeedsScan));
    m.0.pop();
    assert_eq!(Book::open_with(&mut m, Some(&made[..made.len() - 1])).err(), Some(Error::NeedsScan));
}
#[test]
fn mp3_tags_give_the_book_its_name_and_chapters() {
    use crate::{m4b::*, meta, shelf};
    let own = |k: &str, v: &str| (&b"TXXX"[..], format!("\x03{k}\0{v}").into_bytes());
    let chap = |i: u8, ms: u32, name: &str| {
        let mut d = vec![b'c', i, 0];
        d.extend(ms.to_be_bytes()); d.extend([0; 12]);
        d.extend(b"TIT2"); d.extend((name.len() as u32 + 1).to_be_bytes()); d.extend([0, 0, 3]); d.extend(name.bytes());
        (&b"CHAP"[..], d)
    };
    let wide: Vec<u8> = [1, 0xff, 0xfe].into_iter().chain("Größe 本".encode_utf16().flat_map(|c| c.to_le_bytes())).collect();
    let mut b = id3(&[
        (b"TIT2", wide), (b"TPE1", b"\0A. Author".to_vec()), own("narrated_by", "N"), own("SERIES", "S"), own("SERIES-PART", "5"),
        own("asin", "B0CW23CC7L"), chap(1, 0, "Start"), chap(3, 9_000, "Late"), chap(2, 5_000, "Middle"), chap(4, 90_000_000, "Outside"),
        (b"APIC", b"\0image/png\0\x03\0PICTURE".to_vec()),
    ]);
    // Evenly long frames need no index; padding as programs do it.
    let (each, mut sum) = (144.0 * 64000.0 / 44100.0, 0);
    for i in 0..1000 {
        let next = ((i + 1) as f64 * each) as usize;
        let f = mp3_frame(5, next - sum > 208);
        sum += f.len();
        b.extend(f);
    }
    let book = Book::open(&mut Mem(b)).ok().unwrap();
    assert_eq!((&book.title[..], &book.author[..], &book.narrator[..], &book.series[..]), ("Größe 本", "A. Author", "N", "S, Book 5"));
    assert_eq!((book.packets, book.cover()), (1000, Some(&b"PICTURE"[..])));
    assert_eq!(book.chapters.iter().map(|c| (c.start, &c.title[..])).collect::<Vec<_>>(), [(0, "Start"), (220_500, "Middle"), (396_900, "Late")]);
    // The ID is asked for first, and survives being saved.
    let card = shelf::Card { title: book.title, asin: book.asin, ..Default::default() };
    assert!(meta::searches(&card)[0].contains("/products/B0CW23CC7L?"));
    assert_eq!(shelf::unpack("", &shelf::pack(&card)).unwrap().0, card);
}

#[test]
fn deleting_takes_a_choice_and_only_that_book() {
    use crate::{engine::*, ui::*, Host};
    let (d, s) = (Disk(Default::default(), Default::default(), 3), Shared::new());
    let mut app = App::new(&d, &s);
    while librarian(&s, &d) {}
    let deleted = |d: &Disk| d.1.lock().unwrap().iter().filter(|x| x.starts_with("delete ")).cloned().collect::<Vec<_>>();
    let mut press = |k: u32| for held in [k, 0] {
        app.frame(&s, &d, &Input { held, ..Default::default() });
        while librarian(&s, &d) {}
    };
    press(0);
    press(RIGHT); // the second book
    for k in [X, X, A, X, B, X, RIGHT, LEFT, A] { press(k) } // looks, but keeps it each time
    assert!(deleted(&d).is_empty());
    for k in [X, RIGHT, A] { press(k) }
    assert_eq!(deleted(&d), ["delete 1.m4b"]);
    assert_eq!(s.cards.lock().iter().map(|c| c.name.clone()).collect::<Vec<_>>(), ["0.m4b", "2.m4b"]);
    // Its card is gone too; the others' stay.
    assert!(d.load(&crate::shelf::key("1.m4b", 0)).is_none() && d.load(&crate::shelf::key("0.m4b", 0)).is_some());
    for k in [A, A, B, X] { press(k) } // it is safe to go on
    assert_eq!(deleted(&d).len(), 1);
}

#[test]
fn a_tap_on_a_book_that_just_went_is_harmless() {
    use crate::{engine::*, ui::*};
    use core::sync::atomic::Ordering::Relaxed;
    let (d, s) = (Disk(Default::default(), Default::default(), 3), Shared::new());
    let mut app = App::new(&d, &s);
    while librarian(&s, &d) {}
    s.online.store(false, Relaxed);
    let third = Some((432.0 + 2.0 * 204.0 + 90.0, 200.0));
    app.frame(&s, &d, &Input::default());
    app.frame(&s, &d, &Input { touch: third, ..Default::default() });
    s.cards.lock().pop();
    app.frame(&s, &d, &Input::default());
    app.frame(&s, &d, &Input::default());
}

#[test]
fn the_library_in_every_order() {
    use crate::{order::*, shelf::*};
    use std::sync::Arc;
    let card = |title: &str, author: &str, series: &str| Arc::new(Card { name: format!("{title}.{author}"), title: title.into(), author: author.into(), series: series.into(), narrator: "Ray Porter".into(), ..Card::default() });
    let all = [
        card("The Widow", "John Grisham", ""),
        card("Heaven's River", "Dennis E. Taylor", "Bobiverse, Book 4"),
        card("Not Till We Are Lost", "Dennis E. Taylor", "Bobiverse, Book 5"),
        card("We Are Legion", "Dennis E. Taylor, Someone Else", "Bobiverse, Book 1"),
        card("Roadkill", "Dennis E. Taylor", ""),
        card("Interlude", "Dennis E. Taylor", "Bobiverse, Book 10"),
        card("1984", "", ""),
        card("École", "Zoé Ångström", ""),
        card("A Zebra", "Kurt Vonnegut Jr.", ""),
    ];
    let place = |i: usize, turn| Place { name: all[i].name.clone(), at: 1, length: 9, rate: 1, speed: 100, boost: 0, done: false, turn };
    let places = [place(4, 1), place(0, 2)];
    let show = |by, words: &str| arrange(&all, &places, by, words);
    let titles = |s: &Shelves| s.books.iter().map(|c| c.title.clone()).collect::<Vec<_>>();
    let heads = |s: &Shelves| s.rows.iter().filter_map(|r| r.head.clone()).collect::<Vec<_>>();
    assert_eq!(titles(&show(By::Recent, ""))[..3], ["The Widow", "Roadkill", "1984"]);
    let t = show(By::Title, "");
    assert_eq!(titles(&t), ["1984", "École", "Heaven's River", "Interlude", "Not Till We Are Lost", "Roadkill", "We Are Legion", "The Widow", "A Zebra"]);
    assert_eq!(t.marks.iter().map(|m| &m.1[..]).collect::<String>(), "#EHINRWZ");
    assert!(heads(&t).is_empty());
    let a = show(By::Author, "");
    assert_eq!(heads(&a), ["Zoé Ångström", "John Grisham", "Dennis E. Taylor", "Kurt Vonnegut Jr.", "No author"]);
    assert_eq!(titles(&a)[2..7], ["We Are Legion", "Heaven's River", "Not Till We Are Lost", "Interlude", "Roadkill"]);
    assert_eq!(heads(&show(By::Series, "")), ["Bobiverse", "Not in a series"]);
    // Searching: any order, any case, no accents needed, narrators too.
    for (words, n) in [("taylor LOST", 1), ("angstrom", 1), ("ecole", 1), ("heavens", 1), ("ray porter", 9), ("bobiverse 1", 2), ("zzz", 0), ("…", 9), ("", 9)] {
        assert_eq!(show(By::Title, words).books.len(), n, "{words}");
    }
    // Moving about always lands on a book, and every book can be reached.
    let many: Vec<_> = (0..57).map(|i| card(&format!("{} {i}", ["Ash", "Birch", "Cedar", "Oak"][i % 4]), &format!("A B{}", i % 9 / (1 + i % 3)), if i % 5 == 0 { "" } else { "S, Book 1.5" })).collect();
    for by in By::ALL {
        for words in ["", "ash", "none of them"] {
            let s = arrange(&many, &[], by, words);
            let n = s.books.len();
            assert_eq!(s.rows.iter().map(|r| r.count).sum::<usize>(), n);
            assert!(s.rows.iter().all(|r| (1..=COLS).contains(&r.count) && s.row(r.first + r.count - 1) == s.row(r.first)));
            assert!(s.rows.windows(2).all(|r| r[0].first + r[0].count == r[1].first && r[1].y >= r[0].y + ROW));
            for i in 0..n {
                assert!([1, -1, 5, -5, 1000, -1000].iter().all(|r| s.down(i, *r) < n));
                assert!(s.skip(i, true) < n && s.skip(i, true) >= i && s.skip(i, false) <= i);
            }
            assert_eq!((s.down(0, 1), s.skip(0, true), s.skip(0, false)).2, 0);
        }
    }
}

#[test]
fn files_are_sorted_into_books() {
    use crate::folder::*;
    let l = |x: &[&str]| x.iter().map(|s| String::from(*s)).collect::<Vec<_>>();
    assert_eq!(
        books(l(&["b.m4b", "One/2.mp3", "One/10.mp3", "One/cover.jpg", "A/B/CD1/1.mp3", "A/B/Disc 02/1.mp3", "A/lone.MP3", "x.zip", "CD1/1.mp3", "CD1/2.mp3",
            "._b.m4b", ".hidden/1.mp3", ".hidden/2.mp3", "A/c.m4a", "notes.txt", "Party 1/1.mp3", "b.m4b.99-x.part", "up/../1.mp3"])),
        l(&["A/B/", "A/c.m4a", "A/lone.MP3", "CD1/", "One/", "Party 1/1.mp3", "b.m4b", "x.zip"])
    );
    let mut n = l(&["10 b.mp3", "2 a.mp3", "CD2/1.mp3", "CD10/1.mp3", "cd1/9.mp3", "02 a.mp3", "1.mp3", "Ünd.mp3", "99999999999999999999999.mp3"]);
    n.sort_by(|a, b| natural(a, b));
    assert_eq!(n, l(&["1.mp3", "02 a.mp3", "2 a.mp3", "10 b.mp3", "99999999999999999999999.mp3", "cd1/9.mp3", "CD2/1.mp3", "CD10/1.mp3", "Ünd.mp3"]));
}

/// A card in memory that can be made to fail after so many writes.
struct Ram(std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>>>, core::sync::atomic::AtomicUsize);
struct RamFile(std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>>>, String);
impl crate::Source for RamFile {
    fn len(&mut self) -> u64 { self.0.lock().unwrap().get(&self.1).map_or(0, |b| b.len() as u64) }
    fn read_at(&mut self, at: u64, b: &mut [u8]) -> bool {
        let all = self.0.lock().unwrap();
        let Some(s) = all.get(&self.1).and_then(|s| s.get(at as usize..)).and_then(|s| s.get(..b.len())) else { return false };
        b.copy_from_slice(s);
        true
    }
    fn other(&self, name: &str) -> Option<Self> { Some(RamFile(self.0.clone(), name.into())) }
}
impl crate::Host for Ram {
    type File = RamFile;
    fn list(&self, f: &str) -> Vec<String> { self.0.lock().unwrap().keys().filter_map(|k| k.strip_prefix(f)).filter(|k| !k.starts_with("own:")).map(String::from).collect() }
    fn size(&self, n: &str) -> Option<u64> { self.0.lock().unwrap().get(n).map(|b| b.len() as u64) }
    fn open(&self, n: &str) -> Option<RamFile> { self.size(n).map(|_| RamFile(self.0.clone(), n.into())) }
    fn load(&self, k: &str) -> Option<Vec<u8>> { self.0.lock().unwrap().get(&format!("own:{k}")).cloned() }
    fn save(&self, k: &str, b: &[u8]) -> bool { self.0.lock().unwrap().insert(format!("own:{k}"), b.to_vec()); true }
    fn add(&self, n: &str, b: &[u8]) -> bool {
        use core::sync::atomic::Ordering::Relaxed;
        let left = self.1.load(Relaxed);
        self.1.store(left.saturating_sub(1), Relaxed);
        if left > 0 { self.0.lock().unwrap().entry(n.into()).or_default().extend(b) }
        left > 0
    }
    fn rename_book(&self, a: &str, b: &str) -> bool {
        let mut m = self.0.lock().unwrap();
        if m.contains_key(b) { return false }
        let Some(x) = m.remove(a) else { return false };
        m.insert(b.into(), x);
        true
    }
    fn delete_book(&self, n: &str) -> bool { self.0.lock().unwrap().remove(n).is_some() }
    fn delete_own(&self, k: &str) { self.0.lock().unwrap().remove(&format!("own:{k}")); }
    fn settings(&self) -> Option<Vec<u8>> { self.load("atmosphere") }
    fn save_settings(&self, b: &[u8]) -> bool { self.save("atmosphere", b) }
    fn micros(&self) -> u64 { CLOCK.with(|c| c.get()) }
    fn random(&self) -> u64 { 4 }
    fn fetch(&self, _: &str, _: usize) -> Result<Vec<u8>, String> { Err("no".into()) }
    fn rest(&self) {}
}
fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |c, b| (0..8).fold(c ^ *b as u32, |c, _| if c & 1 != 0 { c >> 1 ^ 0xedb88320 } else { c >> 1 }))
}
fn make_zip(files: &[(&str, &[u8])], squeeze: bool) -> Vec<u8> {
    let (mut b, mut list) = (vec![], vec![]);
    for (n, d) in files {
        let z = if squeeze { miniz_oxide::deflate::compress_to_vec(d, 6) } else { d.to_vec() };
        let at = b.len() as u32;
        let mut h = [20, 0, 0, 0, if squeeze { 8 } else { 0 }, 0, 0, 0, 0, 0].to_vec();
        for x in [crc32(d), z.len() as u32, d.len() as u32] { h.extend(x.to_le_bytes()) }
        h.extend([n.len() as u8, 0, 0, 0]);
        b.extend(b"PK\x03\x04"); b.extend(&h); b.extend(n.bytes()); b.extend(z);
        list.extend(b"PK\x01\x02\x14\0"); list.extend(&h); list.extend([0; 10]); list.extend(at.to_le_bytes()); list.extend(n.bytes());
    }
    let (at, n) = (b.len() as u32, files.len() as u8);
    b.extend(&list);
    b.extend(b"PK\x05\x06\0\0\0\0"); b.extend([n, 0, n, 0]); b.extend((list.len() as u32).to_le_bytes()); b.extend(at.to_le_bytes()); b.extend([0, 0]);
    b
}
/// MP3s of different lengths, the last with frames of every size.
fn some_mp3s() -> Vec<(&'static str, Vec<u8>)> {
    let tag = |t: &str, n: &str| id3(&[(b"TIT2", [&[0], t.as_bytes()].concat()), (b"TALB", b"\0The Book".to_vec()), (b"TPE1", b"\0Writer".to_vec()), (b"TRCK", [&[0], n.as_bytes()].concat())]);
    ["one", "two", "three"].iter().zip(["b/x one.mp3", "b/a two.mp3", "b/m three.mp3"]).enumerate().map(|(i, (t, n))| {
        let mut b = tag(t, &format!("{}/3", i + 1));
        for k in 0..300 + i * 7 { b.extend(mp3_frame(if i == 2 { (k * 7 % 14 + 1) as u8 } else { 5 }, false)) }
        (n, b)
    }).collect()
}
#[test]
fn folders_and_zips_become_one_book() {
    use crate::{engine::*, folder, shelf, Host};
    let mp3s = some_mp3s();
    let files: Vec<_> = mp3s.iter().map(|(n, b)| (*n, &b[..])).collect();
    let ram = |all: Vec<(&str, Vec<u8>)>, writes: usize| Ram(std::sync::Arc::new(std::sync::Mutex::new(all.into_iter().map(|(n, b)| (n.into(), b)).collect())), writes.into());
    let look = |d: &Ram| {
        let s = Shared::new();
        while librarian(&s, d) {}
        save_list(&s, d);
        let c = s.cards.lock().clone();
        assert_eq!(c.len(), 1);
        (*c[0]).clone()
    };
    let right = |d: &Ram, name: &str| {
        let c = look(d);
        assert_eq!((&c.name[..], &c.title[..], &c.author[..], c.problem), (name, "The Book", "Writer", None));
        let mut f = folder::source(d, name).unwrap();
        assert_eq!(f.size, c.size);
        let b = shelf::open(d, name, &mut f).ok().unwrap();
        // In the order of their tracks, as their names have no numbers.
        let chapters: Vec<_> = b.chapters.iter().map(|c| (c.start / 1152, &c.title[..])).collect();
        assert_eq!((b.packets, &chapters[..]), (921, &[(0, "one"), (300, "two"), (607, "three")][..]));
        c
    };
    let loose = || mp3s.iter().map(|(n, b)| (*n, b.clone())).collect::<Vec<_>>();
    let d = ram(loose(), 0);
    let c = right(&d, "b/");
    // Another start finds it as it was; a changed file is noticed.
    assert_eq!(look(&d), c);
    d.0.lock().unwrap().get_mut("b/a two.mp3").unwrap().extend(mp3_frame(5, false));
    let mut f = folder::source(&d, "b/").unwrap();
    assert_eq!(shelf::open(&d, "b/", &mut f).err(), Some(crate::m4b::Error::NeedsScan));

    right(&ram(vec![("z.zip", make_zip(&files, false))], 0), "z.zip");
    let squeezed = make_zip(&files, true);
    let d = ram(vec![("z.zip", squeezed.clone())], 99);
    right(&d, "z.zip");
    let done = d.0.lock().unwrap()["z.zip"].clone();
    // The power goes after any write: next time it all comes right.
    for n in 0..99 - d.1.load(core::sync::atomic::Ordering::Relaxed) {
        let d = ram(vec![("z.zip", squeezed.clone())], n);
        assert_eq!(look(&d).problem, Some(shelf::NO_ROOM), "{n}");
        assert_eq!(d.list(""), ["z.zip"]);
        d.1.store(99, core::sync::atomic::Ordering::Relaxed);
        d.0.lock().unwrap().insert("z.zip.unpack".into(), done[..n * 9].to_vec());
        right(&d, "z.zip");
        assert_eq!(d.list(""), ["z.zip"]);
    }
    right(&ram(vec![("z.zip.unpack", done.clone())], 0), "z.zip");
    // Damaged in any way, it is refused, or is still a book; nothing crashes.
    let mut r = 5u64;
    for i in 0..3000 {
        r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let whole = if i % 2 == 0 { &squeezed } else { &done };
        let mut b = whole.clone();
        // Half of the time in the list at the end.
        let k = if i % 4 < 2 { b.len() - 1 - (r >> 33) as usize % 230 } else { (r >> 33) as usize % b.len() };
        b[k] = (r >> 20) as u8;
        if i % 7 == 0 { b.truncate(k) }
        look(&ram(vec![("z.zip", b)], 99));
    }
}
#[test]
fn deleting_a_folder_leaves_what_is_not_the_book() {
    use crate::{engine::*, Host};
    for extra in [None, Some("b/notes.txt")] {
        let mut all: std::collections::BTreeMap<String, Vec<u8>> = some_mp3s().into_iter().map(|(n, b)| (n.into(), b)).collect();
        all.insert("b/cover.jpg".into(), vec![1]);
        all.insert("other.mp3".into(), some_mp3s().remove(0).1);
        if let Some(x) = extra { all.insert(x.into(), vec![1]); }
        let (d, s) = (Ram(std::sync::Arc::new(std::sync::Mutex::new(all)), 0.into()), Shared::new());
        while librarian(&s, &d) {}
        *s.erase.lock() = Some("b/".into());
        while librarian(&s, &d) {}
        assert_eq!(*s.erased.lock(), Some(true));
        assert_eq!(d.list(""), if extra.is_some() { vec!["b/cover.jpg", "b/notes.txt", "other.mp3"] } else { vec!["other.mp3"] });
    }
}

#[test]
fn headphone_buttons_are_each_heard_once() {
    use crate::headset::{Headset, Press::*};
    let mut h = Headset::default();
    let mut look = |l: &[[u64; 2]]| { let mut v = vec![]; h.look(l, |p| v.push(p)); v };
    // Pressed before the start, and still there: not ours.
    assert_eq!(look(&[[1, 0], [0, 1]]), []);
    assert_eq!(look(&[[1, 0], [0, 1]]), []);
    assert_eq!(look(&[[2, 1], [1, 0], [0, 1]]), [Toggle]);
    assert_eq!(look(&[[3, 0], [2, 1], [1, 0], [0, 1]]), []);
    // Several at once, as after a slow moment, in the order they came.
    assert_eq!(look(&[[9, 0], [8, 0x40], [7, 0], [6, 0x20], [5, 0], [4, 4], [3, 0]]), [Toggle, Next, Back]);
    // The list is emptied, or starts from nothing, when headphones go and come.
    assert_eq!(look(&[]), []);
    assert_eq!(look(&[[0, 1]]), [Toggle]);
    assert_eq!(look(&[[0, 1]]), []);
    // Empty at the start: the very first press counts.
    let mut h = Headset::default();
    h.look(&[], |_| panic!());
    let mut n = 0;
    h.look(&[[1, 0], [0, 1]], |_| n += 1);
    assert_eq!(n, 1);
}

std::thread_local! { static CLOCK: core::cell::Cell<u64> = const { core::cell::Cell::new(0) } }

#[test]
fn louder_is_never_too_loud() {
    use crate::limit::Limiter;
    let sound = |i: usize| {
        let t = i as f32 / 48000.0;
        // Quiet speech with sudden shouts.
        let v = if i / 9000 % 3 == 2 { 0.95 } else { 0.1 };
        v * libm::sinf(t * 1300.0)
    };
    let run = |db: f32| {
        let mut l = Limiter::default();
        let mut b: Vec<f32> = (0..96_000).flat_map(|i| [sound(i), -sound(i)]).collect();
        for p in b.chunks_mut(4096) { l.run(libm::powf(10.0, db / 20.0), p) }
        b
    };
    // Off, it only comes 128 pairs later.
    let b = run(0.0);
    assert!((200..96_000).all(|i| b[i * 2] == sound(i - 128)));
    for db in [3.0, 6.0, 9.0, 12.0] {
        let b = run(db);
        assert!(b.iter().all(|x| x.abs() <= 1.0001), "{db}");
        // Quiet parts are as much louder as was asked, the loud ones still loud.
        let top = |r: core::ops::Range<usize>| r.map(|i| b[i * 2].abs()).fold(0f32, f32::max);
        let want = 0.1 * libm::powf(10.0, db / 20.0);
        assert!((top(4_000..8_000) / want - 1.0).abs() < 0.02, "{db}: {}", top(4_000..8_000));
        assert!(top(20_000..26_000) > 0.94, "{db}: {}", top(20_000..26_000));
        // No clicks: it never moves faster than the shouts would if left alone.
        let step = b.chunks_exact(2).collect::<Vec<_>>().windows(2).enumerate()
            .filter(|(i, _)| (i + 1) % 9000 != 128) // the test sound itself jumps here
            .map(|(_, w)| (w[1][0] - w[0][0]).abs()).fold(0f32, f32::max);
        assert!(step < 1300.0 / 48000.0 * 0.95 * libm::powf(10.0, db / 20.0) * 1.05, "{db}: {step}");
    }
}

#[test]
fn atmospheres_settings_keep_everything_else() {
    use crate::options::allow_headset as f;
    let on = "[bluetooth_debug]\nis_av_rc_tg = u8!0x1\n";
    assert!(f(b"").unwrap().ends_with(on));
    let old = "; mine\n[usb]\nusb30_force_enabled = u8!0x1";
    let new = f(old.as_bytes()).unwrap();
    assert!(new.starts_with(&(String::from(old) + "\n")) && new.ends_with(on), "{new}");
    // Doing it again changes nothing.
    assert_eq!(f(new.as_bytes()).unwrap(), new);
    // The section is there already, with other things and an old value.
    let old = "[bluetooth_debug]\r\nother = u8!0x1\r\nis_av_rc_tg = u8!0x0\r\n; is_av_rc_tg = note\r\n[z]\r\nis_av_rc_tg = mine\r\n";
    assert_eq!(f(old.as_bytes()).unwrap(), "[bluetooth_debug]\r\nis_av_rc_tg = u8!0x1\r\nother = u8!0x1\r\n; is_av_rc_tg = note\r\n[z]\r\nis_av_rc_tg = mine\r\n");
    assert_eq!(f(b"[bluetooth_debug]").unwrap(), on);
    assert_eq!(f(&[0xff, 0xfe, 0]), None);
}

#[test]
fn options_and_bookmarks_survive() {
    use crate::{options::*, shelf::*};
    let d = Ram(Default::default(), 0.into());
    assert_eq!(Options::load(&d), Options::default());
    let o = Options { night: END, from: 23, to: 7, next: false, tongue: 5 };
    crate::Host::save(&d, Options::FILE, o.text().as_bytes());
    assert_eq!(Options::load(&d), o);
    crate::Host::save(&d, Options::FILE, b"night=7\nfrom=99\nrubbish\nto=x\n\xff");
    assert_eq!(Options::load(&d), Options::default());
    let at = |o: &Options| (0..24).filter(|h| o.is_night(h * 60 + 59)).collect::<Vec<_>>();
    assert_eq!(at(&o), [0, 1, 2, 3, 4, 5, 6, 23]);
    assert_eq!(at(&Options { from: 1, to: 3, ..o }), [1, 2]);
    let m = vec![Mark { name: "A b/".into(), at: 5 }, Mark { name: "ü.m4b".into(), at: u64::MAX }];
    let b = write_marks(&m);
    assert_eq!(read_marks(&b).unwrap(), m);
    assert!((0..b.len()).all(|n| read_marks(&b[..n]).is_none()));
    // Places from before there was a boost.
    let p = read_places(b"marlow places 1\n5\t9\t44100\t125\t0\t3\ta.m4b\nend\n").unwrap();
    assert_eq!((&p[0].name[..], p[0].speed, p[0].turn, p[0].boost), ("a.m4b", 125, 3, 0));
}

#[test]
fn the_next_book_is_the_next_one() {
    use crate::{order, shelf::*};
    let c = |n: &str, s: &str| alloc::sync::Arc::new(Card { name: n.into(), title: n.into(), series: s.into(), ..Card::default() });
    let mut all = vec![c("5", "Bobiverse, Book 5"), c("1", "Bobiverse, Book 1"), c("2.mp3", "Bobiverse, Book 2"), c("2.m4b", "bobiverse, Book 2"), c("x", "Other, Book 2"), c("n", "Bobiverse"), c("2.5", "Bobiverse, Book 2.5"), c("a", ""), c("b", "")];
    let place = |n: &str, turn, done| Place { name: n.into(), at: 1, length: 9, rate: 1, speed: 100, boost: 0, done, turn };
    let next = |all: &[_], p: &[Place], n: &str| {
        let c = all.iter().find(|c: &&alloc::sync::Arc<Card>| c.name == n).unwrap();
        order::next(all, p, c).map(|c| c.name.clone())
    };
    assert_eq!(next(&all, &[], "1").as_deref(), Some("2.m4b"));
    assert_eq!(next(&all, &[place("2.mp3", 4, false)], "1").as_deref(), Some("2.mp3"));
    // Heard before, it still comes next.
    assert_eq!(next(&all, &[place("2.mp3", 4, true)], "1").as_deref(), Some("2.mp3"));
    assert_eq!(next(&all, &[], "2.5").as_deref(), Some("5"));
    for n in ["5", "x", "n", "a"] { assert_eq!(next(&all, &[], n), None, "{n}"); }
    alloc::sync::Arc::make_mut(&mut all[0]).problem = Some("x");
    assert_eq!(next(&all, &[], "2.5"), None);
}

/// The whole app but the threads, with a clock that goes as fast as we like.
struct Bench { d: Ram, s: crate::engine::Shared, app: crate::ui::App, deck: crate::engine::Deck, feed: crate::feed::Feed<Ram>, input: crate::ui::Input }
impl Bench {
    fn new(files: Vec<(&str, Vec<u8>)>) -> Self {
        CLOCK.with(|c| c.set(1_000_000));
        let d = Ram(std::sync::Arc::new(std::sync::Mutex::new(files.into_iter().map(|(n, b)| (n.into(), b)).collect())), 0.into());
        let s = crate::engine::Shared::new();
        s.online.store(false, core::sync::atomic::Ordering::Relaxed);
        let app = crate::ui::App::new(&d, &s);
        let mut b = Bench { d, s, app, deck: Default::default(), feed: Default::default(), input: Default::default() };
        b.wait(1.0);
        b
    }
    fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds * 48000.0 / 2048.0) as usize + 1 {
            while crate::engine::librarian(&self.s, &self.d) {}
            while self.feed.step(&self.s, &self.d) {}
            self.app.frame(&self.s, &self.d, &self.input);
            self.deck.fill(&self.s, &mut [0; 4096]);
            CLOCK.with(|c| c.set(c.get() + 42_667));
        }
    }
    fn press(&mut self, k: u32) {
        self.input.held = k;
        self.app.frame(&self.s, &self.d, &self.input);
        self.input.held = 0;
        self.wait(0.1);
    }
    fn open(&self) -> String { self.s.now().map_or(String::new(), |n| n.name.clone()) }
    fn playing(&self) -> bool { self.s.play.load(core::sync::atomic::Ordering::Relaxed) }
    fn to_end(&mut self) { let n = self.s.now().unwrap(); self.s.go(n.length - 2 * n.rate as u64); self.wait(4.0) }
}
fn series_books() -> Vec<(&'static str, Vec<u8>)> {
    ["1.mp3", "2.mp3", "3.mp3"].iter().enumerate().map(|(i, n)| {
        let own = |k: &str, v: &str| (&b"TXXX"[..], format!("\x03{k}\0{v}").into_bytes());
        let mut b = id3(&[(b"TIT2", format!("\0Book {n}").into_bytes()), own("series", "S"), own("series-part", &format!("{}", i + 1))]);
        for _ in 0..4000 { b.extend(mp3_frame(5, false)) }
        (*n, b)
    }).collect()
}
#[test]
fn a_book_ends_and_the_next_begins() {
    use crate::ui::*;
    use core::sync::atomic::Ordering::Relaxed;
    let mut b = Bench::new(series_books());
    b.press(A);
    assert_eq!((b.open(), b.app.screen, b.playing()), ("1.mp3".into(), Screen::Player, true));
    b.s.boost.store(6, Relaxed);
    b.press(X); // the screen is dark
    b.to_end();
    assert_eq!((b.app.screen, b.playing()), (Screen::Done, false));
    assert!(b.app.busy(&b.s));
    b.wait(15.0);
    assert_eq!((b.open(), b.app.screen, b.playing(), b.app.dark), ("2.mp3".into(), Screen::Player, true, true));
    assert_eq!(b.s.boost.load(Relaxed), 6);
    // Nobody saw it, so deleting is offered later, once, and "Keep it" keeps it.
    b.press(A);
    assert!(!b.app.dark);
    b.press(B);
    assert_eq!(b.app.screen, Screen::Delete);
    b.press(A);
    assert_eq!(b.app.screen, Screen::Library);
    b.press(B); b.press(B);
    assert_eq!((b.app.screen, b.d.0.lock().unwrap().contains_key("1.mp3")), (Screen::Library, true));
    b.press(B);
    // Someone is there: it waits for them.
    b.to_end();
    assert_eq!(b.app.screen, Screen::Done);
    b.press(DOWN);
    b.wait(30.0);
    assert_eq!((b.app.screen, b.playing()), (Screen::Done, false));
    b.press(DOWN); b.press(A);
    assert_eq!(b.app.screen, Screen::Delete);
    // Back is back to the choices.
    b.press(B); b.wait(1.0);
    assert_eq!((b.app.screen, b.playing()), (Screen::Done, false));
    b.press(DOWN); b.press(DOWN); b.press(A);
    assert_eq!(b.app.screen, Screen::Delete);
    // Deleted, the series goes on.
    b.press(RIGHT); b.press(A); b.wait(1.0);
    assert!(!b.d.0.lock().unwrap().contains_key("2.mp3"));
    assert_eq!((b.open(), b.app.screen, b.playing()), ("3.mp3".into(), Screen::Player, true));
    // The last one has nothing after it, and nothing starts.
    b.to_end();
    b.wait(20.0);
    assert_eq!((b.app.screen, b.playing()), (Screen::Done, false));
    b.press(A);
    assert_eq!(b.app.screen, Screen::Library);
    assert_eq!(b.d.0.lock().unwrap().keys().filter(|k| !k.starts_with("own:")).count(), 2);
}
#[test]
fn nobody_listening_ends_the_series() {
    use crate::ui::*;
    let mut b = Bench::new(series_books());
    b.press(A);
    b.press(X);
    CLOCK.with(|c| c.set(c.get() + 4 * 3600 * 1_000_000));
    b.to_end();
    b.wait(20.0);
    assert_eq!((b.open(), b.app.screen, b.playing()), ("1.mp3".into(), Screen::Done, false));
}
#[test]
fn the_question_about_headphones_comes_once() {
    use crate::{ui::*, Host};
    for yes in [false, true] {
        let mut b = Bench::new(series_books());
        b.input.headset = Some(false);
        b.input.phones = true;
        // No Atmosphere: nothing to ask, ever.
        b.wait(1.0);
        assert_eq!(b.app.screen, Screen::Library);
        b.d.save("atmosphere", b"[usb]\na = u8!0x1\n");
        b.app = App::new(&b.d, &b.s);
        b.input.phones = false;
        b.wait(2.0);
        assert_eq!(b.app.screen, Screen::Library);
        b.input.phones = true;
        b.wait(0.1);
        assert_eq!(b.app.screen, Screen::Headset);
        b.press(A); // too soon to be an answer
        assert_eq!(b.app.screen, Screen::Headset);
        b.wait(1.0);
        if yes { b.press(RIGHT) }
        b.press(A);
        assert_eq!(b.app.screen, Screen::Library);
        let text = String::from_utf8(b.d.settings().unwrap()).unwrap();
        assert_eq!(text.contains("is_av_rc_tg"), yes);
        assert!(text.starts_with("[usb]\na = u8!0x1\n"));
        assert_eq!(b.d.load("system_settings.bak").is_some(), yes);
        // Not again, now or after any number of starts, even if it is still off.
        for _ in 0..3 {
            b.wait(5.0);
            b.press(A); b.wait(2.0); b.press(B); b.wait(2.0);
            assert!(b.app.screen != Screen::Headset);
            b.app = App::new(&b.d, &b.s);
        }
    }
    // Leaving while it shows counts as asked too.
    let mut b = Bench::new(series_books());
    b.d.save("atmosphere", b"");
    (b.input.headset, b.input.phones) = (Some(false), true);
    b.wait(0.1);
    assert_eq!(b.app.screen, Screen::Headset);
    b.app = App::new(&b.d, &b.s);
    b.wait(3.0);
    assert_eq!(b.app.screen, Screen::Library);
}
#[test]
fn the_night_timer_starts_itself_unless_told_not_to() {
    use crate::{engine::*, options::Options, ui::*, Host};
    use core::sync::atomic::Ordering::Relaxed;
    let mut b = Bench::new(series_books());
    b.d.save(Options::FILE, b"night=30\nfrom=21\nto=6\nnext=1\n");
    b.app = App::new(&b.d, &b.s);
    let left = |b: &Bench| b.s.sleep.load(Relaxed);
    b.input.clock = Some(20 * 60 + 59);
    b.wait(0.5);
    b.press(A);
    b.wait(1.0);
    assert_eq!(left(&b), NO_TIMER);
    b.input.clock = Some(21 * 60);
    b.wait(1.0);
    assert!((29 * 60 * 48_000..30 * 60 * 48_000).contains(&left(&b)));
    // It stops; whoever is still awake gets another one.
    b.s.sleep.store(48_000, Relaxed);
    b.wait(2.0);
    assert!(!b.playing());
    b.press(A);
    b.wait(1.0);
    assert!(b.playing() && left(&b) > 29 * 60 * 48_000);
    // Turned off, it stays off until the next night.
    while left(&b) != NO_TIMER { b.press(Y) }
    b.wait(5.0);
    assert_eq!(left(&b), NO_TIMER);
    b.input.clock = Some(12 * 60);
    b.wait(1.0);
    b.input.clock = Some(23 * 60);
    b.wait(1.0);
    assert!(left(&b) > 0);
}
#[test]
fn bookmarks_are_kept_and_found() {
    use crate::{options::*, ui::*, Host};
    let mut b = Bench::new(series_books());
    b.press(A);
    b.wait(5.0);
    b.press(DOWN); b.press(DOWN); // one, as it is the same place
    b.wait(6.0);
    b.press(DOWN);
    let saved = |b: &Bench| read_marks(&b.d.load(MARKS).unwrap()).unwrap();
    let all = saved(&b);
    assert_eq!(all.len(), 2);
    b.wait(20.0);
    b.press(MINUS); b.press(R); b.press(A);
    assert_eq!(b.app.screen, Screen::Player);
    let at = b.s.at.load(core::sync::atomic::Ordering::Relaxed);
    assert!(at.abs_diff(all[0].at) < 44_100, "{at} {}", all[0].at);
    b.press(MINUS); b.press(R); b.press(X);
    assert_eq!(saved(&b), all[1..]);
    b.press(Y);
    assert_eq!(saved(&b).len(), 2);
}

#[test]
fn keeping_or_deleting_a_finished_book() {
    use crate::{options::Options, ui::*, Host};
    for (auto, delete) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut b = Bench::new(series_books());
        b.d.save(Options::FILE, Options { next: auto, ..Options::default() }.text().as_bytes());
        b.app = App::new(&b.d, &b.s);
        b.wait(0.5);
        b.press(A);
        b.to_end();
        b.press(DOWN); b.press(DOWN); b.press(A);
        assert_eq!(b.app.screen, Screen::Delete);
        if delete { b.press(RIGHT) }
        b.press(A); b.wait(2.0);
        assert_eq!(b.d.0.lock().unwrap().contains_key("1.mp3"), !delete);
        assert_eq!(b.playing(), auto);
        assert_eq!(b.app.screen, if auto { Screen::Player } else { Screen::Library });
        if auto { assert_eq!(b.open(), "2.mp3") } else { b.press(A); b.wait(1.0); assert_eq!(b.open(), "2.mp3") }
    }
}
#[test]
fn a_short_book_is_not_finished_halfway() {
    use crate::ui::*;
    let books = series_books().into_iter().map(|(n, mut b)| { b.truncate(b.len() / 4); (n, b) }).collect();
    let mut b = Bench::new(books);
    let has = |b: &Bench| b.s.now().unwrap().length / b.s.now().unwrap().rate as u64;
    b.press(A);
    b.press(B); b.press(RIGHT); b.press(A); // a taste of the second
    assert_eq!(b.open(), "2.mp3");
    assert!((20..35).contains(&has(&b)), "{}", has(&b));
    b.wait(15.0);
    b.press(B);
    while b.open() != "1.mp3" { b.press(RIGHT); b.press(A); if b.open() != "1.mp3" { b.press(B) } }
    b.to_end();
    b.wait(16.0);
    assert_eq!((b.open(), b.playing()), ("2.mp3".into(), true));
}

#[test]
fn a_series_can_be_heard_again() {
    use crate::ui::*;
    let mut b = Bench::new(series_books());
    b.press(A);
    for round in 0..2 {
        for n in ["1.mp3", "2.mp3", "3.mp3"] {
            assert_eq!((b.open(), b.playing()), (n.into(), true), "round {round}");
            b.to_end();
            assert_eq!((b.app.screen, b.app.busy(&b.s)), (Screen::Done, n != "3.mp3"), "round {round}, {n}");
            b.wait(16.0);
        }
        b.press(A); // to the library
        // The last heard stands first.
        b.press(RIGHT); b.press(RIGHT); b.press(A);
    }
}

// ---- languages

/// Every string in the code, without tests or comments.
fn strings(code: &str) -> Vec<String> {
    let mut all = vec![];
    for l in code.lines().filter(|l| !l.trim_start().starts_with("//")) {
        let mut rest = l;
        while let Some(i) = rest.find('"') {
            let mut s = String::new();
            let mut c = rest[i + 1..].chars();
            let mut used = i + 1;
            while let Some(x) = c.next() {
                used += x.len_utf8();
                match x {
                    '"' => break,
                    '\\' => {
                        let Some(y) = c.next() else { break }; // goes on on the next line
                        used += y.len_utf8();
                        s.push(if y == 'n' { '\n' } else { y });
                    }
                    x => s.push(x),
                }
            }
            all.push(s);
            rest = &rest[used..];
        }
    }
    all
}

#[test]
fn every_line_is_in_every_language() {
    use crate::{draw::{Canvas, Face}, tongue::*};
    let known = |s: &str| LINES.iter().any(|l| l.0 == s);
    // Not words, or the same everywhere.
    let same = ["Marlow", "MP3", "AM", "PM", " {} {}", "{h} h", "{m} min", "{h} h {m} min", "{minutes} min", "+{b} dB", "+{boost} dB", "30 s", "5 min", "PIN", "offline", "asked", "system_settings.bak"];
    let mut missing: Vec<String> = strings(include_str!("ui.rs")).into_iter()
        .filter(|s| s.split(|c: char| !c.is_alphabetic()).any(|w| w.chars().count() > 2) && !s.ends_with(".txt") && !s.starts_with("http://") && !known(s) && !same.contains(&&s[..])).collect();
    for what in ["Recent", "Title", "Author", "Series", crate::order::NO_AUTHOR, crate::order::NO_SERIES, "MP3 folder"] {
        if !known(what) { missing.push(what.into()) }
    }
    for code in [include_str!("shelf.rs"), include_str!("web.rs")] {
        missing.extend(strings(code).into_iter().filter(|s| s.starts_with(char::is_uppercase) && s.contains(' ') && !s.starts_with("HTTP/") && !known(s)));
    }
    let mut page = PAGE;
    while let Some((_, (line, rest))) = page.split_once("[[").map(|x| (x.0, x.1.split_once("]]").unwrap())) {
        page = rest;
        if line != "en" && !known(line) { missing.push(line.into()) }
        // They stand between straight quotes there.
        for l in LINES.iter().filter(|l| l.0 == line).flat_map(|l| l.1.iter()) {
            assert!(!l.contains(['\'', '"', '\\', '`', '\n']), "{l}");
        }
    }
    assert_eq!(missing, [String::new(); 0]);

    let holes = |s: &str| { let mut h: Vec<String> = s.match_indices('{').map(|i| s[i.0..i.0 + 3].into()).collect(); h.sort(); h };
    let c = Canvas::default();
    for (i, (line, all)) in LINES.iter().enumerate() {
        assert!(LINES[..i].iter().all(|l| l.0 != *line), "{line} is there twice");
        for t in all {
            assert_eq!(holes(line), holes(t), "{t}");
            assert_eq!(line.ends_with('.'), t.ends_with('.'), "{t}");
            assert_eq!(line.starts_with(' '), t.starts_with(' '), "{t}");
            for x in t.chars().filter(|x| *x != '\n') {
                assert!([Face::Plain, Face::Bold, Face::Title].iter().all(|f| c.has(*f, x)), "no {x} for {t}");
            }
        }
    }
    for t in 0..6 {
        let p = Tongue(t).page(PAGE);
        assert!(!p.contains("[[") && !p.contains("]]") && p.contains(&format!("lang=\"{}\"", Tongue(t).code())));
    }
}

#[test]
fn languages() {
    use crate::{options::Options, tongue::*};
    for (code, t) in [("en-US", 0), ("es-419", 1), ("pt-BR", 2), ("fr-CA", 3), ("de_DE.UTF-8", 4), ("it", 5), ("ja", 0), ("", 0), ("é", 0)] {
        assert_eq!(Tongue::from_code(code), Tongue(t), "{code}");
    }
    let de = Tongue(4);
    assert_eq!(de.series("Bobiverse, Book 5"), "Bobiverse, Band 5");
    assert_eq!(de.series("Bobiverse"), "Bobiverse");
    // A title with braces in it stays as it is.
    assert_eq!(de.fill("Finished: {0}", &["{1} {"]), "Beendet: {1} {");
    assert_eq!(de.say("not ours"), "not ours");
    assert!(de.why("date 2017-01-01").contains("Switch ist 2017-01-01;") && de.why("timed out") == "timed out");
    assert_eq!(de.number("1.5".into()), "1,5");
    let o = Options { tongue: 3, ..Options::default() };
    assert_eq!((o.tongue(de), Options::default().tongue(de)), (Tongue(2), de));
}
