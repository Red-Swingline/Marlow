//! A book, and the M4B (MP4) container it comes in (see mpeg.rs for MP3s): where each packet of sound is, the
//! chapters, the title and the cover. Files are not trusted: every offset is
//! checked, and a broken file gives an error, never a panic.
use crate::{mpeg, Source};
use alloc::{string::String, vec, vec::Vec};

/// Samples in one AAC packet.
const FRAME: u64 = 1024;
/// The index of a 100-hour book is about 60 MB; more than this is not a book.
const MAX_INDEX: u64 = 96 << 20;
const MAX_CHAPTERS: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Not an MP4 file, or cut short.
    NotABook,
    /// Still copy-protected.
    Locked,
    /// No AAC sound in it.
    NoSound,
    /// An MP3 that needs an index; see mpeg::scan.
    NeedsScan,
    /// A squeezed zip; see folder::unpack.
    Packed,
    /// A zip with several books in it.
    Several,
    /// MP3s that can't be joined.
    Mixed,
    /// The card is full.
    NoRoom,
}

#[derive(Debug, Clone, Default)]
pub struct Chapter {
    /// In samples from the start of the book.
    pub start: u64,
    pub title: String,
}

#[derive(Clone, Copy, Default)]
struct Table {
    at: usize,
    n: usize,
}

#[derive(Clone, Default)]
struct Track {
    id: u32,
    kind: [u8; 4],
    coding: [u8; 4],
    scale: u32,
    config: Vec<u8>,
    chapters_in: u32,
    times: Table,
    runs: Table,
    sizes: Table,
    size: u32,
    chunks: Table,
    wide: bool,
}

#[derive(Default)]
pub struct Book {
    pub title: String,
    /// What the parts of a joined book have in common.
    pub album: String,
    /// Which disc and track this is, if the file says.
    pub track: Option<(u32, u32)>,
    pub author: String,
    pub narrator: String,
    pub about: String,
    /// Usually a date.
    pub year: String,
    pub series: String,
    /// Its Audible ID, if the file says.
    pub asin: String,
    pub chapters: Vec<Chapter>,
    pub rate: u32,
    /// Samples in a packet.
    pub frame: u64,
    /// Sets up the decoder; for an MP3, just the number of channels.
    pub config: Vec<u8>,
    pub packets: usize,
    pub(crate) cover: Option<(usize, usize)>,
    pub(crate) index: Vec<u8>,
    sound: Track,
    /// Set if this is an MP3.
    pub mpeg: Option<mpeg::Index>,
}

/// Where the next packet is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cursor {
    pub packet: usize,
    /// For an MP3, which of the joined files.
    pub(crate) chunk: usize,
    run: usize,
    /// Packets left in this chunk.
    left: usize,
    pub(crate) at: u64,
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}
fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// The boxes in `b[from..to]`: name, start and end of the contents.
fn boxes(b: &[u8], from: usize, to: usize) -> impl Iterator<Item = ([u8; 4], usize, usize)> + '_ {
    let mut p = from;
    core::iter::from_fn(move || {
        if p.checked_add(8)? > to {
            return None;
        }
        let name = b.get(p + 4..p + 8)?.try_into().ok()?;
        let (head, size) = match be32(b, p)? {
            0 => (8, to - p),
            1 => (16, usize::try_from(be64(b, p + 8)?).ok()?),
            n => (8, n as usize),
        };
        let end = p.checked_add(size)?;
        if size < head || end > to {
            return None;
        }
        let start = p + head;
        p = end;
        Some((name, start, end))
    })
}

fn find(b: &[u8], from: usize, to: usize, path: &[&[u8; 4]]) -> Option<(usize, usize)> {
    let mut r = (from, to);
    for want in path {
        r = boxes(b, r.0, r.1).find(|x| x.0 == **want).map(|x| (x.1, x.2))?;
    }
    Some(r)
}

/// A counted table whose entries are `each` bytes, checked to fit its box.
fn table(b: &[u8], (at, end): (usize, usize), head: usize, each: usize) -> Option<Table> {
    let n = be32(b, at + head - 4)? as usize;
    let at = at + head;
    (n.checked_mul(each)?.checked_add(at)? <= end).then_some(Table { at, n })
}

