// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! MP3 (MPEG 1, 2 and 2.5, layer 3), one frame at a time.
//!
//! This is the decoder from Symphonia 0.6.1 (symphonia-bundle-mp3), by Philip
//! Deljanov. Changed here: it builds without `std`, layers 1 and 2 are left
//! out, and this file replaces Symphonia's codec registry and audio buffers.
//! It shares the bit reader in the `aac` crate.
#![no_std]
#![forbid(unsafe_code)]
#![allow(clippy::all)]
#![allow(dead_code)]
extern crate alloc;

mod common;
mod header;
mod layer3;
mod synthesis;

pub(crate) use aac::{prelude, std};
use aac::errors::{decode_error, Result};
use alloc::{boxed::Box, vec, vec::Vec};
use common::MpegLayer;

/// The most samples per channel in a frame.
pub const FRAME: usize = 1152;

/// What a frame's first four bytes say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Head {
    pub rate: u32,
    pub channels: usize,
    pub bitrate: u32,
    /// In bytes, with these four.
    pub size: usize,
    /// Samples per channel.
    pub samples: usize,
    /// Where a Xing or Info mark would be.
    pub mark: usize,
}

pub fn head(b: [u8; 4]) -> Option<Head> {
    let w = u32::from_be_bytes(b);
    if !header::is_frame_header_word_synced(w) || !header::check_header(w) {
        return None;
    }
    let h = header::parse_frame_header(w).ok().filter(|h| h.layer == MpegLayer::Layer3)?;
    Some(Head {
        rate: h.sample_rate,
        channels: h.n_channels(),
        bitrate: h.bitrate,
        size: h.frame_size + 4,
        samples: 576 * h.n_granules(),
        mark: h.header_size() + h.side_info_len(),
    })
}

pub struct Decoder {
    rate: u32,
    channels: usize,
    layer: Box<layer3::Layer3>,
    buf: [Vec<f32>; 2],
}

impl Decoder {
    pub fn new(rate: u32, channels: usize) -> Self {
        Decoder { rate, channels, layer: Box::new(layer3::Layer3::new()), buf: [vec![0.0; FRAME], vec![0.0; FRAME]] }
    }

    /// Forget the frames before, after a jump. The next few frames may lean on
    /// sound that isn't there, so start about 32 frames early.
    pub fn reset(&mut self) {
        *self.layer = layer3::Layer3::new();
    }

    /// Decodes one whole frame to left and right (the same twice, if mono).
    /// On an error the output is silence and the next frame can still play.
    pub fn decode(&mut self, frame: &[u8]) -> (Result<()>, &[f32], &[f32]) {
        let n = frame.get(..4).and_then(|b| head(b.try_into().ok()?)).map_or(FRAME, |h| h.samples);
        for p in &mut self.buf {
            p.fill(0.0);
        }
        let done = self.frame(frame);
        if done.is_err() {
            for p in &mut self.buf {
                p.fill(0.0);
            }
        }
        let l = &self.buf[0][..n];
        (done, l, if self.channels == 1 { l } else { &self.buf[1][..n] })
    }

    fn frame(&mut self, b: &[u8]) -> Result<()> {
        let Some(word) = b.get(..4).and_then(|w| w.try_into().ok()) else { return decode_error("mp3: too short") };
        let h = header::parse_frame_header(u32::from_be_bytes(word))?;
        if h.layer != MpegLayer::Layer3 || h.frame_size + 4 != b.len() || h.sample_rate != self.rate || h.n_channels() != self.channels {
            return decode_error("mp3: not the same kind of frame");
        }
        let Some(rest) = b.get(if h.has_crc { 6 } else { 4 }..) else { return decode_error("mp3: too short") };
        self.layer.decode(rest, &h, &mut self.buf)
    }
}
