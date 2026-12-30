//! The upload page. One request per connection.
//!
//! Books arrive in pieces, in order, into a side file named after the book,
//! its size and its date. After a dropped connection the page asks how much
//! arrived and carries on from there.
use crate::tongue::Tongue;
use alloc::{format, string::String, vec::Vec};

pub trait Conn {
    /// Bytes read; 0 if the other side is gone or too slow.
    fn read(&mut self, buf: &mut [u8]) -> usize;
    fn write(&mut self, bytes: &[u8]) -> bool;
}

/// The audiobook folder. Names given to it are always plain file names.
pub trait Store {
    fn size(&mut self, name: &str) -> Option<u64>;
    fn free(&mut self) -> u64;
    /// Adds to the end of a file, making it if needed.
    fn append(&mut self, name: &str, data: &[u8]) -> bool;
    /// Checks that `part` is a book we can play and gives it its real name.
    fn finish(&mut self, part: &str, name: &str) -> Result<(), &'static str>;
}

pub const PAGE: &str = include_str!("page.html");
/// FAT32 can't hold more in one file.
const MAX_BOOK: u64 = u32::MAX as u64;
const MAX_PIECE: u64 = 16 << 20;
const MAX_HEAD: usize = 8 << 10;
/// Wrong PINs before the server refuses everyone until it has a new one.
const MAX_WRONG: u32 = 10;

pub struct Server {
    pin: String,
    wrong: u32,
    pub tongue: Tongue,
}

struct Request {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    pin: String,
    length: Option<u64>,
    wait: bool,
}

impl Request {
    fn get(&self, key: &str) -> Option<&str> {
        self.query.iter().find(|q| q.0 == key).map(|q| &q.1[..])
    }
}

fn unescape(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut b = s.bytes();
    while let Some(c) = b.next() {
        out.push(match c {
            b'%' => {
                let (h, l) = (b.next()? as char, b.next()? as char);
                (h.to_digit(16)? * 16 + l.to_digit(16)?) as u8
            }
            c => c,
        });
    }
    String::from_utf8(out).ok()
}

fn parse(head: &str) -> Option<Request> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.into();
    let (path, query) = first.next().map(|t| t.split_once('?').unwrap_or((t, "")))?;
    let mut r = Request { method, path: path.into(), query: Vec::new(), pin: String::new(), length: None, wait: false };
    for q in query.split('&').filter(|q| !q.is_empty()) {
        let (k, v) = q.split_once('=')?;
        r.query.push((unescape(k)?, unescape(v)?));
    }
    for l in lines.filter(|l| !l.is_empty()) {
        let (k, v) = l.split_once(':')?;
        let v = v.trim();
        if k.eq_ignore_ascii_case("content-length") {
            if r.length.is_some() || !v.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            r.length = Some(v.parse().ok()?);
        } else if k.eq_ignore_ascii_case("transfer-encoding") {
            return None;
        } else if k.eq_ignore_ascii_case("x-pin") {
            r.pin = v.into();
        } else if k.eq_ignore_ascii_case("expect") {
            r.wait = true;
        }
    }
    Some(r)
}

/// A name that is safe on the card and can't point outside the folder.
pub fn safe_name(name: &str) -> Option<&str> {
    let (stem, end) = name.rsplit_once('.')?;
    let ok = ["m4b", "m4a", "mp3", "zip"].iter().any(|e| end.eq_ignore_ascii_case(e))
        && !stem.trim().is_empty()
        && name.len() <= 200
        && !name.starts_with(['.', ' '])
        && !name.chars().any(|c| c.is_control() || r#"/\:*?"<>|"#.contains(c));
    ok.then_some(name)
}

fn reply(c: &mut dyn Conn, code: &str, kind: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {code}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src data:\r\n\r\n",
        body.len()
    );
    let _ = c.write(head.as_bytes()) && c.write(body.as_bytes());
}

impl Server {
    pub fn new(pin: String) -> Self {
        Server { pin, wrong: 0, tongue: Tongue::default() }
    }
    /// Too many wrong PINs: it needs a new one.
    pub fn locked(&self) -> bool {
        self.wrong >= MAX_WRONG
    }

