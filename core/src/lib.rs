//! The audiobook player, without any platform in it.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

pub mod draw;
pub mod engine;
pub mod feed;
pub mod m4b;
pub mod meta;
pub mod mpeg;
pub mod order;
pub mod player;
pub mod shelf;
pub mod folder;
pub mod headset;
pub mod limit;
pub mod options;
pub mod stretch;
pub mod tongue;
#[cfg(test)]
mod tests;

pub mod ui;
pub mod web;

use alloc::{string::String, vec::Vec};

/// A file, or anything else that can be read from any point.
pub trait Source {
    fn len(&mut self) -> u64;
    /// Fills `buf` from `at`, or returns false.
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> bool;
    /// Opens another file of the audiobook folder.
    fn other(&self, _name: &str) -> Option<Self>
    where
        Self: Sized,
    {
        None
    }
}

/// What the app needs from the machine. Called from several threads.
pub trait Host: Sync {
    type File: Source;
    /// The path of every file in the audiobook folder and those inside it, or
    /// in one of those (its path ends with a slash), as seen from there.
    fn list(&self, folder: &str) -> Vec<String>;
    fn size(&self, name: &str) -> Option<u64>;
    fn open(&self, name: &str) -> Option<Self::File>;
    /// Marlow's own small files. `save` must replace the old one safely.
    fn load(&self, key: &str) -> Option<Vec<u8>>;
    fn save(&self, key: &str, bytes: &[u8]) -> bool;
    /// Adds to the end of a file among the books, making it if needed.
    fn add(&self, name: &str, data: &[u8]) -> bool;
    fn rename_book(&self, from: &str, to: &str) -> bool;
    /// Deletes a file for good, or an empty folder; false if it is still there.
    fn delete_book(&self, name: &str) -> bool;
    /// Deletes one of Marlow's own files, if there is one.
    fn delete_own(&self, key: &str);
    fn micros(&self) -> u64;
    fn random(&self) -> u64;
    /// Gets a web page over HTTPS; None if offline, refused or over `max` bytes.
    /// Err says why, in a few words.
    fn fetch(&self, url: &str, max: usize) -> Result<Vec<u8>, String>;
    /// Atmosphere's settings file: empty if there is none yet, None if there is
    /// no Atmosphere or it can't be read.
    fn settings(&self) -> Option<Vec<u8>> {
        None
    }
    fn save_settings(&self, _text: &[u8]) -> bool {
        false
    }
    /// The system's language, as a code such as `es-419`.
    fn language(&self) -> String {
        String::new()
    }
    /// Waits a little.
    fn rest(&self);
}
