//! What Marlow remembers: your place in every book, and a small copy of each
//! cover so the library opens at once.
use crate::{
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
    pub done: bool,
    /// Counts up each time any book is opened; 0 is never.
    pub turn: u32,
}

/// One line per book, readable by people.
pub fn write_places(all: &[Place]) -> Vec<u8> {
    let mut s = String::from("marlow places 1\n");
    for p in all {
        s += &format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\n", p.at, p.length, p.rate, p.speed, p.done as u8, p.turn, p.name);
    }
    s += "end\n";
    s.into_bytes()
}

/// None if the file is damaged or cut short.
pub fn read_places(b: &[u8]) -> Option<Vec<Place>> {
    let s = core::str::from_utf8(b).ok()?.strip_prefix("marlow places 1\n")?.strip_suffix("end\n")?;
    s.lines()
        .map(|l| {
            let mut f = l.splitn(7, '\t');
            let mut n = || f.next()?.parse::<u64>().ok();
            let (at, length, rate, speed, done, turn) = (n()?, n()?, n()?, n()?, n()?, n()?);
            Some(Place {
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
const BACKUP: &str = "places.old";

/// Reads the places, or the newest whole copy if they are damaged. Keeps a
/// copy from each start, and never lets a damaged file be lost.
pub fn load_places(host: &impl Host) -> Vec<Place> {
    let main = host.load(PLACES);
    if let Some(b) = &main {
        if let Some(p) = read_places(b) {
            host.save(BACKUP, b);
            return p;
        }
        host.save("places.bad", b);
    }
    // ".new" is whole if the power went just before it took the old one's place.
    ["places.txt.new", BACKUP].iter().find_map(|k| read_places(&host.load(k)?)).unwrap_or_default()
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
    /// Of the file, in bytes. Not kept: it is looked up at each start.
    pub size: u64,
}
impl Card {
    /// "MP3", from the end of the name.
    pub fn kind(&self) -> String {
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

/// Opens a book, with its index if it needs one.
pub fn open(host: &impl Host, name: &str, src: &mut dyn Source) -> Result<Book, Error> {
    match Book::open(src) {
        Err(Error::NeedsScan) => {
            let b = host.load(&index_key(name, src.len())).ok_or(Error::NeedsScan)?;
            Book::open_with(src, Some(&b))
        }
        r => r,
    }
}

/// Reads a book's card from the book itself, with its cover as RGB. May need
/// to read all of an MP3 first; `go_on` is asked often, and None is a stop.
pub fn make_card(host: &impl Host, name: &str, src: &mut dyn Source, go_on: &mut dyn FnMut() -> bool) -> Option<(Card, Vec<u8>)> {
    let mut book = open(host, name, src);
    if matches!(book, Err(Error::NeedsScan)) {
        let mut stopped = false;
        let made = mpeg::scan(src, &mut || {
            stopped = !go_on();
            !stopped
        });
        if stopped {
            return None;
        }
        if let Some(b) = made {
            host.save(&index_key(name, src.len()), &b);
            book = Book::open_with(src, Some(&b));
        }
    }
    Some(card(name, book))
}

fn card(name: &str, book: Result<Book, Error>) -> (Card, Vec<u8>) {
    let stem = name.rsplit_once('.').map_or(name, |x| x.0);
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
            if let Some(px) = b.cover().and_then(picture) {
                c.cover = true;
                return (c, px);
            }
        }
        Err(Error::Locked) => c.problem = Some(LOCKED),
        _ => c.problem = Some(BROKEN),
    }
    (c, Vec::new())
}

pub fn pack(c: &Card, cover: &[u8]) -> Vec<u8> {
    let mut b = b"MRL3".to_vec();
    b.extend(c.length.to_le_bytes());
    b.extend(c.rate.to_le_bytes());
    b.push(match c.problem {
        None => 0,
        Some(LOCKED) => 1,
        _ => 2,
    });
    b.push(c.looked as u8);
    for s in [&c.title, &c.author, &c.narrator, &c.series, &c.year, &c.about, &c.asin] {
        let s = &s.as_bytes()[..s.len().min(u16::MAX as usize)];
        b.extend((s.len() as u16).to_le_bytes());
        b.extend(s);
    }
    b.extend(cover);
    b
}

pub fn unpack(name: &str, b: &[u8]) -> Option<(Card, Vec<u8>)> {
    // Version 2 had no Audible ID.
    let old = b.starts_with(b"MRL2");
    let b = b.strip_prefix(b"MRL2").or(b.strip_prefix(b"MRL3"))?;
    let (head, mut rest) = (b.get(..14)?, b.get(14..)?);
    let mut words = || {
        let n = u16::from_le_bytes(rest.get(..2)?.try_into().ok()?) as usize;
        let s = String::from_utf8_lossy(rest.get(2..2 + n)?).into_owned();
        rest = &rest[2 + n..];
        Some(s)
    };
    let (title, author, narrator, series, year, about) = (words()?, words()?, words()?, words()?, words()?, words()?);
    let asin = if old { String::new() } else { words()? };
    let cover = rest.len() == COVER * COVER * 3;
    if !cover && !rest.is_empty() {
        return None;
    }
    let card = Card {
        name: name.into(),
        title,
        author,
        length: u64::from_le_bytes(head[..8].try_into().ok()?),
        rate: u32::from_le_bytes(head[8..12].try_into().ok()?),
        problem: [None, Some(LOCKED), Some(BROKEN)].get(head[12] as usize).copied().flatten(),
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
