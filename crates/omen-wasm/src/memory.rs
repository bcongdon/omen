//! The buffers behind `alloc`, `invoke` and `free`.
//!
//! Every buffer a host may name is registered with its length, so a wrong
//! address, a wrong length or a second `free` is refused without touching
//! memory. Addresses are `usize`, which lets the same code be tested natively.

use crate::{MAX_REQUEST, handle, refusal};
use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A byte buffer owned by the registry, held as the raw parts the host sees.
struct Block {
    start: *mut u8,
    len: usize,
}

// SAFETY: a block is only reached through the registry's lock.
unsafe impl Send for Block {}

impl Block {
    /// A zeroed buffer of at least one byte, or `None` when memory is exhausted.
    ///
    /// Uses the allocator directly. A `Vec` grown with `try_reserve_exact` and
    /// boxed trapped when released in the optimized `wasm32` build (rustc 1.100.1).
    fn zeroed(len: usize) -> Option<Block> {
        let layout = Layout::array::<u8>(len).ok().filter(|l| l.size() > 0)?;
        // SAFETY: the layout has a nonzero size.
        let start = unsafe { alloc_zeroed(layout) };
        (!start.is_null()).then_some(Block { start, len })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `start` and `len` describe a live, initialized allocation.
        unsafe { std::slice::from_raw_parts(self.start, self.len) }
    }

    fn fill(&mut self, from: &[u8]) {
        // SAFETY: as above, and `&mut self` excludes other views from Rust.
        let to = unsafe { std::slice::from_raw_parts_mut(self.start, self.len) };
        to[..from.len()].copy_from_slice(from);
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        let layout = Layout::array::<u8>(self.len).expect("it was allocated with this layout");
        // SAFETY: allocated in `zeroed` with this layout and released only here.
        unsafe { dealloc(self.start, layout) };
    }
}

/// The state of one instance.
pub struct Memory {
    blocks: Mutex<BTreeMap<usize, Block>>,
    busy: AtomicBool,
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
        Memory { blocks: Mutex::new(BTreeMap::new()), busy: AtomicBool::new(false) }
    }

    fn blocks(&self) -> MutexGuard<'_, BTreeMap<usize, Block>> {
        // The map is never left half updated, so a poisoned lock is still good.
        self.blocks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn register(&self, block: Block) -> usize {
        let address = block.start as usize;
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
        Block::zeroed(len).map_or(0, |block| self.register(block))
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
        let mut block = Block::zeroed(response.len())?;
        block.fill(response);
        Some((self.register(block), len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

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
}
