//! Results of repeatable calls, kept between populations and between runs.
//!
//! A repeatable call gives one value per world, whatever the policy or scenario.
//! A [`Row`] holds that value with everything else the call leaves behind for an
//! observer: what its sites produced, the hidden inputs it read and the fits it
//! used. It does not hold the draws. A call answered from a row owes the world
//! its draws, and the machine makes good on that before any draw that could meet
//! them, so conflicting addresses are still found where they always were.
//!
//! Two answered calls may owe draws at one address. They only stand side by side
//! once both have really run in that world without a conflict. A [`Pairs`] bit
//! records it.

use crate::codec::{self, Reader, put_count, put_text, put_u32, put_u64};
use crate::machine::{Belief, Fit, FitUse, Group, Scales, Spot, Tally};
use crate::num::Mode;
use crate::program::{Inputs, Program};
use crate::value::Val;
use omen_mir::{AxisId, CodeId, LatentId, Module, SiteId};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Worlds in a chunk. Chunks start at multiples of it, so a small population is
/// a prefix of a large one.
pub const CHUNK: usize = 1024;

/// Memory for rows in one invocation. Later chunks may use half of it, so that
/// the first, which every sweep reads, always has room.
const MEMORY: usize = 64 << 20;

/// Changes with any encoding in this file or in [`codec`].
const CODEC: u32 = 1;

/// What a stored object is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Kind {
    Module = 1,
    Fit = 2,
    Rows = 3,
}

/// Storage that outlives a run. The host supplies it. Nothing it does can fail
/// a run: a problem is a miss. Rows are asked for only between worlds.
pub trait Store: Sync {
    /// Names the build that makes and reads these objects.
    fn build(&self) -> [u8; 32];
    /// The object with exactly this manifest, saved in this run or another.
    fn load(&self, kind: Kind, manifest: &[u8]) -> Option<Vec<u8>>;
    fn save(&self, kind: Kind, manifest: Vec<u8>, payload: Vec<u8>);
}

/// The start of every manifest.
pub fn manifest(store: &dyn Store, kind: Kind) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    out.push(kind as u8);
    put_u32(CODEC, &mut out);
    put_text(omen_diag::ABI_VERSION, &mut out);
    put_text(omen_mir::ENGINE, &mut out);
    put_text(omen_mir::RNG_BUNDLE_ID, &mut out);
    put_u32(omen_mir::FORMAT, &mut out);
    out.extend_from_slice(&store.build());
    out
}

/// What one call in one world gives and leaves behind.
#[derive(Clone)]
pub struct Row {
    pub result: Val,
    pub tallies: Arc<[Tally]>,
    pub beliefs: Arc<[Belief]>,
    pub fits: Arc<[Arc<FitUse>]>,
}

/// Rows by world, from a multiple of [`CHUNK`].
pub type Chunk = Vec<Option<Row>>;

/// Worlds of one chunk in which two calls agree on every shared address.
pub type Pairs = [u64; CHUNK / 64];

#[derive(Default)]
struct Slot<T> {
    held: Arc<T>,
    /// The store has it, or it came from there.
    stored: bool,
    /// Whether anyone has looked for it in the store.
    asked: bool,
    /// Worlds of the largest population that used this chunk.
    span: usize,
}

/// One call with fixed arguments under the scales that reach it.
pub struct Vector {
    pub id: u32,
    code: CodeId,
    scales: Vec<(u32, i128, i128)>,
    args: Vec<u8>,
    chunks: Mutex<BTreeMap<usize, Slot<Chunk>>>,
}

#[derive(PartialEq, Eq, Hash)]
struct Call {
    code: u32,
    scales: Vec<(u32, i128, i128)>,
    args: Vec<u8>,
}

/// Two vectors, smaller ID first, and a chunk.
type Couple = (u32, u32, usize);

/// Every vector by ID, and the IDs.
type Vectors = (HashMap<Call, u32>, Vec<Arc<Vector>>);

pub struct Bank<'s> {
    program: &'s Program,
    inputs: &'s Inputs,
    store: Option<&'s dyn Store>,
    vectors: Mutex<Vectors>,
    pairs: Mutex<BTreeMap<Couple, Slot<Pairs>>>,
    names: Names,
    bytes: AtomicUsize,
    fits: AtomicUsize,
}

