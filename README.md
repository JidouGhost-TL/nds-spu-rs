# nds-spu

**Pure Rust, zero-dependency model of the Nintendo DS (NITRO) sound hardware: the register file, sixteen channel generators and the stereo mixer.**

[![License](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue.svg)](#license)
[![no_std](https://img.shields.io/badge/no__std-compatible-success.svg)](#features)

> **Looking for a ready-to-use CLI?** `ndskit audio render game.nds -o bgm.wav` plays NITRO-Composer sequences through this crate and the companion driver crate **nitro-sequencer**, as part of the **ndskit** toolkit.

The DS has one sound unit on the sub-processor bus: sixteen channels that play signed 8-bit PCM, signed 16-bit PCM or IMA-ADPCM from memory (channels 8-13 can also play a PSG rectangle wave, channels 14-15 white noise), a left and a right mixer with a final-step output selector and channel-addition mode, master volume and two capture units. Every DS sound engine ends in the same registers at `0x04000400`. `nds-spu` is that unit: a sound driver writes registers, `nds-spu` turns them into PCM.

It is the hardware half of a DS audio renderer. The NitroSDK SND sequencer is emulated by **nitro-sequencer**; a game with its own engine, a recorded register stream or a test program can drive this crate directly.

---

## Features

- **Zero dependencies**: `[dependencies]` is empty.
- **`#![no_std]`**: `default = ["std"]`, `std = ["alloc"]`, `alloc = []`; the hardware itself needs no allocator (`Memory`, the sparse address space, needs `alloc`).
- **`#![forbid(unsafe_code)]`**.
- **Register-exact storage**: byte, halfword and word writes are stored as written; `registers()` returns the 0x120-byte block `0x04000400..0x04000520`, busy flags included.
- **Exact one-shot timing**: channel position is counted in sound-timer clocks (bus clock / 2), so the busy flag of a one-shot channel drops at the same timer clock whether you only advance time (`advance`) or also mix (`render`).
- **All channel formats**: PCM8, PCM16, IMA-ADPCM (header word, low nibble first, loop-start state restored on repeat), PSG duty 0-7, noise; manual / loop / one-shot repeat modes.
- **Mixer** with the bit widths of the NITRO Programming Manual's block diagram: sample 20 bits into the volume stage, 27 bits after volume, 24 bits after pan, 28-bit mixer sum, 16 bits after master volume. Output at the hardware rate, 33,513,982 / 1024 = 32,728.5 Hz (`OUTPUT_RATE_FRACTION`).
- **Final-step output selector and channel addition** (`SOUNDCNT` `LOUT`/`ROUT`/`MIX_CH1`/`MIX_CH3`): channel 1 and channel 3 can bypass the mixer entirely as the final left/right output, or add into channel 0 / channel 2 instead of the mixer (manual 13.2.2's "Channel Addition and Capture Configuration").
- **Sound capture 0 and 1** (`SNDCAP0CNT`/`SNDCAP1CNT`, `render_with_capture`): PCM8 or PCM16, one-shot or loop, from the mixer or the channel adder, written into any `BusMut` memory, clocked by channel 1's / channel 3's timer.
- **Register-write log** (`log_writes`/`take_writes`, `alloc`): every `write8`/`write16`/`write32` since the last call, address/size/value in order, for replaying a captured register stream on other hardware or against a golden.

---

## Quickstart

```rust
use nds_spu::{regs, Hardware, Memory};

let mut mem = Memory::new();
let wave: Vec<u8> = (0..16).map(|i| (i * 8) as u8).collect();
mem.map(0x0200_0000, &wave);

let mut hw = Hardware::new();
hw.write16(regs::SOUNDCNT, 0x807F); // enable, master volume 127
let ch = regs::BASE;               // channel 0
hw.write32(ch + regs::SAD, 0x0200_0000);
hw.write16(ch + regs::TMR, 0xFE00);
hw.write32(ch + regs::LEN_REG, 4); // 4 words = 16 PCM8 samples
hw.write32(ch + regs::CNT, 0x7F | 64 << 16 | 1 << 27 | 1 << 31); // vol 127, pan 64, loop, start

let mut out = Vec::new();
hw.render(&mem, 512 * 64, &mut |l, r| out.push((l, r))); // 64 output samples
```

---

## Accuracy, honestly

| Part | Status | Source |
| --- | --- | --- |
| Register layout, fields, formats, channel/format restrictions | from the documentation | NITRO Programming Manual ch. 13; official `ioreg_SND.h` layout (field names, shifts and sizes only; no SDK code) |
| Busy flag of one-shot channels (timer-clock count, end after `PNT + LEN` words) | **exact by construction, shared with the golden harness** | manual timer clock; the nitro-sequencer golden gate depends on it |
| Sample-and-hold output, no interpolation | modelled | not documented |
| Narrowing shifts in the mixer (truncation), pan law `127 - pan` / `pan` | modelled | bit widths from figure 13-7 only |
| PSG duty pattern (table 13-1: 12.5% through 87.5% for duty 0-6; duty 7 has no listed waveform) | modelled (duty 7 = duty 6) | manual table 13-1 names the ratios, not the bit sequence within a step |
| Noise generator (15-bit LFSR, `x^15 + x^14 + 1`, seed `0x7FFF`) | modelled, formula-checked | the manual says noise "has no configurable items"; the LFSR is independently verified maximal-length (returns to the seed after exactly `2^15 - 1` shifts, `tests/unit.rs`) but its exact tap bits are not documented |
| ADPCM clamp `-0x7FFF..=0x7FFF`, loop-start predictor/index reload | modelled | IMA recommendation as named by the manual; the reload is cross-checked against the retail driver (see below) |
| Final-step output selector (`LOUT`/`ROUT`) and channel addition (`MIX_CH1`/`MIX_CH3`) | modelled from the register layout and the manual's narrative (13.2.2, table 13-3, "Caution 1/2/3") | `ioreg_SND.h` field positions; no bit-exact confirmation |
| Sound capture (`SNDCAP0CNT`/`SNDCAP1CNT`, `SNDCAPxDAD`, `SNDCAPxLEN`) | modelled, **partially** | `IN` (source: mixer vs. channel adder), `FORMAT` (bit 3: `0` PCM16, `1` PCM8) and `REPEAT` (bit 2: `0` loop, `1` one-shot) follow the register layout, the official `SNDCaptureFormat`/`SNDCaptureRepeat` enum values and our own decompile of a retail `SND_SetupCapture` (an earlier version had both bits inverted); the exact tap point (pre- or post-master-volume; modelled pre), which side of a channel's pan split a channel-adder capture reads, and bit 0 (named `OUT` in the layout, no surviving textual description) are **not** documented anywhere we have and are our own modelling choices. The capture clock is channel 1's (capture 0) or channel 3's (capture 1) timer, per the official `SND_SetupCapture` reference; the sampled value is the source as it stands when that timer fires |
| Hold flag (`SOUNDxCNT` bit 15) | registers stored, not rendered | no textual description of this bit survives in the manual we have |

Nothing here was measured on hardware. Where we compared against an emulator, that emulator is a behaviour reference, not ground truth.

---

## Golden testing

`Hardware::log_writes(true)` / `take_writes()` record every register write in program order (address, size, value); replaying that log into a fresh `Hardware` (plus the sample data the writes' `SAD`/`SNDCAPxDAD` pointers reference, at the same addresses, through a `Bus`) reproduces the same channel and mixer state deterministically. That is the basis of our golden testing: a register-write stream plus a `registers()` (and, for capture, memory-contents) snapshot per tick is a byte-exact fixture that does not depend on this crate's internals, only on its public register interface.

The streams themselves come from two references, outside this repository (an external corpus, never samples or golden hashes committed here):

- **The retail NitroSDK ARM7 SND driver**, run tick-by-tick in Unicorn against real titles' own driver code (the `nitro-sequencer` crate's methodology; see its README). Because `nitro-sequencer` is itself gated byte-exact against that driver over a corpus of retail sequences, replaying *only* the register writes it logs (via `nds_spu::Hardware::log_writes`) through a bare `Hardware` -- with no sequencer logic at all -- and checking the resulting `registers()` stream reproduces its own golden is a real, if one-step-removed, hardware-accuracy check of this crate's own timing, busy-flag and format-decode logic (PCM8/PCM16/ADPCM, loop/one-shot/manual repeat, the ADPCM loop-state reload). It cannot exercise PSG/noise channels, the final-step output selector, channel addition or sound capture: no retail NitroSDK sequencer drives those.
- **DeSmuME**, an emulator and a behaviour reference, not hardware ground truth (see `ds-research/scripts/snd_xcheck.py`: a minimal NDS image replays a register-write stream at real hardware timing, DeSmuME's core WAV output is captured, and compared by cross-correlation to this crate's own render of the same stream). It *can* exercise PSG/noise, the output selector and channel addition (anything audible); it cannot cross-check sound capture this way, since capture writes to memory rather than to the speaker. Known disagreements: DeSmuME's final output is about 24 dB louder than this crate's (a scale choice, not a bug either side has pinned down: this model keeps the manual's 28-bit mixer sum narrowed to 16 bits after master volume, leaving headroom for 16 full-scale channels); PCM waveform correlation is 0.84-0.95 on ordinary channels but only around 0.45 on a PSG/noise-only sequence, i.e. PSG/noise is where the two references disagree the most.

---

## License

Licensed under either of:
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))
