//! The `bc1` step's test picture: how the Vita's GPU rounds BC1's interpolated colours (logo-fix-19: `Vita3K` decodes a
//! plate's interpolated green 54 where texpresso gives 57).
//!
//! One 256x256 BC1 texture of 64x64 blocks, drawn 1:1 at the frame's top-left with point sampling, so frame pixel
//! (x, y) is texel (x, y). Block (bx, by) has endpoints red `bx/2` and `by/2`, green `bx` and `by`, blue `by/2` and
//! `bx/2`. So every ordered pair of 6-bit greens and 5-bit reds and blues is an endpoint pair. Endpoint order picks the
//! mode: `c0 > c1` gives four colours, two interpolated at 1/3 and 2/3; otherwise three, one at 1/2, and index 3
//! transparent black. Within a block, row `r` reads indices `r, r+1, r+2, r+3` (mod 4), so every index shows four times.
//! Blue's pair runs against red's, so the 5-bit channels show every ordered pair of distinct values in each mode. Green
//! follows the mode's order, but a four-colour block's 1/3 and 2/3 colours are each other's mirror, so both orders'
//! roundings show there too.

pub const SIDE: u32 = 256;
const BLOCKS: usize = SIDE as usize / 4;
const BLOCK_BYTES: usize = 8;
pub const BYTES: usize = BLOCKS * BLOCKS * BLOCK_BYTES;

/// Block (`bx`, `by`)'s endpoints as 565 colours, `c0` first.
#[must_use]
pub fn endpoints(bx: usize, by: usize) -> (u16, u16) {
    let colour = |red: usize, green: usize, blue: usize| {
        u16::try_from(red << 11 | green << 5 | blue).unwrap_or(0)
    };
    (colour(bx / 2, bx, by / 2), colour(by / 2, by, bx / 2))
}

/// The index texel (`x`, `y`) of a block reads.
#[must_use]
pub const fn index(x: usize, y: usize) -> usize {
    (x + y) % 4
}

/// Fills `memory`, [`BYTES`] long, with the texture's blocks in GXM's swizzled order.
///
/// # Errors
/// When `memory` is too short.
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

/// The texture's quad, (x, y, u, v) in normalised device coordinates: texel for pixel at the 960x544 frame's top-left.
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
        // Red and blue together: (mode is four-colour, c0's value, c1's value) for distinct values.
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
        // Rows read indices 0123, 1230, 2301, 3012, two bits a texel from the lowest.
        let indices = [0xe4, 0x39, 0x4e, 0x93];
        // Block (1, 0) swizzles to block 2: c0 green 1, c1 black.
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
