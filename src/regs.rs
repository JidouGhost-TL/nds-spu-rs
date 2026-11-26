//! Sound register map and bit fields.
//!
//! Register names, addresses and fields follow the official NITRO hardware definitions
//! (NitroSDK `include/nitro/hw/ARM7/ioreg_SND.h`: `SOUNDxCNT`, `SOUNDxSAD`, `SOUNDxTMR`,
//! `SOUNDxPNT`, `SOUNDxLEN`, `SOUNDCNT`, `SOUNDBIAS`, `SNDCAPxCNT`, `SNDCAPxDAD`,
//! `SNDCAPxLEN`) and the NITRO Programming Manual, chapter 13. Only the layout is taken
//! from there; no SDK code.

/// First sound register (`SOUND0CNT`).
pub const BASE: u32 = 0x0400_0400;
/// Bytes covered by [`crate::Hardware::registers`]: 16 channels x 16 bytes, `SOUNDCNT`,
/// `SOUNDBIAS` and the two capture units (`0x04000400..0x04000520`).
pub const LEN: usize = 0x120;
/// Bytes of one channel's register block.
pub const CHANNEL_STRIDE: u32 = 0x10;
/// Number of channels.
pub const CHANNELS: usize = 16;

/// Offset of `SOUNDxCNT` inside a channel block.
pub const CNT: u32 = 0x0;
/// Offset of `SOUNDxSAD` (source address) inside a channel block.
pub const SAD: u32 = 0x4;
/// Offset of `SOUNDxTMR` (timer reload, 16 bits) inside a channel block.
pub const TMR: u32 = 0x8;
/// Offset of `SOUNDxPNT` (loop start, words) inside a channel block.
pub const PNT: u32 = 0xA;
/// Offset of `SOUNDxLEN` (loop length, words, 22 bits) inside a channel block.
pub const LEN_REG: u32 = 0xC;

/// `SOUNDCNT` (master control) address.
pub const SOUNDCNT: u32 = 0x0400_0500;
/// `SOUNDBIAS` address.
pub const SOUNDBIAS: u32 = 0x0400_0504;
/// `SNDCAP0CNT` address (capture 1 follows at +1).
pub const SNDCAP0CNT: u32 = 0x0400_0508;
/// `SNDCAP0DAD` address (capture 1 at +8).
pub const SNDCAP0DAD: u32 = 0x0400_0510;
/// `SNDCAP0LEN` address (capture 1 at +8).
pub const SNDCAP0LEN: u32 = 0x0400_0514;

/// `SOUNDxCNT` volume (`0..=127`), bits 0-6.
pub const CNT_VOLUME_MASK: u32 = 0x7F;
/// `SOUNDxCNT` data shift (volume divider: 0, 1, 2, 4 bits), bits 8-9.
pub const CNT_SHIFT_SHIFT: u32 = 8;
/// `SOUNDxCNT` hold flag, bit 15.
pub const CNT_HOLD: u32 = 1 << 15;
/// `SOUNDxCNT` pan (`0` left .. `64` centre .. `127` right), bits 16-22.
pub const CNT_PAN_SHIFT: u32 = 16;
/// `SOUNDxCNT` PSG duty (`0..=7`), bits 24-26.
pub const CNT_DUTY_SHIFT: u32 = 24;
/// `SOUNDxCNT` repeat mode (0 manual, 1 loop, 2 one-shot), bits 27-28.
pub const CNT_REPEAT_SHIFT: u32 = 27;
/// `SOUNDxCNT` format (0 PCM8, 1 PCM16, 2 IMA-ADPCM, 3 PSG / noise), bits 29-30.
pub const CNT_FORMAT_SHIFT: u32 = 29;
/// `SOUNDxCNT` start / busy flag, bit 31.
pub const CNT_START: u32 = 1 << 31;

/// `SOUNDCNT` master volume (`0..=127`), bits 0-6.
pub const SOUNDCNT_VOLUME_MASK: u16 = 0x7F;
/// `SOUNDCNT` master enable, bit 15.
pub const SOUNDCNT_ENABLE: u16 = 1 << 15;

/// Data shift (volume divider) in bits for the 2-bit `SOUNDxCNT` field: 0, 1, 2 and 4.
pub const DATA_SHIFT: [u32; 4] = [0, 1, 2, 4];

/// Wave format of a channel (`SOUNDxCNT` bits 29-30).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Format {
    /// Signed 8-bit PCM.
    Pcm8,
    /// Signed 16-bit PCM.
    Pcm16,
    /// IMA-ADPCM with the 32-bit header word.
    Adpcm,
    /// PSG rectangle (channels 8-13) or noise (channels 14-15); silence elsewhere.
    PsgNoise,
}

impl Format {
    /// Decode the 2-bit field.
    pub const fn from_bits(bits: u32) -> Self {
        match bits & 3 {
            0 => Format::Pcm8,
            1 => Format::Pcm16,
            2 => Format::Adpcm,
            _ => Format::PsgNoise,
        }
    }
}

/// Repeat mode of a channel (`SOUNDxCNT` bits 27-28).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Repeat {
    /// Manual: the channel keeps reading past the end (modelled as a loop over the whole
    /// sample).
    Manual,
    /// Loop from `PNT` after `PNT + LEN` words.
    Loop,
    /// One-shot: the channel stops (busy clears) after `PNT + LEN` words.
    OneShot,
    /// The reserved value 3 (modelled as one-shot).
    Reserved,
}

impl Repeat {
    /// Decode the 2-bit field.
    pub const fn from_bits(bits: u32) -> Self {
        match bits & 3 {
            0 => Repeat::Manual,
            1 => Repeat::Loop,
            2 => Repeat::OneShot,
            _ => Repeat::Reserved,
        }
    }

    /// Whether the channel stops at the end of its data.
    pub const fn ends(self) -> bool {
        matches!(self, Repeat::OneShot | Repeat::Reserved)
    }
}
