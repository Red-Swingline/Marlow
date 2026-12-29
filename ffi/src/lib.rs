//! The test app for the Switch: everything except setting the hardware up.
#![no_std]
extern crate alloc;

use alloc::{boxed::Box, ffi::CString, format, string::String, vec, vec::Vec};
use marlow_core::{m4b::Book, player::{Player, RATE}, web::{safe_name, Conn, Server, Store}, Source};
use core::alloc::{GlobalAlloc, Layout};
use core::ffi::{c_char, c_int, c_void};
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};

extern "C" {
    fn memalign(align: usize, size: usize) -> *mut c_void;
    fn free(p: *mut c_void);
    fn abort() -> !;
    fn read(fd: c_int, buf: *mut u8, n: usize) -> isize;
    fn write(fd: c_int, buf: *const u8, n: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn lseek(fd: c_int, at: i64, from: c_int) -> i64;
    fn rename(from: *const c_char, to: *const c_char) -> c_int;
    fn remove(path: *const c_char) -> c_int;
    fn recv(fd: c_int, buf: *mut u8, n: usize, flags: c_int) -> isize;
    fn send(fd: c_int, buf: *const u8, n: usize, flags: c_int) -> isize;
    // From main.c
    fn hw_open(path: *const c_char, add: c_int) -> c_int;
    fn hw_size(path: *const c_char) -> i64;
    fn hw_free() -> u64;
    /// The name of file number `i` in the folder, or its length as 0.
    fn hw_name(i: c_int, out: *mut u8, room: usize) -> usize;
    fn hw_micros() -> u64;
    fn hw_random() -> u64;
    fn hw_listen() -> c_int;
    fn hw_accept(fd: c_int) -> c_int;
    /// Bit `i` is set if `fds[i]` has something to read.
    fn hw_ready(fds: *const c_int, n: c_int, ms: c_int) -> u32;
}

struct CAlloc;
unsafe impl GlobalAlloc for CAlloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        memalign(l.align().max(16), l.size()).cast()
    }
    unsafe fn dealloc(&self, p: *mut u8, _: Layout) {
        free(p.cast())
    }
}
#[global_allocator]
static ALLOC: CAlloc = CAlloc;
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { abort() }
}

const FOLDER: &str = "sdmc:/audiobooks/";
fn path(name: &str) -> CString {
    CString::new(format!("{FOLDER}{name}")).unwrap_or_default()
}
fn since(t: u64) -> u64 {
    unsafe { hw_micros() }.wrapping_sub(t)
}

struct File(c_int);
impl File {
    fn open(name: &str, add: bool) -> Option<File> {
        let fd = unsafe { hw_open(path(name).as_ptr(), add as c_int) };
        (fd >= 0).then_some(File(fd))
    }
}
impl Drop for File {
    fn drop(&mut self) {
        unsafe { close(self.0) };
    }
}
impl Source for File {
    fn len(&mut self) -> u64 {
        unsafe { lseek(self.0, 0, 2) }.max(0) as u64
    }
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> bool {
        if unsafe { lseek(self.0, at as i64, 0) } != at as i64 {
            return false;
        }
        let mut n = 0;
        while n < buf.len() {
            let got = unsafe { read(self.0, buf[n..].as_mut_ptr(), buf.len() - n) };
            if got <= 0 {
                return false;
            }
            n += got as usize;
        }
        true
    }
}

fn books() -> Vec<String> {
    let mut v = Vec::new();
    let mut b = [0u8; 768];
    for i in 0.. {
        let n = unsafe { hw_name(i, b.as_mut_ptr(), b.len()) };
        if n == 0 {
            break;
        }
        if let Some(s) = core::str::from_utf8(&b[..n]).ok().and_then(safe_name) {
            v.push(s.into());
        }
    }
    v.sort();
    v
}

