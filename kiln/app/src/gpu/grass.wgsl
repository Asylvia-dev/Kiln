// Dense procedural grass. No instance buffers: each blade derives from its instance index, which
// maps to an absolute world cell in one of three camera-centred rings (finer near the camera),
// so blades never swim as the camera moves. What grows where comes from a top-down bake of the
// terrain made at load: ground colour, grass density, ground height, and the lowest solid surface
// above the ground (floors, decks, water), which keeps grass out from under them.

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;

struct Field {
    bake: vec4<f32>,               // west x, north z, width (x), depth (z), metres
    height: vec4<f32>,             // bake top y, depth range (m), time, unused
    ring: array<vec4<f32>, 3>,     // spacing (m), half-size (m), blade width scale, unused
    count: vec4<u32>,              // instances per side, rings 0..2
};
@group(1) @binding(0) var<uniform> f: Field;
@group(1) @binding(1) var t_ground: texture_2d<f32>;  // terrain albedo
@group(1) @binding(2) var t_dens: texture_2d<f32>;    // b = grass density
@group(1) @binding(3) var t_height: texture_depth_2d; // terrain height
@group(1) @binding(4) var t_cover: texture_depth_2d;  // lowest solid above the ground (1 = none)
@group(1) @binding(5) var t_gnrm: texture_2d<f32>;    // terrain normal (octahedral)
@group(2) @binding(0) var<uniform> shadow_vp: mat4x4<f32>;

// The cull pass writes the blades that survive; the draws read them back.
struct Packed {
    a: vec4<f32>, // base xyz, height
    b: vec4<f32>, // facing xy, width, lean
    c: vec4<f32>, // colour rgb, wind phase
    d: vec4<f32>, // ground normal xyz
};
struct Args {
    vertex_count: u32,
    instance_count: atomic<u32>,
    first_vertex: u32,
    first_instance: u32,
};
@group(1) @binding(6) var<storage, read_write> out_blades: array<Packed>;
@group(1) @binding(7) var<storage, read_write> args: Args;
@group(3) @binding(0) var<storage, read> blades: array<Packed>;

// Loose stones: the scatter pass writes instance transforms (this frame's, then last frame's)
// for the ordinary geometry pipeline, and its indexed indirect draw arguments.
struct IndexedArgs {
    index_count: u32,
    instance_count: atomic<u32>,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};
@group(1) @binding(8) var<storage, read_write> stones_out: array<mat4x4<f32>>;
@group(1) @binding(9) var<storage, read_write> stone_args: IndexedArgs;
const STONE_STEP: f32 = 0.16;

const SEG: u32 = 4u;
const ROOT: f32 = 0.03;

fn hash(c: vec2<i32>, k: u32) -> f32 {
    var h = (u32(c.x) * 0x8da6b343u) ^ (u32(c.y) * 0xd8163841u) ^ (k * 0xcb1ab31fu);
    h = h ^ (h >> 13u);
    h = h * 0x5bd1e995u;
    h = h ^ (h >> 15u);
    return f32(h & 0xffffffu) / 16777216.0;
}

// Smooth value noise on a world lattice, for clumps.
fn vnoise(p: vec2<f32>, k: u32) -> f32 {
    let i = vec2<i32>(floor(p));
    let t = fract(p);
    let s = t * t * (3.0 - 2.0 * t);
    let a = hash(i, k);
    let b = hash(i + vec2<i32>(1, 0), k);
    let c = hash(i + vec2<i32>(0, 1), k);
    let d = hash(i + vec2<i32>(1, 1), k);
    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}

struct Blade {
    ok: bool,
    base: vec3<f32>,
    facing: vec2<f32>,
    h: f32,
    w: f32,
    lean: f32,
    col: vec3<f32>,
    n: vec3<f32>,
    phase: f32,
};

