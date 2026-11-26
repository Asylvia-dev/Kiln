// Water: drawn over the lit scene. Fresnel between screen-space reflections (falling back to the
// sky) and refraction with depth-based absorption.

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;
@group(1) @binding(0) var t_scene: texture_2d<f32>;
@group(1) @binding(1) var t_depth: texture_depth_2d;
@group(1) @binding(2) var t_sky: texture_2d<f32>;
@group(1) @binding(3) var t_trans: texture_2d<f32>;
@group(1) @binding(4) var<storage, read> sky_sh: array<vec4<f32>, 9>;
@group(1) @binding(5) var t_ap: texture_3d<f32>;
@group(2) @binding(0) var t_flow: texture_2d<f32>;
@group(2) @binding(1) var t_still: texture_2d<f32>;
@group(2) @binding(2) var t_flowing: texture_2d<f32>;
@group(2) @binding(3) var rep: sampler;
@group(2) @binding(4) var<uniform> flow_at: vec4<f32>; // west x, north z, width (m)
@group(1) @binding(6) var t_bank: texture_2d<f32>;
@group(1) @binding(7) var t_cirrus: texture_2d<f32>;
@group(1) @binding(8) var t_high: texture_2d<f32>;
@group(1) @binding(9) var t_broken: texture_2d<f32>;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
};
struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
};

@vertex
fn vs(v: VIn) -> VOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let w = model * vec4<f32>(v.pos, 1.0);
    var o: VOut;
    o.clip = g.view_proj * w;
    o.world = w.xyz;
    return o;
}

fn sky_radiance(d: vec3<f32>) -> vec3<f32> {
    let uv = skyview_uv(cam_r(), d.y, cos_light_view(d));
    let clear = textureSampleLevel(t_sky, samp, uv, 0.0).rgb * g.sun_illum.rgb;
    return cloud_sky(d,clear,samp,t_bank,t_cirrus,t_high,t_broken,1.5);
}

// A water normal map's tangent-space normal: u runs east, v south (DirectX green).
fn nmap(t: vec4<f32>) -> vec3<f32> {
    return t.xyz * 2.0 - 1.0;
}

