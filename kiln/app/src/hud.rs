//! Health bars and brief interaction notices share the pass over the finished frame.
//! `stamp` blends the same rectangles into a captured image.

mod notice;

mod spell_text;
pub use spell_text::TextLine;

/// One filled rectangle in pixels, with a linear RGBA colour.
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub rgba: [f32; 4],
}

/// The bars' state between frames: trails and fades.
#[derive(Default)]
pub struct Bars {
    you: f32,
    foe: f32,
    you_trail: f32,
    foe_trail: f32,
    you_hold: f32,
    foe_hold: f32,
    shown: f32,
}

impl Bars {
    /// Per rendered frame: both health fractions, and whether the fight is on (he is close, or
    /// someone was hurt recently).
    pub fn update(&mut self, you: f32, foe: f32, engaged: bool, dt: f32) {
        let follow = |value: &mut f32, trail: &mut f32, hold: &mut f32, now: f32| {
            if now < *value - 1e-4 { *hold = 0.45; }
            if now > *trail { *trail = now; }
            *value = now;
            *hold -= dt;
            if *hold <= 0.0 { *trail = (*trail - dt * 0.6).max(now); }
        };
        follow(&mut self.you, &mut self.you_trail, &mut self.you_hold, you);
        follow(&mut self.foe, &mut self.foe_trail, &mut self.foe_hold, foe);
        let busy = engaged || self.you_trail > self.you + 1e-3 || self.foe_trail > self.foe + 1e-3;
        let goal = if busy { 1.0 } else { 0.0 };
        self.shown += (goal - self.shown).clamp(-dt * 1.5, dt * 4.0);
    }

    /// The rectangles for a `w` × `h` frame.
    pub fn rects(&self, w: f32, h: f32) -> Vec<Rect> {
        let mut out = Vec::new();
        if self.shown <= 0.01 { return out; }
        let a = self.shown;
        let thick = (h * 0.0065).max(4.0).round();
        let mut bar = |centre_y: f32, width: f32, fill: f32, trail: f32, colour: [f32; 3]| {
            let half = (w * width * 0.5).round();
            let (x0, x1) = (w * 0.5 - half, w * 0.5 + half);
            let y0 = (h * centre_y - thick * 0.5).round();
            let y1 = y0 + thick;
            let edge = 1.0;
            out.push(Rect { x0: x0 - edge, y0: y0 - edge, x1: x1 + edge, y1: y1 + edge, rgba: [0.0, 0.0, 0.0, 0.55 * a] });
            let at = |f: f32| x0 + (x1 - x0) * f.clamp(0.0, 1.0);
            if trail > fill { out.push(Rect { x0: at(fill), y0, x1: at(trail), y1, rgba: [0.85, 0.72, 0.55, 0.75 * a] }); }
            if fill > 0.0 { out.push(Rect { x0, y0, x1: at(fill), y1, rgba: [colour[0], colour[1], colour[2], 0.92 * a] }); }
        };
        bar(0.955, 0.22, self.you, self.you_trail, [0.50, 0.035, 0.025]);
        bar(0.055, 0.16, self.foe, self.foe_trail, [0.42, 0.06, 0.03]);
        out
    }
}

const SHADER: &str = "
struct Out { @builtin(position) pos: vec4<f32>, @location(0) colour: vec4<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32, @location(0) r: vec4<f32>, @location(1) c: vec4<f32>) -> Out {
    var corner = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0));
    let k = corner[i];
    var o: Out;
    o.pos = vec4(mix(r.x, r.z, k.x), mix(r.y, r.w, k.y), 0.0, 1.0);
    o.colour = c;
    return o;
}
@fragment fn fs(i: Out) -> @location(0) vec4<f32> { return i.colour; }
";

/// The pass that draws the HUD onto the window's frame.
pub struct Hud {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    pub bars: Bars,
    pub panel: Vec<Rect>,
    notice: notice::Notice,
    clock: Option<((u8, u8), notice::Notice)>,
}