// Between the threads. The sound thread owns the player; others leave requests.
static OPEN: AtomicI64 = AtomicI64::new(-1);
static SEEK: AtomicI64 = AtomicI64::new(-1);
static PLAYING: AtomicBool = AtomicBool::new(false);
static AT: AtomicU64 = AtomicU64::new(0);
static LENGTH: AtomicU64 = AtomicU64::new(0);
static BOOK_RATE: AtomicU32 = AtomicU32::new(1);
static FAULTS: AtomicU32 = AtomicU32::new(0);
static OPEN_US: AtomicU64 = AtomicU64::new(0);
static SEEK_US: AtomicU64 = AtomicU64::new(0);
static SEEK_WORST: AtomicU64 = AtomicU64::new(0);
static BUSY_US: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);
static CHAPTER: AtomicU32 = AtomicU32::new(0);
static CHAPTERS: AtomicU32 = AtomicU32::new(0);
/// Set to jump by whole chapters, plus 1000 so 0 means nothing.
static SKIP: AtomicU32 = AtomicU32::new(0);
static UPLOADING: AtomicBool = AtomicBool::new(false);
static PIN: AtomicU32 = AtomicU32::new(0);
static GOT: AtomicU64 = AtomicU64::new(0);
static GOT_FROM: AtomicU64 = AtomicU64::new(0);
static GOT_TO: AtomicU64 = AtomicU64::new(0);
static CARD_US: AtomicU64 = AtomicU64::new(0);
static ARRIVED: AtomicU32 = AtomicU32::new(0);

/// Only the sound thread calls this. Fills `out` with stereo pairs.
/// # Safety
/// `out` holds `frames * 2` samples; `slot` is null or from an earlier call.
#[no_mangle]
pub unsafe extern "C" fn probe_sound(slot: *mut *mut c_void, out: *mut i16, frames: usize) {
    let out = core::slice::from_raw_parts_mut(out, frames * 2);
    let player = &mut *slot.cast::<*mut Player<File>>();
    let want = OPEN.swap(-1, Relaxed);
    if want >= 0 {
        if !player.is_null() {
            drop(Box::from_raw(core::mem::replace(player, core::ptr::null_mut())));
        }
        LENGTH.store(0, Relaxed);
        let t = hw_micros();
        let new = books().get(want as usize).and_then(|n| File::open(n, false)).and_then(|mut f| {
            let b = Book::open(&mut f).ok()?;
            Player::new(b, f).ok()
        });
        if let Some(p) = new {
            OPEN_US.store(since(t), Relaxed);
            BOOK_RATE.store(p.book.rate, Relaxed);
            LENGTH.store(p.book.length(), Relaxed);
            CHAPTERS.store(p.book.chapters.len() as u32, Relaxed);
            *player = Box::into_raw(Box::new(p));
        }
    }
    let Some(p) = player.as_mut() else { return out.fill(0) };
    let skip = SKIP.swap(0, Relaxed);
    if skip != 0 {
        let c = (p.book.chapter_at(p.at()) as i64 + skip as i64 - 1000).clamp(0, p.book.chapters.len() as i64 - 1);
        SEEK.store(p.book.chapters[c as usize].start as i64, Relaxed);
    }
    let to = SEEK.swap(-1, Relaxed);
    if to >= 0 {
        let t = hw_micros();
        p.seek(to as u64);
        let us = since(t);
        SEEK_US.store(us, Relaxed);
        SEEK_WORST.fetch_max(us, Relaxed);
    }
    if PLAYING.load(Relaxed) {
        let t = hw_micros();
        p.render(out);
        BUSY_US.fetch_add(since(t), Relaxed);
        MADE.fetch_add(frames as u64, Relaxed);
    } else {
        out.fill(0);
    }
    AT.store(p.at(), Relaxed);
    CHAPTER.store(p.book.chapter_at(p.at()) as u32, Relaxed);
    FAULTS.store(p.faults, Relaxed);
}

struct Line(c_int);
impl Conn for Line {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        let n = unsafe { recv(self.0, buf.as_mut_ptr(), buf.len(), 0) }.max(0) as usize;
        GOT.fetch_add(n as u64, Relaxed);
        GOT_TO.store(unsafe { hw_micros() }, Relaxed);
        n
    }
    fn write(&mut self, mut b: &[u8]) -> bool {
        while !b.is_empty() {
            let n = unsafe { send(self.0, b.as_ptr(), b.len(), 0) };
            if n <= 0 {
                return false;
            }
            b = &b[n as usize..];
        }
        true
    }
}

