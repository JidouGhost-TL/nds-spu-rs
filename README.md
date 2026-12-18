# nds-spu

**Pure Rust, zero-dependency model of the Nintendo DS (NITRO) sound hardware: the register file, sixteen channel generators and the stereo mixer.**

[![License](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue.svg)](#license)
[![no_std](https://img.shields.io/badge/no__std-compatible-success.svg)](#features)

> **Where it is used:** the audio renderer of the **ndskit** toolkit plays NITRO-Composer sequences through this crate and the companion driver crate **nitro-sequencer**.

The DS has one sound unit on the sub-processor bus: sixteen channels that play signed 8-bit PCM, signed 16-bit PCM or IMA-ADPCM from memory (channels 8-13 can also play a PSG rectangle wave, channels 14-15 white noise), a left and a right mixer with a final-step output selector and channel-addition mode, master volume and two capture units. Every DS sound engine ends in the same registers at `0x04000400`. `nds-spu` is that unit: a sound driver writes registers, `nds-spu` turns them into PCM.

It is the hardware half of a DS audio renderer. The NitroSDK SND sequencer is emulated by **nitro-sequencer**; a game with its own engine, a recorded register stream or a test program can drive this crate directly.

---

## Features

- **Zero dependencies**: `[dependencies]` is empty.
- **`#![no_std]`**: `default = ["std"]`, `std = ["alloc"]`, `alloc = []`; the hardware itself needs no allocator (`Memory`, the sparse address space, needs `alloc`).
- **`#![forbid(unsafe_code)]`**.
- **Register-exact storage**: byte, halfword and word writes are stored as written; `registers()` returns the 0x120-byte block `0x04000400..0x04000520`, busy flags included.
- **One-shot timing by timer clock**: a channel is counted in sound-timer clocks (bus clock / 2), so the busy flag of a one-shot channel drops at the same timer clock whether you only advance time (`advance`) or also mix (`render`), or interleave the two.
- **All channel formats**: PCM8, PCM16, IMA-ADPCM (header word, low nibble first, loop-start state restored on repeat), PSG duty 0-7, noise; manual / loop / one-shot repeat modes.
- **Mixer** with the bit widths of the NITRO Programming Manual's block diagram: sample 20 bits into the volume stage, 27 bits after volume, 24 bits after pan, 28-bit mixer sum, 16 bits after master volume. Output at the hardware rate, 33,513,982 / 1024 = 32,728.5 Hz (`OUTPUT_RATE_FRACTION`).
- **Final-step output selector and channel addition** (`SOUNDCNT` `LOUT`/`ROUT`/`MIX_CH1`/`MIX_CH3`): channel 1 and channel 3 can bypass the mixer entirely as the final left/right output, or add into channel 0 / channel 2 instead of the mixer (manual 13.2.2's "Channel Addition and Capture Configuration").
- **Sound capture 0 and 1** (`SNDCAP0CNT`/`SNDCAP1CNT`, `render_with_capture`): PCM8 or PCM16, one-shot or loop, from the mixer or the channel adder, written into any `BusMut` memory, clocked by channel 1's / channel 3's timer.
- **Register-write log** (`log_writes`/`take_writes`, `alloc`): every `write8`/`write16`/`write32` since the last call, address/size/value in order, for replaying a captured register stream on other hardware or against a golden.

---

## Quickstart

```toml
[dependencies]
nds-spu = "0.1"
# no_std: nds-spu = { version = "0.1", default-features = false }             (no allocator)
#         nds-spu = { version = "0.1", default-features = false, features = ["alloc"] }
```

Minimum supported Rust version: 1.75.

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
| Noise generator (15-bit LFSR, right shift, `x^15 + x^14 + 1`: seed `0x7FFF`, feedback mask `0x6000`, output low when the bit shifted out is 1) | **publicly known hardware behaviour, unit-tested only** | not from Nintendo's SDK documentation, which says only that noise "has no configurable items"; see "Where the noise generator comes from" below |
| ADPCM clamp `-0x7FFF..=0x7FFF`, loop-start predictor/index reload | modelled | IMA recommendation as named by the manual; the reload is cross-checked against the retail driver (see below) |
| Final-step output selector (`LOUT`/`ROUT`) and channel addition (`MIX_CH1`/`MIX_CH3`) | modelled from the register layout and the manual's narrative (13.2.2, table 13-3, "Caution 1/2/3") | `ioreg_SND.h` field positions; no bit-exact confirmation |
| Sound capture (`SNDCAP0CNT`/`SNDCAP1CNT`, `SNDCAPxDAD`, `SNDCAPxLEN`) | modelled, **partially** | `IN` (source: mixer vs. channel adder), `FORMAT` (bit 3: `0` PCM16, `1` PCM8) and `REPEAT` (bit 2: `0` loop, `1` one-shot) follow the register layout, the official `SNDCaptureFormat`/`SNDCaptureRepeat` enum values and our own decompile of a retail title's `SND_SetupCapture`; the exact tap point (pre- or post-master-volume; modelled pre), which side of a channel's pan split a channel-adder capture reads, and bit 0 (named `OUT` in the layout, no surviving textual description) are **not** documented anywhere we have and are our own modelling choices. The capture clock is channel 1's (capture 0) or channel 3's (capture 1) timer, per the official `SND_SetupCapture` reference; the sampled value is the source as it stands when that timer fires |
| Hold flag (`SOUNDxCNT` bit 15) | registers stored, not rendered | no textual description of this bit survives in the manual we have |

Nothing here was measured on hardware. Where we compared against an emulator, that emulator is a behaviour reference, not ground truth.

### Where the noise generator comes from

The noise generator's seed (`0x7FFF`), feedback mask (`0x6000`), shift direction (right) and output polarity (low when the bit shifted out is 1) are publicly known behaviour of the DS sound hardware. They are **not** taken from Nintendo's SDK documentation, which does not document them: the NITRO Programming Manual says only that noise "has no configurable items". We did not derive them, and we did not measure them on a console; this crate uses the publicly known values as they are. They are covered by unit tests only (`tests/unit.rs`: the first 32 output levels, and that the shift register returns to the seed after exactly `2^15 - 1` shifts and not sooner). Those tests show that the code implements these values, not that the values match a console. No retail-driver golden covers noise: none of the sequences in our corpus plays a noise channel.

---

## Limitations

- **A model, not a measurement.** Everything marked "modelled" above is our reading of the manual's block diagram and prose. The noise generator is not even that: its constants are publicly known hardware behaviour that the manual does not document (see above). The output is deterministic and self-consistent; it is not known to be bit-identical to a console.
- **No interpolation, no output filter, no `SOUNDBIAS`.** Output is the raw 16-bit mixer result at the hardware rate (about 32,728.5 Hz, not 32,768 or 44,100); `SOUNDBIAS` is stored and has no effect. Resample it yourself.
- **The hold flag is not rendered**, and bit 0 of `SNDCAPxCNT` has no effect.
- **Writing the start bit while a channel is busy does not restart it**; clear it first.
- **`advance` does not move sample positions.** It keeps the busy flags exact without reading memory. If you `advance` an instance and then `render` it, channels that were already playing continue from the data position the last `render` left. Use one of the two per instance unless you only need the busy flags.
- **Nothing is validated.** As on the hardware, any register value is accepted; out-of-range addresses are ignored (writes) or read 0, and unmapped sample memory reads 0. There is no error type. Methods that take a channel index (`busy`, `cnt`, `channel`) or capture index (`capture`) panic if it is out of range.
- **0.x API.** Minor versions may break the API until 1.0.

## Performance

`cargo bench` renders 60 seconds of output and prints samples per second (plain timing, no external harness). On one core of a desktop x86-64 machine, release profile:

| Load | Output samples/s | vs. real time |
| --- | --- | --- |
| 16 channels, PCM8 | about 5.7 million | about 175x |
| 16 channels, IMA-ADPCM | about 4.2 million | about 130x |
| 16 channels, mixed formats + PSG/noise | about 5.4 million | about 165x |
| the same + both capture units | about 3.0 million | about 90x |

The per-sample path does not allocate and uses integer arithmetic only.

---

## Golden testing

`Hardware::log_writes(true)` / `take_writes()` record every register write in program order (address, size, value); replaying that log into a fresh `Hardware` (plus the sample data the writes' `SAD`/`SNDCAPxDAD` pointers reference, at the same addresses, through a `Bus`) reproduces the same channel and mixer state deterministically. That is the basis of our golden testing: a register-write stream plus a `registers()` snapshot per driver tick is a byte-exact fixture that does not depend on this crate's internals, only on its public register interface.

The fixtures live in an **external corpus**; no samples, streams or golden hashes are committed here. `cargo test` passes without it (the corpus test prints a skip notice). To run it:

```sh
NDS_SPU_GOLDEN_DIR=/path/to/corpus NDS_SPU_GOLDEN_REQUIRED=1 cargo test --test golden
```

`tests/golden.rs` documents the file format. It makes three byte-exact checks per stream:

1. **`advance` against the retail-derived register snapshots.** The streams come from the companion crate `nitro-sequencer`, which is gated byte-exact against the retail NitroSDK ARM7 SND driver (real titles' own driver code, run tick by tick in a CPU emulator; see its README). Replaying only its register writes through a bare `Hardware`, with no sequencer logic at all, and comparing `registers()` every tick is a real, if one-step-removed, check of what a register file can show: the registers as stored, and the tick in which each one-shot channel's busy flag drops.
2. **`render` against the same snapshots**: the mixing path must drop the busy flags in the same ticks.
3. **`render` against a stored PCM render**: a regression pin of the decoders and the mixer on real register streams and real wave data. The stored PCM is this crate's own earlier output. It shows that the output has not changed, not that it is right.

What this does and does not show:

- The snapshots are one per driver tick (87,296 timer clocks, about 5.2 ms), so check 1 and 2 place a channel's end within a tick, not at a timer clock. An end that is a few samples early or late is caught only when it crosses a tick boundary; check 3 and the unit tests catch those.
- The corpus we run at release holds 3 sequences (1,200 ticks, 33 channel starts, 11 one-shot channels that end by themselves), and all of their channels are IMA-ADPCM, one-shot or looped. PCM8, PCM16, manual repeat, PSG and noise are covered by the synthetic unit tests only (`tests/unit.rs`).
- No retail NitroSDK sequencer drives the final-step output selector, channel addition or sound capture, so no such stream can cover them. They have unit tests of the modelled behaviour and nothing else.

Separately, we compared renders by ear and by cross-correlation with **DeSmuME**, an emulator. DeSmuME was used only as a behaviour reference for this output comparison, not as hardware ground truth and not as a source: no DeSmuME code was read into or copied into this crate. For the comparison, a minimal NDS image replays a register-write stream at hardware timing, the emulator's WAV output is captured and compared with this crate's render of the same stream (`examples/replay_raw.rs`). That can exercise PSG/noise, the output selector and channel addition (anything audible); it cannot cross-check sound capture, which writes to memory rather than to the speaker. The comparison is not part of the test suite: nothing in `cargo test` runs DeSmuME or depends on its output. Known disagreements: DeSmuME's final output is about 24 dB louder than this crate's (a scale choice neither side has pinned down: this model keeps the manual's 28-bit mixer sum narrowed to 16 bits after master volume, leaving headroom for 16 full-scale channels); PCM waveform correlation is 0.84-0.95 on ordinary channels but only around 0.45 on a PSG/noise-only sequence, i.e. PSG/noise is where the two disagree the most and where this model is least certain.

---

## License

Licensed under either of:
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))
