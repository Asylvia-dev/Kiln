//! The HUD, laid out as Skyrim lays its own out: a compass along the top with the foe's health
//! under it, your magicka, health and stamina along the bottom, a crosshair, and a prompt naming
//! what E would act on. Notices and the spellmaker share the same pass over the finished frame.
//! `stamp` blends the same rectangles into a captured image.

mod label;
mod notice;
mod pieces;
mod skin;
mod spell_text;
mod vector;
pub use skin::Source;
pub use spell_text::TextLine;

use label::Label;
use pieces::Frame;
use skin::{Anchor, Quad, Skin};
use std::cell::RefCell;

/// One filled rectangle in pixels, with a linear RGBA colour.
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub rgba: [f32; 4],
}

/// One meter between frames: its level, the paler trail a loss leaves behind, and its fade.
#[derive(Default, Clone, Copy)]
struct Meter {
    level: f32,
    trail: f32,
    hold: f32,
    shown: f32,
}

impl Meter {
    fn update(&mut self, level: f32, wanted: bool, dt: f32) {
        // A blow holds its trail for a moment. A steady drain, such as a sprint, leaves none.
        if level < self.level - 0.02 { self.hold = 0.45; }
        if level > self.trail { self.trail = level; }
        self.level = level;
        self.hold -= dt;
        if self.hold <= 0.0 { self.trail = (self.trail - dt * 0.6).max(level); }
        let goal = if wanted || self.trail > level + 1e-3 { 1.0 } else { 0.0 };
        self.shown += (goal - self.shown).clamp(-dt * 1.5, dt * 4.0);
    }
}

/// What the player has left, each as a share of its full amount.
#[derive(Clone, Copy)]
pub struct Vitals {
    pub health: f32,
    pub magicka: f32,
    pub stamina: f32,
}

/// The meters: magicka, health and stamina along the bottom as Skyrim lays them out, and the foe's
/// health at the top. Each of yours shows while it is below full or a fight is on, and fades once
/// it is full again.
#[derive(Default)]
pub struct Bars {
    health: Meter,
    magicka: Meter,
    stamina: Meter,
    foe: Meter,
}

impl Bars {
    /// Per rendered frame: your vitals, the foe's health, and whether the fight is on (he is
    /// close, or someone was hurt recently).
    pub fn update(&mut self, you: Vitals, foe: f32, engaged: bool, dt: f32) {
        self.health.update(you.health, engaged || you.health < 0.999, dt);
        self.magicka.update(you.magicka, engaged || you.magicka < 0.999, dt);
        self.stamina.update(you.stamina, engaged || you.stamina < 0.999, dt);
        self.foe.update(foe, engaged, dt);
    }

    fn draw(&self, out: &mut Vec<Rect>, f: &Frame) {
        let low = f.bottom(pieces::METERS_UP);
        for (m, spot) in [(&self.magicka, &pieces::MAGICKA), (&self.health, &pieces::HEALTH), (&self.stamina, &pieces::STAMINA)] {
            pieces::meter(out, f, spot, low, m.level, m.trail, m.shown);
        }
        pieces::meter(out, f, &pieces::FOE, f.top(pieces::FOE_DOWN), self.foe.level, self.foe.trail, self.foe.shown);
    }

    /// Which meters are up: magicka, health, stamina, the foe's.
    #[cfg(test)]
    fn up(&self) -> [bool; 4] {
        [self.magicka, self.health, self.stamina, self.foe].map(|m| m.shown > 0.01)
    }
}

/// The one enemy the HUD knows about.
#[derive(Clone, Copy)]
pub struct Foe {
    pub name: &'static str,
    pub health: f32,
    /// The fight is on: his health shows.
    pub engaged: bool,
    /// He has taken you on: he is marked on the compass.
    pub hostile: bool,
    /// Which way he is from you, in degrees clockwise from north.
    pub bearing: f32,
}

/// What a frame's HUD shows of the game.
#[derive(Clone, Copy)]
pub struct View {
    /// False in a menu and in timed replays: nothing but notices and the menu is drawn.
    pub on: bool,
    pub you: Vitals,
    pub foe: Option<Foe>,
    /// Where you face, in degrees clockwise from north.
    pub heading: f32,
    pub crosshair: bool,
}

