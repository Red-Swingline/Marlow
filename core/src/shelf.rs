//! What Marlow remembers: your place in every book, a card with each book's
//! details, and a small copy of its cover. All the cards are also kept together
//! in one list, so a big library opens with one read; covers are only read
//! when they are about to be seen.
use crate::{
    folder::{self, Whole},
    m4b::{Book, Error},
    meta, mpeg,
    Host, Source,
};
use alloc::{format, string::String, vec, vec::Vec};
use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

/// Covers are kept as squares this wide.
pub const COVER: usize = 360;
/// Pictures larger than this are not decoded.
const MAX_SIDE: usize = 4000;

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    /// In samples.
    pub at: u64,
    pub length: u64,
    pub rate: u32,
    /// In hundredths.
    pub speed: u32,
    /// How much louder, in dB.
    pub boost: u32,
    pub done: bool,
    /// Counts up each time any book is opened; 0 is never.
    pub turn: u32,
}

/// One line per book, readable by people.
pub fn write_places(all: &[Place]) -> Vec<u8> {
    let mut s = String::from("marlow places 2\n");
    for p in all {
        s += &format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", p.at, p.length, p.rate, p.speed, p.done as u8, p.turn, p.boost, p.name);
    }
    s += "end\n";
    s.into_bytes()
}

/// None if the file is damaged or cut short.
pub fn read_places(b: &[u8]) -> Option<Vec<Place>> {
    let s = core::str::from_utf8(b).ok()?.strip_suffix("end\n")?;
    // Version 1 had no boost.
    let (s, new) = s.strip_prefix("marlow places 2\n").map(|s| (s, true)).or(s.strip_prefix("marlow places 1\n").map(|s| (s, false)))?;
    s.lines()
        .map(|l| {
            let mut f = l.splitn(7 + new as usize, '\t');
            let mut n = || f.next()?.parse::<u64>().ok();
            let (at, length, rate, speed, done, turn) = (n()?, n()?, n()?, n()?, n()?, n()?);
            let boost = if new { n()? as u32 } else { 0 };
            Some(Place {
                boost: boost.min(12),
                name: f.next()?.into(),
                at: at.min(length),
                length,
                rate: (rate as u32).max(1),
                speed: (speed as u32).clamp(50, 300),
                done: done != 0,
                turn: turn as u32,
            })
        })
        .collect()
}

pub const PLACES: &str = "places.txt";

/// Reads the places, or the newest whole copy if they are damaged. Keeps a
/// copy from each start, and never lets a damaged file be lost.
pub fn load_places(host: &impl Host) -> Vec<Place> {
    load_whole(host, PLACES, read_places)
}
/// The same for any such file, `name`.txt.
pub fn load_whole<T>(host: &impl Host, file: &str, read: fn(&[u8]) -> Option<Vec<T>>) -> Vec<T> {
    let stem = file.trim_end_matches(".txt");
    let backup = format!("{stem}.old");
    if let Some(b) = &host.load(file) {
        if let Some(p) = read(b) {
            host.save(&backup, b);
            return p;
        }
        host.save(&format!("{stem}.bad"), b);
    }
    // ".new" is whole if the power went just before it took the old one's place.
    [format!("{file}.new"), backup].iter().find_map(|k| read(&host.load(k)?)).unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub name: String,
    pub title: String,
    pub author: String,
    pub length: u64,
    pub rate: u32,
    /// Why it can't be played, if it can't.
    pub problem: Option<&'static str>,
    pub cover: bool,
    pub narrator: String,
    pub series: String,
    pub year: String,
    pub about: String,
    pub looked: Looked,
    /// The Audible ID, if the file says.
    pub asin: String,
    /// The cover's average colour, shown until the cover is there.
    pub tint: [u8; 3],
    /// Of the file, in bytes. Only kept in the list.
    pub size: u64,
}
impl Card {
    /// "MP3", from the end of the name.
    pub fn kind(&self) -> String {
        if self.name.ends_with('/') {
            return "MP3 folder".into();
        }
        self.name.rsplit_once('.').map_or(String::new(), |x| x.1.to_uppercase())
    }
}

/// Whether the book's details have been looked up online.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Looked {
    #[default]
    NotYet,
    Found,
    Nothing,
}

const LOCKED: &str = "Copy-protected";
const BROKEN: &str = "Can't be played";
const MIXED: &str = "Its MP3s don't match";
const SEVERAL: &str = "Several books in one zip";
/// Not kept: there may be room next time.
pub const NO_ROOM: &str = "No room to unpack it";
/// As numbered in the cards.
const PROBLEMS: [Option<&str>; 6] = [None, Some(LOCKED), Some(BROKEN), Some(MIXED), Some(SEVERAL), Some(NO_ROOM)];

