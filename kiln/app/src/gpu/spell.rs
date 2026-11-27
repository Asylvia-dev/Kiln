//! Presentation of fixed-tick spell events in render-space metres. No effect here changes flight or damage.
use super::*;
use kiln_core::magic::{Effect, Kind};
use kiln_formats::{bsa::Archives, esm::MergedIndex, magic::MagicRecords};

mod art;
#[cfg(test)]
mod tests;
pub const IMPACT_LIFETIME: f32 = 0.46;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Art { Cast(u32), Projectile(u32), Hit(u32), Explosion(u32) }

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    center_size: [f32; 4],
    color_power: [f32; 4],
    axis_phase: [f32; 4],
}

impl Instance {
    fn new(p: Vec3, size: f32, color: Vec3, power: f32, axis: Vec3, phase: f32) -> Self {
        Self { center_size: p.extend(size).to_array(), color_power: color.extend(power).to_array(),
            axis_phase: axis.normalize_or_zero().extend(phase).to_array() }
    }
}

fn hue(kind: Kind) -> Vec3 {
    match kind {
        Kind::Fire => Vec3::new(1.0, 0.18, 0.025),
        Kind::Frost => Vec3::new(0.15, 0.70, 1.0),
        Kind::Shock => Vec3::new(0.52, 0.26, 1.0),
    }
}

// Integer hash keeps cosmetic samples stable across repeated renders and cameras.
fn random(seed: u32, index: u32) -> f32 {
    let mut x = seed.wrapping_add(index.wrapping_mul(0x9e3779b9));
    x = (x ^ (x >> 16)).wrapping_mul(0x21f0aaad);
    ((x ^ (x >> 15)) >> 8) as f32 / 16777216.0
}

#[derive(Default)]
pub struct SpellFrame {
    sprites: Vec<Instance>,
    models: Vec<(Art, Instance)>,
    lights: Vec<Instance>,
}

impl SpellFrame {
    pub fn charge(&mut self, palm: Vec3, aim: Vec3, fraction: f32, effects: &[Effect], seed: u32) {
        let strength = fraction.clamp(0.0, 1.0);
        let r = 0.035 + 0.065 * strength;
        let axis = aim.try_normalize().unwrap_or(Vec3::Y);
        let center = palm + axis * r * 0.55;
        for (i, effect) in effects.iter().enumerate() {
            let phase = random(seed, i as u32);
            let color = hue(effect.kind);
            let power = (0.3 + strength) / effects.len() as f32;
            self.models.push((Art::Cast(effect.id), Instance::new(center, r * 1.5, color, 3.2 * power, axis, phase)));
            self.sprites.push(Instance::new(center, r, color, 1.8 * power, axis, phase));
            let side = axis.any_orthonormal_vector();
            for j in 0..4 {
                let angle = (phase + strength * 0.8 + j as f32 * 0.25) * std::f32::consts::TAU;
                // Energy gathers around the fingers before it reaches the palm.
                // The near half of the spiral remains visible from behind the glove.
                let ring = side * angle.cos() + axis.cross(side) * angle.sin();
                let pos = palm + r * (ring * 1.20 + axis * (0.82 * angle.sin() - 0.12));
                self.sprites.push(Instance::new(pos, r * 0.26, color, 2.8 * power, axis, phase));
            }
            self.lights.push(Instance::new(center, 0.42 + strength * 0.45, color, 3.0 * power, axis, phase));
        }
    }

    pub fn flight(&mut self, previous: Vec3, current: Vec3, alpha: f32, radius: f32, projectile: u32, effects: &[Effect], seed: u32) {
        let center = previous.lerp(current, alpha.clamp(0.0, 1.0));
        let direction = (current - previous).try_normalize().unwrap_or(-Vec3::Z);
        let r = radius.max(0.035);
        let color = effects.first().map_or(Vec3::ONE, |e| hue(e.kind));
        self.models.push((Art::Projectile(projectile), Instance::new(center, r, color, 3.6, direction, random(seed, 0))));
        self.sprites.push(Instance::new(center, r * 0.86, color, 3.4, direction, random(seed, 1)));
        for (i, effect) in effects.iter().enumerate() {
            let color = hue(effect.kind);
            for j in 0..5 {
                let u = (j as f32 + random(seed, j + i as u32 * 5)) / 5.0;
                let side = direction.any_orthonormal_vector();
                let offset = side * (random(seed, j + 16) - 0.5) + direction.cross(side) * (random(seed, j + 24) - 0.5);
                let p = center - direction * (r * (1.0 + 4.8 * u)) + offset * r * u;
                self.sprites.push(Instance::new(p, r * (0.5 - 0.35 * u), color, 1.8 * (1.0 - u), direction, u));
            }
        }
        self.lights.push(Instance::new(center, 1.45, color, 3.0, direction, 0.0));
    }

