//! The renderer: deferred, HDR and physically based. Works on a window surface or offscreen.
//!
//! Per frame: atmosphere LUTs (sky view, aerial perspective, sky irradiance), four sun shadow
//! cascades, the G-buffer, GTAO, deferred lighting into a pre-exposed HDR target, water, spells, TAA,
//! bloom, then AgX tonemapping into the caller's sRGB target. Shaders live in `gpu/`.

mod spell;
mod interior_light_probe;
mod point_lights;
mod point_shadows;
use point_lights::PointLights;
use point_shadows::{PointShadows, ShadowEmitter};
pub use spell::{SpellFrame, IMPACT_LIFETIME};

use crate::world::{surf, Pbr, Surface, TexData, Vertex, WorldData, LAND_SLOTS};
use glam::{Mat4, Vec3, Vec4};
use kiln_formats::dds::Format;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use wgpu::util::DeviceExt;

pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const SHADOW_RES: u32 = 2048;
const CASCADES: usize = 4;
const SHADOW_FAR: f32 = 220.0;
/// How far toward the sun shadow casters are kept (mountains shade the valley).
const SHADOW_BACK: f32 = 600.0;
const TAA_SAMPLES: u32 = 8;
/// Frames rendered per offscreen capture, so TAA and the noisy passes converge.
const CAPTURE_FRAMES: u32 = 16;
const MAX_BLOOM_LEVELS: usize = 6;
/// Near plane (m). Reverse-Z with an infinite far plane keeps precision, so first-person arms
/// can come close to the eye without clipping.
const NEAR: f32 = 0.03;
const DETAIL_OUTER_M: i32 = 110;
// Upper material bits shared with gbuffer.wgsl. Zero leaves actors and effects alone.
const LOD_SURFACE: u32 = 1 << 24;
const LOD_INSTANCE: u32 = 2 << 24;
const LOD_ROOT: u32 = 3 << 24;
const LOD_SEGMENT: u32 = 4 << 24;
const LOD_LANDMARK: u32 = 5 << 24;
const LOD_AGGREGATE: u32 = 6 << 24;
const LOD_MEADOW: u32 = 8 << 24;
const MEADOW_FAR_M: f32 = 480.0;
const LOD_CITY_DETAIL: u32 = 10 << 24;
const LOD_CITY_PROXY: u32 = 11 << 24;
const LOD_SCENERY: u32 = 12 << 24;
const LOD_TREE_STAND: u32 = 13 << 24;
const LANDMARK_FAR_M: f32 = 700.0;
/// Texture arrays per terrain role (albedo, normal, ORM).
const LAND_ARRAYS: usize = 6;
/// Parallax depth for height maps, in UV units.
const PARALLAX: f32 = 0.03;
/// Grass is culled in tiles of this size (m) and drawn out to `GRASS_FAR` (m).
const GRASS_TILE: f32 = 16.0;
pub const GRASS_FAR: f32 = GRASS_REACH;
/// Timestamp marks per frame and frames profiled per bench.
const PROF_MARKS: usize = 10;
const PROF_FRAMES: usize = 64;
/// Queries per profiled frame: resolves must start on 256-byte boundaries.
const PROF_STRIDE: usize = 32;
const PROF_NAMES: [&str; PROF_MARKS - 1] = ["sky + grass cull", "shadows", "g-buffer", "ao", "lighting", "water", "spells", "taa", "bloom + tonemap"];

struct Prof {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    /// Frame slot being recorded, while profiling.
    slot: Cell<Option<usize>>,
    period: f32,
    travel: RefCell<Option<TravelProfile>>,
}

struct TravelProfile {
    first: u32,
    stride: u32,
    frames: [Option<u32>; PROF_FRAMES],
}
impl TravelProfile {
    fn sample(&mut self, frame: u32) -> Option<usize> {
        let f = frame.wrapping_sub(self.first);
        if f % self.stride != 0 { return None; }
        if self.frames.iter().all(Option::is_some) {
            self.stride *= 2;
            for entry in &mut self.frames {
                if entry.is_some_and(|n| n % self.stride != 0) { *entry = None; }
            }
            if f % self.stride != 0 { return None; }
        }
        let slot = self.frames.iter().position(Option::is_none)?;
        self.frames[slot] = Some(f);
        Some(slot)
    }
}

impl Prof {
    fn timings(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<[f64; PROF_MARKS - 1]> {
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, self.read.size());
        queue.submit([encoder.finish()]);
        self.read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::Maintain::Wait);
        let bytes = self.read.slice(..).get_mapped_range();
        let ticks: &[u64] = bytemuck::cast_slice(&bytes);
        let rows = ticks.chunks_exact(PROF_STRIDE).map(|row| std::array::from_fn(|k| {
            row[k + 1].saturating_sub(row[k]) as f64 * self.period as f64 / 1e6
        })).collect();
        drop(bytes);
        self.read.unmap();
        rows
    }
}
fn pass_times(ms: &[f64; PROF_MARKS - 1]) -> String {
    PROF_NAMES.iter().zip(ms).map(|(name, time)| format!("{name} {time:.2}")).collect::<Vec<_>>().join(", ")
}
/// Most dense-grass blades kept per frame.
const GRASS_MAX: u64 = 1 << 20;
/// How far dense grass blades reach from the camera, metres. Matches GRASS_REACH in common.wgsl.
const GRASS_REACH: f32 = 110.0;

/// Dense grass: the cull pass's bind groups, the blades' bind group for drawing, and the
/// indirect draw arguments the cull pass fills.
struct Grass {
    bytes: u64,
    cull: [wgpu::BindGroup; 2],
    draw: wgpu::BindGroup,
    empty: wgpu::BindGroup,
    args: wgpu::Buffer,
    candidates: u32,
    /// Loose stones: scatter bind groups, the pebble mesh as a part, its instances and args.
    scatter: [wgpu::BindGroup; 2],
    stones: Option<DrawPart>,
    stone_args: wgpu::Buffer,
    stone_cells: u32,
}

/// Grid side of the loose-stone scatter (0.16 m cells, about 22 m out).
const STONE_SIDE: u32 = 280;
/// Most loose stones kept per frame.
const STONE_MAX: u64 = STONE_SIDE as u64 * STONE_SIDE as u64;

/// A pebble: a once-subdivided icosahedron, roughened, with a top-down UV and tangent frame.
fn pebble_mesh() -> (Vec<Vertex>, Vec<u32>, Vec<[i8; 4]>) {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let mut p: Vec<Vec3> = [[-1.0, t, 0.0], [1.0, t, 0.0], [-1.0, -t, 0.0], [1.0, -t, 0.0], [0.0, -1.0, t], [0.0, 1.0, t], [0.0, -1.0, -t], [0.0, 1.0, -t], [t, 0.0, -1.0], [t, 0.0, 1.0], [-t, 0.0, -1.0], [-t, 0.0, 1.0]].iter().map(|v| Vec3::from(*v).normalize()).collect();
    let faces = [[0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8], [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1]];
    let mut mid = std::collections::HashMap::new();
    let mut tris = Vec::new();
    for f in faces {
        let mut m = |a: usize, b: usize, p: &mut Vec<Vec3>| *mid.entry((a.min(b), a.max(b))).or_insert_with(|| { p.push(((p[a] + p[b]) * 0.5).normalize()); p.len() - 1 });
        let (a, b, c) = (m(f[0], f[1], &mut p), m(f[1], f[2], &mut p), m(f[2], f[0], &mut p));
        tris.extend_from_slice(&[[f[0], a, c], [f[1], b, a], [f[2], c, b], [a, b, c]]);
    }
    // Roughen: each vertex pushed in or out a little, deterministically.
    for (i, v) in p.iter_mut().enumerate() {
        let h = ((i as u32).wrapping_mul(2654435761) >> 8) as f32 / 16_777_216.0;
        *v *= 0.82 + 0.3 * h;
    }
    let mut n = vec![Vec3::ZERO; p.len()];
    for t in &tris {
        let fnrm = (p[t[1]] - p[t[0]]).cross(p[t[2]] - p[t[0]]);
        for &i in t {
            n[i] += fnrm;
        }
    }
    let verts = (0..p.len()).map(|i| Vertex { pos: p[i].into(), normal: n[i].normalize().into(), uv: [p[i].x * 0.35 + 0.5, p[i].z * 0.35 + 0.5], color: [255; 4] }).collect();
    let tangents = (0..p.len()).map(|i| crate::world::pack_tangent(n[i].normalize().into(), [1.0, 0.0, 0.0], [0.0, 0.0, 1.0])).collect();
    let idx = tris.iter().flat_map(|t| t.iter().map(|&i| i as u32)).collect();
    (verts, idx, tangents)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    unjit_view_proj: [[f32; 4]; 4],
    prev_view_proj: [[f32; 4]; 4],
    view: [[f32; 4]; 4],
    cascades: [[[f32; 4]; 4]; CASCADES],
    cascade_far: [f32; 4],
    cascade_texel: [f32; 4],
    cascade_depth: [f32; 4],
    cam_pos: [f32; 4],
    sun_dir: [f32; 4],
    sun_illum: [f32; 4],
    interior_ambient: [f32; 4],
    screen: [f32; 4],
    jitter: [f32; 4],
    params: [f32; 4],
    proj: [f32; 4],
    debug: [u32; 4],
    pushers: [[f32; 4]; 4],
    near_origin: [i32; 4],
    // One packed readiness value per cell in a 16×16 camera-local window.
    near_cells: [[u32; 4]; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MatU {
    alpha_test: f32,
    flags: u32,
    rough: f32,
    f0: f32,
    uv: [f32; 4],
    /// RGB is emissive color. W marks an opaque NIF's authored specular-strength map.
    emissive: [f32; 4],
    /// Albedo tint rgb; w = parallax depth.
    tint: [f32; 4],
    /// Detail: tiles per metre, albedo strength, normal strength, fade distance (m).
    detail: [f32; 4],
    /// Snow: direction (render space); w unused.
    snow_dir: [f32; 4],
    /// Snow: falloff scale, falloff bias, noise and texture repeats per metre.
    snow_fall: [f32; 4],
    /// Snow: albedo tint (linear) and normal dampener.
    snow_tint: [f32; 4],
    /// FaceGen detail/tint sampling and fractional coverage of translucent face parts.
    skin: [u32; 4],
}

/// Skyrim's snow texture averages 0.8 sRGB and its single-pass colours about 0.45, which under
/// Skyrim's own overbright lighting reads as snow. In physical units that product is dark grey, so
/// Kiln keeps the colour's hue (softened) and sets the snow to about 0.55 linear, the brightness
/// of snow in Skyrim's own distant-land textures (the terrain shader lifts land snow to match).
const SNOW_GAIN: f32 = 0.9;
const SNOW_HUE: f32 = 0.35;

pub struct Camera {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
}
impl Camera {
    pub fn dir(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(-sy * cp, sp, -cy * cp)
    }
    pub fn view(&self) -> Mat4 {
        let up = if self.pitch.abs() > 1.55 { Vec3::NEG_Z } else { Vec3::Y };
        Mat4::look_to_rh(self.pos, self.dir(), up)
    }
    /// Reverse-Z, infinite far plane.
    pub fn proj(&self, aspect: f32) -> Mat4 {
        Mat4::perspective_infinite_reverse_rh(self.fov_y, aspect, NEAR)
    }
}

/// The look of the frame: sun, exposure and grade. `KILN_SUN="azimuth elevation"` (degrees,
/// azimuth clockwise from north) and `KILN_EV=<EV100>` override for tests.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub sun_azimuth: f32,
    pub sun_elevation: f32,
    pub ev100: f32,
    pub bloom: f32,
    /// AgX look: contrast power and saturation.
    pub contrast: f32,
    pub saturation: f32,
}
impl Default for Look {
    fn default() -> Self {
        let mut l = Look { sun_azimuth: 250.0, sun_elevation: 28.0, ev100: 13.2, bloom: 0.04, contrast: 1.12, saturation: 1.1 };
        if let Some((a, e)) = std::env::var("KILN_SUN").ok().and_then(|v| v.split_once(' ').and_then(|(a, e)| Some((a.parse().ok()?, e.parse().ok()?)))) {
            l.sun_azimuth = a;
            l.sun_elevation = e;
        }
        if let Some(ev) = std::env::var("KILN_EV").ok().and_then(|v| v.parse().ok()) {
            l.ev100 = ev;
        }
        l
    }
}
impl Look {
    pub fn sun_dir(&self) -> Vec3 {
        let (a, e) = (self.sun_azimuth.to_radians(), self.sun_elevation.to_radians());
        Vec3::new(e.cos() * a.sin(), e.sin(), -e.cos() * a.cos())
    }
}

struct DrawPart {
    /// Source part of an indoor batch. Local pickups update only its instances.
    interior_part: Option<usize>,
    vbuf: wgpu::Buffer,
    /// Last frame's vertices, for motion vectors (dynamic parts; static ones reuse `vbuf`).
    prev: Option<wgpu::Buffer>,
    tbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    inst: wgpu::Buffer,
    count: u32,
    instances: u32,
    bind: wgpu::BindGroup,
    cutout: bool,
    water: bool,
    /// Terrain: blend weights and the quadrant's palette.
    land: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    /// Grass: instance ranges per 16 m tile (instances are sorted by tile).
    tiles: Option<Vec<((i32, i32), std::ops::Range<u32>)>>,
    /// Contiguous instance ranges for repeated roads, fences, rocks and plants.
    scenery_batches: Vec<ScenerySector>,
    lod_ranges: Vec<std::ops::Range<u32>>,
    draw_distance: Option<f32>,
    meadow: bool,
    /// Distant land: cast shadows only from the farthest cascade.
    distant: bool,
    /// Solid (collision) geometry: covers the ground in the grass bake.
    solid: bool,
    model: Cell<Mat4>,
    updated: Cell<bool>,
    synced: Cell<bool>,
    /// Drawn at all (dynamic parts can be hidden).
    visible: Cell<bool>,
    /// Just shown again: its next update starts with no motion.
    fresh: Cell<bool>,
    _assets: Option<PartAssets>,
    bounds: Option<Bounds>,
}

type TextureKey = (String, u32, u32, u8, usize, bool);
type Mesh = (wgpu::Buffer, wgpu::Buffer, wgpu::Buffer, Bounds);

/// Coarse regions keep province-wide reference sets out of the per-frame inner loop.
struct ScenerySector {
    bounds: Bounds,
    patches: Vec<(Bounds, std::ops::Range<u32>)>,
}

#[derive(Clone, Copy)]
struct Bounds { center: Vec3, extent: Vec3 }
impl Bounds {
    fn placed(self, matrices: &[Mat4]) -> Self {
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for m in matrices {
            let center = m.transform_point3(self.center);
            let extent = (m.x_axis.abs() * self.extent.x + m.y_axis.abs() * self.extent.y + m.z_axis.abs() * self.extent.z).truncate();
            lo = lo.min(center - extent);
            hi = hi.max(center + extent);
        }
        Self::from_min_max(lo - Vec3::ONE, hi + Vec3::ONE)
    }
    fn from_min_max(lo: Vec3, hi: Vec3) -> Self {
        Self { center: (lo + hi) * 0.5, extent: (hi - lo) * 0.5 }
    }
    fn visible(self, planes: &[Vec4; 6]) -> bool {
        planes.iter().all(|p| {
            let n = p.truncate();
            n.dot(self.center) + p.w + n.abs().dot(self.extent) >= 0.0
        })
    }
    fn outside(self, camera: Vec3, distance: f32) -> bool {
        let dx = ((camera.x - self.center.x).abs() - self.extent.x).max(0.0);
        let dz = ((camera.z - self.center.z).abs() - self.extent.z).max(0.0);
        dx * dx + dz * dz > distance * distance
    }
}
impl DrawPart {
    fn culled(&self, planes: &[Vec4; 6], camera: Vec3, streaming: bool) -> bool {
        self.bounds.is_some_and(|b| !b.visible(planes) || ((streaming || self.distant) && self.draw_distance.is_some_and(|d| b.outside(camera, d))))
    }
}
fn frustum(matrix: Mat4) -> [Vec4; 6] {
    let r = matrix.transpose();
    [r.w_axis + r.x_axis, r.w_axis - r.x_axis, r.w_axis + r.y_axis, r.w_axis - r.y_axis, r.z_axis, r.w_axis - r.z_axis]
}
struct Tracked<T> {
    value: T,
    _memory: Allocation,
}

/// Bytes of live world resources, including tiles awaiting publication on the worker.
struct Allocation {
    live: Arc<AtomicU64>,
    bytes: u64,
}
impl Allocation {
    fn new(live: &Arc<AtomicU64>, bytes: u64) -> Self {
        live.fetch_add(bytes, Ordering::Relaxed);
        Self { live: live.clone(), bytes }
    }
}
impl Drop for Allocation {
    fn drop(&mut self) { self.live.fetch_sub(self.bytes, Ordering::Relaxed); }
}
struct WorldMaps { _textures: Vec<Arc<Tracked<wgpu::TextureView>>>, _flow: Allocation }
struct PartAssets {
    _mesh: Arc<Tracked<Mesh>>,
    _textures: Vec<Arc<Tracked<wgpu::TextureView>>>,
    _memory: Allocation,
}

pub struct GpuChunk {
    parts: Vec<DrawPart>,
    land: wgpu::BindGroup,
    water: wgpu::BindGroup,
    far_water: Option<wgpu::BindGroup>,
    grass: Option<Grass>,
    cells: Vec<(i32, i32)>,
    water_cells: Vec<(i32, i32)>,
    radius: i32,
    fade: ChunkFade,
    bounds: [f32; 4],
    snow: [wgpu::TextureView; 4],
    clouds: Option<[Option<Arc<Tracked<wgpu::TextureView>>>; 4]>,
    maps: Arc<WorldMaps>,
    _textures: Vec<Arc<Tracked<wgpu::TextureView>>>,
    _arrays: Vec<Arc<LandSlice>>,
    _memory: Allocation,
    upload_bytes: u64,
    quality: TextureQuality,
}

/// The largest texture edge a tile was uploaded at, chosen against the memory live when it
/// arrived. `better` lists each higher edge up to the tile's full quality with the bytes its
/// re-upload adds beside the live copy and the bytes the swap then frees; `refused_at` is the
/// live total when a re-upload last failed to improve it (u64::MAX: never), so a refused
/// upgrade waits for memory to fall.
struct TextureQuality { edge: u32, better: Vec<(u32, u64, u64)>, refused_at: Cell<u64> }

/// World bytes still free for new uploads: the budget less what's live and a reserve.
fn world_available(budget: u64, live: u64) -> u64 {
    budget.saturating_sub(live).saturating_sub((budget / 12).min(320 << 20))
}
fn configured_gpu() -> u64 {
    std::env::var("KILN_GPU_MB").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(6144).saturating_mul(1 << 20)
}
fn world_budget() -> u64 { configured_gpu() / 4 * 3 }
const FADE_SECONDS: f32 = 0.5;
#[derive(Clone, Copy)]
struct ChunkFade { start: f32, value: f32, wanted: bool }
impl ChunkFade {
    fn at(self, now: f32) -> f32 {
        let step = (now - self.start).max(0.0) / FADE_SECONDS;
        (self.value + if self.wanted { step } else { -step }).clamp(0.0, 1.0)
    }
    fn coverage(self, now: f32) -> u32 {
        // An abrupt last few percent leaves sparse casters spread across the riverbank.
        // Ease both endpoints; reversals continue from the same underlying progress.
        let t = self.at(now);
        (t * t * (3.0 - 2.0 * t) * 255.0).round() as u32
    }
    fn keep(&mut self, now: f32, wanted: bool) -> bool {
        let value = self.at(now);
        if wanted != self.wanted {
            *self = Self { start: now, value, wanted };
        }
        wanted || value > 0.0
    }
}

#[cfg(test)]
mod stream_fade_tests {
    use super::*;

    #[test]
    fn reverse_in_place_then_release_only_at_zero() {
        let mut f = ChunkFade { start: 0.0, value: 0.0, wanted: true };
        assert_eq!(f.coverage(0.0), 0);
        let halfway = FADE_SECONDS * 0.5;
        assert!(f.keep(halfway, false));
        assert_eq!(f.coverage(halfway), 128);
        let turn_back = FADE_SECONDS * 0.75;
        let retreat = f.coverage(turn_back);
        assert!(retreat < 128 && f.keep(turn_back, true));
        assert_eq!(f.coverage(turn_back), retreat);
        let full = turn_back + FADE_SECONDS;
        assert_eq!(f.coverage(full), 255);
        assert!(f.keep(full, false));
        assert!(f.keep(full + FADE_SECONDS * 0.99, false));
        assert!(!f.keep(full + FADE_SECONDS, false));
        assert_eq!(f.coverage(full + FADE_SECONDS), 0);
    }
}
impl GpuChunk {
    pub fn upload_bytes(&self) -> u64 { self.upload_bytes }
    pub(crate) fn texture_edge(&self) -> u32 { self.quality.edge }
}

struct LandSlice { page: Arc<LandArray>, index: usize }
struct LandPage {
    page: Weak<LandArray>,
    slots: Vec<Option<(TextureKey, Weak<LandSlice>)>>,
}
struct LandArray {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    _memory: Allocation,
}

/// Device objects needed to stage scenery independently of the live frame and its camera.
pub struct StreamUploader {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bc: bool,
    globals: wgpu::Buffer,
    terrain: wgpu::RenderPipeline,
    cover: wgpu::RenderPipeline,
    water: wgpu::RenderPipeline,
    mat_layout: wgpu::BindGroupLayout,
    land_layout: wgpu::BindGroupLayout,
    palette_layout: wgpu::BindGroupLayout,
    blade_layout: wgpu::BindGroupLayout,
    empty_layout: wgpu::BindGroupLayout,
    grass_cull: wgpu::ComputePipeline,
    stone_scatter: wgpu::ComputePipeline,
    lin: wgpu::Sampler,
    repeat: wgpu::Sampler,
    flat_normal: wgpu::TextureView,
    flat_orm: wgpu::TextureView,
    snow_maps: [wgpu::TextureView; 4],
    blades: wgpu::Buffer,
    blade_args: wgpu::Buffer,
    live: Arc<AtomicU64>,
    /// Live standalone textures and the top mips each upload dropped. A tile reuses one only at
    /// its own quality or better, so a returning tile never inherits a neighbour's reduced copy.
    textures: HashMap<TextureKey, (Weak<Tracked<wgpu::TextureView>>, usize)>,
    meshes: HashMap<(String, usize), Weak<Tracked<Mesh>>>,
    arrays: HashMap<(u8, u32, u32, bool), Vec<LandPage>>,
    uploaded: u64,
    texture_edge: u32,
    /// Set while re-preparing a shown tile at a better texture quality (`prepare_upgrade`).
    upgrading: bool,
    world_budget: u64,
    pacing: Cell<Option<std::time::Instant>>,
    pending_bytes: Cell<usize>,
    #[cfg(test)]
    test_uploads: Option<Arc<std::sync::atomic::AtomicUsize>>,
}

struct Atmos {
    trans: wgpu::TextureView,
    sky: wgpu::TextureView,
    ap: wgpu::TextureView,
    sh: wgpu::Buffer,
    skyview: wgpu::ComputePipeline,
    aerial: wgpu::ComputePipeline,
    sky_sh: wgpu::ComputePipeline,
    skyview_bg: [wgpu::BindGroup; 2],
    aerial_bg: [wgpu::BindGroup; 2],
    sh_bg: [wgpu::BindGroup; 2],
}

/// Everything sized by the output resolution.
struct Targets {
    w: u32,
    h: u32,
    depth: wgpu::TextureView,
    albedo: wgpu::TextureView,
    normal: wgpu::TextureView,
    material: wgpu::TextureView,
    velocity: wgpu::TextureView,
    hdr_tex: wgpu::Texture,
    hdr: wgpu::TextureView,
    hdr_copy_tex: wgpu::Texture,
    bloom_mips: Vec<wgpu::TextureView>,
    bloom_sizes: Vec<(u32, u32)>,
    post_buf: wgpu::Buffer,
    light_bg: wgpu::BindGroup,
    spell_light_bg: wgpu::BindGroup,
    spell_sprite_bg: wgpu::BindGroup,
    gtao_bg: wgpu::BindGroup,
    blur_bg: wgpu::BindGroup,
    taa_bg: [wgpu::BindGroup; 2],
    water_bg: wgpu::BindGroup,
    down_bg: [Vec<wgpu::BindGroup>; 2],
    up_bg: Vec<wgpu::BindGroup>,
    tone_bg: [wgpu::BindGroup; 2],
    ao_half: (u32, u32),
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub color_format: wgpu::TextureFormat,
    pub bc: bool,
    pub look: Look,
    interior_light: Option<kiln_formats::esm::interior::Lighting>,
    point_shadows: PointShadows,
    points: PointLights,
    light_tick: Cell<u64>,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    mat_layout: wgpu::BindGroupLayout,
    gbuffer: wgpu::RenderPipeline,
    shadow_opaque: wgpu::RenderPipeline,
    shadow_cutout: wgpu::RenderPipeline,
    shadow_buf: wgpu::Buffer,
    shadow_bind: wgpu::BindGroup,
    shadow_layers: Vec<wgpu::TextureView>,
    shadow_array: wgpu::TextureView,
    water: wgpu::RenderPipeline,
    water_g0: wgpu::BindGroup,
    terrain: wgpu::RenderPipeline,
    land_layout: wgpu::BindGroupLayout,
    palette_layout: wgpu::BindGroupLayout,
    chunks: BTreeMap<(i32, i32), GpuChunk>,
    far: Vec<DrawPart>,
    far_maps: Option<Arc<WorldMaps>>,
    far_water: Option<wgpu::BindGroup>,
    stream_mask: bool,
    transition_time: Option<f32>,
    live: Arc<AtomicU64>,
    blades: wgpu::Buffer,
    blade_args: wgpu::Buffer,
    grass_draw: wgpu::RenderPipeline,
    grass_shadow: wgpu::RenderPipeline,
    cover: wgpu::RenderPipeline,
    grass_cull: wgpu::ComputePipeline,
    stone_scatter: wgpu::ComputePipeline,
    blade_layout: wgpu::BindGroupLayout,
    empty_layout: wgpu::BindGroupLayout,

    spells: spell::Renderer,
    light: wgpu::ComputePipeline,
    gtao: wgpu::ComputePipeline,
    blur: wgpu::ComputePipeline,
    taa: wgpu::ComputePipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    tonemap: wgpu::RenderPipeline,
    lin: wgpu::Sampler,
    cmp: wgpu::Sampler,
    repeat: wgpu::Sampler,
    flat_normal: wgpu::TextureView,
    /// Neutral ORM: AO 1, roughness 0.85, metal 0, height 0.5.
    flat_orm: wgpu::TextureView,
    /// Snow textures for directional materials: diffuse, normal, noise, detail normal.
    snow_maps: [wgpu::TextureView; 4],
    clouds: [Option<Arc<Tracked<wgpu::TextureView>>>; 4],
    clear_cloud: wgpu::TextureView,
    atmos: Atmos,
    dynamic: Vec<DrawPart>,
    targets: RefCell<Option<Targets>>,
    size: Cell<(u32, u32)>,
    frame: Cell<u32>,
    prev_vp: Cell<Mat4>,
    history: Cell<bool>,
    start: std::time::Instant,
    /// GPU timestamps per pass, for `KILN_BENCH` (when the adapter can).
    prof: Option<Prof>,
    /// Animation time override: captures freeze it so shots repeat exactly.
    time: Cell<Option<f32>>,
    /// Last frame's animation time, for the motion of swaying grass.
    prev_time: Cell<f32>,
    /// Spheres the grass bends away from (feet, bodies): centre xyz, radius.
    pushers: Cell<[[f32; 4]; 4]>,
}

fn shader(device: &wgpu::Device, label: &str, src: &str) -> wgpu::ShaderModule {
    let full = format!("{}\n{}", include_str!("gpu/common.wgsl"), src);
    device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(full.into()) })
}