/// The name of the small copy of book `name`.
pub fn key(name: &str, size: u64) -> String {
    let mut h = 0xcbf29ce484222325u64;
    for b in name.bytes().chain(size.to_le_bytes()) {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}.card")
}

/// The name of the index of an MP3 that needs one.
pub fn index_key(name: &str, size: u64) -> String {
    key(name, size).replace(".card", ".index")
}

/// The name of the small copy of a book's cover.
pub fn cover_key(name: &str, size: u64) -> String {
    key(name, size).replace(".card", ".cover")
}

/// Opens a book, with its index if it needs one.
pub fn open<S: Source>(host: &impl Host, name: &str, src: &mut Whole<S>) -> Result<Book, Error> {
    if let Some(e) = src.trouble {
        return Err(e);
    }
    match if src.many { Err(Error::NeedsScan) } else { Book::open(src) } {
        Err(Error::NeedsScan) => {
            let b = host.load(&index_key(name, src.size)).ok_or(Error::NeedsScan)?;
            with(src, &b)
        }
        r => r,
    }
}
fn with<S: Source>(src: &mut Whole<S>, index: &[u8]) -> Result<Book, Error> {
    if !src.many {
        return Book::open_with(src, Some(index));
    }
    let sign = src.sign();
    mpeg::open_parts(src, Some(index), sign)
}

/// Puts an uploaded file among the books, if it is one; else deletes it.
pub fn accept(host: &impl Host, part: &str, name: &str) -> Result<(), &'static str> {
    const SAVE: &str = "Couldn't save it to the SD card.";
    let r = {
        let mut f = folder::source_as(host, part, name).ok_or(SAVE)?;
        match f.trouble {
            Some(e) => Err(e),
            None if f.many => Ok(()),
            None => Book::open(&mut f).map(|_| ()),
        }
    };
    let why = match r {
        // The library does what these still need.
        Ok(()) | Err(Error::NeedsScan | Error::Packed) => return if host.rename_book(part, name) { Ok(()) } else { Err(SAVE) },
        Err(Error::Locked) => "This book is copy-protected, so Marlow can't play it.",
        Err(Error::Several) => "There are several books in this zip. Add them one by one.",
        Err(_) => "This isn't an audiobook Marlow can play.",
    };
    host.delete_book(part);
    Err(why)
}

/// Reads a book's card from the book itself, with its cover as RGB. May need
/// to read all of an MP3 first; `go_on` is asked often, and None is a stop.
pub fn make_card<H: Host>(host: &H, name: &str, mut src: Whole<H::File>, go_on: &mut dyn FnMut() -> bool) -> Option<(Card, Vec<u8>)> {
    let mut book = open(host, name, &mut src);
    if matches!(book, Err(Error::Packed)) {
        let size = src.size;
        drop(src); // or the card couldn't replace it
        let done = folder::unpack(host, name, go_on)?;
        src = folder::source(host, name)?;
        book = match done {
            Ok(()) => open(host, name, &mut src),
            Err(e) => {
                let mut c = card(name, Err(e), None);
                c.0.size = size;
                return Some(c);
            }
        };
    }
    if matches!(book, Err(Error::NeedsScan)) {
        let mut stopped = false;
        let mut go_on = || {
            stopped = !go_on();
            !stopped
        };
        let made = if src.many {
            let (files, sign) = (src.parts.iter().map(|p| (p.name.clone(), p.at, p.size)).collect::<Vec<_>>(), src.sign());
            mpeg::scan_parts(&mut src, &files, sign, &mut go_on)
        } else {
            mpeg::scan(&mut src, &mut go_on).map(Ok)
        };
        if stopped {
            return None;
        }
        match made {
            Some(Ok(b)) => {
                host.save(&index_key(name, src.size), &b);
                book = with(&mut src, &b);
            }
            Some(Err(e)) => book = Err(e),
            None => {}
        }
    }
    let art = if book.as_ref().is_ok_and(|b| b.cover().is_none()) { src.art() } else { None };
    let mut c = card(name, book, art);
    c.0.size = src.size;
    Some(c)
}

