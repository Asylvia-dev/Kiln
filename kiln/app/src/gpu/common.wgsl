// Shared by every pass: the per-frame globals, packing helpers and the atmosphere model.
// Render space: X east, Y up, Z south, metres. Depth is reverse-Z with an infinite far plane.
// Lighting values are pre-exposed: multiplied by the camera exposure before they're stored.

struct Globals {
    view_proj: mat4x4<f32>,       // jittered
    inv_view_proj: mat4x4<f32>,   // inverse of the jittered matrix (reconstructs from depth)
    unjit_view_proj: mat4x4<f32>,
    prev_view_proj: mat4x4<f32>,  // last frame's, unjittered
    view: mat4x4<f32>,
    cascades: array<mat4x4<f32>, 4>,
    cascade_far: vec4<f32>,       // far distance of each shadow cascade, metres from the camera
    cascade_texel: vec4<f32>,     // world size of one shadow texel in each cascade
    cascade_depth: vec4<f32>,     // depth range of each cascade, metres
    cam_pos: vec4<f32>,           // xyz; w = altitude of render y = 0, km
    sun_dir: vec4<f32>,           // toward the sun; w = cos of the disc's angular radius
    sun_illum: vec4<f32>,         // sun illuminance above the atmosphere, pre-exposed
    interior_ambient: vec4<f32>,   // authored ambient rgb, w = inside a CELL
    screen: vec4<f32>,            // width, height, 1/width, 1/height
    jitter: vec4<f32>,            // this frame's NDC jitter xy; z = last frame's animation time
    params: vec4<f32>,            // exposure, time (s), frame index, bloom strength
    proj: vec4<f32>,              // pixels per metre at 1 m, near plane (linear depth = near / depth)
    debug: vec4<u32>,
    pushers: array<vec4<f32>, 4>, // grass pushers: centre xyz, radius (0 = unused)             // x: KILN_DEBUG bits (1 flip normal green, 2 no normal maps, 4 no shadows, 8 show AO, 16 show normals, 32 no bloom)
    near_origin: vec4<i32>,
    near_cells: array<vec4<u32>, 64>,
};

fn source_cell(p: vec2<f32>) -> vec2<i32> {
    return vec2<i32>(floor(vec2<f32>(p.x, -p.y) / 58.5216));
}

// channel is the bit offset of the ready weight: objects 0, LAND 8, water 16.
fn readiness(owner: vec2<i32>, channel: u32) -> f32 {
    let cell = vec2<u32>(owner - g.near_origin.xy);
    if (any(cell >= vec2<u32>(16u))) { return 0.0; }
    let packed = g.near_cells[4u * cell.y + cell.x / 4u][cell.x % 4u];
    return f32((packed >> channel) & 255u) / 255.0;
}

fn detail_distance(p: vec2<f32>) -> f32 {
    return 1.0 - smoothstep(65.0, f32(g.near_origin.w), distance(p, g.cam_pos.xz));
}

// Taper only inside ready terrain beside an unpublished edge. On two ready cells
// the weight is continuous; missing cells never claim a pixel of the backdrop.
fn surface_detail(p: vec2<f32>, channel: u32) -> f32 {
    if (g.near_origin.z == 0) { return 1.0; }
    let d = detail_distance(p);
    if (d == 0.0) { return 0.0; }
    let grid = vec2<f32>(p.x, -p.y) / 58.5216;
    let cell = vec2<i32>(floor(grid));
    let own = readiness(cell, channel);
    let f = fract(grid) - 0.5;
    let edge = (0.5 - abs(f)) * 58.5216;
    var weight = own;
    if (edge.x < 6.0) {
        let x = readiness(cell + vec2<i32>(i32(sign(f.x)), 0), channel);
        weight = min(weight, mix(min(own, x), own, smoothstep(0.0, 6.0, edge.x)));
    }
    if (edge.y < 6.0) {
        let y = readiness(cell + vec2<i32>(0, i32(sign(f.y))), channel);
        weight = min(weight, mix(min(own, y), own, smoothstep(0.0, 6.0, edge.y)));
    }
    return d * weight;
}