/// Fits looked for in the store by one invocation. A prior that varies by world
/// would otherwise ask once per world.
const FITS: usize = 64;

/// Worlds of a population in a chunk.
fn span(worlds: usize, chunk: usize) -> usize {
    worlds.saturating_sub(chunk * CHUNK).min(CHUNK)
}

/// Memory of a row, roughly.
fn room(row: &Row) -> usize {
    codec::size(&row.result) + size_of_val(&*row.tallies) + size_of_val(&*row.beliefs) + 128
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<'s> Bank<'s> {
    pub fn new(program: &'s Program, inputs: &'s Inputs, store: Option<&'s dyn Store>) -> Self {
        Bank {
            program,
            inputs,
            store,
            vectors: Mutex::default(),
            pairs: Mutex::default(),
            names: Names::of(&program.module),
            bytes: AtomicUsize::new(0),
            fits: AtomicUsize::new(0),
        }
    }

    /// Whether rows hold for a population. Its data is the session's, which has
    /// one bank.
    pub fn serves(&self, inputs: &Inputs) -> bool {
        inputs.mode == Mode::Sampled
            && (inputs.seed, inputs.now) == (self.inputs.seed, self.inputs.now)
    }

    /// Whether rows of this chunk are of any use. Without a store only sweeps
    /// and other roots come back for them, and sweeps read the first.
    pub fn wants(&self, chunk: usize) -> bool {
        chunk == 0 || self.store.is_some()
    }

    /// Where to look for one more fit, and its manifest.
    pub fn fit(&self, fit: &Fit<'_>, mode: Mode) -> Option<(&'s dyn Store, Vec<u8>)> {
        let store = self.store?;
        if self.fits.fetch_add(1, Ordering::Relaxed) >= FITS {
            return None;
        }
        let mut out = manifest(store, Kind::Fit);
        out.push(u8::from(mode == Mode::Exact));
        put_u64(self.inputs.seed, &mut out);
        let used = FitUse {
            site: fit.site,
            family: fit.family,
            prior: fit.prior.clone(),
            variance: fit.variance,
            log: fit.log.clone(),
        };
        let mut content = Vec::new();
        if !put_fit(&used, &self.program.module, &mut content) {
            return None;
        }
        out.extend_from_slice(blake3::hash(&content).as_bytes());
        Some((store, out))
    }

    /// The vector of a call, or `None` when its arguments have no stored form.
    pub fn vector(&self, code: CodeId, args: &[Val], scales: &Scales) -> Option<Arc<Vector>> {
        let mut bytes = Vec::new();
        for arg in args {
            if !codec::put(arg, &mut bytes) || bytes.len() > 4096 {
                return None;
            }
        }
        let marks = &self.program.facts[code.index()].marks;
        let reaching = scales.iter().filter(|(source, _)| marks.contains(&source.0));
        let mut scales: Vec<_> =
            reaching.map(|(s, factor)| (s.0, factor.numerator(), factor.denominator())).collect();
        scales.sort_unstable();
        let call = Call { code: code.0, scales: scales.clone(), args: bytes.clone() };
        let mut known = lock(&self.vectors);
        let (index, all) = &mut *known;
        let id = *index.entry(call).or_insert_with(|| {
            let id = all.len() as u32;
            all.push(Arc::new(Vector { id, code, scales, args: bytes, chunks: Mutex::default() }));
            id
        });
        Some(all[id as usize].clone())
    }

    /// Whether another row of this size may be kept.
    pub fn admit(&self, chunk: usize, row: &Row) -> bool {
        let size = room(row);
        let limit = if chunk == 0 { MEMORY } else { MEMORY / 2 };
        if self.bytes.fetch_add(size, Ordering::Relaxed) + size <= limit {
            return true;
        }
        self.bytes.fetch_sub(size, Ordering::Relaxed);
        false
    }

    /// Rows for a chunk of a population of `worlds`. The first chunk is read from
    /// the store once. Later ones are read whenever a population comes to them,
    /// so that they need no memory in between.
    pub fn chunk(&self, vector: &Vector, chunk: usize, worlds: usize) -> Arc<Chunk> {
        let mut chunks = lock(&vector.chunks);
        let known = chunks.get(&chunk).filter(|slot| slot.asked);
        if let Some(slot) = known.filter(|slot| !slot.held.is_empty() || !slot.stored) {
            return slot.held.clone();
        }
        let found = self.fetch(self.span(vector, worlds, chunk), |count| {
            let manifest = self.rows_manifest(self.store?, vector, chunk, count)?;
            let bytes = self.store?.load(Kind::Rows, &manifest)?;
            decode(&bytes, count, &self.names)
        });
        // Another worker may have added rows before anyone looked.
        let slot = chunks.entry(chunk).or_default();
        slot.asked = true;
        let Some(found) = found else { return slot.held.clone() };
        let found = Arc::new(found);
        let replaced = std::mem::take(&mut slot.held);
        self.bytes.fetch_sub(replaced.iter().flatten().map(room).sum(), Ordering::Relaxed);
        slot.stored = true;
        if chunk == 0 {
            for row in found.iter().flatten() {
                self.admit(chunk, row);
            }
            slot.held = found.clone();
        }
        found
    }

    /// Rows of a population in a chunk. A call that no world changes has one.
    fn span(&self, vector: &Vector, worlds: usize, chunk: usize) -> usize {
        match self.program.facts[vector.code.index()].random {
            true => span(worlds, chunk),
            false => 1,
        }
    }

    /// A whole chunk serves any population. A partial one only its own size.
    fn fetch<T>(&self, count: usize, load: impl Fn(usize) -> Option<T>) -> Option<T> {
        self.store?;
        let whole = if count == 1 { None } else { load(CHUNK) };
        whole.or_else(|| (count < CHUNK).then(|| load(count)).flatten())
    }

    pub fn pairs(&self, a: &Vector, b: &Vector, chunk: usize, worlds: usize) -> Arc<Pairs> {
        let (a, b) = if a.id <= b.id { (a, b) } else { (b, a) };
        let mut pairs = lock(&self.pairs);
        if let Some(slot) = pairs.get(&(a.id, b.id, chunk)).filter(|slot| slot.asked) {
            return slot.held.clone();
        }
        let found = self.fetch(span(worlds, chunk), |count| {
            let manifest = self.pairs_manifest(self.store?, a, b, chunk, count)?;
            let bytes = self.store?.load(Kind::Rows, &manifest)?;
            let (words, rest) = bytes.as_chunks::<8>();
            let words: Vec<u64> = words.iter().map(|b| u64::from_le_bytes(*b)).collect();
            words.try_into().ok().filter(|_| rest.is_empty())
        });
        let slot = pairs.entry((a.id, b.id, chunk)).or_default();
        slot.asked = true;
        if let Some(found) = found {
            slot.held = Arc::new(found);
            slot.stored = true;
        }
        slot.held.clone()
    }

    /// Adds rows by world. Rows already there stay.
    pub fn add(&self, vector: &Vector, rows: Vec<(usize, Row)>, worlds: usize) {
        let mut chunks = lock(&vector.chunks);
        for (world, row) in rows {
            let chunk = world / CHUNK;
            let slot = chunks.entry(chunk).or_default();
            slot.span = slot.span.max(self.span(vector, worlds, chunk));
            let held = Arc::make_mut(&mut slot.held);
            if held.is_empty() {
                held.resize(CHUNK, None);
            }
            held[world % CHUNK].get_or_insert(row);
        }
        if let Some(store) = self.store {
            for (chunk, slot) in chunks.range_mut(1..) {
                let full = slot.span > 0 && slot.held.iter().flatten().count() == slot.span;
                if full && !slot.stored && self.put(store, vector, *chunk, slot) {
                    let rows = std::mem::take(&mut slot.held);
                    let size = rows.iter().flatten().map(room).sum();
                    self.bytes.fetch_sub(size, Ordering::Relaxed);
                }
            }
        }
    }

    fn put(
        &self,
        store: &dyn Store,
        vector: &Vector,
        chunk: usize,
        slot: &mut Slot<Chunk>,
    ) -> bool {
        let manifest = self.rows_manifest(store, vector, chunk, slot.span);
        let payload = encode(&slot.held[..slot.span], &self.program.module);
        if let Some((manifest, payload)) = manifest.zip(payload) {
            store.save(Kind::Rows, manifest, payload);
            slot.stored = true;
        }
        slot.stored
    }

    pub fn agree(&self, a: u32, b: u32, agreed: Vec<usize>, worlds: usize) {
        let mut pairs = lock(&self.pairs);
        for world in agreed {
            let chunk = world / CHUNK;
            let slot = pairs.entry((a.min(b), a.max(b), chunk)).or_default();
            slot.span = slot.span.max(span(worlds, chunk));
            Arc::make_mut(&mut slot.held)[world % CHUNK / 64] |= 1 << (world % 64);
        }
    }

    /// Hands everything new to the store.
    pub fn publish(&self) {
        let Some(store) = self.store else { return };
        let vectors = lock(&self.vectors).1.clone();
        let mut kept = vec![false; vectors.len()];
        for vector in &vectors {
            for (chunk, slot) in lock(&vector.chunks).iter_mut() {
                kept[vector.id as usize] |= slot.stored;
                let present = slot.held.iter().flatten().count();
                // Arguments that vary by world leave a row here and there.
                if slot.stored || slot.span == 0 || present < slot.span.div_ceil(4) {
                    continue;
                }
                kept[vector.id as usize] |= self.put(store, vector, *chunk, slot);
            }
        }
        for ((a, b, chunk), slot) in lock(&self.pairs).iter_mut() {
            let ends = (*a as usize, *b as usize);
            if slot.stored || slot.span == 0 || !kept[ends.0] || !kept[ends.1] {
                continue;
            }
            let (a, b) = (&vectors[ends.0], &vectors[ends.1]);
            if let Some(manifest) = self.pairs_manifest(store, a, b, *chunk, slot.span) {
                let payload = slot.held.iter().flat_map(|word| word.to_le_bytes()).collect();
                store.save(Kind::Rows, manifest, payload);
                slot.stored = true;
            }
        }
    }

    /// Everything a row depends on besides its place in the chunk.
    fn rows_manifest(
        &self,
        store: &dyn Store,
        vector: &Vector,
        chunk: usize,
        count: usize,
    ) -> Option<Vec<u8>> {
        let module = &self.program.module;
        let facts = &self.program.facts[vector.code.index()];
        let mut out = manifest(store, Kind::Rows);
        put_text("rows", &mut out);
        out.extend_from_slice(self.program.slices()[vector.code.index()].as_ref()?);
        put_u64(self.inputs.seed, &mut out);
        put_u64(self.inputs.now as u64, &mut out);
        let mut hooks: Vec<_> = facts.hooks.iter().map(|h| *h as usize).collect();
        hooks.sort_by_key(|h| &module.hooks[*h].id);
        put_count(hooks.len(), &mut out);
        for hook in hooks {
            put_text(&module.hooks[hook].id, &mut out);
            let mut value = Vec::new();
            if !codec::put(self.inputs.data[hook].as_ref()?, &mut value) {
                return None;
            }
            out.extend_from_slice(blake3::hash(&value).as_bytes());
        }
        let mut scales: Vec<_> = vector.scales.clone();
        scales.sort_by_key(|s| &module.sources[s.0 as usize].id);
        put_count(scales.len(), &mut out);
        for (source, num, den) in scales {
            put_text(&module.sources[source as usize].id, &mut out);
            out.extend_from_slice(&num.to_le_bytes());
            out.extend_from_slice(&den.to_le_bytes());
        }
        put_count(vector.args.len(), &mut out);
        out.extend_from_slice(&vector.args);
        put_u64((chunk * CHUNK) as u64, &mut out);
        put_u32(count as u32, &mut out);
        Some(out)
    }

    /// The order of the two vectors depends only on what they are.
    fn pairs_manifest(
        &self,
        store: &dyn Store,
        a: &Vector,
        b: &Vector,
        chunk: usize,
        count: usize,
    ) -> Option<Vec<u8>> {
        let part = |v| Some(*blake3::hash(&self.rows_manifest(store, v, chunk, count)?).as_bytes());
        let mut ends = [part(a)?, part(b)?];
        ends.sort_unstable();
        let mut out = manifest(store, Kind::Rows);
        put_text("pairs", &mut out);
        ends.iter().for_each(|end| out.extend_from_slice(end));
        Some(out)
    }
}

// ---- chunks -----------------------------------------------------------

/// Places in this module by stable name.
struct Names {
    sites: HashMap<String, SiteId>,
    latents: HashMap<String, LatentId>,
    axes: HashMap<String, AxisId>,
}

impl Names {
    fn of(module: &Module) -> Names {
        fn index<T>(ids: impl Iterator<Item = String>, id: fn(u32) -> T) -> HashMap<String, T> {
            ids.zip(0..).map(|(name, n)| (name, id(n))).collect()
        }
        Names {
            sites: index(module.sites.iter().cloned(), SiteId),
            latents: index(module.latents.iter().map(|l| l.id.clone()), LatentId),
            axes: index(module.axes.iter().map(|a| a.id.clone()), AxisId),
        }
    }
}

fn put_fit(fit: &FitUse, module: &Module, out: &mut Vec<u8>) -> bool {
    put_text(&module.sites[fit.site.index()], out);
    out.push(codec::law_code(fit.family));
    out.push(u8::from(fit.variance.is_some()));
    fit.variance.is_none_or(|v| codec::put(&Val::Num(v), out))
        && codec::put(&Val::Law(fit.prior.clone()), out)
        && codec::put(&Val::List(fit.log.clone()), out)
}

fn get_fit(from: &mut Reader<'_>, names: &Names) -> Option<FitUse> {
    let site = *names.sites.get(from.text()?)?;
    let family = codec::law_of(from.u8()?)?;
    let variance = if from.flag()? { Some(codec::get(from)?.number()?) } else { None };
    let Val::Law(prior) = codec::get(from)? else { return None };
    let Val::List(log) = codec::get(from)? else { return None };
    Some(FitUse { site, family, prior, variance, log })
}

/// Splits a row as [`codec::flatten`] splits a value.
fn flatten(row: &Row, fits: &mut Vec<Arc<FitUse>>, module: &Module) -> Option<(Vec<u8>, Vec<u64>)> {
    let (mut shape, mut leaves) = (Vec::new(), Vec::new());
    if !codec::flatten(&row.result, &mut shape, &mut leaves) {
        return None;
    }
    put_count(row.tallies.len(), &mut shape);
    for tally in row.tallies.iter() {
        let (kind, name) = match tally.spot {
            Spot::Site(site) => (0, &module.sites[site.index()]),
            Spot::Latent(id) => (1, &module.latents[id.index()].id),
        };
        shape.push(kind);
        put_text(name, &mut shape);
        leaves.push(u64::from(tally.count));
        shape.push(u8::from(tally.sums.is_some()));
        leaves.extend(tally.sums.iter().flat_map(|(s, q)| [s.to_bits(), q.to_bits()]));
    }
    put_count(row.beliefs.len(), &mut shape);
    for belief in row.beliefs.iter() {
        let (kind, name) = match belief.group {
            Group::Latent(id) => (0, &module.latents[id.index()].id),
            Group::Believe(site) => (1, &module.sites[site.index()]),
            Group::Prior(axis) => (2, &module.axes[axis.index()].id),
        };
        shape.push(kind);
        put_text(name, &mut shape);
        leaves.extend([belief.address, belief.value.to_bits()]);
    }
    put_count(row.fits.len(), &mut shape);
    for fit in row.fits.iter() {
        let place = fits.iter().position(|known| known.alike(fit)).unwrap_or_else(|| {
            fits.push(fit.clone());
            fits.len() - 1
        });
        put_count(place, &mut shape);
    }
    Some((shape, leaves))
}

fn unflatten(
    shape: &mut Reader<'_>,
    leaves: &mut impl Iterator<Item = u64>,
    fits: &[Arc<FitUse>],
    names: &Names,
) -> Option<Row> {
    let finite = |bits: u64| Some(f64::from_bits(bits)).filter(|x| x.is_finite());
    let result = codec::unflatten(shape, leaves)?;
    let mut tallies = Vec::new();
    for _ in 0..shape.count()? {
        let kind = shape.u8()?;
        let name = shape.text()?;
        let spot = match kind {
            0 => Spot::Site(*names.sites.get(name)?),
            1 => Spot::Latent(*names.latents.get(name)?),
            _ => return None,
        };
        let count = u32::try_from(leaves.next()?).ok()?;
        // Squares may overflow, so these are not checked.
        let sums = match shape.flag()? {
            true => Some((f64::from_bits(leaves.next()?), f64::from_bits(leaves.next()?))),
            false => None,
        };
        tallies.push(Tally { spot, count, sums, weight: 1.0, mixed: false });
    }
    let mut beliefs = Vec::new();
    for _ in 0..shape.count()? {
        let kind = shape.u8()?;
        let name = shape.text()?;
        let group = match kind {
            0 => Group::Latent(*names.latents.get(name)?),
            1 => Group::Believe(*names.sites.get(name)?),
            2 => Group::Prior(*names.axes.get(name)?),
            _ => return None,
        };
        beliefs.push(Belief { group, address: leaves.next()?, value: finite(leaves.next()?)? });
    }
    let mut used = Vec::new();
    for _ in 0..shape.count()? {
        used.push(fits.get(shape.u32()? as usize)?.clone());
    }
    if !shape.done() {
        return None;
    }
    let (tallies, beliefs, fits) = (tallies.into(), beliefs.into(), used.into());
    Some(Row { result, tallies, beliefs, fits })
}

/// Columns of leaves by shape. A column that never changes is written once, and
/// one that changes little as small offsets from its least value.
fn encode(rows: &[Option<Row>], module: &Module) -> Option<Vec<u8>> {
    let mut fits = Vec::new();
    let mut shapes: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut groups: Vec<(Vec<u8>, Vec<Vec<u64>>)> = Vec::new();
    let mut place = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(row) = row else {
            place.push(0);
            continue;
        };
        let (shape, leaves) = flatten(row, &mut fits, module)?;
        let next = groups.len();
        let group = *shapes.entry(shape).or_insert_with_key(|shape| {
            groups.push((shape.clone(), Vec::new()));
            next
        });
        groups[group].1.push(leaves);
        place.push(u16::try_from(group + 1).ok()?);
    }
    let mut out = Vec::new();
    put_count(fits.len(), &mut out);
    for fit in &fits {
        if !put_fit(fit, module, &mut out) {
            return None;
        }
    }
    put_count(rows.len(), &mut out);
    put_column(&place.iter().map(|p| u64::from(*p)).collect::<Vec<_>>(), &mut out);
    put_count(groups.len(), &mut out);
    for (shape, rows) in &groups {
        put_count(shape.len(), &mut out);
        out.extend_from_slice(shape);
        let width = rows[0].len();
        put_count(width, &mut out);
        let mut column = Vec::with_capacity(rows.len());
        for leaf in 0..width {
            column.clear();
            column.extend(rows.iter().map(|row| row[leaf]));
            put_column(&column, &mut out);
        }
    }
    Some(out)
}

