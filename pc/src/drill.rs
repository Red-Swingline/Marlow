//! `marlow drill FOLDER`: checks the sound thread's rules on a real book
//! without waiting for real time. `marlow monkey FOLDER SEED`: presses
//! everything at random.
use crate::Pc;
use marlow_core::{folder, engine::*, feed::{Feed, FULL}, player::Player, shelf, ui::*, Host};
use std::sync::atomic::Ordering::Relaxed;

pub fn drill(host: &Pc) {
    let mut names: Vec<_> = folder::books(host.list(""));
    names.sort();
    let lib = Shared::new();
    librarian(&lib, host); // makes the index some MP3s need
    for name in &names {
        let s = Shared::new();
        let (mut d, mut feed) = (Deck::default(), Feed::<Pc>::default());
        let feeding = std::cell::Cell::new(true);
        let mut buf = vec![0i16; 4096];
        // Plays up to `most` seconds, or until it stops; returns seconds and the loudest sample of the last 0.2 s.
        let mut run = |s: &Shared, most: f64| {
            let (mut n, mut tail) = (0, std::collections::VecDeque::new());
            while (n as f64) < most * 48000.0 {
                while feeding.get() && feed.step(s, host) {}
                d.fill(s, &mut buf);
                n += 2048;
                tail.push_back(buf.iter().map(|x| x.unsigned_abs()).max().unwrap());
                if tail.len() > 5 { tail.pop_front(); }
                if !s.play.load(Relaxed) { break }
            }
            (n as f64 / 48000.0, *tail.back().unwrap())
        };
        let secs = |s: &Shared, r: u32| s.at.load(Relaxed) as f64 / r as f64;
        s.open(name, 0);
        s.play.store(true, Relaxed);
        run(&s, 10.0);
        let now = s.now().unwrap();
        let r = now.rate;
        let near = |got: f64, want: f64, by: f64, what: &str| assert!((got - want).abs() <= by, "{name}: {what}: {got} not {want}");
        near(secs(&s, r), 10.0, 0.1, "plays at 1x");
        // A card that says nothing for 7 seconds at a time is not heard.
        for _ in 0..3 {
            feeding.set(false);
            run(&s, 7.0);
            feeding.set(true);
            run(&s, 0.05);
        }
        near(secs(&s, r), 31.2, 0.4, "plays through a slow card");
        assert_eq!(s.dry.load(Relaxed), 0);
        // A far longer one is: silence, then on from the same place.
        feeding.set(false);
        run(&s, 40.0);
        assert_eq!(s.dry.load(Relaxed), 1);
        feeding.set(true);
        let was = secs(&s, r);
        assert!(was < 31.4 + (FULL / 48000) as f64 + 0.3);
        run(&s, 1.0);
        near(secs(&s, r), was + 1.0, 0.2, "carries on");
        s.go(10 * r as u64);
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
        let open = || std::fs::read_dir("/proc/self/fd").unwrap().flatten().filter_map(|f| std::fs::read_link(f.path()).ok()).filter(|p| p.to_string_lossy().contains(name.trim_end_matches('/'))).count();
        assert!(open() == 1 && s.dry.load(Relaxed) == 1);
        s.erase("not a book.m4b", true);
        run(&s, 0.01);
        assert!(open() == 0 && s.now().is_none(), "still open");
        println!("  ok {name}");
    }
    let good: Vec<_> = names.iter().cloned().collect();
    races(host, &good);
    fingers(host);
}

/// Drags the car about and asks to go back.
fn fingers(host: &Pc) {
    let s = Shared::new();
    s.online.store(false, Relaxed);
    while librarian(&s, host) {}
    let (mut app, mut d, mut feed) = (App::new(host, &s), Deck::default(), Feed::<Pc>::default());
    let mut frame = |held: u32, touch: Option<(f32, f32)>| {
        app.frame(&s, host, &Input { held, touch, ..Default::default() });
        while feed.step(&s, host) {}
        d.fill(&s, &mut [0; 512]);
        while feed.step(&s, host) {}
        s.at.load(Relaxed)
    };
    frame(0, None);
    frame(A, None); // the first book
    frame(0, None);
    s.play.store(false, Relaxed);
    for _ in 0..3 { frame(0, None); }
    let n = s.now().unwrap();
    let part = |at: u64| at as f64 / n.length as f64;
    let start = frame(0, None);
    // To the middle and let go.
    for x in [110.0, 300.0, 610.0] { frame(0, Some((x, 556.0))); }
    assert_eq!(frame(0, Some((610.0, 556.0))), start, "it moved before letting go");
    let mid = { frame(0, None); frame(0, None) };
    assert!((part(mid) - 0.5).abs() < 0.001, "{}", part(mid));
    // From high up the same movement goes a twentieth as far.
    for t in [(610.0, 556.0), (610.0, 200.0), (810.0, 200.0)] { frame(0, Some(t)); }
    let slow = { frame(0, None); frame(0, None) };
    assert!((part(slow) - 0.5 - 10.0 / 1020.0).abs() < 0.001, "{}", part(slow));
    // Back is to before both, and then to and fro.
    frame(DOWN, None);
    assert_eq!(frame(0, None), start);
    frame(DOWN, None);
    assert_eq!(frame(0, None), slow);
    println!("  ok fingers");
}

