//! World-space clusters for a resident interior. The lists depend only on the authored
//! light bounds, so camera motion and changes of screen resolution require no rebuild.
use super::*;
use crate::world::PlacedLight;
use kiln_formats::esm::lights::{FLICKER, FLICKER_SLOW, NEGATIVE, PULSE, PULSE_SLOW, SHADOW_OMNI};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Grid {
    origin_step: [f32; 4],
    dims: [u32; 4],
}

impl Grid {
    fn build(lights: &[PlacedLight]) -> (Self, Vec<u32>) {
        // Movement can displace all three coordinates. Expand the sphere enough that
        // a flickering light can never fall outside its precomputed cluster list.
        let reach = |l: &PlacedLight| l.radius + l.movement_amplitude.abs() * 3_f32.sqrt();
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for l in lights {
            lo = lo.min(l.pos - reach(l));
            hi = hi.max(l.pos + reach(l));
        }
        if lights.is_empty() { lo = Vec3::ZERO; hi = lo; }
        // Four-metre cells in ordinary rooms. Coarsen the grid for large interiors.
        let step = ((hi - lo).max_element() / 32.).max(4.);
        let dims = ((hi - lo) / step).ceil().as_uvec3().max(glam::UVec3::ONE);
        let grid = Self { origin_step: lo.extend(step).to_array(), dims: [dims.x, dims.y, dims.z, 0] };
        let cells = (dims.x * dims.y * dims.z) as usize;
        // Start offsets followed by a final sentinel and the packed indices. No fixed
        // per-cluster light limit or atomics, even where every sphere overlaps.
        let mut indices = vec![0; cells + 1];
        let mut cell = 0;
        for z in 0..dims.z {
            for y in 0..dims.y {
                for x in 0..dims.x {
                    let min = lo + Vec3::new(x as f32, y as f32, z as f32) * step;
                    indices[cell] = indices.len() as u32;
                    for (i, l) in lights.iter().enumerate() {
                        if l.pos.distance_squared(l.pos.clamp(min, min + step)) <= reach(l).powi(2) {
                            indices.push(i as u32);
                        }
                    }
                    cell += 1;
                }
            }
        }
        indices[cells] = indices.len() as u32;
        (grid, indices)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Sample {
    position_radius: [f32; 4],
    intensity_slot: [f32; 4],
    clip_bias: [f32; 4],
}

fn linear(byte: u8) -> f32 {
    let s = f32::from(byte) / 255.;
    if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

fn hash(seed: u32, k: u64) -> f32 {
    let mut h = seed ^ (k as u32).wrapping_mul(0x9e3779b9) ^ (k >> 32) as u32;
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    ((h ^ (h >> 16)) >> 8) as f32 / 8_388_608. - 1.
}

fn animation(l: &PlacedLight, tick: u64) -> (Vec3, f32) {
    if l.flags & (FLICKER | FLICKER_SLOW | PULSE | PULSE_SLOW) == 0 { return (l.pos, 1.); }
    let slow = if l.flags & (FLICKER_SLOW | PULSE_SLOW) != 0 { 2. } else { 1. };
    let period = (l.period.max(1. / 60.) as f64) * 60. * slow;
    let pulse = l.flags & (PULSE | PULSE_SLOW) != 0;
    let wave = |channel: u32| {
        let seed = l.form ^ channel.wrapping_mul(0x85ebca6b);
        let phase = tick as f64 / period + f64::from(hash(seed, 0) * 0.5 + 0.5);
        let f = phase.fract() as f32;
        if pulse { return (std::f32::consts::TAU * f).sin(); }
        let k = phase as u64;
        let a = hash(seed, k);
        a + (hash(seed, k.wrapping_add(1)) - a) * (f * f * (3. - 2. * f))
    };
    let pos = l.pos + l.movement_amplitude * Vec3::new(wave(1), wave(2), wave(3));
    (pos, (1. + l.intensity_amplitude * wave(0)).max(0.))
}

pub(super) struct PointLights {
    lights: Vec<PlacedLight>,
    slots: Vec<Option<usize>>,
    samples: wgpu::Buffer,
    pub(super) bind: wgpu::BindGroup,
}

impl PointLights {
    pub(super) fn len(&self) -> usize { self.lights.len() }

    pub(super) fn new(d: &wgpu::Device, layout: &wgpu::BindGroupLayout, maps: &mut PointShadows, lights: &[PlacedLight]) -> Self {
        let mut lights = lights.to_vec();
        lights.sort_by_key(|l| l.form);
        let mut casters: Vec<_> = lights.iter().enumerate().filter(|(_, l)| l.flags & (NEGATIVE | SHADOW_OMNI) == SHADOW_OMNI).collect();
        let strength = |l: &PlacedLight| {
            Vec3::from(l.color.map(linear)).dot(Vec3::new(0.2126, 0.7152, 0.0722)) * l.fade * l.radius.powi(2)
        };
        casters.sort_by(|(_, a), (_, b)| strength(b).total_cmp(&strength(a)).then_with(|| a.form.cmp(&b.form)));
        maps.resize(d, casters.len());
        let mut slots = vec![None; lights.len()];
        for (slot, (i, _)) in casters.into_iter().take(maps.capacity()).enumerate() { slots[i] = Some(slot); }
        let (grid, indices) = Grid::build(&lights);
        let buffer = |label, contents, usage| d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage });
        use wgpu::BufferUsages as U;
        let shape = buffer("interior cluster grid", bytemuck::bytes_of(&grid), U::UNIFORM);
        let list = buffer("interior cluster lists", bytemuck::cast_slice(&indices), U::STORAGE);
        let samples = d.create_buffer(&wgpu::BufferDescriptor { label: Some("placed lights"), size: (lights.len().max(1) * size_of::<Sample>()) as u64,
            usage: U::STORAGE | U::COPY_DST, mapped_at_creation: false });
        let bind = bind(d, layout, &[(0, shape.as_entire_binding()), (1, list.as_entire_binding()), (2, samples.as_entire_binding()),
            (3, wgpu::BindingResource::TextureView(&maps.view))]);
        Self { lights, slots, samples, bind }
    }

    pub(super) fn update(&self, queue: &wgpu::Queue, tick: u64) -> Vec<ShadowEmitter> {
        let mut emitters = Vec::new();
        let samples: Vec<_> = self.lights.iter().zip(&self.slots).map(|(l, &slot)| {
            let (pos, flicker) = animation(l, tick);
            let emitter = ShadowEmitter { pos, radius: l.radius, near_clip: l.near_clip, shadow_bias: l.shadow_bias };
            if let Some(i) = slot {
                if emitters.len() <= i { emitters.resize(i + 1, emitter); }
                emitters[i] = emitter;
            }
            // Skyrim supplies range and fade rather than candela. A diffuse white
            // receiver a quarter-radius away gets unit radiance at unit fade.
            let sign = if l.flags & NEGATIVE != 0 { -1. } else { 1. };
            let intensity = Vec3::from(l.color.map(linear)) * (std::f32::consts::PI / 16. * l.radius.powi(2) * l.fade * flicker * sign);
            Sample { position_radius: pos.extend(l.radius).to_array(), intensity_slot: intensity.extend(slot.map_or(-1., |s| s as f32)).to_array(),
                clip_bias: [l.near_clip, l.shadow_bias, 0., 0.] }
        }).collect();
        if !samples.is_empty() { queue.write_buffer(&self.samples, 0, bytemuck::cast_slice(&samples)); }
        emitters
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulse_tracks_the_fixed_tick_and_reference_seed() {
        let light = PlacedLight { form: 122, flags: PULSE, pos: Vec3::ONE, period: 1., intensity_amplitude: 0.4,
            movement_amplitude: 0.1, ..Default::default() };
        assert_eq!(animation(&light, 7), animation(&light, 67));
        let slow = PlacedLight { flags: PULSE_SLOW, ..light };
        assert_eq!(animation(&light, 7), animation(&slow, 14));
        let flicker = PlacedLight { flags: FLICKER, ..light };
        let other = PlacedLight { form: 123, ..flicker };
        assert_ne!(animation(&flicker, 7), animation(&other, 7));
        for tick in 0..600 {
            let (p, gain) = animation(&flicker, tick);
            assert!((0.6..=1.4).contains(&gain));
            assert!((p-light.pos).abs().max_element() <= 0.100001);
        }
    }

    #[test]
    fn dense_cluster_keeps_every_light_and_its_flicker_bounds() {
        let light = PlacedLight { pos: Vec3::new(-9., 1., 12.), radius: 8., movement_amplitude: 0.5, ..Default::default() };
        let lights = vec![light; 75];
        let (grid, list) = Grid::build(&lights);
        let [nx, ny, _, _] = grid.dims;
        let origin = Vec3::from_slice(&grid.origin_step);
        for p in [light.pos, light.pos - Vec3::X * 8.49, light.pos + Vec3::Y * 8.49] {
            let cell = ((p - origin) / grid.origin_step[3]).floor().as_uvec3();
            let i = (cell.x + nx * (cell.y + ny * cell.z)) as usize;
            assert!(list[list[i] as usize..list[i+1] as usize].iter().copied().eq(0..75));
        }
    }
}
