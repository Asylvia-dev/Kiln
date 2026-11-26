// Temporal anti-aliasing, bloom and the tonemapper.

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var lin_samp: sampler;
@group(0) @binding(2) var t_cur: texture_2d<f32>;
@group(0) @binding(3) var t_hist: texture_2d<f32>;
@group(0) @binding(4) var t_vel: texture_2d<f32>;
@group(0) @binding(5) var t_depth: texture_depth_2d;
@group(0) @binding(6) var out_taa: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var t_bloom: texture_2d<f32>;
@group(0) @binding(8) var<uniform> post: vec4<f32>; // TAA: history valid; bloom: texel x, y, radius

fn rgb_to_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(0.25 * c.r + 0.5 * c.g + 0.25 * c.b, 0.5 * c.r - 0.5 * c.b, -0.25 * c.r + 0.5 * c.g - 0.25 * c.b);
}
fn ycocg_to_rgb(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}
// Weighting by 1/(1+luma) keeps fireflies from smearing into the history.
fn tm(c: vec3<f32>) -> vec3<f32> { return c / (1.0 + luma(c)); }
fn itm(c: vec3<f32>) -> vec3<f32> { return c / max(1.0 - luma(c), 1e-4); }

// History with a 5-tap bicubic (Catmull-Rom) filter: keeps it sharp over many frames.
fn sample_history(uv: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(t_hist));
    let pos = uv * size;
    let c = floor(pos - 0.5) + 0.5;
    let f = pos - c;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let tc0 = (c - 1.0) / size;
    let tc3 = (c + 2.0) / size;
    let tc12 = (c + w2 / w12) / size;
    var r = textureSampleLevel(t_hist, lin_samp, vec2<f32>(tc12.x, tc0.y), 0.0).rgb * (w12.x * w0.y);
    r += textureSampleLevel(t_hist, lin_samp, vec2<f32>(tc0.x, tc12.y), 0.0).rgb * (w0.x * w12.y);
    r += textureSampleLevel(t_hist, lin_samp, vec2<f32>(tc12.x, tc12.y), 0.0).rgb * (w12.x * w12.y);
    r += textureSampleLevel(t_hist, lin_samp, vec2<f32>(tc3.x, tc12.y), 0.0).rgb * (w3.x * w12.y);
    r += textureSampleLevel(t_hist, lin_samp, vec2<f32>(tc12.x, tc3.y), 0.0).rgb * (w12.x * w3.y);
    let wsum = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    return max(r / wsum, vec3<f32>(0.0));
}

@compute @workgroup_size(8, 8)
fn taa(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(out_taa));
    let px = vec2<i32>(id.xy);
    if (px.x >= size.x || px.y >= size.y) { return; }
    let uv = (vec2<f32>(px) + 0.5) * g.screen.zw;
    // Neighbourhood statistics, and the velocity of the nearest surface in 3x3.
    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var nearest = -1.0;
    var nearest_px = px;
    var cur = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = clamp(px + vec2<i32>(x, y), vec2<i32>(0), size - 1);
            let c = rgb_to_ycocg(tm(textureLoad(t_cur, q, 0).rgb));
            if (x == 0 && y == 0) { cur = c; }
            m1 += c;
            m2 += c * c;
            let d = textureLoad(t_depth, q, 0);
            if (d > nearest) {
                nearest = d;
                nearest_px = q;
            }
        }
    }
    let vel = textureLoad(t_vel, nearest_px, 0).xy;
    let huv = uv - vel;
    var out = cur;
    if (post.x > 0.5 && all(huv > vec2<f32>(0.0)) && all(huv < vec2<f32>(1.0))) {
        let mean = m1 / 9.0;
        let sd = sqrt(max(m2 / 9.0 - mean * mean, vec3<f32>(0.0)));
        let lo = mean - sd * 1.25;
        let hi = mean + sd * 1.25;
        var h = rgb_to_ycocg(tm(sample_history(huv)));
        // Clip toward the mean rather than clamp: fewer colour shifts.
        let ctr = 0.5 * (hi + lo);
        let ext = 0.5 * (hi - lo) + 1e-5;
        let off = h - ctr;
        let ts = abs(off / ext);
        let mx = max(ts.x, max(ts.y, ts.z));
        if (mx > 1.0) { h = ctr + off / mx; }
        // Faster convergence where things move a lot.
        let speed = length(vel * g.screen.xy);
        let alpha = mix(0.08, 0.2, clamp(speed / 20.0, 0.0, 1.0));
        out = mix(h, cur, alpha);
    }
    textureStore(out_taa, px, vec4<f32>(itm(ycocg_to_rgb(out)), 1.0));
}

// ---- Fullscreen passes.

struct FsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> FsOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: FsOut;
    o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    return o;
}

fn karis(c: vec3<f32>) -> f32 { return 1.0 / (1.0 + luma(c)); }

