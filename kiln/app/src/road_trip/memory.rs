//! Requested bytes still owned through Rust's global allocator, including wgpu's Rust code.
//! Only the app test binary installs this allocator. The road gate runs in its own process.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering::Relaxed};

static LIVE: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, feature = "road-stack-probe"))]
mod stacks;
#[cfg(not(all(windows, feature = "road-stack-probe")))]
mod stacks {
    pub(super) fn enable(_: usize) {}
    pub(super) fn add(_: usize) -> u8 { 0 }
    pub(super) fn remove(_: u8) {}
    pub(super) fn report(_: usize) {}
}
pub(super) fn trace_size() {
    if let Ok(size) = std::env::var("KILN_ROAD_TRACE_SIZE") { stacks::enable(size.parse().unwrap()); }
}
thread_local! { static OWNER: Cell<usize> = const { Cell::new(0) }; }
const BINS: usize = 8192 + 64 * 64;
static SIZES: [[AtomicIsize; BINS]; 4] = [const { [const { AtomicIsize::new(0) }; BINS] }; 4];
static BASE: [[AtomicIsize; BINS]; 4] = [const { [const { AtomicIsize::new(0) }; BINS] }; 4];
static SAMPLES: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn set_owner(owner: usize) { let _ = OWNER.try_with(|v| v.set(owner)); }

pub(crate) struct QueueScope(usize);

impl Drop for QueueScope {
    fn drop(&mut self) { set_owner(self.0); }
}

pub(crate) fn queue_scope() -> QueueScope { QueueScope(OWNER.with(|v| v.replace(3))) }

fn bin(size: usize) -> usize {
    if size < 8192 { return size; }
    let log = size.ilog2() as usize;
    8192 + log * 64 + ((size >> (log - 6)) & 63)
}

pub(super) fn owners() {
    let sample = SAMPLES.fetch_add(1, Relaxed);
    stacks::report(sample);
    for (owner, name) in ["main", "worker read", "worker upload", "wgpu submit"].iter().enumerate() {
        let mut largest = [(0isize, 0usize); 6];
        let mut total = 0;
        for n in 0..BINS {
            let bytes = SIZES[owner][n].load(Relaxed);
            total += bytes;
            if sample == 1 { BASE[owner][n].store(bytes, Relaxed); }
            let difference = bytes - BASE[owner][n].load(Relaxed);
            if difference.abs() > largest[5].0.abs() {
                let size = if n < 8192 { n } else { (64 + ((n - 8192) % 64)) << ((n - 8192) / 64 - 6) };
                largest[5] = (difference, size);
                largest.sort_unstable_by_key(|e| std::cmp::Reverse(e.0.abs()));
            }
        }
        println!("road owners: {name} {total} bytes, biggest size-bin differences (bytes, allocation size) {largest:?}");
    }
}

struct CountingAllocator;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn padded(layout: Layout, size: usize) -> Option<Layout> {
    Layout::from_size_align(size.checked_add(layout.align().max(2))?, layout.align()).ok()
}

unsafe fn allocate(layout: Layout, zero: bool) -> *mut u8 {
    let Some(full) = padded(layout, layout.size()) else { return std::ptr::null_mut() };
    let raw = if zero { System.alloc_zeroed(full) } else { System.alloc(full) };
    if raw.is_null() { return raw; }
    let user = raw.add(layout.align().max(2));
    let owner = OWNER.try_with(Cell::get).unwrap_or(0);
    user.sub(1).write(owner as u8);
    user.sub(2).write(stacks::add(layout.size()));
    SIZES[owner][bin(layout.size())].fetch_add(layout.size() as isize, Relaxed);
    LIVE.fetch_add(layout.size(), Relaxed);
    user
}

// The diagnostic header records the allocation phase across thread handoffs. Its padded
// prefix preserves the requested alignment and is excluded from all requested-byte ledgers.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        allocate(layout, false)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        allocate(layout, true)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let owner = ptr.sub(1).read() as usize;
        stacks::remove(ptr.sub(2).read());
        System.dealloc(ptr.sub(layout.align().max(2)), padded(layout, layout.size()).unwrap());
        SIZES[owner][bin(layout.size())].fetch_sub(layout.size() as isize, Relaxed);
        LIVE.fetch_sub(layout.size(), Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let Some(new) = padded(layout, size) else { return std::ptr::null_mut() };
        let owner = ptr.sub(1).read() as usize;
        let trace = ptr.sub(2).read();
        let raw = System.realloc(ptr.sub(layout.align().max(2)), padded(layout, layout.size()).unwrap(), new.size());
        if raw.is_null() { return raw; }
        SIZES[owner][bin(layout.size())].fetch_sub(layout.size() as isize, Relaxed);
        SIZES[owner][bin(size)].fetch_add(size as isize, Relaxed);
        LIVE.fetch_add(size.wrapping_sub(layout.size()), Relaxed);
        let user = raw.add(layout.align().max(2));
        if layout.size() != size {
            stacks::remove(trace);
            user.sub(2).write(stacks::add(size));
        }
        user
    }
}

pub(super) fn live_bytes() -> usize {
    LIVE.load(Relaxed)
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
}

impl Control {
    pub(super) fn on_return(&mut self, device: &wgpu::Device) {
        let Ok(mode) = std::env::var("KILN_ROAD_LEAK") else { return };
        if mode == "gpu" {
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
                "heap2" => 2 << 20, "heap3" => 3 << 20,
                _ => panic!("KILN_ROAD_LEAK must be heap2, heap3 or gpu"),
            };
            self.heap.push(std::hint::black_box(vec![0xa5; size]));
        }
    }
}
