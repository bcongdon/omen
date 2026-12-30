//! Keyed BLAKE3 draws, rule 3 of the stochastic semantics.
//!
//! A uniform is a pure function of the seed, stage, world, namespace, key and
//! subcounter, so visitation order, policy and scenario cannot move a draw.

use crate::blake;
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

    /// The same with one of the digests found before, if it has it.
    pub(crate) fn seal_from(&mut self, known: &Digests, lane: usize) -> Address {
        match known.get(lane, &self.prefix) {
            Some(digest) => {
                self.address = Address(digest);
                self.address
            }
            None => self.seal(),
        }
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
    Words::at(&input, 0)
}

/// Bundle 1 changes only the reserved AR(1) domain. The key is already tagged.
pub(crate) fn ar1_prefix(
    seed: u64,
    world: i64,
    namespace: &str,
    key: &[u8],
    start: i64,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(96 + namespace.len() + key.len());
    out.extend_from_slice(b"omen/ar1-xof/1");
    out.extend_from_slice(&seed.to_le_bytes());
    put_str(SAMPLE, &mut out);
    put_int(2, world, &mut out);
    put_str(&format!("omen/ar1:{namespace}"), &mut out);
    out.push(5);
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(key);
    put_int(3, start, &mut out);
    out
}

impl Words {
    pub(crate) fn at(input: &[u8], tick: u32) -> Self {
        let mut reader = blake3::Hasher::new().update(input).finalize_xof();
        reader.set_position(u64::from(tick) * 8);
        Self { reader, block: [0; 64], at: 64 }
    }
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

/// Digests at subcounter zero of the addresses that several worlds are about to
/// read, found side by side.
#[derive(Default)]
pub(crate) struct Digests {
    /// One hash input after another, each with its subcounter.
    inputs: Vec<u8>,
    length: usize,
    /// The lane of each input.
    lanes: Vec<usize>,
    found: Vec<[u8; 32]>,
}

impl Digests {
    pub(crate) fn clear(&mut self) {
        self.inputs.clear();
        self.lanes.clear();
        self.found.clear();
    }

    /// Adds the address that a stream holds. False if it does not fit the rest.
    pub(crate) fn add(&mut self, lane: usize, stream: &Stream) -> bool {
        let length = stream.prefix.len() + 8;
        if self.lanes.is_empty() {
            self.length = length;
        }
        if length != self.length || length > blake::LONGEST {
            return false;
        }
        self.inputs.extend_from_slice(&stream.prefix);
        self.inputs.extend_from_slice(&[0; 8]);
        self.lanes.push(lane);
        true
    }

    /// Adds the first address for another world.
    pub(crate) fn again(&mut self, lane: usize, stage: &str, world: i64) {
        // The domain, the seed, the stage as text and a tag come before it.
        let at = self.inputs.len() + DOMAIN.len() + 8 + 5 + stage.len() + 1;
        self.inputs.extend_from_within(..self.length);
        self.inputs[at..at + 8].copy_from_slice(&world.to_le_bytes());
        self.lanes.push(lane);
    }

    pub(crate) fn find(&mut self) {
        self.found.resize(self.lanes.len(), [0; 32]);
        let inputs = self.inputs.chunks(self.length.max(1) * blake::WIDTH);
        for (inputs, found) in inputs.zip(self.found.chunks_mut(blake::WIDTH)) {
            if found.len() >= blake::WORTH {
                blake::hash(inputs, self.length, found);
                continue;
            }
            for (input, found) in inputs.chunks(self.length).zip(found) {
                *found = *blake3::hash(input).as_bytes();
            }
        }
    }

    fn get(&self, lane: usize, prefix: &[u8]) -> Option<[u8; 32]> {
        let place = self.lanes.binary_search(&lane).ok()?;
        let input = &self.inputs[place * self.length..(place + 1) * self.length];
        // Nothing depends on a guess about what a world would read.
        (input[..self.length - 8] == *prefix).then(|| self.found[place])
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
    fn ar1_xof_vectors_and_seek() {
        let mut key = Vec::new();
        Key::Str("w".into()).encode(&mut key);
        let bytes = ar1_prefix(7, 3, "a.omn::at", &key, 21915);
        assert_eq!(bytes.len(), 85);
        let mut sequential = Words::at(&bytes, 0);
        let mut first = 0;
        for (tick, word, uniform) in [
            (0, 0x8d059105a608503e, 0x3fe1a0b220b4c10b),
            (1, 0x43dbad5eb6e3ee4f, 0x3fd0f6eb57adb8fa),
            (7, 0xe33b556b6f6158c9, 0x3fec676aad6dec2b),
            (8, 0x3b2ec856e4f05d14, 0x3fcd97642b72782c),
            (63, 0xddb5fa6d1776567f, 0x3febb6bf4da2eecb),
            (64, 0x02063a020f5c0d26, 0x3f8031d0107ae040),
            (1048575, 0x5781bbbc8897089d, 0x3fd5e06eef2225c2),
        ] {
            assert_eq!(sequential.nth((tick - first) as usize), Some(word));
            assert_eq!(Words::at(&bytes, tick).next(), Some(word));
            assert_eq!(unit_uniform(word).to_bits(), uniform);
            first = tick + 1;
        }
    }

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
