//! Books that come in several files: a folder of MP3s, or a zip of them.
//! Either is read as if it were one long file. A zip is played as it is, if
//! nothing in it is squeezed; otherwise it is written again without that, once.
use crate::{m4b::Error, Host, Source};
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use core::cmp::Ordering;

/// How many folders deep to look.
pub const DEEP: usize = 6;
const MAX_FILES: usize = 5000;
/// Larger pictures are not covers.
const MAX_ART: u64 = 20 << 20;
/// Added to the name of a zip while it is being written again.
pub const SIDE: &str = ".unpack";

fn ends(name: &str, with: &[&str]) -> bool {
    name.rsplit_once('.').is_some_and(|x| with.iter().any(|e| x.1.eq_ignore_ascii_case(e)))
}
fn mp3(name: &str) -> bool {
    ends(name, &["mp3"])
}
fn single(name: &str) -> bool {
    ends(name, &["m4b", "m4a"])
}
pub fn zip(name: &str) -> bool {
    ends(name, &["zip"])
}
fn art(name: &str) -> bool {
    ends(name, &["jpg", "jpeg", "png"])
}
/// Not hidden, not a Mac's extra files, and not pointing outside the folder.
fn plain(path: &str) -> bool {
    path.len() <= 600 && !path.contains(['\\', '\t', '\n', '\r', ':']) && path.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && p != "__MACOSX")
}

/// "CD 1", "Disc 02" and so on are parts of the folder they are in.
fn disc(name: &str) -> bool {
    let n = name.to_lowercase();
    ["cd", "disc", "disk", "part"].iter().filter_map(|w| n.strip_prefix(w)).any(|r| {
        let r = r.trim_start_matches([' ', '-', '_', '.', '#']);
        !r.is_empty() && r.len() < 4 && r.bytes().all(|b| b.is_ascii_digit())
    })
}
/// The folder whose book a file belongs to, with a slash at the end; empty for
/// one that is in no folder.
fn home(path: &str) -> &str {
    let mut dir = path.rfind('/').map_or("", |i| &path[..i]);
    while let Some((up, last)) = dir.rsplit_once('/') {
        if !disc(last) {
            break;
        }
        dir = up;
    }
    if dir.is_empty() { "" } else { &path[..dir.len() + 1] }
}

/// The books among all the files: a file's path, or a folder's with a slash.
pub fn books(mut all: Vec<String>) -> Vec<String> {
    all.retain(|p| plain(p) && (mp3(p) || single(p) || zip(p)));
    let mut out = Vec::new();
    let mut parts: Vec<(&str, &str)> = Vec::new();
    for p in &all {
        match home(p) {
            h if mp3(p) && !h.is_empty() => parts.push((h, p)),
            _ => out.push(p.clone()),
        }
    }
    parts.sort_unstable();
    for g in parts.chunk_by(|a, b| a.0 == b.0) {
        out.push(if g.len() > 1 { g[0].0 } else { g[0].1 }.into());
    }
    out.sort_unstable();
    out
}

/// Numbers in names count as numbers: 2 comes before 10.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a, b);
    loop {
        let digits = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (m, n) = (digits(x), digits(y));
        if m > 0 && n > 0 {
            let (p, q) = (x[..m].trim_start_matches('0'), y[..n].trim_start_matches('0'));
            let o = p.len().cmp(&q.len()).then(p.cmp(q));
            if o != Ordering::Equal {
                return o;
            }
            (x, y) = (&x[m..], &y[n..]);
            continue;
        }
        let (Some(c), Some(d)) = (x.chars().next(), y.chars().next()) else { return x.len().cmp(&y.len()).then(a.cmp(b)) };
        // A folder's own files come together.
        let k = |c: char| if c == '/' { '\0' } else { c.to_lowercase().next().unwrap_or(c) };
        if k(c) != k(d) {
            return k(c).cmp(&k(d));
        }
        (x, y) = (&x[c.len_utf8()..], &y[d.len_utf8()..]);
    }
}

pub struct Part {
    /// The file it is in, and where.
    file: String,
    from: u64,
    pub size: u64,
    /// Where it is in the whole.
    pub at: u64,
    /// Its name within the book.
    pub name: String,
}

/// A book's file, or files, as one.
pub struct Whole<S> {
    open: S,
    /// The part whose file is open.
    now: usize,
    pub parts: Vec<Part>,
    /// A picture that lies beside them.
    art: Option<Part>,
    len: u64,
    /// On the card, in bytes.
    pub size: u64,
    /// Made of MP3s that are to be joined.
    pub many: bool,
    pub trouble: Option<Error>,
}

