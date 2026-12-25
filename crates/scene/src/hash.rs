//! A hash for the text's tables, which a page asks for each letter: their keys are a few small numbers of our own, so they
//! need no defence against chosen keys, and the standard library's hash has one that costs the Vita's 32-bit core most of
//! a lookup.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

pub type Map<K, V> = HashMap<K, V, BuildHasherDefault<Words>>;
pub type Set<K> = HashSet<K, BuildHasherDefault<Words>>;

/// Mixes a key 32 bits at a time with one multiplication each.
#[derive(Default)]
pub struct Words(u32);

impl Hasher for Words {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u32(byte.into());
        }
    }

    fn write_u32(&mut self, word: u32) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x9e37_79b9);
    }

    /// The table takes a slot from the low bits and a tag from the top ones, of 32 or of 64: a multiplication leaves the
    /// low ones the weakest.
    fn finish(&self) -> u64 {
        let mixed = u64::from(self.0 ^ (self.0 >> 15));
        mixed << 32 | mixed
    }
}