fn blade(inst: u32, cull: bool) -> Blade {
    var b: Blade;
    b.ok = false;
    let c0 = f.count.x * f.count.x;
    let c1 = f.count.y * f.count.y;
    var k = 0u;
    var local = inst;
    if (inst >= c0 + c1) { k = 2u; local = inst - c0 - c1; }
    else if (inst >= c0) { k = 1u; local = inst - c0; }
    let n = f.count[k];
    let s = f.ring[k].x;
    let cell = vec2<i32>(floor(g.cam_pos.xz / s)) + vec2<i32>(i32(local % n), i32(local / n)) - vec2<i32>(i32(n / 2u));
    let key = cell * 3 + vec2<i32>(i32(k));
    let p = (vec2<f32>(cell) + vec2<f32>(hash(key, 1u), hash(key, 2u))) * s;
    // Rings hand over smoothly: the finer one thins out as the coarser one fills in.
    let d = distance(p, g.cam_pos.xz);
    let outer = f.ring[k].y;
    var keep = 1.0 - smoothstep(outer * 0.75, outer, d);
    if (k > 0u) {
        let inner = f.ring[k - 1u].y;
        keep *= smoothstep(inner * 0.75, inner, d);
    }
    if (hash(key, 3u) > keep) { return b; }
    if (any(p >= f.height.zw)) { return b; }
    let uv = vec2<f32>((p.x - f.bake.x) / f.bake.z, (p.y - f.bake.y) / f.bake.w);
    if (any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))) { return b; }
    let dims = vec2<f32>(textureDimensions(t_height));
    let tx = vec2<i32>(uv * dims);
    // Cheapest rejections first: off screen, then bare ground, then covered ground.
    let ground = f.height.x - (1.0 - textureLoad(t_height, tx, 0)) * f.height.y;
    let cl = g.view_proj * vec4<f32>(p.x, ground + 0.3, p.y, 1.0);
    if (cull && (cl.w < 0.05 || abs(cl.x) > cl.w * 1.15 + 0.6 || abs(cl.y) > cl.w * 1.15 + 0.6)) { return b; }
    let raw = textureLoad(t_dens, tx, 0).b;
    if (raw < 0.004) { return b; }
    // Clumps at about a metre, and bare patches between them.
    let clump = vnoise(p * 1.1, 11u) * 0.7 + vnoise(p * 3.7, 12u) * 0.3;
    let density = pow(raw, 0.6) * smoothstep(0.1, 0.5, clump);
    if (hash(key, 4u) >= density * surface_detail(p, 8u)) { return b; }
    let cover = textureLoad(t_cover, tx, 0);
    if (cover < 1.0) {
        let top = f.height.x - f.height.y + cover * f.height.y;
        if (top - ground < 2.5) { return b; }
    }
    b.base = vec3<f32>(p.x, ground - ROOT, p.y);
    let a = hash(key, 5u) * 6.2831853;
    b.facing = vec2<f32>(cos(a), sin(a));
    let tall = vnoise(p * 0.6, 13u);
    b.h = mix(0.22, 0.6, hash(key, 6u)) * mix(0.55, 1.25, tall) * mix(0.6, 1.0, density);
    b.w = 0.017 * f.ring[k].z * mix(0.8, 1.3, hash(key, 7u));
    b.lean = mix(0.15, 0.55, hash(key, 8u));
    let gc = textureSampleLevel(t_ground, samp, uv, 0.0).rgb;
    // Each blade varies around the ground's own colour.
    // Living grass is greener and more saturated than the dirt-and-grass ground under it.
    let l = luma(gc);
    let lush = max(mix(vec3<f32>(l), gc, 1.5), vec3<f32>(0.0)) * vec3<f32>(0.88, 1.08, 0.7);
    let tint = mix(vec3<f32>(0.9, 1.0, 0.85), vec3<f32>(1.15, 1.08, 0.8), vnoise(p * 0.35, 14u));
    b.col = lush * tint * mix(0.85, 1.15, hash(key, 9u));
    b.n = oct_decode(textureLoad(t_gnrm, tx, 0).xy);
    b.phase = dot(p, vec2<f32>(0.37, 0.21)) + hash(key, 10u) * 1.5;
    b.ok = true;
    return b;
}

// How far a blade is pushed aside (horizontal, up to 1) by one sphere.
fn away(base: vec3<f32>, c: vec3<f32>, r: f32) -> vec3<f32> {
    let d = base.xz - c.xz;
    let dist = length(d);
    if (dist > r || abs(c.y - base.y) > r + 0.6) { return vec3<f32>(0.0); }
    let s = 1.0 - smoothstep(r * 0.3, r, dist);
    return vec3<f32>(d.x, 0.0, d.y) / max(dist, 1e-3) * s;
}

// Everything pressing on a blade: the pushers, and the camera as a walker when it's near the ground.
fn push_of(b: Blade) -> vec3<f32> {
    var off = vec3<f32>(0.0);
    let ch = g.cam_pos.y - b.base.y;
    if (ch > 0.0 && ch < 2.2) {
        off += away(b.base, vec3<f32>(g.cam_pos.x, b.base.y, g.cam_pos.z), 0.55);
    }
    for (var i = 0; i < 4; i++) {
        let p = g.pushers[i];
        if (p.w > 0.0) { off += away(b.base, p.xyz, p.w); }
    }
    let l = length(off);
    return select(off, off / l, l > 1.0);
}

