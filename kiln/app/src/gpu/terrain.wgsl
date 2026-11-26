// Terrain into the G-buffer: up to 16 land textures per quadrant, blended by per-vertex weights,
// sharpened by each texture's relief (its ORM height where a material override has one, else
// its luminance) so stones and grass interlock instead of cross-fading. Land textures live in
// texture arrays, one per block format and size (up to 6), per role: albedo, normal, ORM.

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;
@group(1) @binding(0) var d0: texture_2d_array<f32>;
@group(1) @binding(1) var d1: texture_2d_array<f32>;
@group(1) @binding(2) var d2: texture_2d_array<f32>;
@group(1) @binding(3) var d3: texture_2d_array<f32>;
@group(1) @binding(4) var d4: texture_2d_array<f32>;
@group(1) @binding(5) var d5: texture_2d_array<f32>;
@group(1) @binding(6) var n0: texture_2d_array<f32>;
@group(1) @binding(7) var n1: texture_2d_array<f32>;
@group(1) @binding(8) var n2: texture_2d_array<f32>;
@group(1) @binding(9) var n3: texture_2d_array<f32>;
@group(1) @binding(10) var n4: texture_2d_array<f32>;
@group(1) @binding(11) var n5: texture_2d_array<f32>;
@group(1) @binding(12) var o0: texture_2d_array<f32>;
@group(1) @binding(13) var o1: texture_2d_array<f32>;
@group(1) @binding(14) var o2: texture_2d_array<f32>;
@group(1) @binding(15) var o3: texture_2d_array<f32>;
@group(1) @binding(16) var o4: texture_2d_array<f32>;
@group(1) @binding(17) var o5: texture_2d_array<f32>;

// Per slot: refs = (albedo, normal, ORM, flags), each ref array * 256 + layer (0xffff: none);
// scale = UV scale xy; tint = albedo tint rgb.
// scale.zw = detail tiles per terrain uv, detail albedo strength; tint.w = detail normal
// strength; drefs = the detail maps' refs and flags.
struct Palette {
    refs: array<vec4<u32>, 16>,
    scale: array<vec4<f32>, 16>,
    tint: array<vec4<f32>, 16>,
    drefs: array<vec4<u32>, 16>,
};
@group(2) @binding(0) var<uniform> palette: Palette;

const F_ORM_AO: u32 = 1024u;
const F_ORM_ROUGH: u32 = 2048u;
const F_ORM_METAL: u32 = 4096u;
const F_ORM_HEIGHT: u32 = 8192u;
const F_FLIP_GREEN: u32 = 16384u;
const F_NORMAL_XY: u32 = 32768u;
const F_DETAIL: u32 = 65536u;
const F_DETAIL_NORMAL_XY: u32 = 131072u;
const F_SNOW: u32 = 524288u;
const F_SNOW_MIXED: u32 = 2097152u;

const DETAIL_FAR: f32 = 60.0;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) w0: vec4<f32>,
    @location(5) w1: vec4<f32>,
    @location(6) w2: vec4<f32>,
    @location(7) w3: vec4<f32>,
};
struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) w0: vec4<f32>,
    @location(4) w1: vec4<f32>,
    @location(5) w2: vec4<f32>,
    @location(6) w3: vec4<f32>,
    @location(7) cur: vec4<f32>,
    @location(8) prev: vec4<f32>,
    @location(9) world: vec3<f32>,
};

@vertex
fn vs(v: VIn) -> VOut {
    var o: VOut;
    let w = vec4<f32>(v.pos, 1.0);
    o.clip = g.view_proj * w;
    o.normal = v.normal;
    o.uv = v.uv;
    o.color = v.color;
    o.w0 = v.w0;
    o.w1 = v.w1;
    o.w2 = v.w2;
    o.w3 = v.w3;
    o.cur = g.unjit_view_proj * w;
    o.prev = g.prev_view_proj * w;
    o.world = v.pos;
    return o;
}

