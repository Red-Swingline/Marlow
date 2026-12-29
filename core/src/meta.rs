//! Book details from Audible's public catalog: narrator, series, description
//! and cover. It is sent a title and an author, or the ID in the file, nothing else. A match must
//! agree on the running time too, so another edition is never taken by mistake.
use crate::shelf::Card;
use alloc::{format, string::String, vec, vec::Vec};
use serde_json::Value;

const HOST: &str = "https://api.audible.com/1.0/catalog/products";
const FIELDS: &str = "image_sizes=500&response_groups=contributors,media,product_desc,product_attrs,series,product_extended_attrs";
const ABOUT: usize = 2000;

fn escape(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' => o.push(b as char),
            _ => o += &format!("%{b:02X}"),
        }
    }
    o
}

/// The title without what stores add to it: "(Unabridged)", ": A Novel",
/// " - Bobiverse, Book 5".
fn short(title: &str) -> &str {
    let mut t = title;
    for cut in ["(", "[", " - ", " – ", ": "] {
        t = match t.split_once(cut) {
            Some((a, _)) if !a.trim().is_empty() => a,
            _ => t,
        };
    }
    t.trim()
}

/// The questions to ask, best first.
pub fn searches(c: &Card) -> Vec<String> {
    let mut out = vec![];
    if c.title.trim().is_empty() {
        return out;
    }
    if is_id(&c.asin) {
        out.push(search(&c.asin));
    }
    // The catalog wants one author.
    let author = c.author.split([',', ';', '&']).next().unwrap_or("").trim();
    for t in [c.title.trim(), short(&c.title)] {
        let mut u = format!("{HOST}?num_results=10&products_sort_by=Relevance&{FIELDS}&title={}", escape(t));
        if !author.is_empty() {
            u += &format!("&author={}", escape(author));
        }
        if !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

/// A first guess at what to search for by hand.
pub fn ask_for(c: &Card) -> String {
    let author = c.author.split([',', ';', '&']).next().unwrap_or("").trim();
    String::from(format!("{} {author}", short(&c.title)).trim())
}

fn is_id(t: &str) -> bool {
    t.len() == 10 && t.bytes().all(|b| b.is_ascii_alphanumeric()) && t.bytes().filter(u8::is_ascii_digit).count() >= 2
}

/// What someone typed: an Audible ID, or words to look for.
pub fn search(typed: &str) -> String {
    let t = typed.trim();
    if is_id(t) {
        format!("{HOST}/{}?{FIELDS}", t.to_ascii_uppercase())
    } else {
        format!("{HOST}?num_results=20&products_sort_by=Relevance&{FIELDS}&keywords={}", escape(t))
    }
}

/// A book in the catalog.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub title: String,
    pub author: String,
    pub narrator: String,
    pub series: String,
    pub minutes: u32,
    year: String,
    about: String,
    art: Option<String>,
}

impl Found {
    /// Fills in the card, and returns where the cover is.
    pub fn fill(self, c: &mut Card) -> Option<String> {
        for (to, from) in [
            (&mut c.title, self.title), (&mut c.author, self.author), (&mut c.narrator, self.narrator),
            (&mut c.series, self.series), (&mut c.year, self.year), (&mut c.about, self.about),
        ] {
            if !from.is_empty() {
                *to = from;
            }
        }
        c.looked = crate::shelf::Looked::Found;
        self.art
    }
}

fn words(s: &str) -> Vec<String> {
    let l = s.to_lowercase();
    l.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// The books in an answer; None if it isn't from the catalog.
pub fn list(page: &[u8]) -> Option<Vec<Found>> {
    let v: Value = serde_json::from_slice(page).ok()?;
    if let Some(p) = v.get("product") {
        // An unknown ID comes back as a product with no title.
        return Some(read(p).into_iter().collect());
    }
    Some(v.get("products")?.as_array()?.iter().filter_map(read).collect())
}

/// None if this isn't an answer from the catalog; Some(None) if no book in it
/// is surely ours.
pub fn choose(c: &Card, page: &[u8]) -> Option<Option<Found>> {
    let ours = words(&c.title);
    let minutes = minutes(c);
    let off = |f: &Found| (f.minutes as i64 - minutes as i64).unsigned_abs();
    let mut all = list(page)?;
    all.retain(|f| {
        let title = words(short(&f.title));
        !title.is_empty() && title.iter().all(|w| ours.contains(w)) && off(f) <= (minutes as u64 / 100).max(3)
    });
    Some(all.into_iter().min_by_key(off))
}

pub fn minutes(c: &Card) -> u32 {
    ((c.length / c.rate.max(1) as u64 + 30) / 60) as u32
}

fn read(p: &Value) -> Option<Found> {
    let text = |k: &str| String::from(p.get(k).and_then(Value::as_str).unwrap_or("").trim());
    let title = text("title");
    if title.is_empty() {
        return None;
    }
    let names = |k: &str| {
        let n: Vec<&str> = p.get(k).and_then(Value::as_array).into_iter().flatten()
            .filter_map(|x| x.get("name")?.as_str()).take(4).collect();
        n.join(", ")
    };
    let series = p.get("series").and_then(Value::as_array).and_then(|a| a.first()).map(|s| {
        let get = |k| s.get(k).and_then(Value::as_str).unwrap_or("").trim();
        match (get("title"), get("sequence")) {
            (t, "") => String::from(t),
            (t, n) => format!("{t}, Book {n}"),
        }
    });
    let about = [text("publisher_summary"), text("merchandising_summary")].into_iter().find(|s| !s.is_empty());
    Some(Found {
        title,
        author: names("authors"),
        narrator: names("narrators"),
        series: series.unwrap_or_default(),
        minutes: p.get("runtime_length_min").and_then(|m| m.as_u64().or_else(|| m.as_str()?.parse().ok())).unwrap_or(0) as u32,
        year: year(&text("release_date")),
        about: plain(&about.unwrap_or_default()),
        art: p.get("product_images").and_then(|i| i.get("500")?.as_str()).filter(|u| ours_to_fetch(u)).map(String::from),
    })
}

/// Only pictures from Amazon's own servers.
fn ours_to_fetch(url: &str) -> bool {
    url.strip_prefix("https://").and_then(|u| u.split_once('/')).is_some_and(|(host, _)| {
        (host.ends_with(".media-amazon.com") || host.ends_with(".ssl-images-amazon.com"))
            && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    })
}

/// "2025-10-21" to "2025".
pub fn year(date: &str) -> String {
    let y: String = date.chars().take(4).collect();
    if y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()) { y } else { String::new() }
}

/// Simple HTML to plain text, one line per paragraph.
pub fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    let push = |out: &mut String, c: char| {
        let c = if c.is_whitespace() && c != '\n' { ' ' } else { c };
        let after_space = out.is_empty() || out.ends_with([' ', '\n']);
        if c == '\n' {
            out.truncate(out.trim_end().len());
            if !out.is_empty() {
                out.push('\n');
            }
        } else if !(c == ' ' && after_space) && !c.is_control() {
            out.push(c);
        }
    };
    while let Some(c) = rest.chars().next() {
        if out.len() > ABOUT {
            out.truncate(out.rfind(' ').unwrap_or(0));
            out.push('…');
            break;
        }
        let tag = rest.strip_prefix('<').filter(|r| r.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/'));
        if let Some((tag, after)) = tag.and_then(|r| r.split_once('>')) {
            let t = tag.trim_start_matches('/').to_ascii_lowercase();
            if t.starts_with("br") || t == "p" || t.starts_with("p ") || t.starts_with("li") || t.starts_with("div") {
                push(&mut out, '\n');
            }
            rest = after;
            continue;
        }
        if let Some((name, after)) = rest.strip_prefix('&').and_then(|r| r.split_once(';')).filter(|x| x.0.len() < 9) {
            let ch = match name {
                "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'), "apos" => Some('\''),
                "nbsp" => Some(' '), "mdash" => Some('—'), "ndash" => Some('–'), "hellip" => Some('…'),
                "rsquo" => Some('’'), "lsquo" => Some('‘'), "rdquo" => Some('”'), "ldquo" => Some('“'), "eacute" => Some('é'),
                _ => name.strip_prefix('#').and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => n.parse().ok(),
                }).and_then(char::from_u32),
            };
            if let Some(ch) = ch {
                push(&mut out, ch);
                rest = after;
                continue;
            }
        }
        push(&mut out, c);
        rest = &rest[c.len_utf8()..];
    }
    out.truncate(out.trim_end().len());
    out
}