// A point along the blade: t from root to tip, side -1 / +1; `time` drives the wind.
fn blade_point(b: Blade, t: f32, side: f32, time: f32) -> vec3<f32> {
    let up = normalize(mix(vec3<f32>(0.0, 1.0, 0.0), b.n, 0.3));
    let fwd = vec3<f32>(b.facing.x, 0.0, b.facing.y);
    let right = vec3<f32>(-b.facing.y, 0.0, b.facing.x);
    let gust = sin(time * 1.3 + b.phase) * 0.6 + sin(time * 2.9 + b.phase * 1.7) * 0.25;
    let wind = vec3<f32>(0.8, 0.0, 0.5) * gust * 0.18 * b.h;
    let width = b.w * pow(1.0 - t, 0.7);
    let push = push_of(b);
    let squash = 1.0 - 0.55 * length(push);
    return b.base + up * (b.h * t * squash) + fwd * (b.lean * b.h * t * t) + (wind * (1.0 - length(push)) + push * b.h * 0.9) * t * t + right * side * width * 0.5;
}

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) col: vec3<f32>,
    @location(2) t: f32,
    @location(3) cur: vec4<f32>,
    @location(4) prev: vec4<f32>,
};

fn strip(v: u32) -> vec2<f32> {
    // 2 * SEG + 1 vertices: pairs up the blade, then the tip.
    let i = min(v / 2u, SEG);
    let side = select(-1.0, 1.0, (v & 1u) == 1u);
    return vec2<f32>(f32(i) / f32(SEG), select(side, 0.0, i == SEG));
}

// One thread per candidate cell: place the blade, keep it if it grows and is on screen.
@compute @workgroup_size(64)
fn cull(@builtin(global_invocation_id) id: vec3<u32>) {
    let total = f.count.x * f.count.x + f.count.y * f.count.y + f.count.z * f.count.z;
    if (id.x >= total) { return; }
    let b = blade(id.x, true);
    if (!b.ok) { return; }
    let slot = atomicAdd(&args.instance_count, 1u);
    if (slot >= arrayLength(&out_blades)) {
        atomicSub(&args.instance_count, 1u);
        return;
    }
    var p: Packed;
    p.a = vec4<f32>(b.base, b.h);
    p.b = vec4<f32>(b.facing, b.w, b.lean);
    p.c = vec4<f32>(b.col, b.phase);
    p.d = vec4<f32>(b.n, 0.0);
    out_blades[slot] = p;
}

// One thread per cell of a camera-centred grid out to about 22 m.
@compute @workgroup_size(64)
fn scatter(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = f.count.w;
    if (id.x >= n * n) { return; }
    let s = STONE_STEP;
    let cell = vec2<i32>(floor(g.cam_pos.xz / s)) + vec2<i32>(i32(id.x % n), i32(id.x / n)) - vec2<i32>(i32(n / 2u));
    let key = cell * 5 + vec2<i32>(7);
    let p = (vec2<f32>(cell) + vec2<f32>(hash(key, 1u), hash(key, 2u))) * s;
    let reach = f32(n) * s * 0.5;
    let d = distance(p, g.cam_pos.xz);
    if (hash(key, 3u) > 1.0 - smoothstep(reach * 0.7, reach, d)) { return; }
    if (any(p >= f.height.zw)) { return; }
    let uv = vec2<f32>((p.x - f.bake.x) / f.bake.z, (p.y - f.bake.y) / f.bake.w);
    if (any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))) { return; }
    let tx = vec2<i32>(uv * vec2<f32>(textureDimensions(t_height)));
    let ground = f.height.x - (1.0 - textureLoad(t_height, tx, 0)) * f.height.y;
    let cl = g.view_proj * vec4<f32>(p.x, ground, p.y, 1.0);
    if (cl.w < 0.05 || abs(cl.x) > cl.w * 1.2 + 0.4 || abs(cl.y) > cl.w * 1.2 + 0.4) { return; }
    // Stones gather in patches.
    let patchy = smoothstep(0.25, 0.75, vnoise(p * 0.8, 21u));
    let stony = textureLoad(t_dens, tx, 0).a * patchy;
    if (hash(key, 4u) >= stony * 0.8 * surface_detail(p, 8u)) { return; }
    let cover = textureLoad(t_cover, tx, 0);
    if (cover < 1.0 && f.height.x - f.height.y + cover * f.height.y - ground < 2.5) { return; }
    // Mostly small, a few fist-sized and bigger: radius 5 to 40 cm, sunk a quarter into the ground.
    let r = (0.03 + 0.22 * pow(hash(key, 5u), 2.5)) * 1.6;
    let yaw = hash(key, 6u) * 6.2831853;
    let tilt = (hash(key, 7u) - 0.5) * 0.6;
    let sx = r * mix(0.9, 1.4, hash(key, 8u));
    let sy = r * mix(0.45, 0.8, hash(key, 9u));
    let cy = cos(yaw);
    let syw = sin(yaw);
    let ct = cos(tilt);
    let st = sin(tilt);
    // Model = translate * rotate(yaw about y) * rotate(tilt about x) * scale.
    let xa = vec4<f32>(cy * sx, 0.0, -syw * sx, 0.0);
    let ya = vec4<f32>(syw * st * sy, ct * sy, cy * st * sy, 0.0);
    let za = vec4<f32>(syw * ct * r, -st * r, cy * ct * r, 0.0);
    let wa = vec4<f32>(p.x, ground - sy * 0.25, p.y, 1.0);
    let m = mat4x4<f32>(xa, ya, za, wa);
    let slot = atomicAdd(&stone_args.instance_count, 1u);
    if (slot * 2u + 1u >= arrayLength(&stones_out)) {
        atomicSub(&stone_args.instance_count, 1u);
        return;
    }
    stones_out[slot * 2u] = m;
    stones_out[slot * 2u + 1u] = m;
}