/// Opens books and jumps at random while the feeder and the sound thread run,
/// then checks that what plays is exactly the place asked for last.
fn races(host: &Pc, names: &[String]) {
    let s = Shared::new();
    let deck = std::sync::Mutex::new(Deck::default());
    let mut own: Vec<_> = names.iter().map(|n| {
        let mut f = folder::source(host, n).unwrap();
        Player::new(shelf::open(host, n, &mut f).unwrap(), f).unwrap()
    }).collect();
    let mut r = 0x9e3779b97f4a7c15u64;
    let mut rnd = |n: u64| { r ^= r << 13; r ^= r >> 7; r ^= r << 17; (r >> 20) % n };
    let start = std::time::Instant::now();
    let (mut rounds, mut opens) = (0, 0);
    std::thread::scope(|t| {
        t.spawn(|| {
            let mut f = Feed::<Pc>::default();
            while !s.quit.load(Relaxed) {
                if !f.step(&s, host) { std::thread::sleep(std::time::Duration::from_micros(200)) }
            }
        });
        t.spawn(|| {
            let mut buf = vec![0i16; 4096];
            while !s.quit.load(Relaxed) {
                deck.lock().unwrap().fill(&s, &mut buf);
                std::thread::yield_now();
            }
        });
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // First, a jump in the same breath as opening is never lost.
            while start.elapsed().as_secs() < 4 {
                let i = rnd(own.len() as u64) as usize;
                let to = rnd(own[i].book.length() - 200_000);
                s.open(&names[i], 5);
                s.go(to);
                while s.now().is_none() { std::thread::yield_now() }
                let mut d = deck.lock().unwrap();
                d.fill(&s, &mut [0; 512]);
                assert_eq!(s.at.load(Relaxed), to, "after {opens} opens, a jump was lost");
                opens += 1;
            }
            let mut b = 0;
            while start.elapsed().as_secs() < 14 {
                let mut to = 0;
                for i in 0..1 + rnd(5) {
                    s.play.store(rnd(2) == 0, Relaxed);
                    if i == 0 || rnd(3) == 0 {
                        b = rnd(own.len() as u64) as usize;
                        to = rnd(own[b].book.length() - 200_000);
                        s.open(&names[b], to);
                    } else {
                        s.nudge(rnd(90) as i64 - 45);
                    }
                    if rnd(2) == 0 {
                        to = rnd(own[b].book.length() - 200_000);
                        s.play.store(false, Relaxed);
                        s.go(to);
                    } else {
                        s.play.store(false, Relaxed);
                        to = rnd(own[b].book.length() - 200_000);
                        s.open(&names[b], to);
                    }
                    std::thread::sleep(std::time::Duration::from_micros([0, 50, 3000, 20000][rnd(4) as usize]));
                }
                let began = std::time::Instant::now();
                let mut buf = vec![0i16; 4096];
                let mut d = deck.lock().unwrap();
                s.play.store(true, Relaxed);
                loop {
                    let open = s.now().is_some(); // or else a jump may still be waiting for it
                    d.fill(&s, &mut buf);
                    if open && s.at.load(Relaxed) > to { break }
                    assert!(began.elapsed().as_secs() < 5, "never starts");
                }
                s.play.store(false, Relaxed);
                assert_eq!(s.now().unwrap().name, names[b]);
                let at = s.at.load(Relaxed);
                assert!(at - to < 5000, "round {rounds}: a jump to {to} was lost, it plays at {at}");
                let mut want = vec![0f32; 4096];
                own[b].seek(to);
                own[b].render(&mut want);
                // The limiter holds everything back by 128 pairs.
                let far = buf[256..].iter().zip(&want).skip(3000).map(|(a, w)| (*a as i32 - (*w * 32767.0) as i32).abs()).max().unwrap();
                assert!(far <= 1, "round {rounds}: wrong sound in {} at {to}: {far}", names[b]);
                rounds += 1;
            }
        }));
        s.quit.store(true, Relaxed);
        if let Err(e) = done { std::panic::resume_unwind(e) }
    });
    println!("  ok races, {opens} opens, {rounds} rounds");
}

