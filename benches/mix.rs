//! Timing of the per-sample path, no external harness (`cargo bench`).
//!
//! Renders 60 seconds of output for three loads and prints output samples per second and
//! the ratio to real time (the hardware rate, 33,513,982 / 1024 = about 32,728.5 Hz). The
//! FNV-1a hash of the output is printed too, so a change that is meant to be a pure
//! speed-up can be checked for identical output.

use std::time::Instant;

use nds_spu::{regs, Hardware, Memory, OUTPUT_PERIOD, OUTPUT_RATE_FRACTION};

const WAVE: u32 = 0x0200_0000;
const SECONDS: u32 = 60;

fn start(hw: &mut Hardware, ch: u32, cnt: u32, tmr: u16, len: u32) {
    let a = regs::BASE + ch * regs::CHANNEL_STRIDE;
    hw.write32(a + regs::SAD, WAVE);
    hw.write16(a + regs::TMR, tmr);
    hw.write16(a + regs::PNT, 1);
    hw.write32(a + regs::LEN_REG, len);
    hw.write32(a + regs::CNT, cnt | regs::CNT_START);
}

fn memory() -> Memory {
    // 4 KiB of deterministic bytes: valid as PCM8, PCM16 and (after the header word) ADPCM
    let mut x = 0x1234_5678u32;
    let mut wave: Vec<u8> = (0..4096)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect();
    wave[..4].copy_from_slice(&0u32.to_le_bytes());
    let mut mem = Memory::new();
    mem.map(WAVE, &wave);
    mem
}

/// `format`: 0 PCM8, 1 PCM16, 2 ADPCM, 3 PSG/noise, or `None` for a mix of all of them.
fn setup(channels: u32, format: Option<u32>) -> Hardware {
    let mut hw = Hardware::new();
    hw.write16(regs::SOUNDCNT, regs::SOUNDCNT_ENABLE | 127);
    for ch in 0..channels {
        let fmt = format.unwrap_or(if ch >= 8 { 3 } else { ch % 3 });
        // loop, volume 100, pan spread; timers around 22 kHz, different per channel
        let cnt = 100 | (ch * 8) << regs::CNT_PAN_SHIFT | 1 << regs::CNT_REPEAT_SHIFT | fmt << 29;
        start(&mut hw, ch, cnt, (0x1_0000 - 760 - ch * 7) as u16, 1023);
    }
    hw
}

fn run(name: &str, mut hw: Hardware, mem: &Memory, capture: bool) {
    let rate = f64::from(OUTPUT_RATE_FRACTION.0) / f64::from(OUTPUT_RATE_FRACTION.1);
    let frames = (rate * f64::from(SECONDS)) as u32;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut n = 0u64;
    let mut sink = |l: i16, r: i16| {
        for b in l.to_le_bytes().into_iter().chain(r.to_le_bytes()) {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        n += 1;
    };
    let mut mem = mem.clone();
    let t = Instant::now();
    // one driver-tick-sized slice at a time, as a sequencer would call it
    let mut left = frames;
    while left > 0 {
        let chunk = left.min(170);
        if capture {
            hw.render_with_capture(&mut mem, chunk * OUTPUT_PERIOD, &mut sink);
        } else {
            hw.render(&mem, chunk * OUTPUT_PERIOD, &mut sink);
        }
        left -= chunk;
    }
    let dt = t.elapsed().as_secs_f64();
    let per_sec = n as f64 / dt;
    println!(
        "{name:<28} {:>12.0} samples/s  {:>7.1}x real time  fnv1a {hash:016x}",
        per_sec,
        per_sec / rate
    );
}

fn main() {
    let mem = memory();
    run("idle (0 channels)", setup(0, None), &mem, false);
    run("1 channel, PCM16", setup(1, Some(1)), &mem, false);
    run("16 channels, PCM8", setup(16, Some(0)), &mem, false);
    run("16 channels, ADPCM", setup(16, Some(2)), &mem, false);
    run("16 channels, mixed + PSG", setup(16, None), &mem, false);
    let mut hw = setup(16, None);
    hw.write32(regs::SNDCAP0DAD, WAVE + 0x800);
    hw.write16(regs::SNDCAP0LEN, 64);
    hw.write8(regs::SNDCAP0CNT, regs::CAPCNT_ENABLE);
    hw.write32(regs::SNDCAP1DAD, WAVE + 0xC00);
    hw.write16(regs::SNDCAP1LEN, 64);
    hw.write8(regs::SNDCAP1CNT, regs::CAPCNT_ENABLE);
    run("16 channels + 2 captures", hw, &mem, true);
}
