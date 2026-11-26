// Geometry: fills the G-buffer (albedo, normal + roughness, material, motion) and the shadow maps.

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;

struct Mat {
    alpha_test: f32,
    flags: u32,
    rough: f32,
    f0: f32,
    uv: vec4<f32>,       // offset xy, scale zw
    emissive: vec4<f32>, // rgb, unused
    tint: vec4<f32>,     // albedo tint rgb, parallax depth (uv units)
    detail: vec4<f32>,   // detail tiles per metre, albedo strength, normal strength, fade distance (m)
    snow_dir: vec4<f32>,  // snow direction (render space), unused
    snow_fall: vec4<f32>, // falloff scale, falloff bias, noise and texture repeats per metre
    snow_tint: vec4<f32>, // snow albedo tint (linear), normal dampener
    skin: vec4<u32>,     // FaceGen complexion maps, blended face-card coverage
};
@group(1) @binding(0) var t_diff: texture_2d<f32>;
@group(1) @binding(1) var t_norm: texture_2d<f32>;
@group(1) @binding(2) var<uniform> mat: Mat;
// Material override ORM: R = AO, G = roughness, B = metalness, A = height (0.5 = the surface).
@group(1) @binding(3) var t_orm: texture_2d<f32>;
// Detail mode: a scan's albedo, normal and ORM, projected in world space over Skyrim's maps.
@group(1) @binding(4) var t_dalb: texture_2d<f32>;
@group(1) @binding(5) var t_dnrm: texture_2d<f32>;
@group(1) @binding(6) var t_dorm: texture_2d<f32>;
// Skyrim's global snow textures for directional materials.
@group(1) @binding(7) var t_sdiff: texture_2d<f32>;
@group(1) @binding(8) var t_snrm: texture_2d<f32>;
@group(1) @binding(9) var t_snoise: texture_2d<f32>;
@group(1) @binding(10) var t_sdet: texture_2d<f32>;

const F_TWO_SIDED: u32 = 1u;
const F_NORMAL_MAP: u32 = 4u;
const F_VCOL: u32 = 8u;
const F_FOLIAGE: u32 = 16u;
const F_SPEC: u32 = 32u;
const F_BILLBOARD: u32 = 64u;
const F_GRASS: u32 = 128u;
const F_ORM_AO: u32 = 1024u;
const F_ORM_ROUGH: u32 = 2048u;
const F_ORM_METAL: u32 = 4096u;
const F_ORM_HEIGHT: u32 = 8192u;
const F_FLIP_GREEN: u32 = 16384u;
const F_NORMAL_XY: u32 = 32768u;
const PARALLAX_FAR: f32 = 20.0;
const F_DETAIL: u32 = 65536u;
const F_DETAIL_NORMAL_XY: u32 = 131072u;
const F_VERTEX_ALPHA: u32 = 262144u;
const F_SNOW: u32 = 524288u;
const F_SNOW_LOD: u32 = 1048576u;
const F_LAND_PAINT: u32 = 2097152u;

// Skyrim multiplies the vertex alpha into the cut-out for Vertex_Alpha shapes.
fn vertex_alpha(a: f32, c: vec4<f32>) -> f32 {
    return a * select(1.0, c.a, (mat.flags & F_VERTEX_ALPHA) != 0u);
}

struct Detail { albedo: vec3<f32>, normal: vec3<f32>, rough: f32, ao: f32 };

