//! The sound unit: register file, 16 channel generators and the mixer.

use crate::adpcm::AdpcmState;
use crate::bus::Bus;
use crate::regs::{self, Format, Repeat};

/// Bus clock of the sub-processor side in Hz (NITRO Programming Manual, system clocks).
pub const BUS_CLOCK_HZ: u32 = 33_513_982;
/// Sound timer clock in Hz: the bus clock / 2. A channel with timer `t` plays
/// `16_756_991 / (0x10000 - t)` samples per second.
pub const TIMER_CLOCK_HZ: u32 = BUS_CLOCK_HZ / 2;
/// Timer clocks per mixer output sample: the PWM output runs at about 32.7 kHz (manual
/// 13.1.3), one sample every 1024 bus clocks.
pub const OUTPUT_PERIOD: u32 = 512;
/// Output sample rate in Hz, rounded down (`33_513_982 / 1024 = 32728.498`).
pub const OUTPUT_RATE_HZ: u32 = 32_728;
/// The exact output sample rate as a fraction (numerator, denominator) in Hz.
pub const OUTPUT_RATE_FRACTION: (u32, u32) = (BUS_CLOCK_HZ, 1024);

/// Full-scale level of the PSG rectangle and the noise generator (16-bit units).
pub const PSG_LEVEL: i32 = 0x7FFF;
/// Initial state of the noise generator's 15-bit shift register.
pub const NOISE_SEED: u16 = 0x7FFF;

/// State of one channel generator.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Channel {
    /// The channel is playing (`SOUNDxCNT` bit 31 reads 1).
    pub busy: bool,
    /// Timer clocks accumulated since the last sample advance.
    pub carry: u32,
    /// Samples advanced since the start (wraps into the loop for looping channels).
    pub position: u32,
    /// Total sample advances since the start (never wraps; drives the one-shot end).
    pub advances: u64,
    /// Current output sample (16-bit units).
    pub sample: i16,
    /// IMA-ADPCM decoder state.
    pub adpcm: AdpcmState,
    /// IMA-ADPCM state saved at the loop start.
    pub adpcm_loop: AdpcmState,
    /// The loop-start state has been saved.
    pub adpcm_loop_saved: bool,
    /// PSG step (0..8).
    pub psg_step: u8,
    /// Noise shift register.
    pub lfsr: u16,
}

/// The DS sound unit.
///
/// Registers are written with [`Hardware::write8`] / [`Hardware::write16`] /
/// [`Hardware::write32`] at their bus addresses and stored exactly as written (the stored
/// bytes are what [`Hardware::registers`] returns). Time advances in timer clocks with
/// [`Hardware::advance`] (busy flags only, no sample data needed) or
/// [`Hardware::render`] (busy flags plus mixed output); both use the same counting, so a
/// channel stops at the same instant either way.
#[derive(Debug, Clone)]
pub struct Hardware {
    regs: [u8; regs::LEN],
    channels: [Channel; regs::CHANNELS],
    /// Timer clocks since the last output sample.
    mixer_phase: u32,
    /// Register writes since the last [`Hardware::take_writes`], when logging is on.
    #[cfg(feature = "alloc")]
    log: Option<alloc::vec::Vec<RegWrite>>,
}

/// One logged register write (address, width in bytes, value), in program order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegWrite {
    /// Bus address.
    pub addr: u32,
    /// 1, 2 or 4.
    pub size: u8,
    /// Value written.
    pub value: u32,
}

impl Default for Hardware {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

#[inline]
fn rd16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

impl Hardware {
    /// A powered sound unit with every register zero.
    pub fn new() -> Self {
        Self {
            regs: [0; regs::LEN],
            channels: [Channel::default(); regs::CHANNELS],
            mixer_phase: 0,
            #[cfg(feature = "alloc")]
            log: None,
        }
    }

    /// Start (or stop) logging register writes, e.g. to replay them on other hardware.
    #[cfg(feature = "alloc")]
    pub fn log_writes(&mut self, on: bool) {
        self.log = if on {
            Some(alloc::vec::Vec::new())
        } else {
            None
        };
    }

