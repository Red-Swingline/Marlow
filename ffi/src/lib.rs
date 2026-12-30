//! Marlow on the Switch. main.c sets the hardware up and calls in here.
#![no_std]
extern crate alloc;

use alloc::{boxed::Box, ffi::CString, format, string::String, vec, vec::Vec};
use core::alloc::{GlobalAlloc, Layout};
use core::ffi::{c_char, c_int, c_void, CStr};
use core::sync::atomic::Ordering::Relaxed;
use marlow_core::{
    draw::{Batch, Vertex},
    engine::*,
    feed::Feed,
    folder::DEEP,
    shelf,
    ui::{App, Input},
    web::{Conn, Store},
    Host, Source,
};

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
    fn hw_open(path: *const c_char, how: c_int) -> c_int;
    fn hw_size(path: *const c_char) -> i64;
    /// Whether there is such a folder, after making it if asked to.
    fn hw_folder(path: *const c_char, make: c_int) -> c_int;
    fn hw_free() -> u64;
    fn hw_list(path: *const c_char, each: extern "C" fn(*mut c_void, *const c_char, bool), to: *mut c_void);
    fn rmdir(path: *const c_char) -> c_int;
    fn hw_micros() -> u64;
    fn hw_random() -> u64;
    fn hw_rest(ms: c_int);
    fn hw_nap();
    fn hw_listen() -> c_int;
    fn hw_accept(fd: c_int) -> c_int;
    fn hw_ready(fds: *const c_int, n: c_int, ms: c_int) -> u32;
    fn hw_fetch(url: *const c_char, buf: *mut u8, max: usize, why: *mut u8, why_max: usize) -> isize;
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

const BOOKS: &str = "sdmc:/audiobooks/";
const SETTINGS: &CStr = c"sdmc:/atmosphere/config/system_settings.ini";
const OWN: &str = "sdmc:/switch/marlow/";
const READ: c_int = 0;
const ADD: c_int = 1;
const NEW: c_int = 2;

fn path(folder: &str, name: &str) -> CString {
    CString::new(format!("{folder}{name}")).unwrap_or_default()
}

