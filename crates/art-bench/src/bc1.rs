//! The `bc1` step's test picture, which shows how the Vita's GPU rounds BC1's interpolated colours. Its blocks hold
//! every ordered pair of endpoint values in both BC1 modes.

pub const SIDE: u32 = 256;
const BLOCKS: usize = SIDE as usize / 4;
const BLOCK_BYTES: usize = 8;
pub const BYTES: usize = BLOCKS * BLOCKS * BLOCK_BYTES;

#[must_use]
pub fn endpoints(bx: usize, by: usize) -> (u16, u16) {
    let colour = |red: usize, green: usize, blue: usize| {
        u16::try_from(red << 11 | green << 5 | blue).unwrap_or(0)
    };
    (colour(bx / 2, bx, by / 2), colour(by / 2, by, bx / 2))
}

#[must_use]
pub const fn index(x: usize, y: usize) -> usize {
    (x + y) % 4
}

pub fn build(memory: &mut [u8]) -> Result<(), String> {
    if memory.len() < BYTES {
        return Err(format!("bc1 needs {BYTES} B of texture memory"));
    }
    let indices = (0..16).fold(0_u32, |word, texel| {
        word | u32::try_from(index(texel % 4, texel / 4)).unwrap_or(0) << (2 * texel)
    });
    for by in 0..BLOCKS {
        for bx in 0..BLOCKS {
            let (c0, c1) = endpoints(bx, by);
            let at = crate::mips::morton(bx, by) * BLOCK_BYTES;
            memory[at..at + 2].copy_from_slice(&c0.to_le_bytes());
            memory[at + 2..at + 4].copy_from_slice(&c1.to_le_bytes());
            memory[at + 4..at + BLOCK_BYTES].copy_from_slice(&indices.to_le_bytes());
        }
    }
    Ok(())
}

#[must_use]
pub fn quad() -> [[f32; 4]; 4] {
    let right = 256.0 / 480.0 - 1.0;
    let bottom = 1.0 - 256.0 / 272.0;
    [
        [-1.0, 1.0, 0.0, 0.0],
        [-1.0, bottom, 0.0, 1.0],
        [right, 1.0, 1.0, 0.0],
        [right, bottom, 1.0, 1.0],
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{BLOCKS, BYTES, build, endpoints, index};

    fn channel(colour: u16, shift: u16, bits: u16) -> u16 {
        (colour >> shift) & ((1 << bits) - 1)
    }

    #[test]
    fn every_endpoint_pair_shows_in_both_orders_and_modes() {
        let mut green = HashSet::new();
        let mut five_bit = HashSet::new();
        for by in 0..BLOCKS {
            for bx in 0..BLOCKS {
                let (c0, c1) = endpoints(bx, by);
                green.insert((channel(c0, 5, 6), channel(c1, 5, 6)));
                for shift in [11, 0] {
                    let (a, b) = (channel(c0, shift, 5), channel(c1, shift, 5));
                    if a != b {
                        five_bit.insert((c0 > c1, a, b));
                    }
                }
            }
        }
        assert_eq!(green.len(), 64 * 64, "every ordered green pair");
        assert_eq!(
            five_bit.len(),
            2 * 32 * 31,
            "every ordered pair of distinct 5-bit values in each mode"
        );
    }

    #[test]
    fn every_block_reads_each_index_four_times() {
        let mut memory = vec![0; BYTES];
        build(&mut memory).unwrap();
        let indices = [0xe4, 0x39, 0x4e, 0x93];
        assert_eq!(&memory[16..24], &[0x20, 0, 0, 0, 0xe4, 0x39, 0x4e, 0x93]);
        for block in memory.chunks(8) {
            assert_eq!(block[4..], indices);
        }
        for wanted in 0..4 {
            let count = (0..16)
                .filter(|texel| index(texel % 4, texel / 4) == wanted)
                .count();
            assert_eq!(count, 4);
        }
    }
}