fn albedo_at(r: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    if (r == 0xffffu) { return vec4<f32>(0.18, 0.16, 0.13, 1.0); }
    let a = r >> 8u;
    let l = i32(r & 255u);
    if (a == 0u) { return textureSampleGrad(d0, samp, uv, l, dx, dy); }
    if (a == 1u) { return textureSampleGrad(d1, samp, uv, l, dx, dy); }
    if (a == 2u) { return textureSampleGrad(d2, samp, uv, l, dx, dy); }
    if (a == 3u) { return textureSampleGrad(d3, samp, uv, l, dx, dy); }
    if (a == 4u) { return textureSampleGrad(d4, samp, uv, l, dx, dy); }
    return textureSampleGrad(d5, samp, uv, l, dx, dy);
}
fn normal_at(r: u32, flags: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    if (r == 0xffffu) { return vec3<f32>(0.0, 0.0, 1.0); }
    let a = r >> 8u;
    let l = i32(r & 255u);
    var t = vec4<f32>(0.5, 0.5, 1.0, 1.0);
    if (a == 0u) { t = textureSampleGrad(n0, samp, uv, l, dx, dy); }
    if (a == 1u) { t = textureSampleGrad(n1, samp, uv, l, dx, dy); }
    if (a == 2u) { t = textureSampleGrad(n2, samp, uv, l, dx, dy); }
    if (a == 3u) { t = textureSampleGrad(n3, samp, uv, l, dx, dy); }
    if (a == 4u) { t = textureSampleGrad(n4, samp, uv, l, dx, dy); }
    if (a == 5u) { t = textureSampleGrad(n5, samp, uv, l, dx, dy); }
    var n = t.xyz * 2.0 - 1.0;
    if ((flags & F_NORMAL_XY) != 0u) { n.z = sqrt(max(1.0 - dot(n.xy, n.xy), 0.0)); }
    if ((flags & F_FLIP_GREEN) != 0u) { n.y = -n.y; }
    return n;
}
fn albedo_lod(r: u32, lod: f32) -> vec3<f32> {
    if (r == 0xffffu) { return vec3<f32>(0.18, 0.16, 0.13); }
    let a = r >> 8u;
    let l = i32(r & 255u);
    let c = vec2<f32>(0.5);
    if (a == 0u) { return textureSampleLevel(d0, samp, c, l, lod).rgb; }
    if (a == 1u) { return textureSampleLevel(d1, samp, c, l, lod).rgb; }
    if (a == 2u) { return textureSampleLevel(d2, samp, c, l, lod).rgb; }
    if (a == 3u) { return textureSampleLevel(d3, samp, c, l, lod).rgb; }
    if (a == 4u) { return textureSampleLevel(d4, samp, c, l, lod).rgb; }
    return textureSampleLevel(d5, samp, c, l, lod).rgb;
}
fn orm_at(r: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    if (r == 0xffffu) { return vec4<f32>(1.0, 0.85, 0.0, 0.5); }
    let a = r >> 8u;
    let l = i32(r & 255u);
    if (a == 0u) { return textureSampleGrad(o0, samp, uv, l, dx, dy); }
    if (a == 1u) { return textureSampleGrad(o1, samp, uv, l, dx, dy); }
    if (a == 2u) { return textureSampleGrad(o2, samp, uv, l, dx, dy); }
    if (a == 3u) { return textureSampleGrad(o3, samp, uv, l, dx, dy); }
    if (a == 4u) { return textureSampleGrad(o4, samp, uv, l, dx, dy); }
    return textureSampleGrad(o5, samp, uv, l, dx, dy);
}

struct GOut {
    @location(0) albedo: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) material: vec4<f32>,
    @location(3) velocity: vec2<f32>,
};

