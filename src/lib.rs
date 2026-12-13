//! # nds-spu
//!
//! Pure Rust, zero-dependency model of the **Nintendo DS (NITRO) sound hardware**: the
//! register file at `0x04000400`, sixteen channel generators (signed 8-bit PCM, signed
//! 16-bit PCM and IMA-ADPCM on every channel, the PSG rectangle on channels 8-13 and noise
//! on channels 14-15), the stereo mixer with master volume, a final-step output selector
//! and channel-addition mode, and the two sound capture units.
//!
//! It is the hardware half of a DS audio renderer: a sound driver (the NitroSDK SND
//! sequencer in the companion crate `nitro-sequencer`, or any game's own engine, or a recorded
//! register stream) writes registers; this crate turns them into PCM.
//!
//! ## Sources and accuracy
//!
//! - Register layout and fields: the official NITRO hardware definitions and the NITRO
//!   Programming Manual, chapter 13 (formats, channel/format table, mixer, figure 13-7
//!   bit widths, figure 13-4 and table 13-3 for the output selector and capture).
//! - **Exact** (used as ground truth by `nitro-sequencer`'s byte-exact gate): the register file
//!   as written and the busy flag of one-shot channels, counted in timer clocks
//!   ([`Hardware::advance`]).
//! - **Modelled, not verified against hardware** (no official description beyond the
//!   manual's bit widths and narrative text): sample-and-hold output without
//!   interpolation, the narrowing shifts of the mixer, the pan law (`127 - pan` / `pan`),
//!   the PSG duty pattern, the noise generator (a 15-bit maximal-length shift register,
//!   polynomial `x^15 + x^14 + 1`), the final-step output selector and channel-addition
//!   mode ([`regs::SOUNDCNT_LOUT_SHIFT`] / `_ROUT_SHIFT` / [`regs::SOUNDCNT_MIX_CH1`] /
//!   `_MIX_CH3`), and most of sound capture ([`Hardware::render_with_capture`]: which
//!   source the `IN` bit selects, modelled; the capture clock, the pre/post-master-volume
//!   tap point and bit 0 of `SNDCAPxCNT`, undocumented and our own choice). See the
//!   crate's README for the full accuracy table and what each one was cross-checked
//!   against.
//! - **Not modelled at all**: the hold flag (`SOUNDxCNT` bit 15); no description of it
//!   survives in the manual we have.
//!
//! ## Quickstart
//!
//! ```rust
//! use nds_spu::{Hardware, Memory, regs};
//!
//! // a 16-sample PCM8 ramp at 0x02000000, looped
//! let mut mem = Memory::new();
//! let wave: Vec<u8> = (0..16).map(|i| (i * 8) as u8).collect();
//! mem.map(0x0200_0000, &wave);
//!
//! let mut hw = Hardware::new();
//! hw.write16(regs::SOUNDCNT, 0x807F); // enable, master volume 127
//! let ch = regs::BASE;               // channel 0
//! hw.write32(ch + regs::SAD, 0x0200_0000);
//! hw.write16(ch + regs::TMR, 0xFE00); // 16_756_991 / 512 Hz
//! hw.write16(ch + regs::PNT, 0);
//! hw.write32(ch + regs::LEN_REG, 4); // 4 words = 16 samples
//! // volume 127, pan 64, loop, PCM8, start
//! hw.write32(ch + regs::CNT, 0x7F | 64 << 16 | 1 << 27 | 1 << 31);
//!
//! let mut out = Vec::new();
//! hw.render(&mem, 512 * 64, &mut |l, r| out.push((l, r)));
//! assert_eq!(out.len(), 64);
//! assert!(out.iter().any(|&(l, _)| l != 0));
//! ```

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(feature = "alloc")]
extern crate alloc;

pub mod adpcm;
pub mod bus;
pub mod hardware;
pub mod regs;

pub use adpcm::AdpcmState;
pub use bus::Bus;
pub use bus::BusMut;
#[cfg(feature = "alloc")]
pub use bus::Memory;
pub use hardware::{
    Capture, Channel, Hardware, RegWrite, BUS_CLOCK_HZ, OUTPUT_PERIOD, OUTPUT_RATE_FRACTION,
    OUTPUT_RATE_HZ, TIMER_CLOCK_HZ,
};
