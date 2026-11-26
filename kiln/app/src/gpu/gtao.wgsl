// Ground-truth ambient occlusion (Jimenez et al. 2016), following Intel's XeGTAO, at half
// resolution. Noise rotates every frame; TAA integrates it. Then a depth-aware blur.

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var t_depth: texture_depth_2d;
@group(0) @binding(2) var t_normal: texture_2d<f32>;
@group(0) @binding(3) var t_in: texture_2d<f32>;
@group(0) @binding(4) var out_ao: texture_storage_2d<rgba8unorm, write>;

const RADIUS: f32 = 1.4;
const SLICES: i32 = 3;
const STEPS: i32 = 5;

fn view_pos(c: vec2<i32>, full: vec2<f32>) -> vec3<f32> {
    let d = max(textureLoad(t_depth, c, 0), 1e-7);
    let uv = (vec2<f32>(c) + 0.5) / full;
    return (g.view * vec4<f32>(world_from_depth(uv, d), 1.0)).xyz;
}

fn sample_horizon(px: vec2<f32>, full: vec2<f32>, origin: vec3<f32>, view: vec3<f32>, low: f32) -> f32 {
    let c = vec2<i32>(clamp(px, vec2<f32>(0.0), full - 1.0));
    let delta = view_pos(c, full) - origin;
    let dist = length(delta);
    let falloff = clamp((RADIUS - dist) / (0.6 * RADIUS), 0.0, 1.0);
    // A single depth sample on a grass blade or spray of needles only partly blocks
    // this angular sector. A rock or trunk can fill it.
    let coverage = select(1.0, 0.3, textureLoad(t_normal, c, 0).w > 0.0);
    return mix(low, dot(delta / max(dist, 1e-4), view), falloff * coverage);
}

@compute @workgroup_size(8, 8)
fn gtao(@builtin(global_invocation_id) id: vec3<u32>) {
    let half = vec2<u32>(textureDimensions(out_ao));
    if (id.x >= half.x || id.y >= half.y) { return; }
    let full = vec2<f32>(textureDimensions(t_depth));
    let px = vec2<f32>(id.xy) * 2.0 + 0.5;
    let c = vec2<i32>(id.xy) * 2;
    let depth = textureLoad(t_depth, c, 0);
    if (depth <= 0.0) {
        textureStore(out_ao, vec2<i32>(id.xy), vec4<f32>(1.0));
        return;
    }
    let pv = view_pos(c, full);
    let nw = oct_decode(textureLoad(t_normal, c, 0).xy);
    let n = normalize((g.view * vec4<f32>(nw, 0.0)).xyz);
    let v = normalize(-pv);
    let radius_px = min(RADIUS * g.proj.x / max(-pv.z, 0.1), 192.0);
    if (radius_px < 1.5) {
        textureStore(out_ao, vec2<i32>(id.xy), vec4<f32>(1.0));
        return;
    }
    let noise_slice = ign(vec2<f32>(id.xy), g.params.z);
    let noise_step = fract(noise_slice * 7.31 + 0.37);
    var vis = 0.0;
    for (var s = 0; s < SLICES; s++) {
        let phi = (f32(s) + noise_slice) * PI / f32(SLICES);
        let omega = vec2<f32>(cos(phi), -sin(phi));
        let dirv = vec3<f32>(cos(phi), sin(phi), 0.0);
        let ortho = dirv - dot(dirv, v) * v;
        let axis = normalize(cross(ortho, v));
        let pn = n - axis * dot(n, axis);
        let pn_len = length(pn);
        let sign_n = sign(dot(ortho, pn));
        let cos_n = clamp(dot(pn, v) / max(pn_len, 1e-4), -1.0, 1.0);
        let nn = sign_n * acos(cos_n);
        let low0 = cos(nn + PI * 0.5);
        let low1 = cos(nn - PI * 0.5);
        var hc0 = low0;
        var hc1 = low1;
        for (var k = 0; k < STEPS; k++) {
            var t = (f32(k) + noise_step) / f32(STEPS);
            t = t * t;
            let off = omega * max(t * radius_px, f32(k) + 1.0);
            hc0 = max(hc0, sample_horizon(px + off, full, pv, v, low0));
            hc1 = max(hc1, sample_horizon(px - off, full, pv, v, low1));
        }
        var h0 = -acos(clamp(hc1, -1.0, 1.0));
        var h1 = acos(clamp(hc0, -1.0, 1.0));
        h0 = nn + clamp(h0 - nn, -PI * 0.5, PI * 0.5);
        h1 = nn + clamp(h1 - nn, -PI * 0.5, PI * 0.5);
        let a0 = (cos_n + 2.0 * h0 * sin(nn) - cos(2.0 * h0 - nn)) * 0.25;
        let a1 = (cos_n + 2.0 * h1 * sin(nn) - cos(2.0 * h1 - nn)) * 0.25;
        vis += pn_len * (a0 + a1);
    }
    vis = clamp(vis / f32(SLICES), 0.0, 1.0);
    textureStore(out_ao, vec2<i32>(id.xy), vec4<f32>(vis, 0.0, 0.0, 1.0));
}

// 5x5 blur that respects depth edges.
@compute @workgroup_size(8, 8)
fn blur(@builtin(global_invocation_id) id: vec3<u32>) {
    let half = vec2<i32>(textureDimensions(out_ao));
    if (i32(id.x) >= half.x || i32(id.y) >= half.y) { return; }
    let c = vec2<i32>(id.xy);
    let zc = textureLoad(t_depth, c * 2, 0);
    if (zc <= 0.0) {
        textureStore(out_ao, c, vec4<f32>(1.0));
        return;
    }
    let lin_c = g.proj.y / zc;
    var sum = 0.0;
    var wsum = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let q = clamp(c + vec2<i32>(x, y), vec2<i32>(0), half - 1);
            let z = max(textureLoad(t_depth, q * 2, 0), 1e-7);
            let lin = g.proj.y / z;
            let w = exp(-abs(lin - lin_c) / (0.03 * lin_c)) * exp(-f32(x * x + y * y) / 4.5);
            sum += textureLoad(t_in, q, 0).r * w;
            wsum += w;
        }
    }
    textureStore(out_ao, c, vec4<f32>(sum / max(wsum, 1e-4), 0.0, 0.0, 1.0));
}
