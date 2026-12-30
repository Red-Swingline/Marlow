//! Desktop tools for the player. `check BOOK.m4b` compares our sound with
//! ffmpeg's, packet by packet. `jump` checks that starting anywhere gives the
//! same sound as playing up to there. `break` opens damaged copies.
//! `serve FOLDER` runs the upload page on port 18734 with PIN 123456.
use marlow_core::{m4b::{Book, Error}, mpeg, player::Player, shelf, web::*, Host, Source};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// A file, and the folder it was found through.
pub struct Disk(std::fs::File, PathBuf);
impl Disk {
    pub fn open(books: &Path, name: &str) -> Option<Disk> {
        std::fs::File::open(books.join(name)).ok().map(|f| Disk(f, books.into()))
    }
}
impl Source for Disk {
    fn len(&mut self) -> u64 {
        self.0.metadata().map_or(0, |m| m.len())
    }
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> bool {
        self.0.seek(SeekFrom::Start(at)).is_ok() && self.0.read_exact(buf).is_ok()
    }
    fn other(&self, name: &str) -> Option<Disk> {
        Disk::open(&self.1, name)
    }
}

/// Opens any book, going through it first if it needs that.
pub fn open(src: &mut dyn Source) -> Result<Book, Error> {
    match Book::open(src) {
        Err(Error::NeedsScan) => {
            let b = mpeg::scan(src, &mut || true).ok_or(Error::NoSound)?;
            Book::open_with(src, Some(&b))
        }
        r => r,
    }
}

fn jump(path: &str) {
    let file = || Disk::open(Path::new(""), path).unwrap();
    let mut a = Player::new(open(&mut file()).unwrap(), file()).unwrap();
    let mut b = Player::new(open(&mut file()).unwrap(), file()).unwrap();
    let (mut x, mut y) = (vec![0f32; 9600], vec![0f32; 9600]);
    let len = a.book.length();
    // So many samples in give so many out, exactly.
    let (mut g, mut z) = (a.book.rate as u64, 48_000);
    while z > 0 { (g, z) = (z, g % z) }
    let (inn, out) = (a.book.rate as u64 / g, 48_000 / g);
    let (mut worst, mut slow) = (0, 0f64);
    let (mut again, mut same) = (vec![0f32; 9600], 0);
    let mut r = 12345u64;
    for i in 0..300 {
        r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let at = if i % 3 == 0 { a.book.chapters[(r >> 33) as usize % a.book.chapters.len()].start } else { (r >> 20) % (len - 200_000) };
        // One starts right there; the other starts 40 packets early and plays up to it.
        let t = Instant::now();
        a.seek(at);
        slow = slow.max(t.elapsed().as_secs_f64());
        assert!(a.at() == at, "{} {at}", a.at());
        let early = at.saturating_sub(40 * a.book.frame) / inn * inn + at % inn; // same resampling phase
        let early = if early > at { at } else { early };
        b.seek(early);
        let mut skip = vec![0f32; ((at - early) / inn * out * 2) as usize];
        b.render(&mut skip);
        a.render(&mut x);
        b.render(&mut y);
        // The same jump gives the same sound, whatever played before it.
        b.seek(at);
        b.render(&mut again);
        same = same.max(x.iter().zip(&again).map(|(p, q)| ((*p - *q).abs() * 32768.0) as i32).max().unwrap());
        worst = worst.max(x.iter().zip(&y).map(|(p, q)| ((*p - *q).abs() * 32768.0) as i32).max().unwrap());
    }
    a.seek(len - 1000);
    a.render(&mut vec![0f32; 96000]);
    assert!(a.ended && a.faults == 0 && b.faults == 0);
    println!("  300 jumps: sound differs by at most {worst} of 32768, {same} when done twice, slowest {:.1} ms", slow * 1e3);
}

pub struct Bytes(pub Vec<u8>);
impl Source for Bytes {
    fn len(&mut self) -> u64 { self.0.len() as u64 }
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> bool {
        let Some(s) = self.0.get(at as usize..).and_then(|s| s.get(..buf.len())) else { return false };
        buf.copy_from_slice(s);
        true
    }
}