fn compute(device: &wgpu::Device, m: &wgpu::ShaderModule, entry: &str) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: None, module: m, entry_point: Some(entry), compilation_options: Default::default(), cache: None })
}

fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, entries: &[(u32, wgpu::BindingResource)]) -> wgpu::BindGroup {
    let e: Vec<wgpu::BindGroupEntry> = entries.iter().map(|(b, r)| wgpu::BindGroupEntry { binding: *b, resource: r.clone() }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &e })
}

fn bind_one(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, r: wgpu::BindingResource) -> wgpu::BindGroup {
    bind(device, layout, &[(0, r)])
}

fn texture(device: &wgpu::Device, label: &str, size: (u32, u32, u32), dim: wgpu::TextureDimension, format: wgpu::TextureFormat, usage: wgpu::TextureUsages, mips: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor { label: Some(label), size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: size.2 }, mip_level_count: mips, sample_count: 1, dimension: dim, format, usage, view_formats: &[] })
}

fn tex2d(device: &wgpu::Device, label: &str, w: u32, h: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
    texture(device, label, (w, h, 1), wgpu::TextureDimension::D2, format, usage, 1)
}

fn tv(r: &wgpu::TextureView) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::TextureView(r)
}

fn halton(mut i: u32, b: u32) -> f32 {
    let (mut f, mut r) = (1.0, 0.0);
    while i > 0 {
        f /= b as f32;
        r += f * (i % b) as f32;
        i /= b;
    }
    r
}

