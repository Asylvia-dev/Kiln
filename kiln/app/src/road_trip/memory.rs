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
