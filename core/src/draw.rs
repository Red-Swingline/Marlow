//! Shapes and words as triangles, in a 1280 by 720 space. Letters are drawn
//! once into a shared sheet and reused.
use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, VariableFont};
use alloc::{collections::BTreeMap, string::String, vec, vec::Vec};

pub const W: f32 = 1280.0;
pub const H: f32 = 720.0;
/// Real pixels per unit: the picture is made for 1080p.
const SHARP: f32 = 1.5;
pub const SHEET: usize = 2048;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub rgba: [u8; 4],
    pub u: f32,
    pub v: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Batch {
    /// 0 is plain colour, 1 the letters, then covers.
    pub texture: u32,
    pub first: u32,
    pub count: u32,
}
/// New pixels for part of a texture.
pub struct Patch {
    pub texture: u32,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

pub type Rgba = [u8; 4];
pub const fn rgb(x: u32) -> Rgba {
    [(x >> 16) as u8, (x >> 8) as u8, x as u8, 255]
}
pub fn alpha(c: Rgba, a: f32) -> Rgba {
    [c[0], c[1], c[2], (c[3] as f32 * a.clamp(0.0, 1.0)) as u8]
}
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    core::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t) as u8)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Face {
    Plain,
    Bold,
    Title,
}

#[derive(Clone, Copy)]
struct Spot {
    u: usize,
    v: usize,
    w: usize,
    h: usize,
    dx: f32,
    dy: f32,
}

pub struct Canvas {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<i32>,
    pub batches: Vec<Batch>,
    pub patches: Vec<Patch>,
    faces: [FontRef<'static>; 3],
    /// The system's own fonts, for letters ours don't have.
    pub others: Vec<FontRef<'static>>,
    sheet: BTreeMap<(usize, u16, u32), Option<Spot>>,
    row: (usize, usize, usize),
    full: bool,
}

impl Default for Canvas {
    fn default() -> Self {
        let mut title = FontRef::try_from_slice(include_bytes!("../fonts/Literata.ttf")).expect("our own font");
        title.set_variation(b"wght", 560.0);
        title.set_variation(b"opsz", 36.0);
        Canvas {
            vertices: vec![],
            indices: vec![],
            batches: vec![],
            patches: vec![],
            faces: [
                FontRef::try_from_slice(include_bytes!("../fonts/Barlow-Medium.ttf")).expect("our own font"),
                FontRef::try_from_slice(include_bytes!("../fonts/Barlow-SemiBold.ttf")).expect("our own font"),
                title,
            ],
            others: vec![],
            sheet: BTreeMap::new(),
            row: (1, 1, 0),
            full: false,
        }
    }
}

impl Canvas {
    pub fn begin(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.batches.clear();
        self.patches.clear();
        if self.full {
            self.sheet.clear();
            self.row = (1, 1, 0);
            self.full = false;
        }
    }

    pub(crate) fn batch(&mut self, texture: u32) {
        if self.batches.last().is_none_or(|b| b.texture != texture) {
            self.batches.push(Batch { texture, first: self.indices.len() as u32, count: 0 });
        }
    }
    pub(crate) fn point(&mut self, x: f32, y: f32, rgba: Rgba) -> i32 {
        self.vertices.push(Vertex { x, y, rgba, u: 0.0, v: 0.0 });
        self.vertices.len() as i32 - 1
    }
    pub(crate) fn tri(&mut self, t: [i32; 3]) {
        self.indices.extend(t);
        if let Some(b) = self.batches.last_mut() {
            b.count += 3;
        }
    }

    /// A box with its own colour at each corner: top left, top right, bottom
    /// right, bottom left.
    pub fn shade(&mut self, x: f32, y: f32, w: f32, h: f32, c: [Rgba; 4]) {
        self.batch(0);
        let a = self.point(x, y, c[0]);
        self.point(x + w, y, c[1]);
        self.point(x + w, y + h, c[2]);
        self.point(x, y + h, c[3]);
        self.tri([a, a + 1, a + 2]);
        self.tri([a, a + 2, a + 3]);
    }
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
        self.shade(x, y, w, h, [c; 4]);
    }

    /// Any shape without dents, clockwise, with softened edges.
    pub fn shape(&mut self, p: &[(f32, f32)], c: Rgba) {
        let n = p.len();
        if n < 3 {
            return;
        }
        self.batch(0);
        let base = self.vertices.len() as i32;
        let soft = 0.5 / SHARP;
        for i in 0..n {
            let (a, b, d) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            let out = |a: (f32, f32), b: (f32, f32)| {
                let (x, y) = (b.0 - a.0, b.1 - a.1);
                let l = libm::sqrtf(x * x + y * y).max(1e-4);
                (y / l, -x / l)
            };
            let (u, v) = (out(a, b), out(b, d));
            let (x, y) = (u.0 + v.0, u.1 + v.1);
            let k = soft * 2.0 / (x * x + y * y).max(0.5);
            self.point(b.0 - x * k, b.1 - y * k, c);
            self.point(b.0 + x * k, b.1 + y * k, alpha(c, 0.0));
        }
        for i in 1..n as i32 - 1 {
            self.tri([base, base + i * 2, base + i * 2 + 2]);
        }
        for i in 0..n as i32 {
            let (a, b) = (base + i * 2, base + (i + 1) % n as i32 * 2);
            self.tri([a, a + 1, b + 1]);
            self.tri([a, b + 1, b]);
        }
    }