/// What E would act on: the verb, when the game can do something with it, and its name.
pub type Aim = (Option<&'static str>, String);

/// Text drawn at the current window size. Rebuilt when the size or the words change, never per frame.
struct Kit {
    scale: f32,
    /// The hand-drawn compass's letters. The install's art carries its own.
    cardinals: Option<[Label; 4]>,
    foe: Option<(&'static str, Label)>,
    prompt: Option<(Aim, pieces::Prompt)>,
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


const ART_SHADER: &str = "
struct Out { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) alpha: f32 };
@group(0) @binding(0) var art: texture_2d<f32>;
@group(0) @binding(1) var nearest: sampler;
@vertex fn vs(@builtin(vertex_index) i: u32, @location(0) r: vec4<f32>, @location(1) uv: vec4<f32>, @location(2) alpha: f32) -> Out {
    var corner = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0));
    let k = corner[i];
    var o: Out;
    o.pos = vec4(mix(r.x, r.z, k.x), mix(r.y, r.w, k.y), 0.0, 1.0);
    o.uv = vec2(mix(uv.x, uv.z, k.x), mix(uv.y, uv.w, k.y));
    o.alpha = alpha;
    return o;
}
@fragment fn fs(i: Out) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(art, nearest, i.uv, 0.0);
    return vec4(c.rgb, c.a * i.alpha);
}
";

/// The second pass: Skyrim's own art, painted into one texture per window size.
struct ArtPass {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    buffer: wgpu::Buffer,
    /// The texture's binding and the scale its art was painted at.
    bound: Option<(wgpu::BindGroup, f32)>,
}

