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

pub(super) fn extra_trips() -> usize {
    std::env::var("KILN_ROAD_TRIPS").map_or(0, |n| n.parse::<usize>().expect("KILN_ROAD_TRIPS is a trip count")
        .checked_sub(3).expect("the road gate needs at least three trips"))
}

#[cfg(windows)]
pub(super) fn print_default_heap() {
    #[repr(C)]
    #[derive(Default)]
    struct Summary {
        cb: u32,
        allocated: usize,
        committed: usize,
        reserved: usize,
        max_reserve: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetProcessHeap() -> isize;
        fn HeapSummary(heap: isize, flags: u32, summary: *mut Summary) -> i32;
    }
    let mut summary = Summary { cb: std::mem::size_of::<Summary>() as u32, ..Default::default() };
    // SAFETY: the process owns the default heap for its lifetime. Summary matches HEAP_SUMMARY.
    if unsafe { HeapSummary(GetProcessHeap(), 0, &mut summary) } != 0 {
        println!("road memory: Windows default heap {} allocated, {} committed", summary.allocated, summary.committed);
    }
}
