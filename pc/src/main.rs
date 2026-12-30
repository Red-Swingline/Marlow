//! Marlow on a PC: the same app in a window, for trying things out.
//! `marlow FOLDER` runs it. `marlow --tour FOLDER OUT` drives it through its
//! screens and saves pictures. Anything else goes to the tools.
use marlow_core::{draw, engine::*, feed::Feed, folder::DEEP, ui::*, web::Store, Host};
use sdl2::{audio::*, event::Event, keyboard::Scancode as K, mouse::MouseButton, pixels::PixelFormatEnum, render::*, sys};
use std::{
    io::Write,
    path::PathBuf,
    sync::{atomic::Ordering::Relaxed, Arc},
    time::{Duration, Instant},
};
mod drill;
mod tools;
use tools::{Disk, Folder, Tcp};

struct Pc {
    books: PathBuf,
    own: PathBuf,
    start: Instant,
    /// How many times faster than real its clock goes, for the random presses.
    pace: u64,
    /// Books opened, own files read, and their bytes: for `marlow shelf`.
    count: [std::sync::atomic::AtomicU64; 3],
}
impl Pc {
    fn new(books: PathBuf, own: PathBuf) -> Pc {
        Pc { books, own, start: Instant::now(), pace: 1, count: Default::default() }
    }
}
impl Host for Pc {
    type File = Disk;
    fn list(&self, folder: &str) -> Vec<String> {
        let (mut out, mut left) = (vec![], vec![(String::new(), 0)]);
        while let Some((dir, deep)) = left.pop() {
            for e in std::fs::read_dir(self.books.join(format!("{folder}{dir}"))).into_iter().flatten().flatten() {
                let Some(n) = e.file_name().into_string().ok().filter(|n| !n.starts_with('.')) else { continue };
                if !e.path().is_dir() {
                    out.push(format!("{dir}{n}"));
                } else if deep < DEEP {
                    left.push((format!("{dir}{n}/"), deep + 1));
                }
            }
        }
        out
    }
    fn size(&self, name: &str) -> Option<u64> {
        std::fs::metadata(self.books.join(name)).ok().map(|m| m.len())
    }
    fn add(&self, name: &str, data: &[u8]) -> bool {
        std::fs::OpenOptions::new().append(true).create(true).open(self.books.join(name)).and_then(|mut f| f.write_all(data)).is_ok()
    }
    fn rename_book(&self, from: &str, to: &str) -> bool {
        std::fs::rename(self.books.join(from), self.books.join(to)).is_ok()
    }
    fn open(&self, name: &str) -> Option<Disk> {
        self.count[0].fetch_add(1, Relaxed);
        Disk::open(&self.books, name)
    }
    fn load(&self, key: &str) -> Option<Vec<u8>> {
        let b = std::fs::read(self.own.join(key)).ok()?;
        self.count[1].fetch_add(1, Relaxed);
        self.count[2].fetch_add(b.len() as u64, Relaxed);
        // Pretends to be an SD card of so many MB a second.
        if let Some(mb) = std::env::var("MARLOW_SLOW").ok().and_then(|x| x.parse::<f64>().ok()) {
            std::thread::sleep(Duration::from_secs_f64(0.004 + b.len() as f64 / 1e6 / mb));
        }
        Some(b)
    }
    fn save(&self, key: &str, b: &[u8]) -> bool {
        let side = self.own.join(format!("{key}.new"));
        std::fs::write(&side, b).and_then(|_| std::fs::rename(side, self.own.join(key))).is_ok()
    }
    fn delete_book(&self, name: &str) -> bool {
        let p = self.books.join(name);
        if name.ends_with('/') { std::fs::remove_dir(p).is_ok() } else { std::fs::remove_file(p).is_ok() }
    }
    fn delete_own(&self, key: &str) {
        let _ = std::fs::remove_file(self.own.join(key));
    }
    fn micros(&self) -> u64 {
        self.start.elapsed().as_micros() as u64 * self.pace + 1_000_000
    }
    fn random(&self) -> u64 {
        use std::hash::{BuildHasher, Hasher};
        std::collections::hash_map::RandomState::new().build_hasher().finish()
    }
    fn fetch(&self, url: &str, max: usize) -> Result<Vec<u8>, String> {
        if std::env::var_os("MARLOW_OFFLINE").is_some() {
            return Err("offline".into());
        }
        let o = std::process::Command::new("curl")
            .args(["-sfL", "--proto", "=https", "--proto-redir", "=https", "-m", "20", "--max-filesize", &max.to_string(), "--", url]).output().map_err(|e| e.to_string())?;
        if o.status.success() { Ok(o.stdout) } else { Err(format!("curl {}", o.status)) }
    }
    fn rest(&self) {
        std::thread::sleep(Duration::from_millis(50));
    }
    fn settings(&self) -> Option<Vec<u8>> {
        Some(std::fs::read(self.own.join("system_settings.ini")).unwrap_or_default())
    }
    fn language(&self) -> String {
        std::env::var("MARLOW_LANG").unwrap_or_default()
    }
    fn save_settings(&self, b: &[u8]) -> bool {
        std::fs::write(self.own.join("system_settings.ini"), b).is_ok()
    }
}

