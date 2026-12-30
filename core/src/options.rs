//! What can be set, bookmarks, and Atmosphere's settings file.
use crate::{
    tongue::{Tongue, NAMES},
    Host,
};
use alloc::{format, string::String, vec::Vec};

/// Minutes for the night's sleep timer; END is the end of the chapter.
pub const NIGHTS: [u32; 6] = [0, 15, 30, 45, 60, END];
pub const END: u32 = 999;

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// A sleep timer that starts itself at night; 0 is none.
    pub night: u32,
    /// The hours that are night.
    pub from: u32,
    pub to: u32,
    /// Go on with the next book of a series.
    pub next: bool,
    /// One of the languages, from 1; 0 is the system's.
    pub tongue: u32,
}
impl Default for Options {
    fn default() -> Self {
        Options { night: 0, from: 21, to: 6, next: true, tongue: 0 }
    }
}
impl Options {
    pub const FILE: &'static str = "options.txt";
    pub fn load(host: &impl Host) -> Options {
        let mut o = Options::default();
        let b = host.load(Self::FILE).unwrap_or_default();
        for l in String::from_utf8_lossy(&b).lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            let Ok(v) = v.trim().parse::<u32>() else { continue };
            match k.trim() {
                "night" if NIGHTS.contains(&v) => o.night = v,
                "from" if v < 24 => o.from = v,
                "to" if v < 24 => o.to = v,
                "next" => o.next = v != 0,
                "language" if v as usize <= NAMES.len() => o.tongue = v,
                _ => {}
            }
        }
        o
    }
    pub fn text(&self) -> String {
        format!("night={}\nfrom={}\nto={}\nnext={}\nlanguage={}\n", self.night, self.from, self.to, self.next as u32, self.tongue)
    }
    pub fn tongue(&self, system: Tongue) -> Tongue {
        self.tongue.checked_sub(1).map_or(system, |t| Tongue(t as u8))
    }
    /// Whether it is night, at so many minutes after midnight.
    pub fn is_night(&self, minutes: u32) -> bool {
        let h = minutes / 60 % 24;
        if self.from <= self.to { (self.from..self.to).contains(&h) } else { h >= self.from || h < self.to }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// The book, and the sample in it.
    pub name: String,
    pub at: u64,
}
pub const MARKS: &str = "bookmarks.txt";

pub fn write_marks(all: &[Mark]) -> Vec<u8> {
    let mut s = String::from("marlow bookmarks 1\n");
    for m in all {
        s += &format!("{}\t{}\n", m.at, m.name);
    }
    s += "end\n";
    s.into_bytes()
}
/// None if the file is damaged or cut short.
pub fn read_marks(b: &[u8]) -> Option<Vec<Mark>> {
    let s = core::str::from_utf8(b).ok()?.strip_prefix("marlow bookmarks 1\n")?.strip_suffix("end\n")?;
    s.lines()
        .map(|l| {
            let (at, name) = l.split_once('\t')?;
            Some(Mark { name: name.into(), at: at.parse().ok()? })
        })
        .collect()
}

/// Atmosphere's settings with the buttons of headphones turned on, changing
/// nothing else. None if the file is not one we can safely change.
pub fn allow_headset(old: &[u8]) -> Option<String> {
    const LINE: &str = "is_av_rc_tg = u8!0x1";
    if old.len() > 256 << 10 {
        return None;
    }
    let old = core::str::from_utf8(old).ok()?;
    let end = if old.contains("\r\n") { "\r\n" } else { "\n" };
    let (mut out, mut ours, mut done) = (String::new(), false, false);
    for l in old.split_inclusive('\n') {
        let t = l.trim_start_matches('\u{feff}').trim();
        if t.starts_with('[') {
            ours = t.starts_with("[bluetooth_debug]");
            out += l;
            if ours && !done {
                if !l.ends_with('\n') {
                    out += end;
                }
                out += LINE;
                out += end;
                done = true;
            }
        } else if !(ours && t.split('=').next().is_some_and(|k| k.trim() == "is_av_rc_tg")) {
            out += l;
        }
    }
    if !done {
        if !out.is_empty() && !out.ends_with('\n') {
            out += end;
        }
        for l in ["; Lets headphones control the Switch: play and pause buttons (Marlow).", "[bluetooth_debug]", LINE] {
            out += l;
            out += end;
        }
    }
    Some(out)
}