// Detail over the macro surface: triplanar in world space (no dependence on Skyrim's UVs), the
// normal by UDN blending per plane (after Ben Golus), the albedo as a high-pass (the scan over
// its own mean colour), roughness and AO from its ORM. `fade` scales it all.
fn detail_layer(world: vec3<f32>, wdx: vec3<f32>, wdy: vec3<f32>, ng: vec3<f32>, n: vec3<f32>, albedo: vec3<f32>, rough: f32, fade: f32) -> Detail {
    var bw = pow(abs(ng), vec3<f32>(4.0));
    bw = bw / (bw.x + bw.y + bw.z);
    let p = world * mat.detail.x;
    let dx = wdx * mat.detail.x;
    let dy = wdy * mat.detail.x;
    var uv = array<vec2<f32>, 3>(p.zy, p.xz, p.xy);
    var gx = array<vec2<f32>, 3>(dx.zy, dx.xz, dx.xy);
    var gy = array<vec2<f32>, 3>(dy.zy, dy.xz, dy.xy);
    var w = array<f32, 3>(bw.x, bw.y, bw.z);
    var a = vec3<f32>(0.0);
    var o = vec4<f32>(0.0);
    var t = array<vec2<f32>, 3>(vec2<f32>(0.0), vec2<f32>(0.0), vec2<f32>(0.0));
    let s = sign(ng + vec3<f32>(1e-5));
    for (var k = 0; k < 3; k++) {
        if (w[k] > 0.01) {
            a += textureSampleGrad(t_dalb, samp, uv[k], gx[k], gy[k]).rgb * w[k];
            o += textureSampleGrad(t_dorm, samp, uv[k], gx[k], gy[k]) * w[k];
            var d = textureSampleGrad(t_dnrm, samp, uv[k], gx[k], gy[k]).xy * 2.0 - 1.0;
            if ((mat.flags & F_FLIP_GREEN) != 0u) { d.y = -d.y; }
            d.x *= s[k];
            t[k] = d * mat.detail.z * fade;
        }
    }
    // UDN: each plane's detail tilts the macro normal in that plane's own axes.
    let nx = vec3<f32>(t[0] + n.zy, n.x);
    let ny = vec3<f32>(t[1] + n.xz, n.y);
    let nz = vec3<f32>(t[2] + n.xy, n.z);
    var out: Detail;
    out.normal = normalize(nx.zyx * bw.x + ny.xzy * bw.y + nz.xyz * bw.z);
    let mean = textureSampleLevel(t_dalb, samp, vec2<f32>(0.5), 16.0).rgb;
    let ratio = clamp(a / max(mean, vec3<f32>(0.02)), vec3<f32>(0.3), vec3<f32>(2.0));
    out.albedo = albedo * mix(vec3<f32>(1.0), ratio, mat.detail.y * fade);
    out.rough = select(rough, mix(rough, o.g, fade), (mat.flags & F_ORM_ROUGH) != 0u);
    out.ao = select(1.0, mix(1.0, o.r, fade), (mat.flags & F_ORM_AO) != 0u);
    return out;
}
// Matches GRASS_FAR in gpu.rs and the dense blades' reach, so tufts and blades end together.
const GRASS_FAR: f32 = 110.0;

// Grass in the wind: tips sway on slow gusts, with a per-tuft phase, and the tuft shrinks
// away as it nears the end of the grass range.
fn grass_world(w: vec3<f32>, origin: vec3<f32>, local_h: f32, t: f32) -> vec3<f32> {
    let d = distance(origin, g.cam_pos.xyz);
    let keep = 1.0 - smoothstep(GRASS_FAR * 0.7, GRASS_FAR, d);
    let p = origin + (w - origin) * keep;
    let k = clamp(local_h, 0.0, 1.0);
    let phase = dot(origin.xz, vec2<f32>(0.37, 0.21));
    let gust = sin(t * 1.3 + phase) * 0.6 + sin(t * 2.9 + phase * 1.7) * 0.25;
    return p + vec3<f32>(0.8, 0.0, 0.5) * gust * 0.06 * k * k * keep;
}

// A billboard turns about the vertical to face `toward`; `off` is its corner (x across, y up).
fn billboard(base: vec3<f32>, off: vec2<f32>, toward: vec3<f32>) -> vec3<f32> {
    let f = normalize(vec3<f32>(toward.x, 0.0, toward.z) + vec3<f32>(1e-5, 0.0, 0.0));
    let right = vec3<f32>(f.z, 0.0, -f.x);
    return base + right * off.x + vec3<f32>(0.0, off.y, 0.0);
}

const F_DISTANT: u32 = 256u;
const LOD_SURFACE: u32 = 1u;
const LOD_INSTANCE: u32 = 2u;
const LOD_ROOT: u32 = 3u;
const LOD_SEGMENT: u32 = 4u;
const LOD_LANDMARK: u32 = 5u;
const LOD_AGGREGATE: u32 = 6u;
const LOD_MEADOW: u32 = 8u;
const LOD_CITY_DETAIL: u32 = 10u;
const LOD_CITY_PROXY: u32 = 11u;
const LOD_SCENERY: u32 = 12u;
const LOD_TREE_STAND: u32 = 13u;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) tangent: vec4<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
    @location(9) p0: vec4<f32>,
    @location(10) p1: vec4<f32>,
    @location(11) p2: vec4<f32>,
    @location(12) p3: vec4<f32>,
    @location(13) prev_pos: vec3<f32>,
};
// Readiness belongs to the placement or native BTO segment, even on the
// opposite side of the source CELL boundary. A billboard keeps its unrotated root.
fn object_detail(v: VIn, base: vec3<f32>) -> f32 {
    let mode = mat.flags >> 24u;
    if (mode == LOD_TREE_STAND) {
        let card = (mat.flags & F_BILLBOARD) != 0u;
        let root = select(v.m3.xz, base.xz, card);
        let horizon = smoothstep(330.0, 460.0, distance(root, g.cam_pos.xz));
        if (card) { return horizon; }
        let owner = vec2<i32>(i32(v.p0.w), i32(v.p1.w));
        let near = select(0.0, readiness(owner, 0u) * detail_distance(root), g.near_origin.z != 0);
        return max(near, horizon);
    }
    if (g.near_origin.z == 0) { return 1.0; }
    if (mode < LOD_INSTANCE || mode == LOD_AGGREGATE || mode == LOD_MEADOW) { return 0.0; }
    var owner = vec2<i32>(i32(v.p0.w), i32(v.p1.w));
    var root = v.m3.xz;
    if ((mat.flags & F_BILLBOARD) != 0u) {
        root = base.xz;
        owner = source_cell(root);
    }
    let ready = readiness(owner, 0u);
    if (mode == LOD_ROOT || (mode == LOD_SCENERY && (mat.flags & (1u << 22u)) != 0u)) {
        return ready * detail_distance(root);
    }
    return ready;
}

