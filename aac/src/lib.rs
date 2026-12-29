// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! AAC-LC, mono or stereo, one packet at a time.
//!
//! This is the decoder from Symphonia 0.6.1 (symphonia-codec-aac, with the
//! bit reader and transforms from symphonia-core), by Philip Deljanov and
//! Kostya Shishkov. Changed here: it builds without `std`, and this file
//! replaces Symphonia's codec registry and audio buffers.
#![no_std]
#![forbid(unsafe_code)]
#![allow(clippy::all)]
#![allow(dead_code)]
extern crate alloc;

pub mod bit;
mod codebooks;
mod common;
mod cpe;
mod dsp;
mod fft;
mod ics;
mod mdct;
mod window;

use alloc::vec::Vec;
use bit::{BitReaderLtr, FiniteBitStream, ReadBitsLtr};
use common::*;
use errors::{unsupported_error, Result};

pub(crate) const MAX_SIZE: usize = 1 << 16;
/// Samples per channel in every packet.
pub const FRAME: usize = 1024;

/// The few names the original files expect from the standard library.
#[doc(hidden)]
pub mod std {
    pub use alloc::collections;
    pub use core::{cmp, convert, f32, f64, fmt, mem, num};
    pub mod io {
        #[derive(Debug, Clone, Copy)]
        pub struct Error(pub &'static str);
        impl Error {
            pub fn other(why: &'static str) -> Self {
                Error(why)
            }
        }
        pub type Result<T> = core::result::Result<T, Error>;
    }
}

pub mod errors {
    #[derive(Debug, Clone, Copy)]
    pub enum Error {
        Decode(&'static str),
        Unsupported(&'static str),
    }
    impl From<crate::std::io::Error> for Error {
        fn from(e: crate::std::io::Error) -> Self {
            Error::Decode(e.0)
        }
    }
    pub type Result<T> = core::result::Result<T, Error>;
    pub fn decode_error<T>(why: &'static str) -> Result<T> {
        Err(Error::Decode(why))
    }
    pub fn unsupported_error<T>(why: &'static str) -> Result<T> {
        Err(Error::Unsupported(why))
    }
}

#[doc(hidden)]
pub mod prelude {
    pub use alloc::{boxed::Box, vec, vec::Vec};
    /// Float functions that live in `std`, from libm.
    pub trait Float: Sized {
        fn sin(self) -> Self;
        fn cos(self) -> Self;
        fn sqrt(self) -> Self;
        fn tan(self) -> Self;
        fn powf(self, e: Self) -> Self;
        fn powi(self, e: i32) -> Self;
        fn sin_cos(self) -> (Self, Self);
    }
    impl Float for f32 {
        fn sin(self) -> f32 { libm::sinf(self) }
        fn cos(self) -> f32 { libm::cosf(self) }
        fn sqrt(self) -> f32 { libm::sqrtf(self) }
        fn tan(self) -> f32 { libm::tanf(self) }
        fn powf(self, e: f32) -> f32 { libm::powf(self, e) }
        fn powi(self, e: i32) -> f32 { libm::powf(self, e as f32) }
        fn sin_cos(self) -> (f32, f32) { libm::sincosf(self) }
    }
    impl Float for f64 {
        fn sin(self) -> f64 { libm::sin(self) }
        fn cos(self) -> f64 { libm::cos(self) }
        fn sqrt(self) -> f64 { libm::sqrt(self) }
        fn tan(self) -> f64 { libm::tan(self) }
        fn powf(self, e: f64) -> f64 { libm::pow(self, e) }
        fn powi(self, e: i32) -> f64 { libm::pow(self, e as f64) }
        fn sin_cos(self) -> (f64, f64) { libm::sincos(self) }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Complex<T> {
    pub re: T,
    pub im: T,
}
impl<T> Complex<T> {
    pub fn new(re: T, im: T) -> Self {
        Complex { re, im }
    }
}
impl Complex<f32> {
    pub fn conj(self) -> Self {
        Complex::new(self.re, -self.im)
    }
}
impl core::ops::Add for Complex<f32> {
    type Output = Self;
    fn add(self, o: Self) -> Self { Complex::new(self.re + o.re, self.im + o.im) }
}
impl core::ops::Sub for Complex<f32> {
    type Output = Self;
    fn sub(self, o: Self) -> Self { Complex::new(self.re - o.re, self.im - o.im) }
}
impl core::ops::Mul for Complex<f32> {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Complex::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AudioObjectType {
    Lc,
    Main,
    Ltp,
    Ssr,
}

pub(crate) struct Planes([Vec<f32>; 2]);
impl Planes {
    pub fn plane_mut(&mut self, ch: usize) -> Option<&mut [f32]> {
        self.0.get_mut(ch).map(|p| &mut p[..])
    }
}

const RATES: [u32; 13] =
    [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

pub struct Decoder {
    pub rate: u32,
    pub channels: usize,
    pairs: Vec<cpe::ChannelPair>,
    dsp: dsp::Dsp,
    bands: GASubbandInfo,
    buf: Planes,
}

impl Decoder {
    /// `config` is the AudioSpecificConfig from the file's `esds` box.
    pub fn new(config: &[u8]) -> Result<Self> {
        let mut bs = BitReaderLtr::new(config);
        let kind = bs.read_bits_leq32(5)?;
        if kind != 2 {
            return unsupported_error("this kind of AAC is not supported");
        }
        let rate = match bs.read_bits_leq32(4)? as usize {
            15 => bs.read_bits_leq32(24)?,
            i if i < RATES.len() => RATES[i],
            _ => return unsupported_error("unknown sample rate"),
        };
        let channels = bs.read_bits_leq32(4)? as usize;
        if !(1..=2).contains(&channels) {
            return unsupported_error("only mono and stereo are supported");
        }
        if bs.read_bool()? {
            return unsupported_error("960-sample AAC is not supported");
        }
        Ok(Decoder {
            rate,
            channels,
            pairs: Vec::new(),
            dsp: dsp::Dsp::new(),
            bands: GASubbandInfo::find(rate),
            buf: Planes([alloc::vec![0.0; FRAME], alloc::vec![0.0; FRAME]]),
        })
    }

    /// Forget the last packet, after a jump.
    pub fn reset(&mut self) {
        for p in &mut self.pairs {
            p.reset();
        }
    }

    /// Decodes one packet to left and right (the same twice, if mono).
    /// On an error the output is silence and the next packet can still play.
    pub fn decode(&mut self, packet: &[u8]) -> (Result<()>, &[f32], &[f32]) {
        for p in &mut self.buf.0 {
            p.fill(0.0);
        }
        let done = self.packet(packet);
        if done.is_err() {
            for p in &mut self.buf.0 {
                p.fill(0.0);
            }
        }
        let l = &self.buf.0[0][..];
        (done, l, if self.channels == 1 { l } else { &self.buf.0[1][..] })
    }

    fn pair(&mut self, n: usize, channel: usize, pair: bool) -> Result<()> {
        validate!(channel + (pair as usize) < self.channels);
        if self.pairs.len() <= n {
            self.pairs.push(cpe::ChannelPair::new(pair, channel, self.bands));
        } else {
            validate!(self.pairs[n].channel == channel && self.pairs[n].is_pair == pair);
        }
        Ok(())
    }

    fn packet(&mut self, data: &[u8]) -> Result<()> {
        let mut bs = BitReaderLtr::new(data);
        let (mut n, mut ch) = (0, 0);
        while bs.bits_left() > 3 {
            match bs.read_bits_leq32(3)? {
                id @ (0 | 1 | 3) => {
                    let _tag = bs.read_bits_leq32(4)?;
                    self.pair(n, ch, id == 1)?;
                    if id == 1 {
                        self.pairs[n].decode_ga_cpe(&mut bs, AudioObjectType::Lc)?;
                    } else {
                        self.pairs[n].decode_ga_sce(&mut bs, AudioObjectType::Lc)?;
                    }
                    n += 1;
                    ch += 1 + (id == 1) as usize;
                }
                2 => return unsupported_error("coupling channel"),
                4 => {
                    let _tag = bs.read_bits_leq32(4)?;
                    let align = bs.read_bool()?;
                    let mut count = bs.read_bits_leq32(8)?;
                    if count == 255 {
                        count += bs.read_bits_leq32(8)?;
                    }
                    if align {
                        bs.realign();
                    }
                    bs.ignore_bits(count * 8)?;
                }
                5 => return unsupported_error("program config"),
                6 => {
                    let mut count = bs.read_bits_leq32(4)?;
                    if count == 15 {
                        count += bs.read_bits_leq32(8)? - 1;
                    }
                    bs.ignore_bits(count * 8)?;
                }
                _ => break,
            }
        }
        let rate = GASubbandInfo::find_idx(self.rate);
        for p in &mut self.pairs[..n] {
            p.synth_audio(&mut self.dsp, &mut self.buf, rate);
        }
        Ok(())
    }
}
