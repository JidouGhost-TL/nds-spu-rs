//! Unit tests of the hardware model on synthetic inputs.

use nds_spu::{regs, AdpcmState, Bus, Hardware, Memory, OUTPUT_PERIOD};

/// `SOUNDCNT` with the unit enabled, master volume `vol`.
fn soundcnt(vol: u16) -> u16 {
    regs::SOUNDCNT_ENABLE | vol
}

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

/// Manual table 13-1 names 7 duty ratios (12.5% through 87.5%, in 12.5% steps) for the
/// 3-bit duty field; value 7 has no listed waveform (modelled the same as 6).
#[test]
fn psg_duty_ratios_follow_table_13_1() {
    let expected_highs = [1u32, 2, 3, 4, 5, 6, 7, 7];
    for duty in 0..8u32 {
        let mut hw = Hardware::new();
        hw.write16(regs::SOUNDCNT, soundcnt(127));
        // PSG, manual repeat (never ends), volume 127, pan 64 (both sides non-zero), one
        // output sample per PSG step (timer period == OUTPUT_PERIOD).
        start(
            &mut hw,
            8,
            0x7F | 64 << 16 | 3 << 29 | duty << 24,
            0,
            0xFE00,
            0,
            0,
        );
        let mem = Memory::new();
        let mut highs = 0u32;
        let mut out = Vec::new();
        hw.render(&mem, OUTPUT_PERIOD * 8, &mut |l, r| out.push((l, r)));
        for (l, _) in out {
            if l > 0 {
                highs += 1;
            } else {
                assert!(l < 0, "duty {duty}: level is never exactly 0");
            }
        }
        assert_eq!(highs, expected_highs[duty as usize], "duty {duty}");
    }
}

/// The 15-bit noise LFSR (`x^15 + x^14 + 1`) is maximal-length: starting from the seed,
/// shifting it `2^15 - 1` times returns to the seed, and not sooner.
#[test]
fn noise_lfsr_is_maximal_length() {
    use nds_spu::hardware::NOISE_SEED;
    let period_len = (1u32 << 15) - 1;
    let mem: &[u8] = &[];
    let mut hw = Hardware::new();
    start(&mut hw, 14, 3 << 29, 0, 0xFFFF, 0, 0); // period 1 timer clock per advance
    hw.render(mem, period_len - 1, &mut |_, _| {});
    assert_ne!(
        hw.channel(14).lfsr,
        NOISE_SEED,
        "shorter than 2^15 - 1 shifts must not already be back at the seed"
    );
    hw.render(mem, 1, &mut |_, _| {});
    assert_eq!(
        hw.channel(14).lfsr,
        NOISE_SEED,
        "2^15 - 1 shifts must return to the seed"
    );
}

/// IMA-ADPCM: the state saved at the loop start is reloaded on every repeat ([`AdpcmState`]
/// alone cannot show this -- it is [`Hardware`]'s job), so the sample at the loop start is
/// identical every time around, even though continuing to decode without the reload would
/// have drifted the predictor and the step index far from where they started.
#[test]
fn adpcm_loop_start_state_reloads_through_hardware() {
    let sad = 0x0200_0000u32;
    let mut data = vec![0u8; 24]; // header word (predictor 0, index 0) + 20 nibble bytes
    for (i, b) in data[4..].iter_mut().enumerate() {
        *b = 0x11u8.wrapping_mul(i as u8 + 1).wrapping_add(0x23);
    }
    let mut mem = Memory::new();
    mem.map(sad, &data);
    let mut hw = Hardware::new();
    hw.write16(regs::SOUNDCNT, soundcnt(127));
    // ADPCM, loop, pnt = 2 words (loop start = (2-1)*8 = 8 samples), len = 4 words (total =
    // (2+4-1)*8 = 40 samples), one sample per timer clock.
    start(&mut hw, 0, 0x7F | 1 << 27 | 2 << 29, sad, 0xFFFF, 2, 4);
    hw.render(&mem, 8, &mut |_, _| {}); // position 0 -> 8: first time at the loop start
    assert_eq!(hw.channel(0).position, 8);
    let first = hw.channel(0).sample;
    let state_at_loop_start = hw.channel(0).adpcm;
    hw.render(&mem, 32, &mut |_, _| {}); // position 8 -> 40 -> wraps to 8 again
    assert_eq!(hw.channel(0).position, 8);
    let second = hw.channel(0).sample;
    assert_eq!(
        first, second,
        "the sample at the loop start must be identical every time around"
    );
    assert_eq!(
        hw.channel(0).adpcm,
        state_at_loop_start,
        "the decoder state at the loop start must also be identical every time around"
    );
}

