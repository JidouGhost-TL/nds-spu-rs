//! A one-``Hardware``-instance, line-JSON stdin/stdout server: lets another process (not Rust) drive this
//! crate's own chip model in lockstep with its own CPU emulation, instead of hand-duplicating the busy-bit
//! timing formula. Written for ds-research's SDFDAT own-engine Unicorn harness
//! (`scripts/sdfdat_engine_harness.py`, internal-docs/snd-own-engine.md SS F2): that harness runs a title's
//! real retail ARM7 code in Unicorn, which needs *this* crate's hardware model (the one `sdfdat-audio`'s
//! `Engine` will eventually use) deciding when a one-shot channel's busy bit clears, not a second,
//! independently-written copy of the same formula that could quietly drift from this crate's own behaviour.
//!
//! Protocol: one JSON object per line on stdin, one JSON object per line on stdout, in order, no batching.
//!
//! * `{"write":{"addr":A,"size":1|2|4,"value":V}}` -> `{"ok":true}` (`Hardware::write8/16/32`, `A` absolute)
//! * `{"advance":{"clocks":N}}` -> `{"ok":true}` (`Hardware::advance`, timer clocks)
//! * `{"regs":true}` -> `{"regs":"<0x120-byte hex dump>"}` (`Hardware::registers()`, exactly as stored)
//! * `{"map":{"addr":A,"path":"P"}}` -> `{"ok":true,"bytes":N}`: map file `P`'s bytes at bus address `A`
//!   (e.g. a main-RAM snapshot), the memory `render` reads sample data from and capture writes into
//! * `{"mem_write":{"addr":A,"size":1|2|4,"value":V}}` -> `{"ok":true}`: mirror one CPU store into that
//!   memory (e.g. the ARM7 code clearing a capture buffer)
//! * `{"render":{"clocks":N}}` -> `{"ok":true}`: like `advance`, but through
//!   `Hardware::render_with_capture` -- the same busy-flag counting, plus mixed output samples (every
//!   `OUTPUT_PERIOD` timer clocks, 32,728 Hz) appended to an internal buffer and both capture units
//!   writing into the mapped memory
//! * `{"step":{"writes":"A,S,V;A,S,V;...","clocks":N[,"render":1]}}` -> `{"regs":"<hex>"}`: apply the
//!   writes in order, advance (or render) by `N`, return the registers -- the batched form of
//!   `write`* + `advance` + `regs`, one round trip per engine tick
//! * `{"wav":{"path":"P"}}` -> `{"ok":true,"frames":N}`: write every rendered sample so far as a 16-bit
//!   stereo WAV (header rate 32,728 Hz)
//! * anything else -> `{"ok":false,"error":"..."}` (stream continues; a malformed line is not fatal)
//!
//! `spu_server` (no arguments; reads until EOF)

use std::io::{BufRead, Write};

