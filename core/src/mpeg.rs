//! Reads MP3 files: the tags in front, and where each frame of sound is.
//! An MP3 has no index. If every frame is the same length we can work out
//! where any of them is; otherwise `scan` reads the whole file once and makes
//! an index to keep. Files are not trusted here either.
use crate::{
    m4b::{Book, Chapter, Cursor, Error},
    Source,
};
use ::mp3::{head, Head};
use alloc::{string::String, vec, vec::Vec};

/// How far to look for the next frame after a damaged one, at a time. The scan
/// and the player must agree, or they would count frames differently.
const WINDOW: usize = 64 << 10;
/// Give up, and call it the end, after this many windows without a frame.
const LOST: usize = 64;
/// The index holds the place of every 32nd frame.
const EVERY: usize = 32;
const MAX_TAG: u64 = 32 << 20;
const MAX_CHAPTERS: usize = 5000;
const MAX_FRAMES: usize = 40_000_000;

/// Part of a file, read ahead.
pub struct Ahead {
    buf: Vec<u8>,
    at: u64,
    len: usize,
}
impl Ahead {
    pub fn new(size: usize) -> Self {
        Ahead { buf: vec![0; size], at: 0, len: 0 }
    }
    /// `size` bytes at `at`, from memory if they are there.
    pub fn get(&mut self, src: &mut dyn Source, at: u64, size: usize) -> Option<&[u8]> {
        let end = at.checked_add(size as u64)?;
        if at < self.at || end > self.at + self.len as u64 {
            let n = src.len().saturating_sub(at).min(self.buf.len() as u64) as usize;
            self.len = 0;
            if n < size || !src.read_at(at, &mut self.buf[..n]) {
                return None;
            }
            (self.at, self.len) = (at, n);
        }
        let i = (at - self.at) as usize;
        self.buf.get(i..i + size)
    }
}

pub enum Step {
    Frame(u64, usize),
    End,
    Unread,
}

/// One file's sound.
struct Part {
    first: u64,
    end: u64,
    /// The first frame; all others must be the same kind.
    kind: Head,
    /// Its first four bytes.
    raw: [u8; 4],
    /// Frames in the files before it, and in it.
    before: usize,
    packets: usize,
    /// Counted from `first`. Empty if all frames are the same length.
    table: Vec<u32>,
}

/// Where the frames are, in one file or several joined.
pub struct Index {
    parts: Vec<Part>,
}

fn same(b: &[u8], at: usize, kind: &Head) -> Option<Head> {
    let h = head(b.get(at..at.checked_add(4)?)?.try_into().ok()?)?;
    (h.rate == kind.rate && h.channels == kind.channels && h.samples == kind.samples).then_some(h)
}

impl Index {
    /// Where the first frame is.
    pub fn start(&self) -> Cursor {
        let mut c = Cursor::default();
        c.at = self.parts[0].first;
        c
    }
    /// How many channels the sound at `c` has.
    pub fn channels(&self, c: &Cursor) -> usize {
        self.parts[c.chunk.min(self.parts.len() - 1)].kind.channels
    }
    /// The frame at `c`, and moves `c` past it.
    pub fn next(&self, ahead: &mut Ahead, src: &mut dyn Source, c: &mut Cursor) -> Step {
        let Some(mut p) = self.parts.get(c.chunk) else { return Step::End };
        let mut over = c.packet >= p.before + p.packets;
        loop {
            if over {
                let Some(q) = self.parts.get(c.chunk + 1) else { return Step::End };
                (p, c.chunk, c.packet, c.at) = (q, c.chunk + 1, q.before, q.first);
            }
            match p.step(ahead, src, &mut c.at) {
                Step::End => over = true,
                r => {
                    c.packet += 1;
                    return r;
                }
            }
        }
    }
    pub fn seek(&self, ahead: &mut Ahead, src: &mut dyn Source, packet: usize) -> Cursor {
        let i = self.parts.partition_point(|p| p.before <= packet).max(1) - 1;
        let p = &self.parts[i];
        let mut c = Cursor::default();
        (c.packet, c.chunk, c.at) = (packet, i, p.seek(ahead, src, packet - p.before));
        c
    }
}