    /// The writes logged since the last call.
    #[cfg(feature = "alloc")]
    pub fn take_writes(&mut self) -> alloc::vec::Vec<RegWrite> {
        self.log.as_mut().map(core::mem::take).unwrap_or_default()
    }

    #[allow(unused_variables)]
    fn record(&mut self, addr: u32, size: u8, value: u32) {
        #[cfg(feature = "alloc")]
        if let Some(l) = self.log.as_mut() {
            l.push(RegWrite { addr, size, value });
        }
    }

    /// The register file `0x04000400..0x04000520` as stored, with the busy bits of the
    /// channels (`SOUNDxCNT` bit 31) as the hardware reports them.
    pub fn registers(&self) -> &[u8; regs::LEN] {
        &self.regs
    }

    /// Channel generator state.
    pub fn channel(&self, ch: usize) -> &Channel {
        &self.channels[ch]
    }

    /// Whether channel `ch` is playing.
    pub fn busy(&self, ch: usize) -> bool {
        self.regs[ch * 16 + 3] & 0x80 != 0
    }

    /// Bitmask of playing channels.
    pub fn busy_mask(&self) -> u16 {
        (0..regs::CHANNELS).fold(0, |m, c| if self.busy(c) { m | 1 << c } else { m })
    }

    /// `SOUNDxCNT` of a channel.
    pub fn cnt(&self, ch: usize) -> u32 {
        rd32(&self.regs, ch * 16)
    }

    /// `SOUNDCNT`.
    pub fn soundcnt(&self) -> u16 {
        rd16(&self.regs, 0x100)
    }

    /// Read a register byte (addresses outside the sound block read 0).
    pub fn read8(&self, addr: u32) -> u8 {
        let o = addr.wrapping_sub(regs::BASE) as usize;
        if o < regs::LEN {
            self.regs[o]
        } else {
            0
        }
    }

    /// Read a register halfword.
    pub fn read16(&self, addr: u32) -> u16 {
        u16::from_le_bytes([self.read8(addr), self.read8(addr + 1)])
    }

    /// Read a register word.
    pub fn read32(&self, addr: u32) -> u32 {
        u32::from_le_bytes([
            self.read8(addr),
            self.read8(addr + 1),
            self.read8(addr + 2),
            self.read8(addr + 3),
        ])
    }

    /// Write a register byte.
    pub fn write8(&mut self, addr: u32, value: u8) {
        self.record(addr, 1, u32::from(value));
        self.store8(addr, value);
    }

    fn store8(&mut self, addr: u32, value: u8) {
        let o = addr.wrapping_sub(regs::BASE) as usize;
        if o >= regs::LEN {
            return;
        }
        if o < 0x100 && o % 16 == 3 {
            let ch = o / 16;
            let was = self.regs[o] & 0x80 != 0;
            self.regs[o] = value;
            if value & 0x80 != 0 && !was {
                self.start(ch);
            }
            return;
        }
        self.regs[o] = value;
    }

    /// Write a register halfword (little-endian, low byte first).
    pub fn write16(&mut self, addr: u32, value: u16) {
        self.record(addr, 2, u32::from(value));
        let b = value.to_le_bytes();
        self.store8(addr, b[0]);
        self.store8(addr + 1, b[1]);
    }

    /// Write a register word (little-endian, low byte first).
    pub fn write32(&mut self, addr: u32, value: u32) {
        self.record(addr, 4, value);
        let b = value.to_le_bytes();
        for (i, v) in b.iter().enumerate() {
            self.store8(addr + i as u32, *v);
        }
    }

    fn start(&mut self, ch: usize) {
        let c = &mut self.channels[ch];
        *c = Channel {
            busy: true,
            lfsr: NOISE_SEED,
            ..Channel::default()
        };
    }

    fn period(&self, ch: usize) -> u32 {
        0x10000 - u32::from(rd16(&self.regs, ch * 16 + 8))
    }