pub struct File(c_int);
impl File {
    fn open(p: &CStr, how: c_int) -> Option<File> {
        // SAFETY: a valid path; the number is checked.
        let fd = unsafe { hw_open(p.as_ptr(), how) };
        (fd >= 0).then_some(File(fd))
    }
    fn put(&self, mut b: &[u8]) -> bool {
        while !b.is_empty() {
            let n = unsafe { write(self.0, b.as_ptr(), b.len()) };
            if n <= 0 {
                return false;
            }
            b = &b[n as usize..];
        }
        true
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
    fn other(&self, name: &str) -> Option<File> {
        File::open(&path(BOOKS, name), READ)
    }
}

struct Switch;
impl Host for Switch {
    type File = File;
    fn list(&self, folder: &str) -> Vec<String> {
        type Found = Vec<(String, bool)>;
        extern "C" fn each(to: *mut c_void, name: *const c_char, folder: bool) {
            // SAFETY: `to` is the Vec below, and C passes a valid string.
            let (v, s) = unsafe { (&mut *to.cast::<Found>(), CStr::from_ptr(name)) };
            v.extend(s.to_str().ok().filter(|s| !s.starts_with('.')).map(|s| (s.into(), folder)));
        }
        let (mut out, mut left) = (vec![], vec![(String::new(), 0)]);
        while let Some((dir, deep)) = left.pop() {
            let mut v: Found = vec![];
            unsafe { hw_list(path(BOOKS, &format!("{folder}{dir}")).as_ptr(), each, (&mut v as *mut Found).cast()) };
            for (n, is_folder) in v {
                if !is_folder {
                    out.push(format!("{dir}{n}"));
                } else if deep < DEEP {
                    left.push((format!("{dir}{n}/"), deep + 1));
                }
            }
        }
        out
    }
    fn size(&self, name: &str) -> Option<u64> {
        u64::try_from(unsafe { hw_size(path(BOOKS, name).as_ptr()) }).ok()
    }
    fn add(&self, name: &str, data: &[u8]) -> bool {
        File::open(&path(BOOKS, name), ADD).is_some_and(|f| f.put(data))
    }
    fn rename_book(&self, from: &str, to: &str) -> bool {
        // SAFETY: valid paths.
        unsafe { rename(path(BOOKS, from).as_ptr(), path(BOOKS, to).as_ptr()) == 0 }
    }
    fn open(&self, name: &str) -> Option<File> {
        File::open(&path(BOOKS, name), READ)
    }
    fn load(&self, key: &str) -> Option<Vec<u8>> {
        // If power was lost between the two last steps of `save`, the new
        // file is complete and the old one is gone.
        let mut f = File::open(&path(OWN, key), READ).or_else(|| File::open(&path(OWN, &format!("{key}.new")), READ))?;
        let mut b = vec![0; f.len().min(16 << 20) as usize];
        f.read_at(0, &mut b).then_some(b)
    }
    fn save(&self, key: &str, b: &[u8]) -> bool {
        let (side, own) = (path(OWN, &format!("{key}.new")), path(OWN, key));
        let ok = File::open(&side, NEW).is_some_and(|f| f.put(b));
        // The SD card's rename won't replace a file.
        ok && unsafe {
            remove(own.as_ptr());
            rename(side.as_ptr(), own.as_ptr()) == 0
        }
    }
    fn delete_book(&self, name: &str) -> bool {
        let p = path(BOOKS, name.trim_end_matches('/'));
        // SAFETY: a valid path.
        unsafe { if name.ends_with('/') { rmdir(p.as_ptr()) == 0 } else { remove(p.as_ptr()) == 0 } }
    }
    fn delete_own(&self, key: &str) {
        unsafe { remove(path(OWN, key).as_ptr()) };
    }
    fn micros(&self) -> u64 {
        unsafe { hw_micros() }
    }
    fn random(&self) -> u64 {
        unsafe { hw_random() }
    }
    fn fetch(&self, url: &str, max: usize) -> Result<Vec<u8>, String> {
        let url = CString::new(url).map_err(|_| "bad address")?;
        let mut why = [0u8; 256];
        let mut b = vec![0; max];
        let n = unsafe { hw_fetch(url.as_ptr(), b.as_mut_ptr(), max, why.as_mut_ptr(), why.len()) };
        let Ok(n) = usize::try_from(n) else {
            return Err(CStr::from_bytes_until_nul(&why).map(|w| w.to_string_lossy().into_owned()).unwrap_or_default());
        };
        b.truncate(n);
        b.shrink_to_fit();
        Ok(b)
    }
    fn rest(&self) {
        unsafe { hw_rest(50) }
    }
    fn settings(&self) -> Option<Vec<u8>> {
        // Not there, or not to be read, are different things.
        unsafe {
            if hw_folder(c"sdmc:/atmosphere".as_ptr(), 0) == 0 {
                return None;
            }
            if hw_size(SETTINGS.as_ptr()) < 0 {
                return Some(vec![]);
            }
        }
        let mut f = File::open(SETTINGS, READ)?;
        let mut b = vec![0; f.len().min(1 << 20) as usize];
        f.read_at(0, &mut b).then_some(b)
    }
    fn save_settings(&self, b: &[u8]) -> bool {
        let side = c"sdmc:/atmosphere/config/system_settings.ini.new";
        unsafe { hw_folder(c"sdmc:/atmosphere/config".as_ptr(), 1) };
        let ok = File::open(side, NEW).is_some_and(|f| f.put(b));
        ok && unsafe {
            remove(SETTINGS.as_ptr());
            rename(side.as_ptr(), SETTINGS.as_ptr()) == 0
        }
    }
}

struct Card;
impl Store for Card {
    fn size(&mut self, name: &str) -> Option<u64> {
        u64::try_from(unsafe { hw_size(path(BOOKS, name).as_ptr()) }).ok()
    }
    fn free(&mut self) -> u64 {
        unsafe { hw_free() }
    }
    fn append(&mut self, name: &str, data: &[u8]) -> bool {
        File::open(&path(BOOKS, name), ADD).is_some_and(|f| f.put(data))
    }
    fn finish(&mut self, part: &str, name: &str) -> Result<(), &'static str> {
        shelf::accept(&Switch, part, name)
    }
}

