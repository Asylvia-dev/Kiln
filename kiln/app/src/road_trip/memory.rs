//! Requested bytes still owned through Rust's global allocator, including wgpu's Rust code.
//! Only the app test binary installs this allocator. The road gate runs in its own process.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static BARRIER_BYTES: AtomicUsize = AtomicUsize::new(0);
static BARRIER_ARRAYS: AtomicUsize = AtomicUsize::new(0);
static PENDING: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static VULKAN: AtomicBool = AtomicBool::new(false);
thread_local! { static IN_SUBMIT: Cell<bool> = const { Cell::new(false) }; }

pub(crate) fn backend(backend: wgpu::Backend) {
    VULKAN.store(cfg!(target_pointer_width = "64") && backend == wgpu::Backend::Vulkan, Relaxed);
}

fn in_submit<T>(work: impl FnOnce() -> T) -> T {
    struct Reset<'a>(&'a Cell<bool>, bool);
    impl Drop for Reset<'_> { fn drop(&mut self) { self.0.set(self.1); } }
    IN_SUBMIT.with(|flag| {
        let _reset = Reset(flag, flag.replace(VULKAN.load(Relaxed)));
        work()
    })
}

// An already built array cannot call Kiln code as its iterator advances. The road fixture's
// submitted-work callback only decrements an atomic and its map callbacks are empty.
pub(crate) fn submit<const N: usize>(queue: &wgpu::Queue, work: [wgpu::CommandBuffer; N]) {
    PEAK.fetch_max(PENDING.fetch_add(1, Relaxed) + 1, Relaxed);
    in_submit(|| queue.submit(work));
    queue.on_submitted_work_done(|| { PENDING.fetch_sub(1, Relaxed); });
}

pub(super) fn peak_submissions() -> usize { PEAK.load(Relaxed) }
pub(super) fn barrier_usage() -> (usize, usize) {
    (BARRIER_BYTES.load(Relaxed), BARRIER_ARRAYS.load(Relaxed))
}

struct CountingAllocator;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const WORD: usize = std::mem::size_of::<usize>();

fn padded(layout: Layout, size: usize) -> Option<Layout> {
    Layout::from_size_align(size.checked_add(layout.align().max(WORD))?, layout.align()).ok()
}

unsafe fn allocate(layout: Layout, zero: bool) -> *mut u8 {
    let Some(full) = padded(layout, layout.size()) else { return std::ptr::null_mut() };
    let raw = if zero { System.alloc_zeroed(full) } else { System.alloc(full) };
    if raw.is_null() { return raw; }
    let ptr = raw.add(layout.align().max(WORD));
    ptr.sub(WORD).cast::<usize>().write_unaligned(0);
    LIVE.fetch_add(layout.size(), Relaxed);
    ptr
}

fn change_credit(old: usize, new: usize) {
    if old == new { return; }
    BARRIER_BYTES.fetch_add(new.wrapping_sub(old), Relaxed);
    if old == 0 { BARRIER_ARRAYS.fetch_add(1, Relaxed); }
    if new == 0 { BARRIER_ARRAYS.fetch_sub(1, Relaxed); }
}

// On this fixed route wgpu-hal 24's Vulkan encoder doubles its buffer-barrier Vec up to
// 4,096 records of 56 bytes. Symbolized reallocation sites and the independent encoder
// count guard this signature. Only capacity added inside submit earns credit. A subsequent
// resize anywhere else charges the entire block to ordinary Rust again.
fn added_barriers(old: usize, size: usize) -> bool {
    (56 * 4..=56 * 4096).contains(&size) && size % 56 == 0 && (size / 56).is_power_of_two()
        && old == size / 2 && IN_SUBMIT.try_with(Cell::get).unwrap_or(false)
}

// SAFETY: the alignment-padded prefix belongs to the system allocation, survives realloc
// and is never exposed to callers. Histories follow pointers across worker-thread frees.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        allocate(layout, false)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        allocate(layout, true)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        change_credit(ptr.sub(WORD).cast::<usize>().read_unaligned(), 0);
        System.dealloc(ptr.sub(layout.align().max(WORD)), padded(layout, layout.size()).unwrap());
        LIVE.fetch_sub(layout.size(), Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let Some(new_layout) = padded(layout, size) else { return std::ptr::null_mut() };
        let credit = ptr.sub(WORD).cast::<usize>().read_unaligned();
        let raw = System.realloc(ptr.sub(layout.align().max(WORD)), padded(layout, layout.size()).unwrap(), new_layout.size());
        if raw.is_null() { return raw; }
        let ptr = raw.add(layout.align().max(WORD));
        let new_credit = if added_barriers(layout.size(), size) { credit + size - layout.size() } else { 0 };
        ptr.sub(WORD).cast::<usize>().write_unaligned(new_credit);
        change_credit(credit, new_credit);
        LIVE.fetch_add(size.wrapping_sub(layout.size()), Relaxed);
        ptr
    }
}

