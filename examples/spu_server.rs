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
//! * anything else -> `{"ok":false,"error":"..."}` (stream continues; a malformed line is not fatal)
//!
//! `spu_server` (no arguments; reads until EOF)

use std::io::{BufRead, Write};

use nds_spu::Hardware;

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

fn main() {
    let mut hw = Hardware::new();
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
        } else if line.contains("\"regs\"") {
            format!("{{\"regs\":\"{}\"}}", hex(hw.registers()))
        } else {
            "{\"ok\":false,\"error\":\"unknown command\"}".to_string()
        };
        writeln!(out, "{resp}").ok();
        out.flush().ok();
    }
}