// Use the same screen sample on both meshes. World-space noise would select
// independent samples where the two silhouettes or depths differ.
fn lod_phase() -> f32 {
    // Eight evenly spaced coverage samples per TAA cycle. Stepping by three
    // separates successive samples while visiting every phase once.
    return f32((u32(g.params.z) * 3u) % 8u) * 0.125;
}
fn hide_lod(detail: f32, far: bool, pixel: vec2<f32>, phase: f32) -> bool {
    if (g.near_origin.z == 0) { return false; }
    return hide_coverage(detail, far, pixel, phase);
}
fn hide_coverage(detail: f32, far: bool, pixel: vec2<f32>, phase: f32) -> bool {
    if (detail <= 0.0) { return !far; }
    if (detail >= 1.0) { return far; }
    let sample = fract(52.9829189 * fract(dot(floor(pixel), vec2<f32>(0.06711056, 0.00583715))) + phase);
    return (sample < detail) == far;
}

const PI: f32 = 3.14159265359;
// Art-directed gain on diffuse outdoor skylight at fixed exposure.
const DIFFUSE_SKY_GAIN: f32 = 1.6;

fn oct_wrap(v: vec2<f32>) -> vec2<f32> {
    return (1.0 - abs(v.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
}
fn oct_encode(n: vec3<f32>) -> vec2<f32> {
    var p = n.xz / (abs(n.x) + abs(n.y) + abs(n.z));
    if (n.y < 0.0) { p = oct_wrap(p); }
    return p * 0.5 + 0.5;
}
fn oct_decode(e: vec2<f32>) -> vec3<f32> {
    let f = e * 2.0 - 1.0;
    var n = vec3<f32>(f.x, 1.0 - abs(f.x) - abs(f.y), f.y);
    let t = clamp(-n.y, 0.0, 1.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.z += select(t, -t, n.z >= 0.0);
    return normalize(n);
}

fn luma(c: vec3<f32>) -> f32 { return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)); }

// Skyrim's land snow textures are about as dark as its rock (0.35 sRGB) and lean on overbright
// lighting. Kiln lifts their snow so the layer's mean reaches about 0.5 linear, the brightness of
// snow in Skyrim's own distant-land textures, so loaded land meets distant land without a seam.
// A pure snow layer is lifted whole, keeping its shading. In a mixed layer (snowy rocks, grassy
// snow) texels brighter than the layer's mean and colourless count as snow; grey rock is lifted
// halfway, and grass and dirt keep their own colour.
fn snow_lift(c: vec3<f32>, mean_luma: f32, mixed: bool) -> vec3<f32> {
    let gain = clamp(0.5 / max(mean_luma, 1e-3), 1.0, 6.0);
    var g = gain;
    if (mixed) {
        let s = sqrt(max(c, vec3<f32>(0.0)));
        let hi = max(s.r, max(s.g, s.b));
        let sat = (hi - min(s.r, min(s.g, s.b))) / max(hi, 1e-4);
        let snow = smoothstep(0.9, 1.25, luma(c) / max(mean_luma, 1e-3));
        // Grey rock under snow is frosted halfway (in stops); grass and dirt keep their colour.
        g = mix(1.0, mix(sqrt(gain), gain, snow), 1.0 - smoothstep(0.2, 0.4, sat));
    }
    return min(c * g, vec3<f32>(0.9));
}

fn hash(c: vec2<i32>, k: u32) -> f32 {
    var h = (u32(c.x) * 0x8da6b343u) ^ (u32(c.y) * 0xd8163841u) ^ (k * 0xcb1ab31fu);
    h = h ^ (h >> 13u);
    h = h * 0x5bd1e995u;
    h = h ^ (h >> 15u);
    return f32(h & 0xffffffu) / 16777216.0;
}

// Smooth value noise on a world lattice: grass clumps and colour patches.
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

// The dense grass canopy as seen past its last blade ring. Blades take their colour from the
// ground under them (grass.wgsl); the ground shaders apply the same colour as the blades thin
// out, so the field keeps its colour to the horizon instead of turning to bare paint. The outer
// blade ring ends at the detailed tiles' edge (GRASS_REACH in gpu.rs).
const GRASS_REACH: f32 = 110.0;
// The blades' rendered colour relative to the ground colour they derive from: their light tips
// brighten them and almost no blue survives. Matched within a few display levels against the
// blades on the slope below the Honningbrew overlook (KILN_DEBUG=nograss,canopyall).
const CANOPY_GAIN: vec3<f32> = vec3<f32>(1.3, 1.32, 0.45);
struct Canopy { colour: vec3<f32>, cover: f32 };
// `far`: the province backdrop, which never carries blades of its own.
fn grass_canopy(ground: vec3<f32>, density: f32, world: vec3<f32>, far: bool) -> Canopy {
    var c: Canopy;
    c.cover = 0.0;
    c.colour = ground;
    if ((g.debug.x & 32768u) != 0u || g.debug.y == 1u || density < 0.004) { return c; }
    let p = world.xz;
    // The ground between the sparser outer blades takes the canopy's colour too, so a field seen
    // from above keeps one colour across the last blades instead of browning.
    let beyond = select(smoothstep(GRASS_REACH * 0.4, GRASS_REACH, distance(p, g.cam_pos.xz)), 1.0, far || (g.debug.x & 65536u) != 0u);
    if (beyond <= 0.0) { return c; }
    let l = luma(ground);
    let lush = max(mix(vec3<f32>(l), ground, 1.5), vec3<f32>(0.0)) * vec3<f32>(0.88, 1.08, 0.7);
    let tint = mix(vec3<f32>(0.9, 1.0, 0.85), vec3<f32>(1.15, 1.08, 0.8), vnoise(p * 0.35, 14u));
    c.colour = lush * tint * CANOPY_GAIN;
    // Full cover whatever the view: the canopy colour stands for the blades from the side and,
    // seen from above, for the tinted ground between them.
    c.cover = beyond * min(pow(density, 0.6) * 1.3, 1.0);
    // Snow painted over grassy LAND (in the installed horizon art and snowy layers) stays snow.
    c.cover *= 1.0 - smoothstep(0.12, 0.25, l);
    return c;
}

// Interleaved gradient noise (Jimenez 2014), animated per frame.
fn ign(p: vec2<f32>, frame: f32) -> f32 {
    let q = p + 5.588238 * (frame % 64.0);
    return fract(52.9829189 * fract(0.06711056 * q.x + 0.00583715 * q.y));
}

// World position from a pixel's uv and its reverse-Z depth.
fn world_from_depth(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    let w = g.inv_view_proj * ndc;
    return w.xyz / w.w;
}
// The ray through a pixel, from the camera's rotation and lens alone. Unprojecting a point six
// centimetres ahead and subtracting the camera's position rounded the ray by up to two pixels at
// 4K in Riverwood and thirteen across the map, differently at every step: the sky shook as you walked.
fn view_dir_from_uv(uv: vec2<f32>) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0) - g.jitter.xy;
    let lens_y = g.proj.x * 2.0 * g.screen.w;
    let ray = vec3<f32>(ndc.x * g.screen.x * g.screen.w / lens_y, ndc.y / lens_y, -1.0);
    return normalize(ray * mat3x3<f32>(g.view[0].xyz, g.view[1].xyz, g.view[2].xyz));
}

