//! The CFI block cipher of the LIBP archives since 2017: 16-byte blocks keyed by their offset in the archive file.

/// Shared by every English Dies irae archive. Editions differ only in the [`RotateKey`].
const BYTE_KEY: [u8; 32] = [
    0xa4, 0xa7, 0xa6, 0xa1, 0xa0, 0xa3, 0xa2, 0xac, 0xaf, 0xae, 0xa9, 0xa8, 0xab, 0xaa, 0xb4, 0xb7,
    0xb6, 0xb1, 0xb0, 0xb3, 0xb2, 0xbc, 0xbf, 0xbe, 0xb9, 0xb8, 0xbb, 0xba, 0xa1, 0xa9, 0xb1, 0xb9,
];

pub const BLOCK: usize = 16;

/// The per-edition half of the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RotateKey(pub [u32; 4]);

impl RotateKey {
    /// Opens `data1`-`data3` of the English PC release.
    pub const AMANTES_AMENTES: Self = Self([0x3965_3542, 0x7670_6367, 0x6945_4462, 0x7133_4334]);
    /// Opens the 18+ patch's `data4`.
    pub const ACTA_EST_FABULA: Self = Self([0x3643_3567, 0x6835_7567, 0x6e41_6278, 0x4465_7969]);

    /// Decrypts `blocks` in place. `offset` is the archive file offset of `blocks[0]` and must be a multiple of
    /// [`BLOCK`]. A trailing partial block is left as is: archive data is 1 KiB aligned, so read whole blocks.
    ///
    /// # Panics
    /// When `offset` is not a multiple of [`BLOCK`].
    pub fn decrypt(&self, offset: u64, blocks: &mut [u8]) {
        assert!(
            offset.is_multiple_of(BLOCK as u64),
            "CFI offset {offset:#x} is not block aligned"
        );
        let (whole, _partial) = blocks.as_chunks_mut::<BLOCK>();
        for (block_index, block) in (offset >> 4..).zip(whole) {
            self.decrypt_block(block_index, block);
        }
    }

    /// Encrypts `blocks` in place, the inverse of [`Self::decrypt`]: how made-up archives in tests are written.
    ///
    /// # Panics
    /// When `offset` is not a multiple of [`BLOCK`].
    pub fn encrypt(&self, offset: u64, blocks: &mut [u8]) {
        assert!(
            offset.is_multiple_of(BLOCK as u64),
            "CFI offset {offset:#x} is not block aligned"
        );
        let (whole, _partial) = blocks.as_chunks_mut::<BLOCK>();
        for (block_index, block) in (offset >> 4..).zip(whole) {
            self.encrypt_block(block_index, block);
        }
    }

    fn encrypt_block(&self, block_index: u64, block: &mut [u8; BLOCK]) {
        #[allow(clippy::cast_possible_truncation)]
        let index = block_index as usize;
        let k = |d: usize| u32::from(BYTE_KEY[(index + d) & 31] ^ 0xa5);
        let [r0, r1, r2, r3] = self.0;
        let [w0, w1, w2, w3] = block.as_chunks_mut::<4>().0 else {
            unreachable!()
        };
        *w0 = (u32::from_le_bytes(*w0).rotate_left(k(12)) ^ r0.rotate_right(k(0))).to_le_bytes();
        *w1 = (u32::from_le_bytes(*w1).rotate_right(k(15)) ^ r1.rotate_left(k(3))).to_le_bytes();
        *w2 = (u32::from_le_bytes(*w2).rotate_left(k(18)) ^ r2.rotate_right(k(6))).to_le_bytes();
        *w3 = (u32::from_le_bytes(*w3).rotate_right(k(21)) ^ r3.rotate_left(k(9))).to_le_bytes();
        let [pivot, rest @ ..] = block;
        for byte in rest {
            *byte ^= *pivot;
        }
    }

    fn decrypt_block(&self, block_index: u64, block: &mut [u8; BLOCK]) {
        // Only the low bits of the block index select bytes; truncation is the cipher's own arithmetic.
        #[allow(clippy::cast_possible_truncation)]
        let index = block_index as usize;
        let [pivot, rest @ ..] = block;
        for byte in rest {
            *byte ^= *pivot;
        }
        let k = |d: usize| u32::from(BYTE_KEY[(index + d) & 31] ^ 0xa5);
        let [r0, r1, r2, r3] = self.0;
        let [w0, w1, w2, w3] = block.as_chunks_mut::<4>().0 else {
            unreachable!()
        };
        *w0 = (u32::from_le_bytes(*w0) ^ r0.rotate_right(k(0)))
            .rotate_right(k(12))
            .to_le_bytes();
        *w1 = (u32::from_le_bytes(*w1) ^ r1.rotate_left(k(3)))
            .rotate_left(k(15))
            .to_le_bytes();
        *w2 = (u32::from_le_bytes(*w2) ^ r2.rotate_right(k(6)))
            .rotate_right(k(18))
            .to_le_bytes();
        *w3 = (u32::from_le_bytes(*w3) ^ r3.rotate_left(k(9)))
            .rotate_left(k(21))
            .to_le_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::RotateKey;

    #[test]
    fn encrypt_undoes_decrypt() {
        let plain: Vec<u8> = (0..64).collect();
        let mut blocks = plain.clone();
        RotateKey::AMANTES_AMENTES.encrypt(32, &mut blocks);
        assert_ne!(blocks, plain);
        RotateKey::AMANTES_AMENTES.decrypt(32, &mut blocks);
        assert_eq!(blocks, plain);
    }
}