// 13-tap downsample (Jimenez, "Next Generation Post Processing in Call of Duty: AW").
// post.w > 0.5 on the first level: Karis-average the groups so single bright pixels don't flicker.
@fragment
fn fs_down(i: FsOut) -> @location(0) vec4<f32> {
    let t = post.xy;
    let s = i.uv;
    let a = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(-2.0, -2.0), 0.0).rgb;
    let b = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(0.0, -2.0), 0.0).rgb;
    let c = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(2.0, -2.0), 0.0).rgb;
    let d = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(-2.0, 0.0), 0.0).rgb;
    let e = textureSampleLevel(t_bloom, lin_samp, s, 0.0).rgb;
    let f = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(2.0, 0.0), 0.0).rgb;
    let gg = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(-2.0, 2.0), 0.0).rgb;
    let h = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(0.0, 2.0), 0.0).rgb;
    let ii = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(2.0, 2.0), 0.0).rgb;
    let j = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(-1.0, -1.0), 0.0).rgb;
    let k = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(1.0, -1.0), 0.0).rgb;
    let l = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(-1.0, 1.0), 0.0).rgb;
    let m = textureSampleLevel(t_bloom, lin_samp, s + t * vec2<f32>(1.0, 1.0), 0.0).rgb;
    var g0 = (j + k + l + m) * 0.25;
    var g1 = (a + b + d + e) * 0.25;
    var g2 = (b + c + e + f) * 0.25;
    var g3 = (d + e + gg + h) * 0.25;
    var g4 = (e + f + h + ii) * 0.25;
    var w = vec4<f32>(0.5, 0.125, 0.125, 0.125);
    var w4 = 0.125;
    if (post.w > 0.5) {
        w = w * vec4<f32>(karis(g0), karis(g1), karis(g2), karis(g3));
        w4 = w4 * karis(g4);
    }
    let sum = g0 * w.x + g1 * w.y + g2 * w.z + g3 * w.w + g4 * w4;
    return vec4<f32>(sum / (w.x + w.y + w.z + w.w + w4), 1.0);
}

// 3x3 tent upsample, added onto the next larger level by the blend state.
@fragment
fn fs_up(i: FsOut) -> @location(0) vec4<f32> {
    let t = post.xy * post.z;
    let s = i.uv;
    var c = textureSampleLevel(t_bloom, lin_samp, s, 0.0).rgb * 4.0;
    c += textureSampleLevel(t_bloom, lin_samp, s + vec2<f32>(-t.x, 0.0), 0.0).rgb * 2.0;
    c += textureSampleLevel(t_bloom, lin_samp, s + vec2<f32>(t.x, 0.0), 0.0).rgb * 2.0;
    c += textureSampleLevel(t_bloom, lin_samp, s + vec2<f32>(0.0, -t.y), 0.0).rgb * 2.0;
    c += textureSampleLevel(t_bloom, lin_samp, s + vec2<f32>(0.0, t.y), 0.0).rgb * 2.0;
    c += textureSampleLevel(t_bloom, lin_samp, s + vec2<f32>(-t.x, -t.y), 0.0).rgb;
    c += textureSampleLevel(t_bloom, lin_samp, s + vec2<f32>(t.x, -t.y), 0.0).rgb;
    c += textureSampleLevel(t_bloom, lin_samp, s + vec2<f32>(-t.x, t.y), 0.0).rgb;
    c += textureSampleLevel(t_bloom, lin_samp, s + vec2<f32>(t.x, t.y), 0.0).rgb;
    return vec4<f32>(c / 16.0, 1.0);
}

// ---- AgX (Troy Sobotka), minimal fit by Benjamin Wrensch. Output is linear display light; the
// sRGB target encodes it.

fn agx_contrast(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - 0.00232;
}
fn agx(c: vec3<f32>) -> vec3<f32> {
    let m = mat3x3<f32>(
        vec3<f32>(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
        vec3<f32>(0.0784335999999992, 0.878468636469772, 0.0784336),
        vec3<f32>(0.0792237451477643, 0.0791661274605434, 0.879142973793104));
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    var v = m * max(c, vec3<f32>(1e-10));
    v = clamp(log2(v), vec3<f32>(min_ev), vec3<f32>(max_ev));
    v = (v - min_ev) / (max_ev - min_ev);
    return agx_contrast(v);
}
fn agx_look(v: vec3<f32>, power: f32, sat: f32) -> vec3<f32> {
    let l = luma(v);
    let p = pow(max(v, vec3<f32>(0.0)), vec3<f32>(power));
    return l + sat * (p - l);
}
fn agx_eotf(v: vec3<f32>) -> vec3<f32> {
    let m = mat3x3<f32>(
        vec3<f32>(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
        vec3<f32>(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
        vec3<f32>(-0.0990297440797205, -0.0989611768448433, 1.15107367264116));
    return pow(max(m * v, vec3<f32>(0.0)), vec3<f32>(2.2));
}

@fragment
fn fs_tonemap(i: FsOut) -> @location(0) vec4<f32> {
    let hdr = textureSampleLevel(t_cur, lin_samp, i.uv, 0.0).rgb;
    // The chain sums its levels; post.z = 1 / levels makes it an average, so the mix conserves energy.
    let bloom = textureSampleLevel(t_bloom, lin_samp, i.uv, 0.0).rgb * post.z;
    var c = mix(hdr, bloom, g.params.w);
    c = agx(c);
    c = agx_look(c, post.x, post.y);
    c = agx_eotf(c);
    // Dither below one 8-bit step against banding in the sky.
    let n = ign(i.pos.xy, g.params.z) - 0.5;
    c = max(c + n * (1.0 / 255.0) * (c * 2.0 + 0.02), vec3<f32>(0.0));
    return vec4<f32>(c, 1.0);
}