pub fn monkey(real: &Pc, seed: u64) {
    // It deletes books too, so it only ever sees links in a folder of its own.
    let host = &Pc { books: real.own.join("links"), own: real.own.clone(), start: real.start, pace: 40, count: Default::default() };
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
    let mut d = Deck::default();
    let mut buf = vec![0i16; 4096];
    let mut r = seed.wrapping_mul(0x9e3779b97f4a7c15) | 1;
    let mut rnd = |n: u64| { r ^= r << 13; r ^= r >> 7; r ^= r << 17; (r >> 20) % n };
    let start = std::time::Instant::now();
    let (mut frames, mut seen, mut touch) = (0u64, std::collections::HashMap::new(), None);
    let mut held = 0;
    std::thread::scope(|t| {
        let s = &s;
        t.spawn(move || {
            let mut f = Feed::<Pc>::default();
            while !s.quit.load(Relaxed) {
                if !f.step(s, host) { std::thread::sleep(std::time::Duration::from_micros(300)) }
            }
        });
        // Lets the feeder go home even if something here fails.
        struct Bye<'a>(&'a Shared);
        impl Drop for Bye<'_> {
            fn drop(&mut self) { self.0.quit.store(true, Relaxed) }
        }
        let _bye = Bye(s);
    while start.elapsed().as_secs() < 25 {
        held = match rnd(5) { 0 | 1 => 1 << rnd(14), 2 => held, _ => 0 };
        if held & PLUS != 0 { held = 0 }
        touch = match (touch, rnd(8)) {
            (_, 0) => Some((rnd(1280) as f32, rnd(720) as f32)),
            (Some((x, y)), 1..=5) => Some((x + rnd(60) as f32 - 30.0, y + rnd(60) as f32 - 30.0)),
            _ => None,
        };
        let i = Input { held, touch, battery: rnd(102) as f32 - 1.0, charging: rnd(2) == 0, ip: if rnd(9) == 0 { [0; 4] } else { [255, 255, 255, 255] }, clock: Some((frames / 40 % 1440) as u32), headset: [None, Some(false), Some(true)][rnd(3) as usize], phones: rnd(50) == 0 };
        app.frame(&s, host, &i);
        if let Some((_, w)) = app.ask.take() {
            app.typed(&s, [None, Some(String::new()), Some("日本語 “x” 🎧".into()), Some(w + &"long ".repeat(40))][rnd(4) as usize].clone());
        }
        d.fill(&s, &mut buf);
        if rnd(3) == 0 { librarian(&s, host); }
        if rnd(20) == 0 { finder(&s, host); }
        if s.erased.lock().is_some_and(|gone| gone) { deleted += 1 }
        if rnd(3000) == 0 { link(); s.look_again.store(true, Relaxed) }
        if rnd(500) == 0 { s.look_again.store(true, Relaxed) }
        let c = &app.canvas;
        assert!(c.indices.iter().all(|i| (*i as usize) < c.vertices.len()));
        assert!(c.batches.iter().all(|b| b.texture < 2 + SLOTS as u32 && (b.first + b.count) as usize <= c.indices.len()));
        assert!(c.vertices.iter().all(|v| v.x.is_finite() && v.y.is_finite() && v.x.abs() < 1e5 && v.y.abs() < 1e5));
        *seen.entry(format!("{:?}", app.screen)).or_insert(0) += 1;
        frames += 1;
    }
    });
    app.close(&s, host);
    assert_eq!(std::fs::read_dir(&from).unwrap().count(), before, "a real file is gone");
    let b = host.load("places.txt").unwrap();
    assert!(marlow_core::shelf::read_places(&b).is_some());
    println!("  seed {seed}: {frames} frames, {deleted} links deleted, no trouble; {seen:?}");
}

