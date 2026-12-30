//! Buttons on Bluetooth headphones. The Switch keeps a list of the last 15
//! changes, newest first: 8 bytes that count up, then 8 with a bit for each
//! button that is down. None of this is documented; it was found by pressing.

/// Headphones don't know whether we are playing, and send either of these.
const PLAY: u64 = 1;
const PAUSE: u64 = 4;
const NEXT: u64 = 0x20;
const BACK: u64 = 0x40;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Toggle,
    Next,
    Back,
}

#[derive(Default)]
pub struct Headset {
    begun: bool,
    /// The number of the last change that was looked at, and what was down.
    seen: Option<u64>,
    down: u64,
}

impl Headset {
    /// Takes the list as it is now, and calls `each` for every new press.
    pub fn look(&mut self, list: &[[u64; 2]], mut each: impl FnMut(Press)) {
        let newest = list.first().map(|e| e[0]);
        if !core::mem::replace(&mut self.begun, true) {
            // Whatever was pressed before we started is not for us.
            self.seen = newest;
            self.down = list.first().map_or(0, |e| e[1]);
            return;
        }
        if newest < self.seen {
            // The list was begun again.
            (self.seen, self.down) = (None, 0);
        }
        for &[n, down] in list.iter().rev() {
            if self.seen.is_some_and(|s| n <= s) {
                continue;
            }
            let new = down & !self.down;
            (self.seen, self.down) = (Some(n), down);
            if new & (PLAY | PAUSE) != 0 {
                each(Press::Toggle);
            }
            if new & NEXT != 0 {
                each(Press::Next);
            }
            if new & BACK != 0 {
                each(Press::Back);
            }
        }
    }
}