    pub fn impact(&mut self, point: Vec3, incoming: Vec3, age_seconds: f32, effects: &[Effect], seed: u32) {
        let age = age_seconds.max(0.0) / IMPACT_LIFETIME;
        if age >= 1.0 { return; }
        let axis = -incoming.try_normalize().unwrap_or(-Vec3::Y);
        let fade = (1.0 - age).powi(2);
        for (i, effect) in effects.iter().enumerate() {
            let color = hue(effect.kind);
            let phase = random(seed, i as u32);
            let reach = (0.34 + effect.radius * 0.20).min(2.2);
            let r = reach * (0.23 + age.sqrt() * 0.68);
            let model = Instance::new(point, r, color, 3.4 * fade, axis, phase);
            self.models.push((Art::Hit(effect.id), model));
            self.models.push((Art::Explosion(effect.id), model));
            self.sprites.push(Instance::new(point + axis * 0.025, r * 0.8, color, 2.8 * fade, axis, phase));
            for j in 0..12 {
                let k = 3 * (j + i as u32 * 12);
                let v = Vec3::new(random(seed, k), random(seed, k + 1), random(seed, k + 2)) * 2.0 - Vec3::ONE;
                let outward = (v + axis * 0.52).normalize_or_zero();
                let p = point + outward * reach * age.sqrt() * (0.4 + random(seed, k + 100)) + Vec3::Y * (0.10 * age - 0.18 * age * age);
                self.sprites.push(Instance::new(p, 0.024 + 0.1 * (1.0 - age) * random(seed, k + 200), color, 3.8 * fade, outward, phase));
            }
            self.lights.push(Instance::new(point + axis * 0.16, 1.6 + reach, color, 7.0 * fade / effects.len() as f32, axis, phase));
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ModelVertex { position: [f32; 3], uv: [f32; 2], color: [f32; 4], billboard: [f32; 3], fixed_axis: [f32; 3] }

struct Part { vertices: wgpu::Buffer, indices: wgpu::Buffer, count: u32, texture: wgpu::BindGroup }
struct Batch {
    buffer: wgpu::Buffer,
    lights: u32,
    sprites: u32,
    models: Vec<(Art, u32)>,
}

pub(super) struct Renderer {
    sprite: wgpu::RenderPipeline,
    light: wgpu::RenderPipeline,
    model: wgpu::RenderPipeline,
    model_globals: wgpu::BindGroup,
    art: HashMap<Art, Vec<Part>>,
    batch: RefCell<Batch>,
}

impl Renderer {
    pub(super) fn new(d: &wgpu::Device, globals: &wgpu::Buffer) -> Self {
        let shader = shader(d, "spell", include_str!("spell.wgsl"));
        let attr = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
        let mesh = wgpu::vertex_attr_array![3 => Float32x3, 4 => Float32x2, 5 => Float32x4, 6 => Float32x3, 7 => Float32x3];
        let ins = wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Instance>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &attr };
        let vert = wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<ModelVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &mesh };
        let build = |vs, fs, buffers: &[wgpu::VertexBufferLayout], depth_compare| {
            let additive = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs), layout: None, vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), compilation_options: Default::default(), buffers },
                primitive: Default::default(), multisample: Default::default(), multiview: None, cache: None,
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: false, depth_compare, stencil: Default::default(), bias: Default::default() }),
                fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some(fs), compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: HDR, blend: Some(wgpu::BlendState { color: additive, alpha: wgpu::BlendComponent::REPLACE }),
                        write_mask: wgpu::ColorWrites::COLOR })] }),
            })
        };
        let sprite = build("vs_sprite", "fs_sprite", std::slice::from_ref(&ins), wgpu::CompareFunction::GreaterEqual);
        let light = build("vs_light", "fs_light", std::slice::from_ref(&ins), wgpu::CompareFunction::Always);
        let model = build("vs_model", "fs_model", &[ins, vert], wgpu::CompareFunction::GreaterEqual);
        let model_globals = bind_one(d, &model.get_bind_group_layout(0), globals.as_entire_binding());
        Self { sprite, light, model, model_globals, art: HashMap::new(),
            batch: RefCell::new(Batch { buffer: Self::buffer(d, 64), lights: 0, sprites: 0, models: Vec::new() }) }
    }

    fn buffer(d: &wgpu::Device, count: usize) -> wgpu::Buffer {
        d.create_buffer(&wgpu::BufferDescriptor { label: Some("spell instances"), size: (count * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    }

    pub(super) fn targets(&self, d: &wgpu::Device, g: &wgpu::Buffer, depth: &wgpu::TextureView, albedo: &wgpu::TextureView, normal: &wgpu::TextureView) -> wgpu::BindGroup {
        bind(d, &self.light.get_bind_group_layout(0), &[(0, g.as_entire_binding()), (1, tv(depth)), (2, tv(albedo)), (3, tv(normal))])
    }

    pub(super) fn sprite_targets(&self, d: &wgpu::Device, g: &wgpu::Buffer, depth: &wgpu::TextureView) -> wgpu::BindGroup {
        bind(d, &self.sprite.get_bind_group_layout(0), &[(0, g.as_entire_binding()), (1, tv(depth))])
    }

    pub(super) fn draw(&self, encoder: &mut wgpu::CommandEncoder, t: &Targets) {
        let batch = self.batch.borrow();
        if batch.lights + batch.sprites == 0 && batch.models.is_empty() { return; }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("world spell light and emissive art"), color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &t.hdr, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &t.depth, depth_ops: None, stencil_ops: None }), timestamp_writes: None, occlusion_query_set: None,
        });
        pass.set_vertex_buffer(0, batch.buffer.slice(..));
        pass.set_pipeline(&self.light);
        pass.set_bind_group(0, &t.spell_light_bg, &[]);
        pass.draw(0..6, 0..batch.lights);
        pass.set_pipeline(&self.sprite);
        pass.set_bind_group(0, &t.spell_sprite_bg, &[]);
        pass.draw(0..6, batch.lights..batch.lights + batch.sprites);
        pass.set_pipeline(&self.model);
        pass.set_bind_group(0, &self.model_globals, &[]);
        for &(key, index) in &batch.models {
            for part in &self.art[&key] {
                pass.set_bind_group(1, &part.texture, &[]);
                pass.set_vertex_buffer(1, part.vertices.slice(..));
                pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..part.count, 0, index..index + 1);
            }
        }
    }
}

