//! The raw `alloc`/`invoke`/`free` exports.
//!
//! WebAssembly builds abort on panic, so a panic inside `invoke` traps and the
//! instance must be replaced. Later calls to a trapped instance answer
//! E-REQUEST.

use crate::memory::Memory;

static MEMORY: Memory = Memory::new();

// SAFETY (`no_mangle` below): these three names are the module's whole ABI, and
// nothing else in the `wasm32` link defines them.

/// Zero refuses the length or reports exhausted memory.
#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: u32) -> u32 {
    MEMORY.alloc(len) as u32
}

/// The response address in the high 32 bits and its length in the low ones.
/// Zero means the response could not be allocated.
#[unsafe(no_mangle)]
pub extern "C" fn invoke(ptr: u32, len: u32) -> u64 {
    match MEMORY.invoke(ptr as usize, len) {
        Some((address, len)) => (address as u64) << 32 | u64::from(len),
        None => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn free(ptr: u32, len: u32) {
    MEMORY.free(ptr as usize, len);
}