    pub fn round(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        let r = r.min(w / 2.0).min(h / 2.0);
        let mut p = Vec::with_capacity(28);
        for (cx, cy, from) in [(x + w - r, y + r, -90.0f32), (x + w - r, y + h - r, 0.0), (x + r, y + h - r, 90.0), (x + r, y + r, 180.0)] {
            for i in 0..=6 {
                let a = (from + 15.0 * i as f32).to_radians();
                p.push((cx + libm::cosf(a) * r, cy + libm::sinf(a) * r));
            }
        }
        self.shape(&p, c);
    }
    pub fn disc(&mut self, x: f32, y: f32, r: f32, c: Rgba) {
        let n = (8.0 + r).min(48.0) as usize;
        let p: Vec<_> = (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * core::f32::consts::TAU;
                (x + libm::cosf(a) * r, y + libm::sinf(a) * r)
            })
            .collect();
        self.shape(&p, c);
    }
    /// Light that fades to nothing at `r`.
    pub fn glow(&mut self, x: f32, y: f32, r: f32, c: Rgba) {
        self.batch(0);
        const N: i32 = 40;
        // Two rings, so the light falls off quickly at first.
        let mid = self.point(x, y, c);
        for i in 0..N {
            let a = i as f32 / N as f32 * core::f32::consts::TAU;
            let (dx, dy) = (libm::cosf(a) * r, libm::sinf(a) * r);
            self.point(x + dx * 0.4, y + dy * 0.4, alpha(c, 0.35));
            self.point(x + dx, y + dy, alpha(c, 0.0));
        }
        for i in 0..N {
            let (a, b) = (mid + 1 + i * 2, mid + 1 + (i + 1) % N * 2);
            self.tri([mid, a, b]);
            self.tri([a, a + 1, b + 1]);
            self.tri([a, b + 1, b]);
        }
    }
    /// A triangle of light from (x, y), fading with distance.
    pub fn beam(&mut self, from: (f32, f32), a: (f32, f32), b: (f32, f32), c: Rgba) {
        self.batch(0);
        let i = self.point(from.0, from.1, c);
        self.point(a.0, a.1, alpha(c, 0.0));
        self.point(b.0, b.1, alpha(c, 0.0));
        self.tri([i, i + 1, i + 2]);
    }

    pub fn picture(&mut self, texture: u32, x: f32, y: f32, w: f32, h: f32, tint: Rgba) {
        self.batch(texture);
        let a = self.vertices.len() as i32;
        for (px, py, u, v) in [(x, y, 0.0, 0.0), (x + w, y, 1.0, 0.0), (x + w, y + h, 1.0, 1.0), (x, y + h, 0.0, 1.0)] {
            self.vertices.push(Vertex { x: px, y: py, rgba: tint, u, v });
        }
        self.tri([a, a + 1, a + 2]);
        self.tri([a, a + 2, a + 3]);
    }

    fn font(&self, i: usize) -> &FontRef<'static> {
        if i < 3 { &self.faces[i] } else { &self.others[i - 3] }
    }
    fn letter(&self, face: Face, c: char) -> (usize, GlyphId) {
        let own = (face as usize, self.faces[face as usize].glyph_id(c));
        if own.1 .0 != 0 {
            return own;
        }
        (0..self.others.len()).map(|i| (i + 3, self.others[i].glyph_id(c))).find(|g| g.1 .0 != 0).unwrap_or(own)
    }
    fn scale(&self, font: usize, size: f32) -> PxScale {
        // Sizes are "em" sizes, as designers use, not line heights.
        let f = self.font(font);
        PxScale::from(size * f.height_unscaled() / f.units_per_em().unwrap_or(1000.0))
    }

    pub fn width(&self, face: Face, size: f32, s: &str) -> f32 {
        let mut last = None;
        let mut w = 0.0;
        for c in s.chars() {
            let (i, g) = self.letter(face, c);
            let f = self.font(i).as_scaled(self.scale(i, size));
            if let Some((j, l)) = last {
                if i == j {
                    w += f.kern(l, g);
                }
            }
            w += f.h_advance(g);
            last = Some((i, g));
        }
        w
    }

    /// Writes one line with its baseline at `y`; returns where it ended.
    pub fn text(&mut self, face: Face, size: f32, x: f32, y: f32, c: Rgba, s: &str) -> f32 {
        let mut at = x;
        let mut last = None;
        for ch in s.chars() {
            let (i, g) = self.letter(face, ch);
            let scale = self.scale(i, size);
            let f = self.font(i).as_scaled(scale);
            if let Some((j, l)) = last {
                if i == j {
                    at += f.kern(l, g);
                }
            }
            let step = f.h_advance(g);
            if let Some(s) = self.spot(i, g, size) {
                let snap = |v: f32| libm::roundf(v * SHARP) / SHARP;
                let (px, py) = (snap(at + s.dx), snap(y + s.dy));
                let (w, h) = (s.w as f32 / SHARP, s.h as f32 / SHARP);
                self.batch(1);
                let a = self.vertices.len() as i32;
                let t = 1.0 / SHEET as f32;
                let (u0, v0, u1, v1) = (s.u as f32 * t, s.v as f32 * t, (s.u + s.w) as f32 * t, (s.v + s.h) as f32 * t);
                for (x, y, u, v) in [(px, py, u0, v0), (px + w, py, u1, v0), (px + w, py + h, u1, v1), (px, py + h, u0, v1)] {
                    self.vertices.push(Vertex { x, y, rgba: c, u, v });
                }
                self.tri([a, a + 1, a + 2]);
                self.tri([a, a + 2, a + 3]);
            }
            at += step;
            last = Some((i, g));
        }
        at
    }

    fn spot(&mut self, font: usize, g: GlyphId, size: f32) -> Option<Spot> {
        let key = (font, g.0, (size * 4.0) as u32);
        if let Some(s) = self.sheet.get(&key) {
            return *s;
        }
        let mut scale = self.scale(font, size);
        scale.x *= SHARP;
        scale.y *= SHARP;
        let made = self.font(font).outline_glyph(g.with_scale(scale)).and_then(|o| {
            let b = o.px_bounds();
            let (w, h) = (b.width() as usize, b.height() as usize);
            if w == 0 || h == 0 || w > 400 || h > 400 {
                return None;
            }
            let mut px = vec![255u8; w * h * 4];
            px.iter_mut().skip(3).step_by(4).for_each(|a| *a = 0);
            o.draw(|x, y, v| {
                let i = (y as usize * w + x as usize) * 4 + 3;
                if let Some(p) = px.get_mut(i) {
                    *p = (v.clamp(0.0, 1.0) * 255.0) as u8;
                }
            });
            Some((w, h, b.min.x / SHARP, b.min.y / SHARP, px))
        });
        let spot = match made {
            None => None,
            Some((w, h, dx, dy, rgba)) => {
                let (mut u, mut v, mut tall) = self.row;
                if u + w + 1 > SHEET {
                    (u, v, tall) = (1, v + tall + 1, 0);
                }
                if v + h + 1 > SHEET {
                    self.full = true; // start again next frame
                    return None;
                }
                self.row = (u + w + 1, v, tall.max(h));
                self.patches.push(Patch { texture: 1, x: u as u32, y: v as u32, w: w as u32, h: h as u32, rgba });
                Some(Spot { u, v, w, h, dx, dy })
            }
        };
        self.sheet.insert(key, spot);
        spot
    }

    /// `s`, cut with "…" if it is wider than `room`.
    /// Whether our own font has this letter.
    #[cfg(test)]
    pub fn has(&self, face: Face, c: char) -> bool {
        self.faces[face as usize].glyph_id(c).0 != 0
    }
    /// The size to write this at so it isn't wider than `room`.
    pub fn fit(&self, face: Face, size: f32, s: &str, room: f32) -> f32 {
        let w = self.width(face, size, s);
        if w <= room { size } else { libm::floorf(size * room / w) }
    }
    pub fn clip(&self, face: Face, size: f32, s: &str, room: f32) -> String {
        if self.width(face, size, s) <= room {
            return s.into();
        }
        let mut t: Vec<char> = s.chars().collect();
        // Halve the search first, so long text stays quick.
        let (mut lo, mut hi) = (0, t.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let part: String = t[..mid].iter().chain(&['…']).collect();
            if self.width(face, size, &part) <= room { lo = mid } else { hi = mid - 1 }
        }
        t.truncate(lo);
        let s: String = t.into_iter().collect();
        String::from(s.trim_end()) + "…"
    }

    /// Breaks text into lines no wider than `room`, at most `most` of them.
    pub fn wrap(&self, face: Face, size: f32, s: &str, room: f32, most: usize) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for para in s.split('\n') {
            let mut line = String::new();
            for word in para.split(' ') {
                let long = if line.is_empty() { word.into() } else { alloc::format!("{line} {word}") };
                if line.is_empty() || self.width(face, size, &long) <= room {
                    line = long;
                } else {
                    out.push(core::mem::replace(&mut line, word.into()));
                }
            }
            out.push(line);
            if out.len() > most {
                break;
            }
        }
        if out.len() > most {
            out.truncate(most);
            if let Some(l) = out.last_mut() {
                l.push_str(" …");
            }
        }
        for l in &mut out {
            *l = self.clip(face, size, l, room);
        }
        out
    }
}
