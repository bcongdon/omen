//! The buffers behind `alloc`, `invoke` and `free`.
//!
//! Every buffer a host may name is registered with its length, so a wrong
//! address, a wrong length or a second `free` is refused without touching
//! memory. Addresses are `usize`, which lets the same code be tested natively.

use crate::{MAX_REQUEST, handle, refusal};
use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Where buffers come from. Tests substitute one that runs out of memory.
#[derive(Clone, Copy)]
struct Allocator {
    /// As `alloc_zeroed`: null when memory is exhausted.
    alloc_zeroed: unsafe fn(Layout) -> *mut u8,
    /// As `dealloc`.
    dealloc: unsafe fn(*mut u8, Layout),
}

const GLOBAL: Allocator = Allocator { alloc_zeroed, dealloc };

/// A byte buffer owned by the registry, held as the raw parts the host sees.
struct Block {
    start: NonNull<u8>,
    len: usize,
    allocator: Allocator,
}

// SAFETY: a block owns its buffer alone and is only reached through the
// registry's lock.
unsafe impl Send for Block {}

impl Block {
    /// A zeroed buffer of at least one byte, or `None` when memory is exhausted.
    ///
    /// Uses the allocator directly. A `Vec` grown with `try_reserve_exact` and
    /// boxed trapped when released in the optimized `wasm32` build (rustc 1.100.1).
    fn zeroed(allocator: Allocator, len: usize) -> Option<Block> {
        let layout = Layout::array::<u8>(len).ok().filter(|l| l.size() > 0)?;
        // SAFETY: the layout has a nonzero size.
        let start = NonNull::new(unsafe { (allocator.alloc_zeroed)(layout) })?;
        // Built only now, because dropping a block releases its buffer.
        Some(Block { start, len, allocator })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `start` and `len` describe a live, initialized allocation.
        unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.len) }
    }

    fn fill(&mut self, from: &[u8]) {
        // SAFETY: as above, and `&mut self` excludes other views from Rust.
        let to = unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.len) };
        to[..from.len()].copy_from_slice(from);
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        let layout = Layout::array::<u8>(self.len).expect("it was allocated with this layout");
        // SAFETY: allocated in `zeroed` with this layout and released only here.
        unsafe { (self.allocator.dealloc)(self.start.as_ptr(), layout) };
    }
}

/// The state of one instance.
pub struct Memory {
    blocks: Mutex<BTreeMap<usize, Block>>,
    busy: AtomicBool,
    allocator: Allocator,
}

/// Clears the busy flag however `invoke` ends.
struct Busy<'a>(&'a AtomicBool);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Default for Memory {
    fn default() -> Self {
        Self::new()
    }
}

impl Memory {
    pub const fn new() -> Memory {
        Self::with_allocator(GLOBAL)
    }

    const fn with_allocator(allocator: Allocator) -> Memory {
        let blocks = Mutex::new(BTreeMap::new());
        Memory { blocks, busy: AtomicBool::new(false), allocator }
    }

    fn blocks(&self) -> MutexGuard<'_, BTreeMap<usize, Block>> {
        // The map is never left half updated, so a poisoned lock is still good.
        self.blocks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn register(&self, block: Block) -> usize {
        let address = block.start.as_ptr() as usize;
        self.blocks().insert(address, block);
        address
    }

    /// The address of a new zeroed request buffer. Zero refuses an empty or
    /// oversized request, or reports that memory is exhausted.
    pub fn alloc(&self, len: u32) -> usize {
        let len = len as usize;
        if len == 0 || len > MAX_REQUEST {
            return 0;
        }
        Block::zeroed(self.allocator, len).map_or(0, |block| self.register(block))
    }

    /// Releases a buffer. Unknown pairs are ignored and reported as `false`.
    pub fn free(&self, address: usize, len: u32) -> bool {
        let mut blocks = self.blocks();
        let known = blocks.get(&address).is_some_and(|b| b.len == len as usize);
        known && blocks.remove(&address).is_some()
    }