pub(super) fn live_bytes() -> usize {
    LIVE.load(Relaxed)
}

#[test]
fn allocation_prefix_preserves_zeroing_alignment_and_contents() {
    for align in [1, WORD, 64, 4096] {
        let layout = Layout::from_size_align(37, align).unwrap();
        assert!(padded(layout, usize::MAX).is_none());
        unsafe {
            let ptr = ALLOCATOR.alloc_zeroed(layout);
            assert!(!ptr.is_null() && ptr as usize % align == 0);
            assert_eq!(std::slice::from_raw_parts(ptr, 37), &[0; 37]);
            ptr.write(91);
            let grown = ALLOCATOR.realloc(ptr, layout, 129);
            assert!(!grown.is_null() && grown as usize % align == 0);
            assert_eq!(grown.read(), 91);
            ALLOCATOR.dealloc(grown, Layout::from_size_align(129, align).unwrap());
        }
    }
}

pub(super) fn extra_trips() -> usize {
    std::env::var("KILN_ROAD_TRIPS").map_or(0, |n| n.parse::<usize>().expect("KILN_ROAD_TRIPS is a trip count")
        .checked_sub(3).expect("the road gate needs at least three trips"))
}

/// Resource objects and their live allocation sizes. wgpu pools encoders and memory blocks
/// on the device across completed submissions, including after poll(Wait).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Resources([(&'static str, isize); 14]);

impl Resources {
    pub(super) fn sample(device: &wgpu::Device) -> Self {
        let h = device.get_internal_counters().hal;
        assert!(h.buffers.read() > 0 && h.textures.read() > 0, "road memory requires live HAL resource counters");
        println!("road memory: HAL {} buffers ({} bytes), {} textures ({} bytes), {} device blocks, {} pooled encoders",
            h.buffers.read(), h.buffer_memory.read(), h.textures.read(), h.texture_memory.read(),
            h.memory_allocations.read(), h.command_encoders.read());
        Self([
            ("buffers", h.buffers.read()), ("buffer bytes", h.buffer_memory.read()),
            ("textures", h.textures.read()), ("texture bytes", h.texture_memory.read()),
            ("texture views", h.texture_views.read()), ("bind groups", h.bind_groups.read()),
            ("bind group layouts", h.bind_group_layouts.read()), ("render pipelines", h.render_pipelines.read()),
            ("compute pipelines", h.compute_pipelines.read()), ("pipeline layouts", h.pipeline_layouts.read()),
            ("samplers", h.samplers.read()), ("shader modules", h.shader_modules.read()),
            ("query sets", h.query_sets.read()), ("fences", h.fences.read()),
        ])
    }

    pub(super) fn check(&self, reference: &Self, equal_bytes: bool, trip: usize) {
        for ((kind, now), (_, base)) in self.0.into_iter().zip(reference.0) {
            assert!(now <= base && (!equal_bytes || now == base),
                "trip {trip}: HAL {kind} at the stop: {now}, reference {base}");
        }
    }
}

/// Retain actual allocations across returns without touching Kiln's resource bookkeeping.
/// The control drops them when the replay finishes or unwinds.
#[derive(Default)]
pub(super) struct Control {
    heap: Vec<Vec<u8>>,
    gpu: Vec<(wgpu::Buffer, wgpu::Texture)>,
    barriers: Vec<Vec<[u8; 56]>>,
}

impl Control {
    pub(super) fn on_return(&mut self, device: &wgpu::Device, trip: usize) {
        let Ok(mode) = std::env::var("KILN_ROAD_LEAK") else { return };
        if mode == "orphan" {
            if trip == 1 { std::hint::black_box(Box::leak(vec![0xa5_u8; 2 << 20].into_boxed_slice())); }
        } else if mode == "barrier" {
            // Even the traced size and doubling pattern must fit the real encoder count.
            for _ in 0..16 {
                let mut records = Vec::new();
                in_submit(|| { for _ in 0..4096 { records.push([0xa5; 56]); } });
                self.barriers.push(std::hint::black_box(records));
            }
        } else if mode == "gpu" {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("road leak control"), size: 3 << 20,
                usage: wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
            });
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("road leak control"), size: wgpu::Extent3d { width: 512, height: 512, depth_or_array_layers: 1 },
                mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::COPY_DST, view_formats: &[],
            });
            self.gpu.push((buffer, texture));
        } else {
            let size = match mode.as_str() {
                "late2" if trip <= 6 => return,
                "late2" | "heap2" => 2 << 20, "heap3" => 3 << 20, "heap64k" => 64 << 10,
                _ => panic!("KILN_ROAD_LEAK must be heap2, heap3, late2, heap64k, barrier, orphan or gpu"),
            };
            self.heap.push(std::hint::black_box(vec![0xa5; size]));
        }
    }
}