fn hide_geometry(p: vec2<f32>, object: f32, pixel: vec2<f32>, phase: f32) -> bool {
    let mode = mat.flags >> 24u;
    if (mode == LOD_CITY_DETAIL || mode == LOD_CITY_PROXY) {
        let coverage = 1.0 - smoothstep(g.proj.z, g.proj.w, distance(p, g.cam_pos.xz));
        return hide_coverage(coverage, mode == LOD_CITY_PROXY, pixel, phase);
    }
    if (mode == LOD_TREE_STAND) {
        return hide_coverage(object, (mat.flags & F_BILLBOARD) == 0u, pixel, phase);
    }
    if (mode == LOD_MEADOW) { return false; }
    if (g.near_origin.z == 0) {
        // Static shots omit the resident rectangle when building the backdrop.
        if (mode == LOD_LANDMARK || mode == LOD_SCENERY) {
            let reach = select(select(500.0, 300.0, (mat.flags & F_FOLIAGE) != 0u), g.proj.w, mode == LOD_LANDMARK);
            let start = select(0.75 * reach, g.proj.z, mode == LOD_LANDMARK);
            return hide_coverage(smoothstep(start, reach, distance(p, g.cam_pos.xz)), true, pixel, phase);
        }
        return false;
    }
    if (mode == 0u) { return false; }
    var detail = object;
    if (mode == LOD_SCENERY) {
        let reach = select(500.0, 300.0, (mat.flags & F_FOLIAGE) != 0u);
        let close = select(detail * detail_distance(p), detail, (mat.flags & (1u << 22u)) != 0u);
        detail = max(close, smoothstep(reach * 0.75, reach, distance(p, g.cam_pos.xz)));
    }
    if (mode == LOD_SURFACE) { detail = surface_detail(p, 8u); }
    if (mode == LOD_AGGREGATE) { detail = surface_detail(p, 0u); }
    if (mode == LOD_INSTANCE || mode == LOD_SEGMENT || mode == LOD_LANDMARK) { detail *= detail_distance(p); }
    if (mode == LOD_LANDMARK) {
        detail = max(detail, smoothstep(g.proj.z, g.proj.w, distance(p, g.cam_pos.xz)));
    }
    return hide_lod(detail, (mat.flags & F_DISTANT) != 0u, pixel, phase);
}

// Every vertex of a card or placed tree shares its root. Clip a completely hidden
// representation before it rasterizes overlapping branches in the camera and shadow maps.
fn hidden_root(coverage: f32) -> bool {
    let mode = mat.flags >> 24u;
    if (mode == LOD_TREE_STAND) {
        return select(coverage >= 1.0, coverage <= 0.0, (mat.flags & F_BILLBOARD) != 0u);
    }
    if (g.near_origin.z == 0) { return false; }
    if (mode == LOD_ROOT) {
        return select(coverage <= 0.0, coverage >= 1.0, (mat.flags & F_DISTANT) != 0u);
    }
    return mode == LOD_SCENERY && (mat.flags & (1u << 22u)) != 0u && coverage >= 1.0;
}

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) tangent: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) cur: vec4<f32>,
    @location(5) prev: vec4<f32>,
    @location(6) world: vec3<f32>,
    @location(7) @interpolate(flat) object_detail: f32,
};