struct Web(std::net::TcpListener);
impl Net for Web {
    type Conn = Tcp;
    fn next(&mut self) -> Option<Tcp> {
        let Ok((c, _)) = self.0.accept() else {
            std::thread::sleep(Duration::from_millis(30));
            return None;
        };
        let _ = c.set_nonblocking(false);
        let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
        Some(Tcp(c))
    }
}

struct Sound {
    s: Arc<Shared>,
    deck: Deck,
}
impl AudioCallback for Sound {
    type Channel = i16;
    fn callback(&mut self, out: &mut [i16]) {
        self.deck.fill(&self.s, out);
    }
}

fn threads(s: &Arc<Shared>, host: &Arc<Pc>) -> Vec<std::thread::JoinHandle<()>> {
    let go = |mut f: Box<dyn FnMut(&Shared, &Pc) + Send>| {
        let (s, h) = (s.clone(), host.clone());
        std::thread::spawn(move || while !s.quit.load(Relaxed) { f(&s, &h) })
    };
    vec![
        go(Box::new(|s, h| if !librarian(s, h) { h.rest() })),
        go(Box::new({
            let mut f = Feed::default();
            move |s, h| if !f.step(s, h) { h.rest() }
        })),
        go(Box::new(|s, h| if !finder(s, h) { h.rest() })),
        go(Box::new(|s, h| {
            h.rest();
            if s.web_on.load(Relaxed) {
                if let Ok(l) = std::net::TcpListener::bind("0.0.0.0:18735") {
                    let _ = l.set_nonblocking(true);
                    let host = Arc::new(Pc::new(h.books.clone(), h.own.clone()));
                    serve(s, h, &mut Web(l), || Box::new(Folder(host.clone())) as Box<dyn Store>);
                }
            }
        })),
    ]
}

