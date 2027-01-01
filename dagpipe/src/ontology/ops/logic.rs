// @chip:circuit-pure
//! Combinational boolean logic gates and fixed-size wire bus.

#[inline(always)]
pub const fn not(a: bool) -> bool {
    !a
}

#[inline(always)]
pub const fn and(a: bool, b: bool) -> bool {
    a && b
}

#[inline(always)]
pub const fn and3(a: bool, b: bool, c: bool) -> bool {
    a && b && c
}

#[inline(always)]
pub const fn and4(a: bool, b: bool, c: bool, d: bool) -> bool {
    a && b && c && d
}

#[inline(always)]
pub const fn or(a: bool, b: bool) -> bool {
    a || b
}

#[inline(always)]
pub const fn or3(a: bool, b: bool, c: bool) -> bool {
    a || b || c
}

#[inline(always)]
pub const fn or4(a: bool, b: bool, c: bool, d: bool) -> bool {
    a || b || c || d
}

#[inline(always)]
pub const fn nand(a: bool, b: bool) -> bool {
    !(a && b)
}

#[inline(always)]
pub const fn nor(a: bool, b: bool) -> bool {
    !(a || b)
}

#[inline(always)]
pub const fn xor(a: bool, b: bool) -> bool {
    a ^ b
}

#[inline(always)]
pub const fn xnor(a: bool, b: bool) -> bool {
    !(a ^ b)
}

#[inline(always)]
pub const fn implies(a: bool, b: bool) -> bool {
    !a || b
}

#[inline(always)]
pub const fn nand3(a: bool, b: bool, c: bool) -> bool {
    !(a && b && c)
}

#[inline(always)]
pub const fn nor3(a: bool, b: bool, c: bool) -> bool {
    !(a || b || c)
}

#[inline(always)]
pub const fn enable(en: bool, sig: bool) -> bool {
    en && sig
}

#[inline(always)]
pub fn all(wires: &[bool]) -> bool {
    wires.iter().copied().all(|w| w)
}

#[inline(always)]
pub fn any(wires: &[bool]) -> bool {
    wires.iter().copied().any(|w| w)
}

#[inline(always)]
pub fn none(wires: &[bool]) -> bool {
    !any(wires)
}

/// Fixed-width combinational boolean wire bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignalBus<const N: usize> {
    wires: [bool; N],
}

impl<const N: usize> SignalBus<N> {
    #[inline(always)]
    pub const fn new() -> Self {
        Self { wires: [false; N] }
    }

    #[inline(always)]
    pub const fn from_wires(wires: [bool; N]) -> Self {
        Self { wires }
    }

    #[inline(always)]
    pub fn set(&mut self, index: usize, value: bool) {
        self.wires[index] = value;
    }

    #[inline(always)]
    pub const fn get(&self, index: usize) -> bool {
        self.wires[index]
    }

    #[inline(always)]
    pub fn and_mask(&self, mask: u64) -> bool {
        let bits = self.to_u64();
        (bits & mask) == mask
    }

    #[inline(always)]
    pub fn or_mask(&self, mask: u64) -> bool {
        let bits = self.to_u64();
        (bits & mask) != 0
    }

    #[inline(always)]
    pub fn to_u64(&self) -> u64 {
        self.wires
            .iter()
            .copied()
            .take(64)
            .enumerate()
            .fold(0u64, |acc, (i, wire)| acc | (u64::from(wire) << i))
    }
}

impl<const N: usize> Default for SignalBus<N> {
    fn default() -> Self {
        Self::new()
    }
}