    /// Length of a channel's data in samples (`PNT + LEN` words) and its loop start.
    fn extent(&self, ch: usize, fmt: Format) -> (u32, u32) {
        let o = ch * 16;
        let pnt = u32::from(rd16(&self.regs, o + 10));
        let len = rd32(&self.regs, o + 12) & 0x3F_FFFF;
        let words = pnt + len;
        match fmt {
            Format::Pcm8 => (words * 4, pnt * 4),
            Format::Pcm16 => (words * 2, pnt * 2),
            Format::Adpcm => (words.saturating_sub(1) * 8, pnt.saturating_sub(1) * 8),
            Format::PsgNoise => (u32::MAX, 0),
        }
    }

    /// Advance every playing channel by `clocks` timer clocks without producing output:
    /// one-shot channels whose data ran out clear their busy flag. This is the part of the
    /// hardware a sound driver observes.
    pub fn advance(&mut self, clocks: u32) {
        for ch in 0..regs::CHANNELS {
            if !self.busy(ch) {
                continue;
            }
            let cnt = self.cnt(ch);
            let fmt = Format::from_bits(cnt >> regs::CNT_FORMAT_SHIFT);
            let rep = Repeat::from_bits(cnt >> regs::CNT_REPEAT_SHIFT);
            let period = self.period(ch);
            let c = &mut self.channels[ch];
            let acc = c.carry as u64 + clocks as u64;
            let n = acc / period as u64;
            c.carry = (acc % period as u64) as u32;
            c.advances += n;
            if fmt != Format::PsgNoise && rep.ends() {
                let (total, _) = self.extent(ch, fmt);
                if self.channels[ch].advances >= total as u64 {
                    self.stop_at_end(ch);
                }
            }
        }
    }

    fn stop_at_end(&mut self, ch: usize) {
        self.regs[ch * 16 + 3] &= 0x7F;
        let c = &mut self.channels[ch];
        c.busy = false;
        c.sample = 0;
    }

    /// Advance by `clocks` timer clocks, calling `out(left, right)` for every output sample
    /// that falls in the interval (every [`OUTPUT_PERIOD`] clocks; the phase carries over
    /// between calls). Sample data is read through `bus`.
    pub fn render<B: Bus + ?Sized>(
        &mut self,
        bus: &B,
        mut clocks: u32,
        out: &mut dyn FnMut(i16, i16),
    ) {
        while clocks > 0 {
            let step = clocks.min(OUTPUT_PERIOD - self.mixer_phase);
            for ch in 0..regs::CHANNELS {
                if self.busy(ch) {
                    self.step_channel(bus, ch, step);
                }
            }
            clocks -= step;
            self.mixer_phase += step;
            if self.mixer_phase == OUTPUT_PERIOD {
                self.mixer_phase = 0;
                let (l, r) = self.mix();
                out(l, r);
            }
        }
    }