// ---- Atmosphere (Hillaire 2020, "A Scalable and Production Ready Sky and Atmosphere Rendering
// Technique"). Distances in km, Earth parameters. LUTs store values per unit sun illuminance.

const R_BOTTOM: f32 = 6360.0;
const R_TOP: f32 = 6460.0;
const RAYLEIGH_SCAT: vec3<f32> = vec3<f32>(5.802e-3, 13.558e-3, 33.1e-3);
const RAYLEIGH_H: f32 = 8.0;
const MIE_SCAT: f32 = 3.996e-3;
const MIE_EXT: f32 = 4.40e-3;
const MIE_H: f32 = 1.2;
const MIE_G: f32 = 0.8;
const OZONE_ABS: vec3<f32> = vec3<f32>(0.650e-3, 1.881e-3, 0.085e-3);
const GROUND_ALBEDO: vec3<f32> = vec3<f32>(0.3);

struct Medium { rayleigh: vec3<f32>, mie: f32, ext: vec3<f32> };

fn medium(r: f32) -> Medium {
    let h = max(r - R_BOTTOM, 0.0);
    let rd = exp(-h / RAYLEIGH_H);
    let md = exp(-h / MIE_H);
    let oz = max(0.0, 1.0 - abs(h - 25.0) / 15.0);
    var m: Medium;
    m.rayleigh = RAYLEIGH_SCAT * rd;
    m.mie = MIE_SCAT * md;
    m.ext = RAYLEIGH_SCAT * rd + vec3<f32>(MIE_EXT * md) + OZONE_ABS * oz;
    return m;
}

fn phase_rayleigh(c: f32) -> f32 { return 3.0 / (16.0 * PI) * (1.0 + c * c); }
fn phase_hg(c: f32, gg: f32) -> f32 {
    let d = 1.0 + gg * gg - 2.0 * gg * c;
    return (1.0 - gg * gg) / (4.0 * PI * d * sqrt(d));
}

