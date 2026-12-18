# Changelog

All notable changes to this crate. Versions follow [Semantic Versioning](https://semver.org/);
before 1.0, a minor version (0.x) may break the API and a patch version does not.

## 0.1.0

First public release.

- `Hardware`: the register file `0x04000400..0x04000520` (byte, halfword and word access,
  stored as written), sixteen channel generators (PCM8, PCM16, IMA-ADPCM on every channel,
  PSG rectangle on channels 8-13, noise on channels 14-15; manual, loop and one-shot
  repeat), the stereo mixer with master volume, the final-step output selector, channel
  addition and the two sound capture units.
- Time in sound-timer clocks: `advance` (busy flags only), `render` (busy flags and mixed
  output at the hardware rate) and `render_with_capture`.
- `Bus` / `BusMut` traits for sample memory, `Memory` (a sparse address space, `alloc`), and
  `Bus` for `[u8]`.
- Register-write log (`log_writes` / `take_writes`, `alloc`) for replays and golden tests.
- `no_std` without an allocator (`default-features = false`); features `alloc` and `std`
  (default).
- Examples `replay_raw` (register stream to PCM) and `spu_server` (line-JSON server for
  driving one instance from another process).

Accuracy is documented in the README: the register layout follows the official
documentation; one-shot busy timing is checked against register streams derived from the
retail sound driver; the mixer, PSG and capture behaviour are modelled and not verified
against hardware; the noise generator uses the publicly known hardware constants, which the
official documentation does not give, and has unit tests only.
