//! IMA-ADPCM as the sound channels play it.
//!
//! Layout (NITRO Programming Manual 13.1.1.3): the first 32-bit word is the header -- the
//! initial sample in bits 0-15 and the initial step-table index in bits 16-22 -- and every
//! following byte holds two 4-bit codes, the low nibble first. The step and index tables
//! are those of the IMA ADPCM recommendation the manual names. The predictor is clamped to
//! `-0x7FFF..=0x7FFF` and the index to `0..=88`.

/// IMA ADPCM step sizes.
pub const STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

/// IMA ADPCM index adjustment per code magnitude (`code & 7`).
pub const INDEX_TABLE: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// Decoder state: the last sample and the step-table index.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AdpcmState {
    /// Last decoded sample.
    pub predictor: i16,
    /// Step-table index (`0..=88`).
    pub index: u8,
}

impl AdpcmState {
    /// The state a header word starts with.
    pub fn from_header(header: u32) -> Self {
        Self {
            predictor: header as u16 as i16,
            index: (((header >> 16) & 0x7F) as u8).min(88),
        }
    }

    /// Decode one 4-bit code and return the new sample.
    pub fn decode(&mut self, code: u8) -> i16 {
        // `index` is a public field: clamp it so a hand-built state cannot index past the table
        let step = STEP_TABLE[usize::from(self.index.min(88))];
        let mut diff = step >> 3;
        if code & 1 != 0 {
            diff += step >> 2;
        }
        if code & 2 != 0 {
            diff += step >> 1;
        }
        if code & 4 != 0 {
            diff += step;
        }
        let p = i32::from(self.predictor);
        let p = if code & 8 != 0 {
            (p - diff).max(-0x7FFF)
        } else {
            (p + diff).min(0x7FFF)
        };
        self.predictor = p as i16;
        self.index = (i32::from(self.index) + INDEX_TABLE[(code & 7) as usize]).clamp(0, 88) as u8;
        self.predictor
    }
}