struct Card;
impl Store for Card {
    fn size(&mut self, name: &str) -> Option<u64> {
        u64::try_from(unsafe { hw_size(path(name).as_ptr()) }).ok()
    }
    fn free(&mut self) -> u64 {
        unsafe { hw_free() }
    }
    fn append(&mut self, name: &str, mut data: &[u8]) -> bool {
        let t = unsafe { hw_micros() };
        let Some(f) = File::open(name, true) else { return false };
        while !data.is_empty() {
            let n = unsafe { write(f.0, data.as_ptr(), data.len()) };
            if n <= 0 {
                return false;
            }
            data = &data[n as usize..];
        }
        drop(f);
        CARD_US.fetch_add(since(t), Relaxed);
        true
    }
    fn finish(&mut self, part: &str, name: &str) -> Result<(), &'static str> {
        let ok = File::open(part, false).is_some_and(|mut f| Book::open(&mut f).is_ok());
        if !ok {
            unsafe { remove(path(part).as_ptr()) };
            return Err("This isn't an audiobook we can play. Is it still copy-protected?");
        }
        if unsafe { rename(path(part).as_ptr(), path(name).as_ptr()) } != 0 {
            return Err("Couldn't save it to the SD card.");
        }
        ARRIVED.fetch_add(1, Relaxed);
        Ok(())
    }
}

fn new_pin() -> Server {
    let pin = (unsafe { hw_random() } % 1_000_000) as u32;
    PIN.store(pin, Relaxed);
    Server::new(format!("{pin:06}"))
}

/// The upload thread: runs until `*quit` is set.
/// # Safety
/// `quit` must stay valid until this returns.
#[no_mangle]
pub unsafe extern "C" fn probe_web(quit: *const AtomicBool) {
    let mut buf = vec![0u8; 1 << 20];
    let mut server = new_pin();
    // The listener, then browsers that have connected but not asked yet.
    let mut fds: Vec<c_int> = Vec::new();
    while !(*quit).load(Relaxed) {
        if !UPLOADING.load(Relaxed) {
            for f in fds.drain(..) {
                close(f);
            }
            hw_ready(core::ptr::null(), 0, 100);
            continue;
        }
        if fds.is_empty() {
            let l = hw_listen();
            if l < 0 {
                hw_ready(core::ptr::null(), 0, 500);
                continue;
            }
            fds.push(l);
            server = new_pin();
        }
        let ready = hw_ready(fds.as_ptr(), fds.len() as c_int, 100);
        for i in (1..fds.len()).rev().filter(|i| ready >> i & 1 != 0) {
            let fd = fds.remove(i);
            server.handle(&mut Line(fd), &mut Card, &mut buf);
            close(fd);
            if server.locked() {
                server = new_pin();
            }
        }
        if ready & 1 != 0 {
            let c = hw_accept(fds[0]);
            if c >= 0 {
                if fds.len() > 8 {
                    close(fds.remove(1));
                }
                fds.push(c);
            }
        }
    }
    for f in fds {
        close(f);
    }
}

#[repr(C)]
pub struct Info {
    pressed: u64,
    battery: f64,
    ip: [u8; 4],
    charging: u32,
    dark: u32,
    gaps: u32,
    applet: u32,
}

struct Screen {
    books: Vec<String>,
    pick: usize,
    seen: u32,
    rate_from: u64,
    logged: u64,
}
static mut SCREEN: Option<Screen> = None;