@fragment
fn fs(i: VOut) -> GOut {
    if (hide_lod(surface_detail(i.world.xz, 8u), false, i.clip.xy, lod_phase())) { discard; }
    var w = array<f32, 16>(i.w0.x, i.w0.y, i.w0.z, i.w0.w, i.w1.x, i.w1.y, i.w1.z, i.w1.w, i.w2.x, i.w2.y, i.w2.z, i.w2.w, i.w3.x, i.w3.y, i.w3.z, i.w3.w);
    let dx0 = dpdx(i.uv);
    let dy0 = dpdy(i.uv);
    // Detail fades out with distance.
    let fade = select(0.0, 1.0 - smoothstep(DETAIL_FAR * 0.6, DETAIL_FAR, distance(g.cam_pos.xyz, i.world)), (g.debug.x & 512u) == 0u);
    // First pass: each texture's albedo, ORM and a height.
    var col: array<vec3<f32>, 16>;
    var dn: array<vec2<f32>, 16>;
    var ormv: array<vec4<f32>, 16>;
    var hgt: array<f32, 16>;
    var top = 0.0;
    var total = 0.0;
    for (var k = 0; k < 16; k++) {
        total += w[k];
    }
    for (var k = 0; k < 16; k++) {
        w[k] = w[k] / max(total, 1e-4);
        if (w[k] > 0.003) {
            let r = palette.refs[k];
            let s = palette.scale[k].xy;
            let uv = i.uv * s;
            var c = albedo_at(r.x, uv, dx0 * s, dy0 * s).rgb * palette.tint[k].rgb;
            var o = orm_at(r.z, uv, dx0 * s, dy0 * s);
            dn[k] = vec2<f32>(0.0);
            let dr = palette.drefs[k];
            if ((dr.w & F_DETAIL) != 0u && fade > 0.0) {
                // Detail: the scan at its real size, planar in world space (terrain uv is world).
                let m = palette.scale[k].z;
                let duv = i.uv * m;
                let ddx = dx0 * m;
                let ddy = dy0 * m;
                let da = albedo_at(dr.x, duv, ddx, ddy).rgb;
                let mean = albedo_lod(dr.x, 16.0);
                c *= mix(vec3<f32>(1.0), clamp(da / max(mean, vec3<f32>(0.02)), vec3<f32>(0.3), vec3<f32>(2.0)), palette.scale[k].w * fade);
                var d = normal_at(dr.y, dr.w & F_FLIP_GREEN, duv, ddx, ddy).xy;
                dn[k] = d * palette.tint[k].w * fade;
                let dorm = orm_at(dr.z, duv, ddx, ddy);
                if ((dr.w & F_ORM_ROUGH) != 0u) { o.g = mix(select(0.85, o.g, (r.w & F_ORM_ROUGH) != 0u), dorm.g, fade); }
                if ((dr.w & F_ORM_AO) != 0u) { o.r = select(1.0, o.r, (r.w & F_ORM_AO) != 0u) * mix(1.0, dorm.r, fade); }
            }
            col[k] = c;
            if ((r.w & F_SNOW) != 0u && (g.debug.x & 8192u) == 0u) {
                col[k] = snow_lift(c, luma(albedo_lod(r.x, 16.0) * palette.tint[k].rgb), (r.w & F_SNOW_MIXED) != 0u);
            }
            ormv[k] = o;
            let relief = select(luma(c), o.a, (r.w & F_ORM_HEIGHT) != 0u);
            hgt[k] = w[k] + relief * 0.35;
            top = max(top, hgt[k]);
        }
    }
    // Height blend: textures within a narrow band of the tallest keep their share.
    var albedo = vec3<f32>(0.0);
    var nts = vec3<f32>(0.0);
    var rough = 0.0;
    var ao = 0.0;
    var metal = 0.0;
    var grass = 0.0;
    var stones = 0.0;
    var wsum = 0.0;
    let band = 0.2;
    for (var k = 0; k < 16; k++) {
        if (w[k] > 0.003) {
            let b = max(hgt[k] - top + band, 0.0);
            if (b > 0.0) {
                let r = palette.refs[k];
                let s = palette.scale[k].xy;
                albedo += col[k] * b;
                // UDN: the detail normal tilts the layer's own normal.
                let ln = normal_at(r.y, r.w, i.uv * s, dx0 * s, dy0 * s);
                nts += vec3<f32>(ln.xy + dn[k], ln.z) * b;
                let o = ormv[k];
                let dflags = palette.drefs[k].w;
                rough += select(0.85, o.g, ((r.w | dflags) & F_ORM_ROUGH) != 0u) * b;
                ao += select(1.0, o.r, ((r.w | dflags) & F_ORM_AO) != 0u) * b;
                metal += select(0.0, o.b, (r.w & F_ORM_METAL) != 0u) * b;
                grass += f32((r.w >> 24u) & 15u) / 15.0 * b;
                stones += f32((r.w >> 28u) & 15u) / 15.0 * b;
                wsum += b;
            }
        }
    }
    let inv = 1.0 / max(wsum, 1e-4);
    albedo = albedo * inv * i.color.rgb;
    nts = nts * inv;
    // Terrain frame: tangent east (+U), bitangent south (+V).
    let n = normalize(i.normal);
    let t = normalize(vec3<f32>(1.0, 0.0, 0.0) - n * n.x);
    let b = -cross(n, t);
    var nw = normalize(t * nts.x + b * nts.y + n * max(nts.z, 0.05));
    if ((g.debug.x & 2u) != 0u) { nw = n; }
    var surface_rough = rough * inv;
    // Past the blades, the grass canopy over this ground (the bake's density, as grass.wgsl reads it).
    let canopy = grass_canopy(albedo, grass * inv * smoothstep(0.75, 0.9, n.y), i.world, false);
    if (canopy.cover > 0.0) {
        albedo = mix(albedo, canopy.colour, canopy.cover);
        nw = normalize(mix(nw, n, canopy.cover * 0.7));
        surface_rough = mix(surface_rough, 0.9, canopy.cover);
    }
    var o: GOut;
    o.albedo = vec4<f32>(albedo, 0.0);
    o.normal = vec4<f32>(oct_encode(nw), surface_rough, 0.0);
    // In the ground bake (debug.y = 1) the emissive channel carries grass density instead.
    let bake = select(0.0, grass * inv * smoothstep(0.75, 0.9, n.y), g.debug.y == 1u);
    let fourth = select(metal * inv, stones * inv, g.debug.y == 1u);
    // Grass reflects the sky off thin blades: about 15% of a solid surface's specular coverage.
    o.material = vec4<f32>(mix(0.03, 0.0045, canopy.cover) * 12.5, ao * inv, bake, fourth);
    let c = i.cur.xy / i.cur.w;
    let pp = i.prev.xy / i.prev.w;
    o.velocity = (c - pp) * vec2<f32>(0.5, -0.5);
    return o;
}