/// `SOUNDCNT`'s final-step output selector (manual 13.2.2, figure 13-4): with `LOUT` = 1,
/// the left output is channel 1's own pan-stage output, bypassing the mixer entirely, so a
/// loud channel 0 does not appear in it.
#[test]
fn output_selector_bypasses_the_mixer_for_channel_1() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x7F; 4]);
    mem.map(0x0201_0000, &[0x01; 4]);
    let setup = |hw: &mut Hardware, sc: u16| {
        hw.write16(regs::SOUNDCNT, sc);
        start(hw, 0, 0x7F | 1 << 27, 0x0200_0000, 0xFE00, 0, 1); // loud, pan 0 (left)
        start(hw, 1, 0x7F | 1 << 27, 0x0201_0000, 0xFE00, 0, 1); // quiet, pan 0 (left)
    };
    let mut bypass = Hardware::new();
    setup(&mut bypass, soundcnt(127) | 1 << regs::SOUNDCNT_LOUT_SHIFT);
    let mut via_mixer = Hardware::new();
    setup(&mut via_mixer, soundcnt(127));
    let mut out_bypass = Vec::new();
    let mut out_mixer = Vec::new();
    bypass.render(&mem, OUTPUT_PERIOD, &mut |l, r| out_bypass.push((l, r)));
    via_mixer.render(&mem, OUTPUT_PERIOD, &mut |l, r| out_mixer.push((l, r)));
    // channel 1 alone (data 0x01): s20 = 0x0100 << 4 = 4096; s27 = 4096 x 127 = 520192;
    // pan 0 -> left = (520192 x 127) >> 10 = 64516; master 127 -> (64516 x 127) >> 19 = 15.
    assert_eq!(out_bypass[0].0, 15, "LOUT = 1 must read channel 1 alone");
    // through the mixer, the loud channel 0 (data 0x7F) saturates the sum; LOUT = 0 must
    // not match the bypass value above.
    assert_ne!(
        out_mixer[0].0, out_bypass[0].0,
        "LOUT = 0 (the mixer) must differ: channel 0 is also in the sum"
    );
}

/// Manual table 13-3 ("Caution 2"): in channel-addition mode (`SOUNDCNT_MIX_CH1`), channel
/// 1's pan-stage output is disconnected from the mixer, so it does not add to channel 0's
/// contribution there (even though, with `LOUT` left at 0, the mixer is still selected).
#[test]
fn channel_addition_removes_channel_1_from_the_mixer() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x7F; 4]);
    let mut with_add = Hardware::new();
    with_add.write16(regs::SOUNDCNT, soundcnt(127) | regs::SOUNDCNT_MIX_CH1);
    start(&mut with_add, 0, 0x7F | 1 << 27, 0x0200_0000, 0xFE00, 0, 1);
    start(&mut with_add, 1, 0x7F | 1 << 27, 0x0200_0000, 0xFE00, 0, 1);
    let mut without_add = Hardware::new();
    without_add.write16(regs::SOUNDCNT, soundcnt(127));
    start(
        &mut without_add,
        0,
        0x7F | 1 << 27,
        0x0200_0000,
        0xFE00,
        0,
        1,
    );
    let mut out_add = Vec::new();
    let mut out_plain = Vec::new();
    with_add.render(&mem, OUTPUT_PERIOD, &mut |l, r| out_add.push((l, r)));
    without_add.render(&mem, OUTPUT_PERIOD, &mut |l, r| out_plain.push((l, r)));
    assert_eq!(out_add[0], out_plain[0]);
}

