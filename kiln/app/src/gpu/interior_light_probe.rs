//! Offscreen measurement of the same HDR target consumed by water, TAA and bloom.
use super::*;

impl Gpu {
    /// Rewind the temporal sample pattern as well as the TAA history for an exact replay.
    pub(crate) fn rewind_capture(&self, shot_index: u32) {
        self.frame.set(shot_index * CAPTURE_FRAMES);
        self.reset_history();
    }

    /// One pre-tonemap scanline. At these probe sizes the whole row fits in a single copy.
    pub(crate) fn probe_hdr_row(&self, camera: &Camera, w: u32, h: u32) -> Vec<Vec3> {
        self.rewind_capture(0);
        let output = tex2d(&self.device, "probe output", w, h, self.color_format, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let depth = self.depth_view(w, h);
        self.render(&output.create_view(&Default::default()), &depth, camera, w as f32 / h as f32);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probe HDR samples"), size: w as u64 * 8,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        let targets = self.targets.borrow();
        let hdr = &targets.as_ref().expect("rendered probe").hdr_tex;
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: hdr, mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: h / 2, z: 0 }, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: Default::default() },
            wgpu::Extent3d { width: w, height: 1, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::Maintain::Wait);
        let bytes = slice.get_mapped_range();
        bytes.chunks_exact(8).map(|pixel| {
            let rgb = [0, 2, 4].map(|k| {
                let bits = u16::from_le_bytes([pixel[k], pixel[k + 1]]);
                let exponent = (bits >> 10) & 31;
                let fraction = f32::from(bits & 1023);
                let magnitude = match exponent {
                    0 => fraction * 2.0_f32.powi(-24),
                    31 if fraction == 0.0 => f32::INFINITY,
                    31 => f32::NAN,
                    _ => (1.0 + fraction / 1024.0) * 2.0_f32.powi(i32::from(exponent) - 15),
                };
                if bits >> 15 == 0 { magnitude } else { -magnitude }
            });
            Vec3::from_array(rgb)
        }).collect()
    }
}