/// Header and index of a real book, with a little sound, then damaged.
fn smash(path: &str) {
    let whole = std::fs::read(path).unwrap();
    if whole[..3] == *b"ID3" {
        // The tag, and some sound after it; damage lands on both.
        let n = 10 + whole[6..10].iter().fold(0, |n, b| n << 7 | *b as usize);
        let small = whole[..(n + 150_000).min(whole.len())].to_vec();
        let mut spots: Vec<usize> = (0..n).filter(|&i| small[i..i + 4].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())).collect();
        spots.extend(0..10);
        spots.extend((n..small.len() - 60).step_by(50));
        return damage(small, spots);
    }
    let mdat = 36;
    let moov = mdat + u32::from_be_bytes(whole[mdat..mdat + 4].try_into().unwrap()) as usize;
    let mut small = whole[..mdat].to_vec();
    small.extend(200_000u32.to_be_bytes());
    small.extend(&whole[mdat + 4..mdat + 200_000]);
    small.extend(&whole[moov..]);
    // Skip over the big tables so most damage lands on the structure.
    let mut spots: Vec<usize> = (200_036..small.len() - 4)
        .filter(|&i| small[i..i + 4].iter().all(|c| c.is_ascii_alphanumeric() || *c == 0xa9)).collect();
    spots.dedup_by(|a, b| *a < *b + 4);
    damage(small, spots)
}
fn damage(small: Vec<u8>, spots: Vec<usize>) {
    let t = Instant::now();
    let (mut n, mut opened, mut slow) = (0, 0, 0f64);
    let mut r = 99u64;
    let mut rnd = |m: usize| { r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (r >> 33) as usize % m };
    while t.elapsed().as_secs() < 40 {
        let mut b = Bytes(small.clone());
        for _ in 0..1 + rnd(4) {
            let i = (spots[rnd(spots.len())] + rnd(48)).saturating_sub(8).min(b.0.len() - 1);
            b.0[i] = [0, 1, 127, 128, 255, rnd(256) as u8][rnd(6)];
        }
        if rnd(5) == 0 { let l = rnd(b.0.len()); b.0.truncate(l) }
        n += 1;
        let one = Instant::now();
        if let Ok(book) = open(&mut b) {
            opened += 1;
            let len = book.length();
            if let Ok(mut p) = Player::new(book, b) {
                let mut out = [0f32; 4096];
                for at in [0, len / 2, len.saturating_sub(1), u64::MAX] { p.seek(at); p.render(&mut out); }
            }
        }
        slow = slow.max(one.elapsed().as_secs_f64());
    }
    println!("  {n} damaged copies, {opened} still opened, none crashed, slowest {:.0} ms", slow * 1e3);
}

pub struct Tcp(pub std::net::TcpStream);
impl Conn for Tcp {
    fn read(&mut self, b: &mut [u8]) -> usize { self.0.read(b).unwrap_or(0) }
    fn write(&mut self, b: &[u8]) -> bool { self.0.write_all(b).is_ok() }
}
pub struct Folder(pub Arc<crate::Pc>);
impl Store for Folder {
    fn size(&mut self, n: &str) -> Option<u64> { self.0.size(n) }
    fn free(&mut self) -> u64 { 1 << 40 }
    fn append(&mut self, n: &str, d: &[u8]) -> bool {
        self.0.add(n, d)
    }
    fn finish(&mut self, p: &str, n: &str) -> Result<(), &'static str> {
        shelf::accept(&*self.0, p, n)
    }
}
fn serve(folder: &str) {
    let l = std::net::TcpListener::bind("127.0.0.1:18734").unwrap();
    let mut s = Server::new("123456".into());
    s.tongue = marlow_core::tongue::Tongue::from_code(&std::env::var("MARLOW_LANG").unwrap_or_default());
    let mut buf = vec![0; 1 << 20];
    let host = Arc::new(crate::Pc::new(folder.into(), std::env::temp_dir()));
    for c in l.incoming().flatten() {
        let _ = c.set_read_timeout(Some(std::time::Duration::from_secs(5)));
        s.handle(&mut Tcp(c), &mut Folder(host.clone()), &mut buf);
    }
}