/// Hands the picture to SDL the way the Switch shell does.
struct Show<'a> {
    canvas: Canvas<sdl2::video::Window>,
    make: &'a TextureCreator<sdl2::video::WindowContext>,
    textures: Vec<Option<Texture<'a>>>,
}
impl Show<'_> {
    fn load(&mut self, c: &draw::Canvas) {
        for p in &c.patches {
            let i = p.texture as usize;
            if self.textures[i].is_none() {
                let side = if i == 1 { draw::SHEET as u32 } else { p.w };
                let mut t = self.make.create_texture_static(PixelFormatEnum::RGBA32, side, side).unwrap();
                t.set_blend_mode(BlendMode::BLEND);
                t.set_scale_mode(ScaleMode::Linear);
                t.update(None, &vec![0; (side * side * 4) as usize], side as usize * 4).unwrap();
                self.textures[i] = Some(t);
            }
            let r = sdl2::rect::Rect::new(p.x as i32, p.y as i32, p.w, p.h);
            self.textures[i].as_mut().unwrap().update(r, &p.rgba, p.w as usize * 4).unwrap();
        }
    }
    fn draw(&mut self, c: &draw::Canvas) {
        self.canvas.set_draw_color((0, 0, 0));
        self.canvas.clear();
        self.canvas.set_blend_mode(BlendMode::BLEND);
        for b in &c.batches {
            let t = self.textures.get(b.texture as usize).and_then(|t| t.as_ref()).map_or(std::ptr::null_mut(), |t| t.raw());
            if b.texture != 0 && t.is_null() {
                continue;
            }
            // SAFETY: our vertex has SDL_Vertex's layout, and every index is in range.
            unsafe {
                sys::SDL_RenderGeometry(self.canvas.raw(), t, c.vertices.as_ptr().cast(), c.vertices.len() as i32, c.indices[b.first as usize..].as_ptr(), b.count as i32);
            }
        }
    }
    fn shot(&mut self, path: &std::path::Path) {
        let (w, h) = self.canvas.output_size().unwrap();
        let px = self.canvas.read_pixels(None, PixelFormatEnum::RGB24).unwrap();
        let mut f = std::fs::File::create(path).unwrap();
        write!(f, "P6 {w} {h} 255\n").unwrap();
        f.write_all(&px).unwrap();
    }
}

