// Top-down cover bake, made once at load: the lowest solid surface standing above the ground
// (floors, decks, foundations, water), so grass doesn't grow under them. The terrain's own
// height comes from the terrain pass before this one.

@group(0) @binding(0) var<uniform> cover_vp: mat4x4<f32>;
@group(0) @binding(1) var t_ground: texture_depth_2d;
@group(0) @binding(2) var<uniform> span: vec4<f32>; // bake top y, depth range

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
};
struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) y: f32,
};

@vertex
fn vs(v: VIn) -> VOut {
    let w = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3) * vec4<f32>(v.pos, 1.0);
    var o: VOut;
    o.clip = cover_vp * w;
    o.y = w.y;
    return o;
}

@fragment
fn fs(i: VOut) {
    let ground = span.x - (1.0 - textureLoad(t_ground, vec2<i32>(i.clip.xy), 0)) * span.y;
    if (i.y < ground + 0.05) {
        discard;
    }
}