// Distance along a ray from the planet centre frame (origin at height r, cosine mu) to a sphere of
// radius R, or -1 when it misses.
fn ray_sphere(r: f32, mu: f32, R: f32) -> f32 {
    let b = r * mu;
    let c = r * r - R * R;
    let disc = b * b - c;
    if (disc < 0.0) { return -1.0; }
    let s = sqrt(disc);
    let t0 = -b - s;
    let t1 = -b + s;
    if (t0 >= 0.0) { return t0; }
    if (t1 >= 0.0) { return t1; }
    return -1.0;
}

fn transmittance_uv(r: f32, mu: f32) -> vec2<f32> {
    let H = sqrt(R_TOP * R_TOP - R_BOTTOM * R_BOTTOM);
    let rho = sqrt(max(r * r - R_BOTTOM * R_BOTTOM, 0.0));
    let disc = r * r * (mu * mu - 1.0) + R_TOP * R_TOP;
    let d = max(0.0, -r * mu + sqrt(max(disc, 0.0)));
    let d_min = R_TOP - r;
    let d_max = rho + H;
    return vec2<f32>((d - d_min) / (d_max - d_min), rho / H);
}

// Sky-view LUT mapping: x = azimuth from the sun (non-linear), y = zenith angle split at the horizon.
fn skyview_uv(r: f32, cos_zenith: f32, cos_light_view: f32) -> vec2<f32> {
    let v_horizon = sqrt(max(r * r - R_BOTTOM * R_BOTTOM, 0.0));
    let beta = acos(clamp(v_horizon / r, -1.0, 1.0));
    let zenith_horizon = PI - beta;
    let zen = acos(clamp(cos_zenith, -1.0, 1.0));
    var y: f32;
    if (zen < zenith_horizon) {
        y = 0.5 * (1.0 - sqrt(1.0 - zen / zenith_horizon));
    } else {
        y = 0.5 + 0.5 * sqrt(clamp((zen - zenith_horizon) / beta, 0.0, 1.0));
    }
    let x = sqrt(clamp(-cos_light_view * 0.5 + 0.5, 0.0, 1.0));
    return vec2<f32>(x, y);
}

fn cam_r() -> f32 {
    return R_BOTTOM + max(g.cam_pos.w + g.cam_pos.y * 0.001, 0.005);
}

// Cosine of the view's azimuth relative to the sun's, around the up axis.
fn cos_light_view(d: vec3<f32>) -> f32 {
    let a = d.xz;
    let b = g.sun_dir.xz;
    let la = length(a);
    let lb = length(b);
    if (la < 1e-4 || lb < 1e-4) { return 1.0; }
    return dot(a, b) / (la * lb);
}

const AP_KM: f32 = 24.0;

// Slice centres store the integral at distances proportional to index squared. The first is
// clear air at the eye. Interpolate by metres travelled between adjacent samples.
fn aerial_perspective(color: vec3<f32>, uv: vec2<f32>, dist_m: f32, volume: texture_3d<f32>, samp: sampler) -> vec3<f32> {
    let count = f32(textureDimensions(volume).z);
    let slice = sqrt(clamp(dist_m * 0.001 / AP_KM, 0.0, 1.0)) * (count - 1.0);
    let lo = floor(slice);
    let weight = fract(slice) * (slice + lo) / (2.0 * lo + 1.0);
    let z = (lo + weight + 0.5) / count;
    let ap = textureSampleLevel(volume, samp, vec3<f32>(uv, z), 0.0);
    return color * ap.a + ap.rgb * g.sun_illum.rgb;
}

// L2 spherical harmonics, 9 coefficients.
fn sh_basis(n: vec3<f32>) -> array<f32, 9> {
    return array<f32, 9>(
        0.282095,
        0.488603 * n.y, 0.488603 * n.z, 0.488603 * n.x,
        1.092548 * n.x * n.y, 1.092548 * n.y * n.z, 0.315392 * (3.0 * n.z * n.z - 1.0),
        1.092548 * n.x * n.z, 0.546274 * (n.x * n.x - n.y * n.y));
}

// SkyrimClear_A uses separate strips in the horizon and cirrus DDS files. Project their
// artwork on a camera-centred sky dome, so the same ray finds the same cloud in a reflection.
fn cloud_over(back: vec4<f32>, art: vec4<f32>, opacity: f32) -> vec4<f32> {
    let a = art.a * opacity;
    return vec4<f32>(back.rgb * (1.0 - a) + art.rgb * a, back.a * (1.0 - a) + a);
}

