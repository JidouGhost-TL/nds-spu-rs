//! Replay a raw register-write stream (the format `tests/golden.rs` and
//! `nitro-sequencer`'s `snd_replay` example use: `u32` tick count, then per tick `u16`
//! write count, `u16` 0, and per write `u8` size, `u8` 0, `u16` offset from `0x04000400`,
//! `u32` value) through this crate alone, no sequencer, and write the mixed PCM. One
//! output sample per [`nds_spu::OUTPUT_PERIOD`] timer clocks advanced between ticks is
//! written via `--clocks-per-tick` (default the NitroSDK SND alarm period, 87,296).
//!
//! Used to build this crate's own reference render of a register stream for an
//! independent cross-check (e.g. against DeSmuME; see the crate's README).
//!
//! `replay_raw <in.stream> <in.data> <out.pcm> [--clocks-per-tick N] [--data-base ADDR]`

use nds_spu::{regs, Hardware, Memory};

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        eprintln!(
            "usage: replay_raw <in.stream> <in.data> <out.pcm> [--clocks-per-tick N] [--data-base ADDR]"
        );
        std::process::exit(2);
    }
    let stream = std::fs::read(&a[1]).unwrap();
    let data = std::fs::read(&a[2]).unwrap();
    let out = &a[3];
    let mut clocks_per_tick = 87_296u32;
    let mut data_base = 0u32;
    let mut i = 4;
    while i < a.len() {
        match a[i].as_str() {
            "--clocks-per-tick" => {
                clocks_per_tick = a[i + 1].parse().unwrap();
                i += 2;
            }
            "--data-base" => {
                data_base = u32::from_str_radix(a[i + 1].trim_start_matches("0x"), 16).unwrap();
                i += 2;
            }
            _ => i += 1,
        }
    }

    let mut mem = Memory::new();
    mem.map(data_base, &data);
    let mut hw = Hardware::new();
    let ticks = u32le(&stream, 0) as usize;
    let mut pos = 4usize;
    let mut pcm: Vec<i16> = Vec::new();
    for _ in 0..ticks {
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
                other => panic!("bad write size {other}"),
            }
        }
        hw.render(&mem, clocks_per_tick, &mut |l, r| {
            pcm.push(l);
            pcm.push(r);
        });
    }
    let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
    std::fs::write(out, &bytes).unwrap();
    println!("{ticks} ticks, {} frames -> {out}", pcm.len() / 2);
}
