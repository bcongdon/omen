//! BLAKE3 of several short messages of one length at a time, by column.
//!
//! The function is the one of the `blake3` crate, which hashes a single short
//! message without vectors. Here each step is a loop over messages, which the
//! compiler turns into vectors on every target.

/// Messages hashed side by side.
pub(crate) const WIDTH: usize = 16;

/// Fewest messages that are faster by column. Without vectors none are.
pub(crate) const WORTH: usize =
    if cfg!(all(target_arch = "wasm32", not(target_feature = "simd128"))) { WIDTH + 1 } else { 7 };

/// Longest message, a single chunk.
pub(crate) const LONGEST: usize = 1024;

type Row = [u32; WIDTH];

const IV: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

const CHUNK_START: u32 = 1;
const CHUNK_END: u32 = 2;
const ROOT: u32 = 8;

/// The message words that each round reads.
const SCHEDULE: [[usize; 16]; 7] = {
    const PERMUTE: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
    let mut all = [[0; 16]; 7];
    let mut word = 0;
    while word < 16 {
        all[0][word] = word;
        word += 1;
    }
    let mut round = 1;
    while round < 7 {
        let mut word = 0;
        while word < 16 {
            all[round][word] = all[round - 1][PERMUTE[word]];
            word += 1;
        }
        round += 1;
    }
    all
};

#[inline(always)]
fn mix(state: &mut [Row; 16], [a, b, c, d]: [usize; 4], x: &Row, y: &Row) {
    let (mut p, mut q, mut r, mut s) = (state[a], state[b], state[c], state[d]);
    for i in 0..WIDTH {
        p[i] = p[i].wrapping_add(q[i]).wrapping_add(x[i]);
        s[i] = (s[i] ^ p[i]).rotate_right(16);
        r[i] = r[i].wrapping_add(s[i]);
        q[i] = (q[i] ^ r[i]).rotate_right(12);
        p[i] = p[i].wrapping_add(q[i]).wrapping_add(y[i]);
        s[i] = (s[i] ^ p[i]).rotate_right(8);
        r[i] = r[i].wrapping_add(s[i]);
        q[i] = (q[i] ^ r[i]).rotate_right(7);
    }
    (state[a], state[b], state[c], state[d]) = (p, q, r, s);
}

/// Writes the digests of up to [`WIDTH`] messages, which lie one after another.
///
/// # Panics
/// If a message is longer than [`LONGEST`] or there are too many.
pub(crate) fn hash(messages: &[u8], length: usize, digests: &mut [[u8; 32]]) {
    let count = digests.len();
    assert!(count <= WIDTH && length <= LONGEST && messages.len() == count * length);
    let mut chain: [Row; 8] = IV.map(|word| [word; WIDTH]);
    let blocks = length.div_ceil(64).max(1);
    for block in 0..blocks {
        let from = block * 64;
        let size = (length - from).min(64);
        let mut words = [[0u32; WIDTH]; 16];
        for lane in 0..count {
            let mut bytes = [0u8; 64];
            let at = lane * length + from;
            bytes[..size].copy_from_slice(&messages[at..at + size]);
            for (word, bytes) in words.iter_mut().zip(bytes.as_chunks::<4>().0) {
                word[lane] = u32::from_le_bytes(*bytes);
            }
        }
        let mut flags = 0;
        if block == 0 {
            flags |= CHUNK_START;
        }
        if block + 1 == blocks {
            flags |= CHUNK_END | ROOT;
        }
        let mut state = [[0; WIDTH]; 16];
        state[..8].copy_from_slice(&chain);
        for (row, word) in state[8..12].iter_mut().zip(IV) {
            *row = [word; WIDTH];
        }
        state[14] = [size as u32; WIDTH];
        state[15] = [flags; WIDTH];
        for round in &SCHEDULE {
            let word = |at: usize| &words[round[at]];
            mix(&mut state, [0, 4, 8, 12], word(0), word(1));
            mix(&mut state, [1, 5, 9, 13], word(2), word(3));
            mix(&mut state, [2, 6, 10, 14], word(4), word(5));
            mix(&mut state, [3, 7, 11, 15], word(6), word(7));
            mix(&mut state, [0, 5, 10, 15], word(8), word(9));
            mix(&mut state, [1, 6, 11, 12], word(10), word(11));
            mix(&mut state, [2, 7, 8, 13], word(12), word(13));
            mix(&mut state, [3, 4, 9, 14], word(14), word(15));
        }
        for (at, chain) in chain.iter_mut().enumerate() {
            for lane in 0..WIDTH {
                chain[lane] = state[at][lane] ^ state[at + 8][lane];
            }
        }
    }
    for (lane, digest) in digests.iter_mut().enumerate() {
        for (bytes, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(&chain) {
            *bytes = word[lane].to_le_bytes();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests_are_those_of_the_crate() {
        for length in (0..200).chain([255, 256, 257, 1023, 1024]) {
            for count in [1, 2, WIDTH - 1, WIDTH] {
                let bytes: Vec<u8> =
                    (0..count * length).map(|i| (i * 31 + i / 251 + length) as u8).collect();
                let mut digests = vec![[0; 32]; count];
                hash(&bytes, length, &mut digests);
                for (lane, digest) in digests.iter().enumerate() {
                    let own = &bytes[lane * length..(lane + 1) * length];
                    assert_eq!(digest, blake3::hash(own).as_bytes(), "{length} bytes, {lane}");
                }
            }
        }
    }
}
