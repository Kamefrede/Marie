//! A hash for small numeric keys of our own. The standard library's guards against chosen keys, which costs the Vita's
//! 32-bit core most of a lookup.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

pub type Map<K, V> = HashMap<K, V, BuildHasherDefault<Words>>;
pub type Set<K> = HashSet<K, BuildHasherDefault<Words>>;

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

    /// The table takes a slot from the low bits and a tag from the top ones. A multiplication leaves the low ones the
    /// weakest.
    fn finish(&self) -> u64 {
        let mixed = u64::from(self.0 ^ (self.0 >> 15));
        mixed << 32 | mixed
    }
}