// Skyrim's water: the still-water normal map in two drifting layers, and where the cell's flow
// map says the water moves, its flowing-water normal map advected along the flow (two phases
// half a cycle apart, cross-faded, so the stretch never shows).
fn water_normal(p: vec2<f32>, t: f32, dist: f32) -> vec3<f32> {
    let s0 = nmap(textureSample(t_still, rep, p * 0.11 + vec2<f32>(0.013, 0.007) * t));
    let s1 = nmap(textureSample(t_still, rep, p * 0.037 - vec2<f32>(0.006, 0.011) * t));
    var n = vec3<f32>(s0.xy + s1.xy, 1.0);
    let fuv = vec2<f32>((p.x - flow_at.x) / flow_at.z, (p.y - flow_at.y) / flow_at.z);
    let inside = all(fuv > vec2<f32>(0.0)) && all(fuv < vec2<f32>(1.0));
    let f = textureSampleLevel(t_flow, samp, clamp(fuv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0);
    let strength = select(0.0, f.a, inside);
    // Flow map x is east, y north; the water's uv runs east and south.
    let dir = vec2<f32>(f.r * 2.0 - 1.0, -(f.g * 2.0 - 1.0)) * strength;
    let speed = 0.35;
    let ph0 = fract(t * speed);
    let ph1 = fract(t * speed + 0.5);
    let blend = abs(ph0 - 0.5) * 2.0;
    let uv = p * 0.16;
    let a = nmap(textureSample(t_flowing, rep, uv - dir * ph0 * 1.5));
    let b = nmap(textureSample(t_flowing, rep, uv - dir * ph1 * 1.5 + 0.5));
    let fl = mix(a, b, blend);
    n = mix(n, vec3<f32>(fl.xy * 1.6, 1.0), clamp(strength * 1.5, 0.0, 1.0));
    // Calmer with distance, where the ripples are below a pixel.
    let k = 0.35 / (1.0 + dist * 0.01);
    return normalize(vec3<f32>(n.x * k, 1.0, n.y * k));
}

fn to_uv(p: vec3<f32>) -> vec3<f32> {
    let c = g.view_proj * vec4<f32>(p, 1.0);
    let n = c.xyz / c.w;
    return vec3<f32>(n.x * 0.5 + 0.5, 0.5 - n.y * 0.5, n.z);
}

@fragment
fn fs(i: VOut) -> @location(0) vec4<f32> {
    if (hide_lod(surface_detail(i.world.xz, 16u), flow_at.w > 0.5, i.clip.xy, lod_phase())) { discard; }
    let size = vec2<f32>(textureDimensions(t_depth));
    let uv = i.clip.xy / size;
    let to_cam = g.cam_pos.xyz - i.world;
    let dist = length(to_cam);
    let v = to_cam / dist;
    let n = water_normal(i.world.xz, g.params.y, dist);
    let nv = max(dot(n, v), 1e-3);
    let fres = 0.02 + 0.98 * pow(1.0 - nv, 5.0);

    // Refraction: offset by the ripple, unless that lands in front of the water.
    let scene_d = textureLoad(t_depth, vec2<i32>(i.clip.xy), 0);
    var ruv = uv + n.xz * 0.04 / max(dist * 0.1, 1.0);
    let rd = textureLoad(t_depth, vec2<i32>(clamp(ruv, vec2<f32>(0.0), vec2<f32>(0.999)) * size), 0);
    var bed_d = rd;
    if (rd > i.clip.z) { ruv = uv; bed_d = scene_d; }
    let refr = textureSampleLevel(t_scene, samp, ruv, 0.0).rgb;
    var thick = 30.0;
    if (bed_d > 0.0) {
        let bed = world_from_depth(ruv, bed_d);
        thick = distance(bed, i.world);
    }
    let absorb = exp(-vec3<f32>(0.55, 0.22, 0.25) * thick);
    let up_irr = sky_irradiance_up();
    let deep = vec3<f32>(0.015, 0.04, 0.035) * up_irr / PI * DIFFUSE_SKY_GAIN;
    let under = refr * absorb + deep * (1.0 - absorb);

    // Reflection: march the reflected ray through the depth buffer, else the sky.
    let r = reflect(-v, n);
    var refl = sky_radiance(normalize(vec3<f32>(r.x, abs(r.y), r.z)));
    var p = i.world;
    let step_len = 0.4 + dist * 0.02;
    var hit = false;
    for (var k = 0; k < 24; k++) {
        p += r * step_len * (1.0 + f32(k) * 0.15);
        let s = to_uv(p);
        if (any(s.xy < vec2<f32>(0.0)) || any(s.xy > vec2<f32>(1.0))) { break; }
        let d = textureLoad(t_depth, vec2<i32>(s.xy * size), 0);
        if (d > s.z) {
            let sp = world_from_depth(s.xy, d);
            if (distance(sp, p) < step_len * 3.0) {
                let edge = min(min(s.x, 1.0 - s.x), min(s.y, 1.0 - s.y));
                refl = mix(refl, textureSampleLevel(t_scene, samp, s.xy, 0.0).rgb, clamp(edge * 10.0, 0.0, 1.0));
                hit = true;
            }
            break;
        }
    }
    // The sun's glint.
    let l = g.sun_dir.xyz;
    let h = normalize(v + l);
    let a = 0.06;
    let nh = max(dot(n, h), 0.0);
    let dd = nh * nh * (a * a - 1.0) + 1.0;
    let ggx = a * a / (PI * dd * dd);
    let sun = g.sun_illum.rgb * textureSampleLevel(t_trans, samp, transmittance_uv(cam_r(), l.y), 0.0).rgb;
    let glint = sun * ggx * fres * max(dot(n, l), 0.0) * 0.25 / nv;

    var c = mix(under, refl, fres) + glint;
    c = aerial_perspective(c, uv, dist, t_ap, samp);
    if ((g.debug.x & 128u) != 0u) {
        // Stripes that run along the flow: on a straight reach they should follow the banks.
        let fuv = vec2<f32>((i.world.x - flow_at.x) / flow_at.z, (i.world.z - flow_at.y) / flow_at.z);
        let f = textureSampleLevel(t_flow, samp, clamp(fuv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0);
        let dir = vec2<f32>(f.r * 2.0 - 1.0, -(f.g * 2.0 - 1.0));
        let across = vec2<f32>(-dir.y, dir.x) / max(length(dir), 1e-3);
        let stripe = step(0.5, fract(dot(i.world.xz - flow_at.xy, across) * 0.2));
        c = mix(vec3<f32>(0.02), vec3<f32>(0.9, 0.3, 0.1), stripe * f.a);
    }
    return vec4<f32>(c, 1.0);
}

fn sky_irradiance_up() -> vec3<f32> {
    // SH irradiance toward +Y (render up), as in the lighting pass.
    let b = sh_basis(vec3<f32>(0.0, 0.0, 1.0));
    var a = array<f32, 9>(PI, 2.0943951, 2.0943951, 2.0943951, 0.785398, 0.785398, 0.785398, 0.785398, 0.785398);
    var e = vec3<f32>(0.0);
    for (var k = 0; k < 9; k++) { e += sky_sh[k].rgb * a[k] * b[k]; }
    return max(e, vec3<f32>(0.0)) * g.sun_illum.rgb;
}