/// The pass that draws the HUD onto the window's frame.
pub struct Hud {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    art: ArtPass,
    /// The install's HUD movie, when it could be read, and its art at the current window size.
    source: Option<Source>,
    skin: RefCell<Option<Skin>>,
    pub bars: Bars,
    pub panel: Vec<Rect>,
    notice: notice::Notice,
    clock: Option<((u8, u8), notice::Notice)>,
    view: Option<View>,
    aim: Option<Aim>,
    kit: RefCell<Option<Kit>>,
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
        let art_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("hud art"), source: wgpu::ShaderSource::Wgsl(ART_SHADER.into()) });
        let art_attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32];
        let art_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud art"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &art_module, entry_point: Some("vs"), compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout { array_stride: 36, step_mode: wgpu::VertexStepMode::Instance, attributes: &art_attributes }],
            },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &art_module, entry_point: Some("fs"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview: None,
            cache: None,
        });
        let art = ArtPass {
            pipeline: art_pipeline, bound: None,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor { label: Some("hud art"), ..Default::default() }),
            buffer: device.create_buffer(&wgpu::BufferDescriptor { label: Some("hud art quads"), size: 64 * 36, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }),
        };
        Hud { pipeline, buffer: Self::buffer(device, 16), art, source: None, skin: RefCell::new(None), bars: Bars::default(), panel: Vec::new(), notice: Default::default(), clock: None, view: None, aim: None, kit: RefCell::new(None) }
    }

    /// Draw with the install's own HUD art and font from now on.
    pub fn wear(&mut self, source: Source) {
        self.source = Some(source);
        *self.skin.borrow_mut() = None;
        *self.kit.borrow_mut() = None;
    }

    fn buffer(device: &wgpu::Device, rectangles: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor { label: Some("hud rects"), size: rectangles as u64 * 32, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    }

    pub fn notice(&mut self, text: &str) {
        self.notice.show(text);
    }

    /// A notice is on screen. The trips prove their pickup and inventory lines by this.
    pub fn notice_showing(&self) -> bool {
        self.notice.showing()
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

    /// Per rendered frame: what the game shows now.
    pub fn frame(&mut self, view: View, dt: f32) {
        let foe = view.foe.filter(|_| view.on);
        self.bars.update(view.you, foe.map_or(1.0, |f| f.health), foe.is_some_and(|f| f.engaged), dt);
        self.view = Some(view);
    }

    /// What E would act on, or nothing. The words are redrawn only when they change.
    pub fn aim(&mut self, aim: Option<Aim>) {
        self.aim = aim;
    }

    /// Everything a `w`×`h` frame shows: Skyrim's art first, then flat rectangles over it.
    fn compose(&self, w: f32, h: f32) -> (Vec<Quad>, Vec<Rect>) {
        let (mut quads, mut rects) = (Vec::new(), Vec::new());
        if w <= 0.0 || h <= 0.0 { return (quads, rects); }
        let f = Frame::new(w, h);
        let mut worn = self.skin.borrow_mut();
        if let Some(source) = &self.source {
            let scale = (w / skin::STAGE[0]).min(h / skin::STAGE[1]);
            if worn.as_ref().is_none_or(|s| s.scale != scale) {
                *worn = Skin::build(source, scale).map_err(|e| eprintln!("kiln: drawing Kiln's own HUD: {e}")).ok();
                if let (Some(s), Some(dir)) = (worn.as_ref(), std::env::var_os("KILN_HUD_ART")) {
                    let out = std::path::Path::new(&dir).join(format!("hud-art-{}.png", s.atlas.h));
                    let _ = crate::gpu::write_png(&out, s.atlas.w as u32, s.atlas.h as u32, &s.atlas.rgba);
                }
            }
        }
        if let Some(view) = self.view.filter(|v| v.on) {
            let mut slot = self.kit.borrow_mut();
            let foe = view.foe.filter(|foe| foe.hostile).map(|foe| foe.bearing);
            match worn.as_ref() {
                Some(skin) => {
                    let s = skin.scale;
                    let kit = self.kit(&mut slot, s, skin.text_px, view.foe.map(|foe| foe.name));
                    skin.compass(&mut quads, w, h, view.heading);
                    if let Some(bearing) = foe {
                        let (at, _) = skin.compass_mark(w, h, view.heading, bearing);
                        pieces::lozenge(&mut rects, at[0], at[1], (5.0 * s).round(), [0.0; 3], 0.6);
                        pieces::lozenge(&mut rects, at[0], at[1], (3.5 * s).round(), [0.78, 0.07, 0.04], 0.95);
                    }
                    for (m, art) in [(&self.bars.magicka, &skin.magicka), (&self.bars.health, &skin.health), (&self.bars.stamina, &skin.stamina)] {
                        skin.meter(&mut quads, w, h, art, Anchor::Bottom, m.level, m.trail, m.shown);
                    }
                    let his = &self.bars.foe;
                    skin.meter(&mut quads, w, h, &skin.foe, Anchor::Top, his.level, his.trail, his.shown);
                    if let Some((_, name)) = kit.foe.as_ref().filter(|_| view.foe.is_some()) {
                        let o = skin.origin(w, h, Anchor::Top);
                        skin.foe_brackets(&mut quads, w, h, name.w, his.shown);
                        name.centred(&mut rects, o[0] + skin.foe_name[0], o[1] + skin.foe_name[1], his.shown);
                    }
                    if view.crosshair {
                        skin.crosshair(&mut quads, w, h);
                        if let Some((_, prompt)) = &kit.prompt {
                            let o = skin.origin(w, h, Anchor::Middle);
                            pieces::prompt(&mut rects, o[0] + skin.prompt_name[0], o[1] + skin.prompt_name[1], s * 2.0 / 3.0, prompt);
                        }
                    }
                }
                None => {
                    let kit = self.kit(&mut slot, f.s, [21.0 * f.s, 30.0 * f.s, 24.0 * f.s], view.foe.map(|foe| foe.name));
                    pieces::compass(&mut rects, &f, view.heading, foe, kit.cardinals.as_ref().expect("drawn compass letters"));
                    self.bars.draw(&mut rects, &f);
                    if let Some((_, name)) = kit.foe.as_ref().filter(|_| view.foe.is_some()) {
                        name.centred(&mut rects, f.x(pieces::FOE.centre), f.top(pieces::FOE_DOWN + 6.0), self.bars.foe.shown);
                    }
                    if view.crosshair {
                        pieces::crosshair(&mut rects, w, h, &f);
                        if let Some((_, prompt)) = &kit.prompt { pieces::prompt(&mut rects, w * 0.5, h * pieces::PROMPT_TOP, f.s, prompt); }
                    }
                }
            }
        }
        if let Some((_, line)) = &self.clock {
            let start = rects.len();
            line.append(&mut rects, f.x0, f.width(), h);
            for r in &mut rects[start..] { r.y0 -= h * 0.05; r.y1 -= h * 0.05; }
        }
        self.notice.append(&mut rects, f.x0, f.width(), h);
        rects.extend_from_slice(&self.panel);
        (quads, rects)
    }

    /// Text in the install's own face when it could be read, else in a Windows one.
    fn label(&self, text: &str, px: f32, weight: i32) -> Label {
        match self.source.as_ref().and_then(|s| s.font.as_ref()) {
            Some(font) => Label::from_font(font, text, px),
            None => Label::new(text, px, weight),
        }
    }

    /// The text for this window size and these words, redrawn only when either changed. `px` is
    /// the height of the foe's name, the prompt's name and the prompt's verb.
    fn kit<'a>(&self, slot: &'a mut Option<Kit>, scale: f32, px: [f32; 3], foe: Option<&'static str>) -> &'a Kit {
        let worn = self.skin.try_borrow().map_or(true, |s| s.is_some());
        if slot.as_ref().is_none_or(|k| k.scale != scale || k.cardinals.is_some() == worn) {
            // The worn HUD's compass letters are part of its art.
            let cardinals = (!worn).then(|| ["N", "E", "S", "W"].map(|c| Label::new(c, 25.0 * scale, 600)));
            *slot = Some(Kit { scale, cardinals, foe: None, prompt: None });
        }
        let kit = slot.as_mut().unwrap();
        if kit.foe.as_ref().map(|(name, _)| *name) != foe {
            kit.foe = foe.map(|name| (name, self.label(name, px[0], 500)));
        }
        if kit.prompt.as_ref().map(|(aim, _)| aim) != self.aim.as_ref() {
            kit.prompt = self.aim.clone().map(|aim| {
                let prompt = pieces::Prompt {
                    key: self.label("E", px[2] * 0.92, 600),
                    verb: aim.0.map(|verb| self.label(verb, px[2], 500)),
                    name: self.label(&aim.1, px[1], 500),
                };
                (aim, prompt)
            });
        }
        kit
    }

    /// Blends this frame's HUD into a captured sRGB RGBA image, for screenshots and film strips.
    pub fn stamp_onto(&self, rgba: &mut [u8], w: u32, h: u32) {
        let (quads, rects) = self.compose(w as f32, h as f32);
        if let Some(skin) = self.skin.borrow().as_ref() { stamp_art(rgba, w, h, &quads, &skin.atlas); }
        stamp(rgba, w, h, &rects);
    }

    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView, w: u32, h: u32) {
        let (quads, rects) = self.compose(w as f32, h as f32);
        self.draw_art(device, queue, view, w, h, &quads);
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

impl Hud {
    fn draw_art(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView, w: u32, h: u32, quads: &[Quad]) {
        let skin = self.skin.borrow();
        let Some(skin) = skin.as_ref().filter(|_| !quads.is_empty()) else { return };
        if self.art.bound.as_ref().is_none_or(|(_, scale)| *scale != skin.scale) {
            let size = wgpu::Extent3d { width: skin.atlas.w as u32, height: skin.atlas.h as u32, depth_or_array_layers: 1 };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("hud art"), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[],
            });
            queue.write_texture(wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &skin.atlas.rgba, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.width * 4), rows_per_image: Some(size.height) }, size);
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("hud art"), layout: &self.art.pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.art.sampler) }],
            });
            self.art.bound = Some((bind, skin.scale));
        }
        if quads.len() as u64 * 36 > self.art.buffer.size() {
            self.art.buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("hud art quads"), size: quads.len().next_power_of_two() as u64 * 36, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        }
        let (aw, ah) = (skin.atlas.w as f32, skin.atlas.h as f32);
        let mut data: Vec<f32> = Vec::with_capacity(quads.len() * 9);
        for q in quads {
            data.extend_from_slice(&[q.x0 / w as f32 * 2.0 - 1.0, 1.0 - q.y0 / h as f32 * 2.0, q.x1 / w as f32 * 2.0 - 1.0, 1.0 - q.y1 / h as f32 * 2.0]);
            data.extend_from_slice(&[q.uv[0] / aw, q.uv[1] / ah, q.uv[2] / aw, q.uv[3] / ah, q.alpha]);
        }
        queue.write_buffer(&self.art.buffer, 0, bytemuck::cast_slice(&data));
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("hud art") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hud art"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.art.pipeline);
            pass.set_bind_group(0, &self.art.bound.as_ref().unwrap().0, &[]);
            pass.set_vertex_buffer(0, self.art.buffer.slice(..));
            pass.draw(0..6, 0..quads.len() as u32);
        }
        queue.submit([enc.finish()]);
    }
}