/// The AudioSpecificConfig, inside nested descriptors in the `esds` box.
fn sound_config(b: &[u8]) -> Option<Vec<u8>> {
    let mut p = 4;
    loop {
        let tag = *b.get(p)?;
        p += 1;
        let mut n = 0;
        for _ in 0..4 {
            let c = *b.get(p)?;
            p += 1;
            n = n << 7 | (c & 127) as usize;
            if c < 128 {
                break;
            }
        }
        match tag {
            3 => {
                let flags = *b.get(p + 2)?;
                p += 3;
                if flags & 0x80 != 0 {
                    p += 2;
                }
                if flags & 0x40 != 0 {
                    p += 1 + *b.get(p)? as usize;
                }
                if flags & 0x20 != 0 {
                    p += 2;
                }
            }
            4 => p += 13,
            5 => return Some(b.get(p..p.checked_add(n)?)?.to_vec()),
            _ => p += n,
        }
    }
}

fn track(b: &[u8], from: usize, to: usize) -> Option<Track> {
    let mut t = Track::default();
    let (at, _) = find(b, from, to, &[b"tkhd"])?;
    t.id = be32(b, at + if *b.get(at)? == 1 { 20 } else { 12 })?;
    if let Some((at, end)) = find(b, from, to, &[b"tref", b"chap"]) {
        if at + 4 <= end {
            t.chapters_in = be32(b, at)?;
        }
    }
    let (m0, m1) = find(b, from, to, &[b"mdia"])?;
    let (at, _) = find(b, m0, m1, &[b"mdhd"])?;
    t.scale = be32(b, at + if *b.get(at)? == 1 { 20 } else { 12 })?;
    let (at, _) = find(b, m0, m1, &[b"hdlr"])?;
    t.kind = b.get(at + 8..at + 12)?.try_into().ok()?;
    let (s0, s1) = find(b, m0, m1, &[b"minf", b"stbl"])?;
    let (at, end) = find(b, s0, s1, &[b"stsd"])?;
    if let Some((name, at, end)) = boxes(b, at + 8, end).next() {
        t.coding = name;
        if t.kind == *b"soun" {
            // QuickTime's longer sound headers come before the boxes.
            let more = match b.get(at + 8..at + 10)? {
                [0, 1] => 16,
                [0, 2] => 36,
                _ => 0,
            };
            let e = find(b, at + 28 + more, end, &[b"esds"])
                .or_else(|| find(b, at + 28 + more, end, &[b"wave", b"esds"]));
            if let Some((p, q)) = e {
                t.config = sound_config(b.get(p..q)?).unwrap_or_default();
            }
        }
    }
    t.times = table(b, find(b, s0, s1, &[b"stts"])?, 8, 8)?;
    t.runs = table(b, find(b, s0, s1, &[b"stsc"])?, 8, 12)?;
    let sizes = find(b, s0, s1, &[b"stsz"])?;
    t.size = be32(b, sizes.0 + 4)?;
    t.sizes = table(b, sizes, 12, if t.size == 0 { 4 } else { 0 })?;
    t.chunks = match find(b, s0, s1, &[b"stco"]) {
        Some(c) => table(b, c, 8, 4)?,
        None => {
            t.wide = true;
            table(b, find(b, s0, s1, &[b"co64"])?, 8, 8)?
        }
    };
    Some(t)
}

impl Track {
    fn size(&self, b: &[u8], i: usize) -> Option<usize> {
        if i >= self.sizes.n {
            None
        } else if self.size != 0 {
            Some(self.size as usize)
        } else {
            be32(b, self.sizes.at + i * 4).map(|n| n as usize)
        }
    }
    fn chunk(&self, b: &[u8], i: usize) -> Option<u64> {
        if i >= self.chunks.n {
            None
        } else if self.wide {
            be64(b, self.chunks.at + i * 8)
        } else {
            be32(b, self.chunks.at + i * 4).map(u64::from)
        }
    }
    /// Run `i`: its first chunk (from 0), one past its last, packets in each.
    fn run(&self, b: &[u8], i: usize) -> Option<(usize, usize, usize)> {
        if i >= self.runs.n {
            return None;
        }
        let at = self.runs.at + i * 12;
        let first = (be32(b, at)? as usize).checked_sub(1)?;
        let end = if i + 1 < self.runs.n {
            (be32(b, at + 12)? as usize).checked_sub(1)?.min(self.chunks.n)
        } else {
            self.chunks.n
        };
        Some((first, end, be32(b, at + 4)? as usize))
    }

