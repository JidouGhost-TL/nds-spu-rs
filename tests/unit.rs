//! Unit tests of the hardware model on synthetic inputs.

use ntr_sound::{regs, AdpcmState, Hardware, Memory, OUTPUT_PERIOD};

fn start(hw: &mut Hardware, ch: u32, cnt: u32, sad: u32, tmr: u16, pnt: u16, len: u32) {
    let a = regs::BASE + ch * 16;
    hw.write32(a + regs::SAD, sad);
    hw.write16(a + regs::TMR, tmr);
    hw.write16(a + regs::PNT, pnt);
    hw.write32(a + regs::LEN_REG, len);
    hw.write32(a, cnt | regs::CNT_START);
}

#[test]
fn one_shot_clears_busy_after_its_samples() {
    let mut hw = Hardware::new();
    // PCM8, one-shot, 4 words = 16 samples, period 0x100 timer clocks
    start(&mut hw, 0, 2 << 27, 0x0200_0000, 0xFF00, 0, 4);
    assert!(hw.busy(0));
    hw.advance(0x100 * 15);
    assert!(hw.busy(0));
    hw.advance(0x100);
    assert!(!hw.busy(0));
    assert_eq!(hw.read8(regs::BASE + 3) & 0x80, 0);
}

#[test]
fn render_and_advance_stop_at_the_same_sample() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x40; 64]);
    let mut a = Hardware::new();
    a.write16(regs::SOUNDCNT, 0x807F);
    start(
        &mut a,
        3,
        0x7F | 2 << 27 | 64 << 16,
        0x0200_0000,
        0xFC00,
        1,
        3,
    );
    let mut b = a.clone();
    for _ in 0..40 {
        a.advance(777);
        b.render(&mem, 777, &mut |_, _| {});
        assert_eq!(a.busy(3), b.busy(3));
    }
    assert!(!a.busy(3));
}

#[test]
fn looping_channel_keeps_playing() {
    let mut hw = Hardware::new();
    start(&mut hw, 1, 1 << 27, 0x0200_0000, 0xFF00, 0, 4);
    hw.advance(1 << 20);
    assert!(hw.busy(1));
}

#[test]
fn psg_and_noise_never_end() {
    let mut hw = Hardware::new();
    start(&mut hw, 8, 3 << 29 | 3 << 24, 0, 0xF000, 0, 0);
    start(&mut hw, 14, 3 << 29, 0, 0xF000, 0, 0);
    hw.advance(1 << 22);
    assert!(hw.busy(8) && hw.busy(14));
}

#[test]
fn adpcm_follows_ima() {
    let mut s = AdpcmState::from_header(0x0000_0000);
    // step 7: code 7 adds 7/8 + 7/4 + 7/2 + 7 => 0 + 1 + 3 + 7 = 11 (integer IMA)
    assert_eq!(s.decode(7), 11);
    assert_eq!(s.index, 8);
    let mut s = AdpcmState::from_header(0x7FF8);
    assert_eq!(s.decode(7), 0x7FFF);
    let mut s = AdpcmState::from_header(0x8002);
    assert_eq!(s.decode(0xF), -0x7FFF);
}

#[test]
fn mixer_full_scale_and_pan() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x7F; 16]);
    let mut hw = Hardware::new();
    hw.write16(regs::SOUNDCNT, 0x807F);
    start(&mut hw, 0, 0x7F | 1 << 27, 0x0200_0000, 0xFE00, 0, 4); // pan 0: left
    let mut out = Vec::new();
    hw.render(&mem, OUTPUT_PERIOD * 4, &mut |l, r| out.push((l, r)));
    assert_eq!(out.len(), 4);
    let (l, r) = out[3];
    assert_eq!(r, 0);
    // 0x7F00 << 4 = 520192; x127 = 66064384; x127 >> 10 = 8193740; x127 >> 19 = 1984
    assert_eq!(l, 1984);
}

#[test]
fn disabled_unit_is_silent() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x7F; 16]);
    let mut hw = Hardware::new();
    start(&mut hw, 0, 0x7F | 1 << 27, 0x0200_0000, 0xFE00, 0, 4);
    let mut out = Vec::new();
    hw.render(&mem, OUTPUT_PERIOD * 4, &mut |l, r| out.push((l, r)));
    assert!(out.iter().all(|&(l, r)| l == 0 && r == 0));
}
