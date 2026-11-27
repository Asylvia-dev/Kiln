//! Six perspective depth faces per selected indoor emitter. Static casters survive across
//! frames. Moving bodies overlay a fresh copy, so a previous pose never remains in the map.
use super::*;

const SIDE: u32 = 512;
// The 4K sweep covers all three eligible Trader lights and both inn lights.
const MAX_CUBES: usize = 3;
const FACES: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ShadowEmitter {
    pub(super) pos: Vec3,
    pub(super) radius: f32,
    pub(super) near_clip: f32,
    pub(super) shadow_bias: f32,
}

impl ShadowEmitter {
    fn matrices(self) -> [Mat4; FACES] {
        // The same face axes and forward-Z depth transform are used in point_shadows.wgsl.
        let near = self.near_clip.max(0.002).min(self.radius * 0.99);
        let proj = Mat4::perspective_lh(std::f32::consts::FRAC_PI_2, 1.0, near, self.radius);
        [
            (Vec3::X, Vec3::Y), (Vec3::NEG_X, Vec3::Y),
            (Vec3::Y, Vec3::NEG_Z), (Vec3::NEG_Y, Vec3::Z),
            (Vec3::Z, Vec3::Y), (Vec3::NEG_Z, Vec3::Y),
        ].map(|(forward, up)| proj * Mat4::look_to_lh(self.pos, forward, up))
    }
}

struct Faces {
    depth: wgpu::Texture,
    layers: Vec<wgpu::TextureView>,
}

impl Faces {
    fn new(d: &wgpu::Device, label: &str, cubes: usize, usage: wgpu::TextureUsages) -> Self {
        // A dry exterior needs a valid sampled binding, but no room-sized allocation.
        let side = if cubes == 0 { 1 } else { SIDE };
        let layers = (cubes * FACES).max(1) as u32;
        let depth = texture(d, label, (side, side, layers), wgpu::TextureDimension::D2, DEPTH,
            usage | wgpu::TextureUsages::RENDER_ATTACHMENT, 1);
        let layers = (0..layers).map(|layer| depth.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2),
            base_array_layer: layer,
            array_layer_count: Some(1),
            ..Default::default()
        })).collect();
        Self { depth, layers }
    }
}

pub(super) struct PointShadows {
    limit: usize,
    // A movement of the emitter, a pickup or a cell change invalidates the static map.
    cached: Vec<Cell<Option<ShadowEmitter>>>,
    had_actors: Cell<bool>,
    fixed: Faces,
    combined: Faces,
    pub(super) view: wgpu::TextureView,
    matrices: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

impl PointShadows {
    pub(super) fn new(d: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> Self {
        let limit = std::env::var("KILN_POINT_SHADOWS").ok().and_then(|v| v.parse().ok())
            .unwrap_or(MAX_CUBES).min(MAX_CUBES);
        let matrices = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("point shadow face matrices"),
            size: (256 * FACES * limit.max(1)) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = bind(d, layout, &[(0, wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &matrices, offset: 0, size: std::num::NonZeroU64::new(64),
        }))]);
        let (fixed, combined, view) = Self::targets(d, 0);
        Self { limit, matrices, bind, fixed, combined, view, cached: Vec::new(), had_actors: Cell::new(false) }
    }

    fn targets(d: &wgpu::Device, count: usize) -> (Faces, Faces, wgpu::TextureView) {
        use wgpu::TextureUsages as U;
        let fixed = Faces::new(d, "point shadow static casters", count, U::COPY_SRC);
        let combined = Faces::new(d, "point shadows", count, U::TEXTURE_BINDING | U::COPY_DST);
        let view = combined.depth.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default()
        });
        (fixed, combined, view)
    }

    pub(super) fn capacity(&self) -> usize { self.cached.len() }

    pub(super) fn resize(&mut self, d: &wgpu::Device, eligible: usize) {
        let count = eligible.min(self.limit);
        if self.capacity() != count {
            (self.fixed, self.combined, self.view) = Self::targets(d, count);
            self.cached = vec![Cell::new(None); count];
            self.had_actors.set(false);
        } else {
            self.invalidate();
        }
    }

    pub(super) fn invalidate(&self) {
        for cached in &self.cached { cached.set(None); }
    }
}

