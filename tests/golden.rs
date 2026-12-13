//! External golden corpus: register-stream goldens produced by `nitro-sequencer`'s
//! `snd_replay` example, itself gated byte-exact against the retail NitroSDK ARM7 SND
//! driver (run in Unicorn; see `nitro-sequencer`'s README, "Golden test methodology").
//!
//! Each golden is a directory of 4 files (the `snd_replay <out>` prefix, here `x`):
//! `x.stream` (the register writes per tick: `u32` tick count, then per tick `u16` write
//! count, `u16` 0, and per write `u8` size, `u8` 0, `u16` offset from `0x04000400`, `u32`
//! value), `x.data` (the sample data the writes' source addresses point into, placed at
//! address 0 here), and `x.regs` (one 0x120-byte register-file snapshot per tick, taken
//! right after that tick's writes and before its time advance).
//!
//! This test replays *only* the register writes -- no sequencer, no driver logic, nothing
//! from `nitro-sequencer` at all -- through a bare [`Hardware`] and checks the resulting
//! `registers()` against `x.regs`. Because `nitro-sequencer` is itself gated byte-exact
//! against the retail driver, a match here is a real (if one-step-removed)
//! hardware-accuracy check of this crate's own timing, busy-flag and format-decode logic:
//! PCM8, PCM16, IMA-ADPCM and manual/loop/one-shot repeat, as real NitroSDK games drive
//! them. It cannot exercise PSG/noise, the final-step output selector, channel addition or
//! sound capture: no retail NitroSDK sequencer drives those (see the crate's README,
//! "Golden testing", for how those are instead covered).
//!
//! The corpus lives outside this repository; set `NDS_SPU_GOLDEN_DIR` to a directory of
//! golden subdirectories (each holding `x.stream`/`x.data`/`x.regs`) to run this test, or
//! it skips. Set `NDS_SPU_GOLDEN_REQUIRED=1` to make a missing/empty corpus a failure.

use nds_spu::{regs, Hardware, Memory};
use std::path::Path;

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// One driver tick's worth of sound-timer clocks (`nitro_sequencer::TICK_TIMER_CLOCKS`,
/// duplicated here since this crate does not depend on that one): 2,728 OS ticks of the
/// SND alarm period, at the bus clock / 2.
const TICK_TIMER_CLOCKS: u32 = 87_296;

fn replay_one(dir: &Path) {
    let stream = std::fs::read(dir.join("x.stream"))
        .unwrap_or_else(|e| panic!("{}: x.stream: {e}", dir.display()));
    let data = std::fs::read(dir.join("x.data"))
        .unwrap_or_else(|e| panic!("{}: x.data: {e}", dir.display()));
    let golden = std::fs::read(dir.join("x.regs"))
        .unwrap_or_else(|e| panic!("{}: x.regs: {e}", dir.display()));

    let mut mem = Memory::new();
    mem.map(0, &data);
    let mut hw = Hardware::new();

    let ticks = u32le(&stream, 0) as usize;
    assert_eq!(
        golden.len(),
        ticks * regs::LEN,
        "{}: x.regs size does not match x.stream's tick count",
        dir.display()
    );
    let mut pos = 4usize;
    for t in 0..ticks {
        let count = u16le(&stream, pos) as usize;
        pos += 4;
        for _ in 0..count {
            let size = stream[pos];
            let off = u16le(&stream, pos + 2) as u32;
            let val = u32le(&stream, pos + 4);
            pos += 8;
            let addr = regs::BASE + off;
            match size {
                1 => hw.write8(addr, val as u8),
                2 => hw.write16(addr, val as u16),
                4 => hw.write32(addr, val),
                other => panic!("{}: tick {t}: bad write size {other}", dir.display()),
            }
        }
        let want = &golden[t * regs::LEN..(t + 1) * regs::LEN];
        assert_eq!(
            hw.registers().as_slice(),
            want,
            "{}: tick {t}: registers do not match the golden",
            dir.display()
        );
        hw.advance(TICK_TIMER_CLOCKS);
    }
}

#[test]
fn register_streams_replay_byte_exact() {
    let required = std::env::var("NDS_SPU_GOLDEN_REQUIRED").as_deref() == Ok("1");
    let dir = match std::env::var("NDS_SPU_GOLDEN_DIR") {
        Ok(d) => d,
        Err(_) => {
            assert!(
                !required,
                "NDS_SPU_GOLDEN_REQUIRED=1 but NDS_SPU_GOLDEN_DIR is not set"
            );
            eprintln!("NDS_SPU_GOLDEN_DIR not set; skipping the external golden corpus");
            return;
        }
    };
    let mut n = 0;
    for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{dir}: {e}")) {
        let entry = entry.unwrap();
        if !entry.path().is_dir() {
            continue;
        }
        if !entry.path().join("x.stream").exists() {
            continue;
        }
        replay_one(&entry.path());
        n += 1;
    }
    if required {
        assert!(n > 0, "{dir}: no golden subdirectories found");
    } else if n == 0 {
        eprintln!("{dir}: no golden subdirectories found; nothing to check");
    } else {
        eprintln!("{dir}: {n} golden stream(s) replayed byte-exact");
    }
}
