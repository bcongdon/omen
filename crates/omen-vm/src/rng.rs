//! Keyed BLAKE3 draws, rule 3 of the stochastic semantics.
//!
//! A uniform is a pure function of the seed, stage, world, namespace, key and
//! subcounter, so visitation order, policy and scenario cannot move a draw.

use std::sync::Arc;

/// Forward draws.
pub const SAMPLE: &str = "sample";
/// Latent draws.
pub const BELIEVE: &str = "believe";
/// Draws made while fitting a posterior.
pub const FIT: &str = "fit";
/// Particle resampling.
pub const RESAMPLE: &str = "resample";
/// Bootstrap and other diagnostics.
pub const DIAGNOSTIC: &str = "diagnostic";

const DOMAIN: &[u8] = b"omen/rng/0";

/// A semantic draw key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Str(Arc<str>),
    Int(i64),
    /// Days since 1970-01-01.
    Date(i64),
    /// A nullary member, with its qualified type.
    Enum {
        ty: Arc<str>,
        variant: Arc<str>,
    },
    Tuple(Vec<Key>),
}

pub(crate) fn put_str(text: &str, out: &mut Vec<u8>) {
    out.push(1);
    let len = u32::try_from(text.len()).expect("a key is shorter than 4 GiB");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

fn put_int(tag: u8, value: i64, out: &mut Vec<u8>) {
    out.push(tag);
    out.extend_from_slice(&value.to_le_bytes());
}

impl Key {
    /// Appends the tag byte and payload.
    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Key::Str(text) => put_str(text, out),
            Key::Int(value) => put_int(2, *value, out),
            Key::Date(day) => put_int(3, *day, out),
            Key::Enum { ty, variant } => {
                out.push(4);
                put_str(ty, out);
                put_str(variant, out);
            }
            Key::Tuple(items) => {
                out.push(5);
                let count = u32::try_from(items.len()).expect("a key tuple is short");
                out.extend_from_slice(&count.to_le_bytes());
                items.iter().for_each(|item| item.encode(out));
            }
        }
    }
}

/// The digest of an address at subcounter zero. Equal addresses, and only
/// those, are equal, so it serves as the memo key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Address(pub [u8; 32]);

/// The uniforms at one address. Keep one and [`reset`](Stream::reset) it for
/// each draw, which reuses its buffer.
#[derive(Clone, Debug)]
pub struct Stream {
    /// The hash input, without the subcounter.
    prefix: Vec<u8>,
    address: Address,
}

fn encode_address(
    out: &mut Vec<u8>,
    seed: u64,
    stage: &str,
    world: i64,
    namespace: &str,
    key: &Key,
) {
    out.clear();
    out.extend_from_slice(DOMAIN);
    out.extend_from_slice(&seed.to_le_bytes());
    put_str(stage, out);
    put_int(2, world, out);
    put_str(namespace, out);
    key.encode(out);
}

/// Hashes the prefix followed by the subcounter.
fn digest(prefix: &mut Vec<u8>, j: u64) -> blake3::Hash {
    let len = prefix.len();
    prefix.extend_from_slice(&j.to_le_bytes());
    let hash = blake3::hash(prefix);
    prefix.truncate(len);
    hash
}

fn first_word(hash: &[u8; 32]) -> u64 {
    u64::from_le_bytes(hash[..8].try_into().expect("eight bytes"))
}

/// `(bits + 0.5) * 2^-52` from the top 52 bits, strictly inside (0, 1).
pub fn unit_uniform(word: u64) -> f64 {
    ((word >> 12) as f64 + 0.5) * f64::EPSILON
}

impl Stream {
    pub fn new(seed: u64, stage: &str, world: i64, namespace: &str, key: &Key) -> Stream {
        let mut stream = Stream { prefix: Vec::with_capacity(128), address: Address([0; 32]) };
        stream.reset(seed, stage, world, namespace, key);
        stream
    }

    /// An empty stream to build addresses in, for callers that encode their own
    /// keys: [`begin`](Self::begin), append the key, then [`seal`](Self::seal).
    pub fn blank() -> Stream {
        Stream { prefix: Vec::with_capacity(128), address: Address([0; 32]) }
    }

    /// Writes everything up to the key. The namespace is `reserved` then `name`.
    pub fn begin(&mut self, seed: u64, stage: &str, world: i64, reserved: &str, name: &str) {
        let out = &mut self.prefix;
        out.clear();
        out.extend_from_slice(DOMAIN);
        out.extend_from_slice(&seed.to_le_bytes());
        put_str(stage, out);
        put_int(2, world, out);
        out.push(1);
        let len = u32::try_from(reserved.len() + name.len()).expect("a namespace is short");
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(reserved.as_bytes());
        out.extend_from_slice(name.as_bytes());
    }

    /// The bytes written since [`begin`](Self::begin) started, to append to.
    pub fn buffer(&mut self) -> &mut Vec<u8> {
        &mut self.prefix
    }

    /// Fixes the address written so far.
    pub fn seal(&mut self) -> Address {
        self.address = Address(*digest(&mut self.prefix, 0).as_bytes());
        self.address
    }

    /// Moves to another address.
    pub fn reset(&mut self, seed: u64, stage: &str, world: i64, namespace: &str, key: &Key) {
        encode_address(&mut self.prefix, seed, stage, world, namespace, key);
        self.address = Address(*digest(&mut self.prefix, 0).as_bytes());
    }

    pub fn address(&self) -> Address {
        self.address
    }

    /// The word at subcounter `j`. Zero costs nothing more.
    pub fn word(&self, j: u64) -> u64 {
        if j == 0 {
            return first_word(&self.address.0);
        }
        let mut hasher = blake3::Hasher::new();
        hasher.update(&self.prefix).update(&j.to_le_bytes());
        first_word(hasher.finalize().as_bytes())
    }