impl Gpu {
    pub(super) fn draw_point_shadows(&self, enc: &mut wgpu::CommandEncoder, emitters: &[ShadowEmitter]) {
        let maps = &self.point_shadows;
        assert!(emitters.len() <= maps.capacity());
        // An unused slot may still contain an actor that has since left the scene.
        for cached in &maps.cached[emitters.len()..] { cached.set(None); }
        let actors = self.dynamic.iter().any(|part| part.visible.get() && part.instances != 0);
        let had_actors = maps.had_actors.replace(actors);
        for (index, &light) in emitters.iter().enumerate() {
            let dirty = maps.cached[index].replace(Some(light)) != Some(light);
            if !(dirty || actors || had_actors) { continue; }
            let matrices = light.matrices();
            let base = index * FACES;
            if dirty {
                let mut packed = [0u8; FACES * 256];
                for (face, m) in matrices.iter().enumerate() {
                    packed[face * 256..face * 256 + 64].copy_from_slice(bytemuck::cast_slice(&m.to_cols_array()));
                }
                self.queue.write_buffer(&maps.matrices, (base * 256) as u64, &packed);
                for (face, matrix) in matrices.iter().enumerate() {
                    let mut pass = self.point_face(enc, &maps.fixed, base + face, wgpu::LoadOp::Clear(1.0));
                    let planes = frustum(*matrix);
                    for chunk in self.chunks.values() {
                        pass.set_pipeline(&self.shadow_opaque);
                        self.draw_parts(&mut pass, &chunk.parts, Some(0), Some(&self.shadow_cutout), None, light.pos, &planes);
                    }
                }
            }
            let origin = wgpu::Origin3d { x: 0, y: 0, z: base as u32 };
            enc.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo { origin, ..maps.fixed.depth.as_image_copy() },
                wgpu::TexelCopyTextureInfo { origin, ..maps.combined.depth.as_image_copy() },
                wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: FACES as u32 },
            );
            if actors {
                for (face, matrix) in matrices.iter().enumerate() {
                    let mut pass = self.point_face(enc, &maps.combined, base + face, wgpu::LoadOp::Load);
                    pass.set_pipeline(&self.shadow_opaque);
                    self.draw_parts(&mut pass, &self.dynamic, Some(0), Some(&self.shadow_cutout), None, light.pos, &frustum(*matrix));
                }
            }
        }
    }

    fn point_face<'a>(&'a self, enc: &'a mut wgpu::CommandEncoder, faces: &'a Faces, layer: usize, load: wgpu::LoadOp<f32>) -> wgpu::RenderPass<'a> {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("point shadow face"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &faces.layers[layer], depth_ops: Some(wgpu::Operations { load, store: wgpu::StoreOp::Store }), stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.globals_bind, &[]);
        pass.set_bind_group(2, &self.point_shadows.bind, &[(layer * 256) as u32]);
        pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_six_faces_match_the_sampler_away_from_the_face_centres() {
        let light = ShadowEmitter { pos: Vec3::new(4.0, -1.0, 9.0), radius: 8.0, near_clip: 0.32, shadow_bias: 50.0 };
        // By the cube sampler's face convention each world offset lands at UV (0.65,
        // 0.70), two metres forward. An asymmetric offset detects exchanged or flipped axes.
        let offsets = [
            [2.0, -0.8, -0.6], [-2.0, -0.8, 0.6],
            [0.6, 2.0, 0.8], [0.6, -2.0, -0.8],
            [0.6, -0.8, 2.0], [-0.6, -0.8, -2.0],
        ];
        let depth = light.radius / (light.radius - light.near_clip) * (1.0 - light.near_clip / 2.0);
        for (face, (m, offset)) in light.matrices().into_iter().zip(offsets).enumerate() {
            let p = m.project_point3(light.pos + Vec3::from(offset));
            let uvz = Vec3::new(0.5 * p.x + 0.5, 0.5 - 0.5 * p.y, p.z);
            assert!((uvz - Vec3::new(0.65, 0.70, depth)).abs().max_element() < 1e-5, "face {face}: {uvz}");
        }
    }
}