@vertex
fn vs(v: VIn) -> VOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let prev_model = mat4x4<f32>(vec4<f32>(v.p0.xyz, 0.0), vec4<f32>(v.p1.xyz, 0.0), v.p2, v.p3);
    var w = model * vec4<f32>(v.pos, 1.0);
    var o: VOut;
    o.object_detail = object_detail(v, w.xyz);
    if (hidden_root(o.object_detail)) {
        o.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
        return o;
    }
    o.normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    o.tangent = vec4<f32>((model * vec4<f32>(v.tangent.xyz, 0.0)).xyz, v.tangent.w);
    var prev_w = prev_model * vec4<f32>(v.prev_pos, 1.0);
    if ((mat.flags & F_GRASS) != 0u) {
        // Mesh height in game units; Skyrim's grass stands about 40-60 tall.
        let lh = v.pos.z / 50.0;
        prev_w = vec4<f32>(grass_world(w.xyz, model[3].xyz, lh, g.jitter.z), 1.0);
        w = vec4<f32>(grass_world(w.xyz, model[3].xyz, lh, g.params.y), 1.0);
        o.normal = normalize(normalize(o.normal) + vec3<f32>(0.0, 1.2, 0.0));
    }
    if ((mat.flags & F_BILLBOARD) != 0u) {
        let to_cam = g.cam_pos.xyz - w.xyz;
        w = vec4<f32>(billboard(w.xyz, v.normal.xy, to_cam), 1.0);
        let f = normalize(vec3<f32>(to_cam.x, 0.0, to_cam.z) + vec3<f32>(1e-5, 0.0, 0.0));
        let right = vec3<f32>(f.z, 0.0, -f.x);
        // This atlas depicts a crown. Interpolate across its rounded envelope so
        // the sunny and shaded flanks follow the light as the camera circles it.
        o.normal = normalize(f * 0.42 + right * sign(v.normal.x) * 0.88 + vec3<f32>(0.0, 0.85, 0.0));
        o.tangent = vec4<f32>(right, 1.0);
    }
    if ((mat.flags >> 24u) == LOD_MEADOW) {
        let root = w.xyz;
        let dist = distance(root.xz, g.cam_pos.xz);
        let near = surface_detail(root.xz, 8u);
        let keep = (1.0 - near * (1.0 - smoothstep(GRASS_FAR * 0.63, GRASS_FAR * 0.95, dist))) *
                   (1.0 - smoothstep(310.0, 480.0, dist));
        let fine = select(0.0, near, g.near_origin.z != 0);
        let base = root + vec3<f32>(0.0, fine * v.normal.z, 0.0);
        let tip = billboard(base, v.normal.xy * keep, g.cam_pos.xyz - base);
        // Cut the strip into the slope along its whole width as it turns.
        let ground = normalize(v.tangent.xyz);
        w = vec4<f32>(tip + vec3<f32>(0.0, -dot(ground.xz, tip.xz - base.xz) / max(ground.y, 0.5), 0.0), 1.0);
        prev_w = w;
        o.normal = ground;
        o.tangent = vec4<f32>(normalize(vec3<f32>(ground.y, -ground.x, 0.0)), 1.0);
    }
    o.clip = g.view_proj * w;
    o.world = w.xyz;
    o.uv = v.uv * mat.uv.zw + mat.uv.xy;
    o.color = v.color;
    o.cur = g.unjit_view_proj * w;
    o.prev = g.prev_view_proj * prev_w;
    if ((mat.flags & F_BILLBOARD) != 0u) { o.prev = g.prev_view_proj * w; }
    return o;
}

struct GOut {
    @location(0) albedo: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) material: vec4<f32>,
    @location(3) velocity: vec2<f32>,
};

// Alpha with mip coverage kept: distant pine needles otherwise thin out to nothing.
fn cutout_alpha(a: f32, uv: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(t_diff));
    let dx = dpdx(uv * size);
    let dy = dpdy(uv * size);
    let lod = max(0.0, 0.5 * log2(max(dot(dx, dx), dot(dy, dy))));
    return a * (1.0 + lod * 0.25);
}