impl Part {
    /// The next frame at or after `at`, and moves `at` past it.
    fn step(&self, ahead: &mut Ahead, src: &mut dyn Source, at: &mut u64) -> Step {
        for _ in 0..LOST {
            let left = self.end.saturating_sub(*at);
            if left < 4 {
                return Step::End;
            }
            let Some(b) = ahead.get(src, *at, 4) else { return Step::Unread };
            let mut hit = same(b, 0, &self.kind).map(|h| (0, h));
            let n = left.min(WINDOW as u64) as usize;
            if hit.is_none() {
                let Some(b) = ahead.get(src, *at, n) else { return Step::Unread };
                // Anything can look like a frame, so another must follow it.
                hit = (1..n - 3).find_map(|i| {
                    let h = same(b, i, &self.kind)?;
                    (i + h.size + 4 > n || same(b, i + h.size, &self.kind).is_some()).then_some((i, h))
                });
            }
            if let Some((skip, h)) = hit {
                let start = *at + skip as u64;
                if start + h.size as u64 > self.end {
                    return Step::End;
                }
                *at = start + h.size as u64;
                return Step::Frame(start, h.size);
            }
            *at += (n - 3) as u64;
        }
        Step::End
    }

    /// Where frame `n` should start, when all are the same length.
    fn even(&self, n: usize) -> u64 {
        let k = &self.kind;
        self.first + (n as u128 * (k.samples as u128 / 8 * k.bitrate as u128) / k.rate as u128) as u64
    }
    /// Rounding differs between programs, so frame `n` may be a little off.
    fn even_near(&self, ahead: &mut Ahead, src: &mut dyn Source, n: usize) -> Option<u64> {
        let from = self.even(n).saturating_sub(2);
        let b = ahead.get(src, from, 8)?;
        let i = [2, 1, 3, 0, 4].into_iter().find(|&i| same(b, i, &self.kind).is_some_and(|h| h.bitrate == self.kind.bitrate))?;
        Some(from + i as u64)
    }

    fn seek(&self, ahead: &mut Ahead, src: &mut dyn Source, packet: usize) -> u64 {
        if self.table.is_empty() {
            return self.even_near(ahead, src, packet).unwrap_or(self.even(packet));
        }
        let i = (packet / EVERY).min(self.table.len() - 1);
        let mut at = self.first + self.table[i] as u64;
        for _ in i * EVERY..packet {
            if !matches!(self.step(ahead, src, &mut at), Step::Frame(..)) {
                break;
            }
        }
        at
    }

    /// The number of frames, if all are the same length.
    fn count_even(&self, ahead: &mut Ahead, src: &mut dyn Source) -> Option<usize> {
        let each = self.kind.samples as u64 / 8 * self.kind.bitrate as u64;
        let mut n = (((self.end - self.first) * self.kind.rate as u64 + each / 2) / each) as usize;
        // The last one may be cut short.
        for _ in 0..3 {
            let last = self.even_near(ahead, src, n.checked_sub(1)?);
            if last.is_some_and(|p| p + self.kind.size as u64 <= self.end + 1) {
                break;
            }
            n -= 1;
        }
        // Look in seventeen places. One frame of another length before any
        // of them would put it out of step.
        (0..=16).all(|k| self.even_near(ahead, src, (n - 1) * k / 16).is_some()).then_some(n)
    }

    /// Goes through the whole file; `go_on` is asked often whether to.
    fn count(&self, src: &mut dyn Source, go_on: &mut dyn FnMut() -> bool) -> Option<(usize, Vec<u32>)> {
        let mut ahead = Ahead::new(1 << 20);
        let (mut at, mut n, mut table) = (self.first, 0, vec![]);
        loop {
            match self.step(&mut ahead, src, &mut at) {
                Step::Frame(start, _) if n < MAX_FRAMES => {
                    if n % EVERY == 0 {
                        table.push(u32::try_from(start - self.first).ok()?);
                    }
                    n += 1;
                    if n % 2048 == 0 && !go_on() {
                        return None;
                    }
                }
                Step::Unread => return None,
                _ => return Some((n, table)),
            }
        }
    }
}