    fn seek(&self, b: &[u8], packet: usize) -> Option<Cursor> {
        if packet >= self.sizes.n {
            return None;
        }
        let mut before = 0usize;
        for r in 0..self.runs.n {
            let (first, end, each) = self.run(b, r)?;
            let here = end.saturating_sub(first).checked_mul(each)?;
            if packet - before < here {
                let chunk = first + (packet - before) / each;
                let skip = (packet - before) % each;
                let mut at = self.chunk(b, chunk)?;
                for i in packet - skip..packet {
                    at = at.checked_add(self.size(b, i)? as u64)?;
                }
                return Some(Cursor { packet, chunk, run: r, left: each - skip, at });
            }
            before += here;
        }
        None
    }

    /// The packet at `c` as (offset, size), and moves `c` to the next one.
    fn next(&self, b: &[u8], c: &mut Cursor) -> Option<(u64, usize)> {
        let size = self.size(b, c.packet)?;
        if c.left == 0 {
            c.chunk += 1;
            while c.chunk >= self.run(b, c.run)?.1 {
                c.run += 1;
            }
            c.left = self.run(b, c.run)?.2;
            if c.left == 0 {
                return None;
            }
            c.at = self.chunk(b, c.chunk)?;
        }
        let at = c.at;
        c.at = at.checked_add(size as u64)?;
        c.left -= 1;
        c.packet += 1;
        Some((at, size))
    }
}

/// Text that is UTF-8, or UTF-16 with a mark in front.
fn text(b: &[u8]) -> String {
    let s = match b {
        [0xfe, 0xff, rest @ ..] => {
            let u: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&u)
        }
        _ => String::from_utf8_lossy(b).into_owned(),
    };
    s.trim_matches(|c: char| c.is_whitespace() || c.is_control()).into()
}

fn chapter_track(b: &[u8], t: &Track, rate: u32, src: &mut dyn Source) -> Option<Vec<Chapter>> {
    let mut out = Vec::new();
    let mut c = t.seek(b, 0)?;
    let mut time = 0u64;
    for i in 0..t.times.n {
        let (n, each) = (be32(b, t.times.at + i * 8)?, be32(b, t.times.at + i * 8 + 4)?);
        for _ in 0..n {
            if out.len() >= MAX_CHAPTERS {
                return Some(out);
            }
            let Some((at, size)) = t.next(b, &mut c) else { return Some(out) };
            let mut words = vec![0; size.min(1024)];
            let title = if size >= 2 && src.read_at(at, &mut words) {
                let n = u16::from_be_bytes([words[0], words[1]]) as usize;
                text(&words[2..(2 + n).min(words.len())])
            } else {
                String::new()
            };
            out.push(Chapter { start: time.checked_mul(rate as u64)? / t.scale.max(1) as u64, title });
            time = time.checked_add(each as u64)?;
        }
    }
    Some(out)
}

/// The older list some programs write: times in tenths of a microsecond.
fn chapter_list(b: &[u8], (at, end): (usize, usize), rate: u32) -> Option<Vec<Chapter>> {
    let mut p = at + if *b.get(at)? == 0 { 4 } else { 8 };
    let n = *b.get(p)? as usize;
    p += 1;
    let mut out = Vec::new();
    for _ in 0..n {
        let start = be64(b, p)?;
        let size = *b.get(p + 8)? as usize;
        let to = p + 9 + size;
        if to > end {
            break;
        }
        out.push(Chapter {
            start: (start as u128 * rate as u128 / 10_000_000) as u64,
            title: text(b.get(p + 9..to)?),
        });
        p = to;
    }
    Some(out)
}