/// `marlow shelf FOLDER`: how long a library takes to appear, what it reads,
/// and how it scrolls. A real card is far slower than this disk, so the
/// amounts read say more than the times.
pub fn shelf(host: &Pc) {
    use std::time::Instant;
    let count = |i: usize| host.count[i].load(Relaxed);
    let all = host.list("").len();
    let (s, start) = (Shared::new(), Instant::now());
    s.online.store(false, Relaxed);
    let mut app = App::new(host, &s);
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    std::thread::scope(|t| {
        t.spawn(|| while !s.quit.load(Relaxed) {
            if !librarian(&s, host) { std::thread::sleep(std::time::Duration::from_millis(5)) }
        });
        while s.cards.lock().len() < all { std::thread::sleep(std::time::Duration::from_micros(200)) }
        println!("  {all} books listed after {:.0} ms: {} books opened, {} files read, {:.1} MB", ms(start), count(0), count(1), count(2) as f64 / 1e6);
        while !s.scanned.load(Relaxed) { std::thread::sleep(std::time::Duration::from_micros(200)) }
        println!("  checked after {:.0} ms: {} books opened, {} files read, {:.1} MB", ms(start), count(0), count(1), count(2) as f64 / 1e6);
        let (mut worst, mut sum, mut n) = (0f64, 0f64, 0);
        let (mut away, mut here, mut whole) = (0, 0, None);
        for i in 0..900 {
            let began = Instant::now();
            // Down held for 7 seconds, then up, as at 60 frames a second.
            let held = if i < 20 { 0 } else if i < 460 { DOWN } else { UP };
            app.frame(&s, host, &Input { held, ..Default::default() });
            let took = ms(began);
            let c = app.covers();
            (away, here) = (away + c.0, here + c.1);
            if whole.is_none() && c.1 > 0 && c.0 == 0 { whole = Some(ms(start)) }
            if i > 5 { (worst, sum, n) = (worst.max(took), sum + took, n + 1) }
            std::thread::sleep(std::time::Duration::from_micros(16_600).saturating_sub(began.elapsed()));
        }
        println!("  scrolling: {:.2} ms a frame, {worst:.2} at worst; {} files read, {:.1} MB in all", sum / n as f64, count(1), count(2) as f64 / 1e6);
        println!("  first screen whole after {:.0} ms; while scrolling {:.0}% of covers were there", whole.unwrap_or(f64::NAN), 100.0 * here as f64 / (here + away) as f64);
        s.quit.store(true, Relaxed);
    });
    save_list(&s, host);
}

/// `marlow parts FOLDER`: books of several files must sound, everywhere, just
/// like each file by itself, and play from one into the next.
pub fn parts(host: &Pc) {
    let s = Shared::new();
    while librarian(&s, host) {}
    save_list(&s, host);
    let cards = s.cards.lock().clone();
    for c in &cards {
        let f = folder::source(host, &c.name).unwrap();
        println!("  {:?}: {} by {}, {:.2} h, {} parts, cover {}, {} bytes, {:?}", c.name, c.title, c.author, c.length as f64 / c.rate.max(1) as f64 / 3600.0, f.parts.len(), c.cover, c.size, c.problem);
        if c.problem.is_some() || !f.many { continue }
        let mut raw = f.parts.iter().map(|p| (p.name.clone(), p.at, p.size)).collect::<Vec<_>>();
        let t = std::time::Instant::now();
        let mut f = folder::source(host, &c.name).unwrap();
        let mut all = Player::new(shelf::open(host, &c.name, &mut f).unwrap(), f).unwrap();
        println!("    opens in {:.1} ms; {:?} ... {:?}", t.elapsed().as_secs_f64() * 1e3, all.book.chapters[0].title, all.book.chapters.last().unwrap().title);
        if raw.len() != all.book.chapters.len() { println!("    {} chapters", all.book.chapters.len()); continue }
        let mut src = folder::source(host, &c.name).unwrap();
        let (mut a, mut b, mut worst) = (vec![0f32; 9600], vec![0f32; 9600], 0f32);
        for (i, (name, at, size)) in raw.drain(..).enumerate() {
            let mut one = vec![0; size as usize];
            assert!(marlow_core::Source::read_at(&mut src, at, &mut one));
            let mut one = crate::tools::Bytes(one);
            let (start, end) = (all.book.chapters[i].start, all.book.chapters.get(i + 1).map_or(all.book.length(), |c| c.start));
            let mut one = Player::new(crate::tools::open(&mut one).unwrap(), one).unwrap();
            assert_eq!(one.book.length(), end - start, "{name}");
            for k in 1..8 {
                let to = (end - start) * k / 8;
                all.seek(start + to);
                one.seek(to);
                all.render(&mut a);
                one.render(&mut b);
                worst = a.iter().zip(&b).fold(worst, |w, (x, y)| w.max((x - y).abs()));
            }
            // Over the edge, without a stop.
            all.seek(end.saturating_sub(4000).max(start));
            all.render(&mut a);
            assert!(all.ended == (end == all.book.length()) && all.faults == 0, "{name}: {}", all.faults);
        }
        assert!(worst < 1e-4, "{worst}");
        println!("    every part sounds as it does alone (at most {:.2} of 32768 off)", worst * 32768.0);
    }
}
