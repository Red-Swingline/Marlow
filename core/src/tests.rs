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
    let p = |n: &str, at| Place { name: n.into(), at, length: 900, rate: 44100, speed: 125, done: at == 900, turn: 3 };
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
    let px = vec![9u8; COVER * COVER * 3];
    let b = pack(&c, &px);
    assert_eq!(unpack("a.m4b", &b).unwrap(), (c, px));
    for cut in [0, 3, 10, 18, 20, 25, 1000, b.len() - 1] { assert!(unpack("a", &b[..cut]).is_none(), "{cut}") }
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
