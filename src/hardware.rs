//! The sound unit: register file, 16 channel generators and the mixer.

use crate::adpcm::AdpcmState;
use crate::bus::{Bus, BusMut};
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
///
/// Provenance: this value, [`NOISE_FEEDBACK`], the shift direction (right) and the output
/// polarity (low when the bit shifted out is 1) are publicly known behaviour of the DS sound
/// hardware. They are not taken from Nintendo's SDK documentation, which does not document
/// them, and they were not derived or measured for this crate. They are covered by unit
/// tests only, not by a retail-driver golden. See the README, "Where the noise generator
/// comes from".
pub const NOISE_SEED: u16 = 0x7FFF;
/// Feedback mask of the noise generator, applied after the right shift when the bit shifted
/// out is 1: bits 14 and 13, i.e. the polynomial `x^15 + x^14 + 1`.
///
/// Publicly known hardware behaviour, not from Nintendo's SDK documentation and covered by
/// unit tests only; see [`NOISE_SEED`] for the provenance.
pub const NOISE_FEEDBACK: u16 = 0x6000;

/// Offset of `SOUNDCNT` in the register file.
const SOUNDCNT_OFFSET: usize = (regs::SOUNDCNT - regs::BASE) as usize;
/// Offset of `SNDCAP0CNT` in the register file (`SNDCAP1CNT` is the next byte).
const SNDCAP0CNT_OFFSET: usize = (regs::SNDCAP0CNT - regs::BASE) as usize;
/// Bytes of one channel's register block, as an index stride.
const STRIDE: usize = regs::CHANNEL_STRIDE as usize;
/// Offset of the byte of `SOUNDxCNT` that holds the start / busy flag (bits 24-31).
const CNT_BUSY_BYTE: usize = 3;
/// The start / busy flag within [`CNT_BUSY_BYTE`].
const CNT_BUSY_BIT: u8 = (regs::CNT_START >> 24) as u8;

/// State of one channel generator (read-only view, [`Hardware::channel`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Channel {
    /// The channel is playing (`SOUNDxCNT` bit 31 reads 1).
    pub busy: bool,
    /// Timer clocks accumulated since the last sample advance.
    pub carry: u32,
    /// Position of the sample being output, in samples from the start of the data (wraps
    /// into the loop for looping channels). Only [`Hardware::render`] and
    /// [`Hardware::render_with_capture`] move it; [`Hardware::advance`] does not.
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

/// State of one sound capture unit ([`Hardware::render_with_capture`]).
///
/// Capture 0 is clocked by channel 1's timer and capture 1 by channel 3's: the official
/// `SND_SetupCapture` function reference says each capture unit shares its timer with that
/// channel. Each timer period (`0x10000 - SOUNDxTMR` timer clocks, counted from the capture's own
/// enable) the unit samples its source as it is at that instant. Where in the mixer the
/// source is tapped (pre/post master volume) is still our own choice, see the README.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Capture {
    /// Samples written since the capture started (wraps to 0 on loop).
    pub position: u32,
    /// Timer clocks since the last capture sample.
    pub phase: u32,
}