fn to_linear(c: u8) -> f32 { let c = f32::from(c) / 255.0; if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } }
fn to_srgb(c: f32) -> u8 { let c = c.clamp(0.0, 1.0); let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }; (s * 255.0 + 0.5) as u8 }

/// The art pass, blended into a captured image the way the GPU blends it.
fn stamp_art(rgba: &mut [u8], w: u32, h: u32, quads: &[Quad], atlas: &skin::Atlas) {
    for q in quads {
        let (x0, x1) = (q.x0.max(0.0) as u32, (q.x1.min(w as f32)) as u32);
        let (y0, y1) = (q.y0.max(0.0) as u32, (q.y1.min(h as f32)) as u32);
        for y in y0..y1 {
            for x in x0..x1 {
                let (u, v) = ((q.uv[0] + (x as f32 + 0.5 - q.x0)) as usize, (q.uv[1] + (y as f32 + 0.5 - q.y0)) as usize);
                if u >= atlas.w || v >= atlas.h { continue; }
                let (s, i) = ((v * atlas.w + u) * 4, ((y * w + x) * 4) as usize);
                let a = f32::from(atlas.rgba[s + 3]) / 255.0 * q.alpha;
                for c in 0..3 {
                    let under = to_linear(rgba[i + c]);
                    rgba[i + c] = to_srgb(under + (to_linear(atlas.rgba[s + c]) - under) * a);
                }
            }
        }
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
    use super::pieces::{self, Frame};
    use super::{Bars, Vitals};

    const FULL: Vitals = Vitals { health: 1.0, magicka: 1.0, stamina: 1.0 };

    #[test]
    fn bars_appear_in_a_fight_and_trail_a_blow_and_his_fades_after_it() {
        let mut b = Bars::default();
        b.update(FULL, 1.0, false, 0.016);
        assert_eq!(b.up(), [false; 4]);
        for _ in 0..30 { b.update(FULL, 1.0, true, 0.016); }
        assert_eq!(b.up(), [true; 4]);
        let hurt = Vitals { health: 0.7, ..FULL };
        b.update(hurt, 1.0, true, 0.016);
        assert!(b.health.trail > b.health.level + 0.2, "the blow leaves a trail");
        for _ in 0..200 { b.update(hurt, 1.0, false, 0.016); }
        assert_eq!(b.up(), [false, true, false, false], "out of the fight only your lowered health stays up");
    }

    #[test]
    fn a_sprint_shows_stamina_alone_until_it_is_full_again() {
        let mut b = Bars::default();
        for _ in 0..30 { b.update(Vitals { stamina: 0.6, ..FULL }, 1.0, false, 0.016); }
        assert_eq!(b.up(), [false, false, true, false]);
        for _ in 0..60 { b.update(Vitals { stamina: 0.6 - 0.003, ..FULL }, 1.0, false, 0.016); }
        assert!(b.stamina.trail <= b.stamina.level + 1e-3, "a slow drain leaves no trail behind it");
        for _ in 0..200 { b.update(FULL, 1.0, false, 0.016); }
        assert_eq!(b.up(), [false; 4]);
    }

    #[test]
    fn each_meter_keeps_its_own_end_as_it_empties() {
        assert_eq!(pieces::span(100.0, 300.0, 0.5, 0.0), (100.0, 200.0), "magicka keeps its left end");
        assert_eq!(pieces::span(100.0, 300.0, 0.5, 0.5), (150.0, 250.0), "health closes on its middle");
        assert_eq!(pieces::span(100.0, 300.0, 0.5, 1.0), (200.0, 300.0), "stamina keeps its right end");
    }

    #[test]
    fn the_compass_centres_what_you_face_and_a_left_turn_brings_west() {
        // Headings and bearings are degrees clockwise from north: N 0, E 90, S 180, W 270.
        assert_eq!(pieces::compass_offset(0.0, 0.0), 0.0, "facing north, N is in the middle");
        assert_eq!(pieces::compass_offset(0.0, 90.0), 90.0, "and E is at the right end");
        assert_eq!(pieces::compass_offset(0.0, 270.0), -90.0, "and W at the left");
        // A left turn of 60 degrees is a heading of -60: W has moved toward the middle.
        assert_eq!(pieces::compass_offset(-60.0, 270.0), -30.0);
        assert_eq!(pieces::compass_offset(350.0, 10.0), 20.0, "bearings wrap through north");
    }

    /// Skyrim's own art, painted from the install at five window sizes: every piece inside the
    /// window, none over another, each meter's fill inside its frame, and a compass strip that
    /// found its letters.
    #[test]
    #[ignore = "reads the installed HUD movie"]
    fn installed_skyrim_hud_fits_every_window() {
        let data = std::path::PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("SKYRIM_DATA"));
        let session = crate::world::SkyrimFiles::open(&data).unwrap();
        let source = super::Source::load(&session.assets).unwrap();
        assert!(source.font.is_some(), "the install's Futura Condensed");
        for (w, h) in [(1280.0f32, 720.0f32), (1600.0, 900.0), (3440.0, 1440.0), (3840.0, 2160.0), (960.0, 540.0)] {
            let skin = super::Skin::build(&source, (w / 1280.0).min(h / 720.0)).unwrap();
            let boxes = skin.boxes(w, h);
            for (name, b) in &boxes {
                assert!(b[0] >= 0.0 && b[1] >= 0.0 && b[2] <= w && b[3] <= h && b[2] - b[0] > 8.0 && b[3] - b[1] > 4.0, "{name} at {w}x{h}: {b:?}");
            }
            for (i, (a_name, a)) in boxes.iter().enumerate() {
                for (b_name, b) in &boxes[i + 1..] {
                    // The movie itself tucks the foe's bar under the compass's lower edge.
                    if (*a_name, *b_name) == ("compass", "foe's health") { continue; }
                    assert!(a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1], "{a_name} overlaps {b_name} at {w}x{h}: {a:?} {b:?}");
                }
            }
            for (name, m) in [("magicka", &skin.magicka), ("health", &skin.health), ("stamina", &skin.stamina), ("foe", &skin.foe)] {
                let frame = [m.frame.at[0], m.frame.at[0] + m.frame.size[0]];
                assert!(m.window[1] - m.window[0] > 100.0 * skin.scale && m.window[0] >= frame[0] && m.window[1] <= frame[1], "{name}'s fill {:?} inside its frame {frame:?} at {w}x{h}", m.window);
            }
            let turn = skin.compass_turn();
            assert!((turn / skin.scale - 1092.0).abs() < 30.0, "one turn of the compass strip is {turn} pixels at {w}x{h}");
        }
    }

    /// Every piece stays inside the window and none overlaps another, on 16:9, the owner's
    /// ultrawide, 4K and a small window.
    #[test]
    fn the_pieces_fit_every_window_without_overlapping() {
        for (w, h) in [(1280.0f32, 720.0f32), (1600.0, 900.0), (3440.0, 1440.0), (3840.0, 2160.0), (960.0, 540.0)] {
            let f = Frame::new(w, h);
            let low = f.bottom(pieces::METERS_UP);
            let c = pieces::COMPASS;
            let foe = pieces::meter_box(&f, &pieces::FOE, f.top(pieces::FOE_DOWN));
            let notice_top = (h * pieces::NOTICE_TOP).round();
            let line = |units: f32| (units * f.s * 1.5 + 4.0).ceil();
            let prompt_top = (h * pieces::PROMPT_TOP).round();
            let cross = f.len(5.0) + f.len(7.0) + 2.0;
            let boxes = [
                ("compass", [f.x(c[0]), f.top(c[1]), f.x(c[2]), f.top(c[3])]),
                ("foe's health and name", [foe[0], foe[1], foe[2], f.top(pieces::FOE_DOWN + 6.0) + line(21.0)]),
                ("magicka", pieces::meter_box(&f, &pieces::MAGICKA, low)),
                ("health", pieces::meter_box(&f, &pieces::HEALTH, low)),
                ("stamina", pieces::meter_box(&f, &pieces::STAMINA, low)),
                ("crosshair", [w * 0.5 - cross, h * 0.5 - cross, w * 0.5 + cross, h * 0.5 + cross]),
                ("prompt", [w * 0.5 - f.len(480.0), prompt_top, w * 0.5 + f.len(480.0), prompt_top + line(22.0) + f.len(2.0) + line(30.0)]),
                ("notice", [f.x0 + f.width() * 0.042 - 8.0 * (h / 1080.0).max(0.8), notice_top, f.x0 + f.width() * 0.95, notice_top + 32.0 * (h / 1080.0).max(0.8)]),
            ];
            for (name, b) in &boxes {
                assert!(b[0] >= 0.0 && b[1] >= 0.0 && b[2] <= w && b[3] <= h && b[0] < b[2] && b[1] < b[3], "{name} leaves a {w}x{h} window: {b:?}");
            }
            for (i, (a_name, a)) in boxes.iter().enumerate() {
                for (b_name, b) in &boxes[i + 1..] {
                    let apart = a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1];
                    assert!(apart, "{a_name} overlaps {b_name} at {w}x{h}: {a:?} {b:?}");
                }
            }
        }
    }
}