impl Gpu {
    pub fn new(adapter: &wgpu::Adapter, color_format: wgpu::TextureFormat) -> Gpu {
        let bc = adapter.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("kiln"),
                required_features: (if bc { wgpu::Features::TEXTURE_COMPRESSION_BC } else { wgpu::Features::empty() }) | (adapter.features() & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)),
                required_limits: adapter.limits(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .expect("request device");
        let d = &device;
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            anisotropy_clamp: 16,
            ..Default::default()
        });
        let lin = d.create_sampler(&wgpu::SamplerDescriptor { label: Some("linear"), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let cmp = d.create_sampler(&wgpu::SamplerDescriptor { label: Some("shadow"), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, compare: Some(wgpu::CompareFunction::LessEqual), ..Default::default() });

        let globals = d.create_buffer(&wgpu::BufferDescriptor { label: Some("globals"), size: std::mem::size_of::<Globals>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let uniform = |binding, vis, dynamic| wgpu::BindGroupLayoutEntry { binding, visibility: vis, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: dynamic, min_binding_size: None }, count: None };
        let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let g_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[uniform(0, vf, false), wgpu::BindGroupLayoutEntry { binding: 1, visibility: vf, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None }],
        });
        let globals_bind = bind(d, &g_layout, &[(0, globals.as_entire_binding()), (1, wgpu::BindingResource::Sampler(&sampler))]);
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None };
        // 7-10: Skyrim's global snow textures (diffuse, normal, noise, detail normal), the same in every material.
        let mat_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("material"), entries: &[tex_entry(0), tex_entry(1), uniform(2, vf, false), tex_entry(3), tex_entry(4), tex_entry(5), tex_entry(6), tex_entry(7), tex_entry(8), tex_entry(9), tex_entry(10)] });
        let shadow_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("shadow"), entries: &[uniform(0, wgpu::ShaderStages::VERTEX, true)] });

        let geo = shader(d, "gbuffer", include_str!("gpu/gbuffer.wgsl"));
        let vattrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Unorm8x4];
        let tattrs = wgpu::vertex_attr_array![4 => Snorm8x4];
        let iattrs = wgpu::vertex_attr_array![5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Float32x4, 12 => Float32x4];
        let pattrs = wgpu::vertex_attr_array![13 => Float32x3];
        let vstride = std::mem::size_of::<Vertex>() as u64;
        let buffers = [
            wgpu::VertexBufferLayout { array_stride: vstride, step_mode: wgpu::VertexStepMode::Vertex, attributes: &vattrs },
            wgpu::VertexBufferLayout { array_stride: 4, step_mode: wgpu::VertexStepMode::Vertex, attributes: &tattrs },
            wgpu::VertexBufferLayout { array_stride: 128, step_mode: wgpu::VertexStepMode::Instance, attributes: &iattrs },
            wgpu::VertexBufferLayout { array_stride: vstride, step_mode: wgpu::VertexStepMode::Vertex, attributes: &pattrs },
        ];
        let gb_layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("gbuffer"), bind_group_layouts: &[&g_layout, &mat_layout], push_constant_ranges: &[] });
        let target = |f: wgpu::TextureFormat| Some(wgpu::ColorTargetState { format: f, blend: None, write_mask: wgpu::ColorWrites::ALL });
        let gbuffer = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gbuffer"),
            layout: Some(&gb_layout),
            vertex: wgpu::VertexState { module: &geo, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &buffers },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::Greater, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &geo,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[target(wgpu::TextureFormat::Rgba8UnormSrgb), target(wgpu::TextureFormat::Rgb10a2Unorm), target(wgpu::TextureFormat::Rgba8Unorm), target(wgpu::TextureFormat::Rg16Float)],
            }),
            multiview: None,
            cache: None,
        });
        let arr_entry = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false }, count: None };
        let land_entries: Vec<wgpu::BindGroupLayoutEntry> = (0..3 * LAND_ARRAYS as u32).map(arr_entry).collect();
        let land_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("land arrays"), entries: &land_entries });
        let palette_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("land palette"), entries: &[uniform(0, wgpu::ShaderStages::FRAGMENT, false)] });
        let tsh = shader(d, "terrain", include_str!("gpu/terrain.wgsl"));
        let wattrs = wgpu::vertex_attr_array![4 => Unorm8x4, 5 => Unorm8x4, 6 => Unorm8x4, 7 => Unorm8x4];
        let terrain = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("terrain"),
            layout: Some(&d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("terrain"), bind_group_layouts: &[&g_layout, &land_layout, &palette_layout], push_constant_ranges: &[] })),
            vertex: wgpu::VertexState {
                module: &tsh,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[
                    wgpu::VertexBufferLayout { array_stride: vstride, step_mode: wgpu::VertexStepMode::Vertex, attributes: &vattrs },
                    wgpu::VertexBufferLayout { array_stride: LAND_SLOTS as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &wattrs },
                ],
            },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::Greater, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &tsh,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[target(wgpu::TextureFormat::Rgba8UnormSrgb), target(wgpu::TextureFormat::Rgb10a2Unorm), target(wgpu::TextureFormat::Rgba8Unorm), target(wgpu::TextureFormat::Rg16Float)],
            }),
            multiview: None,
            cache: None,
        });
        let sh_layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("shadow"), bind_group_layouts: &[&g_layout, &mat_layout, &shadow_layout], push_constant_ranges: &[] });
        let make_shadow = |cutout: bool| {
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(if cutout { "shadow cutout" } else { "shadow" }),
                layout: Some(&sh_layout),
                vertex: wgpu::VertexState { module: &geo, entry_point: Some("vs_shadow"), compilation_options: Default::default(), buffers: &buffers },
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::LessEqual, stencil: Default::default(), bias: wgpu::DepthBiasState { constant: 0, slope_scale: 1.5, clamp: 0.0 } }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &geo, entry_point: Some(if cutout { "fs_shadow" } else { "fs_shadow_opaque" }), compilation_options: Default::default(), targets: &[] }),
                multiview: None,
                cache: None,
            })
        };
        let shadow_opaque = make_shadow(false);
        let shadow_cutout = make_shadow(true);
        let shadow_buf = d.create_buffer(&wgpu::BufferDescriptor { label: Some("cascades"), size: 256 * CASCADES as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let shadow_bind = bind(d, &shadow_layout, &[(0, wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &shadow_buf, offset: 0, size: std::num::NonZeroU64::new(64) }))]);
        let shadow_tex = texture(d, "shadow", (SHADOW_RES, SHADOW_RES, CASCADES as u32), wgpu::TextureDimension::D2, DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, 1);
        let shadow_layers = (0..CASCADES as u32).map(|i| shadow_tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2), base_array_layer: i, array_layer_count: Some(1), ..Default::default() })).collect();
        let shadow_array = shadow_tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });

        let gsh = shader(d, "grass", include_str!("gpu/grass.wgsl"));
        let blade_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blades"),
            entries: &[wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::VERTEX, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None }, count: None }],
        });
        let empty_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("empty"), entries: &[] });
        let grass_cull = compute(d, &gsh, "cull");
        let stone_scatter = compute(d, &gsh, "scatter");
        let strip = wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, cull_mode: None, ..Default::default() };
        let grass_draw = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("grass"),
            layout: Some(&d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("grass"), bind_group_layouts: &[&g_layout, &empty_layout, &empty_layout, &blade_layout], push_constant_ranges: &[] })),
            vertex: wgpu::VertexState { module: &gsh, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: strip,
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::Greater, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &gsh,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[target(wgpu::TextureFormat::Rgba8UnormSrgb), target(wgpu::TextureFormat::Rgb10a2Unorm), target(wgpu::TextureFormat::Rgba8Unorm), target(wgpu::TextureFormat::Rg16Float)],
            }),
            multiview: None,
            cache: None,
        });
        let grass_shadow = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("grass shadow"),
            layout: Some(&d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("grass shadow"), bind_group_layouts: &[&g_layout, &empty_layout, &shadow_layout, &blade_layout], push_constant_ranges: &[] })),
            vertex: wgpu::VertexState { module: &gsh, entry_point: Some("vs_shadow"), compilation_options: Default::default(), buffers: &[] },
            primitive: strip,
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::LessEqual, stencil: Default::default(), bias: wgpu::DepthBiasState { constant: 0, slope_scale: 1.5, clamp: 0.0 } }),
            multisample: Default::default(),
            fragment: None,
            multiview: None,
            cache: None,
        });
        let bsh = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("bake"), source: wgpu::ShaderSource::Wgsl(include_str!("gpu/bake.wgsl").into()) });
        let cpos = wgpu::vertex_attr_array![0 => Float32x3];
        let cinst = wgpu::vertex_attr_array![5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4];
        let cover = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cover bake"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &bsh,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[
                    wgpu::VertexBufferLayout { array_stride: vstride, step_mode: wgpu::VertexStepMode::Vertex, attributes: &cpos },
                    wgpu::VertexBufferLayout { array_stride: 128, step_mode: wgpu::VertexStepMode::Instance, attributes: &cinst },
                ],
            },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::Less, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &bsh, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[] }),
            multiview: None,
            cache: None,
        });
        let wsh = shader(d, "water", include_str!("gpu/water.wgsl"));
        let wpos = wgpu::vertex_attr_array![0 => Float32x3];
        let winst = wgpu::vertex_attr_array![5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4];
        let water_buffers = [
            wgpu::VertexBufferLayout { array_stride: vstride, step_mode: wgpu::VertexStepMode::Vertex, attributes: &wpos },
            wgpu::VertexBufferLayout { array_stride: 128, step_mode: wgpu::VertexStepMode::Instance, attributes: &winst },
        ];
        let water = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("water"),
            layout: None,
            vertex: wgpu::VertexState { module: &wsh, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &water_buffers },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: false, depth_compare: wgpu::CompareFunction::Greater, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &wsh, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[target(HDR)] }),
            multiview: None,
            cache: None,
        });
        let water_g0 = bind(d, &water.get_bind_group_layout(0), &[(0, globals.as_entire_binding()), (1, wgpu::BindingResource::Sampler(&lin))]);

        let lsh = shader(d, "light", concat!(include_str!("gpu/light.wgsl"), "\n", include_str!("gpu/point_lights.wgsl"), "\n", include_str!("gpu/point_shadows.wgsl")));
        let light = compute(d, &lsh, "main");
        let ash = shader(d, "gtao", include_str!("gpu/gtao.wgsl"));
        let gtao = compute(d, &ash, "gtao");
        let blur = compute(d, &ash, "blur");
        let psh = shader(d, "post", include_str!("gpu/post.wgsl"));
        let taa = compute(d, &psh, "taa");
        let full = |entry: &str, format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>| {
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: wgpu::VertexState { module: &psh, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &psh, entry_point: Some(entry), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })] }),
                multiview: None,
                cache: None,
            })
        };
        let down = full("fs_down", HDR, None);
        let add = wgpu::BlendState { color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add }, alpha: wgpu::BlendComponent::REPLACE };
        let up = full("fs_up", HDR, Some(add));
        let tonemap = full("fs_tonemap", color_format, None);

        // WebGPU initializes a new texture to transparent black before its first use.
        let clear_cloud = tex2d(d, "clear cloud layer", 1, 1, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::TEXTURE_BINDING).create_view(&Default::default());
        let flat = d.create_texture_with_data(&queue, &wgpu::TextureDescriptor { label: Some("flat normal"), size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }, Default::default(), &[128, 128, 255, 255]);
        let flat_normal = flat.create_view(&Default::default());
        let orm = d.create_texture_with_data(&queue, &wgpu::TextureDescriptor { label: Some("flat orm"), size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }, Default::default(), &[255, 217, 0, 128]);
        let flat_orm = orm.create_view(&Default::default());

        let spells = spell::Renderer::new(d, &globals);
        let mut point_shadows = PointShadows::new(d, &shadow_layout);
        let points = PointLights::new(d, &light.get_bind_group_layout(1), &mut point_shadows, &[]);
        let atmos = Atmos::new(d, &queue, &globals, &lin);
        let prof = device.features().contains(wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS).then(|| {
            let n = (PROF_STRIDE * PROF_FRAMES) as u32;
            Prof {
                set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("timestamps"), ty: wgpu::QueryType::Timestamp, count: n }),
                resolve: device.create_buffer(&wgpu::BufferDescriptor { label: None, size: n as u64 * 8, usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false }),
                read: device.create_buffer(&wgpu::BufferDescriptor { label: None, size: n as u64 * 8, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }),
                slot: Cell::new(None),
                period: queue.get_timestamp_period(),
                travel: RefCell::new(None),
            }
        });
        let blades = d.create_buffer(&wgpu::BufferDescriptor { label: Some("blades"), size: GRASS_MAX * 64, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
        let blade_args = d.create_buffer(&wgpu::BufferDescriptor { label: Some("grass args"), size: 16, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        Gpu {
            device,
            queue,
            color_format,
            bc,
            look: Look::default(),
            interior_light: None,
            points, point_shadows, light_tick: Cell::new(0),
            globals,
            globals_bind,
            mat_layout,
            gbuffer,
            shadow_opaque,
            shadow_cutout,
            shadow_buf,
            shadow_bind,
            shadow_layers,
            shadow_array,
            water,
            water_g0,
            terrain,
            land_layout,
            palette_layout,
            chunks: BTreeMap::new(),
            far: Vec::new(),
            far_maps: None,
            far_water: None,
            stream_mask: false,
            transition_time: None,
            live: Arc::new(AtomicU64::new(0)),
            blades,
            blade_args,
            grass_draw,
            grass_shadow,
            grass_cull,
            stone_scatter,
            blade_layout,
            empty_layout,
            cover,
            spells,
            light,
            gtao,
            blur,
            taa,
            down,
            up,
            tonemap,
            lin,
            cmp,
            repeat: sampler.clone(),
            clouds: Default::default(), clear_cloud,
            snow_maps: [flat_orm.clone(), flat_normal.clone(), flat_orm.clone(), flat_normal.clone()],
            flat_normal,
            flat_orm,
            atmos,
            dynamic: Vec::new(),
            targets: RefCell::new(None),
            size: Cell::new((1600, 900)),
            frame: Cell::new(0),
            prev_vp: Cell::new(Mat4::IDENTITY),
            history: Cell::new(false),
            start: std::time::Instant::now(),
            prof,
            time: Cell::new(None),
            prev_time: Cell::new(0.0),
            pushers: Cell::new([[0.0; 4]; 4]),
        }
    }

    pub fn stream_uploader(&self) -> StreamUploader {
        StreamUploader {
            device: self.device.clone(), queue: self.queue.clone(), bc: self.bc,
            globals: self.globals.clone(), terrain: self.terrain.clone(), cover: self.cover.clone(),
            water: self.water.clone(), mat_layout: self.mat_layout.clone(), land_layout: self.land_layout.clone(),
            palette_layout: self.palette_layout.clone(), blade_layout: self.blade_layout.clone(),
            empty_layout: self.empty_layout.clone(), grass_cull: self.grass_cull.clone(), stone_scatter: self.stone_scatter.clone(),
            lin: self.lin.clone(), repeat: self.repeat.clone(), flat_normal: self.flat_normal.clone(), flat_orm: self.flat_orm.clone(),
            snow_maps: self.snow_maps.clone(), blades: self.blades.clone(), blade_args: self.blade_args.clone(),
            live: self.live.clone(), textures: HashMap::new(), meshes: HashMap::new(), arrays: HashMap::new(), uploaded: 0, texture_edge: u32::MAX, upgrading: false,
            world_budget: world_budget(),
            pacing: Cell::new(None), pending_bytes: Cell::new(0),
            #[cfg(test)]
            test_uploads: std::env::var_os("KILN_ROAD_IDLE_UPLOADS").map(|_| Arc::default()),
        }
    }

    pub(crate) fn set_light_tick(&self, tick: u64) { self.light_tick.set(tick); }

    fn set_point_lights(&mut self, lights: &[crate::world::PlacedLight]) {
        self.points = PointLights::new(&self.device, &self.light.get_bind_group_layout(1), &mut self.point_shadows, lights);
    }

    pub fn upload(&mut self, w: &WorldData) {
        self.clear_static_scene();
        let chunk = self.stream_uploader().prepare(w);
        self.set_chunk((0, 0), chunk);
        self.stream_mask = false; // Static scenes do not publish streaming tiles.
        self.interior_light = w.interior_light;
        if !w.point_lights.is_empty() { self.set_point_lights(&w.point_lights); }
    }

    pub(crate) fn interior_only(&self) -> bool {
        self.interior_light.is_some() && !self.stream_mask && self.chunks.len() == 1 &&
            self.chunks.contains_key(&(0, 0)) && self.far.is_empty() && self.far_water.is_none() &&
            self.far_maps.is_none() && self.clouds.iter().all(Option::is_none)
    }

    pub(crate) fn refresh_interior_instances(&mut self, world: &WorldData, changed: &[usize]) {
        if self.points.len() != world.point_lights.len() { self.set_point_lights(&world.point_lights); }
        if !changed.is_empty() { self.point_shadows.invalidate(); }
        let chunk = self.chunks.get_mut(&(0, 0)).expect("resident interior");
        for part in &mut chunk.parts {
            let Some(i) = part.interior_part.filter(|i| changed.contains(i)) else { continue };
            let instances = &world.parts[i].instances;
            part.instances = instances.len() as u32;
            if !instances.is_empty() {
                let mats: Vec<_> = instances.iter().map(|&m| scenery_instance(m, (0, 0))).collect();
                self.queue.write_buffer(&part.inst, 0, bytemuck::cast_slice(&mats));
            }
        }
    }

    /// Crossing a load door retires all near and far static resources together.
    pub(crate) fn clear_static_scene(&mut self) {
        self.interior_light = None;
        if self.points.len() != 0 { self.set_point_lights(&[]); }
        self.clouds = Default::default();
        self.snow_maps = [self.flat_orm.clone(), self.flat_normal.clone(), self.flat_orm.clone(), self.flat_normal.clone()];
        self.targets.get_mut().take();
        self.chunks.clear();
        self.far.clear();
        self.far_water = None;
        self.far_maps = None;
        self.stream_mask = false;
        self.reset_history();
    }

    pub fn set_chunk(&mut self, center: (i32, i32), mut chunk: GpuChunk) -> Option<GpuChunk> {
        if let Some(clouds) = chunk.clouds.take() {
            self.clouds = clouds;
            self.targets.get_mut().take();
        }
        if chunk.parts.iter().any(|p| p.distant) {
            let (far, near) = chunk.parts.into_iter().partition(|p| p.distant);
            self.far = far;
            self.far_water = chunk.far_water.take();
            self.far_maps = Some(chunk.maps.clone());
            chunk.parts = near;
        }
        self.stream_mask = true;
        self.snow_maps = chunk.snow.clone();
        self.chunks.insert(center, chunk)
    }

    pub fn remove_chunk(&mut self, center: (i32, i32)) -> Option<GpuChunk> { self.chunks.remove(&center) }

    /// A fully shown tile whose textures arrived reduced and which memory now lets come back at a
    /// better quality. After the swap the world must fit its budget as it does for an arrival.
    /// While both copies are live for a moment, the upgrade may borrow from the quarter reserved
    /// for frame targets and drivers, leaving an eighth of the configured memory free.
    pub(crate) fn texture_upgrade(&self, tiles: impl Iterator<Item = (i32, i32)>) -> Option<(i32, i32)> {
        // KILN_NO_TEXTURE_UPGRADE=1 keeps returning tiles at their arrival quality, for A/B.
        if std::env::var_os("KILN_NO_TEXTURE_UPGRADE").is_some() { return None; }
        let live = self.live.load(Ordering::Relaxed);
        let available = world_available(world_budget(), live);
        let peak = (configured_gpu() / 8 * 7).saturating_sub(live);
        let now = self.transition_now();
        tiles.filter_map(|t| self.chunks.get(&t).map(|ch| (t, ch))).find(|(_, ch)| {
            ch.fade.wanted && ch.fade.at(now) >= 1.0 && live < ch.quality.refused_at.get().saturating_sub(64 << 20)
                && ch.quality.better.first().is_some_and(|&(_, adds, frees)| adds <= peak && adds.saturating_sub(frees) <= available)
        }).map(|(t, _)| t)
    }

    /// Swap in a re-prepared tile if its textures are sharper, keeping the tile's coverage.
    /// Returns whichever copy is no longer drawn, for the worker to release.
    pub(crate) fn upgrade_chunk(&mut self, center: (i32, i32), mut chunk: GpuChunk) -> Option<GpuChunk> {
        let live = self.live.load(Ordering::Relaxed);
        let Some(old) = self.chunks.get_mut(&center) else { return Some(chunk) };
        if chunk.quality.edge <= old.quality.edge {
            old.quality.refused_at.set(live);
            return Some(chunk);
        }
        chunk.fade = old.fade;
        chunk.clouds = None;
        Some(std::mem::replace(old, chunk))
    }

    #[cfg(test)]
    pub(crate) fn texture_edges(&self) -> BTreeMap<(i32, i32), u32> {
        self.chunks.iter().map(|(&k, ch)| (k, ch.quality.edge)).collect()
    }

    /// Publish a late arrival at zero coverage. Preloaded scenes enter through set_chunk.
    pub(crate) fn publish_chunk(&mut self, center: (i32, i32), mut chunk: GpuChunk) -> Option<GpuChunk> {
        chunk.fade = ChunkFade { start: self.transition_now(), value: 0.0, wanted: true };
        self.set_chunk(center, chunk)
    }

    pub(crate) fn keep_chunk(&mut self, center: (i32, i32), wanted: bool) -> bool {
        let now = self.transition_now();
        self.chunks.get_mut(&center).is_some_and(|ch| ch.fade.keep(now, wanted))
    }
    fn transition_now(&self) -> f32 {
        self.transition_time.unwrap_or_else(|| self.start.elapsed().as_secs_f32())
    }
    pub(crate) fn set_transition_time(&mut self, seconds: f32) { self.transition_time = Some(seconds); }

    #[cfg(test)]
    pub(crate) fn tile_counts(&self) -> BTreeMap<(i32, i32), (usize, u64)> {
        self.chunks.iter().map(|(&key, chunk)| (key, (chunk.parts.len(), chunk.parts.iter().map(|p| u64::from(p.instances)).sum()))).collect()
    }

    pub fn resident_bytes(&self) -> u64 {
        self.live.load(Ordering::Relaxed) + self.blades.size() + self.blade_args.size()
    }
}

impl StreamUploader {

    fn submit<const N: usize>(&self, commands: [wgpu::CommandBuffer; N]) {
        #[cfg(test)]
        if let Some(pending) = self.test_uploads.as_ref().filter(|_| self.pacing.get().is_some()) {
            while pending.load(Ordering::Acquire) >= 2 {
                self.device.poll(wgpu::Maintain::Poll);
                if pending.load(Ordering::Acquire) >= 2 { std::thread::sleep(std::time::Duration::from_millis(1)); }
            }
            pending.fetch_add(1, Ordering::AcqRel);
            crate::road_trip::memory::submit(&self.queue, commands);
            let done = pending.clone();
            self.queue.on_submitted_work_done(move || { done.fetch_sub(1, Ordering::Release); });
            return;
        }
        #[cfg(test)]
        crate::road_trip::memory::submit(&self.queue, commands);
        #[cfg(not(test))]
        self.queue.submit(commands);
    }

    fn texture_key(w: &WorldData, i: usize, srgb: bool) -> TextureKey {
        let t = &w.textures[i];
        (w.texture_keys[i].clone(), t.width, t.height, t.format as u8, t.levels.len(), srgb)
    }

    fn mip_skip(t: &TexData, edge: u32) -> usize {
        let mut skip = 0;
        while skip + 1 < t.levels.len() && (t.width.max(t.height) >> skip) > edge {
            let (w, h) = ((t.width >> (skip + 1)).max(1), (t.height >> (skip + 1)).max(1));
            if t.format.compressed() && (w % 4 != 0 || h % 4 != 0) { break; }
            skip += 1;
        }
        skip
    }

    /// Retain all materials; lower only the new texture mips when live tiles already use the
    /// world allocation. Reserve a quarter of the configured budget for frame targets and drivers.
    fn choose_texture_edge(&self, w: &WorldData, used: &[bool], linear: &[bool]) -> TextureQuality {
        let land_ids: std::collections::HashSet<_> = w.land_textures.iter().flat_map(|l| {
            [Some(l.diffuse), l.normal, l.pbr.orm, l.pbr.detail[0], l.pbr.detail[1], l.pbr.detail[2]]
        }).flatten().collect();
        let new: Vec<_> = w.textures.iter().enumerate().filter_map(|(i,t)| {
            // A live copy counts as free only at this edge's quality or better.
            let live = used[i].then(|| self.textures.get(&Self::texture_key(w, i, !linear[i])).filter(|r| r.0.strong_count() > 0).map(|r| r.1)).flatten();
            let land = u64::from(land_ids.contains(&i));
            (used[i] || land != 0).then_some((t, used[i], live, land))
        }).collect();
        let available = world_available(self.world_budget, self.live.load(Ordering::Relaxed));
        let full = w.textures.iter().map(|t| t.width.max(t.height)).max().unwrap_or(1);
        let projected = |edge: u32| -> u64 {
            new.iter().map(|&(t, used, live, land)| {
                let skip = Self::mip_skip(t, edge);
                let copies = u64::from(used && live.is_none_or(|s| s > skip)) + land;
                t.levels.iter().skip(skip).map(|l| l.len() as u64).sum::<u64>() * copies
            }).sum()
        };
        // An upgrade replaces this tile's own worse copies, which the swap then frees: it may peak
        // at seven eighths of the configured memory but must settle within the world budget.
        let live_now = self.live.load(Ordering::Relaxed);
        let peak = (configured_gpu() / 8 * 7).saturating_sub(live_now);
        let frees = |edge: u32| -> u64 {
            new.iter().filter_map(|&(t, used, live, _)| live.filter(|&s| used && s > Self::mip_skip(t, edge)).map(|s| {
                t.levels.iter().skip(s).map(|l| l.len() as u64).sum::<u64>()
            })).sum()
        };
        let fits = |edge: u32| {
            let adds = projected(edge);
            if self.upgrading { adds <= peak && adds.saturating_sub(frees(edge)) <= available } else { adds <= available }
        };
        let mut edge = full;
        while edge > 128 && !fits(edge) {
            edge /= 2;
        }
        // What each better quality would add while both copies are live, for a later upgrade:
        // only textures that gain mips at that edge are uploaded again; the rest are shared.
        let mut better = Vec::new();
        let mut e = edge;
        while e < full {
            e *= 2;
            let bytes = |t: &TexData, at: u32| t.levels.iter().skip(Self::mip_skip(t, at)).map(|l| l.len() as u64).sum::<u64>();
            let gaining: Vec<_> = new.iter().filter(|&&(t, ..)| Self::mip_skip(t, e) < Self::mip_skip(t, edge)).collect();
            better.push((e,
                gaining.iter().map(|&&(t, used, _, land)| bytes(t, e) * (u64::from(used) + land)).sum(),
                gaining.iter().map(|&&(t, used, _, land)| bytes(t, edge) * (u64::from(used) + land)).sum()));
        }
        TextureQuality { edge, better, refused_at: Cell::new(u64::MAX) }
    }

    fn cached_texture(&mut self, w: &WorldData, i: usize, srgb: bool) -> Arc<Tracked<wgpu::TextureView>> {
        let key = Self::texture_key(w, i, srgb);
        let t = &w.textures[i];
        let skip = Self::mip_skip(t, self.texture_edge);
        if let Some(view) = self.textures.get(&key).filter(|e| e.1 <= skip).and_then(|e| e.0.upgrade()) { return view; }
        let bytes = t.levels.iter().skip(skip).map(|l| l.len() as u64).sum();
        let value = self.upload_texture(t, srgb, skip).create_view(&Default::default());
        self.uploaded += bytes;
        let view = Arc::new(Tracked { value, _memory: Allocation::new(&self.live, bytes) });
        self.textures.insert(key, (Arc::downgrade(&view), skip));
        view
    }

    /// At most 4 MiB of staged texture copy per batch during travel. Submitting bands here
    /// keeps a renderer submission from inheriting an entire tile of queued transfers.
    fn write_level(&self, texture: &wgpu::Texture, mip: u32, layer: u32, width: u32, row_height: u32, bytes_per_row: u32, rows: u32, data: &[u8]) {
        const BATCH: usize = 4 << 20;
        let pitch = bytes_per_row as usize;
        if data.len() < rows as usize * pitch { return; }
        let paced = self.pacing.get().is_some();
        let band_rows = if paced { (BATCH / pitch).max(1) as u32 } else { rows };
        for y in (0..rows).step_by(band_rows as usize) {
            let count = band_rows.min(rows - y);
            let band = &data[y as usize * pitch..(y + count) as usize * pitch];
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture, mip_level: mip, origin: wgpu::Origin3d { x: 0, y: y * row_height, z: layer }, aspect: wgpu::TextureAspect::All },
                band, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: Some(count) },
                wgpu::Extent3d { width, height: count * row_height, depth_or_array_layers: 1 },
            );
            if let Some(previous) = self.pacing.get() {
                let bytes = band.len() + self.pending_bytes.get();
                if bytes >= BATCH {
                    self.submit([]);
                    let delay = std::time::Duration::from_millis(4).saturating_sub(previous.elapsed());
                    if !delay.is_zero() { std::thread::sleep(delay); }
                    self.pacing.set(Some(std::time::Instant::now()));
                    self.pending_bytes.set(0);
                } else {
                    self.pending_bytes.set(bytes);
                }
            }
        }
    }

    fn upload_texture(&self, t: &TexData, srgb: bool, skip: usize) -> wgpu::Texture {
        let usable = !t.format.compressed() || self.bc;
        let (format, levels): (wgpu::TextureFormat, Vec<(u32, u32, &[u8])>) = if usable {
            let f = match (t.format, srgb) {
                (Format::Bc1, true) => wgpu::TextureFormat::Bc1RgbaUnormSrgb,
                (Format::Bc1, false) => wgpu::TextureFormat::Bc1RgbaUnorm,
                (Format::Bc2, true) => wgpu::TextureFormat::Bc2RgbaUnormSrgb,
                (Format::Bc2, false) => wgpu::TextureFormat::Bc2RgbaUnorm,
                (Format::Bc3, true) => wgpu::TextureFormat::Bc3RgbaUnormSrgb,
                (Format::Bc3, false) => wgpu::TextureFormat::Bc3RgbaUnorm,
                (Format::Bc4, _) => wgpu::TextureFormat::Bc4RUnorm,
                (Format::Bc5, _) => wgpu::TextureFormat::Bc5RgUnorm,
                (Format::Bc7, true) => wgpu::TextureFormat::Bc7RgbaUnormSrgb,
                (Format::Bc7, false) => wgpu::TextureFormat::Bc7RgbaUnorm,
                (Format::Rgba8, true) => wgpu::TextureFormat::Rgba8UnormSrgb,
                (Format::Rgba8, false) => wgpu::TextureFormat::Rgba8Unorm,
                (Format::Bgra8, true) => wgpu::TextureFormat::Bgra8UnormSrgb,
                (Format::Bgra8, false) => wgpu::TextureFormat::Bgra8Unorm,
            };
            let mut v = Vec::new();
            let (mut w, mut h) = ((t.width >> skip).max(1), (t.height >> skip).max(1));
            for l in t.levels.iter().skip(skip) {
                v.push((w, h, l.as_slice()));
                w = (w / 2).max(1);
                h = (h / 2).max(1);
            }
            (f, v)
        } else {
            // shortcut: no BC support means flat grey; decode on the CPU if a GPU without BC ever matters.
            (wgpu::TextureFormat::Rgba8UnormSrgb, vec![(1, 1, &[160u8, 160, 160, 255][..])])
        };
        let tex = texture(&self.device, "tex", (levels[0].0, levels[0].1, 1), wgpu::TextureDimension::D2, format, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, levels.len() as u32);
        let compressed = usable && t.format.compressed();
        for (mip, (w, h, data)) in levels.iter().enumerate() {
            let (bw, bh, bpr) = if compressed {
                let (bx, by) = (w.div_ceil(4), h.div_ceil(4));
                (bx * 4, by * 4, bx * t.format.block_bytes() as u32)
            } else {
                (*w, *h, w * 4)
            };
            let rows = if compressed { bh / 4 } else { *h };
            if (bpr * rows) as usize > data.len() {
                break;
            }
            self.write_level(&tex, mip as u32, 0, bw, bh / rows, bpr, rows, data);
        }
        tex
    }

    #[allow(clippy::too_many_arguments)]
    fn material(&self, diffuse: &wgpu::TextureView, normal: Option<&wgpu::TextureView>, orm: Option<&wgpu::TextureView>, detail: [Option<&wgpu::TextureView>; 3], alpha_test: Option<f32>, s: &Surface, pbr: &Pbr, skin: [u32; 4]) -> wgpu::BindGroup {
        // In detail mode the set's flags describe its detail maps; otherwise its ORM (if any).
        let mut flags = s.flags | if pbr.flags & surf::DETAIL != 0 || orm.is_some() { pbr.flags } else { pbr.flags & surf::FLIP_GREEN };
        let uv = [s.uv[0], s.uv[1], s.uv[2] * pbr.uv_scale[0], s.uv[3] * pbr.uv_scale[1]];
        let (mut snow_dir, mut snow_fall, mut snow_tint) = ([0.0; 4], [0.0; 4], [0.0; 4]);
        if let Some(sn) = &s.snow {
            flags |= surf::SNOW | if sn.lod_offset { surf::SNOW_LOD } else { 0 };
            snow_dir = [sn.dir[0], sn.dir[1], sn.dir[2], 0.0];
            snow_fall = [sn.falloff_scale, sn.falloff_bias, 1.0 / sn.noise_m, 1.0 / sn.tex_m];
            let c = sn.color.map(|v| v.max(0.0).powf(2.2));
            let lum = (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).max(1e-3);
            let t = c.map(|v| (1.0 + (v / lum - 1.0) * SNOW_HUE) * SNOW_GAIN);
            snow_tint = [t[0], t[1], t[2], sn.dampener];
        }
        let m = MatU { alpha_test: alpha_test.unwrap_or(0.0), flags, rough: s.rough, f0: s.f0, uv, emissive: [s.emissive[0], s.emissive[1], s.emissive[2], f32::from(s.native_specular_mask)], tint: [pbr.tint[0], pbr.tint[1], pbr.tint[2], PARALLAX], detail: [pbr.detail_scale, pbr.detail_albedo, pbr.detail_normal, pbr.detail_far], snow_dir, snow_fall, snow_tint, skin };
        let pbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::bytes_of(&m), usage: wgpu::BufferUsages::UNIFORM });
        bind(&self.device, &self.mat_layout, &[(0, tv(diffuse)), (1, tv(normal.unwrap_or(&self.flat_normal))), (2, pbuf.as_entire_binding()), (3, tv(orm.unwrap_or(&self.flat_orm))), (4, tv(detail[0].unwrap_or(&self.flat_orm))), (5, tv(detail[1].unwrap_or(&self.flat_normal))), (6, tv(detail[2].unwrap_or(&self.flat_orm))), (7, tv(&self.snow_maps[0])), (8, tv(&self.snow_maps[1])), (9, tv(&self.snow_maps[2])), (10, tv(&self.snow_maps[3]))])
    }

    /// Land textures as texture arrays: up to `LAND_ARRAYS` per role (albedo, normal, ORM), one
    /// per block format and size, so Skyrim's 1-2K originals and 4K overrides sit side by side.
    /// A texture that finds no array of its own joins one of the same format at a smaller size,
    /// dropping its top mips. Returns the bind group and, per land texture, its refs
    /// (array * 256 + layer; 0xffff where the role is missing).
    fn land_arrays(&mut self, w: &WorldData) -> (wgpu::BindGroup, Vec<[u32; 6]>, Vec<Arc<LandSlice>>) {
        let n = w.land_textures.len();
        let mut refs = vec![[0xffffu32; 6]; n];
        let mut views: Vec<wgpu::TextureView> = Vec::new();
        let mut slices = Vec::new();
        for role in 0..3 {
            // Each role's array holds the layers' own maps and their detail maps.
            let ids: Vec<Option<usize>> = w.land_textures.iter().map(|l| match role { 0 => Some(l.diffuse), 1 => l.normal, _ => l.pbr.orm }).chain(w.land_textures.iter().map(|l| l.pbr.detail[role])).collect();
            let usable = |i: usize| { let t = &w.textures[i]; t.width == t.height && t.width.is_power_of_two() };
            let edge = self.texture_edge;
            let width = |t: &TexData| (t.width >> Self::mip_skip(t, edge)).max(1);
            let mut classes: Vec<(Format, u32)> = Vec::new();
            for &i in ids.iter().flatten() {
                let k = (w.textures[i].format, width(&w.textures[i]));
                if usable(i) && !classes.contains(&k) {
                    classes.push(k);
                }
            }
            // Largest first, so overflow can fold down into a smaller array of its format.
            classes.sort_by(|a, b| b.1.cmp(&a.1));
            classes.truncate(LAND_ARRAYS);
            let class_of_tex = |t: &TexData| -> Option<usize> {
                if t.width != t.height || !t.width.is_power_of_two() {
                    return None;
                }
                classes.iter().position(|&c| c == (t.format, width(t))).or_else(|| classes.iter().position(|&(f, s)| f == t.format && s <= width(t)))
            };
            let class_of = |i: usize| -> Option<usize> {
                let t = &w.textures[i];
                if !usable(i) {
                    return None;
                }
                classes.iter().position(|&c| c == (t.format, width(t))).or_else(|| classes.iter().position(|&(f, s)| f == t.format && s <= width(t)))
            };
            if std::env::var("KILN_LAND_LIST").is_ok() {
                let role_name = ["albedo", "normal", "orm"][role];
                println!("kiln: land arrays, {role_name}: {:?}", classes);
                for &i in ids.iter().flatten() {
                    let t = &w.textures[i];
                    match class_of(i) {
                        Some(a) if classes[a] != (t.format, width(t)) => println!("kiln:   {role_name} {:?} {}x{} folds into {:?} (drops {} mips)", t.format, t.width, t.height, classes[a], (t.width / classes[a].1).trailing_zeros()),
                        None => println!("kiln:   {role_name} {:?} {}x{} has no array (missing on terrain)", t.format, t.width, t.height),
                        _ => {}
                    }
                }
            }
            // A map that finds no array of its own format can't be converted on the GPU: say so.
            if let Some(t) = ids.iter().flatten().map(|&i| &w.textures[i]).find(|t| class_of_tex(t).is_none()) {
                eprintln!("kiln: warning: a land {} texture ({:?} {}x{}) has no terrain array of its format; that layer loses this map", ["albedo", "normal", "orm"][role], t.format, t.width, t.height);
            }
            for a in 0..LAND_ARRAYS {
                let members: Vec<(usize, usize)> = ids.iter().enumerate().filter_map(|(k, i)| i.map(|i| (k, i))).filter(|&(_, i)| class_of(i) == Some(a)).collect();
                if members.is_empty() {
                    let blank = TexData { format: Format::Rgba8, width: 1, height: 1, levels: vec![vec![128, 128, 255, 255]] };
                    let key = ("<neutral land>".to_owned(), 1, 1, Format::Rgba8 as u8, 1, role == 0);
                    let layer = self.land_page(&[(key, &blank, 0)], 1, 1, role == 0).pop().unwrap();
                    views.push(layer.page.view.clone());
                    slices.push(layer);
                    continue;
                }
                let size = classes[a].1;
                let skip = |i: usize| (w.textures[i].width / size).trailing_zeros() as usize;
                let mips = members.iter().map(|&(_, i)| w.textures[i].levels.len().saturating_sub(skip(i))).min().unwrap_or(1).max(1);
                let mut unique = Vec::new();
                let mut lookup = HashMap::new();
                for &(_, i) in &members {
                    lookup.entry(i).or_insert_with(|| {
                        unique.push((Self::texture_key(w, i, role == 0), &*w.textures[i], skip(i)));
                        unique.len() - 1
                    });
                }
                let layers = self.land_page(&unique, size, mips as u32, role == 0);
                for &(k, i) in &members {
                    let r = (a as u32) << 8 | layers[lookup[&i]].index as u32;
                    if k < n { refs[k][role] = r } else { refs[k - n][3 + role] = r }
                }
                views.push(layers[0].page.view.clone());
                slices.extend(layers);
            }
        }
        let e: Vec<(u32, wgpu::BindingResource)> = views.iter().enumerate().map(|(i, v)| (i as u32, tv(v))).collect();
        (bind(&self.device, &self.land_layout, &e), refs, slices)
    }

    /// A tile binds one page per format/size class. Occupied slices survive while any tile uses
    /// them. Evicted slots may be rewritten after the old draw's queue submission.
    fn land_page(&mut self, layers: &[(TextureKey, &TexData, usize)], size: u32, mips: u32, srgb: bool) -> Vec<Arc<LandSlice>> {
        let (_, t0, skip) = &layers[0];
        let format = match (t0.format, srgb) {
            (Format::Bc1, true) => wgpu::TextureFormat::Bc1RgbaUnormSrgb,
            (Format::Bc1, false) => wgpu::TextureFormat::Bc1RgbaUnorm,
            (Format::Bc2, true) => wgpu::TextureFormat::Bc2RgbaUnormSrgb,
            (Format::Bc2, false) => wgpu::TextureFormat::Bc2RgbaUnorm,
            (Format::Bc3, true) => wgpu::TextureFormat::Bc3RgbaUnormSrgb,
            (Format::Bc3, false) => wgpu::TextureFormat::Bc3RgbaUnorm,
            (Format::Bc4, _) => wgpu::TextureFormat::Bc4RUnorm,
            (Format::Bc5, _) => wgpu::TextureFormat::Bc5RgUnorm,
            (Format::Bc7, true) => wgpu::TextureFormat::Bc7RgbaUnormSrgb,
            (Format::Bc7, false) => wgpu::TextureFormat::Bc7RgbaUnorm,
            (Format::Rgba8, true) => wgpu::TextureFormat::Rgba8UnormSrgb,
            (Format::Rgba8, false) => wgpu::TextureFormat::Rgba8Unorm,
            (Format::Bgra8, true) => wgpu::TextureFormat::Bgra8UnormSrgb,
            (Format::Bgra8, false) => wgpu::TextureFormat::Bgra8Unorm,
        };
        let class = (t0.format as u8, size, mips, srgb);
        let mut pages = self.arrays.remove(&class).unwrap_or_default();
        let best = pages.iter().enumerate().filter_map(|(i, p)| {
            let occupied = p.slots.iter().flatten().filter(|(_, s)| s.strong_count() != 0).count();
            let hits = layers.iter().filter(|(key, _, _)| p.slots.iter().flatten().any(|(k, s)| k == key && s.strong_count() != 0)).count();
            (layers.len() - hits <= p.slots.len() - occupied && p.page.strong_count() != 0).then_some((hits, i))
        }).max();
        let (cache, page) = if let Some((_, i)) = best {
            let page = pages[i].page.upgrade();
            (Some(i), page)
        } else { (None, None) };
        let (slot, page) = match (cache, page) {
            (Some(i), Some(page)) => (i, page),
            _ => {
                let bytes = t0.levels.iter().skip(*skip).take(mips as usize).map(|l| l.len() as u64).sum::<u64>();
                let spare = if size == 1 { 0 } else { (32 * 1024 * 1024 / bytes.max(1)).clamp(1, 8) as usize };
                let capacity = (layers.len() + spare).min(256);
                let texture = texture(&self.device, "land page", (size, size, capacity as u32), wgpu::TextureDimension::D2, format, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, mips);
                let view = texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
                let page = Arc::new(LandArray { texture, view, _memory: Allocation::new(&self.live, capacity as u64 * bytes) });
                pages.push(LandPage { page: Arc::downgrade(&page), slots: vec![None; capacity] });
                (pages.len() - 1, page)
            }
        };
        let slots = &mut pages[slot].slots;
        let mut leases = Vec::with_capacity(layers.len());
        for (key, t, skip) in layers {
            if let Some(existing) = slots.iter().flatten().find_map(|(k,s)| (k == key).then(|| s.upgrade()).flatten()) {
                leases.push(existing);
                continue;
            }
            let z = slots.iter().position(|v| v.as_ref().is_none_or(|(_, l)| l.strong_count() == 0)).unwrap();
            let (mut mw, mut mh) = (size, size);
            for (mip, data) in t.levels.iter().skip(*skip).take(mips as usize).enumerate() {
                let (bw, bh, bpr, rows) = if t.format.compressed() {
                    let (bx, by) = (mw.div_ceil(4), mh.div_ceil(4));
                    (bx * 4, by * 4, bx * t.format.block_bytes() as u32, by)
                } else {
                    (mw, mh, mw * 4, mh)
                };
                if (bpr * rows) as usize <= data.len() {
                    self.uploaded += u64::from(bpr) * u64::from(rows);
                    self.write_level(&page.texture, mip as u32, z as u32, bw, bh / rows, bpr, rows, data);
                }
                mw = (mw / 2).max(1);
                mh = (mh / 2).max(1);
            }
            let lease = Arc::new(LandSlice { page: page.clone(), index: z });
            slots[z] = Some((key.clone(), Arc::downgrade(&lease)));
            leases.push(lease);
        }
        self.arrays.insert(class, pages);
        leases
    }

    /// Re-prepare a tile that is already shown, for `Gpu::upgrade_chunk`.
    pub(crate) fn prepare_upgrade(&mut self, w: &WorldData) -> GpuChunk {
        self.upgrading = true;
        let chunk = self.prepare(w);
        self.upgrading = false;
        chunk
    }

    pub fn prepare(&mut self, w: &WorldData) -> GpuChunk {
        self.textures.retain(|_, v| v.0.strong_count() != 0);
        self.meshes.retain(|_, v| v.strong_count() != 0);
        self.arrays.retain(|_, pages| { pages.retain(|p| p.page.strong_count() != 0); !pages.is_empty() });
        self.uploaded = 0;
        let mut linear = vec![false; w.textures.len()];
        for p in w.parts.iter().filter(|p| p.surface.flags & surf::COLLISION_ONLY == 0) {
            if let Some(n) = p.normal {
                linear[n] = true;
            }
        }
        linear[w.water_look.still] = true;
        let detail_linear = w.parts.iter().map(|p| &p.pbr).chain(w.land_textures.iter().map(|l| &l.pbr)).flat_map(|b| [b.detail[1], b.detail[2]]).flatten();
        for o in w.parts.iter().filter_map(|p| p.pbr.orm).chain(w.land_textures.iter().filter_map(|l| l.pbr.orm)).chain(w.land_textures.iter().filter_map(|l| l.normal)).chain(detail_linear) {
            linear[o] = true;
        }
        linear[w.water_look.flowing] = true;
        for i in [w.snow_maps[1], w.snow_maps[2], w.snow_maps[3]].into_iter().flatten() {
            linear[i] = true;
        }
        // Only textures some part binds go to the GPU on their own; land textures live in the
        // terrain arrays, so their standalone copies would only double the VRAM.
        let mut used = vec![false; w.textures.len()];
        used[0] = true;
        used[w.water_look.still] = true;
        used[w.water_look.flowing] = true;
        let cloud_maps = w.cloud_maps.map(|maps| maps.map(|id| id.filter(|&i| self.bc || !w.textures[i].format.compressed())));
        for i in cloud_maps.into_iter().flatten().flatten() { used[i] = true; }
        for i in w.snow_maps.into_iter().flatten() {
            used[i] = true;
        }
        for p in w.parts.iter().filter(|p| p.surface.flags & surf::COLLISION_ONLY == 0) {
            for i in [Some(p.texture), p.normal, p.pbr.orm, p.pbr.detail[0], p.pbr.detail[1], p.pbr.detail[2]].into_iter().flatten() {
                used[i] = true;
            }
        }
        if let Some(l) = w.land_textures.iter().max_by(|a, b| a.stones.total_cmp(&b.stones)).filter(|l| l.stones > 0.5) {
            used[l.diffuse] = true;
            if let Some(n) = l.normal {
                used[n] = true;
            }
        }
        let quality = self.choose_texture_edge(w, &used, &linear);
        self.texture_edge = quality.edge;
        let textures: Vec<_> = used.iter().enumerate().map(|(i, &used)| used.then(|| self.cached_texture(w, i, !linear[i]))).collect();
        let views: Vec<_> = textures.iter().map(|t| t.as_ref().map_or_else(|| self.flat_orm.clone(), |t| t.value.clone())).collect();
        for (k, i) in w.snow_maps.iter().enumerate() {
            if let Some(i) = i {
                self.snow_maps[k] = views[*i].clone();
            }
        }
        let (land_bind, land_refs, arrays) = self.land_arrays(w);
        let wl = &w.water_look;
        let u = kiln_formats::UNIT_M;
        // Flow map placement in render space: west edge x, north edge z, width (metres).
        let params = [wl.flow_origin[0] * u, -(wl.flow_origin[1] + wl.flow_size) * u, wl.flow_size * u, 0.0f32];
        let pbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("water"), contents: bytemuck::cast_slice(&params), usage: wgpu::BufferUsages::UNIFORM });
        let flow = self.upload_texture(&wl.flow, false, 0).create_view(&Default::default());
        let water_bind = |pbuf: &wgpu::Buffer| bind(&self.device, &self.water.get_bind_group_layout(2), &[(0, tv(&flow)), (1, tv(&views[wl.still])), (2, tv(&views[wl.flowing])), (3, wgpu::BindingResource::Sampler(&self.repeat)), (4, pbuf.as_entire_binding())]);
        let water = water_bind(&pbuf);
        let far_water = w.parts.iter().any(|p| p.water && p.surface.flags & surf::DISTANT != 0).then(|| {
            let mut params = params;
            params[3] = 1.0;
            let buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("distant water"), contents: bytemuck::cast_slice(&params), usage: wgpu::BufferUsages::UNIFORM });
            water_bind(&buf)
        });
        let mut parts = Vec::with_capacity(w.parts.len());
        let radius = ((wl.flow_size / 4096.0).round() as i32 - 1).max(0) / 2;
        for (source, p) in w.parts.iter().enumerate().filter(|(_, p)| p.surface.flags & surf::COLLISION_ONLY == 0) {
            if p.indices.is_empty() || p.instances.is_empty() {
                continue;
            }
            let mesh = p.mesh_key.as_ref().and_then(|key| self.meshes.get(key)?.upgrade()).unwrap_or_else(|| {
                let dev = &self.device;
                let vbuf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&p.vertices), usage: wgpu::BufferUsages::VERTEX });
                let fallback;
                let tangents = if p.tangents.len() == p.vertices.len() { &p.tangents } else {
                    fallback = vec![[127i8, 0, 0, 127]; p.vertices.len()];
                    &fallback
                };
                let tbuf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(tangents), usage: wgpu::BufferUsages::VERTEX });
                let ibuf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&p.indices), usage: wgpu::BufferUsages::INDEX });
                let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
                for v in &p.vertices {
                    let pos = Vec3::from(v.pos);
                    if p.surface.flags & (surf::BILLBOARD | surf::MEADOW) != 0 {
                        // A BTT card rotates around its root for both eye and sun.
                        let radius = v.normal[0].abs();
                        let corner = pos + Vec3::Y * v.normal[1];
                        let span = Vec3::new(radius, 0.0, radius);
                        lo = lo.min(corner - span);
                        hi = hi.max(corner + span);
                        if p.surface.flags & surf::MEADOW != 0 {
                            let fine = corner + Vec3::Y * v.normal[2];
                            lo = lo.min(corner.min(fine) - span - Vec3::Y * radius);
                            hi = hi.max(corner.max(fine) + span + Vec3::Y * radius);
                        }
                    } else {
                        lo = lo.min(pos);
                        hi = hi.max(pos);
                    }
                }
                let local = Bounds::from_min_max(lo, hi);
                let bytes = vbuf.size() + tbuf.size() + ibuf.size();
                self.uploaded += bytes;
                let mesh = Arc::new(Tracked { value: (vbuf, tbuf, ibuf, local), _memory: Allocation::new(&self.live, bytes) });
                if let Some(key) = &p.mesh_key { self.meshes.insert(key.clone(), Arc::downgrade(&mesh)); }
                mesh
            });
            let (vbuf, tbuf, ibuf, local) = mesh.value.clone();
            let bounds = Some(local.placed(&p.instances));
            let dev = &self.device;
            let grass = p.surface.flags & surf::GRASS != 0;
            let tile_of = |m: &Mat4| ((m.w_axis.x / GRASS_TILE).floor() as i32, (m.w_axis.z / GRASS_TILE).floor() as i32);
            let mut order: Vec<Mat4> = p.instances.clone();
            let mut scenery_batches = Vec::new();
            if grass {
                order.sort_by_key(tile_of);
            } else if p.surface.flags & surf::DISTANT != 0 && p.mesh_key.is_some() && order.len() > 1 {
                let patch = |m: &Mat4| ((m.w_axis.x / 96.0).floor() as i32, (m.w_axis.z / 96.0).floor() as i32);
                let sector = |m: &Mat4| { let (x, z) = patch(m); (x.div_euclid(8), z.div_euclid(8)) };
                order.sort_by_key(|m| (sector(m), patch(m)));
                let mut first = 0;
                for region in order.chunk_by(|a, b| sector(a) == sector(b)) {
                    let mut patches = Vec::new();
                    for group in region.chunk_by(|a, b| patch(a) == patch(b)) {
                        let end = first + group.len() as u32;
                        patches.push((local.placed(group), first..end));
                        first = end;
                    }
                    scenery_batches.push(ScenerySector { bounds: local.placed(region), patches });
                }
            }
            let tiles = grass.then(|| {
                let mut t: Vec<((i32, i32), std::ops::Range<u32>)> = Vec::new();
                for (i, m) in order.iter().enumerate() {
                    let k = tile_of(m);
                    match t.last_mut() {
                        Some((lk, r)) if *lk == k => r.end = i as u32 + 1,
                        _ => t.push((k, i as u32..i as u32 + 1)),
                    }
                }
                t
            });
            let far = p.surface.flags & surf::DISTANT != 0;
            let meadow = p.surface.flags & surf::MEADOW != 0;
            let mode = if p.surface.flags & surf::TREE_STAND != 0 { LOD_TREE_STAND }
                else if meadow { LOD_MEADOW }
                else if p.surface.flags & surf::CITY_DETAIL != 0 { LOD_CITY_DETAIL }
                else if p.surface.flags & surf::CITY_PROXY != 0 { LOD_CITY_PROXY }
                else if p.surface.flags & surf::SCENERY != 0 { LOD_SCENERY }
                else if !p.lod_cells.is_empty() { LOD_SEGMENT }
                else if far && p.mesh_key.is_some() { LOD_LANDMARK }
                else if p.surface.flags & (surf::BILLBOARD | surf::GRASS | surf::TREE_LOD_ROOT) != 0 { LOD_ROOT }
                else if p.mesh_key.is_some() { LOD_INSTANCE }
                else if p.land.is_some() || (far && p.instances[0] == Mat4::IDENTITY) { LOD_SURFACE }
                else if far { LOD_AGGREGATE }
                else { 0 };
            let draw_distance = match mode {
                LOD_TREE_STAND if p.surface.flags & surf::BILLBOARD == 0 => Some(460.0),
                LOD_MEADOW => Some(MEADOW_FAR_M),
                LOD_LANDMARK | LOD_CITY_DETAIL => Some(LANDMARK_FAR_M),
                LOD_SCENERY => Some(if p.surface.flags & surf::FOLIAGE != 0 { 300.0 } else { 500.0 }),
                _ => (!far).then_some(DETAIL_OUTER_M as f32),
            };
            let mut mats: Vec<_> = order.iter().map(|&m| {
                let (x, y) = crate::world::terrain_cell(m.w_axis.x, m.w_axis.z);
                // All cells in a tile publish and fade together. Clamp temporary refs
                // with off-tile pivots to their publishing tile; keep large launch tiles local.
                let owner = if far { (x, y) } else {
                    (x.clamp(w.centre.0 - radius, w.centre.0 + radius), y.clamp(w.centre.1 - radius, w.centre.1 + radius))
                };
                scenery_instance(m, owner)
            }).collect();
            // A BTO shape is a single draw everywhere outside the handoff. In range,
            // each authored subrange uses the same buffers and its source cell's readiness.
            let lod_ranges = p.lod_cells.iter().map(|(range, owner)| {
                mats.push(scenery_instance(order[0], *owner));
                range.start as u32..range.end as u32
            }).collect();
            let mut instance_usage = wgpu::BufferUsages::VERTEX;
            if w.interior_light.is_some() { instance_usage |= wgpu::BufferUsages::COPY_DST; }
            let inst = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&mats), usage: instance_usage });
            let mut s = p.surface;
            s.flags = (s.flags & !(surf::SCENERY | surf::MEADOW | surf::TREE_STAND)) | mode;
            if p.two_sided {
                s.flags |= surf::TWO_SIDED;
            }
            // Custom PBR lobes and formats without an alpha channel have their own shading.
            s.native_specular_mask &= p.pbr.flags & (surf::ORM_ROUGH | surf::ORM_METAL) == 0
                && p.normal.is_some_and(|i| matches!(w.textures[i].format, Format::Bc2 | Format::Bc3 | Format::Bc7 | Format::Rgba8 | Format::Bgra8));
            if p.normal.is_none() {
                s.flags &= !surf::NORMAL_MAP;
            }
            if p.normal.is_some_and(|n| w.textures[n].format == Format::Bc5) {
                s.flags |= surf::NORMAL_XY;
            }
            if p.pbr.detail[1].is_some_and(|n| w.textures[n].format == Format::Bc5) {
                s.flags |= surf::DETAIL_NORMAL_XY;
            }
            let bind = self.material(&views[p.texture], p.normal.map(|n| &views[n]), p.pbr.orm.map(|o| &views[o]), p.pbr.detail.map(|d| d.map(|i| &views[i])), p.alpha_test, &s, &p.pbr, [0; 4]);
            let land = p.land.as_ref().map(|l| {
                let wbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("land weights"), contents: bytemuck::cast_slice(&l.weights), usage: wgpu::BufferUsages::VERTEX });
                // Per slot: refs (albedo, normal, ORM, flags); scale (uv x, uv y, detail tiles per
                // terrain uv, detail albedo strength); tint (rgb, detail normal strength); detail
                // refs (albedo, normal, ORM, flags).
                let mut pal = [0u32; 16 * LAND_SLOTS];
                for (k, &t) in l.palette.iter().enumerate() {
                    let lt = &w.land_textures[t];
                    let detail = lt.pbr.flags & surf::DETAIL != 0;
                    let mut flags = if detail { 0 } else { lt.pbr.flags & if lt.pbr.orm.is_some() { !0 } else { surf::FLIP_GREEN } };
                    if lt.normal.is_some_and(|n| w.textures[n].format == Format::Bc5) {
                        flags |= surf::NORMAL_XY;
                    }
                    let r = land_refs[t];
                    // Bits 24-27: how thickly dense grass grows on this layer (for the bake).
                    if lt.snow > 0 {
                        flags |= surf::SNOW | if lt.snow == 2 { surf::SNOW_MIXED } else { 0 };
                    }
                    flags |= ((lt.grass.clamp(0.0, 1.0) * 15.0).round() as u32) << 24;
                    flags |= ((lt.stones.clamp(0.0, 1.0) * 15.0).round() as u32) << 28;
                    pal[4 * k..4 * k + 4].copy_from_slice(&[r[0], r[1], r[2], flags]);
                    let o = 4 * LAND_SLOTS + 4 * k;
                    let tile_m = 512.0 * kiln_formats::UNIT_M;
                    pal[o..o + 4].copy_from_slice(&[lt.pbr.terrain_uv_scale[0].to_bits(), lt.pbr.terrain_uv_scale[1].to_bits(), (tile_m * lt.pbr.detail_scale).to_bits(), lt.pbr.detail_albedo.to_bits()]);
                    let o = 8 * LAND_SLOTS + 4 * k;
                    pal[o..o + 4].copy_from_slice(&[lt.pbr.tint[0].to_bits(), lt.pbr.tint[1].to_bits(), lt.pbr.tint[2].to_bits(), lt.pbr.detail_normal.to_bits()]);
                    let mut dflags = if detail { lt.pbr.flags & (surf::ORM_AO | surf::ORM_ROUGH | surf::ORM_METAL | surf::ORM_HEIGHT | surf::FLIP_GREEN | surf::DETAIL) } else { 0 };
                    if lt.pbr.detail[1].is_some_and(|n| w.textures[n].format == Format::Bc5) {
                        dflags |= surf::DETAIL_NORMAL_XY;
                    }
                    let o = 12 * LAND_SLOTS + 4 * k;
                    pal[o..o + 4].copy_from_slice(&[r[3], r[4], r[5], dflags]);
                }
                let pbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("land palette"), contents: bytemuck::cast_slice(&pal), usage: wgpu::BufferUsages::UNIFORM });
                (wbuf, bind_one(&self.device, &self.palette_layout, pbuf.as_entire_binding()))
            });
            let texture_assets = [Some(p.texture), p.normal, p.pbr.orm, p.pbr.detail[0], p.pbr.detail[1], p.pbr.detail[2]].into_iter().flatten().filter_map(|i| textures[i].clone()).collect();
            let bytes = inst.size() + std::mem::size_of::<MatU>() as u64 + land.as_ref().map_or(0, |(b, _)| b.size() + (16 * LAND_SLOTS * 4) as u64);
            self.uploaded += bytes;
            let assets = PartAssets { _mesh: mesh, _textures: texture_assets, _memory: Allocation::new(&self.live, bytes) };
            parts.push(DrawPart { interior_part: w.interior_light.is_some().then_some(source), vbuf, prev: None, tbuf, ibuf, inst, count: p.indices.len() as u32, instances: p.instances.len() as u32, bind, cutout: p.alpha_test.is_some(), water: p.water, land, tiles, scenery_batches, lod_ranges, draw_distance, meadow, distant: p.surface.flags & surf::DISTANT != 0, solid: p.solid, model: Cell::new(Mat4::IDENTITY), updated: Cell::new(false), synced: Cell::new(true), visible: Cell::new(true), fresh: Cell::new(false), _assets: Some(assets), bounds });
        }
        // Opaque first, cut-outs after.
        parts.sort_by_key(|p| (p.water, p.cutout));
        // Loose stones wear the stoniest land texture.
        let rock = w.land_textures.iter().max_by(|a, b| a.stones.total_cmp(&b.stones)).filter(|l| l.stones > 0.5).map(|l| (&views[l.diffuse], l.normal.map(|n| &views[n])));
        let grass = self.bake_ground(w, &parts, &land_bind, rock);
        let cells: Vec<_> = w.terrain.keys().copied().collect();
        let cell = 4096.0 * kiln_formats::UNIT_M;
        let mut bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for &(x, y) in &cells {
            bounds[0] = bounds[0].min(x as f32 * cell);
            bounds[1] = bounds[1].min(-(y + 1) as f32 * cell);
            bounds[2] = bounds[2].max((x + 1) as f32 * cell);
            bounds[3] = bounds[3].max(-y as f32 * cell);
        }
        let flow_bytes = wl.flow.levels.iter().map(|l| l.len() as u64).sum::<u64>();
        self.uploaded += flow_bytes + pbuf.size();
        let bake_bytes = grass.as_ref().map_or(0, |gr| gr.bytes);
        let map_textures = [Some(wl.still), Some(wl.flowing)].into_iter().chain(w.snow_maps).flatten().filter_map(|i| textures[i].clone()).collect();
        let maps = Arc::new(WorldMaps { _textures: map_textures, _flow: Allocation::new(&self.live, flow_bytes + pbuf.size()) });
        let retained = w.land_textures.iter().filter(|l| l.stones > 0.5).flat_map(|l| [Some(l.diffuse), l.normal]).flatten().filter_map(|i| textures[i].clone()).collect();
        self.pacing.set(Some(std::time::Instant::now()));
        self.pending_bytes.set(0);
        let water_cells = w.water.iter().map(|&(x0, x1, z0, z1, _)| crate::world::terrain_cell((x0 + x1) * 0.5, (z0 + z1) * 0.5)).collect();
        let clouds = cloud_maps.map(|maps| maps.map(|id| id.and_then(|i| textures[i].clone())));
        GpuChunk { parts, land: land_bind, water, far_water, grass, cells, water_cells, radius, fade: ChunkFade { start: 0.0, value: 1.0, wanted: true }, bounds, snow: self.snow_maps.clone(), clouds, maps, _textures: retained, _arrays: arrays,
            _memory: Allocation::new(&self.live, bake_bytes), upload_bytes: self.uploaded, quality }

    }

    /// Bakes the ground from above, once: the terrain pass gives its colour, normal, grass
    /// density and height; a cover pass gives the lowest solid surface above it. Dense grass
    /// reads these maps. About 0.25 m per texel over the loaded cells.
    fn bake_ground(&self, w: &WorldData, parts: &[DrawPart], land: &wgpu::BindGroup, rock: Option<(&wgpu::TextureView, Option<&wgpu::TextureView>)>) -> Option<Grass> {
        let u = kiln_formats::UNIT_M;
        let cell = 4096.0 * u;
        let (xs, ys): (Vec<i32>, Vec<i32>) = w.terrain.keys().map(|&(x, y)| (x, y)).unzip();
        let (cx0, cx1, cy0, cy1) = (*xs.iter().min()?, *xs.iter().max()?, *ys.iter().min()?, *ys.iter().max()?);
        let (x0, x1) = (cx0 as f32 * cell, (cx1 + 1) as f32 * cell);
        let (z0, z1) = (-(cy1 + 1) as f32 * cell, -(cy0 as f32) * cell);
        let (lo, hi) = w.terrain.values().flatten().fold((f32::MAX, f32::MIN), |(a, b), &h| (a.min(h), b.max(h)));
        let (top, range) = (hi + 10.0, hi + 10.0 - (lo - 5.0));
        const TEXEL: f32 = 0.25;
        let (bw, bd) = (((x1 - x0) / TEXEL).ceil() as u32, ((z1 - z0) / TEXEL).ceil() as u32);
        let (wm, dm) = (bw as f32 * TEXEL, bd as f32 * TEXEL);
        let centre = Vec3::new(x0 + wm * 0.5, top, z0 + dm * 0.5);
        // Looking straight down, north up the image; depth rises with height (reverse-Z).
        let view = Mat4::look_to_rh(centre, Vec3::NEG_Y, Vec3::NEG_Z);
        let proj = Mat4::from_cols(Vec4::new(2.0 / wm, 0.0, 0.0, 0.0), Vec4::new(0.0, 2.0 / dm, 0.0, 0.0), Vec4::new(0.0, 0.0, 1.0 / range, 0.0), Vec4::new(0.0, 0.0, 1.0, 1.0));
        let vp = proj * view;
        let m = vp.to_cols_array_2d();
        let mut gl: Globals = bytemuck::Zeroable::zeroed();
        (gl.view_proj, gl.inv_view_proj, gl.unjit_view_proj, gl.prev_view_proj, gl.view) = (m, vp.inverse().to_cols_array_2d(), m, m, view.to_cols_array_2d());
        gl.cam_pos = [centre.x, centre.y, centre.z, 0.25];
        gl.screen = [bw as f32, bd as f32, 1.0 / bw as f32, 1.0 / bd as f32];
        gl.debug = [0, 1, 0, 0];
        let bake_globals = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("bake globals"), contents: bytemuck::bytes_of(&gl), usage: wgpu::BufferUsages::UNIFORM });
        let bake_bind = bind(&self.device, &self.terrain.get_bind_group_layout(0), &[(0, bake_globals.as_entire_binding()), (1, wgpu::BindingResource::Sampler(&self.repeat))]);
        let d = &self.device;
        use wgpu::TextureUsages as U;
        let rt = U::RENDER_ATTACHMENT | U::TEXTURE_BINDING;
        let view_of = |t: wgpu::Texture| t.create_view(&Default::default());
        let albedo_t = tex2d(d, "bake albedo", bw, bd, wgpu::TextureFormat::Rgba8UnormSrgb, rt | U::COPY_SRC);
        let albedo = albedo_t.create_view(&Default::default());
        let normal = view_of(tex2d(d, "bake normal", bw, bd, wgpu::TextureFormat::Rgb10a2Unorm, rt));
        let dens_t = tex2d(d, "bake density", bw, bd, wgpu::TextureFormat::Rgba8Unorm, rt | U::COPY_SRC);
        let dens = dens_t.create_view(&Default::default());
        let vel = view_of(tex2d(d, "bake velocity", bw, bd, wgpu::TextureFormat::Rg16Float, U::RENDER_ATTACHMENT));
        let height = view_of(tex2d(d, "bake height", bw, bd, DEPTH, rt));
        let cover = view_of(tex2d(d, "bake cover", bw, bd, DEPTH, rt));
        let mut enc = d.create_command_encoder(&Default::default());
        {
            fn clear(v: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
                Some(wgpu::RenderPassColorAttachment { view: v, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })
            }
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bake terrain"),
                color_attachments: &[clear(&albedo), clear(&normal), clear(&dens), clear(&vel)],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &height, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.terrain);
            pass.set_bind_group(0, &bake_bind, &[]);
            pass.set_bind_group(1, land, &[]);
            for p in parts {
                if let Some((wbuf, pal)) = &p.land {
                    pass.set_bind_group(2, pal, &[]);
                    pass.set_vertex_buffer(0, p.vbuf.slice(..));
                    pass.set_vertex_buffer(1, wbuf.slice(..));
                    pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..p.count, 0, 0..1);
                }
            }
        }
        {
            let vpbuf = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&vp.to_cols_array()), usage: wgpu::BufferUsages::UNIFORM });
            let span = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&[top, range, 0.0f32, 0.0]), usage: wgpu::BufferUsages::UNIFORM });
            let bg = bind(d, &self.cover.get_bind_group_layout(0), &[(0, vpbuf.as_entire_binding()), (1, tv(&height)), (2, span.as_entire_binding())]);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bake cover"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &cover, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.cover);
            pass.set_bind_group(0, &bg, &[]);
            for p in parts.iter().filter(|p| !p.distant && (p.solid || p.water) && p.land.is_none() && p.tiles.is_none()) {
                pass.set_vertex_buffer(0, p.vbuf.slice(..));
                pass.set_vertex_buffer(1, p.inst.slice(..));
                pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..p.count, 0, 0..p.instances);
            }
        }
        self.submit([enc.finish()]);
        if let Ok(dir) = std::env::var("KILN_BAKE_DUMP") {
            // Debug: the bake's albedo and density as PNGs (density in red, cover in green).
            let dump = |t: &wgpu::Texture, name: &str| {
                let (w, h) = (t.width(), t.height());
                let bpr = (w * 4).div_ceil(256) * 256;
                let buf = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: (bpr * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
                let mut e = d.create_command_encoder(&Default::default());
                e.copy_texture_to_buffer(t.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(h) } }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
                self.submit([e.finish()]);
                buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
                d.poll(wgpu::Maintain::Wait);
                let data = buf.slice(..).get_mapped_range();
                let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                for row in 0..h {
                    rgba.extend_from_slice(&data[(row * bpr) as usize..(row * bpr + w * 4) as usize]);
                }
                let _ = write_png(&std::path::Path::new(&dir).join(name), w, h, &rgba);
            };
            dump(&albedo_t, "bake-albedo.png");
            dump(&dens_t, "bake-density.png");
        }
        // Rings: spacing (m), half-size (m), blade width scale.
        // Spacing, reach and blade width per ring. The outer ring reaches the edge of the detailed
        // tiles, where the canopy shading (GRASS_REACH in common.wgsl) carries the field on.
        let rings = [[0.045f32, 16.0, 1.0, 0.0], [0.09, 36.0, 1.7, 0.0], [0.18, 70.0, 3.0, 0.0], [0.36, GRASS_REACH, 5.2, 0.0]];
        let counts: Vec<u32> = rings.iter().map(|r| ((2.0 * r[1] / r[0]) as u32) & !1).collect();
        let mut field = [0u32; 32];
        let fl = [x0, z0, wm, dm, top, range, x1, z1];
        for (i, v) in fl.iter().enumerate() {
            field[i] = v.to_bits();
        }
        for (k, r) in rings.iter().enumerate() {
            for c in 0..4 {
                field[8 + 4 * k + c] = r[c].to_bits();
            }
        }
        field[24..28].copy_from_slice(&counts);
        field[28] = STONE_SIDE;
        let fbuf = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("grass field"), contents: bytemuck::cast_slice(&field), usage: wgpu::BufferUsages::UNIFORM });
        let blades = &self.blades;
        let args = self.blade_args.clone();
        let cl = &self.grass_cull;
        let cull_g0 = bind(d, &cl.get_bind_group_layout(0), &[(0, self.globals.as_entire_binding()), (1, wgpu::BindingResource::Sampler(&self.lin))]);
        let cull_g1 = bind(d, &cl.get_bind_group_layout(1), &[(0, fbuf.as_entire_binding()), (1, tv(&albedo)), (2, tv(&dens)), (3, tv(&height)), (4, tv(&cover)), (5, tv(&normal)), (6, blades.as_entire_binding()), (7, args.as_entire_binding())]);
        let draw = bind(d, &self.blade_layout, &[(0, blades.as_entire_binding())]);
        let empty = bind(d, &self.empty_layout, &[]);
        // Loose stones.
        let inst = d.create_buffer(&wgpu::BufferDescriptor { label: Some("stones"), size: if rock.is_some() { STONE_MAX * 128 } else { 128 }, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX, mapped_at_creation: false });
        let stone_args = d.create_buffer(&wgpu::BufferDescriptor { label: Some("stone args"), size: 20, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let sc = &self.stone_scatter;
        let sc_g0 = bind(d, &sc.get_bind_group_layout(0), &[(0, self.globals.as_entire_binding())]);
        let sc_g1 = bind(d, &sc.get_bind_group_layout(1), &[(0, fbuf.as_entire_binding()), (2, tv(&dens)), (3, tv(&height)), (4, tv(&cover)), (8, inst.as_entire_binding()), (9, stone_args.as_entire_binding())]);
        let bytes = bw as u64 * bd as u64 * 20 + inst.size() + 20 + fbuf.size();
        let stones = rock.map(|(diffuse, normal)| {
            let (verts, idx, tangents) = pebble_mesh();
            let vbuf = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("pebble"), contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
            let tbuf = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&tangents), usage: wgpu::BufferUsages::VERTEX });
            let ibuf = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&idx), usage: wgpu::BufferUsages::INDEX });
            let s = Surface { rough: 0.75, f0: 0.035, flags: surf::NORMAL_MAP | surf::SPECULAR, uv: [0.0, 0.0, 1.0, 1.0], emissive: [0.0; 3], native_specular_mask: false, snow: None };
            let bind = self.material(diffuse, normal, None, [None; 3], None, &s, &Pbr::NONE, [0; 4]);
            DrawPart { interior_part: None, vbuf, prev: None, tbuf, ibuf, inst, count: idx.len() as u32, instances: 0, bind, cutout: false, water: false, land: None, tiles: None, scenery_batches: Vec::new(), lod_ranges: Vec::new(), draw_distance: None, meadow: false, distant: false, solid: false, model: Cell::new(Mat4::IDENTITY), updated: Cell::new(false), synced: Cell::new(true), visible: Cell::new(true), fresh: Cell::new(false), _assets: None, bounds: None }
        });
        Some(Grass { bytes, cull: [cull_g0, cull_g1], draw, empty, args, candidates: counts.iter().map(|c| c * c).sum(), scatter: [sc_g0, sc_g1], stones, stone_args, stone_cells: STONE_SIDE * STONE_SIDE })
    }

}