impl Book {
    pub fn open(src: &mut dyn Source) -> Result<Book, Error> {
        Book::open_with(src, None)
    }
    /// `scan` is the index from mpeg::scan, for a file that needs one.
    pub fn open_with(src: &mut dyn Source, scan: Option<&[u8]>) -> Result<Book, Error> {
        let mut h = [0u8; 8];
        if src.read_at(0, &mut h) && h[4..] != *b"ftyp" {
            return mpeg::open(src, scan);
        }
        let len = src.len();
        let mut p = 0u64;
        let index = loop {
            let mut h = [0u8; 16];
            let head = 16.min(len.saturating_sub(p)) as usize;
            if head < 8 || !src.read_at(p, &mut h[..head]) {
                return Err(Error::NotABook);
            }
            let (skip, size) = match be32(&h, 0) {
                Some(0) => (8, len - p),
                Some(1) => (16, be64(&h, 8).unwrap_or(0)),
                n => (8, n.unwrap_or(0) as u64),
            };
            if size < skip || p == 0 && h[4..8] != *b"ftyp" {
                return Err(Error::NotABook);
            }
            if h[4..8] == *b"moov" {
                if size > MAX_INDEX || p.checked_add(size).is_none_or(|e| e > len) {
                    return Err(Error::NotABook);
                }
                let mut b = vec![0; (size - skip) as usize];
                if !src.read_at(p + skip, &mut b) {
                    return Err(Error::NotABook);
                }
                break b;
            }
            p = p.checked_add(size).ok_or(Error::NotABook)?;
        };
        let b = &index[..];
        let tracks: Vec<Track> =
            boxes(b, 0, b.len()).filter(|x| x.0 == *b"trak").filter_map(|x| track(b, x.1, x.2)).collect();
        let sound = tracks.iter().find(|t| t.kind == *b"soun").ok_or(Error::NoSound)?.clone();
        if matches!(&sound.coding, b"aavd" | b"aaxc" | b"enca" | b"drms") {
            return Err(Error::Locked);
        }
        if sound.coding != *b"mp4a" || sound.config.is_empty() || sound.seek(b, 0).is_none() {
            return Err(Error::NoSound);
        }
        let rate = sound.scale.clamp(1, 192_000);
        let packets = sound.sizes.n;

        let mut chapters = tracks
            .iter()
            .find(|t| sound.chapters_in != 0 && t.id == sound.chapters_in)
            .and_then(|t| chapter_track(b, t, rate, src))
            .unwrap_or_default();
        if chapters.is_empty() {
            let at = find(b, 0, b.len(), &[b"udta", b"chpl"]);
            chapters = at.and_then(|r| chapter_list(b, r, rate)).unwrap_or_default();
        }

        // Tags, in a box that starts with four spare bytes.
        let list = find(b, 0, b.len(), &[b"udta", b"meta"]).and_then(|(p, q)| find(b, p + 4, q, &[b"ilst"]));
        let tag = |name: &[u8; 4]| {
            let (p, q) = list?;
            let (p, q) = find(b, p, q, &[name, b"data"])?;
            (p + 8 <= q).then_some((p + 8, q))
        };
        let words = |name: &[u8; 4]| tag(name).map(|(p, q)| text(&b[p..q])).unwrap_or_default();
        let first = |names: &[&[u8; 4]]| names.iter().map(|n| words(n)).find(|s: &String| !s.is_empty()).unwrap_or_default();
        let (title, author) = (words(b"\xa9nam"), first(&[b"aART", b"\xa9ART"]));
        // Audible's files, and most others, put the narrator under "composer".
        let narrator = first(&[b"\xa9nrt", b"\xa9wrt"]);
        let (about, year) = (first(&[b"ldes", b"desc", b"\xa9cmt"]), words(b"\xa9day"));
        let cover = tag(b"covr");
        let config = sound.config.clone();
        let mut b = Book { title, author, narrator, about, year, chapters, rate, frame: FRAME, config, packets, cover, sound, index, ..Book::default() };
        b.tidy_chapters();
        Ok(b)
    }

    /// In order, inside the book, and starting at its start.
    pub(crate) fn tidy_chapters(&mut self) {
        let length = self.length();
        self.chapters.retain(|c| c.start < length);
        self.chapters.sort_by_key(|c| c.start);
        if self.chapters.first().is_none_or(|c| c.start > 0) {
            self.chapters.insert(0, Chapter::default());
        }
    }

    /// In samples.
    pub fn length(&self) -> u64 {
        self.packets as u64 * self.frame
    }
    /// A JPEG or PNG.
    pub fn cover(&self) -> Option<&[u8]> {
        self.cover.and_then(|(p, q)| self.index.get(p..q))
    }
    pub fn seek(&self, packet: usize) -> Option<Cursor> {
        self.sound.seek(&self.index, packet)
    }
    /// The packet at `c` as (offset, size), and moves `c` on.
    pub fn next(&self, c: &mut Cursor) -> Option<(u64, usize)> {
        self.sound.next(&self.index, c)
    }
    pub fn chapter_at(&self, sample: u64) -> usize {
        self.chapters.partition_point(|c| c.start <= sample).saturating_sub(1)
    }
}