fn put_column(column: &[u64], out: &mut Vec<u8>) {
    let least = column.iter().copied().min_by_key(|n| *n as i64).unwrap_or(0);
    let widest = column.iter().map(|n| n.wrapping_sub(least)).max().unwrap_or(0);
    let width = match widest {
        0 => 0,
        1..=0xff => 1,
        0x100..=0xffff => 2,
        0x1_0000..=0xffff_ffff => 4,
        _ => 8,
    };
    out.push(width as u8);
    put_u64(least, out);
    for value in column {
        out.extend_from_slice(&value.wrapping_sub(least).to_le_bytes()[..width]);
    }
}

fn get_column(from: &mut Reader<'_>, count: usize) -> Option<Vec<u64>> {
    let width = from.u8()? as usize;
    let least = from.u64()?;
    if width == 0 {
        return Some(vec![least; count]);
    }
    if !matches!(width, 1 | 2 | 4 | 8) {
        return None;
    }
    let bytes = from.take(count.checked_mul(width)?)?;
    let offset = |b: &[u8]| {
        let mut word = [0; 8];
        word[..width].copy_from_slice(b);
        least.wrapping_add(u64::from_le_bytes(word))
    };
    Some(bytes.chunks_exact(width).map(offset).collect())
}

fn decode(bytes: &[u8], count: usize, names: &Names) -> Option<Chunk> {
    let mut from = Reader(bytes);
    let mut fits = Vec::new();
    for _ in 0..from.count()? {
        fits.push(Arc::new(get_fit(&mut from, names)?));
    }
    if from.u32()? as usize != count || count > CHUNK {
        return None;
    }
    let place = get_column(&mut from, count)?;
    let groups = from.count()?;
    let mut rows: Chunk = vec![None; CHUNK];
    let mut seen = 0;
    for group in 1..=groups as u64 {
        let size = from.count()?;
        let shape = from.take(size)?;
        let own: Vec<usize> = (0..count).filter(|row| place[*row] == group).collect();
        seen += own.len();
        let width = from.u32()? as usize;
        // Each column takes nine bytes or more.
        if width > from.0.len() / 9 {
            return None;
        }
        let columns =
            (0..width).map(|_| get_column(&mut from, own.len())).collect::<Option<Vec<_>>>()?;
        for (at, row) in own.into_iter().enumerate() {
            let mut leaves = columns.iter().map(|column| column[at]);
            rows[row] = Some(unflatten(&mut Reader(shape), &mut leaves, &fits, names)?);
            if leaves.next().is_some() {
                return None;
            }
        }
    }
    let present = place.iter().filter(|p| **p != 0).count();
    (from.done() && seen == present).then_some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::num::Num;

    #[test]
    fn columns_keep_every_word() {
        for column in [
            vec![],
            vec![5; 9],
            vec![(-3i64) as u64, 4, 0],
            vec![1000, 0, 65_535],
            vec![0, 1 << 31, 7],
            vec![f64::MIN_POSITIVE.to_bits(), (-0.0f64).to_bits(), 0, u64::MAX],
        ] {
            let mut bytes = Vec::new();
            put_column(&column, &mut bytes);
            let mut reader = Reader(&bytes);
            assert_eq!(get_column(&mut reader, column.len()), Some(column));
            assert!(reader.done());
        }
    }

    fn module() -> Module {
        omen_mir::check(
            "m.omn",
            &BTreeMap::from([(
                "m.omn".into(),
                "report r = sample(\"k\", Bernoulli(1), hidden_at(date(\"2031-01-01\")));".into(),
            )]),
        )
        .compiled
        .unwrap()
        .module
    }

    #[test]
    fn chunks_survive_storage_and_refuse_damage() {
        let module = module();
        let names = Names::of(&module);
        let site = SiteId(0);
        let row = |world: i64| Row {
            result: match world % 3 {
                0 => Val::By(Arc::new((Val::Date(90), None))),
                _ => Val::By(Arc::new((Val::Date(90), Some(Val::Date(world))))),
            },
            tallies: Arc::from([Tally {
                spot: Spot::Site(site),
                count: 2,
                sums: Some((world as f64, 0.5)),
                weight: 1.0,
                mixed: false,
            }]),
            beliefs: Arc::from([Belief {
                group: Group::Believe(site),
                address: 1 << 63,
                value: -0.0,
            }]),
            fits: Arc::from([Arc::new(FitUse {
                site,
                family: omen_mir::Law::Bernoulli,
                prior: Arc::new(crate::Dist::Named(
                    omen_mir::Law::Beta,
                    vec![Val::Num(Num::ONE), Val::Num(Num::int(4))],
                )),
                variance: None,
                log: Arc::from([Val::Bool(true)]),
            })]),
        };
        let rows: Vec<Option<Row>> = (0..70).map(|w| (w != 5).then(|| row(w))).collect();
        let bytes = encode(&rows, &module).unwrap();
        let back = decode(&bytes, 70, &names).unwrap();
        assert_eq!(back.len(), CHUNK);
        for (world, was) in rows.iter().enumerate() {
            let (Some(was), Some(now)) = (was, &back[world]) else {
                assert!(was.is_none() && back[world].is_none());
                continue;
            };
            assert!(codec::same(&was.result, &now.result));
            assert_eq!((&was.tallies, &was.beliefs), (&now.tallies, &now.beliefs));
            assert!(now.beliefs[0].value.is_sign_negative() && was.fits[0].alike(&now.fits[0]));
        }
        assert!(decode(&bytes, 71, &names).is_none());
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end], 70, &names).is_none(), "cut at {end}");
        }
        let longer = [&bytes[..], &[0]].concat();
        assert!(decode(&longer, 70, &names).is_none());
        // Damage never panics. The store's checksum is what rejects it.
        for at in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[at] ^= 0x55;
            let _ = decode(&bad, 70, &names);
        }
    }
}