impl<S: Source> Whole<S> {
    fn new(open: S, mut parts: Vec<Part>, art: Option<Part>, size: u64, many: bool) -> Self {
        parts.sort_by(|a, b| natural(&a.name, &b.name));
        let mut len = 0;
        for p in &mut parts {
            p.at = len;
            len += p.size;
        }
        Whole { open, now: usize::MAX, parts, art, len, size, many, trouble: None }
    }
    /// Changes if a part is renamed or changes size.
    pub fn sign(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for p in &self.parts {
            for b in p.name.bytes().chain(p.size.to_le_bytes()) {
                h = (h ^ b as u64).wrapping_mul(0x100000001b3);
            }
        }
        h
    }
    pub fn art(&mut self) -> Option<Vec<u8>> {
        let p = self.art.as_ref()?;
        let mut b = vec![0; p.size as usize];
        let ok = match self.parts.first() {
            Some(q) if q.file == p.file => self.open.read_at(p.from, &mut b),
            _ => self.open.other(&p.file)?.read_at(p.from, &mut b),
        };
        ok.then_some(b)
    }
}
impl<S: Source> Source for Whole<S> {
    fn len(&mut self) -> u64 {
        self.len
    }
    fn read_at(&mut self, mut at: u64, mut buf: &mut [u8]) -> bool {
        while !buf.is_empty() {
            let i = self.parts.partition_point(|p| p.at <= at).wrapping_sub(1);
            let Some(p) = self.parts.get(i).filter(|p| at < p.at + p.size) else { return false };
            if self.parts.get(self.now).is_none_or(|q| q.file != p.file) {
                let Some(f) = self.open.other(&p.file) else { return false };
                self.open = f;
            }
            self.now = i;
            let n = (p.at + p.size - at).min(buf.len() as u64) as usize;
            let (now, rest) = core::mem::take(&mut buf).split_at_mut(n);
            if !self.open.read_at(p.from + at - p.at, now) {
                return false;
            }
            buf = rest;
            at += n as u64;
        }
        true
    }
}

/// A picture called cover or folder, or else the largest.
fn best<'a, T>(all: impl Iterator<Item = (&'a str, u64, T)>) -> Option<T> {
    all.filter(|x| art(x.0) && x.1 <= MAX_ART)
        .max_by_key(|x| {
            let n = x.0.rsplit('/').next().unwrap_or("").to_lowercase();
            (n.starts_with("cover") || n.starts_with("folder") || n.starts_with("front"), x.1)
        })
        .map(|x| x.2)
}

/// The files of a folder's book, and the pictures with them.
pub fn members(host: &impl Host, folder: &str) -> (Vec<String>, Vec<String>) {
    let mut all = host.list(folder);
    all.iter_mut().for_each(|n| n.insert_str(0, folder));
    all.retain(|p| plain(p) && home(p) == folder);
    let pictures = all.iter().filter(|p| art(p)).cloned().collect();
    all.retain(|p| mp3(p));
    (all, pictures)
}

/// Opens a book's file or files.
pub fn source<H: Host>(host: &H, name: &str) -> Option<Whole<H::File>> {
    let part = |file: &str, from, size, name: &str| Part { file: file.into(), from, size, at: 0, name: name.into() };
    if name.ends_with('/') {
        let (files, pictures) = members(host, name);
        let files: Vec<_> = files.iter().take(MAX_FILES).filter_map(|n| Some(part(n, 0, host.size(n)?, &n[name.len()..]))).collect();
        let pictures: Vec<_> = pictures.iter().filter_map(|n| Some((&n[..], host.size(n)?))).collect();
        let art = best(pictures.iter().map(|(n, size)| (*n, *size, part(n, 0, *size, n))));
        let size = files.iter().map(|p| p.size).sum();
        let first = host.open(&files.first()?.file)?;
        return Some(Whole::new(first, files, art, size, true));
    }
    source_as(host, name, name)
}
/// Opens one file, whose real name is or will be `name`.
pub fn source_as<H: Host>(host: &H, file: &str, name: &str) -> Option<Whole<H::File>> {
    let part = |from, size, name: &str| Part { file: file.into(), from, size, at: 0, name: name.into() };
    let mut f = host.open(file)?;
    let size = f.len();
    if !zip(name) {
        return Some(Whole::new(f, vec![part(0, size, name)], None, size, false));
    }
    let Some(all) = entries(&mut f) else {
        let mut w = Whole::new(f, vec![], None, size, false);
        w.trouble = Some(Error::NotABook);
        return Some(w);
    };
    let use_mp3 = all.iter().any(|e| mp3(&e.name));
    let used = |e: &&Entry| if use_mp3 { mp3(&e.name) } else { single(&e.name) };
    let packed = all.iter().any(|e| e.method != 0 && (used(&e) || art(&e.name)));
    let parts: Vec<_> = all.iter().filter(used).map(|e| part(e.at, e.size, &e.name)).collect();
    let art = best(all.iter().map(|e| (&e.name[..], e.size, part(e.at, e.size, &e.name))));
    let trouble = match parts.len() {
        0 => Some(Error::NotABook),
        _ if packed => Some(Error::Packed),
        n if n > 1 && !use_mp3 => Some(Error::Several),
        _ => None,
    };
    let many = parts.len() > 1 && use_mp3;
    let mut w = Whole::new(f, parts, art, size, many);
    w.trouble = trouble;
    Some(w)
}