fn card(name: &str, book: Result<Book, Error>, art: Option<Vec<u8>>) -> (Card, Vec<u8>) {
    let last = name.trim_end_matches('/').rsplit('/').next().unwrap_or(name);
    let stem = if name.ends_with('/') { last } else { last.rsplit_once('.').map_or(last, |x| x.0) };
    let mut c = Card { name: name.into(), title: stem.into(), ..Card::default() };
    match book {
        Ok(b) if b.mpeg.is_some() || aac::Decoder::new(&b.config).is_ok() => {
            if !b.title.is_empty() {
                c.title = b.title.clone();
            }
            c.author = b.author.clone();
            c.narrator = b.narrator.clone();
            c.year = meta::year(&b.year);
            c.about = meta::plain(&b.about);
            (c.series, c.asin) = (b.series.clone(), b.asin.clone());
            c.length = b.length();
            c.rate = b.rate;
            if let Some(px) = b.cover().or(art.as_deref()).and_then(picture) {
                (c.cover, c.tint) = (true, tint(&px));
                return (c, px);
            }
        }
        Err(Error::Locked) => c.problem = Some(LOCKED),
        Err(Error::Mixed) => c.problem = Some(MIXED),
        Err(Error::NoRoom) => c.problem = Some(NO_ROOM),
        Err(Error::Several) => c.problem = Some(SEVERAL),
        _ => c.problem = Some(BROKEN),
    }
    (c, Vec::new())
}

pub fn pack(c: &Card) -> Vec<u8> {
    let mut b = b"MRL4".to_vec();
    b.extend(c.length.to_le_bytes());
    b.extend(c.rate.to_le_bytes());
    b.push(PROBLEMS.iter().position(|p| *p == c.problem).unwrap_or(2) as u8);
    b.push(c.looked as u8);
    for s in [&c.title, &c.author, &c.narrator, &c.series, &c.year, &c.about, &c.asin] {
        let s = &s.as_bytes()[..s.len().min(u16::MAX as usize)];
        b.extend((s.len() as u16).to_le_bytes());
        b.extend(s);
    }
    b.push(c.cover as u8);
    b.extend(c.tint);
    b
}

/// The average colour of a cover.
pub fn tint(rgb: &[u8]) -> [u8; 3] {
    let n = (rgb.len() / 3).max(1) as u64;
    [0, 1, 2].map(|c| (rgb.iter().skip(c).step_by(3).map(|x| *x as u64).sum::<u64>() / n) as u8)
}

pub const LIST: &str = "library.list";
const LIST_HEAD: &[u8] = b"marlow library 1\n";

fn sum(b: &[u8]) -> [u8; 8] {
    b.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3)).to_le_bytes()
}

/// All the cards in one file, with a sum at the end to tell if it is whole.
pub fn pack_list<'a>(all: impl Iterator<Item = &'a Card>) -> Vec<u8> {
    let mut b = LIST_HEAD.to_vec();
    for c in all {
        let card = pack(c);
        b.extend((c.name.len() as u32).to_le_bytes());
        b.extend((card.len() as u32).to_le_bytes());
        b.extend(c.size.to_le_bytes());
        b.extend(c.name.as_bytes());
        b.extend(card);
    }
    b.extend(sum(&b));
    b
}

/// None if any of it is damaged; every card is then read on its own.
pub fn unpack_list(b: &[u8]) -> Option<Vec<Card>> {
    let (body, end) = b.split_at(b.len().checked_sub(8)?);
    if end != sum(body) {
        return None;
    }
    let (mut rest, mut all) = (body.strip_prefix(LIST_HEAD)?, Vec::new());
    while !rest.is_empty() {
        let n = |i: usize| Some(u32::from_le_bytes(rest.get(i..i + 4)?.try_into().ok()?) as usize);
        let (name, card) = (n(0)?, n(4)?);
        let size = u64::from_le_bytes(rest.get(8..16)?.try_into().ok()?);
        let text = core::str::from_utf8(rest.get(16..16 + name)?).ok()?;
        let (c, _) = unpack(text, rest.get(16 + name..16 + name + card)?)?;
        if c.problem != Some(NO_ROOM) {
            all.push(Card { size, ..c });
        }
        rest = &rest[16 + name + card..];
    }
    Some(all)
}

/// Reads the card of a book, if there is one. Cards from before covers had
/// files of their own are split up here, once.
pub fn load_card(host: &impl Host, name: &str, size: u64) -> Option<Card> {
    let (mut c, px) = unpack(name, &host.load(&key(name, size))?)?;
    c.size = size;
    if !px.is_empty() {
        c.tint = tint(&px);
        save_card(host, &c, &px);
    }
    Some(c)
}

/// Saves a card, and its cover unless that is empty.
pub fn save_card(host: &impl Host, c: &Card, cover: &[u8]) {
    // The cover first: a card never speaks of one that isn't there.
    if !cover.is_empty() {
        host.save(&cover_key(&c.name, c.size), cover);
    }
    host.save(&key(&c.name, c.size), &pack(c));
}