fn unpack(p: Packed) -> Blade {
    var b: Blade;
    b.ok = true;
    b.base = p.a.xyz;
    b.h = p.a.w;
    b.facing = p.b.xy;
    b.w = p.b.z;
    b.lean = p.b.w;
    b.col = p.c.xyz;
    b.phase = p.c.w;
    b.n = p.d.xyz;
    return b;
}

@vertex
fn vs(@builtin(vertex_index) v: u32, @builtin(instance_index) inst: u32) -> VOut {
    var o: VOut;
    let b = unpack(blades[inst]);
    let sv = strip(v);
    let w = blade_point(b, sv.x, sv.y, g.params.y);
    let wp = blade_point(b, sv.x, sv.y, g.jitter.z);
    o.clip = g.view_proj * vec4<f32>(w, 1.0);
    o.cur = g.unjit_view_proj * vec4<f32>(w, 1.0);
    o.prev = g.prev_view_proj * vec4<f32>(wp, 1.0);
    // Normals lean most of the way to the ground's: blades read as a soft mass, not sparkle.
    let bn = vec3<f32>(b.facing.x, 0.35, b.facing.y);
    o.normal = normalize(mix(bn, b.n, 0.7));
    o.col = b.col;
    o.t = sv.x;
    return o;
}

struct GOut {
    @location(0) albedo: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) material: vec4<f32>,
    @location(3) velocity: vec2<f32>,
};

@fragment
fn fs(i: VOut) -> GOut {
    var o_dbg = 0.0;
    let n = normalize(i.normal);
    // Darker at the root (shade from the blades around it), lighter and drier at the tip.
    let col = i.col * mix(0.7, 1.6, i.t) + vec3<f32>(0.04, 0.04, 0.0) * i.t * i.t;
    if ((g.debug.x & 1024u) != 0u) { o_dbg = 1.0; }
    var o: GOut;
    o.albedo = vec4<f32>(select(col, vec3<f32>(1.0, 0.0, 0.0), o_dbg > 0.5), 1.0);
    // Both sides share the clump normal. The alpha bit selects groundcover lighting.
    o.normal = vec4<f32>(oct_encode(n), 0.9, 1.0);
    o.material = vec4<f32>(0.03 * 12.5, mix(0.35, 1.0, i.t), 0.0, 0.0);
    let c = i.cur.xy / i.cur.w;
    let p = i.prev.xy / i.prev.w;
    o.velocity = (c - p) * vec2<f32>(0.5, -0.5);
    return o;
}

@vertex
fn vs_shadow(@builtin(vertex_index) v: u32, @builtin(instance_index) inst: u32) -> @builtin(position) vec4<f32> {
    let b = unpack(blades[inst]);
    let sv = strip(v);
    return shadow_vp * vec4<f32>(blade_point(b, sv.x, sv.y, g.params.y), 1.0);
}