const KEYS: [(K, u32); 20] = [
    (K::Return, A), (K::Space, A), (K::Escape, B), (K::Backspace, B), (K::X, X), (K::Y, Y), (K::Z, Y), (K::PageUp, L), (K::PageDown, R),
    (K::Minus, ZL), (K::Equals, ZR), (K::Q, PLUS), (K::C, MINUS), (K::Left, LEFT), (K::Right, RIGHT), (K::Up, UP), (K::Down, DOWN),
    (K::B, B), (K::L, L), (K::R, R),
];

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() == 2 && a[0] == "shelf" {
        let own = PathBuf::from(std::env::var_os("MARLOW_HOME").expect("MARLOW_HOME says where to keep the cards"));
        std::fs::create_dir_all(&own).unwrap();
        return drill::shelf(&Pc { books: PathBuf::from(&a[1]), own, start: Instant::now(), pace: 1, count: Default::default() });
    }
    if let Some(seed) = match &a[..] { [c, _] if c == "drill" || c == "parts" => Some(0), [c, _, n] if c == "monkey" => n.parse().ok(), _ => None } {
        let own = std::env::temp_dir().join(format!("marlow-drill-{}", std::process::id()));
        std::fs::create_dir_all(&own).unwrap();
        let host = Pc { books: PathBuf::from(&a[1]), own: own.clone(), start: Instant::now(), pace: 1, count: Default::default() };
        if a[0] == "drill" { drill::drill(&host) } else if a[0] == "parts" { drill::parts(&host) } else { drill::monkey(&host, seed) }
        std::fs::remove_dir_all(own).unwrap();
        return;
    }
    let tour = (a.first().is_some_and(|x| x == "--tour") && a.len() == 3).then(|| {
        a.remove(0);
        PathBuf::from(a.pop().unwrap())
    });
    if a.len() != 1 || !std::path::Path::new(&a[0]).is_dir() {
        return tools::run(a);
    }
    let books = PathBuf::from(&a[0]);
    let own = std::env::var_os("MARLOW_HOME").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share/marlow")
    });
    std::fs::create_dir_all(&own).unwrap();
    let host = Arc::new(Pc { books, own, start: Instant::now(), pace: 1, count: Default::default() });
    let s = Arc::new(Shared::new());

    let sdl = sdl2::init().unwrap();
    sdl2::hint::set("SDL_RENDER_SCALE_QUALITY", "linear");
    let video = sdl.video().unwrap();
    let size = if tour.is_some() { (1920, 1080) } else { (1280, 720) };
    let w = video.window("Marlow", size.0, size.1).position_centered().resizable().build().unwrap();
    let mut canvas = w.into_canvas().present_vsync().build().unwrap();
    canvas.set_logical_size(1280, 720).unwrap();
    let make = canvas.texture_creator();
    let mut show = Show { canvas, make: &make, textures: (0..32).map(|_| None).collect() };
    let spec = AudioSpecDesired { freq: Some(48_000), channels: Some(2), samples: Some(2048) };
    let audio = sdl.audio().and_then(|x| x.open_playback(None, &spec, |_| Sound { s: s.clone(), deck: Deck::default() }));
    if let Ok(d) = &audio {
        d.resume();
    }
    let hands = threads(&s, &host);
    let mut app = App::new(&*host, &s);
    if let Some(out) = tour {
        crate::tour(&mut app, &s, &host, &mut show, &out);
    } else {
        let mut events = sdl.event_pump().unwrap();
        let mut touch = None;
        while !app.quit {
            for e in events.poll_iter() {
                match e {
                    Event::Quit { .. } => app.quit = true,
                    Event::MouseButtonDown { mouse_btn: MouseButton::Left, x, y, .. } => touch = Some((x as f32, y as f32)),
                    Event::MouseMotion { x, y, .. } if touch.is_some() => touch = Some((x as f32, y as f32)),
                    Event::MouseButtonUp { .. } => touch = None,
                    _ => {}
                }
            }
            let k = events.keyboard_state();
            let held = KEYS.iter().filter(|x| k.is_scancode_pressed(x.0)).fold(0, |h, x| h | x.1);
            app.frame(&s, &*host, &Input { held, touch, battery: -1.0, charging: false, ip: [127, 0, 0, 1], ..Default::default() });
            if let Some((title, was)) = app.ask.take() {
                let o = std::process::Command::new("zenity").args(["--entry", "--title", &title, "--text", &title, "--entry-text", &was]).output();
                app.typed(&s, o.ok().filter(|o| o.status.success()).and_then(|o| String::from_utf8(o.stdout).ok()));
            }
            show.load(&app.canvas);
            if app.dark {
                show.canvas.set_draw_color((0, 0, 0));
                show.canvas.clear();
            } else {
                show.draw(&app.canvas);
            }
            show.canvas.present();
        }
    }
    s.quit.store(true, Relaxed);
    drop(audio);
    app.close(&s, &*host);
    for h in hands {
        let _ = h.join();
    }
    save_list(&s, &*host);
}

