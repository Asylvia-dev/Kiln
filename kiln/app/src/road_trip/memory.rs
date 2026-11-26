//! Requested bytes still owned through Rust's global allocator, including wgpu's Rust code.
//! Only the app test binary installs this allocator. The road gate runs in its own process.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static LIVE: AtomicUsize = AtomicUsize::new(0);

struct CountingAllocator;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

// SAFETY: each operation forwards its pointer, layout and size to the same system allocator.
// Accounting never allocates and only records successful allocations and reallocations.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = System.alloc(layout);
        if !ptr.is_null() { LIVE.fetch_add(layout.size(), Relaxed); }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = System.alloc_zeroed(layout);
        if !ptr.is_null() { LIVE.fetch_add(layout.size(), Relaxed); }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
        LIVE.fetch_sub(layout.size(), Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let ptr = System.realloc(ptr, layout, size);
        if !ptr.is_null() { LIVE.fetch_add(size.wrapping_sub(layout.size()), Relaxed); }
        ptr
    }
}

pub(super) fn live_bytes() -> usize {
    LIVE.load(Relaxed)
}

pub(crate) fn six_trips() -> bool {
    std::env::var_os("KILN_ROAD_SIX_TRIPS").is_some()
}