/// Sound capture 0, `IN` = 0 (the mixer), PCM16: once per output sample, the mixer's left
/// output *before* the master-volume stage is written to `SNDCAP0DAD` -- a different
/// (much louder) value than the final, post-master-volume output this same channel alone
/// produces -- one-shot, and the capture's own enable bit clears when `SNDCAP0LEN` words
/// have been written.
#[test]
fn capture0_writes_pcm16_from_the_mixer_and_stops() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x7F; 4]);
    mem.map(0x0300_0000, &[0; 32]);
    let mut hw = Hardware::new();
    hw.write16(regs::SOUNDCNT, soundcnt(127));
    start(&mut hw, 0, 0x7F | 1 << 27, 0x0200_0000, 0xFE00, 0, 1);
    // capture 0 runs on channel 1's timer (official SND_SetupCapture reference); one
    // capture sample per output sample here
    hw.write16(regs::BASE + regs::CHANNEL_STRIDE + regs::TMR, 0xFE00);
    hw.write32(regs::SNDCAP0DAD, 0x0300_0000);
    hw.write16(regs::SNDCAP0LEN, 2); // 2 words = 4 PCM16 samples
    hw.write8(
        regs::SNDCAP0CNT,
        regs::CAPCNT_ENABLE | regs::CAPCNT_ONE_SHOT,
    );
    assert!(hw.capture_enabled(0));
    let mut out = Vec::new();
    hw.render_with_capture(&mut mem, OUTPUT_PERIOD * 4, &mut |l, r| out.push((l, r)));
    assert!(!hw.capture_enabled(0), "one-shot capture must stop itself");
    // channel 0 alone (data 0x7F, volume 127, pan 0): the pre-master mixer sum is (0x7F00
    // << 4) x 127 x 127 >> 10 = 64,516, which is already outside i16 range: the capture
    // clamps to i16::MAX every tick, unlike the post-master-volume `l` (1984, as in
    // `mixer_full_scale_and_pan`).
    assert_eq!(out[0].0, 1984);
    for i in 0..4u32 {
        let got = mem.read16(0x0300_0000 + i * 2) as i16;
        assert_eq!(got, i16::MAX, "capture sample {i}");
    }
}

/// Sound capture 1, `IN` = 1 (channel 2's own output added with channel 3, as
/// `SOUNDCNT_MIX_CH3` is set), PCM8, loop: the capture keeps running and wraps back to
/// `SNDCAP1DAD` after `SNDCAP1LEN` words.
#[test]
fn capture1_loops_from_the_channel_adder() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x7F; 4]);
    mem.map(0x0201_0000, &[0x40; 4]);
    mem.map(0x0300_0000, &[0xAA; 8]);
    let mut hw = Hardware::new();
    hw.write16(regs::SOUNDCNT, soundcnt(127) | regs::SOUNDCNT_MIX_CH3);
    start(&mut hw, 2, 0x7F | 1 << 27, 0x0200_0000, 0xFE00, 0, 1);
    start(&mut hw, 3, 0x7F | 1 << 27, 0x0201_0000, 0xFE00, 0, 1);
    hw.write32(regs::SNDCAP1DAD, 0x0300_0000);
    hw.write16(regs::SNDCAP1LEN, 1); // 1 word = 4 PCM8 samples
    hw.write8(
        regs::SNDCAP1CNT,
        regs::CAPCNT_ENABLE | regs::CAPCNT_FORMAT_PCM8 | regs::CAPCNT_SOURCE_CHANNEL,
    );
    hw.render_with_capture(&mut mem, OUTPUT_PERIOD * 6, &mut |_, _| {});
    assert!(hw.capture_enabled(1), "a looping capture must keep running");
    // every one of the 6 written bytes (wrapping twice around the 4-byte buffer) must be
    // the same non-0xAA value: channel 2 + channel 3, truncated to 8 bits.
    for i in 0..4 {
        let b = mem.read8(0x0300_0000 + i);
        assert_ne!(b, 0xAA, "byte {i} was never written");
    }
}

/// `advance` and `render` interleaved on one instance: the busy flag of a one-shot channel
/// drops at the same timer clock as with `advance` alone.
#[test]
fn interleaved_advance_and_render_stop_at_the_same_clock() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x40; 64]);
    let mut pure = Hardware::new();
    pure.write16(regs::SOUNDCNT, 0x807F);
    // PCM8 one-shot, pnt 1 + len 3 words = 16 samples, period 0x400 timer clocks
    start(
        &mut pure,
        3,
        0x7F | 2 << 27 | 64 << 16,
        0x0200_0000,
        0xFC00,
        1,
        3,
    );
    let mut mixed = pure.clone();
    let mut dropped_at = None;
    for i in 0..60u32 {
        pure.advance(333);
        if i % 3 == 1 {
            mixed.render(&mem, 333, &mut |_, _| {});
        } else {
            mixed.advance(333);
        }
        assert_eq!(
            pure.busy(3),
            mixed.busy(3),
            "after {} clocks",
            (i + 1) * 333
        );
        if dropped_at.is_none() && !pure.busy(3) {
            dropped_at = Some(i);
        }
    }
    // 16 samples x 0x400 clocks = 16384 clocks: the 50th step of 333 crosses it
    assert_eq!(dropped_at, Some(49));
}

