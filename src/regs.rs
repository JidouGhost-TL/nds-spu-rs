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
/// `SNDCAP0CNT` address.
pub const SNDCAP0CNT: u32 = 0x0400_0508;
/// `SNDCAP1CNT` address.
pub const SNDCAP1CNT: u32 = 0x0400_0509;
/// `SNDCAP0DAD` address.
pub const SNDCAP0DAD: u32 = 0x0400_0510;
/// `SNDCAP0LEN` address.
pub const SNDCAP0LEN: u32 = 0x0400_0514;
/// `SNDCAP1DAD` address.
pub const SNDCAP1DAD: u32 = 0x0400_0518;
/// `SNDCAP1LEN` address.
pub const SNDCAP1LEN: u32 = 0x0400_051C;

/// Bits of `SOUNDxSAD` and `SNDCAPxDAD` this model uses as the address: bits 2-26 (a
/// word-aligned address inside the 27-bit field; the two low bits are ignored).
pub const ADDRESS_MASK: u32 = 0x07FF_FFFC;
/// Bits of `SOUNDxLEN` that hold the length: bits 0-21.
pub const LEN_MASK: u32 = 0x3F_FFFF;

/// `SOUNDxCNT` volume (`0..=127`), bits 0-6.
pub const CNT_VOLUME_MASK: u32 = 0x7F;
/// `SOUNDxCNT` data shift (volume divider: 0, 1, 2, 4 bits), bits 8-9.
pub const CNT_SHIFT_SHIFT: u32 = 8;
/// `SOUNDxCNT` hold flag, bit 15.
pub const CNT_HOLD: u32 = 1 << 15;
/// `SOUNDxCNT` pan (`0` left .. `64` centre .. `127` right), bits 16-22.
pub const CNT_PAN_SHIFT: u32 = 16;
/// Mask of the pan field after shifting by [`CNT_PAN_SHIFT`].
pub const CNT_PAN_MASK: u32 = 0x7F;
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
/// `SOUNDCNT` final-step output selector, left side (`0` mixer, `1` channel 1, `2`
/// channel 3, `3` channel 1 + channel 3; NITRO Programming Manual 13.2.2, figure 13-4 and
/// the "Caution 1/2" text), bits 8-9.
pub const SOUNDCNT_LOUT_SHIFT: u16 = 8;
/// Mask of [`SOUNDCNT_LOUT_SHIFT`].
pub const SOUNDCNT_LOUT_MASK: u16 = 0x0300;
/// `SOUNDCNT` final-step output selector, right side (same encoding as
/// [`SOUNDCNT_LOUT_SHIFT`]), bits 10-11.
pub const SOUNDCNT_ROUT_SHIFT: u16 = 10;
/// Mask of [`SOUNDCNT_ROUT_SHIFT`].
pub const SOUNDCNT_ROUT_MASK: u16 = 0x0C00;
/// `SOUNDCNT` channel 1 addition mode: channel 1's pan-stage output stops feeding the
/// mixer and is added to channel 0's instead (the "channel adder", manual Table 13-3 /
/// Caution 2-3), bit 12.
pub const SOUNDCNT_MIX_CH1: u16 = 1 << 12;
/// `SOUNDCNT` channel 3 addition mode, channel 3 into channel 2 (same as
/// [`SOUNDCNT_MIX_CH1`]), bit 13.
pub const SOUNDCNT_MIX_CH3: u16 = 1 << 13;
/// `SOUNDCNT` master enable, bit 15.
pub const SOUNDCNT_ENABLE: u16 = 1 << 15;

/// `SNDCAP0CNT` / `SNDCAP1CNT` enable (also the busy flag: cleared by hardware when a
/// one-shot capture reaches `SNDCAPxLEN`), bit 7.
pub const CAPCNT_ENABLE: u8 = 1 << 7;
/// `SNDCAP0CNT` / `SNDCAP1CNT` data format, bit 3: `0` PCM16, `1` PCM8. The polarity
/// follows the official `SNDCaptureFormat` enum (`SND_CAPTURE_FORMAT_PCM16` = 0,
/// `SND_CAPTURE_FORMAT_PCM8` = 1, `nitro/snd/common/capture.h`) together with our own
/// decompile of a retail title's `SND_SetupCapture`, which writes
/// `out | format << 3 | (loopFlag == 0) << 2 | in << 1`.
pub const CAPCNT_FORMAT_PCM8: u8 = 1 << 3;
/// `SNDCAP0CNT` / `SNDCAP1CNT` repeat, bit 2: `0` loop back to `SNDCAPxDAD`, `1` one-shot
/// (stop and clear the enable bit after `SNDCAPxLEN` words). Same sources as
/// [`CAPCNT_FORMAT_PCM8`]: `SND_CAPTURE_REPEAT_YES` = 0, and the retail setup function
/// stores `loopFlag == 0` here.
pub const CAPCNT_ONE_SHOT: u8 = 1 << 2;
/// `SNDCAP0CNT` / `SNDCAP1CNT` capture source (named `IN` in the official register
/// layout): `0` the left (capture 0) / right (capture 1) mixer output, `1` channel 0's
/// (capture 0) / channel 2's (capture 1) own output, added with channel 1 / 3 when
/// [`SOUNDCNT_MIX_CH1`] / [`SOUNDCNT_MIX_CH3`] is set (manual 13.1.5 and 13.2.2's "Channel
/// Addition and Capture Configuration"), bit 1.
pub const CAPCNT_SOURCE_CHANNEL: u8 = 1 << 1;
/// `SNDCAP0CNT` / `SNDCAP1CNT` bit 0 (named `OUT` in the official register layout). No
/// textual description of this bit survives in the manual we have; it is stored but has no
/// modelled effect here.
pub const CAPCNT_OUT_UNDOCUMENTED: u8 = 1 << 0;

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