/// The DS sound unit.
///
/// Registers are written with [`Hardware::write8`] / [`Hardware::write16`] /
/// [`Hardware::write32`] at their bus addresses and stored exactly as written (the stored
/// bytes are what [`Hardware::registers`] returns). Time advances in timer clocks with
/// [`Hardware::advance`] (busy flags only, no sample data needed) or
/// [`Hardware::render`] (busy flags plus mixed output); both use the same counting, so a
/// one-shot channel stops at the same timer clock either way, also when calls to the two
/// are interleaved on one instance. Only `render` reads sample data, though: after an
/// `advance`, the audio of a channel that was already playing continues from the data
/// position the last `render` left, not from where its timer now is. Use one or the other
/// for a given instance unless only the busy flags matter.
///
/// Nothing here fails: like the hardware, a write to an address outside the sound block
/// is ignored and a read of one returns 0, so there is no error type. The methods that
/// take a channel or capture-unit *index* panic when it is out of range.
#[derive(Debug, Clone)]
pub struct Hardware {
    regs: [u8; regs::LEN],
    channels: [Channel; regs::CHANNELS],
    captures: [Capture; 2],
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
            captures: [Capture::default(); 2],
            mixer_phase: 0,
            #[cfg(feature = "alloc")]
            log: None,
        }
    }

    /// State of capture unit `cap` (0 or 1).
    ///
    /// # Panics
    ///
    /// If `cap` is not 0 or 1.
    pub fn capture(&self, cap: usize) -> &Capture {
        &self.captures[cap]
    }

    /// `SNDCAPxCNT` of a capture unit (0 or 1).
    fn cap_cnt(&self, cap: usize) -> u8 {
        self.read8(regs::SNDCAP0CNT + cap as u32)
    }

    /// Whether capture unit `cap` (0 or 1) is running; `false` for any other index.
    pub fn capture_enabled(&self, cap: usize) -> bool {
        cap < 2 && self.cap_cnt(cap) & regs::CAPCNT_ENABLE != 0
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
    ///
    /// # Panics
    ///
    /// If `ch` is not below [`regs::CHANNELS`].
    pub fn channel(&self, ch: usize) -> &Channel {
        &self.channels[ch]
    }

    /// Whether channel `ch` is playing.
    ///
    /// # Panics
    ///
    /// If `ch` is not below [`regs::CHANNELS`].
    #[inline]
    pub fn busy(&self, ch: usize) -> bool {
        assert!(ch < regs::CHANNELS, "channel index out of range");
        self.regs[ch * STRIDE + CNT_BUSY_BYTE] & CNT_BUSY_BIT != 0
    }

    /// Bitmask of playing channels.
    pub fn busy_mask(&self) -> u16 {
        (0..regs::CHANNELS).fold(0, |m, c| if self.busy(c) { m | 1 << c } else { m })
    }

    /// `SOUNDxCNT` of a channel.
    ///
    /// # Panics
    ///
    /// If `ch` is not below [`regs::CHANNELS`].
    #[inline]
    pub fn cnt(&self, ch: usize) -> u32 {
        assert!(ch < regs::CHANNELS, "channel index out of range");
        rd32(&self.regs, ch * STRIDE)
    }

    /// `SOUNDCNT`.
    pub fn soundcnt(&self) -> u16 {
        rd16(&self.regs, SOUNDCNT_OFFSET)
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
        u16::from_le_bytes([self.read8(addr), self.read8(addr.wrapping_add(1))])
    }

    /// Read a register word.
    pub fn read32(&self, addr: u32) -> u32 {
        u32::from_le_bytes([
            self.read8(addr),
            self.read8(addr.wrapping_add(1)),
            self.read8(addr.wrapping_add(2)),
            self.read8(addr.wrapping_add(3)),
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
        if o < SOUNDCNT_OFFSET && o % STRIDE == CNT_BUSY_BYTE {
            let ch = o / STRIDE;
            let was = self.regs[o] & CNT_BUSY_BIT != 0;
            self.regs[o] = value;
            if value & CNT_BUSY_BIT == 0 {
                self.channels[ch].busy = false;
            } else if !was {
                self.start(ch);
            }
            return;
        }
        if o == SNDCAP0CNT_OFFSET || o == SNDCAP0CNT_OFFSET + 1 {
            let cap = o - SNDCAP0CNT_OFFSET;
            let was = self.regs[o] & regs::CAPCNT_ENABLE != 0;
            self.regs[o] = value;
            if value & regs::CAPCNT_ENABLE != 0 && !was {
                self.captures[cap] = Capture::default();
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
        self.store8(addr.wrapping_add(1), b[1]);
    }

    /// Write a register word (little-endian, low byte first).
    pub fn write32(&mut self, addr: u32, value: u32) {
        self.record(addr, 4, value);
        let b = value.to_le_bytes();
        for (i, v) in b.iter().enumerate() {
            self.store8(addr.wrapping_add(i as u32), *v);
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
        0x1_0000 - u32::from(rd16(&self.regs, ch * STRIDE + regs::TMR as usize))
    }

    /// Length of a channel's data in samples (`PNT + LEN` words) and its loop start.
    fn extent(&self, ch: usize, fmt: Format) -> (u32, u32) {
        let o = ch * STRIDE;
        let pnt = u32::from(rd16(&self.regs, o + regs::PNT as usize));
        let len = rd32(&self.regs, o + regs::LEN_REG as usize) & regs::LEN_MASK;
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
    /// hardware a sound driver observes. Sample positions are not moved (see the type's
    /// documentation).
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
        self.regs[ch * STRIDE + CNT_BUSY_BYTE] &= !CNT_BUSY_BIT;
        let c = &mut self.channels[ch];
        c.busy = false;
        c.sample = 0;
    }

    fn stop_capture_at_end(&mut self, cap: usize) {
        self.regs[SNDCAP0CNT_OFFSET + cap] &= !regs::CAPCNT_ENABLE;
        self.captures[cap] = Capture::default();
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

    /// Like [`Hardware::render`], and also runs the two sound capture units
    /// ([`Hardware::capture`]), writing into `bus` every output sample the same way the
    /// real hardware writes captured samples into memory. A separate method, rather than a
    /// capture-capable `bus` parameter on `render`, so a caller that never uses capture (as
    /// `nitro-sequencer` does not) keeps using an immutable `Bus`.
    pub fn render_with_capture<B: BusMut + ?Sized>(
        &mut self,
        bus: &mut B,
        mut clocks: u32,
        out: &mut dyn FnMut(i16, i16),
    ) {
        while clocks > 0 {
            let mut step = clocks.min(OUTPUT_PERIOD - self.mixer_phase);
            for cap in 0..2 {
                if self.capture_enabled(cap) {
                    let period = self.period(1 + 2 * cap);
                    step = step.min(period.saturating_sub(self.captures[cap].phase).max(1));
                }
            }
            for ch in 0..regs::CHANNELS {
                if self.busy(ch) {
                    self.step_channel(&*bus, ch, step);
                }
            }
            clocks -= step;
            self.mixer_phase += step;
            let mut stage = None;
            for cap in 0..2 {
                if !self.capture_enabled(cap) {
                    continue;
                }
                self.captures[cap].phase += step;
                if self.captures[cap].phase >= self.period(1 + 2 * cap) {
                    self.captures[cap].phase = 0;
                    if stage.is_none() {
                        stage = Some(self.stage());
                    }
                    if let Some(st) = stage.as_ref() {
                        self.step_capture(cap, st, bus);
                    }
                }
            }
            if self.mixer_phase == OUTPUT_PERIOD {
                self.mixer_phase = 0;
                let stage = self.stage();
                let (l, r) = self.output(&stage);
                out(l, r);
            }
        }
    }

    /// Write one sample of capture unit `cap` (called each time its timer fires, from
    /// [`Hardware::render_with_capture`]).
    fn step_capture<B: BusMut + ?Sized>(&mut self, cap: usize, stage: &MixStage, bus: &mut B) {
        let cnt = self.cap_cnt(cap);
        let pcm16 = cnt & regs::CAPCNT_FORMAT_PCM8 == 0;
        let loops = cnt & regs::CAPCNT_ONE_SHOT == 0;
        let from_channel = cnt & regs::CAPCNT_SOURCE_CHANNEL != 0;
        let sample = if from_channel {
            stage.channel_adder(cap)
        } else {
            stage.mixer_side(cap)
        };
        let dad_addr = regs::SNDCAP0DAD + cap as u32 * 8;
        let len_addr = regs::SNDCAP0LEN + cap as u32 * 8;
        let dad = self.read32(dad_addr) & regs::ADDRESS_MASK;
        let len_words = u32::from(self.read16(len_addr)).max(1);
        let total = len_words * if pcm16 { 2 } else { 4 };
        let pos = self.captures[cap].position;
        if pcm16 {
            bus.write16(dad.wrapping_add(pos * 2), sample as u16);
        } else {
            bus.write8(dad.wrapping_add(pos), (sample >> 8) as u8);
        }
        let next = pos + 1;
        if next >= total {
            if loops {
                self.captures[cap].position = 0;
            } else {
                self.stop_capture_at_end(cap);
            }
        } else {
            self.captures[cap].position = next;
        }
    }

    fn step_channel<B: Bus + ?Sized>(&mut self, bus: &B, ch: usize, clocks: u32) {
        let o = ch * STRIDE;
        let cnt = self.cnt(ch);
        let fmt = Format::from_bits(cnt >> regs::CNT_FORMAT_SHIFT);
        let rep = Repeat::from_bits(cnt >> regs::CNT_REPEAT_SHIFT);
        let sad = rd32(&self.regs, o + regs::SAD as usize) & regs::ADDRESS_MASK;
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
            // A one-shot channel ends by its count of timer periods, exactly as `advance`
            // counts it, so the busy flag drops at the same clock even when an `advance`
            // left `position` behind.
            let ended = rep.ends() && c.advances >= u64::from(total);
            if fmt != Format::PsgNoise && (ended || c.position >= total) {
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
                    // Manual table 13-1 names 7 ratios for the 3-bit duty field, 12.5%
                    // (duty 0) through 87.5% (duty 6) in 12.5% steps; value 7 has no
                    // listed waveform. Modelled the same as 6 (87.5%), as the duty-cycle
                    // PSGs of other machines with one extra encoding do.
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
                        c.lfsr ^= NOISE_FEEDBACK;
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

    /// A channel's pan-stage output (figure 13-7): `(0, 0)` when not busy, otherwise
    /// `(left, right)` with the 16-bit sample entered as 20 bits (`<< 4`, then the data
    /// shift), left as 27 bits (x volume 0-127), and split by the pan stage to 24 bits (x
    /// pan factor 0-127, `>> 10`).
    fn channel_pan(&self, ch: usize) -> (i64, i64) {
        if !self.busy(ch) {
            return (0, 0);
        }
        let cnt = self.cnt(ch);
        let s20 = (i64::from(self.channels[ch].sample) << 4)
            >> regs::DATA_SHIFT[((cnt >> regs::CNT_SHIFT_SHIFT) & 3) as usize];
        let s27 = s20 * i64::from(cnt & regs::CNT_VOLUME_MASK);
        let pan = i64::from((cnt >> regs::CNT_PAN_SHIFT) & regs::CNT_PAN_MASK);
        ((s27 * (127 - pan)) >> 10, (s27 * pan) >> 10)
    }

    /// Everything [`Hardware::mix`] and the capture units need from one output sample's
    /// worth of channel state, computed once per sample and shared by both.
    fn stage(&self) -> MixStage {
        let sc = self.soundcnt();
        let (mut rest_l, mut rest_r) = (0i64, 0i64);
        for ch in 4..regs::CHANNELS {
            let (l, r) = self.channel_pan(ch);
            rest_l += l;
            rest_r += r;
        }
        MixStage {
            enabled: sc & regs::SOUNDCNT_ENABLE != 0,
            master: i64::from(sc & regs::SOUNDCNT_VOLUME_MASK),
            mix_ch1: sc & regs::SOUNDCNT_MIX_CH1 != 0,
            mix_ch3: sc & regs::SOUNDCNT_MIX_CH3 != 0,
            lout: (sc >> regs::SOUNDCNT_LOUT_SHIFT) & 3,
            rout: (sc >> regs::SOUNDCNT_ROUT_SHIFT) & 3,
            pan: [
                self.channel_pan(0),
                self.channel_pan(1),
                self.channel_pan(2),
                self.channel_pan(3),
            ],
            rest_l,
            rest_r,
        }
    }

    /// The final stereo output for one `stage()`: the mixer sum (channels 0 and 2 always,
    /// channels 1 and 3 added only outside channel-addition mode, manual table 13-3), or,
    /// per [`regs::SOUNDCNT_LOUT_SHIFT`] / [`regs::SOUNDCNT_ROUT_SHIFT`], channel 1's or
    /// channel 3's own pan-stage output bypassing the mixer (manual "Caution 1": the
    /// switches around channels 1 and 3's pan blocks are always wired to the final-step
    /// output selectors, whatever the channel-addition bits say), then the master volume
    /// (x 0-127, `>> 19`) and the same arithmetic-shift (truncating) narrowing as before.
    fn output(&self, s: &MixStage) -> (i16, i16) {
        if !s.enabled {
            return (0, 0);
        }
        let (mixer_l, mixer_r) = s.mixer_sum();
        let (c1l, c1r) = s.pan[1];
        let (c3l, c3r) = s.pan[3];
        let final_l = match s.lout {
            0 => mixer_l,
            1 => c1l,
            2 => c3l,
            _ => c1l + c3l,
        };
        let final_r = match s.rout {
            0 => mixer_r,
            1 => c1r,
            2 => c3r,
            _ => c1r + c3r,
        };
        let clamp = |v: i64| v.clamp(i16::MIN as i64, i16::MAX as i64) as i16;
        (
            clamp((final_l * s.master) >> 19),
            clamp((final_r * s.master) >> 19),
        )
    }

    /// One output sample from the current channel samples (figure 13-7's full signal
    /// path), including the final-step output selector and channel-addition mode. See
    /// [`Hardware::render_with_capture`] for the sound capture units, which read the same
    /// per-sample values.
    pub fn mix(&self) -> (i16, i16) {
        self.output(&self.stage())
    }
}

/// Per-output-sample values [`Hardware::mix`] and the capture units both read; see
/// [`Hardware::stage`].
struct MixStage {
    enabled: bool,
    master: i64,
    mix_ch1: bool,
    mix_ch3: bool,
    lout: u16,
    rout: u16,
    /// Channels 0-3's own pan-stage `(left, right)` output, individually, since the
    /// final-step selector and the capture "channel adder" can each read them directly.
    pan: [(i64, i64); 4],
    /// The mixer sum of channels 4-15 (no bypass option for those).
    rest_l: i64,
    rest_r: i64,
}

impl MixStage {
    /// The main stereo mixer sum before the master volume stage (figure 13-7's 28-bit
    /// sum).
    fn mixer_sum(&self) -> (i64, i64) {
        let (c0l, c0r) = self.pan[0];
        let (c1l, c1r) = self.pan[1];
        let (c2l, c2r) = self.pan[2];
        let (c3l, c3r) = self.pan[3];
        let mut l = c0l + c2l + self.rest_l;
        let mut r = c0r + c2r + self.rest_r;
        if !self.mix_ch1 {
            l += c1l;
            r += c1r;
        }
        if !self.mix_ch3 {
            l += c3l;
            r += c3r;
        }
        (l, r)
    }

    /// What a capture unit reads with `IN` ([`regs::CAPCNT_SOURCE_CHANNEL`]) clear: the
    /// mixer sum before the master volume stage (manual 13.1.5's "output from the left
    /// mixer" for capture 0, "the right mixer" for capture 1), clamped to 16 bits the same
    /// way the final output is. The manual we have does not say whether the tap is before
    /// or after master volume; modelled before, since the capture branch is drawn ahead of
    /// the "Master Volume" blocks in figure 13-4.
    fn mixer_side(&self, cap: usize) -> i16 {
        let (l, r) = self.mixer_sum();
        (if cap == 0 { l } else { r }).clamp(i16::MIN as i64, i16::MAX as i64) as i16
    }

    /// What a capture unit reads with `IN` set: channel 0's own pan-stage output for
    /// capture 0 (channel 2's for capture 1), added with channel 1 (channel 3) when
    /// [`regs::SOUNDCNT_MIX_CH1`] / [`regs::SOUNDCNT_MIX_CH3`] is set -- the manual's
    /// "output from channel 0" (13.1.5) and "Channel Addition and Capture Configuration"
    /// (13.2.2, table 13-3). Which side (left or right) of that channel's pan split is
    /// read is not documented; modelled as the same side `mixer_side` uses for that unit.
    fn channel_adder(&self, cap: usize) -> i16 {
        let v = if cap == 0 {
            let base = self.pan[0].0;
            if self.mix_ch1 {
                base + self.pan[1].0
            } else {
                base
            }
        } else {
            let base = self.pan[2].1;
            if self.mix_ch3 {
                base + self.pan[3].1
            } else {
                base
            }
        };
        v.clamp(i16::MIN as i64, i16::MAX as i64) as i16
    }
}