impl Gpu {
    /// A part whose vertices and placement change every frame (characters). Returns its id.
    pub fn add_dynamic(&mut self, vertices: &[Vertex], indices: &[u32], tex: &TexData, alpha_test: Option<f32>, two_sided: bool) -> usize {
        let mut s = Surface { rough: 0.6, f0: 0.035, flags: surf::VERTEX_COLORS | surf::SPECULAR, ..Surface::PLAIN };
        if two_sided { s.flags |= surf::TWO_SIDED; }
        self.dynamic_part(vertices, indices, &[], tex, None, alpha_test, s, None)
    }

    pub fn add_skin(&mut self, vertices: &[Vertex], tangents: &[[i8; 4]], part: &crate::body::SkinPart) -> usize {
        self.dynamic_part(vertices, &part.indices, tangents, &part.texture, part.normal_map.as_ref(), part.alpha_test, part.surface, Some(part))
    }

    fn dynamic_part(&mut self, vertices: &[Vertex], indices: &[u32], tangents: &[[i8; 4]], tex: &TexData, normal: Option<&TexData>, alpha_test: Option<f32>, surface: Surface, skin: Option<&crate::body::SkinPart>) -> usize {
        let dev = &self.device;
        let usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let vbuf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("dynamic"), contents: bytemuck::cast_slice(vertices), usage });
        let prev = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("dynamic prev"), contents: bytemuck::cast_slice(vertices), usage });
        let fallback;
        let frame = if tangents.is_empty() { fallback = vec![[127i8, 0, 0, 127]; vertices.len()]; &fallback[..] } else { tangents };
        let tbuf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("dynamic tangent"), contents: bytemuck::cast_slice(frame), usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST });
        let ibuf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(indices), usage: wgpu::BufferUsages::INDEX });
        let inst = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&instance(Mat4::IDENTITY, Mat4::IDENTITY)), usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST });
        let uploader = self.stream_uploader();
        let view = uploader.upload_texture(tex, true, 0).create_view(&Default::default());
        let norm = normal.filter(|t| !t.format.compressed() || self.bc).map(|t| uploader.upload_texture(t, false, 0).create_view(&Default::default()));
        let mut surface = surface;
        if norm.is_none() { surface.flags &= !surf::NORMAL_MAP; }
        let face = skin.and_then(|p| p.face_maps.as_ref()).map(|maps| {
            maps.each_ref().map(|t| uploader.upload_texture(t, false, 0).create_view(&Default::default()))
        });
        let layers = face.as_ref().map_or([None; 3], |[detail, tint]| [Some(detail), Some(tint), None]);
        let mode = [u32::from(face.is_some()), u32::from(skin.is_some_and(|p| p.blend_coverage)), 0, 0];
        let bind = uploader.material(&view, norm.as_ref(), None, layers, alpha_test, &surface, &Pbr::NONE, mode);
        self.dynamic.push(DrawPart { interior_part: None, vbuf, prev: Some(prev), tbuf, ibuf, inst, count: indices.len() as u32, instances: 1, bind, cutout: alpha_test.is_some(), water: false, land: None, tiles: None, scenery_batches: Vec::new(), lod_ranges: Vec::new(), draw_distance: None, meadow: false, distant: false, solid: false, model: Cell::new(Mat4::IDENTITY), updated: Cell::new(false), synced: Cell::new(true), visible: Cell::new(true), fresh: Cell::new(false), _assets: None, bounds: None });
        self.dynamic.len() - 1
    }

    pub fn update_skin(&self, id: usize, vertices: &[Vertex], tangents: &[[i8; 4]], model: Mat4) {
        if !tangents.is_empty() {
            self.queue.write_buffer(&self.dynamic[id].tbuf, 0, bytemuck::cast_slice(tangents));
        }
        self.update_dynamic(id, vertices, model);
    }

    pub fn update_dynamic(&self, id: usize, vertices: &[Vertex], model: Mat4) {
        let p = &self.dynamic[id];
        if p.fresh.replace(false) {
            // Back from hidden: it appears where it is, with no motion from where it was.
            if let Some(prev) = &p.prev {
                self.queue.write_buffer(prev, 0, bytemuck::cast_slice(vertices));
            }
            self.queue.write_buffer(&p.vbuf, 0, bytemuck::cast_slice(vertices));
            self.queue.write_buffer(&p.inst, 0, bytemuck::cast_slice(&instance(model, model)));
            p.model.set(model);
            p.updated.set(true);
            p.synced.set(true);
            return;
        }
        // Keep last frame's vertices for motion vectors. The copy is submitted before the write.
        if let Some(prev) = &p.prev {
            let mut enc = self.device.create_command_encoder(&Default::default());
            enc.copy_buffer_to_buffer(&p.vbuf, 0, prev, 0, p.vbuf.size());
            self.queue.submit([enc.finish()]);
        }
        self.queue.write_buffer(&p.vbuf, 0, bytemuck::cast_slice(vertices));
        self.queue.write_buffer(&p.inst, 0, bytemuck::cast_slice(&instance(model, p.model.get())));
        p.model.set(model);
        p.updated.set(true);
        p.synced.set(false);
    }

    pub(crate) fn dynamic_visibility(&self) -> Vec<bool> {
        self.dynamic.iter().map(|part| part.visible.get()).collect()
    }

    /// Shows or hides a dynamic part (first-person arms in third person, a sheathed sword).
    /// Hidden parts cost nothing; on showing again, the next `update_dynamic` places the part
    /// with no motion, so TAA doesn't smear it in from where it was.
    #[allow(dead_code)] // for the game loop: first-person arms, sheathed weapons
    pub fn set_dynamic_visible(&self, id: usize, visible: bool) {
        let p = &self.dynamic[id];
        if visible && !p.visible.get() {
            p.fresh.set(true);
        }
        p.visible.set(visible);
    }

    /// Parts not updated since the last frame stop moving: their previous pose catches up.
    fn settle_dynamic(&self, enc: &mut wgpu::CommandEncoder) {
        for p in &self.dynamic {
            if !p.updated.get() && !p.synced.get() {
                if let Some(prev) = &p.prev {
                    enc.copy_buffer_to_buffer(&p.vbuf, 0, prev, 0, p.vbuf.size());
                }
                self.queue.write_buffer(&p.inst, 0, bytemuck::cast_slice(&instance(p.model.get(), p.model.get())));
                p.synced.set(true);
            }
            p.updated.set(false);
        }
    }

    /// A depth target of the given size. The renderer keeps its own depth; this also tells it
    /// the output size, which `render` uses.
    pub fn depth_view(&self, w: u32, h: u32) -> wgpu::TextureView {
        self.size.set((w.max(1), h.max(1)));
        tex2d(&self.device, "depth", w.max(1), h.max(1), DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default())
    }

    /// Up to four spheres (centre xyz in render space, radius in w) that dense grass bends away
    /// from: feet and bodies. Call each frame with where they are now; extra ones are ignored.
    /// The camera already counts as a walker when it's near the ground.
    #[allow(dead_code)] // for the physics session to feed feet and bodies
    pub fn set_pushers(&self, spheres: &[Vec4]) {
        let mut p = [[0.0; 4]; 4];
        for (d, s) in p.iter_mut().zip(spheres) {
            *d = s.to_array();
        }
        self.pushers.set(p);
    }

    /// Forget the TAA history (camera cuts, captures).
    pub fn reset_history(&self) {
        self.history.set(false);
    }

    fn targets(&self, w: u32, h: u32) -> Targets {
        let d = &self.device;
        use wgpu::TextureUsages as U;
        let rt = U::RENDER_ATTACHMENT | U::TEXTURE_BINDING;
        let st = U::STORAGE_BINDING | U::TEXTURE_BINDING;
        let view = |t: wgpu::Texture| t.create_view(&Default::default());
        let depth = view(tex2d(d, "gbuffer depth", w, h, DEPTH, rt));
        let albedo = view(tex2d(d, "albedo", w, h, wgpu::TextureFormat::Rgba8UnormSrgb, rt));
        let normal = view(tex2d(d, "normal", w, h, wgpu::TextureFormat::Rgb10a2Unorm, rt));
        let material = view(tex2d(d, "material", w, h, wgpu::TextureFormat::Rgba8Unorm, rt));
        let velocity = view(tex2d(d, "velocity", w, h, wgpu::TextureFormat::Rg16Float, rt));
        let ao_half = (w.div_ceil(2), h.div_ceil(2));
        let ao_raw = view(tex2d(d, "ao raw", ao_half.0, ao_half.1, wgpu::TextureFormat::Rgba8Unorm, st));
        let ao = view(tex2d(d, "ao", ao_half.0, ao_half.1, wgpu::TextureFormat::Rgba8Unorm, st));
        let hdr_tex = tex2d(d, "hdr", w, h, HDR, st | U::RENDER_ATTACHMENT | U::COPY_SRC);
        let hdr = hdr_tex.create_view(&Default::default());
        let hdr_copy_tex = tex2d(d, "hdr copy", w, h, HDR, U::TEXTURE_BINDING | U::COPY_DST);
        let hdr_copy = hdr_copy_tex.create_view(&Default::default());
        let hist = [view(tex2d(d, "history a", w, h, HDR, st)), view(tex2d(d, "history b", w, h, HDR, st))];
        let (bw, bh) = (w.div_ceil(2).max(1), h.div_ceil(2).max(1));
        let levels = MAX_BLOOM_LEVELS.min((bw.max(bh).ilog2() + 1) as usize);
        let bloom_tex = texture(d, "bloom", (bw, bh, 1), wgpu::TextureDimension::D2, HDR, rt, levels as u32);
        let bloom_mips: Vec<wgpu::TextureView> = (0..levels as u32).map(|m| bloom_tex.create_view(&wgpu::TextureViewDescriptor { base_mip_level: m, mip_level_count: Some(1), ..Default::default() })).collect();
        let bloom_sizes: Vec<(u32, u32)> = (0..levels as u32).map(|m| ((bw >> m).max(1), (bh >> m).max(1))).collect();

        // Small per-pass uniforms, one 256-byte slot each: TAA, tonemap, bloom down levels, bloom up levels.
        let slots = 2 + 2 * levels;
        let post_buf = d.create_buffer(&wgpu::BufferDescriptor { label: Some("post"), size: 256 * slots as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let slot = |i: usize| wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &post_buf, offset: 256 * i as u64, size: std::num::NonZeroU64::new(16) });
        let mut slot_data = vec![0f32; 64 * slots];
        slot_data[64..68].copy_from_slice(&[self.look.contrast, self.look.saturation, 1.0 / levels as f32, 0.0]);
        for (i, &(sw, sh)) in bloom_sizes.iter().enumerate() {
            // Down level i reads the level above it (or the full-size frame for level 0).
            let (srcw, srch) = if i == 0 { (w, h) } else { bloom_sizes[i - 1] };
            let o = 64 * (2 + i);
            slot_data[o..o + 4].copy_from_slice(&[1.0 / srcw as f32, 1.0 / srch as f32, 1.0, if i == 0 { 1.0 } else { 0.0 }]);
            let o = 64 * (2 + levels + i);
            slot_data[o..o + 4].copy_from_slice(&[1.0 / sw as f32, 1.0 / sh as f32, 1.0, 0.0]);
        }
        self.queue.write_buffer(&post_buf, 0, bytemuck::cast_slice(&slot_data));

        let g = self.globals.as_entire_binding();
        let clouds = self.clouds.each_ref().map(|v| v.as_ref().map_or(&self.clear_cloud, |tracked| &tracked.value));
        let light_bg = bind(d, &self.light.get_bind_group_layout(0), &[
            (0, g.clone()), (1, tv(&depth)), (2, tv(&albedo)), (3, tv(&normal)), (4, tv(&material)), (5, tv(&ao)), (6, tv(&self.shadow_array)),
            (7, wgpu::BindingResource::Sampler(&self.cmp)), (8, wgpu::BindingResource::Sampler(&self.lin)), (9, tv(&self.atmos.trans)), (10, tv(&self.atmos.sky)),
            (11, tv(&self.atmos.ap)), (12, self.atmos.sh.as_entire_binding()), (13, tv(&hdr)),
            (14, tv(clouds[0])), (15, tv(clouds[1])), (16, tv(clouds[2])), (17, tv(clouds[3])),

        ]);
        let gtao_bg = bind(d, &self.gtao.get_bind_group_layout(0), &[(0, g.clone()), (1, tv(&depth)), (2, tv(&normal)), (4, tv(&ao_raw))]);
        let blur_bg = bind(d, &self.blur.get_bind_group_layout(0), &[(0, g.clone()), (1, tv(&depth)), (3, tv(&ao_raw)), (4, tv(&ao))]);
        let taa_layout = self.taa.get_bind_group_layout(0);
        let taa_bg = [0, 1].map(|i| {
            bind(d, &taa_layout, &[(0, g.clone()), (1, wgpu::BindingResource::Sampler(&self.lin)), (2, tv(&hdr)), (3, tv(&hist[1 - i])), (4, tv(&velocity)), (5, tv(&depth)), (6, tv(&hist[i])), (8, slot(0))])
        });
        let water_bg = bind(d, &self.water.get_bind_group_layout(1), &[
            (0, tv(&hdr_copy)), (1, tv(&depth)), (2, tv(&self.atmos.sky)), (3, tv(&self.atmos.trans)), (4, self.atmos.sh.as_entire_binding()), (5, tv(&self.atmos.ap)),
            (6, tv(clouds[0])), (7, tv(clouds[1])), (8, tv(clouds[2])), (9, tv(clouds[3])),
        ]);
        let down_layout = self.down.get_bind_group_layout(0);
        let down_bg = [0, 1].map(|hi| {
            (0..levels).map(|i| bind(d, &down_layout, &[(1, wgpu::BindingResource::Sampler(&self.lin)), (7, tv(if i == 0 { &hist[hi] } else { &bloom_mips[i - 1] })), (8, slot(2 + i))])).collect()
        });
        let up_layout = self.up.get_bind_group_layout(0);
        let up_bg = (0..levels).map(|i| bind(d, &up_layout, &[(1, wgpu::BindingResource::Sampler(&self.lin)), (7, tv(&bloom_mips[i])), (8, slot(2 + levels + i))])).collect();
        let tone_layout = self.tonemap.get_bind_group_layout(0);
        let tone_bg = [0, 1].map(|i| bind(d, &tone_layout, &[(0, g.clone()), (1, wgpu::BindingResource::Sampler(&self.lin)), (2, tv(&hist[i])), (7, tv(&bloom_mips[0])), (8, slot(1))]));
        let spell_light_bg = self.spells.targets(d, &self.globals, &depth, &albedo, &normal);
        let spell_sprite_bg = self.spells.sprite_targets(d, &self.globals, &depth);
        Targets { spell_light_bg, spell_sprite_bg, w, h, depth, albedo, normal, material, velocity, hdr_tex, hdr, hdr_copy_tex, bloom_mips, bloom_sizes, post_buf, light_bg, gtao_bg, blur_bg, taa_bg, water_bg, down_bg, up_bg, tone_bg, ao_half }
    }

    /// Shadow cascades: bounding spheres of the view frustum's slices (stable under rotation),
    /// snapped to whole shadow texels so edges don't crawl as the camera moves.
    fn cascades(&self, cam: &Camera, aspect: f32, sun: Vec3) -> ([Mat4; CASCADES], [f32; 4], [f32; 4], [f32; 4]) {
        let fwd = cam.dir();
        let k = (cam.fov_y * 0.5).tan() * (1.0 + aspect * aspect).sqrt();
        let up = if sun.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
        let (mut m, mut far, mut texel, mut depth) = ([Mat4::IDENTITY; CASCADES], [0.0; 4], [0.0; 4], [0.0; 4]);
        let mut n = NEAR;
        for i in 0..CASCADES {
            let t = (i + 1) as f32 / CASCADES as f32;
            let f = 0.8 * NEAR * (SHADOW_FAR / NEAR).powf(t) + 0.2 * (NEAR + (SHADOW_FAR - NEAR) * t);
            let zc = ((f + n) * 0.5 * (1.0 + k * k)).min(f);
            let r = ((f - zc).powi(2) + (f * k).powi(2)).sqrt().max(((zc - n).powi(2) + (n * k).powi(2)).sqrt());
            let r = (r * 16.0).ceil() / 16.0;
            let centre = cam.pos + fwd * zc;
            let view = Mat4::look_to_rh(centre, -sun, up);
            let proj = Mat4::orthographic_rh(-r, r, -r, r, -SHADOW_BACK, r);
            let vp = proj * view;
            let o = vp * Vec4::new(0.0, 0.0, 0.0, 1.0);
            let half = SHADOW_RES as f32 * 0.5;
            let snap = |x: f32| ((x * half).round() - x * half) / half;
            let fix = Mat4::from_translation(Vec3::new(snap(o.x), snap(o.y), 0.0));
            m[i] = fix * vp;
            far[i] = f;
            texel[i] = 2.0 * r / SHADOW_RES as f32;
            depth[i] = SHADOW_BACK + r;
            // The following map must cover the final 15% sampled by the lighting pass.
            let split_start = if i == 0 { NEAR } else { far[i - 1] };
            n = f - 0.15 * (f - split_start);
        }
        (m, far, texel, depth)
    }

    fn draw_parts<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, parts: &'a [DrawPart], cascade: Option<usize>, cutout_pipe: Option<&'a wgpu::RenderPipeline>, grass: Option<(Vec3, f32)>, camera: Vec3, planes: &[Vec4; 6]) {
        let mut switched = false;
        let shadow = cascade.is_some();
        for p in parts {
            if (shadow && p.meadow) || p.culled(planes, camera, self.stream_mask)
                || (p.distant && cascade.is_some_and(|c| c < CASCADES - 1) && p.bounds.is_some_and(|b| b.outside(camera, DETAIL_OUTER_M as f32))) {
                continue;
            }
            if !p.visible.get() || (p.tiles.is_some() && grass.is_none()) {
                continue;
            }
            if p.water || (!shadow && p.land.is_some()) {
                continue;
            }
            let visible = |b: Bounds| !p.draw_distance.is_some_and(|d| b.outside(camera, d)) && b.visible(planes);
            let mut batches = p.scenery_batches.iter().filter(|s| visible(s.bounds))
                .flat_map(|s| &s.patches).filter(|(b, _)| visible(*b)).map(|(_, r)| r.clone());
            let first = batches.next();
            if first.is_none() && !p.scenery_batches.is_empty() { continue; }
            if shadow && p.cutout && !switched {
                if let Some(c) = cutout_pipe {
                    pass.set_pipeline(c);
                }
                switched = true;
            }
            pass.set_bind_group(1, &p.bind, &[]);
            pass.set_vertex_buffer(0, p.vbuf.slice(..));
            pass.set_vertex_buffer(1, p.tbuf.slice(..));
            pass.set_vertex_buffer(2, p.inst.slice(..));
            pass.set_vertex_buffer(3, p.prev.as_ref().unwrap_or(&p.vbuf).slice(..));
            pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            if let Some(mut run) = first {
                for next in batches {
                    if next.start == run.end {
                        run.end = next.end;
                    } else {
                        pass.draw_indexed(0..p.count, 0, run);
                        run = next;
                    }
                }
                pass.draw_indexed(0..p.count, 0, run);
                continue;
            }
            if !p.lod_ranges.is_empty() && self.stream_mask && p.bounds.is_some_and(|b| !b.outside(camera, DETAIL_OUTER_M as f32)) {
                for (i, range) in p.lod_ranges.iter().enumerate() {
                    let instance = i as u32 + 1;
                    pass.draw_indexed(range.clone(), 0, instance..instance + 1);
                }
                continue;
            }
            match (&p.tiles, grass) {
                (Some(tiles), Some((at, reach))) => {
                    let r = reach + GRASS_TILE;
                    for (k, range) in tiles {
                        let (tx, tz) = ((k.0 as f32 + 0.5) * GRASS_TILE, (k.1 as f32 + 0.5) * GRASS_TILE);
                        if (tx - at.x).abs() < r && (tz - at.z).abs() < r && (tx - at.x).hypot(tz - at.z) < r {
                            pass.draw_indexed(0..p.count, 0, range.clone());
                        }
                    }
                }
                _ => pass.draw_indexed(0..p.count, 0, 0..p.instances),
            }
        }
    }

    pub fn render(&self, target: &wgpu::TextureView, _depth: &wgpu::TextureView, cam: &Camera, aspect: f32) {
        let (w, h) = self.size.get();
        {
            let mut t = self.targets.borrow_mut();
            if t.as_ref().is_none_or(|t| t.w != w || t.h != h) {
                *t = Some(self.targets(w, h));
                self.history.set(false);
            }
        }
        let tb = self.targets.borrow();
        let t = tb.as_ref().unwrap();
        let look = &self.look;
        let frame = self.frame.get();
        let sun = self.interior_light.map_or_else(|| look.sun_dir(), |light| {
            let az = (light.rotation[0] as f32).to_radians();
            let el = (light.rotation[1] as f32).to_radians();
            Vec3::new(el.cos() * az.sin(), el.sin(), -el.cos() * az.cos())
        });

        // Camera: reverse-Z, sub-pixel jitter for TAA.
        let k = frame % TAA_SAMPLES + 1;
        let jitter = [(halton(k, 2) - 0.5) * 2.0 / w as f32, (halton(k, 3) - 0.5) * 2.0 / h as f32];
        let view = cam.view();
        let proj = cam.proj(aspect);
        let mut pj = proj;
        pj.z_axis.x -= jitter[0];
        pj.z_axis.y -= jitter[1];
        let vp = pj * view;
        let unjit = proj * view;
        let prev = if self.history.get() { self.prev_vp.get() } else { unjit };
        let (cm, cfar, ctexel, cdepth) = self.cascades(cam, aspect, sun);
        let exposure = 1.0 / (1.2 * 2f32.powf(look.ev100));
        let sun_lux = 120_000.0 * exposure;
        let mut near_cells = [[0u32; 4]; 64];
        let (cx, cy) = crate::world::terrain_cell(cam.pos.x, cam.pos.z);
        let (ox, oy) = (cx - 8, cy - 8);
        if self.stream_mask {
            let now = self.transition_now();
            let mut put = |x: i32, y: i32, bits| {
                let (x, y) = (x - ox, y - oy);
                if (0..16).contains(&x) && (0..16).contains(&y) {
                    near_cells[(y * 4 + x / 4) as usize][(x % 4) as usize] |= bits;
                }
            };
            for (&(x, y), chunk) in &self.chunks {
                let q = chunk.fade.coverage(now);
                // Objects and water belong to the published rectangle. LAND has its own
                // readiness: some exterior cells in that rectangle have no terrain record.
                for j in (y - chunk.radius).max(oy)..=(y + chunk.radius).min(oy + 15) {
                    for i in (x - chunk.radius).max(ox)..=(x + chunk.radius).min(ox + 15) {
                        put(i, j, q);
                    }
                }
                for &(i, j) in &chunk.cells { put(i, j, q << 8); }
                for &(i, j) in &chunk.water_cells { put(i, j, q << 16); }
            }
        }
        let g = Globals {
            view_proj: vp.to_cols_array_2d(),
            inv_view_proj: vp.inverse().to_cols_array_2d(),
            unjit_view_proj: unjit.to_cols_array_2d(),
            prev_view_proj: prev.to_cols_array_2d(),
            view: view.to_cols_array_2d(),
            cascades: cm.map(|m| m.to_cols_array_2d()),
            cascade_far: cfar,
            cascade_texel: ctexel,
            cascade_depth: cdepth,
            cam_pos: [cam.pos.x, cam.pos.y, cam.pos.z, 0.25],
            sun_dir: [sun.x, sun.y, sun.z, (0.00465f32 * 1.4).cos()],
            sun_illum: self.interior_light.map_or([sun_lux, sun_lux, sun_lux, 0.0], |l| {
                let [r, g, b] = l.directional.map(|c| f32::from(c) / 255.0 * l.directional_fade.max(0.0));
                [r, g, b, 0.0]
            }),
            interior_ambient: self.interior_light.map_or([0.; 4], |l| {
                let [r, g, b] = l.ambient.map(|c| f32::from(c) / 255.0);
                [r, g, b, 1.0]
            }),
            screen: [w as f32, h as f32, 1.0 / w as f32, 1.0 / h as f32],
            jitter: [jitter[0], jitter[1], self.prev_time.get(), 0.0],
            params: [exposure, self.time.get().unwrap_or_else(|| self.start.elapsed().as_secs_f32()), frame as f32, if debug_bits() & 32 != 0 { 0.0 } else { look.bloom }],
            proj: [0.5 * h as f32 * proj.y_axis.y, NEAR, LANDMARK_FAR_M - 150.0, LANDMARK_FAR_M],
            debug: [debug_bits(), 0, 0, 0],
            pushers: self.pushers.get(),
            near_origin: [ox, oy, self.stream_mask as i32, DETAIL_OUTER_M], near_cells,
        };
        self.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
        let mut cbuf = [0u8; 256 * CASCADES];
        for (i, m) in cm.iter().enumerate() {
            cbuf[i * 256..i * 256 + 64].copy_from_slice(bytemuck::cast_slice(&m.to_cols_array()));
        }
        self.queue.write_buffer(&self.shadow_buf, 0, &cbuf);
        self.queue.write_buffer(&t.post_buf, 0, bytemuck::cast_slice(&[if self.history.get() { 1.0f32 } else { 0.0 }, 0.0, 0.0, 0.0]));

        let cur = (frame % 2) as usize;
        let mut enc = self.device.create_command_encoder(&Default::default());
        let prof = self.prof.as_ref().and_then(|p| {
            let slot = p.slot.get().or_else(|| p.travel.borrow_mut().as_mut()?.sample(frame));
            slot.map(|s| (p, s * PROF_STRIDE))
        });
        let mark = |enc: &mut wgpu::CommandEncoder, k: usize| {
            if let Some((p, base)) = prof {
                enc.write_timestamp(&p.set, (base + k) as u32);
            }
        };
        mark(&mut enc, 0);
        if self.interior_light.is_none() { self.atmos.frame(&mut enc); }
        let grass: Vec<_> = self.chunks.values().filter(|ch| {
            let b = ch.bounds;
            let dx = (b[0] - cam.pos.x).max(cam.pos.x - b[2]).max(0.0);
            let dz = (b[1] - cam.pos.z).max(cam.pos.z - b[3]).max(0.0);
            dx * dx + dz * dz <= (GRASS_REACH + 1.0).powi(2)
        }).filter_map(|ch| ch.grass.as_ref()).collect();
        let draw_grass = debug_bits() & (2048 | 4096) == 0;
        if !grass.is_empty() && debug_bits() & 2048 == 0 {
            self.queue.write_buffer(&self.blade_args, 0, bytemuck::cast_slice(&[9u32, 0, 0, 0]));
            let mut pass = enc.begin_compute_pass(&Default::default());
            for gr in &grass {
                pass.set_pipeline(&self.grass_cull);
                pass.set_bind_group(0, &gr.cull[0], &[]);
                pass.set_bind_group(1, &gr.cull[1], &[]);
                pass.dispatch_workgroups(gr.candidates.div_ceil(64), 1, 1);
                if let Some(st) = &gr.stones {
                    self.queue.write_buffer(&gr.stone_args, 0, bytemuck::cast_slice(&[st.count, 0, 0, 0, 0u32]));
                    pass.set_pipeline(&self.stone_scatter);
                    pass.set_bind_group(0, &gr.scatter[0], &[]);
                    pass.set_bind_group(1, &gr.scatter[1], &[]);
                    pass.dispatch_workgroups(gr.stone_cells.div_ceil(64), 1, 1);
                }
            }
        }

        mark(&mut enc, 1);
        let emitters = self.points.update(&self.queue, self.light_tick.get());
        self.draw_point_shadows(&mut enc, &emitters);
        for (c, layer) in self.shadow_layers.iter().enumerate().filter(|_| self.interior_light.is_none()) {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: layer, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &self.globals_bind, &[]);
            pass.set_bind_group(2, &self.shadow_bind, &[(c * 256) as u32]);
            pass.set_pipeline(&self.shadow_opaque);
            let planes = frustum(cm[c]);
            self.draw_parts(&mut pass, &self.dynamic, Some(c), Some(&self.shadow_cutout), None, cam.pos, &planes);
            pass.set_pipeline(&self.shadow_opaque);
            // Grass shadows only in the nearest cascade.
            let mesh_grass = (c == 0).then_some((cam.pos, cfar[0]));
            for chunk in self.chunks.values() {
                pass.set_pipeline(&self.shadow_opaque);
                self.draw_parts(&mut pass, &chunk.parts, Some(c), Some(&self.shadow_cutout), mesh_grass, cam.pos, &planes);
            }
            if c == CASCADES - 1 || self.stream_mask {
                // Keep the outgoing caster while its detailed replacement arrives. Inner
                // cascades need only the BTO, tree and land batches intersecting the handoff.
                pass.set_pipeline(&self.shadow_opaque);
                self.draw_parts(&mut pass, &self.far, Some(c), Some(&self.shadow_cutout), None, cam.pos, &planes);
            }
            for (gr, st) in grass.iter().filter(|_| c <= 1 && draw_grass).filter_map(|gr| Some((gr, gr.stones.as_ref()?))) {
                pass.set_pipeline(&self.shadow_opaque);
                pass.set_bind_group(1, &st.bind, &[]);
                pass.set_vertex_buffer(0, st.vbuf.slice(..));
                pass.set_vertex_buffer(1, st.tbuf.slice(..));
                pass.set_vertex_buffer(2, st.inst.slice(..));
                pass.set_vertex_buffer(3, st.vbuf.slice(..));
                pass.set_index_buffer(st.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed_indirect(&gr.stone_args, 0);
            }
            if let Some(gr) = grass.first().filter(|_| c == 0 && draw_grass) {
                pass.set_pipeline(&self.grass_shadow);
                pass.set_bind_group(1, &gr.empty, &[]);
                pass.set_bind_group(3, &gr.draw, &[]);
                pass.draw_indirect(&gr.args, 0);
            }
        }

        mark(&mut enc, 2);
        {
            fn clear(v: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
                Some(wgpu::RenderPassColorAttachment { view: v, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })
            }
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gbuffer"),
                color_attachments: &[clear(&t.albedo), clear(&t.normal), clear(&t.material), clear(&t.velocity)],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &t.depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.gbuffer);
            pass.set_bind_group(0, &self.globals_bind, &[]);
            let planes = frustum(unjit);
            self.draw_parts(&mut pass, &self.dynamic, None, None, None, cam.pos, &planes);
            self.draw_parts(&mut pass, &self.far, None, None, None, cam.pos, &planes);
            for chunk in self.chunks.values() {
                self.draw_parts(&mut pass, &chunk.parts, None, None, Some((cam.pos, GRASS_FAR)), cam.pos, &planes);
            }
            pass.set_pipeline(&self.terrain);
            for chunk in self.chunks.values() {
                pass.set_bind_group(1, &chunk.land, &[]);
                for p in &chunk.parts {
                    if p.culled(&planes, cam.pos, self.stream_mask) { continue; }
                    if let Some((wbuf, pal)) = &p.land {
                        pass.set_bind_group(2, pal, &[]);
                        pass.set_vertex_buffer(0, p.vbuf.slice(..));
                        pass.set_vertex_buffer(1, wbuf.slice(..));
                        pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..p.count, 0, 0..1);
                    }
                }
            }
            if let Some(gr) = grass.first().filter(|_| draw_grass) {
                pass.set_pipeline(&self.grass_draw);
                pass.set_bind_group(1, &gr.empty, &[]);
                pass.set_bind_group(2, &gr.empty, &[]);
                pass.set_bind_group(3, &gr.draw, &[]);
                pass.draw_indirect(&gr.args, 0);
                for (gr, st) in grass.iter().filter_map(|gr| Some((gr, gr.stones.as_ref()?))) {
                    pass.set_pipeline(&self.gbuffer);
                    pass.set_bind_group(1, &st.bind, &[]);
                    pass.set_vertex_buffer(0, st.vbuf.slice(..));
                    pass.set_vertex_buffer(1, st.tbuf.slice(..));
                    pass.set_vertex_buffer(2, st.inst.slice(..));
                    pass.set_vertex_buffer(3, st.vbuf.slice(..));
                    pass.set_index_buffer(st.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed_indirect(&gr.stone_args, 0);
                }
            }
        }

        mark(&mut enc, 3);
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            let (hw, hh) = t.ao_half;
            pass.set_pipeline(&self.gtao);
            pass.set_bind_group(0, &t.gtao_bg, &[]);
            pass.dispatch_workgroups(hw.div_ceil(8), hh.div_ceil(8), 1);
            pass.set_pipeline(&self.blur);
            pass.set_bind_group(0, &t.blur_bg, &[]);
            pass.dispatch_workgroups(hw.div_ceil(8), hh.div_ceil(8), 1);
        }
        mark(&mut enc, 4);
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.light);
            pass.set_bind_group(0, &t.light_bg, &[]);
            pass.set_bind_group(1, &self.points.bind, &[]);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        }

        mark(&mut enc, 5);
        if debug_bits() & 64 == 0 && (self.far_water.is_some() || self.chunks.values().any(|ch| ch.parts.iter().any(|p| p.water))) {
            enc.copy_texture_to_texture(t.hdr_tex.as_image_copy(), t.hdr_copy_tex.as_image_copy(), wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("water"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &t.hdr, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &t.depth, depth_ops: None, stencil_ops: None }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.water);
            pass.set_bind_group(0, &self.water_g0, &[]);
            pass.set_bind_group(1, &t.water_bg, &[]);
            let far = self.far_water.iter().map(|bg| (bg, &self.far));
            let near = self.chunks.values().map(|ch| (&ch.water, &ch.parts));
            let planes = frustum(unjit);
            for (maps, parts) in far.chain(near) {
                pass.set_bind_group(2, maps, &[]);
                for p in parts.iter().filter(|p| p.water && !p.culled(&planes, cam.pos, self.stream_mask)) {
                    pass.set_vertex_buffer(0, p.vbuf.slice(..));
                    pass.set_vertex_buffer(1, p.inst.slice(..));
                    pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..p.count, 0, 0..p.instances);
                }
            }
        }

        mark(&mut enc, 6);
        self.spells.draw(&mut enc, t);
        mark(&mut enc, 7);
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.taa);
            pass.set_bind_group(0, &t.taa_bg[cur], &[]);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        }

        let full_pass = |enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>, pipe: &wgpu::RenderPipeline, bg: &wgpu::BindGroup| {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bg, &[]);
            pass.draw(0..3, 0..1);
        };
        mark(&mut enc, 8);
        for i in 0..t.bloom_mips.len() {
            full_pass(&mut enc, &t.bloom_mips[i], wgpu::LoadOp::Clear(wgpu::Color::BLACK), &self.down, &t.down_bg[cur][i]);
        }
        for i in (1..t.bloom_mips.len()).rev() {
            full_pass(&mut enc, &t.bloom_mips[i - 1], wgpu::LoadOp::Load, &self.up, &t.up_bg[i]);
        }
        full_pass(&mut enc, target, wgpu::LoadOp::Clear(wgpu::Color::BLACK), &self.tonemap, &t.tone_bg[cur]);
        mark(&mut enc, 9);
        if let Some((p, base)) = prof {
            enc.resolve_query_set(&p.set, base as u32..(base + PROF_MARKS) as u32, &p.resolve, base as u64 * 8);
        }
        self.settle_dynamic(&mut enc);
        self.queue.submit([enc.finish()]);

        let _ = &t.bloom_sizes;
        self.prev_vp.set(unjit);
        self.prev_time.set(g.params[1]);
        self.history.set(true);
        self.frame.set(frame + 1);
    }

    /// Renders one frame offscreen and writes it as a PNG.
    pub fn screenshot(&self, cam: &Camera, w: u32, h: u32, path: &std::path::Path) -> std::io::Result<()> {
        let (w, h) = shot_size().unwrap_or((w, h));
        let rgba = self.capture(cam, w, h);
        if let Some(n) = std::env::var("KILN_BENCH").ok().and_then(|v| v.parse::<u32>().ok()) {
            self.bench(cam, w, h, n);
        }
        if std::env::var("KILN_MOTION").is_ok() {
            self.motion_check(cam, w, h, path)?;
        }
        write_png(path, w, h, &rgba)
    }

    /// TAA in motion (KILN_MOTION=1): converge at the shot's camera, turn and step, render two
    /// frames carrying the history over, and compare with a converged frame at the new camera.
    /// Bad reprojection shows as doubled or smeared edges in `-moving.png`.
    fn motion_check(&self, cam: &Camera, w: u32, h: u32, path: &std::path::Path) -> std::io::Result<()> {
        let moved = Camera { pos: cam.pos + Vec3::new(0.25, 0.0, -0.15), yaw: cam.yaw + 0.03, pitch: cam.pitch + 0.01, fov_y: cam.fov_y };
        self.capture(cam, w, h);
        let moving = self.frames(&moved, w, h, 2);
        self.reset_history();
        let fresh = self.frames(&moved, w, h, 2);
        let still = self.capture(&moved, w, h);
        let d = |x: &[u8]| x.iter().zip(&still).map(|(a, b)| (*a as f64 - *b as f64).abs()).sum::<f64>() / x.len() as f64;
        let (diff, base) = (d(&moving), d(&fresh));
        let stem = path.with_extension("");
        write_png(&stem.with_file_name(format!("{}-moving.png", stem.file_name().unwrap_or_default().to_string_lossy())), w, h, &moving)?;
        write_png(&stem.with_file_name(format!("{}-still.png", stem.file_name().unwrap_or_default().to_string_lossy())), w, h, &still)?;
        println!("kiln: motion check: two frames after a move differ from the converged frame by {diff:.2} of 255 on average ({base:.2} for two frames with no history); {}", if diff < base { "PASS" } else { "FAIL" });
        // Wind: the camera holds still while the grass and leaves sway on. With correct motion
        // vectors, history helps here too.
        self.time.set(Some(10.0));
        self.capture(cam, w, h);
        self.time.set(Some(10.05));
        self.frames(cam, w, h, 1);
        self.time.set(Some(10.1));
        let windy = self.frames(cam, w, h, 1);
        self.reset_history();
        let fresh = self.frames(cam, w, h, 2);
        let still = self.capture(cam, w, h);
        self.time.set(None);
        let d = |x: &[u8]| x.iter().zip(&still).map(|(a, b)| (*a as f64 - *b as f64).abs()).sum::<f64>() / x.len() as f64;
        let (dw, df) = (d(&windy), d(&fresh));
        println!("kiln: wind check: two frames of swaying differ from the converged frame by {dw:.2} of 255 ({df:.2} with no history); {}", if dw < df { "PASS" } else { "FAIL" });
        Ok(())
    }

    pub fn begin_travel_profile(&self) {
        if let Some(p) = &self.prof {
            p.travel.replace(Some(TravelProfile { first: self.frame.get(), stride: 8, frames: [None; PROF_FRAMES] }));
        }
    }

    pub fn finish_travel_profile(&self) {
        let Some(p) = &self.prof else { println!("kiln: travel GPU timestamps unavailable"); return; };
        let Some(profile) = p.travel.take() else { return; };
        let mut samples: Vec<_> = profile.frames.into_iter().zip(p.timings(&self.device, &self.queue))
            .filter_map(|(frame, times)| Some((frame?, times, times.iter().sum::<f64>()))).collect();
        if samples.is_empty() { return; }
        samples.sort_by(|a, b| a.2.total_cmp(&b.2));
        let means = std::array::from_fn(|k| samples.iter().map(|s| s.1[k]).sum::<f64>() / samples.len() as f64);
        let (frame, max_times, max) = samples.last().unwrap();
        let p95 = samples[(samples.len() * 95).div_ceil(100) - 1].2;
        println!("kiln: travel GPU {} samples, every {} frames, mean {:.2} ms, p95 {p95:.2} ms, passes: {}", samples.len(), profile.stride, means.iter().sum::<f64>(), pass_times(&means));
        println!("kiln: travel GPU slowest sampled frame {}: {max:.2} ms, passes: {}", frame + 1, pass_times(max_times));
    }

    /// Renders `n` frames offscreen at w x h and prints the average frame time (KILN_BENCH=n).
    pub fn bench(&self, cam: &Camera, w: u32, h: u32, n: u32) {
        let tex = tex2d(&self.device, "bench", w, h, self.color_format, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let view = tex.create_view(&Default::default());
        let depth = self.depth_view(w, h);
        let start_tick = self.light_tick.get();
        let frame = || {
            self.set_light_tick(self.light_tick.get().wrapping_add(1));
            self.render(&view, &depth, cam, w as f32 / h as f32);
        };
        for _ in 0..10 {
            frame();
        }
        self.device.poll(wgpu::Maintain::Wait);
        let t = std::time::Instant::now();
        for _ in 0..n { frame(); }
        self.device.poll(wgpu::Maintain::Wait);
        let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        println!("kiln: bench {w}x{h}: {ms:.2} ms per frame ({:.0} fps) over {n} frames", 1000.0 / ms);
        // GPU time per pass, from timestamps: immune to other programs loading the CPU.
        if let Some(p) = &self.prof {
            for f in 0..PROF_FRAMES {
                p.slot.set(Some(f));
                frame();
            }
            p.slot.set(None);
            let rows = p.timings(&self.device, &self.queue);
            let means = std::array::from_fn(|k| rows.iter().map(|r| r[k]).sum::<f64>() / rows.len() as f64);
            let mut totals: Vec<_> = rows.iter().map(|r| r.iter().sum::<f64>()).collect();
            totals.sort_by(f64::total_cmp);
            let p95 = totals[(totals.len() * 95).div_ceil(100) - 1];
            println!("kiln: gpu {:.2} ms per frame (p95 {p95:.2}, max {:.2}): {}", means.iter().sum::<f64>(), totals.last().unwrap(), pass_times(&means));
        }
        self.set_light_tick(start_tick);
        if let Some(gr) = self.chunks.values().find_map(|ch| ch.grass.as_ref()) {
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 16, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            let mut e = self.device.create_command_encoder(&Default::default());
            e.copy_buffer_to_buffer(&gr.args, 0, &buf, 0, 16);
            self.queue.submit([e.finish()]);
            buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            self.device.poll(wgpu::Maintain::Wait);
            let v: Vec<u32> = bytemuck::cast_slice(&buf.slice(..).get_mapped_range()).to_vec();
            println!("kiln: dense grass: {} of {} candidate blades drawn", v[1], gr.candidates);
            let buf2 = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 20, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            let mut e = self.device.create_command_encoder(&Default::default());
            e.copy_buffer_to_buffer(&gr.stone_args, 0, &buf2, 0, 20);
            self.queue.submit([e.finish()]);
            buf2.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            self.device.poll(wgpu::Maintain::Wait);
            let v2: Vec<u32> = bytemuck::cast_slice(&buf2.slice(..).get_mapped_range()).to_vec();
            println!("kiln: loose stones: {} drawn ({} indices each), mesh {}", v2[1], v2[0], gr.stones.is_some());
        }
    }

    /// Renders offscreen and returns RGBA bytes. Several frames of the same pose are rendered
    /// first so temporal AA and the noisy passes converge, as they would on screen.
    pub fn capture(&self, cam: &Camera, w: u32, h: u32) -> Vec<u8> {
        self.reset_history();
        // A capture is a still: characters hold their pose, so their motion starts at zero.
        let mut enc = self.device.create_command_encoder(&Default::default());
        for p in &self.dynamic {
            p.updated.set(false);
            p.synced.set(false);
        }
        self.settle_dynamic(&mut enc);
        self.queue.submit([enc.finish()]);
        self.frames(cam, w, h, CAPTURE_FRAMES)
    }

    /// Renders `n` frames offscreen, continuing the TAA history, and reads back the last.
    pub(crate) fn frames(&self, cam: &Camera, w: u32, h: u32, n: u32) -> Vec<u8> {
        let tex = tex2d(&self.device, "shot", w, h, self.color_format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let view = tex.create_view(&Default::default());
        let depth = self.depth_view(w, h);
        let frozen = self.time.get();
        if frozen.is_none() {
            self.time.set(Some(10.0));
        }
        for _ in 0..n {
            self.render(&view, &depth, cam, w as f32 / h as f32);
        }
        self.time.set(frozen);
        let bpr = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("readback"), size: (bpr * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(h) } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::Maintain::Wait);
        let data = buf.slice(..).get_mapped_range();
        let bgra = matches!(self.color_format, wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Bgra8Unorm);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h {
            let r = &data[(row * bpr) as usize..(row * bpr + w * 4) as usize];
            for px in r.chunks_exact(4) {
                if bgra {
                    rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                } else {
                    rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
        }
        drop(data);
        buf.unmap();
        rgba
    }
}

// Affine transforms have a fixed last row. Static scenery uses two of its
// previous-matrix padding lanes for the source cell, leaving dynamic uploads unchanged.
fn scenery_instance(m: Mat4, owner: (i32, i32)) -> [f32; 32] {
    let mut data = instance(m, m);
    data[19] = owner.0 as f32;
    data[23] = owner.1 as f32;
    data
}

fn instance(cur: Mat4, prev: Mat4) -> [f32; 32] {
    let mut a = [0f32; 32];
    a[..16].copy_from_slice(&cur.to_cols_array());
    a[16..].copy_from_slice(&prev.to_cols_array());
    a
}

impl Atmos {
    fn new(d: &wgpu::Device, queue: &wgpu::Queue, globals: &wgpu::Buffer, lin: &wgpu::Sampler) -> Atmos {
        use wgpu::TextureUsages as U;
        let st = U::STORAGE_BINDING | U::TEXTURE_BINDING;
        let m = shader(d, "atmosphere", include_str!("gpu/atmos.wgsl"));
        let view = |t: wgpu::Texture| t.create_view(&Default::default());
        let trans = view(tex2d(d, "transmittance", 256, 64, HDR, st));
        let ms = view(tex2d(d, "multiscatter", 32, 32, HDR, st));
        let sky = view(tex2d(d, "sky view", 192, 108, HDR, st));
        let ap = view(texture(d, "aerial perspective", (32, 32, 32), wgpu::TextureDimension::D3, HDR, st, 1));
        let sh = d.create_buffer(&wgpu::BufferDescriptor { label: Some("sky sh"), size: 9 * 16, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
        let samp = || wgpu::BindingResource::Sampler(lin);
        let g = || globals.as_entire_binding();

        // Transmittance and multiple scattering depend only on the planet: once.
        let tp = compute(d, &m, "transmittance");
        let mp = compute(d, &m, "multiscatter");
        let t_bg0 = bind(d, &tp.get_bind_group_layout(0), &[]);
        let t_bg = bind(d, &tp.get_bind_group_layout(1), &[(0, tv(&trans))]);
        let m_bg0 = bind(d, &mp.get_bind_group_layout(0), &[(1, samp()), (2, tv(&trans))]);
        let m_bg1 = bind(d, &mp.get_bind_group_layout(1), &[(0, tv(&ms))]);
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&tp);
            pass.set_bind_group(0, &t_bg0, &[]);
            pass.set_bind_group(1, &t_bg, &[]);
            pass.dispatch_workgroups(256 / 8, 64 / 8, 1);
        }
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&mp);
            pass.set_bind_group(0, &m_bg0, &[]);
            pass.set_bind_group(1, &m_bg1, &[]);
            pass.dispatch_workgroups(32 / 8, 32 / 8, 1);
        }

        queue.submit([enc.finish()]);

        let skyview = compute(d, &m, "skyview");
        let aerial = compute(d, &m, "aerial");
        let sky_sh = compute(d, &m, "sky_sh");
        let skyview_bg = [
            bind(d, &skyview.get_bind_group_layout(0), &[(0, g()), (1, samp()), (2, tv(&trans)), (3, tv(&ms))]),
            bind(d, &skyview.get_bind_group_layout(1), &[(0, tv(&sky))]),
        ];
        let aerial_bg = [
            bind(d, &aerial.get_bind_group_layout(0), &[(0, g()), (1, samp()), (2, tv(&trans)), (3, tv(&ms))]),
            bind(d, &aerial.get_bind_group_layout(1), &[(1, tv(&ap))]),
        ];
        let sh_bg = [
            bind(d, &sky_sh.get_bind_group_layout(0), &[(0, g()), (1, samp()), (2, tv(&trans)), (4, tv(&sky))]),
            bind(d, &sky_sh.get_bind_group_layout(1), &[(2, sh.as_entire_binding())]),
        ];
        Atmos { trans, sky, ap, sh, skyview, aerial, sky_sh, skyview_bg, aerial_bg, sh_bg }
    }

    fn frame(&self, enc: &mut wgpu::CommandEncoder) {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&self.skyview);
        pass.set_bind_group(0, &self.skyview_bg[0], &[]);
        pass.set_bind_group(1, &self.skyview_bg[1], &[]);
        pass.dispatch_workgroups(192 / 8, 108usize.div_ceil(8) as u32, 1);
        pass.set_pipeline(&self.aerial);
        pass.set_bind_group(0, &self.aerial_bg[0], &[]);
        pass.set_bind_group(1, &self.aerial_bg[1], &[]);
        pass.dispatch_workgroups(8, 8, 8);
        pass.set_pipeline(&self.sky_sh);
        pass.set_bind_group(0, &self.sh_bg[0], &[]);
        pass.set_bind_group(1, &self.sh_bg[1], &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
}

/// KILN_DEBUG: comma-separated flipg, nonormal, noshadow, ao, normals, nobloom, nowater, flow, noorm, nodetail,
/// grass, nograss, grasscull, nosnow, noclouds, nocanopy, canopyall, nofarblades.
fn debug_bits() -> u32 {
    let v = std::env::var("KILN_DEBUG").unwrap_or_default();
    ["flipg", "nonormal", "noshadow", "ao", "normals", "nobloom", "nowater", "flow", "noorm", "nodetail", "grass", "nograss", "grasscull", "nosnow", "noclouds", "nocanopy", "canopyall", "nofarblades"].iter().enumerate().filter(|(_, k)| v.split(',').any(|s| s.trim() == **k)).map(|(i, _)| 1u32 << i).sum()
}

/// KILN_SHOT_SIZE=WxH overrides the screenshot size (for 4K checks).
fn shot_size() -> Option<(u32, u32)> {
    let v = std::env::var("KILN_SHOT_SIZE").ok()?;
    let (a, b) = v.split_once('x')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

pub fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().map_err(std::io::Error::other)?.write_image_data(rgba).map_err(std::io::Error::other)?;
    Ok(())
}

/// Tiles equal-size RGBA frames into a grid, left to right, top to bottom.
pub fn tile(frames: &[Vec<u8>], w: u32, h: u32, cols: u32) -> (Vec<u8>, u32, u32) {
    let rows = (frames.len() as u32).div_ceil(cols);
    let (tw, th) = (w * cols, h * rows);
    let mut out = vec![0u8; (tw * th * 4) as usize];
    for (i, f) in frames.iter().enumerate() {
        let (cx, cy) = (i as u32 % cols, i as u32 / cols);
        for y in 0..h {
            let src = &f[(y * w * 4) as usize..((y + 1) * w * 4) as usize];
            let dst = (((cy * h + y) * tw + cx * w) * 4) as usize;
            out[dst..dst + (w * 4) as usize].copy_from_slice(src);
        }
    }
    (out, tw, th)
}

// SAFETY: repr(C), only f32/u32 arrays, no padding.
unsafe impl bytemuck::Zeroable for Globals {}
unsafe impl bytemuck::Pod for Globals {}
unsafe impl bytemuck::Zeroable for MatU {}
unsafe impl bytemuck::Pod for MatU {}