impl Hud {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Hud {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("hud"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("hud"), bind_group_layouts: &[], push_constant_ranges: &[] });
        let attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module, entry_point: Some("vs"), compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout { array_stride: 32, step_mode: wgpu::VertexStepMode::Instance, attributes: &attributes }],
            },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module, entry_point: Some("fs"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview: None,
            cache: None,
        });
        Hud { pipeline, buffer: Self::buffer(device, 16), bars: Bars::default(), panel: Vec::new(), notice: Default::default(), clock: None }
    }

    fn buffer(device: &wgpu::Device, rectangles: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor { label: Some("hud rects"), size: rectangles as u64 * 32, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    }

    pub fn notice(&mut self, text: &str) {
        self.notice.show(text);
    }

    pub fn clock(&mut self, time: (u8, u8)) {
        if self.clock.as_ref().is_some_and(|(old, _)| *old == time) { return; }
        let mut line = notice::Notice::default();
        line.show(&format!("{:02}:{:02}", time.0, time.1));
        self.clock = Some((time, line));
    }

    pub fn advance(&mut self, dt: f32) {
        self.notice.advance(dt);
    }

    pub fn rects(&self, w: f32, h: f32) -> Vec<Rect> {
        let mut rects = self.bars.rects(w, h);
        if let Some((_, line)) = &self.clock {
            let start = rects.len();
            line.append(&mut rects, w, h);
            for r in &mut rects[start..] { r.y0 -= h * 0.05; r.y1 -= h * 0.05; }
        }
        self.notice.append(&mut rects, w, h);
        rects.extend_from_slice(&self.panel);
        rects
    }

    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView, w: u32, h: u32) {
        let rects = self.rects(w as f32, h as f32);
        if rects.is_empty() { return; }
        let n = rects.len();
        if n as u64 * 32 > self.buffer.size() {
            self.buffer = Self::buffer(device, n.next_power_of_two());
        }
        let ndc = |x: f32, y: f32| [x / w as f32 * 2.0 - 1.0, 1.0 - y / h as f32 * 2.0];
        let mut data: Vec<f32> = Vec::with_capacity(n * 8);
        for r in &rects {
            let (a, b) = (ndc(r.x0, r.y0), ndc(r.x1, r.y1));
            data.extend_from_slice(&[a[0], a[1], b[0], b[1]]);
            data.extend_from_slice(&r.rgba);
        }
        queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&data));
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("hud") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hud"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, self.buffer.slice(..));
            pass.draw(0..6, 0..n as u32);
        }
        queue.submit([enc.finish()]);
    }
}

/// The same rectangles blended into a captured sRGB RGBA image, for screenshots and film strips.
pub fn stamp(rgba: &mut [u8], w: u32, h: u32, rects: &[Rect]) {
    let to_linear = |c: u8| { let c = c as f32 / 255.0; if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } };
    let to_srgb = |c: f32| { let c = c.clamp(0.0, 1.0); let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }; (s * 255.0 + 0.5) as u8 };
    for r in rects {
        let (x0, x1) = (r.x0.max(0.0) as u32, (r.x1.min(w as f32)) as u32);
        let (y0, y1) = (r.y0.max(0.0) as u32, (r.y1.min(h as f32)) as u32);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * w + x) * 4) as usize;
                for c in 0..3 {
                    let under = to_linear(rgba[i + c]);
                    rgba[i + c] = to_srgb(under + (r.rgba[c] - under) * r.rgba[3]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Bars;

    #[test]
    fn bars_appear_in_a_fight_and_trail_a_blow_then_fade() {
        let mut b = Bars::default();
        b.update(1.0, 1.0, false, 0.016);
        assert!(b.rects(1600.0, 900.0).is_empty());
        for _ in 0..30 { b.update(1.0, 1.0, true, 0.016); }
        assert_eq!(b.rects(1600.0, 900.0).len(), 4);
        b.update(0.7, 1.0, true, 0.016);
        assert_eq!(b.rects(1600.0, 900.0).len(), 5, "the blow leaves a trail");
        for _ in 0..200 { b.update(0.7, 1.0, false, 0.016); }
        assert!(b.rects(1600.0, 900.0).is_empty(), "out of the fight the bars fade away");
    }
}