/// A file in a zip.
struct Entry {
    name: String,
    /// 0 as it is, 8 squeezed.
    method: u16,
    crc: u32,
    /// In the zip, and by itself.
    packed: u64,
    size: u64,
    at: u64,
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The sounds and pictures in a zip; None if it isn't one we can read.
fn entries(src: &mut dyn Source) -> Option<Vec<Entry>> {
    let len = src.len();
    // The end of a zip says where its list is; a remark may follow it.
    let mut end = vec![0; len.min(22 + 65_535) as usize];
    if !src.read_at(len - end.len() as u64, &mut end) {
        return None;
    }
    let e = (0..end.len().checked_sub(21)?).rev().find(|&i| end[i..].starts_with(b"PK\x05\x06"))?;
    let (n, size, at) = (le16(&end, e + 10)? as usize, le32(&end, e + 12)?, le32(&end, e + 16)?);
    if at as u64 + size as u64 > len || size > 16 << 20 {
        return None;
    }
    let mut list = vec![0; size as usize];
    if !src.read_at(at as u64, &mut list) {
        return None;
    }
    let (mut p, mut out) = (0, Vec::new());
    for _ in 0..n {
        let h = list.get(p..)?;
        if !h.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (flags, method) = (le16(h, 8)?, le16(h, 10)?);
        let (crc, packed, size) = (le32(h, 16)?, le32(h, 20)?, le32(h, 24)?);
        let (a, b, c, from) = (le16(h, 28)? as usize, le16(h, 30)? as usize, le16(h, 32)? as usize, le32(h, 42)? as u64);
        let name = String::from_utf8_lossy(h.get(46..46 + a)?).replace('\\', "/");
        p += 46 + a + b + c;
        if !plain(&name) || !(mp3(&name) || single(&name) || art(&name)) || size == 0 {
            continue;
        }
        // Locked, or squeezed in a way that is hardly ever used.
        if flags & 1 != 0 || !matches!(method, 0 | 8) || method == 0 && packed != size {
            return None;
        }
        let mut l = [0; 30];
        if !src.read_at(from, &mut l) || !l.starts_with(b"PK\x03\x04") {
            return None;
        }
        let at = from + 30 + le16(&l, 26)? as u64 + le16(&l, 28)? as u64;
        if at + packed as u64 > len || out.len() >= MAX_FILES {
            return None;
        }
        out.push(Entry { name, method, crc, packed: packed as u64, size: size as u64, at });
    }
    Some(out)
}

const POLY: [u32; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        let (mut c, mut k) = (i as u32, 0);
        while k < 8 {
            c = if c & 1 != 0 { c >> 1 ^ 0xedb88320 } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};
fn crc(c: u32, b: &[u8]) -> u32 {
    !b.iter().fold(!c, |c, b| POLY[(c as u8 ^ b) as usize] ^ c >> 8)
}

/// The header of a stored file, for its own place (`list` false) or the list.
fn header(e: &Entry, from: u32, list: bool) -> Vec<u8> {
    let mut b = if list { b"PK\x01\x02\x14\0".to_vec() } else { b"PK\x03\x04".to_vec() };
    b.extend([20, 0, 0, 8, 0, 0, 0, 0, 0x21, 0]); // names are UTF-8; 1980-01-01
    b.extend(e.crc.to_le_bytes());
    b.extend((e.size as u32).to_le_bytes());
    b.extend((e.size as u32).to_le_bytes());
    b.extend((e.name.len() as u16).to_le_bytes());
    b.extend([0, 0]);
    if list {
        b.extend([0; 10]);
        b.extend(from.to_le_bytes());
    }
    b.extend(e.name.as_bytes());
    b
}

/// Writes a zip again with nothing squeezed, in place of the old one. None if
/// `go_on` said to stop.
pub fn unpack<H: Host>(host: &H, name: &str, go_on: &mut dyn FnMut() -> bool) -> Option<Result<(), Error>> {
    let side = format!("{name}{SIDE}");
    host.delete_book(&side);
    let r = write(host, name, &side, go_on);
    if !matches!(r, Some(Ok(()))) {
        host.delete_book(&side);
        return r;
    }
    // If the power goes between these, `rescue` finishes it.
    if !host.delete_book(name) || !host.rename_book(&side, name) {
        return Some(Err(Error::NoRoom));
    }
    r
}
/// Gives whole copies their names if the power went at the very end.
pub fn rescue(host: &impl Host, all: &mut [String]) {
    for i in 0..all.len() {
        let Some(name) = all[i].strip_suffix(SIDE).map(String::from) else { continue };
        if zip(&name) && !all.contains(&name) && host.rename_book(&all[i], &name) {
            all[i] = name;
        }
    }
}

fn write<H: Host>(host: &H, name: &str, side: &str, go_on: &mut dyn FnMut() -> bool) -> Option<Result<(), Error>> {
    const IN: usize = 256 << 10;
    /// The unsqueezer keeps what it made last in here, so it must be 32 KB or
    /// a larger power of two.
    const OUT: usize = 512 << 10;
    let Some(mut f) = host.open(name) else { return Some(Err(Error::NotABook)) };
    let Some(all) = entries(&mut f) else { return Some(Err(Error::NotABook)) };
    let total: u64 = all.iter().map(|e| e.size + 200 + 2 * e.name.len() as u64).sum();
    if total > u32::MAX as u64 {
        return Some(Err(Error::NoRoom));
    }
    let (mut list, mut at) = (Vec::new(), 0u64);
    let (mut inn, mut out) = (vec![0u8; IN], vec![0u8; OUT]);
    for e in &all {
        let h = header(e, 0, false);
        list.extend(header(e, at as u32, true));
        if !host.add(side, &h) {
            return Some(Err(Error::NoRoom));
        }
        at += h.len() as u64 + e.size;
        let (mut from, mut made, mut sum) = (e.at, 0u64, 0);
        let (end, mut have, mut used) = (e.at + e.packed, 0, 0);
        let mut z = Box::new(miniz_oxide::inflate::core::DecompressorOxide::new());
        while made < e.size {
            if !go_on() {
                return None;
            }
            if used == have {
                have = (end - from).min(IN as u64) as usize;
                if have == 0 || !f.read_at(from, &mut inn[..have]) {
                    return Some(Err(Error::NotABook));
                }
                (from, used) = (from + have as u64, 0);
            }
            let new = if e.method == 0 {
                used = have;
                &inn[..have]
            } else {
                use miniz_oxide::inflate::{core::{decompress, inflate_flags::TINFL_FLAG_HAS_MORE_INPUT}, TINFLStatus as S};
                let p = made as usize % OUT;
                let more = if from < end { TINFL_FLAG_HAS_MORE_INPUT } else { 0 };
                let (s, ate, n) = decompress(&mut z, &inn[used..have], &mut out, p, more);
                used += ate;
                if !matches!(s, S::Done | S::NeedsMoreInput | S::HasMoreOutput) || s == S::Done && made + n as u64 != e.size {
                    return Some(Err(Error::NotABook));
                }
                &out[p..p + n]
            };
            made += new.len() as u64;
            sum = crc(sum, new);
            if made > e.size {
                return Some(Err(Error::NotABook));
            }
            if !host.add(side, new) {
                return Some(Err(Error::NoRoom));
            }
        }
        if sum != e.crc {
            return Some(Err(Error::NotABook));
        }
    }
    let (n, size) = ((all.len() as u16).to_le_bytes(), list.len() as u32);
    list.extend(b"PK\x05\x06\0\0\0\0");
    list.extend([n, n].concat());
    list.extend(size.to_le_bytes());
    list.extend((at as u32).to_le_bytes());
    list.extend([0, 0]);
    Some(if host.add(side, &list) { Ok(()) } else { Err(Error::NoRoom) })
}