    /// Writes into a live buffer, as a host does through linear memory.
    pub fn write(&self, address: usize, bytes: &[u8]) -> bool {
        match self.blocks().get_mut(&address) {
            Some(block) if block.len >= bytes.len() => {
                block.fill(bytes);
                true
            }
            _ => false,
        }
    }

    /// A copy of the buffer named by an exact `(address, len)` pair.
    pub fn read(&self, address: usize, len: u32) -> Option<Vec<u8>> {
        let blocks = self.blocks();
        let block = blocks.get(&address).filter(|b| b.len == len as usize)?;
        Some(block.bytes().to_vec())
    }

    /// Answers the request in a buffer with a new buffer that the caller frees.
    /// `None` only when the response cannot be allocated.
    pub fn invoke(&self, address: usize, len: u32) -> Option<(usize, u32)> {
        self.invoke_with(address, len, handle)
    }

    fn invoke_with(
        &self,
        address: usize,
        len: u32,
        handler: impl FnOnce(&[u8]) -> Vec<u8>,
    ) -> Option<(usize, u32)> {
        if self.busy.swap(true, Ordering::Acquire) {
            // A trap leaves the flag set, so this also retires a broken instance.
            return self.publish(&refusal(
                "This instance is already answering a request, or a request trapped in it. Use one instance per worker and replace it after a trap.",
            ));
        }
        let _busy = Busy(&self.busy);
        let response = match self.read(address, len) {
            // Copied, so nothing the host does meanwhile can move the input.
            Some(request) => catch_unwind(AssertUnwindSafe(|| handler(&request)))
                .unwrap_or_else(|_| crate::broken()),
            None => refusal("The request is not a buffer from `alloc` with that length."),
        };
        self.publish(&response)
    }

