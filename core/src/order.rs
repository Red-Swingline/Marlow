//! The ways to lay out the library: which books show, in what order, and
//! which rows of the shelf they stand in.
use crate::shelf::{Card, Place};
use alloc::{collections::BTreeMap, format, string::String, sync::Arc, vec::Vec};
use core::cmp::Reverse;

pub const COLS: usize = 4;
pub const ROW: f32 = 246.0;
/// Room for a heading above a row.
pub const HEAD: f32 = 44.0;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum By {
    #[default]
    Recent,
    Title,
    Author,
    Series,
}
impl By {
    pub const ALL: [By; 4] = [By::Recent, By::Title, By::Author, By::Series];
    pub fn name(self) -> &'static str {
        ["Recent", "Title", "Author", "Series"][self as usize]
    }
}

/// Part of a row of books; `y` is from the top of the shelf.
#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub y: f32,
    pub first: usize,
    pub count: usize,
    pub head: Option<String>,
}

#[derive(Default)]
pub struct Shelves {
    pub books: Vec<Arc<Card>>,
    pub rows: Vec<Row>,
    /// Where each author, series or letter begins.
    pub marks: Vec<(usize, String)>,
}

/// For comparing: small letters, no accents, no punctuation.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let flat = match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
            'æ' => "ae",
            'ç' | 'ć' | 'č' => "c",
            'ď' | 'đ' | 'ð' => "d",
            'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
            'ì'..='ï' | 'ī' | 'į' | 'ı' => "i",
            'ł' => "l",
            'ñ' | 'ń' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => "o",
            'œ' => "oe",
            'ř' => "r",
            'ß' => "ss",
            'ś' | 'š' | 'ş' | 'ș' => "s",
            'ť' | 'ţ' | 'ț' => "t",
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => "u",
            'ý' | 'ÿ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            // Marks that stand on the letter before, and apostrophes.
            '\u{300}'..='\u{36f}' | '\'' | '’' | '‘' => "",
            c if c.is_alphanumeric() => {
                out.push(c);
                continue;
            }
            _ => " ",
        };
        if flat != " " || !(out.is_empty() || out.ends_with(' ')) {
            out.push_str(flat);
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// Whether a book has every one of the words somewhere.
pub fn matches(c: &Card, words: &str) -> bool {
    let all = plain(&format!("{} {} {} {}", c.title, c.author, c.narrator, c.series));
    plain(words).split(' ').all(|w| all.contains(w))
}

fn title_key(t: &str) -> String {
    let p = plain(t);
    ["the ", "a ", "an "].iter().find_map(|w| p.strip_prefix(w)).map(String::from).unwrap_or(p)
}

/// The first author of several, and a key that sorts by last name.
fn author(c: &Card) -> (String, String) {
    let first = c.author.split([',', ';', '&']).next().unwrap_or("").split(" and ").next().unwrap_or("").trim();
    let p = plain(first);
    let mut words: Vec<&str> = p.split(' ').collect();
    while words.len() > 1 && matches!(words.last(), Some(&("jr" | "sr" | "ii" | "iii" | "iv" | "phd" | "md"))) {
        words.pop();
    }
    let last = words.pop().unwrap_or("");
    (first.into(), format!("{last} {}", words.join(" ")))
}

/// "Bobiverse, Book 5" to its name and a number to sort by.
fn series(c: &Card) -> (&str, u32) {
    let Some((name, n)) = c.series.rsplit_once(", Book ") else { return (c.series.trim(), u32::MAX) };
    let n: f32 = n.split(['-', ' ', ',']).next().and_then(|n| n.parse().ok()).unwrap_or(1e6);
    (name.trim(), (n * 100.0) as u32)
}

/// The book that follows `c` in its series: the first after it that can be
/// played and hasn't been finished. Of twins, the one last listened to.
pub fn next(cards: &[Arc<Card>], places: &[Place], c: &Card) -> Option<Arc<Card>> {
    const NONE: u32 = 100_000_000;
    let (name, n) = series(c);
    let name = plain(name);
    if name.is_empty() || n >= NONE {
        return None;
    }
    let place = |c: &Card| places.iter().find(|p| p.name == c.name);
    let done = |n: u32| cards.iter().any(|o| series(o).1 == n && plain(series(o).0) == name && place(o).is_some_and(|p| p.done));
    cards
        .iter()
        .filter(|o| o.problem.is_none() && (n + 1..NONE).contains(&series(o).1) && plain(series(o).0) == name && !done(series(o).1))
        .min_by_key(|o| (series(o).1, Reverse(place(o).map_or(0, |p| p.turn)), o.name.clone()))
        .cloned()
}

pub fn arrange(cards: &[Arc<Card>], places: &[Place], by: By, words: &str) -> Shelves {
    let turns: BTreeMap<&str, u32> = places.iter().map(|p| (&p.name[..], p.turn)).collect();
    // Group key, then where it goes in the group; a heading for each group.
    let mut all: Vec<_> = cards.iter().filter(|c| words.is_empty() || matches(c, words)).map(|c| {
        let title = title_key(&c.title);
        let (part, n) = series(c);
        let none = |empty: bool, key: String| if empty { String::from('\u{10ffff}') } else { key }; // last
        let (group, head, turn, within, n) = match by {
            By::Recent => (String::new(), String::new(), turns.get(&c.name[..]).copied().unwrap_or(0), String::new(), 0),
            By::Title => {
                let l = title.chars().next().filter(|c| c.is_alphabetic());
                let l = l.map_or("#".into(), |c| c.to_uppercase().collect::<String>());
                (if l == "#" { String::new() } else { l.clone() }, l, 0, String::new(), 0)
            }
            By::Author => {
                let (name, key) = author(c);
                (none(name.is_empty(), key), if name.is_empty() { "No author".into() } else { name }, 0, none(part.is_empty(), plain(part)), n)
            }
            By::Series => (none(part.is_empty(), plain(part)), if part.is_empty() { "Not in a series".into() } else { part.into() }, 0, String::new(), n),
        };
        // The file's name last, so twins never trade places.
        ((group, Reverse(turn), within, n, title, c.name.clone()), head, c.clone())
    }).collect();
    all.sort_unstable_by(|a, b| a.0.cmp(&b.0));

    let mut s = Shelves::default();
    let heads = matches!(by, By::Author | By::Series);
    let (mut y, mut group) = (0.0, None);
    for (i, (key, head, card)) in all.into_iter().enumerate() {
        let new = group.as_ref() != Some(&key.0);
        if new && by != By::Recent {
            s.marks.push((i, head.clone()));
        }
        let full = s.rows.last().is_none_or(|r| r.count == COLS);
        if full || new && heads {
            if i > 0 {
                y += ROW;
            }
            let head = (new && heads).then_some(head);
            if head.is_some() {
                y += HEAD;
            }
            s.rows.push(Row { y, first: i, count: 0, head });
        }
        if let Some(r) = s.rows.last_mut() {
            r.count += 1;
        }
        group = Some(key.0);
        s.books.push(card);
    }
    s
}

impl Shelves {
    /// The row a book stands in.
    pub fn row(&self, i: usize) -> usize {
        self.rows.partition_point(|r| r.first <= i).saturating_sub(1)
    }
    /// The book so many rows down (or up), in the same column if there is one.
    pub fn down(&self, i: usize, rows: i32) -> usize {
        let at = self.row(i);
        let Some(from) = self.rows.get(at) else { return 0 };
        let to = (at as i32 + rows).clamp(0, self.rows.len() as i32 - 1) as usize;
        if to == at {
            return i;
        }
        self.rows[to].first + (i - from.first).min(self.rows[to].count - 1)
    }
    /// The start of the next author, series or letter; or back to the start of
    /// this one, then the one before. A few rows if there are none.
    pub fn skip(&self, i: usize, on: bool) -> usize {
        if self.marks.is_empty() {
            return self.down(i, if on { 3 } else { -3 });
        }
        let after = self.marks.partition_point(|m| m.0 <= i);
        if on {
            return self.marks.get(after).map_or(i, |m| m.0);
        }
        let here = self.marks[after.saturating_sub(1)].0;
        if here < i { here } else { self.marks[after.saturating_sub(2)].0 }
    }
    pub fn mark(&self, i: usize) -> &str {
        let after = self.marks.partition_point(|m| m.0 <= i);
        self.marks.get(after.wrapping_sub(1)).map_or("", |m| &m.1)
    }
}
