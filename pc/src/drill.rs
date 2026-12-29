//! `marlow drill FOLDER`: checks the sound thread's rules on a real book
//! without waiting for real time. `marlow monkey FOLDER SEED`: presses
//! everything at random.
use crate::Pc;
use marlow_core::{engine::*, ui::*, Host};
use std::sync::atomic::Ordering::Relaxed;

pub fn drill(host: &Pc) {
    let mut names: Vec<_> = host.list().into_iter().filter(|n| n.ends_with(".m4b") || n.ends_with(".mp3")).collect();
    names.sort();
    let lib = Shared::new();
    librarian(&lib, host); // makes the index some MP3s need
    for name in names {
        let s = Shared::new();
        let mut d: Deck<Pc> = Deck::default();
        let mut buf = vec![0i16; 4096];
        // Plays up to `most` seconds, or until it stops; returns seconds and the loudest sample of the last 0.2 s.
        let mut run = |s: &Shared, most: f64| {
            let (mut n, mut tail) = (0, std::collections::VecDeque::new());
            while (n as f64) < most * 48000.0 {
                d.fill(s, host, &mut buf);
                n += 2048;
                tail.push_back(buf.iter().map(|x| x.unsigned_abs()).max().unwrap());
                if tail.len() > 5 { tail.pop_front(); }
                if !s.play.load(Relaxed) { break }
            }
            (n as f64 / 48000.0, *tail.back().unwrap())
        };
        let secs = |s: &Shared, r: u32| s.at.load(Relaxed) as f64 / r as f64;
        s.open(&name, 0);
        s.play.store(true, Relaxed);
        run(&s, 10.0);
        let now = s.now().unwrap();
        let r = now.rate;
        let near = |got: f64, want: f64, by: f64, what: &str| assert!((got - want).abs() <= by, "{name}: {what}: {got} not {want}");
        near(secs(&s, r), 10.0, 0.1, "plays at 1x");
        s.speed.store(200, Relaxed);
        run(&s, 60.0);
        near(secs(&s, r), 130.0, 0.6, "plays at 2x");
        s.nudge(30); s.nudge(30); s.nudge(-30);
        run(&s, 0.05);
        near(secs(&s, r), 160.0, 0.8, "three quick skips add up");
        s.speed.store(100, Relaxed);
        s.sleep.store(30 * 48000, Relaxed);
        let (t, loud) = run(&s, 100.0);
        near(t, 30.0, 0.1, "sleep timer");
        assert!(loud < 1500 && s.slept.swap(false, Relaxed) && s.sleep.load(Relaxed) == NO_TIMER, "fades: {loud}");
        let c = now.chapters.len() / 2;
        s.go(now.chapter_end(c) - 20 * r as u64);
        s.speed.store(150, Relaxed);
        s.sleep.store(CHAPTER_END, Relaxed);
        s.play.store(true, Relaxed);
        let (t, _) = run(&s, 100.0);
        near(t, 20.0 / 1.5, 0.3, "end of chapter comes");
        near(secs(&s, r), now.chapter_end(c) as f64 / r as f64, 0.2, "stops at the next chapter");
        s.speed.store(100, Relaxed);
        s.go(now.length - 10 * r as u64);
        s.play.store(true, Relaxed);
        let (t, _) = run(&s, 30.0);
        near(t, 10.0, 1.2, "the end comes");
        assert!(s.ended.load(Relaxed) && s.at.load(Relaxed) == now.length);
        s.nudge(-60);
        s.play.store(true, Relaxed);
        run(&s, 1.0);
        assert!(!s.ended.load(Relaxed));
        let open = || std::fs::read_dir("/proc/self/fd").unwrap().flatten().filter_map(|f| std::fs::read_link(f.path()).ok()).filter(|p| p.ends_with(&name)).count();
        assert!(open() == 1);
        s.erase("not a book.m4b", true);
        run(&s, 0.01);
        assert!(open() == 0 && s.now().is_none(), "still open");
        println!("  ok {name}");
    }
}

pub fn monkey(real: &Pc, seed: u64) {
    // It deletes books too, so it only ever sees links in a folder of its own.
    let host = &Pc { books: real.own.join("links"), own: real.own.clone(), start: real.start };
    std::fs::create_dir_all(&host.books).unwrap();
    let from = std::fs::canonicalize(&real.books).unwrap();
    let link = || for n in std::fs::read_dir(&from).unwrap().flatten() {
        let _ = std::os::unix::fs::symlink(n.path(), host.books.join(n.file_name()));
    };
    let before = std::fs::read_dir(&from).unwrap().count();
    link();
    let mut deleted = 0;
    let s = Shared::new();
    let mut app = App::new(host, &s);
    let mut d: Deck<Pc> = Deck::default();
    let mut buf = vec![0i16; 4096];
    let mut r = seed.wrapping_mul(0x9e3779b97f4a7c15) | 1;
    let mut rnd = |n: u64| { r ^= r << 13; r ^= r >> 7; r ^= r << 17; (r >> 20) % n };
    let start = std::time::Instant::now();
    let (mut frames, mut seen, mut touch) = (0u64, std::collections::HashMap::new(), None);
    let mut held = 0;
    while start.elapsed().as_secs() < 25 {
        held = match rnd(5) { 0 | 1 => 1 << rnd(14), 2 => held, _ => 0 };
        if held & PLUS != 0 { held = 0 }
        touch = match (touch, rnd(8)) {
            (_, 0) => Some((rnd(1280) as f32, rnd(720) as f32)),
            (Some((x, y)), 1..=5) => Some((x + rnd(60) as f32 - 30.0, y + rnd(60) as f32 - 30.0)),
            _ => None,
        };
        let i = Input { held, touch, battery: rnd(102) as f32 - 1.0, charging: rnd(2) == 0, ip: if rnd(9) == 0 { [0; 4] } else { [255, 255, 255, 255] } };
        app.frame(&s, host, &i);
        if let Some((_, w)) = app.ask.take() {
            app.typed(&s, [None, Some(String::new()), Some("日本語 “x” 🎧".into()), Some(w + &"long ".repeat(40))][rnd(4) as usize].clone());
        }
        d.fill(&s, host, &mut buf);
        if rnd(3) == 0 { librarian(&s, host); }
        if rnd(20) == 0 { finder(&s, host); }
        if s.erased.lock().is_some_and(|gone| gone) { deleted += 1 }
        if rnd(3000) == 0 { link(); s.look_again.store(true, Relaxed) }
        if rnd(500) == 0 { s.look_again.store(true, Relaxed) }
        let c = &app.canvas;
        assert!(c.indices.iter().all(|i| (*i as usize) < c.vertices.len()));
        assert!(c.batches.iter().all(|b| b.texture < 26 && (b.first + b.count) as usize <= c.indices.len()));
        assert!(c.vertices.iter().all(|v| v.x.is_finite() && v.y.is_finite() && v.x.abs() < 1e5 && v.y.abs() < 1e5));
        *seen.entry(format!("{:?}", app.screen)).or_insert(0) += 1;
        frames += 1;
    }
    app.close(&s, host);
    assert_eq!(std::fs::read_dir(&from).unwrap().count(), before, "a real file is gone");
    let b = host.load("places.txt").unwrap();
    assert!(marlow_core::shelf::read_places(&b).is_some());
    println!("  seed {seed}: {frames} frames, {deleted} links deleted, no trouble; {seen:?}");
}