pub fn run(a: Vec<String>) {
    let [cmd, path] = &a[..] else { return eprintln!("marlow-pc info|check BOOK.m4b") };
    match &cmd[..] {
        "serve" => return serve(path),
        "jump" => return jump(path),
        "break" => return smash(path),
        _ => {}
    }
    let mut src = Disk::open(Path::new(""), path).unwrap();
    let t = Instant::now();
    let book = open(&mut src).unwrap();
    println!("  narrator {:?}, series {:?}, ID {:?}, year {:?}, about {} letters, {} Hz, frames of {}{}", book.narrator, book.series, book.asin, book.year, book.about.len(), book.rate, book.frame, if Book::open(&mut src).is_err() { ", needed a scan" } else { "" });
    println!(
        "{} / {}: {:.2} h, {} chapters, cover {} KB, opened in {:.0} ms",
        book.title, book.author, book.length() as f64 / book.rate as f64 / 3600.0, book.chapters.len(),
        book.cover().map_or(0, |c| c.len() / 1000), t.elapsed().as_secs_f64() * 1e3
    );
    if cmd == "info" {
        for c in &book.chapters {
            println!("{:10.2} {}", c.start as f64 / book.rate as f64, c.title);
        }
        return;
    }
    let mut ff = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-flags2", "+skip_manual", "-i", path, "-map", "0:a:0", "-f", "f32le", "-"])
        .stdout(std::process::Stdio::piped()).spawn().unwrap();
    let mut theirs = BufReader::with_capacity(1 << 20, ff.stdout.take().unwrap());
    let frame = book.frame as usize;
    let mut aac = book.mpeg.is_none().then(|| aac::Decoder::new(&book.config).unwrap());
    let ch = aac.as_ref().map_or(book.config[0] as usize, |d| d.channels);
    let mut mp3 = mp3::Decoder::new(book.rate, ch);
    let mut ahead = mpeg::Ahead::new(1 << 20);
    let mut c = book.seek(0).unwrap_or_default();
    let mut place = book.mpeg.as_ref().map_or(Default::default(), |x| x.start());
    let mut left = book.packets;
    let mut next = |src: &mut Disk| match &book.mpeg {
        Some(x) => {
            left = left.checked_sub(1)?;
            match x.next(&mut ahead, src, &mut place) { mpeg::Step::Frame(at, n) => Some((at, n)), _ => None }
        }
        None => book.next(&mut c),
    };
    let (mut raw, mut pkt) = (vec![0u8; frame * 4 * ch], vec![]);
    let (mut sig, mut err, mut bad, mut failed, mut n, mut worst) = (0f64, 0f64, 0, 0, 0, 0f64);
    let mut spent = 0f64;
    while let Some((at, size)) = next(&mut src) {
        pkt.resize(size, 0);
        assert!(src.read_at(at, &mut pkt));
        let t = Instant::now();
        let (r, l, rr) = match &mut aac { Some(d) => d.decode(&pkt), None => mp3.decode(&pkt) };
        spent += t.elapsed().as_secs_f64();
        failed += r.is_err() as usize;
        if theirs.read_exact(&mut raw).is_err() { println!("ffmpeg ended at packet {n}"); break; }
        let (mut s, mut e) = (0f64, 0f64);
        for (i, x) in raw.chunks_exact(4).enumerate() {
            let x = f32::from_le_bytes(x.try_into().unwrap()) as f64;
            let y = if i % ch == 0 { l[i / ch] } else { rr[i / ch] } as f64;
            s += x * x;
            e += (x - y) * (x - y);
        }
        sig += s; err += e; n += 1;
        let rms = (e / (frame * ch) as f64).sqrt();
        worst = worst.max(rms);
        bad += (rms > 1.0 / 32768.0) as usize;
    }
    println!(
        "  {n} packets, {failed} failed, {bad} differ by more than one 16-bit step, worst rms {worst:.2e}, SNR {:.1} dB, decoding {:.0}x real time",
        10.0 * (sig / err.max(1e-30)).log10(), n as f64 * frame as f64 / book.rate as f64 / spent
    );
}
