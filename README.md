# nds-spu

**Pure Rust, zero-dependency model of the Nintendo DS (NITRO) sound hardware: the register file, sixteen channel generators and the stereo mixer.**

[![License](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue.svg)](#license)
[![no_std](https://img.shields.io/badge/no__std-compatible-success.svg)](#features)

> **Looking for a ready-to-use CLI?** `ndskit audio render game.nds -o bgm.wav` plays NITRO-Composer sequences through this crate and the companion driver crate **nitro-sequencer**, as part of the **ndskit** toolkit.

The DS has one sound unit on the sub-processor bus: sixteen channels that play signed 8-bit PCM, signed 16-bit PCM or IMA-ADPCM from memory (channels 8-13 can also play a PSG rectangle wave, channels 14-15 white noise), a left and a right mixer, master volume and two capture units. Every DS sound engine ends in the same registers at `0x04000400`. `nds-spu` is that unit: a sound driver writes registers, `nds-spu` turns them into PCM.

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
| Register layout, fields, formats, channel/format restrictions | from the documentation | NITRO Programming Manual ch. 13; official `ioreg_SND.h` layout |
| Busy flag of one-shot channels (timer-clock count, end after `PNT + LEN` words) | **exact by construction, shared with the golden harness** | manual timer clock; the nitro-sequencer golden gate depends on it |
| Sample-and-hold output, no interpolation | modelled | not documented |
| Narrowing shifts in the mixer (truncation), pan law `127 - pan` / `pan` | modelled | bit widths from figure 13-7 only |
| PSG duty pattern, noise generator (15-bit LFSR, `x^15 + x^14 + 1`, seed `0x7FFF`) | modelled | the manual gives the duty ratios, not the sequence; noise has "no configurable items" |
| ADPCM clamp `-0x7FFF..=0x7FFF` | modelled | IMA recommendation as named by the manual |
| Output selectors, capture, hold flag | registers stored, not rendered | |

Nothing here was measured on hardware. Where we compared against an emulator, that emulator is a behaviour reference, not ground truth.

---

## License

Licensed under either of:
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))