fn clock(samples: u64, rate: u64) -> String {
    let s = samples / rate.max(1);
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// The main thread, a few times a second or when a button goes down.
/// Writes what to show and returns its length.
/// # Safety
/// `out` holds `room` bytes; only the main thread calls this.
#[no_mangle]
pub unsafe extern "C" fn probe_screen(info: &Info, out: *mut u8, room: usize) -> usize {
    let s = (*core::ptr::addr_of_mut!(SCREEN)).get_or_insert_with(|| Screen {
        books: books(), pick: 0, seen: 0, rate_from: 0, logged: 0,
    });
    let hit = |bit: u32| info.pressed >> bit & 1 != 0;
    let rate = BOOK_RATE.load(Relaxed) as u64;
    let (at, len) = (AT.load(Relaxed), LENGTH.load(Relaxed));
    if ARRIVED.load(Relaxed) != s.seen {
        s.seen = ARRIVED.load(Relaxed);
        s.books = books();
    }
    if hit(15) && s.pick + 1 < s.books.len() { s.pick += 1 }
    if hit(13) { s.pick = s.pick.saturating_sub(1) }
    if hit(0) && !s.books.is_empty() {
        OPEN.store(s.pick as i64, Relaxed);
        PLAYING.store(true, Relaxed);
    }
    if hit(1) { PLAYING.fetch_xor(true, Relaxed); }
    if hit(14) { SEEK.store((at + 30 * rate).min(len.saturating_sub(1)) as i64, Relaxed) }
    if hit(12) { SEEK.store(at.saturating_sub(30 * rate) as i64, Relaxed) }
    if hit(7) { SKIP.store(1001, Relaxed) }
    if hit(6) { SKIP.store(999, Relaxed) }
    if hit(3) {
        UPLOADING.fetch_xor(true, Relaxed);
        for a in [&GOT, &CARD_US, &GOT_FROM] { a.store(0, Relaxed) }
    }
    let now = hw_micros();
    let got = GOT.load(Relaxed);
    if got > 100_000 && GOT_FROM.load(Relaxed) == 0 { GOT_FROM.store(now, Relaxed); s.rate_from = got }
    let took = GOT_TO.load(Relaxed).saturating_sub(GOT_FROM.load(Relaxed)).max(1) as f64 / 1e6;
    let speed = if GOT_FROM.load(Relaxed) > 0 { got.saturating_sub(s.rate_from) as f64 / 1e6 / took } else { 0.0 };
    let card = got as f64 / CARD_US.load(Relaxed).max(1) as f64;
    let load = BUSY_US.load(Relaxed) as f64 / (MADE.load(Relaxed).max(1) as f64 / RATE as f64 * 1e6) * 100.0;
    let (open, seek, worst) = (OPEN_US.load(Relaxed) as f64 / 1e3, SEEK_US.load(Relaxed) as f64 / 1e3, SEEK_WORST.load(Relaxed) as f64 / 1e3);
    let playing = PLAYING.load(Relaxed) && len > 0;

    if s.logged == 0 || now - s.logged > 60_000_000 {
        s.logged = now;
        if let Some(f) = File::open("test-log.txt", true) {
            let l = format!(
                "min {:.0} battery {:.2} charging {} dark {} playing {} gaps {} faults {} decode {:.2}% open {:.0}ms jump {:.0}ms upload {:.0}MB {:.1}MB/s card {:.1}MB/s applet {}\n",
                now as f64 / 6e7, info.battery, info.charging, info.dark, playing as u32, info.gaps, FAULTS.load(Relaxed),
                load, open, worst, got as f64 / 1e6, speed, if got > 0 { card } else { 0.0 }, info.applet
            );
            write(f.0, l.as_ptr(), l.len());
        }
    }

    let mut t = String::from("\x1b[2J\x1b[1;1H\n  MARLOW   audiobooks for the long way home   (early test build)\n\n");
    if s.books.is_empty() {
        t += "  No books yet. Press Y, then open the address on your computer.\n";
    }
    let top = s.pick.saturating_sub(9);
    for (i, b) in s.books.iter().enumerate().skip(top).take(10) {
        let name: String = b.chars().map(|c| if (' '..='~').contains(&c) { c } else { '?' }).take(70).collect();
        t += &format!("  {} {}\n", if i == s.pick { '>' } else { ' ' }, name);
    }
    t += &format!(
        "\n  {}  {} of {}   chapter {} of {}\n",
        if playing { "PLAYING" } else { "stopped" }, clock(at, rate), clock(len, rate),
        CHAPTER.load(Relaxed) + (len > 0) as u32, CHAPTERS.load(Relaxed)
    );
    t += &format!("  opened in {open:.0} ms   last jump {seek:.0} ms   slowest jump {worst:.0} ms\n");
    t += &format!("  gaps in the sound: {}   bad packets: {}   decoding uses {load:.1}% of a core\n", info.gaps, FAULTS.load(Relaxed));
    t += &format!("  battery {:.2}%{}{}\n\n", info.battery, if info.charging != 0 { " (charging)" } else { "" }, if info.applet != 0 { "   APPLET MODE" } else { "" });
    if UPLOADING.load(Relaxed) {
        let [a, b, c, d] = info.ip;
        if info.ip == [0; 4] {
            t += "  UPLOAD ON, but there is no Wi-Fi.\n\n";
        } else {
            t += &format!("  UPLOAD ON:  http://{a}.{b}.{c}.{d}:8080    PIN {:06}\n", PIN.load(Relaxed));
            t += &format!("  {:.0} MB in, {speed:.1} MB/s   (the card alone: {:.1} MB/s)\n", got as f64 / 1e6, if got > 0 { card } else { 0.0 });
        }
    } else {
        t += "  upload is off\n\n";
    }
    t += "\n  Up/Down pick    A play this book    B pause    Left/Right 30 s    L/R chapter\n  Y upload on/off    X screen off (any button wakes it)    + quit\n";
    let n = t.len().min(room);
    core::slice::from_raw_parts_mut(out, n).copy_from_slice(&t.as_bytes()[..n]);
    n
}
