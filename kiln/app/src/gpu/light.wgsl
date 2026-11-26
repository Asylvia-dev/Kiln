// Deferred lighting: sun with soft cascaded shadows, sky ambient (SH) and sky reflections, GTAO,
// and aerial perspective. Sky pixels get the atmosphere and the sun's disc.

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var t_depth: texture_depth_2d;
@group(0) @binding(2) var t_albedo: texture_2d<f32>;
@group(0) @binding(3) var t_normal: texture_2d<f32>;
@group(0) @binding(4) var t_mat: texture_2d<f32>;
@group(0) @binding(5) var t_ao: texture_2d<f32>;
@group(0) @binding(6) var t_shadow: texture_depth_2d_array;
@group(0) @binding(7) var cmp_samp: sampler_comparison;
@group(0) @binding(8) var lin_samp: sampler;
@group(0) @binding(9) var t_trans: texture_2d<f32>;
@group(0) @binding(10) var t_sky: texture_2d<f32>;
@group(0) @binding(11) var t_ap: texture_3d<f32>;
@group(0) @binding(12) var<storage, read> sky_sh: array<vec4<f32>, 9>;
@group(0) @binding(13) var out_hdr: texture_storage_2d<rgba16float, write>;
@group(0) @binding(14) var t_bank: texture_2d<f32>;
@group(0) @binding(15) var t_cirrus: texture_2d<f32>;
@group(0) @binding(16) var t_high: texture_2d<f32>;
@group(0) @binding(17) var t_broken: texture_2d<f32>;

const SUN_TAN: f32 = 0.0047; // tangent of the sun's angular radius

fn trans_at(r: f32, mu: f32) -> vec3<f32> {
    return textureSampleLevel(t_trans, lin_samp, transmittance_uv(r, mu), 0.0).rgb;
}

fn sky_radiance(d: vec3<f32>) -> vec3<f32> {
    let uv = skyview_uv(cam_r(), d.y, cos_light_view(d));
    return textureSampleLevel(t_sky, lin_samp, uv, 0.0).rgb * g.sun_illum.rgb;
}

// Irradiance from the sky SH (per unit sun illuminance, scaled here).
fn sky_irradiance(n: vec3<f32>) -> vec3<f32> {
    let b = sh_basis(vec3<f32>(n.x, n.z, n.y));
    var a = array<f32, 9>(PI, 2.0943951, 2.0943951, 2.0943951, 0.785398, 0.785398, 0.785398, 0.785398, 0.785398);
    var e = vec3<f32>(0.0);
    for (var k = 0; k < 9; k++) { e += sky_sh[k].rgb * a[k] * b[k]; }
    return max(e, vec3<f32>(0.0)) * g.sun_illum.rgb;
}

fn vogel(i: f32, n: f32, rot: f32) -> vec2<f32> {
    let r = sqrt((i + 0.5) / n);
    let th = i * 2.399963 + rot;
    return vec2<f32>(cos(th), sin(th)) * r;
}

// Percentage-closer soft shadows: blocker search, then a penumbra sized by the sun's disc.
fn shadow_cascade(c: i32, p: vec3<f32>, n: vec3<f32>, ndl: f32, rot: f32) -> f32 {
    let texel = g.cascade_texel[c];
    let biased = p + (n * (1.0 + 1.5 * (1.0 - ndl)) + g.sun_dir.xyz * 0.5) * texel;
    let s = g.cascades[c] * vec4<f32>(biased, 1.0);
    let uv = vec2<f32>(s.x * 0.5 + 0.5, 0.5 - s.y * 0.5);
    let z = s.z;
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || z > 1.0) { return 1.0; }
    let dims = vec2<f32>(textureDimensions(t_shadow).xy);
    let depth_m = g.cascade_depth[c];
    // Blocker search over about 0.6 m.
    let search = clamp(0.6 / texel, 2.0, 12.0);
    var blockers = 0.0;
    var bsum = 0.0;
    for (var i = 0; i < 8; i++) {
        let o = vogel(f32(i), 8.0, rot) * search;
        let tc = vec2<i32>(clamp(uv * dims + o, vec2<f32>(0.0), dims - 1.0));
        let d = textureLoad(t_shadow, tc, c, 0);
        if (d < z) {
            blockers += 1.0;
            bsum += d;
        }
    }
    if (blockers < 0.5) { return 1.0; }
    let blocker = bsum / blockers;
    let penumbra_m = (z - blocker) * depth_m * 2.0 * SUN_TAN;
    let radius = clamp(penumbra_m / texel, 1.0, 14.0);
    var lit = 0.0;
    let taps = 16;
    for (var i = 0; i < taps; i++) {
        let o = vogel(f32(i), f32(taps), rot) * radius / dims;
        lit += textureSampleCompareLevel(t_shadow, cmp_samp, uv + o, c, z);
    }
    return lit / f32(taps);
}