// Parallax occlusion mapping from the ORM height: march the view ray down through the height
// field in layers, then interpolate between the last two.
fn parallax(uv: vec2<f32>, vt: vec3<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec2<f32> {
    let steps = mix(24.0, 8.0, clamp(vt.z, 0.0, 1.0));
    let layer = 1.0 / steps;
    let du = vt.xy / max(vt.z, 0.15) * mat.tint.w * layer;
    var cur = uv;
    var depth = 0.0;
    var h = 1.0 - textureSampleGrad(t_orm, samp, cur, dx, dy).a;
    var prev_uv = cur;
    var prev_gap = h;
    for (var k = 0; k < 32; k++) {
        if (f32(k) >= steps || depth >= h) { break; }
        prev_uv = cur;
        prev_gap = h - depth;
        cur -= du;
        depth += layer;
        h = 1.0 - textureSampleGrad(t_orm, samp, cur, dx, dy).a;
    }
    let after = h - depth;
    let t = clamp(after / (after - prev_gap - 1e-5), 0.0, 1.0);
    return mix(cur, prev_uv, t);
}

// Distant LAND carries two source LTEX ids and a blend factor per control point.
// Merge the three triangle corners before sampling, so an unbroken field costs one
// native tile lookup per role. The mip tiles wrap inside their own padded rectangle.
struct PaintedGround { albedo: vec3<f32>, normal: vec3<f32> };
fn painted_ground(world: vec3<f32>, wdx: vec3<f32>, wdy: vec3<f32>, ng: vec3<f32>, horizon: vec3<f32>) -> PaintedGround {
    let dims = textureDimensions(t_orm);
    let edge = i32(dims.y) - 1;
    let grid = clamp((vec2<f32>(world.x, -world.z) - mat.detail.yz) * mat.detail.x, vec2<f32>(0.0), vec2<f32>(f32(edge)));
    let p = min(vec2<i32>(grid), vec2<i32>(edge - 1));
    let f = grid - vec2<f32>(p);
    let lower = f.x >= f.y;
    let corners = array<vec2<i32>,3>(p, p + select(vec2<i32>(0,1),vec2<i32>(1,0),lower), p + vec2<i32>(1));
    let bary = vec3<f32>(1.0 - max(f.x,f.y), abs(f.x-f.y), min(f.x,f.y));
    var ids: array<u32,6>;
    var weights: array<f32,6>;
    var count = 0u;
    for (var j = 0u; j < 3u; j++) {
        let paint = textureLoad(t_orm, corners[j], 0).rgb;
        let pair = vec2<u32>(round(paint.rg * 255.0));
        for (var k = 0u; k < 2u; k++) {
            let weight = bary[j] * select(1.0 - paint.b, paint.b, k == 1u);
            if (weight < 0.003) { continue; }
            var slot = 0u;
            while (slot < count && ids[slot] != pair[k]) { slot++; }
            if (slot == count) { ids[slot] = pair[k]; count++; }
            weights[slot] += weight;
        }
    }
    // The near shader interlocks neighbouring layers across a 0.2-wide height band.
    var highest = 0.0;
    for (var k = 0u; k < count; k++) { highest = max(highest,weights[k]); }
    let side = u32(mat.detail.w);
    let coord = world.xz / 7.3152;
    let tile_scale = 0.5 / f32(side);
    let dx = wdx.xz * (tile_scale / 7.3152);
    let dy = wdy.xz * (tile_scale / 7.3152);
    let tint_uv = (grid + vec2<f32>(f32(dims.y) + 0.5, 0.5)) / vec2<f32>(dims);
    let tint = textureSampleLevel(t_orm, samp, tint_uv, 0.0).rgb;
    var colour = vec3<f32>(0.0);
    var normal = vec3<f32>(0.0);
    var total = 0.0;
    for (var k = 0u; k < count; k++) {
        let weight = max(0.0, weights[k] - highest + 0.28);
        if (weight <= 0.0) { continue; }
        var c = horizon;
        var n = vec3<f32>(0.0,0.0,1.0);
        if (ids[k] != 255u) {
            let origin = vec2<f32>(vec2<u32>(ids[k] % side,ids[k] / side));
            let uv = (origin + 0.25 + 0.5 * fract(coord)) / f32(side);
            let source = textureSampleGrad(t_dalb, samp, uv, dx, dy);
            if (source.a > 0.001) {
                c = source.rgb;
                if (source.a < 0.99 && (g.debug.x & 8192u) == 0u) {
                    let encoded = round(source.a * 255.0);
                    let mixed = encoded >= 128.0;
                    let root_mean = (encoded - select(2.0,128.0,mixed)) / 120.0;
                    c = snow_lift(c, root_mean * root_mean, mixed);
                }
                c *= tint;
                n = textureSampleGrad(t_dnrm, samp, uv, dx, dy).rgb * 2.0 - 1.0;
            }
        }
        colour += weight * c;
        normal += weight * n;
        total += weight;
    }
    let tangent = normalize(vec3<f32>(1.0,0.0,0.0) - ng * ng.x);
    let mapped = normalize(tangent * normal.x - cross(ng,tangent) * normal.y + ng * max(normal.z, 0.01));
    return PaintedGround(colour / max(total,0.001), mapped);
}

@fragment
fn fs(i: VOut, @builtin(front_facing) front: bool) -> GOut {
    if (hide_geometry(i.world.xz, i.object_detail, i.clip.xy, lod_phase())) { discard; }
    var n = normalize(i.normal);
    if ((mat.flags & F_TWO_SIDED) != 0u && !front && (mat.flags >> 24u) != LOD_MEADOW) {
        n = -n;
    }
    let ng = n;
    let tg = i.tangent.xyz;
    let wdx = dpdx(i.world);
    let wdy = dpdy(i.world);
    if ((mat.flags & F_LAND_PAINT) != 0u) {
        // Beyond the transition the province costs a single sample of the original horizon.
        let horizon = textureSampleGrad(t_diff, samp, i.uv, dpdx(i.uv), dpdy(i.uv)).rgb;
        var colour = horizon;
        // The block's LOD normal map is in model space: red east, green up, blue north (settled by
        // comparing the normal buffer with the LOD mesh's own). It replaces the coarse mesh's
        // normal as the relief under the painted tiles.
        var relief = ng;
        if ((mat.flags & F_NORMAL_MAP) != 0u && (g.debug.x & 2u) == 0u) {
            let m = textureSampleGrad(t_norm, samp, i.uv, dpdx(i.uv), dpdy(i.uv)).rgb * 2.0 - 1.0;
            relief = normalize(vec3<f32>(m.r, m.g, -m.b));
            n = relief;
        }
        let blend = 1.0 - smoothstep(390.0, 560.0, distance(i.world.xz, g.cam_pos.xz));
        if (blend > 0.0) {
            let ground = painted_ground(i.world, wdx, wdy, relief, horizon);
            colour = mix(horizon, ground.albedo, blend);
            if ((g.debug.x & 2u) == 0u) { n = normalize(mix(relief,ground.normal,blend)); }
        }
        // The control texture's alpha holds the LAND paint's grass cover, interpolated in one sample.
        let dims = vec2<f32>(textureDimensions(t_orm));
        let grid = clamp((vec2<f32>(i.world.x, -i.world.z) - mat.detail.yz) * mat.detail.x, vec2<f32>(0.0), vec2<f32>(dims.y - 1.0));
        let grass = textureSampleLevel(t_orm, samp, (grid + 0.5) / dims, 0.0).a;
        let canopy = grass_canopy(colour, grass * smoothstep(0.75, 0.9, ng.y), i.world, true);
        colour = mix(colour, canopy.colour, canopy.cover);
        n = normalize(mix(n, relief, canopy.cover * 0.7));
        let velocity = (i.cur.xy / i.cur.w - i.prev.xy / i.prev.w) * vec2<f32>(0.5,-0.5);
        let f0 = mix(0.03, 0.0045, canopy.cover);
        return GOut(vec4<f32>(colour,0.0), vec4<f32>(oct_encode(n),mix(0.85, 0.9, canopy.cover),0.0), vec4<f32>(f0 * 12.5,1.0,0.0,0.0), velocity);
    }
    let replace = (mat.flags & F_DETAIL) == 0u;
    let tt = normalize(tg - n * dot(n, tg));
    let bt = cross(n, tt) * i.tangent.w;
    let dx = dpdx(i.uv);
    let dy = dpdy(i.uv);
    var uv = i.uv;
    // Parallax only up close, where relief is bigger than a few pixels.
    if (replace && (mat.flags & (F_ORM_HEIGHT | F_NORMAL_MAP)) == (F_ORM_HEIGHT | F_NORMAL_MAP) && distance(g.cam_pos.xyz, i.world) < PARALLAX_FAR) {
        let v = normalize(g.cam_pos.xyz - i.world);
        uv = parallax(uv, vec3<f32>(dot(v, tt), dot(v, bt), dot(v, n)), dx, dy);
    }
    let t = textureSampleGrad(t_diff, samp, uv, dx, dy);
    let a = cutout_alpha(vertex_alpha(t.a, i.color), i.uv);
    if ((mat.flags >> 24u) == LOD_MEADOW) {
        // The native alpha mip measures fractional plant cover. Preserve its gaps
        // under TAA instead of filling the entire group whenever the mip passes a cutoff.
        let coverage = smoothstep(0.05, 0.61, t.a) * i.color.a;
        if (hide_coverage(coverage, false, i.clip.xy, lod_phase())) { discard; }
    }
    if ((mat.flags & F_BILLBOARD) != 0u) {
        // The atlas has straight alpha and colour-dilated edges. Its filtered
        // mip already measures the remaining needles within a distant pixel.
        if (hide_coverage(smoothstep(0.06, 0.87, t.a), false, i.clip.xy, lod_phase())) { discard; }
    } else if (mat.skin.y != 0u) {
        if (hide_coverage(vertex_alpha(t.a, i.color), false, i.clip.xy, lod_phase())) { discard; }
    } else if (mat.alpha_test > 0.0 && a < mat.alpha_test) {
        discard;
    }
    let nm = textureSampleGrad(t_norm, samp, uv, dx, dy);
    let orm = textureSampleGrad(t_orm, samp, uv, dx, dy);
    var spec_mask = 1.0;
    if ((mat.flags & F_NORMAL_MAP) != 0u && (g.debug.x & 2u) == 0u) {
        spec_mask = nm.a;
        var ts = nm.xyz * 2.0 - 1.0;
        if ((mat.flags & F_NORMAL_XY) != 0u) {
            ts.z = sqrt(max(1.0 - dot(ts.xy, ts.xy), 0.0));
            spec_mask = 1.0;
        }
        if (replace && (mat.flags & F_FLIP_GREEN) != 0u) { ts.y = -ts.y; }
        if ((g.debug.x & 1u) != 0u) { ts.y = -ts.y; }
        let mapped = normalize(tt * ts.x + bt * ts.y + n * max(ts.z, 0.05));
        if (all(mapped == mapped)) { n = mapped; }
    }
    var albedo = t.rgb * mat.tint.rgb;
    if (mat.skin.x != 0u) {
        // Skyrim's FaceGen overlay combines unorm colour maps. The G-buffer expects
        // linear albedo, while the sampled diffuse has already passed through sRGB decode.
        let base = select(1.055 * pow(t.rgb, vec3<f32>(1.0 / 2.4)) - 0.055, 12.92 * t.rgb, t.rgb <= vec3<f32>(0.0031308));
        let tint = textureSampleGrad(t_dnrm, samp, uv, dx, dy).rgb;
        let detail = textureSampleGrad(t_dalb, samp, uv, dx, dy).rgb;
        let skin = clamp((base * base + 2.0 * tint * base * (1.0 - base)) * ((255.0 * detail + 1.0) / 64.0), vec3<f32>(0.0), vec3<f32>(1.0));
        albedo = select(pow((skin + 0.055) / 1.055, vec3<f32>(2.4)), skin / 12.92, skin <= vec3<f32>(0.04045));
    }
    if ((mat.flags & F_VCOL) != 0u) {
        albedo *= i.color.rgb;
    }
    let native_mask = mat.emissive.w > 0.5;
    var rough = 0.85;
    var f0 = 0.03;
    if (native_mask) {
        rough = mat.rough;
        f0 = mat.f0;
    } else if ((mat.flags & F_SPEC) != 0u) {
        rough = mix(0.9, mat.rough, spec_mask);
        f0 = mix(0.02, mat.f0, spec_mask);
    }
    if (replace && (mat.flags & F_ORM_ROUGH) != 0u && (g.debug.x & 256u) == 0u) {
        rough = orm.g;
        f0 = 0.04;
    }
    var ao = select(1.0, orm.r, replace && (mat.flags & F_ORM_AO) != 0u && (g.debug.x & 256u) == 0u);
    var metal = select(0.0, orm.b, replace && (mat.flags & F_ORM_METAL) != 0u);
    if (!replace && (g.debug.x & 512u) == 0u) {
        let fade = 1.0 - smoothstep(mat.detail.w * 0.6, mat.detail.w, distance(g.cam_pos.xyz, i.world));
        if (fade > 0.0) {
            let d = detail_layer(i.world, wdx, wdy, ng, n, albedo, rough, fade);
            n = d.normal;
            albedo = d.albedo;
            rough = d.rough;
            ao *= d.ao;
        }
    }
    // Directional snow, as Skyrim's lighting shader projects it: faces turned toward the snow
    // direction, less the falloff bias and some breakup noise, ease into snow over +-0.1. The
    // vertex alpha scales the facing term (artists paint it out of overhangs); distant "HD"
    // objects shift the weight by it instead. Textures project from above in world space.
    if ((mat.flags & F_SNOW) != 0u && (g.debug.x & 8192u) == 0u) {
        let nuv = i.world.xz * mat.snow_fall.z;
        let noise = textureSampleGrad(t_snoise, samp, nuv, wdx.xz * mat.snow_fall.z, wdy.xz * mat.snow_fall.z).x;
        let facing = dot(n, mat.snow_dir.xyz);
        var wgt = facing * i.color.a - mat.snow_fall.y - mat.snow_fall.x * noise;
        if ((mat.flags & F_SNOW_LOD) != 0u) {
            wgt = facing - mat.snow_fall.y - mat.snow_fall.x * noise + (i.color.a - 0.5) * 2.5;
        }
        let k = smoothstep(0.0, 1.0, 5.0 * (0.1 + wgt));
        if (k > 0.0) {
            let tuv = i.world.xz * mat.snow_fall.w;
            let tdx = wdx.xz * mat.snow_fall.w;
            let tdy = wdy.xz * mat.snow_fall.w;
            let snow = textureSampleGrad(t_sdiff, samp, tuv, tdx, tdy).rgb * mat.snow_tint.rgb;
            let sn = textureSampleGrad(t_snrm, samp, tuv, tdx, tdy).xyz * 2.0 - 1.0;
            let sd = textureSampleGrad(t_sdet, samp, tuv * 4.0, tdx * 4.0, tdy * 4.0).xyz * 2.0 - 1.0;
            // Skyrim's combination of the snow normal and its detail, in the top-down plane.
            let ts = normalize(sd * vec3<f32>(1.0, 1.0, sn.z) + vec3<f32>(sn.xy, 0.0));
            // Snow buries the rock's relief by the dampener, then carries its own.
            let base = normalize(mix(n, ng, clamp(mat.snow_tint.w, 0.0, 1.0)));
            let ns = normalize(base + vec3<f32>(ts.x, 0.0, ts.y) * 0.5);
            n = normalize(mix(n, ns, k));
            albedo = mix(albedo, min(snow, vec3<f32>(0.9)), k);
            rough = mix(rough, 0.6, k);
            f0 = mix(f0, 0.02, k);
            ao = mix(ao, 1.0, k * 0.5);
            metal = mix(metal, 0.0, k);
        }
    }
    let foliage = select(0.0, 1.0, (mat.flags & F_FOLIAGE) != 0u);
    var o: GOut;
    // The upper half of albedo alpha belongs to foliage. Opaque statics use the
    // lower half for masked specular coverage. Zero preserves full coverage.
    let alpha = select(foliage, (1.0 - nm.a) * (127.0 / 255.0), native_mask);
    o.albedo = vec4<f32>(albedo, alpha);
    // The two alpha bits distinguish solid surfaces (0), cutout foliage (1/3) and
    // procedural grass (1). Opaque bark on a tree remains a solid occluder.
    let leaf_card = foliage > 0.5 && mat.alpha_test > 0.0;
    o.normal = vec4<f32>(oct_encode(n), rough, select(select(0.0, 1.0 / 3.0, leaf_card), 1.0, (mat.flags >> 24u) == LOD_MEADOW));
    o.material = vec4<f32>(f0 * 12.5, ao, min(length(mat.emissive.rgb), 1.0), metal);
    let c = i.cur.xy / i.cur.w;
    let p = i.prev.xy / i.prev.w;
    o.velocity = (c - p) * vec2<f32>(0.5, -0.5);
    return o;
}

// ---- Shadows: depth only, cut-outs alpha-tested. The cascade's matrix comes per pass.

@group(2) @binding(0) var<uniform> shadow_vp: mat4x4<f32>;

struct SOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
    @location(2) world_xz: vec2<f32>,
    @location(3) @interpolate(flat) object_detail: f32,
};