    fn publish(&self, response: &[u8]) -> Option<(usize, u32)> {
        let len = u32::try_from(response.len()).ok()?;
        let mut block = Block::zeroed(self.allocator, response.len())?;
        block.fill(response);
        Some((self.register(block), len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::cell::Cell;

    fn send(memory: &Memory, bytes: &[u8]) -> (usize, u32) {
        let address = memory.alloc(bytes.len() as u32);
        assert_ne!(address, 0);
        assert!(memory.write(address, bytes));
        (address, bytes.len() as u32)
    }

    fn take(memory: &Memory, (address, len): (usize, u32)) -> Value {
        let response = serde_json::from_slice(&memory.read(address, len).unwrap()).unwrap();
        assert!(memory.free(address, len));
        response
    }

    fn guide() -> Vec<u8> {
        let request = json!({"abi": "omen/0", "op": "guide", "entry": null, "files": {}, "options": {}, "data": []});
        request.to_string().into_bytes()
    }

    #[test]
    fn round_trips_a_request() {
        let memory = Memory::new();
        let (address, len) = send(&memory, &guide());
        let response = take(&memory, memory.invoke(address, len).unwrap());
        assert_eq!(response["exit"], 0);
        assert!(memory.free(address, len));
        assert!(memory.blocks().is_empty());
    }

    #[test]
    fn refuses_empty_and_oversized_buffers() {
        let memory = Memory::new();
        assert_eq!(memory.alloc(0), 0);
        assert_eq!(memory.alloc(MAX_REQUEST as u32 + 1), 0);
        assert_eq!(memory.alloc(u32::MAX), 0);
        let largest = memory.alloc(MAX_REQUEST as u32);
        assert!(memory.free(largest, MAX_REQUEST as u32));
    }

    #[test]
    fn frees_only_exact_live_pairs() {
        let memory = Memory::new();
        let address = memory.alloc(8);
        assert!(!memory.free(address, 7));
        assert!(!memory.free(address + 1, 7));
        assert!(!memory.free(0, 0));
        assert!(memory.free(address, 8));
        assert!(!memory.free(address, 8));
    }

    #[test]
    fn answers_bad_ranges_without_reading_them() {
        let memory = Memory::new();
        let address = memory.alloc(8);
        for (at, len) in [(0, 0), (address, 9), (address + 4, 4), (usize::MAX, u32::MAX)] {
            let response = take(&memory, memory.invoke(at, len).unwrap());
            assert_eq!(response["diagnostics"][0]["code"], "E-REQUEST");
            assert_eq!(response["exit"], 2);
        }
        assert!(memory.free(address, 8));
        let freed = take(&memory, memory.invoke(address, 8).unwrap());
        assert_eq!(freed["exit"], 2);
    }

    #[test]
    fn refuses_reentry() {
        let memory = Memory::new();
        let (address, len) = send(&memory, &guide());
        let mut inner = None;
        let outer = memory.invoke_with(address, len, |request| {
            inner = memory.invoke(address, len);
            handle(request)
        });
        assert_eq!(take(&memory, inner.unwrap())["exit"], 2);
        assert_eq!(take(&memory, outer.unwrap())["exit"], 0);
    }

    #[test]
    fn a_panic_leaves_the_instance_usable() {
        let memory = Memory::new();
        let (address, len) = send(&memory, &guide());
        let response = memory.invoke_with(address, len, |_| panic!("deliberate"));
        let response = take(&memory, response.unwrap());
        assert_eq!(
            (&response["exit"], &response["diagnostics"][0]["code"]),
            (&json!(3), &json!("E-INTERNAL"))
        );
        assert_eq!(take(&memory, memory.invoke(address, len).unwrap())["exit"], 0);
    }

    thread_local! {
        /// Allocations left before the injected allocator reports exhaustion.
        static REMAINING: Cell<usize> = const { Cell::new(usize::MAX) };
        static LIVE: Cell<isize> = const { Cell::new(0) };
        static NULL_FREES: Cell<usize> = const { Cell::new(0) };
    }

    unsafe fn limited(layout: Layout) -> *mut u8 {
        let left = REMAINING.get();
        if left == 0 {
            return std::ptr::null_mut();
        }
        REMAINING.set(left - 1);
        LIVE.set(LIVE.get() + 1);
        // SAFETY: the caller upholds the contract of `alloc_zeroed`.
        unsafe { alloc_zeroed(layout) }
    }

    unsafe fn counted(start: *mut u8, layout: Layout) {
        if start.is_null() {
            NULL_FREES.set(NULL_FREES.get() + 1);
            return;
        }
        LIVE.set(LIVE.get() - 1);
        // SAFETY: the caller upholds the contract of `dealloc`.
        unsafe { dealloc(start, layout) }
    }

    /// A fresh instance that may allocate `count` buffers before running out.
    fn exhausted_after(count: usize) -> Memory {
        REMAINING.set(count);
        LIVE.set(0);
        NULL_FREES.set(0);
        Memory::with_allocator(Allocator { alloc_zeroed: limited, dealloc: counted })
    }

    fn balanced(memory: Memory) {
        drop(memory);
        assert_eq!((LIVE.get(), NULL_FREES.get()), (0, 0), "(live buffers, null releases)");
    }

    #[test]
    fn a_failed_request_allocation_releases_nothing() {
        let memory = exhausted_after(0);
        assert_eq!(memory.alloc(8), 0);
        assert!(memory.blocks().is_empty());
        balanced(memory);
    }

    #[test]
    fn a_failed_response_allocation_answers_zero() {
        // A good request, a bad one and a reentrant one each allocate a response.
        for at in [0, 9, usize::MAX] {
            let memory = exhausted_after(1);
            let (address, len) = send(&memory, &guide());
            let target = if at == usize::MAX { address } else { address + at };
            assert_eq!(memory.invoke(target, len), None);
            REMAINING.set(usize::MAX);
            assert_eq!(take(&memory, memory.invoke(address, len).unwrap())["exit"], 0);
            assert!(memory.free(address, len));
            balanced(memory);
        }
        let memory = exhausted_after(1);
        let (address, len) = send(&memory, &guide());
        let outer = memory.invoke_with(address, len, |_| {
            assert_eq!(memory.invoke(address, len), None);
            Vec::new()
        });
        // An empty response cannot be a buffer either.
        assert_eq!(outer, None);
        assert!(memory.free(address, len));
        balanced(memory);
    }

    #[test]
    fn random_call_sequences_never_touch_dead_memory() {
        for seed in 1..=64u64 {
            run_sequence(seed);
        }
    }

    fn run_sequence(seed: u64) {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut below = move |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let memory = exhausted_after(usize::MAX);
        let mut live: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        let mut dead: Vec<(usize, u32)> = vec![(0, 0), (1, 1), (usize::MAX, u32::MAX)];
        let echo = |request: &[u8]| [b"ok", request].concat();
        for step in 0..300 {
            REMAINING.set(if below(8) == 0 { 0 } else { usize::MAX });
            let starved = REMAINING.get() == 0;
            let pick = (!live.is_empty()).then(|| {
                let (address, bytes) = live.iter().nth(below(live.len())).unwrap();
                (*address, bytes.len() as u32)
            });
            // A live buffer, a near miss on one, or a released one.
            let near = match (pick, below(5)) {
                (Some((a, n)), 0) => (a + 1, n),
                (Some((a, n)), 1) => (a, n + 1),
                (Some((a, n)), 2) => (a, n - 1),
                (Some(pair), 3) => pair,
                _ => dead[below(dead.len())],
            };
            let exact = live.get(&near.0).is_some_and(|b| b.len() == near.1 as usize);
            let at = format!("seed {seed} step {step} {near:?}");
            match below(5) {
                0 => {
                    let len = [0, 1, 7, 64, MAX_REQUEST + 1, u32::MAX as usize][below(6)];
                    let address = memory.alloc(len as u32);
                    let fits = len > 0 && len <= MAX_REQUEST && !starved;
                    assert_eq!(address != 0, fits, "{at} len {len}");
                    if fits {
                        assert!(live.insert(address, vec![0; len]).is_none(), "{at}");
                        assert_eq!(memory.read(address, len as u32), Some(vec![0; len]), "{at}");
                    }
                }
                1 => {
                    assert_eq!(memory.free(near.0, near.1), exact, "{at}");
                    if exact {
                        live.remove(&near.0);
                        dead.push(near);
                        assert!(!memory.free(near.0, near.1) || live.contains_key(&near.0));
                    }
                }
                2 => {
                    let bytes = vec![step as u8; below(80)];
                    let room = live.get(&near.0).map(|b| b.len());
                    let fits = room.is_some_and(|room| room >= bytes.len());
                    assert_eq!(memory.write(near.0, &bytes), fits, "{at}");
                    if fits {
                        live.get_mut(&near.0).unwrap()[..bytes.len()].copy_from_slice(&bytes);
                    }
                }
                3 => assert_eq!(memory.read(near.0, near.1), exact.then(|| live[&near.0].clone())),
                _ => match memory.invoke_with(near.0, near.1, echo) {
                    Some((address, len)) => {
                        assert!(!starved, "{at}");
                        let response = memory.read(address, len).unwrap();
                        if exact {
                            assert_eq!(response, echo(&live[&near.0]), "{at}");
                        } else {
                            assert!(String::from_utf8_lossy(&response).contains("E-REQUEST"));
                        }
                        assert!(live.insert(address, response).is_none(), "{at}");
                    }
                    None => assert!(starved, "{at}"),
                },
            }
            assert_eq!(memory.blocks().len(), live.len(), "{at}");
            assert_eq!(NULL_FREES.get(), 0, "{at}");
        }
        balanced(memory);
    }
}