fn sun_shadow(p: vec3<f32>, n: vec3<f32>, ndl: f32, rot: f32) -> f32 {
    // Cascades are cut by view depth.
    let vz = -(g.view * vec4<f32>(p, 1.0)).z;
    var c = 0;
    for (var i = 0; i < 4; i++) {
        if (vz > g.cascade_far[i]) { c = i + 1; }
    }
    if (c > 3) { return 1.0; }
    // Blend filtered visibility across the overlap. Only the farthest split fades to daylight.
    let visibility = shadow_cascade(c, p, n, ndl, rot);
    let near = select(0.0, g.cascade_far[max(c - 1, 0)], c > 0);
    let blend = smoothstep(mix(near, g.cascade_far[c], 0.85), g.cascade_far[c], vz);
    if (blend == 0.0) { return visibility; }
    var next = 1.0;
    if (c < 3) { next = shadow_cascade(c + 1, p, n, ndl, rot); }
    return mix(visibility, next, blend);
}

fn d_ggx(nh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}
fn v_smith(nv: f32, nl: f32, a: f32) -> f32 {
    let a2 = a * a;
    let gv = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    let gl = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    return 0.5 / max(gv + gl, 1e-5);
}
fn env_brdf(f0: vec3<f32>, nv: f32, rough: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = rough * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<u32>(textureDimensions(out_hdr));
    if (id.x >= size.x || id.y >= size.y) { return; }
    let px = vec2<i32>(id.xy);
    let uv = (vec2<f32>(id.xy) + 0.5) * g.screen.zw;
    let depth = textureLoad(t_depth, px, 0);
    let sun_l = g.sun_dir.xyz;
    if (depth <= 0.0) {
        if (g.interior_ambient.w > 0.0) {
            textureStore(out_hdr, px, vec4<f32>(0.0, 0.0, 0.0, 1.0));
            return;
        }
        let d = view_dir_from_uv(uv);
        var c = sky_radiance(d);
        let cd = dot(d, sun_l);
        if (cd > g.sun_dir.w) {
            // The disc, limb-darkened, clamped so bloom and TAA stay well behaved.
            let solid = 2.0 * PI * (1.0 - g.sun_dir.w);
            let x = clamp((1.0 - cd) / (1.0 - g.sun_dir.w), 0.0, 1.0);
            let limb = 1.0 - 0.6 * (1.0 - sqrt(1.0 - x));
            c += min(g.sun_illum.rgb * trans_at(cam_r(), d.y) / solid * limb, vec3<f32>(3000.0));
        }
        c = cloud_sky(d,c,lin_samp,t_bank,t_cirrus,t_high,t_broken,0.0);
        textureStore(out_hdr, px, vec4<f32>(c, 1.0));
        return;
    }
    let p = world_from_depth(uv, depth);
    let to_cam = g.cam_pos.xyz - p;
    let dist = length(to_cam);
    let v = to_cam / dist;
    let alb = textureLoad(t_albedo, px, 0);
    let nr = textureLoad(t_normal, px, 0);
    let mt = textureLoad(t_mat, px, 0);
    var n = oct_decode(nr.xy);
    let rough = clamp(nr.z, 0.04, 1.0);
    let a = rough * rough;
    // Metals tint their reflection with their colour and have no diffuse; baked AO (from a
    // material's ORM map) joins the screen-space AO on ambient light.
    let metal = mt.a;
    let f0 = mix(vec3<f32>(mt.x / 12.5), alb.rgb, metal);
    let albedo = alb.rgb * (1.0 - metal);
    let baked_ao = mt.y;
    let foliage = alb.a > 0.5;
    let grass = nr.w > 0.5;
    if (dot(n, v) < 0.0 && foliage && !grass) { n = -n; }
    let shadow_rotation = ign(vec2<f32>(id.xy), g.params.z) * (2.0 * PI);

    let ndl_raw = dot(n, sun_l);
    let ndl = max(ndl_raw, 0.0);
    let nv = max(dot(n, v), 1e-3);
    if (g.interior_ambient.w > 0.0) {
        let ao = textureSampleLevel(t_ao, lin_samp, uv, 0.0).r * baked_ao;
        let fill = g.interior_ambient.rgb * ao + g.sun_illum.rgb * ndl;
        let local = placed_lighting(p, n, v, albedo, f0, a, nv);
        textureStore(out_hdr, px, vec4<f32>(max(alb.rgb * (fill + mt.z * 0.5) + local, vec3<f32>(0.0)), 1.0));
        return;
    }
    let r_here = R_BOTTOM + max(g.cam_pos.w + p.y * 0.001, 0.005);
    let sun = g.sun_illum.rgb * trans_at(r_here, sun_l.y);
    var shadow = sun_shadow(p, n, ndl, shadow_rotation);
    if ((g.debug.x & 4u) != 0u) { shadow = 1.0; }

    // Diffuse daylight and sky irradiance with multi-bounce GTAO (Jimenez 2016).
    let ao = textureSampleLevel(t_ao, lin_samp, uv, 0.0).r * baked_ao;
    let ca = 2.0404 * albedo - 0.3324;
    let cb = -4.7951 * albedo + 0.6417;
    let cc = 2.7552 * albedo + 0.6903;
    let ao_mb = max(vec3<f32>(ao), ((ao * ca + cb) * ao + cc) * ao);
    let diffuse_sky = albedo / PI * sky_irradiance(n) * ao_mb * DIFFUSE_SKY_GAIN;
    // A groundcover ribbon represents many fine surfaces. Only a fraction catch the
    // same highlight. Apply that coverage to both the direct sun and the sky reflection.
    let solid_coverage = select(clamp(1.0 - alb.a * (255.0 / 127.0), 0.0, 1.0), 1.0, foliage);
    let spec_coverage = select(solid_coverage, 0.15, grass);
    let h = normalize(v + sun_l);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let fresnel = spec_coverage * (f0 + (1.0 - f0) * pow(1.0 - vh, 5.0));
    let spec = d_ggx(nh, a) * v_smith(nv, ndl, a) * fresnel;
    var direct = (albedo * (1.0 - fresnel) / PI + spec) * ndl;
    let rv = reflect(-v, n);
    let rdir = normalize(vec3<f32>(rv.x, max(rv.y, 0.0), rv.z));
    let env = mix(sky_radiance(rdir), sky_irradiance(rdir) / PI, a);
    let spec_occ = clamp(pow(nv + ao, exp2(-16.0 * a - 1.0)) - 1.0 + ao, 0.0, 1.0);
    let horizon = clamp(1.0 + dot(rv, n), 0.0, 1.0);
    let reflected_sky = env * env_brdf(f0, nv, rough) * spec_occ * horizon * horizon * spec_coverage;
    if (foliage) {
        // Leaves let light through: from behind the leaf, and strongest looking toward the sun.
        let back = 0.25 * max(-ndl_raw, 0.0) + 0.6 * pow(max(dot(-v, sun_l), 0.0), 6.0);
        direct += albedo * albedo * back;
    }
    var color = direct * sun * shadow + diffuse_sky + reflected_sky + albedo * mt.z * 0.5;

    color = aerial_perspective(color, uv, dist, t_ap, lin_samp);
    if ((g.debug.x & 8u) != 0u) { color = vec3<f32>(ao * 0.18); }
    if ((g.debug.x & 16u) != 0u) { color = (n * 0.5 + 0.5) * 0.18; }
    textureStore(out_hdr, px, vec4<f32>(color, 1.0));
}