@vertex
fn vs_shadow(v: VIn) -> SOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    var o: SOut;
    var w = model * vec4<f32>(v.pos, 1.0);
    o.object_detail = object_detail(v, w.xyz);
    if (hidden_root(o.object_detail)) {
        o.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
        return o;
    }
    if ((mat.flags & F_BILLBOARD) != 0u) {
        w = vec4<f32>(billboard(w.xyz, v.normal.xy, g.sun_dir.xyz), 1.0);
    }
    if ((mat.flags & F_GRASS) != 0u) {
        w = vec4<f32>(grass_world(w.xyz, model[3].xyz, v.pos.z / 50.0, g.params.y), 1.0);
    }
    o.clip = shadow_vp * w;
    o.uv = v.uv * mat.uv.zw + mat.uv.xy;
    o.alpha = v.color.a;
    o.world_xz = w.xz;
    return o;
}

@fragment
fn fs_shadow_opaque(i: SOut) {
    if (hide_geometry(i.world_xz, i.object_detail, i.clip.xy, 0.0)) { discard; }
}

@fragment
fn fs_shadow(i: SOut) {
    if (hide_geometry(i.world_xz, i.object_detail, i.clip.xy, 0.0)) { discard; }
    let a = vertex_alpha(textureSample(t_diff, samp, i.uv).a, vec4<f32>(1.0, 1.0, 1.0, i.alpha));
    if (a < mat.alpha_test) {
        discard;
    }
}