fn upper_cloud(tex: texture_2d<f32>, s: sampler, p: vec2<f32>, strip: vec2<f32>, lod: f32) -> vec4<f32> {
    let uv = clamp(p, vec2<f32>(0.0), vec2<f32>(1.0));
    let edge = min(min(p.x, p.y), min(1.0 - p.x, 1.0 - p.y));
    let taper = 1.0 - smoothstep(0.69, 1.07, length((p - 0.5) * vec2<f32>(2.04,1.84)));
    let sample = textureSampleLevel(tex, s, vec2<f32>(uv.x, strip.x + uv.y * strip.y), lod);
    // A wide, art-modulated fade: a thin one leaves the strip's straight border visible as a wall of cloud.
    return vec4<f32>(sample.rgb, sample.a * taper * smoothstep(0.0, 0.32, edge * (0.6 + 0.8 * sample.a)));
}

fn horizon_cloud(tex: texture_2d<f32>, s: sampler, sector: f32, u: f32, v: f32, lod: f32) -> vec4<f32> {
    // Adjacent sectors crossfade at their ends. Different bands encircle the skyline.
    let bands = array<f32,4>(1.0,0.0,2.0,0.0);
    let band = bands[u32(sector) % 4u];
    return textureSampleLevel(tex, s, vec2<f32>(clamp(u,0.002,0.998), (band + v) * 0.25), lod);
}

fn cloud_sky(d: vec3<f32>, sky: vec3<f32>, s: sampler, bank: texture_2d<f32>, cirrus: texture_2d<f32>,
             high: texture_2d<f32>, broken: texture_2d<f32>, lod: f32) -> vec3<f32> {
    if (d.y <= 0.0 || (g.debug.x & 16384u) != 0u) { return sky; }
    // Stereographic hemisphere coordinates stay finite and continuous at both pole and horizon.
    let p = d.xz / (1.0 + d.y);
    let daylight = smoothstep(-0.05, 0.25, g.sun_dir.y);
    let lift = smoothstep(0.10, 0.32, d.y);
    var art = vec4<f32>(0.0);
    let sweep = vec2<f32>(0.84 * p.x - 0.54 * p.y, 0.54 * p.x + 0.84 * p.y);
    let wisps = upper_cloud(cirrus,s, sweep * 1.10 + vec2<f32>(0.80,1.07), vec2<f32>(0.505,0.49),lod);
    art = cloud_over(art,wisps,0.56 * lift);
    let slant = vec2<f32>(0.87*p.x+0.50*p.y,-0.50*p.x+0.87*p.y);
    let veil = upper_cloud(high,s, slant * 0.77 + vec2<f32>(0.72,0.26), vec2<f32>(0.005,0.49),lod);
    art = cloud_over(art,veil,0.51 * lift);
    let tufts = upper_cloud(broken,s, slant * 1.13 + vec2<f32>(0.30,1.18),vec2<f32>(0.0,1.0),lod);
    art = cloud_over(art,tufts,0.63 * lift);
    let reach = 0.195 + 0.032 * (d.x-d.z);
    if (d.y < reach) {
        let az = fract(atan2(d.x,-d.z)/(2.0*PI) + 1.115) * 4.0;
        let u = fract(az);
        let v = clamp(1.0 - d.y/reach, 0.005,0.995);
        var layer = horizon_cloud(bank,s,floor(az),0.10 + u*0.80,v,lod);
        if (u < 0.12) {
            let prev = horizon_cloud(bank,s,floor(az)+3.0,0.90+u*0.80,v,lod);
            layer = mix(prev,layer,smoothstep(0.0,0.12,u));
        }
        let band_fade = smoothstep(0.0,0.055,d.y) * smoothstep(0.0,0.10,v);
        art = cloud_over(art,layer,0.73 * band_fade);
    }
    let sunward = pow(max(dot(d,g.sun_dir.xyz),0.0), 3.0);
    // Native RGB carries the shaded bodies and sunlit edges. The daylight source supplies
    // directional brightness; a fraction of the atmospheric radiance fills the shadow side.
    let illumination = g.sun_illum.rgb * daylight * (0.130 + 0.072 * sunward);
    return sky * (1.0 - art.a * 0.75) + art.rgb * illumination;
}