/// Finds the sound of the file at `from..len`: the tag in front of it, and the
/// first real frame.
fn begin(src: &mut dyn Source, from: u64, len: u64) -> Result<(Vec<u8>, Part), Error> {
    let (mut p, mut tag) = (from, vec![]);
    let mut h = [0u8; 10];
    while len.saturating_sub(p) >= 10 && src.read_at(p, &mut h) && h[..3] == *b"ID3" && h[6..].iter().all(|b| *b < 128) {
        let size = h[6..].iter().fold(0u64, |n, b| n << 7 | *b as u64);
        if p + 10 + size > len {
            return Err(Error::NotABook);
        }
        if tag.is_empty() && size <= MAX_TAG {
            tag = vec![0; 10 + size as usize];
            if !src.read_at(p, &mut tag) {
                return Err(Error::NotABook);
            }
        }
        p += 10 + size + if h[5] & 0x10 != 0 { 10 } else { 0 };
    }
    let mut last = [0u8; 3];
    let end = if len - from > 128 && src.read_at(len - 128, &mut last) && last == *b"TAG" { len - 128 } else { len };
    let mut ahead = Ahead::new(WINDOW * 2);
    for _ in 0..32 {
        let n = end.saturating_sub(p).min(WINDOW as u64) as usize;
        if n < 200 {
            break;
        }
        let b = ahead.get(src, p, n).ok_or(Error::NotABook)?;
        // Three in a row, so other files aren't taken for MP3s.
        let found = (0..n - 4).find_map(|i| {
            let h = head(b[i..i + 4].try_into().ok()?)?;
            let next = i + h.size;
            let after = next + same(b, next, &h)?.size;
            same(b, after, &h).map(|_| (i, h))
        });
        if let Some((i, h)) = found {
            // Many files start with a silent frame that holds notes about the others.
            let mark = |at: usize, names: &[&[u8; 4]]| b.get(i + at..i + at + 4).is_some_and(|m| names.iter().any(|n| m == *n));
            let notes = mark(h.mark, &[b"Xing", b"Info"]) || mark(36, &[b"VBRI"]);
            let first = p + i as u64 + if notes { h.size as u64 } else { 0 };
            // Take the kind from a real frame; the notes may have another bitrate.
            let i = i + if notes && same(b, i + h.size, &h).is_some() { h.size } else { 0 };
            let raw: [u8; 4] = b[i..i + 4].try_into().map_err(|_| Error::NotABook)?;
            let kind = head(raw).ok_or(Error::NotABook)?;
            return Ok((tag, Part { first, end, kind, raw, before: 0, packets: 0, table: vec![] }));
        }
        p += (n - 8) as u64;
    }
    Err(Error::NotABook)
}

/// Makes the index a file needs when its frames differ in length. None if
/// stopped, or the file can't be read.
pub fn scan(src: &mut dyn Source, go_on: &mut dyn FnMut() -> bool) -> Option<Vec<u8>> {
    let len = src.len();
    let x = begin(src, 0, len).ok()?.1;
    let (n, table) = x.count(src, go_on)?;
    let mut b = b"MRLY".to_vec();
    b.extend(src.len().to_le_bytes());
    b.extend(x.first.to_le_bytes());
    b.extend((n as u32).to_le_bytes());
    table.iter().for_each(|t| b.extend(t.to_le_bytes()));
    Some(b)
}
fn read_index(b: &[u8], len: u64, first: u64) -> Option<(usize, Vec<u32>)> {
    let b = b.strip_prefix(b"MRLY")?;
    let (h, t) = (b.get(..20)?, b.get(20..)?);
    let n = u32::from_le_bytes(h[16..].try_into().ok()?) as usize;
    let ok = h[..8] == len.to_le_bytes() && h[8..16] == first.to_le_bytes() && n > 0 && t.len() == n.div_ceil(EVERY) * 4;
    ok.then(|| (n, t.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()))
}

/// `index` is what `scan` made, if it was needed; else Error::NeedsScan.
pub fn open(src: &mut dyn Source, index: Option<&[u8]>) -> Result<Book, Error> {
    let len = src.len();
    let (tag, mut x) = begin(src, 0, len)?;
    let even = x.count_even(&mut Ahead::new(4096), src);
    let packets = match even {
        Some(n) => n,
        None => {
            let (n, table) = index.and_then(|b| read_index(b, src.len(), x.first)).ok_or(Error::NeedsScan)?;
            x.table = table;
            n
        }
    };
    let (rate, frame) = (x.kind.rate, x.kind.samples as u64);
    let t = tags(&tag, rate);
    let mut b = t;
    (b.rate, b.frame, b.packets) = (rate, frame, packets);
    b.config = vec![x.kind.channels as u8];
    x.packets = packets;
    b.mpeg = Some(Index { parts: vec![x] });
    b.tidy_chapters();
    Ok(b)
}