impl Gpu {
    pub fn load_spell_art(&mut self, index: &MergedIndex, archives: &Archives, records: &MagicRecords, effects: &[Effect], projectile: u32) -> Result<(), Box<dyn std::error::Error>> {
        art::load(self, index, archives, records, effects, projectile)
    }

    pub fn set_spell_frame(&self, frame: &SpellFrame) {
        let mut batch = self.spells.batch.borrow_mut();
        batch.models.clear();
        batch.lights = frame.lights.len() as u32;
        batch.sprites = frame.sprites.len() as u32;
        let mut instances = Vec::with_capacity(frame.lights.len() + frame.sprites.len() + frame.models.len());
        instances.extend_from_slice(&frame.lights);
        instances.extend_from_slice(&frame.sprites);
        for &(key, model) in &frame.models {
            if self.spells.art.get(&key).is_some_and(|p| !p.is_empty()) {
                batch.models.push((key, instances.len() as u32));
                instances.push(model);
            }
        }
        if instances.is_empty() { return; }
        let bytes = bytemuck::cast_slice(&instances);
        if bytes.len() as u64 > batch.buffer.size() { batch.buffer = Renderer::buffer(&self.device, instances.len().next_power_of_two()); }
        self.queue.write_buffer(&batch.buffer, 0, bytes);
    }
}