    pub fn uniform(&self, j: u64) -> f64 {
        unit_uniform(self.word(j))
    }
}

/// Uniform on `a..=b`, by rejection. Requires `a <= b`.
pub fn uniform_int(stream: &Stream, a: i64, b: i64) -> i64 {
    debug_assert!(a <= b);
    reject(a, b, |j| stream.word(j))
}

fn reject(a: i64, b: i64, word: impl Fn(u64) -> u64) -> i64 {
    let count = (i128::from(b) - i128::from(a) + 1) as u128;
    let limit = (1u128 << 64) / count * count;
    // At least half of all words are accepted.
    let accepted = (0..).map(word).map(u128::from).find(|w| *w < limit).expect("unbounded");
    (i128::from(a) + (accepted % count) as i128) as i64
}

/// Endless words from one diagnostic address, read from the BLAKE3 output
/// stream. The address has world zero and an empty namespace.
pub fn diagnostic_stream(seed: u64, key: &Key) -> Words {
    let mut input = Vec::new();
    encode_address(&mut input, seed, DIAGNOSTIC, 0, "", key);
    input.extend_from_slice(&0u64.to_le_bytes());
    let mut hasher = blake3::Hasher::new();
    hasher.update(&input);
    Words { reader: hasher.finalize_xof(), block: [0; 64], at: 64 }
}

/// See [`diagnostic_stream`].
pub struct Words {
    reader: blake3::OutputReader,
    block: [u8; 64],
    at: usize,
}

impl Iterator for Words {
    type Item = u64;

    fn next(&mut self) -> Option<u64> {
        if self.at == self.block.len() {
            self.reader.fill(&mut self.block);
            self.at = 0;
        }
        let word = self.block[self.at..self.at + 8].try_into().expect("eight bytes");
        self.at += 8;
        Some(u64::from_le_bytes(word))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Key {
        Key::Tuple(vec![
            Key::Str("ops".into()),
            Key::Int(-2),
            Key::Date(21_915),
            Key::Enum { ty: "a.omn::Side".into(), variant: "Left".into() },
        ])
    }

    /// The hash input, spelled out byte by byte.
    fn by_hand(j: u64) -> Vec<u8> {
        let mut bytes = b"omen/rng/0".to_vec();
        bytes.extend([7, 0, 0, 0, 0, 0, 0, 0]);
        bytes.extend([1, 6, 0, 0, 0]);
        bytes.extend(b"sample");
        bytes.extend([2, 3, 0, 0, 0, 0, 0, 0, 0]);
        bytes.extend([1, 5, 0, 0, 0]);
        bytes.extend(b"a.omn");
        bytes.extend([5, 4, 0, 0, 0]);
        bytes.extend([1, 3, 0, 0, 0]);
        bytes.extend(b"ops");
        bytes.extend([2, 0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
        bytes.extend([3, 0x9b, 0x55, 0, 0, 0, 0, 0, 0]);
        bytes.extend([4, 1, 11, 0, 0, 0]);
        bytes.extend(b"a.omn::Side");
        bytes.extend([1, 4, 0, 0, 0]);
        bytes.extend(b"Left");
        bytes.extend(j.to_le_bytes());
        bytes
    }

    #[test]
    fn address_matches_the_specified_bytes() {
        let stream = Stream::new(7, SAMPLE, 3, "a.omn", &key());
        for j in [0, 1, 300] {
            let hash = blake3::hash(&by_hand(j));
            assert_eq!(stream.word(j), first_word(hash.as_bytes()));
        }
        assert_eq!(stream.address().0, *blake3::hash(&by_hand(0)).as_bytes());
    }

    #[test]
    fn golden_vectors() {
        let stream = Stream::new(7, SAMPLE, 3, "a.omn", &key());
        let words = [stream.word(0), stream.word(1)];
        assert_eq!(words, GOLDEN_WORDS);
        assert_eq!(stream.uniform(0).to_bits(), GOLDEN_UNIFORM);
        let diagnostic: Vec<u64> = diagnostic_stream(7, &Key::Int(0)).skip(7).take(2).collect();
        assert_eq!(diagnostic, GOLDEN_DIAGNOSTIC);
    }

    const GOLDEN_WORDS: [u64; 2] = [8636322929135508753, 8378515884252179599];
    const GOLDEN_UNIFORM: u64 = 0x3fdd_f698_7c99_2bb6;
    const GOLDEN_DIAGNOSTIC: [u64; 2] = [7177036424374912230, 14842595972620796337];

    #[test]
    fn reset_reuses_the_stream() {
        let mut stream = Stream::new(0, FIT, 0, "b.omn", &Key::Int(1));
        stream.reset(7, SAMPLE, 3, "a.omn", &key());
        assert_eq!(stream.address(), Stream::new(7, SAMPLE, 3, "a.omn", &key()).address());
    }

    #[test]
    fn uniforms_stay_inside_the_unit_interval() {
        assert_eq!(unit_uniform(0), f64::EPSILON / 2.0);
        assert_eq!(unit_uniform(u64::MAX), 1.0 - f64::EPSILON / 2.0);
    }

    #[test]
    fn integers_reject_the_uneven_tail() {
        // 2^64 = 3 * 6148914691236517205 + 1, so only the last word is refused.
        assert_eq!(reject(10, 12, |j| [u64::MAX, 4][j as usize]), 11);
        assert_eq!(reject(10, 12, |_| u64::MAX - 1), 12);
        assert_eq!(reject(i64::MIN, i64::MAX, |_| 0), i64::MIN);
        assert_eq!(reject(i64::MIN, i64::MAX, |_| u64::MAX), i64::MAX);
        assert_eq!(reject(5, 5, |_| 99), 5);
    }
}