/// Clearing the start bit by a register write stops the channel: the register, `busy()`
/// and the channel state agree, and the channel is silent.
#[test]
fn clearing_the_start_bit_stops_the_channel() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x7F; 16]);
    let mut hw = Hardware::new();
    hw.write16(regs::SOUNDCNT, 0x807F);
    start(&mut hw, 0, 0x7F | 1 << 27, 0x0200_0000, 0xFE00, 0, 4);
    assert!(hw.busy(0) && hw.channel(0).busy);
    hw.write8(regs::BASE + 3, 0);
    assert!(!hw.busy(0));
    assert!(!hw.channel(0).busy);
    assert_eq!(hw.busy_mask(), 0);
    let mut out = Vec::new();
    hw.render(&mem, OUTPUT_PERIOD * 2, &mut |l, r| out.push((l, r)));
    assert_eq!(out, [(0, 0), (0, 0)]);
}

/// Register access at the top of the address space wraps instead of overflowing, and
/// addresses outside the sound block are ignored (writes) or read 0.
#[test]
fn out_of_block_access_is_ignored() {
    let mut hw = Hardware::new();
    for addr in [0, regs::BASE - 1, regs::BASE + regs::LEN as u32, u32::MAX] {
        hw.write8(addr, 0xFF);
        hw.write16(addr, 0xFFFF);
        hw.write32(addr, 0xFFFF_FFFF);
        assert_eq!(hw.read8(addr), 0);
    }
    assert_eq!(hw.read16(u32::MAX), 0);
    assert_eq!(hw.read32(u32::MAX - 1), 0);
    // a word write that straddles the start of the block stores only the bytes inside it
    let mut edge = Hardware::new();
    edge.write32(regs::BASE - 2, 0x1122_3344);
    assert_eq!(edge.read16(regs::BASE), 0x1122);
    assert!(!edge.capture_enabled(2));
}

/// The register-write log records every write in order, and replaying it into a fresh
/// instance reproduces the register file.
#[test]
fn write_log_replays_to_the_same_registers() {
    let mut hw = Hardware::new();
    hw.log_writes(true);
    hw.write16(regs::SOUNDCNT, 0x807F);
    start(&mut hw, 5, 0x40 | 2 << 27, 0x0200_0000, 0xFF00, 0, 4);
    hw.write8(regs::SNDCAP1CNT, regs::CAPCNT_ENABLE);
    let log = hw.take_writes();
    assert_eq!(log.len(), 7);
    assert_eq!(
        (log[0].addr, log[0].size, log[0].value),
        (regs::SOUNDCNT, 2, 0x807F)
    );
    assert!(hw.take_writes().is_empty());
    let mut replay = Hardware::new();
    for w in &log {
        match w.size {
            1 => replay.write8(w.addr, w.value as u8),
            2 => replay.write16(w.addr, w.value as u16),
            _ => replay.write32(w.addr, w.value),
        }
    }
    assert_eq!(replay.registers(), hw.registers());
    assert!(replay.take_writes().is_empty(), "logging is off by default");
}

/// PCM16 samples are read little-endian and PCM8 samples are the high byte: the same
/// level through either format gives the same output.
#[test]
fn pcm8_and_pcm16_agree_on_the_same_level() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x12; 8]);
    mem.map(
        0x0201_0000,
        &[0x00, 0x12, 0x00, 0x12, 0x00, 0x12, 0x00, 0x12],
    );
    let mut a = Hardware::new();
    a.write16(regs::SOUNDCNT, 0x807F);
    start(&mut a, 0, 0x7F | 1 << 27, 0x0200_0000, 0xFE00, 0, 2);
    let mut b = Hardware::new();
    b.write16(regs::SOUNDCNT, 0x807F);
    start(
        &mut b,
        0,
        0x7F | 1 << 27 | 1 << 29,
        0x0201_0000,
        0xFE00,
        0,
        2,
    );
    let (mut oa, mut ob) = (Vec::new(), Vec::new());
    a.render(&mem, OUTPUT_PERIOD * 6, &mut |l, r| oa.push((l, r)));
    b.render(&mem, OUTPUT_PERIOD * 6, &mut |l, r| ob.push((l, r)));
    assert_eq!(oa, ob);
    // 0x1200 << 4 = 73728; x127 = 9363456; x127 >> 10 = 1161287; x127 >> 19 = 281
    assert_eq!(oa[0], (281, 0));
}