struct Line(c_int);
impl Conn for Line {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        unsafe { recv(self.0, buf.as_mut_ptr(), buf.len(), 0) }.max(0) as usize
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
impl Drop for Line {
    fn drop(&mut self) {
        unsafe { close(self.0) };
    }
}
/// The listener, then browsers that have connected but not asked yet.
struct Web(Vec<c_int>);
impl Net for Web {
    type Conn = Line;
    fn next(&mut self) -> Option<Line> {
        let ready = unsafe { hw_ready(self.0.as_ptr(), self.0.len() as c_int, 100) };
        if ready & 1 != 0 {
            let c = unsafe { hw_accept(self.0[0]) };
            if c >= 0 {
                if self.0.len() > 8 {
                    drop(Line(self.0.remove(1)));
                }
                self.0.push(c);
                return None; // its place in `ready` is not known yet
            }
        }
        let i = (1..self.0.len()).find(|i| ready >> i & 1 != 0)?;
        Some(Line(self.0.remove(i)))
    }
}
impl Drop for Web {
    fn drop(&mut self) {
        for f in self.0.drain(..) {
            drop(Line(f));
        }
    }
}

pub struct Marlow {
    shared: Shared,
    app: App,
    deck: Deck,
    title: CString,
    words: CString,
    /// For the battery log.
    book: CString,
    patches: Vec<PatchView>,
}

#[repr(C)]
pub struct InputView {
    held: u32,
    touching: u32,
    x: f32,
    y: f32,
    battery: f32,
    charging: u32,
    ip: [u8; 4],
    /// Minutes after midnight, or below 0.
    clock: i32,
    /// Headphone buttons: 0 off, 1 on, below 0 if the system can't say.
    headset: i32,
    phones: u32,
}
#[repr(C)]
pub struct PatchView {
    texture: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    rgba: *const u8,
}
#[repr(C)]
pub struct View {
    vertices: *const Vertex,
    vertex_count: u32,
    indices: *const i32,
    batches: *const Batch,
    batch_count: u32,
    patches: *const PatchView,
    patch_count: u32,
    dark: u32,
    quit: u32,
    calm: u32,
    busy: u32,
    ask_title: *const c_char,
    ask_words: *const c_char,
    // For the battery log.
    book: *const c_char,
    at: u32,
    playing: u32,
}

// The main thread uses `app`, `title`, `words` and `patches`; the sound thread
// uses `deck`; everyone uses `shared`. Each function below only makes
// references to its own fields, so no two threads hold the same one.

#[no_mangle]
pub extern "C" fn marlow_new() -> *mut Marlow {
    NAP.call_once(|| || unsafe { hw_nap() });
    let shared = Shared::new();
    let app = App::new(&Switch, &shared);
    Box::into_raw(Box::new(Marlow { shared, app, deck: Deck::default(), title: CString::default(), words: CString::default(), book: CString::default(), patches: vec![] }))
}

/// Adds one of the system's fonts, for letters ours don't have.
/// # Safety
/// `font` holds `len` bytes that stay valid until the program ends; called
/// before the first frame.
#[no_mangle]
pub unsafe extern "C" fn marlow_font(m: *mut Marlow, font: *const u8, len: usize) {
    let b: &'static [u8] = core::slice::from_raw_parts(font, len);
    if let Ok(f) = ab_glyph::FontRef::try_from_slice(b) {
        (*m).app.canvas.others.push(f);
    }
}

/// # Safety
/// Main thread only; `out` stays valid until the next call.
#[no_mangle]
pub unsafe extern "C" fn marlow_frame(m: *mut Marlow, i: &InputView, out: &mut View) {
    let (shared, app) = (&(*m).shared, &mut (*m).app);
    let input = Input {
        held: i.held,
        touch: (i.touching != 0).then_some((i.x, i.y)),
        battery: i.battery,
        charging: i.charging != 0,
        ip: i.ip,
        clock: u32::try_from(i.clock).ok(),
        headset: (i.headset >= 0).then_some(i.headset > 0),
        phones: i.phones != 0,
    };
    app.frame(shared, &Switch, &input);
    let ask = app.ask.take().map(|(t, w)| {
        (*m).title = CString::new(t).unwrap_or_default();
        (*m).words = CString::new(w).unwrap_or_default();
    });
    let mut at = 0;
    if let Some(now) = shared.now() {
        at = (shared.at.load(Relaxed) / now.rate.max(1) as u64) as u32;
        if (*m).book.to_bytes() != now.name.as_bytes() {
            (*m).book = CString::new(&now.name[..]).unwrap_or_default();
        }
    }
    let c = &app.canvas;
    let patches = &mut (*m).patches;
    patches.clear();
    patches.extend(c.patches.iter().map(|p| PatchView { texture: p.texture, x: p.x, y: p.y, w: p.w, h: p.h, rgba: p.rgba.as_ptr() }));
    *out = View {
        vertices: c.vertices.as_ptr(),
        vertex_count: c.vertices.len() as u32,
        indices: c.indices.as_ptr(),
        batches: c.batches.as_ptr(),
        batch_count: c.batches.len() as u32,
        patches: patches.as_ptr(),
        patch_count: patches.len() as u32,
        dark: app.dark as u32,
        quit: app.quit as u32,
        calm: app.calm() as u32,
        busy: app.busy(shared) as u32,
        ask_title: if ask.is_some() { (*m).title.as_ptr() } else { core::ptr::null() },
        ask_words: (*m).words.as_ptr(),
        book: (*m).book.as_ptr(),
        at,
        playing: shared.play.load(Relaxed) as u32,
    };
}

/// What was typed, or null.
/// # Safety
/// Main thread only; `words` is null or a valid string.
#[no_mangle]
pub unsafe extern "C" fn marlow_typed(m: *mut Marlow, words: *const c_char) {
    let w = (!words.is_null()).then(|| CStr::from_ptr(words).to_string_lossy().into_owned());
    (*m).app.typed(&(*m).shared, w);
}

/// # Safety
/// Main thread only; `list` holds `n` pairs.
#[no_mangle]
pub unsafe extern "C" fn marlow_headset(m: *mut Marlow, list: *const [u64; 2], n: usize) {
    (*m).app.headset(&(*m).shared, core::slice::from_raw_parts(list, n));
}

/// # Safety
/// Main thread only.
#[no_mangle]
pub unsafe extern "C" fn marlow_wake(m: *mut Marlow) {
    (*m).app.dark = false;
}

/// # Safety
/// Sound thread only; `out` holds `frames * 2` samples.
#[no_mangle]
pub unsafe extern "C" fn marlow_sound(m: *mut Marlow, out: *mut i16, frames: usize) {
    (*m).deck.fill(&(*m).shared, core::slice::from_raw_parts_mut(out, frames * 2));
}

/// For the battery log: times the sound had to wait, and the least that was
/// ready since the last call, in ms.
/// # Safety
/// Any thread.
#[no_mangle]
pub unsafe extern "C" fn marlow_dry(m: *mut Marlow, least: &mut u32) -> u32 {
    *least = (*m).shared.least.swap(u32::MAX, Relaxed);
    (*m).shared.dry.load(Relaxed)
}

/// The other threads: 0 the librarian, 1 the finder, 2 uploads, 3 the feeder.
/// # Safety
/// `m` must outlive the thread.
#[no_mangle]
pub unsafe extern "C" fn marlow_work(m: *mut Marlow, which: u32) {
    let s = &(*m).shared;
    let mut feed = Feed::default();
    while !s.quit.load(Relaxed) {
        let more = match which {
            0 => librarian(s, &Switch),
            1 => finder(s, &Switch),
            3 => feed.step(s, &Switch),
            _ => {
                if s.web_on.load(Relaxed) {
                    let l = hw_listen();
                    if l >= 0 {
                        serve(s, &Switch, &mut Web(vec![l]), || Box::new(Card) as Box<dyn Store>);
                    }
                }
                false
            }
        };
        if !more {
            hw_rest(if which == 3 { 20 } else { 50 });
        }
    }
    if which == 0 {
        save_list(s, &Switch);
    }
}

/// Tells every thread to finish.
/// # Safety
/// `m` is valid.
#[no_mangle]
pub unsafe extern "C" fn marlow_stop(m: *mut Marlow) {
    (*m).shared.quit.store(true, Relaxed);
}
/// Saves where you are. The threads must have finished.
/// # Safety
/// `m` is valid; main thread only.
#[no_mangle]
pub unsafe extern "C" fn marlow_close(m: *mut Marlow) {
    (*m).app.close(&(*m).shared, &Switch);
}
