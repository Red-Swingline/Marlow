//! The audiobook player, without any platform in it.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

pub mod m4b;
pub mod player;
pub mod web;

/// A file, or anything else that can be read from any point.
pub trait Source {
    fn len(&mut self) -> u64;
    /// Fills `buf` from `at`, or returns false.
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> bool;
}
#[cfg(test)]
mod tests;