use nds_spu::{Hardware, Memory};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Minimal JSON value reader for this fixed, known shape (no external crate: this repo's crates keep
/// `[dependencies]` empty). Only handles what the protocol above actually sends.
fn field_u32(line: &str, key: &str) -> Option<u32> {
    let pat = format!("\"{key}\":");
    let i = line.find(&pat)? + pat.len();
    let rest = line[i..].trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn field_str(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":");
    let i = line.find(&pat)? + pat.len();
    let rest = line[i..].trim_start().strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn write_wav(path: &str, samples: &[(i16, i16)]) -> std::io::Result<()> {
    let rate = nds_spu::OUTPUT_RATE_HZ;
    let data_len = (samples.len() * 4) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for (l, r) in samples {
        b.extend_from_slice(&l.to_le_bytes());
        b.extend_from_slice(&r.to_le_bytes());
    }
    std::fs::write(path, b)
}

fn main() {
    let mut hw = Hardware::new();
    let mut mem = Memory::new();
    let mut rendered: Vec<(i16, i16)> = Vec::new();
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        let resp = if line.contains("\"write\"") {
            match (
                field_u32(&line, "addr"),
                field_u32(&line, "size"),
                field_u32(&line, "value"),
            ) {
                (Some(addr), Some(size), Some(value)) => {
                    match size {
                        1 => hw.write8(addr, value as u8),
                        2 => hw.write16(addr, value as u16),
                        4 => hw.write32(addr, value),
                        _ => {
                            writeln!(out, "{{\"ok\":false,\"error\":\"bad size\"}}").ok();
                            out.flush().ok();
                            continue;
                        }
                    }
                    "{\"ok\":true}".to_string()
                }
                _ => "{\"ok\":false,\"error\":\"bad write\"}".to_string(),
            }
        } else if line.contains("\"advance\"") {
            match field_u32(&line, "clocks") {
                Some(clocks) => {
                    hw.advance(clocks);
                    "{\"ok\":true}".to_string()
                }
                None => "{\"ok\":false,\"error\":\"bad advance\"}".to_string(),
            }
        } else if line.contains("\"step\"") {
            // {"step":{"writes":"addr,size,value;addr,size,value;...","clocks":N}}: apply the
            // writes in order, then advance (or render, with "render":1), then return the
            // registers -- one round trip per engine tick instead of one per register write.
            let writes = field_str(&line, "writes").unwrap_or_default();
            let mut ok = true;
            for w in writes.split(';').filter(|w| !w.is_empty()) {
                let f: Vec<u32> = w.split(',').filter_map(|x| x.parse().ok()).collect();
                match f.as_slice() {
                    [a, 1, v] => hw.write8(*a, *v as u8),
                    [a, 2, v] => hw.write16(*a, *v as u16),
                    [a, 4, v] => hw.write32(*a, *v),
                    _ => ok = false,
                }
            }
            let clocks = field_u32(&line, "clocks").unwrap_or(0);
            if line.contains("\"render\":1") {
                hw.render_with_capture(&mut mem, clocks, &mut |l, r| rendered.push((l, r)));
            } else if clocks > 0 {
                hw.advance(clocks);
            }
            if ok {
                format!("{{\"regs\":\"{}\"}}", hex(hw.registers()))
            } else {
                "{\"ok\":false,\"error\":\"bad step\"}".to_string()
            }
        } else if line.contains("\"map\"") {
            match (field_u32(&line, "addr"), field_str(&line, "path")) {
                (Some(addr), Some(path)) => match std::fs::read(&path) {
                    Ok(bytes) => {
                        mem.map(addr, &bytes);
                        format!("{{\"ok\":true,\"bytes\":{}}}", bytes.len())
                    }
                    Err(e) => format!("{{\"ok\":false,\"error\":\"read {path}: {e}\"}}"),
                },
                _ => "{\"ok\":false,\"error\":\"bad map\"}".to_string(),
            }
        } else if line.contains("\"mem_write\"") {
            match (
                field_u32(&line, "addr"),
                field_u32(&line, "size"),
                field_u32(&line, "value"),
            ) {
                (Some(addr), Some(size @ (1 | 2 | 4)), Some(value)) => {
                    for i in 0..size {
                        mem.write8(addr.wrapping_add(i), (value >> (8 * i)) as u8);
                    }
                    "{\"ok\":true}".to_string()
                }
                _ => "{\"ok\":false,\"error\":\"bad mem_write\"}".to_string(),
            }
        } else if line.contains("\"render\"") {
            match field_u32(&line, "clocks") {
                Some(clocks) => {
                    hw.render_with_capture(&mut mem, clocks, &mut |l, r| rendered.push((l, r)));
                    "{\"ok\":true}".to_string()
                }
                None => "{\"ok\":false,\"error\":\"bad render\"}".to_string(),
            }
        } else if line.contains("\"wav\"") {
            match field_str(&line, "path") {
                Some(path) => match write_wav(&path, &rendered) {
                    Ok(()) => format!("{{\"ok\":true,\"frames\":{}}}", rendered.len()),
                    Err(e) => format!("{{\"ok\":false,\"error\":\"write {path}: {e}\"}}"),
                },
                None => "{\"ok\":false,\"error\":\"bad wav\"}".to_string(),
            }
        } else if line.contains("\"regs\"") {
            format!("{{\"regs\":\"{}\"}}", hex(hw.registers()))
        } else {
            "{\"ok\":false,\"error\":\"unknown command\"}".to_string()
        };
        writeln!(out, "{resp}").ok();
        out.flush().ok();
    }
}