/// A file's name without its folders and its ending.
fn stem(path: &str) -> &str {
    let f = path.rsplit('/').next().unwrap_or(path);
    f.rsplit_once('.').map_or(f, |x| x.0)
}
/// Names for the parts: from their tags if those tell them apart, else from
/// their files, without what all of them share.
fn part_names(files: &[&str], tags: Vec<String>) -> Vec<String> {
    let mut seen: Vec<&String> = tags.iter().collect();
    seen.sort_unstable();
    if seen.windows(2).all(|w| w[0] != w[1]) && !seen[0].is_empty() {
        return tags;
    }
    let stems: Vec<&str> = files.iter().map(|f| stem(f)).collect();
    let mut same = stems[0];
    for s in &stems {
        while !s.starts_with(same) {
            same = &same[..same.char_indices().next_back().map_or(0, |x| x.0)];
        }
    }
    // Only whole words are left out.
    let cut = if stems.len() > 1 { same.rfind(|c: char| !c.is_alphanumeric()).map_or(0, |i| i + same[i..].chars().next().map_or(1, char::len_utf8)) } else { 0 };
    let mark = |c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.' | ')' | ']' | '(' | '[' | '#');
    stems.iter().map(|s| s[cut..].trim_start_matches(|c: char| c.is_ascii_digit() || mark(c)).trim_end().into()).collect()
}

/// Goes through MP3s that are to be one book: `files` are their names, and
/// where each is in `src`. None if stopped.
pub fn scan_parts(src: &mut dyn Source, files: &[(String, u64, u64)], sign: u64, go_on: &mut dyn FnMut() -> bool) -> Option<Result<Vec<u8>, Error>> {
    let mut all: Vec<(&str, u64, Part, Book)> = vec![];
    for (name, at, size) in files {
        if !go_on() {
            return None;
        }
        // One broken file doesn't spoil the others.
        let Ok((tag, mut x)) = begin(src, *at, at + size) else { continue };
        if all.first().is_some_and(|f| (f.2.kind.rate, f.2.kind.samples) != (x.kind.rate, x.kind.samples)) {
            return Some(Err(Error::Mixed));
        }
        let mut stopped = false;
        match x.count_even(&mut Ahead::new(4096), src) {
            Some(n) => x.packets = n,
            None => {
                let n = x.count(src, &mut || {
                    stopped = !go_on();
                    !stopped
                });
                if stopped {
                    return None;
                }
                let Some((n, table)) = n else { continue };
                (x.packets, x.table) = (n, table);
            }
        }
        let mut t = tags(&tag, x.kind.rate);
        t.index = vec![];
        if x.packets > 0 {
            all.push((name, *at, x, t));
        }
    }
    if all.is_empty() {
        return Some(Err(Error::NoSound));
    }
    // Files without numbers in their names may have them inside.
    if !all.iter().all(|f| stem(f.0).bytes().any(|b| b.is_ascii_digit())) && all.iter().all(|f| f.3.track.is_some()) {
        all.sort_by_key(|f| f.3.track);
    }
    let names = part_names(&all.iter().map(|f| f.0).collect::<Vec<_>>(), all.iter().map(|f| f.3.title.clone()).collect());
    let album = if all.iter().all(|f| f.3.album == all[0].3.album) { all[0].3.album.clone() } else { String::new() };
    let mut b = b"MRLP".to_vec();
    let word = |b: &mut Vec<u8>, s: &str| {
        let s = &s.as_bytes()[..s.len().min(4000)];
        b.extend((s.len() as u32).to_le_bytes());
        b.extend(s);
    };
    b.extend(sign.to_le_bytes());
    word(&mut b, &album);
    b.extend((all.len() as u32).to_le_bytes());
    let mut before = 0;
    for ((_, at, x, t), name) in all.iter().zip(names) {
        for n in [*at, x.first, x.end] {
            b.extend(n.to_le_bytes());
        }
        for n in [x.packets, x.table.len()] {
            b.extend((n as u32).to_le_bytes());
        }
        x.table.iter().for_each(|n| b.extend(n.to_le_bytes()));
        b.extend(x.raw);
        // A file with chapters of its own keeps them.
        let one = [Chapter { start: 0, title: name }];
        let chapters = if t.chapters.len() > 1 { &t.chapters[..] } else { &one };
        b.extend((chapters.len() as u32).to_le_bytes());
        for c in chapters {
            b.extend((before + c.start).to_le_bytes());
            word(&mut b, &c.title);
        }
        before += x.packets as u64 * x.kind.samples as u64;
    }
    b.extend(sign.to_le_bytes());
    Some(Ok(b))
}

/// Opens joined MP3s with what `scan_parts` made.
pub fn open_parts(src: &mut dyn Source, index: Option<&[u8]>, sign: u64) -> Result<Book, Error> {
    let (album, start, parts, chapters) = index.and_then(|b| read_parts(b, src, sign)).ok_or(Error::NeedsScan)?;
    let len = src.len();
    // The first file has the details, and the cover.
    let (tag, _) = begin(src, start, len)?;
    let (k, last) = (parts[0].kind, &parts[parts.len() - 1]);
    let mut b = tags(&tag, k.rate);
    (b.rate, b.frame, b.packets) = (k.rate, k.samples as u64, last.before + last.packets);
    b.config = vec![k.channels as u8];
    (b.title, b.chapters) = (album, chapters);
    b.mpeg = Some(Index { parts });
    b.tidy_chapters();
    Ok(b)
}
type Parts = (String, u64, Vec<Part>, Vec<Chapter>);
fn read_parts(b: &[u8], src: &mut dyn Source, sign: u64) -> Option<Parts> {
    let len = src.len();
    let mut b = b.strip_prefix(b"MRLP")?.strip_prefix(&sign.to_le_bytes())?.strip_suffix(&sign.to_le_bytes())?;
    let mut take = |n: usize| {
        let (x, rest) = b.split_at_checked(n)?;
        b = rest;
        Some(x)
    };
    fn small(b: Option<&[u8]>) -> Option<usize> {
        Some(u32::from_le_bytes(b?.try_into().ok()?) as usize)
    }
    fn big(b: Option<&[u8]>) -> Option<u64> {
        Some(u64::from_le_bytes(b?.try_into().ok()?))
    }
    let n = small(take(4))?;
    let album = String::from_utf8_lossy(take(n)?).into_owned();
    let (mut start, mut before) = (0, 0);
    let (mut parts, mut chapters) = (Vec::<Part>::new(), vec![]);
    for i in 0..small(take(4))? {
        let (at, first, end) = (big(take(8))?, big(take(8))?, big(take(8))?);
        if i == 0 {
            start = at;
        }
        let (packets, n) = (small(take(4))?, small(take(4))?);
        if packets == 0 || first > end || end > len || n != 0 && n != packets.div_ceil(EVERY) {
            return None;
        }
        let table = take(n.checked_mul(4)?)?.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let kind = take(4)?;
        let raw: [u8; 4] = kind.try_into().ok()?;
        let kind = head(raw)?;
        parts.push(Part { first, end, kind, raw, before, packets, table });
        before = before.checked_add(packets).filter(|n| *n <= MAX_FRAMES)?;
        for _ in 0..small(take(4))? {
            let start = big(take(8))?;
            let n = small(take(4))?;
            chapters.push(Chapter { start, title: String::from_utf8_lossy(take(n)?).into_owned() });
        }
    }
    (!parts.is_empty()).then_some((album, start, parts, chapters))
}

/// Undoes "unsynchronisation": a zero after each 0xff.
fn resync(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut was = 0;
    for &x in b {
        if !(was == 0xff && x == 0) {
            out.push(x);
        }
        was = x;
    }
    out
}

/// The frames of an ID3 tag, version 2.3 or 2.4: name, and contents.
fn frames(b: &[u8], new: bool) -> impl Iterator<Item = ([u8; 4], usize, usize, u8)> + '_ {
    let mut p = 0usize;
    core::iter::from_fn(move || {
        let h = b.get(p..p.checked_add(10)?)?;
        let name: [u8; 4] = h[..4].try_into().ok()?;
        if !name.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
            return None;
        }
        let size = h[4..8].iter().fold(0usize, |n, x| if new { n << 7 | (*x & 127) as usize } else { n << 8 | *x as usize });
        let start = p + 10;
        p = start.checked_add(size).filter(|e| *e <= b.len())?;
        Some((name, start, p, h[9]))
    })
}

