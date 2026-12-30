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
pub mod stretch;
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
}

/// What the app needs from the machine. Called from several threads.
pub trait Host: Sync {
    type File: Source;
    /// File names in the audiobook folder.
    fn list(&self) -> Vec<String>;
    fn open(&self, name: &str) -> Option<Self::File>;
    /// Marlow's own small files. `save` must replace the old one safely.
    fn load(&self, key: &str) -> Option<Vec<u8>>;
    fn save(&self, key: &str, bytes: &[u8]) -> bool;
    /// Deletes a book for good; false if it is still there.
    fn delete_book(&self, name: &str) -> bool;
    /// Deletes one of Marlow's own files, if there is one.
    fn delete_own(&self, key: &str);
    fn micros(&self) -> u64;
    fn random(&self) -> u64;
    /// Gets a web page over HTTPS; None if offline, refused or over `max` bytes.
    /// Err says why, in a few words.
    fn fetch(&self, url: &str, max: usize) -> Result<Vec<u8>, String>;
    /// Waits a little.
    fn rest(&self);
}
