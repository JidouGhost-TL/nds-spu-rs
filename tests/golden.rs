//! External golden corpus: register-stream goldens produced by `nitro-sequencer`'s
//! `snd_replay` example, itself gated byte-exact against the retail NitroSDK ARM7 SND
//! driver (run in Unicorn; see `nitro-sequencer`'s README, "Golden test methodology").
//!
//! Each golden is a directory of files with the `snd_replay <out>` prefix, here `x`:
//! `x.stream` (the register writes per tick: `u32` tick count, then per tick `u16` write
//! count, `u16` 0, and per write `u8` size, `u8` 0, `u16` offset from `0x04000400`, `u32`
//! value), `x.data` (the sample data the writes' source addresses point into, placed at
//! address 0 here), `x.regs` (one 0x120-byte register-file snapshot per tick, taken right
//! after that tick's writes and before its time advance) and, optionally, `x.pcm`.
//!
//! Three checks per golden, all byte-exact:
//!
//! 1. **`advance` against `x.regs`.** Only the register writes are replayed -- no
//!    sequencer, no driver logic, nothing from `nitro-sequencer` at all -- through a bare
//!    [`Hardware`], and `registers()` is compared with `x.regs` every tick. Because
//!    `nitro-sequencer` is itself gated byte-exact against the retail driver, a match is a
//!    real (if one-step-removed) check of what a register file can show: the stored
//!    registers and the timer clock at which a one-shot channel's busy flag drops (the
//!    timer period and the data length of the format in use).
//! 2. **`render` against `x.regs`.** The same, with time advanced by [`Hardware::render`]
//!    reading `x.data`: the mixing path must drop busy flags at the same clocks.
//! 3. **`render` against `x.pcm`**, when that file is present: the stereo 16-bit
//!    little-endian output of check 2. `x.pcm` is this crate's *own* earlier output (the
//!    `replay_raw` example), so this is a regression pin of the decoders and the mixer on
//!    real register streams and real wave data, not a comparison with hardware or with the
//!    retail driver (which produces no PCM).
//!
//! What the streams exercise depends on the corpus: only formats and repeat modes that its
//! sequences use. No retail NitroSDK sequencer drives the final-step output selector,
//! channel addition or sound capture, so no such corpus can cover those (see the crate's
//! README, "Golden testing").
//!
//! The corpus lives outside this repository; set `NDS_SPU_GOLDEN_DIR` to a directory of
//! golden subdirectories (each holding `x.stream`/`x.data`/`x.regs`) to run this test, or
//! it skips. Set `NDS_SPU_GOLDEN_REQUIRED=1` to make a missing or empty corpus, or one in
//! which no channel ever ends by itself, a failure.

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

/// What one golden exercised.
#[derive(Default)]
struct Coverage {
    ticks: usize,
    /// Channel starts (busy flag 0 -> 1 between snapshots).
    starts: usize,
    /// Busy flags that dropped during a time advance, not by a register write.
    self_ends: usize,
    /// Output frames compared with `x.pcm`.
    pcm_frames: usize,
}

fn read(dir: &Path, name: &str) -> Vec<u8> {
    std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{}: {name}: {e}", dir.display()))
}

/// Replay one golden, advancing time with `advance` (`render == false`) or `render`.
/// Returns the coverage and, for `render`, the output as stereo 16-bit little-endian PCM.
fn replay_one(dir: &Path, render: bool) -> (Coverage, Vec<u8>) {
    let stream = read(dir, "x.stream");
    let data = read(dir, "x.data");
    let golden = read(dir, "x.regs");

    let mut mem = Memory::new();
    mem.map(0, &data);
    let mut hw = Hardware::new();
    let mut cov = Coverage::default();
    let mut pcm = Vec::new();
    let how = if render { "render" } else { "advance" };

    let ticks = u32le(&stream, 0) as usize;
    assert_eq!(
        golden.len(),
        ticks * regs::LEN,
        "{}: x.regs size does not match x.stream's tick count",
        dir.display()
    );
    cov.ticks = ticks;
    let mut pos = 4usize;
    for t in 0..ticks {
        let before_writes = hw.busy_mask();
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
            "{}: tick {t} ({how}): registers do not match the golden",
            dir.display()
        );
        let before_time = hw.busy_mask();
        cov.starts += (before_time & !before_writes).count_ones() as usize;
        if render {
            hw.render(&mem, TICK_TIMER_CLOCKS, &mut |l, r| {
                pcm.extend_from_slice(&l.to_le_bytes());
                pcm.extend_from_slice(&r.to_le_bytes());
            });
        } else {
            hw.advance(TICK_TIMER_CLOCKS);
        }
        cov.self_ends += (before_time & !hw.busy_mask()).count_ones() as usize;
    }
    assert_eq!(
        pos,
        stream.len(),
        "{}: trailing bytes in x.stream",
        dir.display()
    );
    (cov, pcm)
}

/// All three checks for one golden.
fn check_one(dir: &Path) -> Coverage {
    let (by_advance, _) = replay_one(dir, false);
    let (mut by_render, pcm) = replay_one(dir, true);
    assert_eq!(
        (by_advance.starts, by_advance.self_ends),
        (by_render.starts, by_render.self_ends),
        "{}: advance and render disagree",
        dir.display()
    );
    let pcm_path = dir.join("x.pcm");
    if pcm_path.exists() {
        let want = read(dir, "x.pcm");
        assert_eq!(
            pcm.len(),
            want.len(),
            "{}: x.pcm length does not match the render",
            dir.display()
        );
        if let Some(i) = pcm.iter().zip(&want).position(|(a, b)| a != b) {
            panic!(
                "{}: x.pcm differs from the render at frame {} (byte {i})",
                dir.display(),
                i / 4
            );
        }
        by_render.pcm_frames = pcm.len() / 4;
    }
    by_render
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
    let mut dirs: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{dir}: {e}"))
        .map(|entry| entry.unwrap_or_else(|e| panic!("{dir}: {e}")).path())
        .filter(|p| p.is_dir() && p.join("x.stream").exists())
        .collect();
    dirs.sort();
    let mut total = Coverage::default();
    for d in &dirs {
        let c = check_one(d);
        total.ticks += c.ticks;
        total.starts += c.starts;
        total.self_ends += c.self_ends;
        total.pcm_frames += c.pcm_frames;
    }
    let n = dirs.len();
    eprintln!(
        "{dir}: {n} golden stream(s), {} ticks, {} channel starts, {} self-ended one-shots, \
         {} PCM frames: byte-exact by advance and by render",
        total.ticks, total.starts, total.self_ends, total.pcm_frames
    );
    if required {
        assert!(n > 0, "{dir}: no golden subdirectories found");
        assert!(
            total.self_ends > 0,
            "{dir}: no channel ever ends by itself, so the corpus does not test the busy-flag timing"
        );
    }
}