    fn step_channel<B: Bus + ?Sized>(&mut self, bus: &B, ch: usize, clocks: u32) {
        let o = ch * 16;
        let cnt = self.cnt(ch);
        let fmt = Format::from_bits(cnt >> regs::CNT_FORMAT_SHIFT);
        let rep = Repeat::from_bits(cnt >> regs::CNT_REPEAT_SHIFT);
        let sad = rd32(&self.regs, o + 4) & 0x07FF_FFFC;
        let period = self.period(ch);
        let (total, loop_start) = self.extent(ch, fmt);
        if fmt != Format::PsgNoise && rep.ends() && total == 0 {
            self.stop_at_end(ch);
            return;
        }
        if self.channels[ch].advances == 0 && self.channels[ch].carry == 0 {
            // first sample of a fresh start
            let s = self.fetch(bus, ch, fmt, sad, 0, loop_start, cnt);
            self.channels[ch].sample = s;
        }
        let mut acc = self.channels[ch].carry + clocks;
        while acc >= period {
            acc -= period;
            let c = &mut self.channels[ch];
            c.advances += 1;
            c.position += 1;
            if fmt != Format::PsgNoise && c.position >= total {
                if rep.ends() {
                    self.channels[ch].carry = 0;
                    self.stop_at_end(ch);
                    return;
                }
                c.position = loop_start.min(total.saturating_sub(1));
                if fmt == Format::Adpcm && c.adpcm_loop_saved {
                    c.adpcm = c.adpcm_loop;
                }
            }
            let pos = self.channels[ch].position;
            let s = self.fetch(bus, ch, fmt, sad, pos, loop_start, cnt);
            self.channels[ch].sample = s;
        }
        self.channels[ch].carry = acc;
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch<B: Bus + ?Sized>(
        &mut self,
        bus: &B,
        ch: usize,
        fmt: Format,
        sad: u32,
        pos: u32,
        loop_start: u32,
        cnt: u32,
    ) -> i16 {
        match fmt {
            Format::Pcm8 => (bus.read8(sad.wrapping_add(pos)) as i8 as i16) << 8,
            Format::Pcm16 => bus.read16(sad.wrapping_add(pos * 2)) as i16,
            Format::Adpcm => {
                let c = &mut self.channels[ch];
                if pos == 0 {
                    let h = bus.read32(sad);
                    c.adpcm = AdpcmState::from_header(h);
                    c.adpcm_loop_saved = false;
                }
                if pos == loop_start && !c.adpcm_loop_saved {
                    c.adpcm_loop = c.adpcm;
                    c.adpcm_loop_saved = true;
                }
                let byte = bus.read8(sad.wrapping_add(4 + pos / 2));
                let code = if pos & 1 == 0 { byte & 0xF } else { byte >> 4 };
                c.adpcm.decode(code)
            }
            Format::PsgNoise => {
                let c = &mut self.channels[ch];
                if (8..14).contains(&ch) {
                    let duty = (cnt >> regs::CNT_DUTY_SHIFT) & 7;
                    let step = (pos & 7) as u8;
                    c.psg_step = step;
                    if u32::from(step) <= duty.min(6) {
                        PSG_LEVEL as i16
                    } else {
                        -PSG_LEVEL as i16
                    }
                } else if ch >= 14 {
                    if pos == 0 {
                        return PSG_LEVEL as i16;
                    }
                    let bit = c.lfsr & 1;
                    c.lfsr >>= 1;
                    if bit != 0 {
                        c.lfsr ^= 0x6000;
                        -PSG_LEVEL as i16
                    } else {
                        PSG_LEVEL as i16
                    }
                } else {
                    0
                }
            }
        }
    }

    /// One output sample from the current channel samples. Bit widths follow the NITRO
    /// Programming Manual, figure 13-7: the 16-bit sample enters the volume stage as 20
    /// bits (`<< 4`, then the data shift), leaves it as 27 bits (x volume 0-127), the pan
    /// stage keeps 24 bits (x pan factor 0-127, `>> 10`), the mixer sums to 28 bits and the
    /// master volume (x 0-127) brings the sum to 16 bits (`>> 19`). Arithmetic shifts
    /// (truncation) are assumed at every narrowing.
    pub fn mix(&self) -> (i16, i16) {
        let sc = self.soundcnt();
        if sc & regs::SOUNDCNT_ENABLE == 0 {
            return (0, 0);
        }
        let master = i64::from(sc & regs::SOUNDCNT_VOLUME_MASK);
        let (mut l, mut r) = (0i64, 0i64);
        for ch in 0..regs::CHANNELS {
            if !self.busy(ch) {
                continue;
            }
            let cnt = self.cnt(ch);
            let s20 = (i64::from(self.channels[ch].sample) << 4)
                >> regs::DATA_SHIFT[((cnt >> regs::CNT_SHIFT_SHIFT) & 3) as usize];
            let s27 = s20 * i64::from(cnt & regs::CNT_VOLUME_MASK);
            let pan = i64::from((cnt >> regs::CNT_PAN_SHIFT) & 0x7F);
            l += (s27 * (127 - pan)) >> 10;
            r += (s27 * pan) >> 10;
        }
        let clamp = |v: i64| v.clamp(i16::MIN as i64, i16::MAX as i64) as i16;
        (clamp((l * master) >> 19), clamp((r * master) >> 19))
    }
}