/// Splits text at its first zero: the text, and what follows.
fn text(kind: u8, b: &[u8]) -> (String, &[u8]) {
    let wide = kind == 1 || kind == 2;
    let (s, rest) = if wide {
        let n = b.chunks_exact(2).position(|c| c == [0, 0]).map_or(b.len(), |i| i * 2);
        (&b[..n], b.get(n + 2..).unwrap_or_default())
    } else {
        let n = b.iter().position(|c| *c == 0).unwrap_or(b.len());
        (&b[..n], b.get(n + 1..).unwrap_or_default())
    };
    let t = match kind {
        0 => s.iter().map(|c| *c as char).collect(),
        3 => String::from_utf8_lossy(s).into_owned(),
        _ => {
            let (little, s) = match s {
                [0xff, 0xfe, s @ ..] => (true, s),
                [0xfe, 0xff, s @ ..] => (false, s),
                s => (false, s),
            };
            let u: Vec<u16> = s.chunks_exact(2).map(|c| if little { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
            String::from_utf16_lossy(&u)
        }
    };
    (t.trim_matches(|c: char| c.is_whitespace() || c.is_control()).into(), rest)
}

/// What the tag says, in a book with no sound yet.
fn tags(tag: &[u8], rate: u32) -> Book {
    let mut out = Book::default();
    let new = tag.get(3) == Some(&4);
    if tag.len() < 10 || !(new || tag[3] == 3) {
        return out;
    }
    let flags = tag[5];
    let mut body = if flags & 0x80 != 0 && !new { resync(&tag[10..]) } else { tag[10..].to_vec() };
    if flags & 0x40 != 0 && body.len() > 4 {
        let n = body[..4].iter().fold(0usize, |n, x| if new { n << 7 | (*x & 127) as usize } else { n << 8 | *x as usize });
        body.drain(..(if new { n } else { n + 4 }).min(body.len()));
    }
    let mut own: Vec<(String, String)> = vec![];
    let (mut lead, mut maker, mut comment) = (String::new(), String::new(), String::new());
    let mut cover = None;
    let number = |s: &str| s.split('/').next().and_then(|n| n.trim().parse::<u32>().ok());
    let (mut track, mut disc) = (None, None);
    for (name, p, q, f) in frames(&body, new) {
        // Packed or locked frames, and in 2.4 ones changed on their own, are rare; leave them.
        if f & if new { 0x0e } else { 0xc0 } != 0 {
            continue;
        }
        let b = &body[p + if new && f & 1 != 0 { 4.min(q - p) } else { 0 }..q];
        let Some((&kind, rest)) = b.split_first() else { continue };
        let first = || text(kind, rest).0;
        match &name {
            b"TIT2" => out.title = first(),
            b"TALB" => out.album = first(),
            b"TRCK" => track = number(&first()),
            b"TPOS" => disc = number(&first()),
            b"TPE1" => lead = first(),
            b"TPE2" => out.author = first(),
            b"TCOM" => maker = first(),
            b"TDRC" | b"TYER" => out.year = first(),
            b"TXXX" => {
                let (k, v) = text(kind, rest);
                own.push((k.to_lowercase(), text(kind, v).0));
            }
            b"COMM" if comment.is_empty() => {
                let (_, v) = text(kind, rest.get(3..).unwrap_or_default());
                comment = text(kind, v).0;
            }
            b"APIC" => {
                // Its type and description come first; type 3 is the front cover.
                let (_, v) = text(0, rest);
                let Some((&what, v)) = v.split_first() else { continue };
                let (_, v) = text(kind, v);
                if cover.is_none() || what == 3 {
                    cover = Some((q - v.len(), q));
                }
            }
            b"CHAP" if out.chapters.len() < MAX_CHAPTERS => {
                let Some(z) = b.iter().position(|c| *c == 0) else { continue };
                let Some(t) = b.get(z + 1..z + 5) else { continue };
                let ms = u32::from_be_bytes([t[0], t[1], t[2], t[3]]) as u64;
                let inner = b.get(z + 17..).unwrap_or_default();
                let title = frames(inner, new).find(|x| x.0 == *b"TIT2" && x.2 > x.1).map(|x| text(inner[x.1], &inner[x.1 + 1..x.2]).0);
                out.chapters.push(Chapter { start: ms * rate as u64 / 1000, title: title.unwrap_or_default() });
            }
            _ => {}
        }
    }
    let find = |names: &[&str]| names.iter().find_map(|n| own.iter().find(|o| o.0 == *n && !o.1.is_empty())).map(|o| o.1.clone());
    if out.author.is_empty() {
        out.author = lead;
    }
    out.narrator = find(&["narrated_by", "narrator", "\u{a9}nrt"]).unwrap_or(maker);
    out.about = find(&["description", "\u{a9}des", "comment"]).unwrap_or(comment);
    out.asin = find(&["asin", "audible_asin", "cdek"]).unwrap_or_default();
    if let Some(s) = find(&["series"]) {
        out.series = match find(&["series-part"]) {
            Some(n) => alloc::format!("{s}, Book {n}"),
            None => s,
        };
    }
    out.cover = cover;
    out.track = track.map(|t| (disc.unwrap_or(1), t));
    out.index = body;
    out
}