fn tour(app: &mut App, s: &Shared, host: &Pc, show: &mut Show, out: &std::path::Path) {
    std::fs::create_dir_all(out).unwrap();
    icon(&mut app.canvas);
    show.load(&app.canvas);
    show.draw(&app.canvas);
    show.shot(&out.join("icon.ppm"));
    let list: &[(u32, u32, &str)] = &[
        (0, 1, "loading"), (0, 500, "library"), (RIGHT, 40, "library-next"), (X, 60, "details"), (X, 20, "delete"), (RIGHT, 20, "delete-yes"), (B, 5, ""), (DOWN, 20, "details-down"), (Y, 260, "find"), (B, 10, ""), (B, 10, ""),
        (LEFT, 10, ""), (A, 60, "player-start"), (R, 30, ""), (R, 30, ""), (R, 30, ""), (R, 30, ""), (ZR, 30, ""), (ZR, 30, ""), (Y, 90, "player"),
        (MINUS, 40, "chapters"), (B, 20, ""), (A, 60, "paused"), (B, 60, "library-after"), (Y, 60, "add"), (B, 20, ""),
        (B, 60, ""), (0, 6, "drag"), (0, 6, "drag-slow"), (0, 30, "back"), (0, 70, "headset"), (B, 20, ""), (UP, 20, "options"), (DOWN, 5, ""), (RIGHT, 5, ""), (RIGHT, 20, "options-night"), (DOWN, 5, ""), (DOWN, 5, ""), (DOWN, 5, ""), (DOWN, 5, ""), (DOWN, 20, "options-language"), (B, 10, ""), (DOWN, 5, ""), (0, 1800, ""), (DOWN, 60, "bookmarked"), (MINUS, 10, ""), (R, 20, "bookmarks"), (B, 5, ""), (0, 160, "ended"), (0, 420, "ended-soon"), (DOWN, 10, "ended-stopped"), (B, 60, ""),
        (R, 90, "by-title"), (ZR, 20, "by-title-skip"), (R, 90, "by-author"), (ZR, 90, "by-author-next"), (R, 90, "by-series"), (0, 90, "search"), (0, 40, "search-none"),
    ];
    for (held, frames, name) in list {
        match *name { "ended" => { s.play.store(true, Relaxed); s.go(s.now().map_or(0, |n| n.length - 1000)) } "search" => app.typed(s, Some("winter".into())), "search-none" => app.typed(s, Some("xylophone".into())), _ => {} }
        for i in 0..*frames {
            let held = if i < 2 { *held } else { 0 };
            let touch = match *name { "drag" => Some((560.0 + 20.0 * i as f32, 556.0)), "drag-slow" => Some((660.0 + 40.0 * i as f32, 420.0)), _ => None };
            app.frame(s, host, &Input { held, touch, battery: 71.0, charging: false, ip: [192, 168, 1, 23], clock: Some(21 * 60 + 41), headset: Some(false), phones: *name == "headset" });
            show.load(&app.canvas);
            if i + 1 == *frames && !name.is_empty() {
                show.draw(&app.canvas);
                show.shot(&out.join(format!("{name}.ppm")));
            }
            std::thread::sleep(Duration::from_millis(12));
        }
    }
}

/// The icon: a road at night, leading to a house with its lights on. The left
/// 720 by 720 of the picture.
fn icon(c: &mut draw::Canvas) {
    use draw::{alpha, rgb};
    let (lamp, ink) = (rgb(0xffc35a), rgb(0xe6ebf8));
    c.begin();
    c.shade(0.0, 0.0, 720.0, 440.0, [rgb(0x0a1026), rgb(0x0a1026), rgb(0x2b3a78), rgb(0x2b3a78)]);
    for (x, y, r) in [(90.0, 90.0, 5.0), (210.0, 170.0, 3.5), (150.0, 290.0, 3.0), (610.0, 80.0, 5.0), (540.0, 190.0, 3.0), (660.0, 250.0, 3.5), (330.0, 60.0, 3.5)] {
        c.disc(x, y, r, alpha(ink, 0.8));
    }
    c.rect(0.0, 438.0, 720.0, 282.0, rgb(0x0c1229));
    c.shape(&[(330.0, 438.0), (390.0, 438.0), (640.0, 720.0), (80.0, 720.0)], rgb(0x2a3560));
    c.glow(360.0, 330.0, 330.0, alpha(lamp, 0.6));
    c.shape(&[(356.0, 470.0), (364.0, 470.0), (367.0, 505.0), (353.0, 505.0)], lamp);
    c.shape(&[(351.0, 530.0), (369.0, 530.0), (374.0, 585.0), (346.0, 585.0)], lamp);
    c.shape(&[(343.0, 622.0), (377.0, 622.0), (386.0, 720.0), (334.0, 720.0)], lamp);
    let wall = rgb(0x121a38);
    c.rect(425.0, 185.0, 34.0, 80.0, wall);
    c.shape(&[(200.0, 290.0), (360.0, 160.0), (520.0, 290.0)], rgb(0x1a2550));
    c.rect(232.0, 288.0, 256.0, 152.0, wall);
    c.rect(262.0, 318.0, 74.0, 66.0, lamp);
    c.rect(296.0, 318.0, 6.0, 66.0, wall);
    c.rect(384.0, 318.0, 68.0, 122.0, lamp);
}
