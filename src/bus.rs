//! Sample memory as the channels see it.

#[cfg(feature = "alloc")]
use alloc::vec::Vec;

/// Read access to the memory holding wave data. Unmapped addresses read 0.
pub trait Bus {
    /// Read one byte.
    fn read8(&self, addr: u32) -> u8;

    /// Read a little-endian halfword.
    fn read16(&self, addr: u32) -> u16 {
        u16::from_le_bytes([self.read8(addr), self.read8(addr.wrapping_add(1))])
    }

    /// Read a little-endian word.
    fn read32(&self, addr: u32) -> u32 {
        u32::from_le_bytes([
            self.read8(addr),
            self.read8(addr.wrapping_add(1)),
            self.read8(addr.wrapping_add(2)),
            self.read8(addr.wrapping_add(3)),
        ])
    }
}

/// A sparse address space: byte regions placed at bus addresses.
#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Default)]
pub struct Memory {
    regions: Vec<(u32, Vec<u8>)>,
}

#[cfg(feature = "alloc")]
impl Memory {
    /// An empty address space.
    pub fn new() -> Self {
        Self::default()
    }

    /// Place `bytes` at `addr` (a later region shadows an earlier one where they overlap).
    pub fn map(&mut self, addr: u32, bytes: &[u8]) {
        self.regions.push((addr, bytes.to_vec()));
    }

    /// Mutable access to the region starting exactly at `addr`.
    pub fn region_mut(&mut self, addr: u32) -> Option<&mut [u8]> {
        self.regions
            .iter_mut()
            .rev()
            .find(|(a, _)| *a == addr)
            .map(|(_, b)| b.as_mut_slice())
    }

    /// Write a little-endian word into a mapped region (ignored when unmapped).
    pub fn write32(&mut self, addr: u32, value: u32) {
        for (i, b) in value.to_le_bytes().iter().enumerate() {
            self.write8(addr.wrapping_add(i as u32), *b);
        }
    }

    /// Write a byte into a mapped region (ignored when unmapped).
    pub fn write8(&mut self, addr: u32, value: u8) {
        for (a, b) in self.regions.iter_mut().rev() {
            let o = addr.wrapping_sub(*a) as usize;
            if o < b.len() {
                b[o] = value;
                return;
            }
        }
    }
}

#[cfg(feature = "alloc")]
impl Bus for Memory {
    fn read8(&self, addr: u32) -> u8 {
        for (a, b) in self.regions.iter().rev() {
            let o = addr.wrapping_sub(*a) as usize;
            if o < b.len() {
                return b[o];
            }
        }
        0
    }
}

impl Bus for [u8] {
    /// A slice is mapped at address 0.
    fn read8(&self, addr: u32) -> u8 {
        self.get(addr as usize).copied().unwrap_or(0)
    }
}

/// Write access to memory a sound capture unit can write into
/// ([`crate::Hardware::render_with_capture`]). A write to an unmapped address is ignored,
/// matching [`Bus`]'s "unmapped reads 0".
pub trait BusMut: Bus {
    /// Write one byte.
    fn write8(&mut self, addr: u32, value: u8);

    /// Write a little-endian halfword.
    fn write16(&mut self, addr: u32, value: u16) {
        let b = value.to_le_bytes();
        self.write8(addr, b[0]);
        self.write8(addr.wrapping_add(1), b[1]);
    }
}

#[cfg(feature = "alloc")]
impl BusMut for Memory {
    fn write8(&mut self, addr: u32, value: u8) {
        Memory::write8(self, addr, value);
    }
}