/// The small copy of a book's cover as RGB, made again if it has gone.
pub fn load_cover(host: &impl Host, name: &str, size: u64) -> Option<Vec<u8>> {
    let key = cover_key(name, size);
    if let Some(b) = host.load(&key).filter(|b| b.len() == COVER * COVER * 3) {
        return Some(b);
    }
    let mut src = folder::source(host, name)?;
    let book = open(host, name, &mut src).ok()?;
    let px = match book.cover() {
        Some(b) => picture(b),
        None => picture(&src.art()?),
    }?;
    host.save(&key, &px);
    Some(px)
}

/// The card, and the cover for the older kinds that had it inside.
pub fn unpack(name: &str, b: &[u8]) -> Option<(Card, Vec<u8>)> {
    // Version 2 had no Audible ID.
    let old = b.starts_with(b"MRL2");
    let new = b.starts_with(b"MRL4");
    let b = [b"MRL2", b"MRL3", b"MRL4"].iter().find_map(|v| b.strip_prefix(*v))?;
    let (head, mut rest) = (b.get(..14)?, b.get(14..)?);
    let mut words = || {
        let n = u16::from_le_bytes(rest.get(..2)?.try_into().ok()?) as usize;
        let s = String::from_utf8_lossy(rest.get(2..2 + n)?).into_owned();
        rest = &rest[2 + n..];
        Some(s)
    };
    let (title, author, narrator, series, year, about) = (words()?, words()?, words()?, words()?, words()?, words()?);
    let asin = if old { String::new() } else { words()? };
    let (cover, tint) = match *rest {
        [has, r, g, b] if new => {
            rest = &[];
            (has != 0, [r, g, b])
        }
        _ if new => return None,
        _ => (rest.len() == COVER * COVER * 3, [0; 3]),
    };
    if !rest.is_empty() && !cover {
        return None;
    }
    let card = Card {
        name: name.into(),
        title,
        author,
        length: u64::from_le_bytes(head[..8].try_into().ok()?),
        rate: u32::from_le_bytes(head[8..12].try_into().ok()?),
        problem: PROBLEMS.get(head[12] as usize).copied().flatten(),
        cover,
        narrator,
        series,
        year,
        about,
        looked: match head[13] {
            1 => Looked::Found,
            2 => Looked::Nothing,
            _ => Looked::NotYet,
        },
        asin,
        tint,
        size: 0,
    };
    Some((card, rest.to_vec()))
}

/// Decodes a JPEG or PNG and fits it in a square.
pub fn picture(b: &[u8]) -> Option<Vec<u8>> {
    let opt = DecoderOptions::default().set_max_width(MAX_SIDE).set_max_height(MAX_SIDE);
    let (px, w, h, n) = if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        let mut d = zune_png::PngDecoder::new_with_options(ZCursor::new(b), opt.png_set_strip_to_8bit(true));
        let px = d.decode_raw().ok()?;
        let (w, h) = d.dimensions()?;
        let n = d.colorspace()?.num_components();
        (px, w, h, n)
    } else {
        let opt = opt.jpeg_set_out_colorspace(ColorSpace::RGB);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(b), opt);
        let px = d.decode().ok()?;
        let (w, h) = d.dimensions()?;
        (px, w, h, 3)
    };
    if w == 0 || h == 0 || px.len() < w * h * n {
        return None;
    }
    let side = w.max(h);
    let (fw, fh) = ((w * COVER / side).max(1), (h * COVER / side).max(1));
    let (left, top) = ((COVER - fw) / 2, (COVER - fh) / 2);
    let mut out = [13u8, 19, 38].repeat(COVER * COVER);
    for y in 0..fh {
        let (y0, y1) = (y * h / fh, ((y + 1) * h / fh).max(y * h / fh + 1));
        for x in 0..fw {
            let (x0, x1) = (x * w / fw, ((x + 1) * w / fw).max(x * w / fw + 1));
            let mut sum = [0u32; 3];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += px[(sy * w + sx) * n + if n < 3 { 0 } else { c }] as u32;
                    }
                }
            }
            let area = ((y1 - y0) * (x1 - x0)) as u32;
            let o = ((top + y) * COVER + left + x) * 3;
            for c in 0..3 {
                out[o + c] = (sum[c] / area) as u8;
            }
        }
    }
    Some(out)
}

pub fn rgba(rgb: &[u8]) -> Vec<u8> {
    let mut v = vec![255; rgb.len() / 3 * 4];
    for (o, i) in v.chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
        o[..3].copy_from_slice(i);
    }
    v
}