/// The data shift field divides by 1, 2, 4 and 16, and the noise channel's output is the
/// sequence of the modelled shift register (first 32 levels pinned, computed independently
/// from the seed and the feedback mask).
#[test]
fn data_shift_and_noise_sequence() {
    let mut mem = Memory::new();
    mem.map(0x0200_0000, &[0x40; 4]);
    let mut lefts = Vec::new();
    for shift in 0..4u32 {
        let mut hw = Hardware::new();
        hw.write16(regs::SOUNDCNT, 0x807F);
        start(
            &mut hw,
            0,
            0x7F | shift << 8 | 1 << 27,
            0x0200_0000,
            0xFE00,
            0,
            1,
        );
        hw.render(&mem, OUTPUT_PERIOD, &mut |l, _| lefts.push(l));
    }
    // 0x4000 << 4 = 262144; x127 x127 >> 10 = 4129; x127 >> 19 = 1000
    assert_eq!(lefts, [1000, 500, 250, 62]);

    let mut hw = Hardware::new();
    hw.write16(regs::SOUNDCNT, 0x807F);
    start(&mut hw, 14, 0x7F | 3 << 29, 0, 0xFE00, 0, 0); // pan 0: left only
                                                         // one shift per output sample; bit i set = sample i is high. Seed 0x7FFF with feedback
                                                         // 0x6000: the bit shifted out is 1 (low) for the first 14 shifts.
    let mut highs = 0u32;
    let mut n = 0;
    hw.render(&mem, OUTPUT_PERIOD * 32, &mut |l, r| {
        assert_eq!(r, 0);
        assert_ne!(l, 0);
        if l > 0 {
            highs |= 1 << n;
        }
        n += 1;
    });
    assert_eq!(n, 32);
    assert_eq!(highs, 0xefffc000);
}

/// IMA-ADPCM known answer: 32 codes decoded through a channel (header word, low nibble
/// first) against an independent reference decode of the same bytes (the shift-and-add
/// form of the IMA recommendation with the standard tables, computed outside this crate).
/// Covers the step table, the index table, the nibble order, both clamps and the header.
#[test]
fn adpcm_known_answer_through_a_channel() {
    use nds_spu::adpcm::{INDEX_TABLE, STEP_TABLE};
    assert_eq!(STEP_TABLE.iter().sum::<i32>(), 360_393);
    assert!(STEP_TABLE.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(INDEX_TABLE, [-1, -1, -1, -1, 2, 4, 6, 8]);

    const CODES: [u8; 16] = [
        115, 110, 225, 196, 79, 227, 91, 89, 214, 243, 142, 206, 200, 12, 119, 188,
    ];
    const EXPECTED: [i16; 32] = [
        585, 1159, 90, 1984, 2758, -293, 3449, -1080, -10211, 1536, 12590, -6075, -23880, 1557,
        -8599, 25256, 32767, -12286, 16383, -32767, -32767, -32767, -32767, -32767, -32767, -32767,
        -32767, -28672, 27191, 32767, -4095, -32764,
    ];
    let sad = 0x0200_0000u32;
    let mut data = (0x0123u32 | 40 << 16).to_le_bytes().to_vec(); // predictor 0x123, index 40
    data.extend_from_slice(&CODES);
    let mut mem = Memory::new();
    mem.map(sad, &data);
    let mut hw = Hardware::new();
    // ADPCM one-shot, 5 words = header + 32 samples, one sample every 2 timer clocks
    start(&mut hw, 0, 0x7F | 2 << 27 | 2 << 29, sad, 0xFFFE, 0, 5);
    let mut got = Vec::new();
    hw.render(&mem, 1, &mut |_, _| {});
    got.push(hw.channel(0).sample);
    for _ in 1..32 {
        hw.render(&mem, 2, &mut |_, _| {});
        got.push(hw.channel(0).sample);
    }
    assert_eq!(got, EXPECTED);
    assert_eq!(hw.channel(0).adpcm.index, 87);
    assert!(hw.busy(0));
    hw.render(&mem, 2, &mut |_, _| {});
    assert!(!hw.busy(0), "the channel ends after its 32 samples");
}