    /// Answers one request. `buf` is working space; bigger is faster.
    pub fn handle(&mut self, c: &mut dyn Conn, store: &mut dyn Store, buf: &mut [u8]) {
        let mut n = 0;
        let end = loop {
            if let Some(i) = buf[..n].windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            let room = MAX_HEAD.min(buf.len());
            if n >= room {
                return reply(c, "431 Too Large", "text/plain", "");
            }
            match c.read(&mut buf[n..room]) {
                0 => return,
                got => n += got,
            }
        };
        let r = core::str::from_utf8(&buf[..end]).ok().and_then(parse);
        let Some(r) = r else { return reply(c, "400 Bad Request", "text/plain", "") };
        buf.copy_within(end + 4..n, 0);
        let have = n - end - 4;

        match (&r.method[..], &r.path[..]) {
            ("GET", "/") => return reply(c, "200 OK", "text/html", &self.tongue.page(PAGE)),
            ("GET", "/book") | ("PUT", "/book") => {}
            _ => return reply(c, "404 Not Found", "text/plain", ""),
        }
        if self.locked() {
            return reply(c, "403 Forbidden", "text/plain", self.tongue.say("Too many wrong PINs. Look at the Switch for a new one."));
        }
        if r.pin != self.pin {
            self.wrong += !r.pin.is_empty() as u32;
            return reply(c, "401 Unauthorized", "text/plain", self.tongue.say("Wrong PIN."));
        }
        self.wrong = 0;

        let tag = r.get("tag").filter(|t| (1..=16).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric()));
        let total = r.get("size").and_then(|s| s.parse::<u64>().ok());
        let Some(name) = r.get("name").and_then(safe_name) else {
            return reply(c, "400 Bad Request", "text/plain", self.tongue.say("Only .m4b, .m4a, .mp3 and .zip files, with a plain name."));
        };
        let (Some(tag), Some(total)) = (tag, total) else { return reply(c, "400 Bad Request", "text/plain", "") };
        if total == 0 || total > MAX_BOOK {
            return reply(c, "413 Too Large", "text/plain", self.tongue.say("The SD card can't hold a file over 4 GB."));
        }
        if store.size(name).is_some() {
            return reply(c, "409 Conflict", "text/plain", self.tongue.say("Already on the Switch."));
        }
        let part = format!("{name}.{total}-{tag}.part");
        let mut done = store.size(&part).unwrap_or(0);
        if store.free() < total.saturating_sub(done) + (16 << 20) {
            return reply(c, "507 Full", "text/plain", self.tongue.say("Not enough room on the SD card."));
        }
        let say = |c: &mut dyn Conn, done: u64| reply(c, "200 OK", "text/plain", &format!("{done}"));
        if r.method == "GET" {
            // A book that arrived whole but was never named, say by a power cut.
            if done == total {
                if let Err(why) = store.finish(&part, name) {
                    return reply(c, "422 Not A Book", "text/plain", self.tongue.say(why));
                }
            }
            return say(c, done);
        }
        let Some(length) = r.length else { return reply(c, "411 Length Required", "text/plain", "") };
        if length > MAX_PIECE || r.get("at").and_then(|s| s.parse().ok()) != Some(done) || length > total.saturating_sub(done) {
            return reply(c, "416 Wrong Place", "text/plain", &format!("{done}"));
        }
        if r.wait && have == 0 && !c.write(b"HTTP/1.1 100 Continue\r\n\r\n") {
            return;
        }
        let mut left = length;
        let mut n = (have as u64).min(left) as usize;
        while left > 0 {
            let full = (buf.len() as u64).min(left) as usize;
            let mut gone = false;
            while n < full && !gone {
                let got = c.read(&mut buf[n..full]);
                n += got;
                gone = got == 0;
            }
            if n > 0 && !store.append(&part, &buf[..n]) {
                return reply(c, "500 Card Error", "text/plain", self.tongue.say("Couldn't write to the SD card."));
            }
            done += n as u64;
            left -= n as u64;
            n = 0;
            if gone {
                return;
            }
        }
        if done == total {
            if let Err(why) = store.finish(&part, name) {
                return reply(c, "422 Not A Book", "text/plain", self.tongue.say(why));
            }
        }
        say(c, done)
    }
}
