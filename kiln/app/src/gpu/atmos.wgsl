// Atmosphere LUTs: transmittance and multiple scattering once, sky view, aerial perspective and
// sky irradiance (SH) every frame.

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var lut_samp: sampler;
@group(0) @binding(2) var t_trans: texture_2d<f32>;
@group(0) @binding(3) var t_ms: texture_2d<f32>;
@group(0) @binding(4) var t_sky: texture_2d<f32>;
@group(1) @binding(0) var out2d: texture_storage_2d<rgba16float, write>;
@group(1) @binding(1) var out3d: texture_storage_3d<rgba16float, write>;
@group(1) @binding(2) var<storage, read_write> sh_out: array<vec4<f32>, 9>;

fn trans_lookup(r: f32, mu: f32) -> vec3<f32> {
    return textureSampleLevel(t_trans, lut_samp, transmittance_uv(r, mu), 0.0).rgb;
}
fn ms_lookup(r: f32, mu: f32) -> vec3<f32> {
    let uv = vec2<f32>(clamp(mu * 0.5 + 0.5, 0.0, 1.0), clamp((r - R_BOTTOM) / (R_TOP - R_BOTTOM), 0.0, 1.0));
    return textureSampleLevel(t_ms, lut_samp, uv, 0.0).rgb;
}

@compute @workgroup_size(8, 8)
fn transmittance(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<f32>(textureDimensions(out2d));
    if (f32(id.x) >= size.x || f32(id.y) >= size.y) { return; }
    let uv = (vec2<f32>(id.xy) + 0.5) / size;
    let H = sqrt(R_TOP * R_TOP - R_BOTTOM * R_BOTTOM);
    let rho = H * uv.y;
    let r = sqrt(rho * rho + R_BOTTOM * R_BOTTOM);
    let d_min = R_TOP - r;
    let d_max = rho + H;
    let d = d_min + uv.x * (d_max - d_min);
    var mu = 1.0;
    if (d > 0.0) { mu = clamp((H * H - rho * rho - d * d) / (2.0 * r * d), -1.0, 1.0); }
    let steps = 40;
    let dt = d / f32(steps);
    var depth = vec3<f32>(0.0);
    for (var i = 0; i < steps; i++) {
        let t = (f32(i) + 0.5) * dt;
        let ri = sqrt(r * r + t * t + 2.0 * r * mu * t);
        depth += medium(ri).ext * dt;
    }
    textureStore(out2d, vec2<i32>(id.xy), vec4<f32>(exp(-depth), 1.0));
}

// Hillaire's multiple-scattering approximation: second order from 64 directions, then the
// infinite geometric series.
@compute @workgroup_size(8, 8)
fn multiscatter(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<f32>(textureDimensions(out2d));
    if (f32(id.x) >= size.x || f32(id.y) >= size.y) { return; }
    let uv = (vec2<f32>(id.xy) + 0.5) / size;
    let sun_mu = uv.x * 2.0 - 1.0;
    let r = R_BOTTOM + uv.y * (R_TOP - R_BOTTOM);
    let sun = vec3<f32>(sqrt(1.0 - sun_mu * sun_mu), sun_mu, 0.0);
    var l2 = vec3<f32>(0.0);
    var fms = vec3<f32>(0.0);
    let n = 8;
    for (var i = 0; i < n; i++) {
        for (var j = 0; j < n; j++) {
            let cos_t = 1.0 - 2.0 * (f32(i) + 0.5) / f32(n);
            let phi = 2.0 * PI * (f32(j) + 0.5) / f32(n);
            let sin_t = sqrt(1.0 - cos_t * cos_t);
            let dir = vec3<f32>(sin_t * cos(phi), cos_t, sin_t * sin(phi));
            let mu = dir.y;
            let t_ground = ray_sphere(r, mu, R_BOTTOM);
            let t_top = ray_sphere(r, mu, R_TOP);
            let hits_ground = t_ground > 0.0;
            let t_max = select(t_top, t_ground, hits_ground);
            if (t_max <= 0.0) { continue; }
            let steps = 20;
            let dt = t_max / f32(steps);
            var throughput = vec3<f32>(1.0);
            var lum = vec3<f32>(0.0);
            var f = vec3<f32>(0.0);
            for (var s = 0; s < steps; s++) {
                let t = (f32(s) + 0.5) * dt;
                let p = vec3<f32>(0.0, r, 0.0) + dir * t;
                let ri = length(p);
                let up = p / ri;
                let m = medium(ri);
                let st = exp(-m.ext * dt);
                let sun_t = trans_lookup(ri, dot(sun, up));
                let scat = m.rayleigh + vec3<f32>(m.mie);
                let s_int = (scat - scat * st) / max(m.ext, vec3<f32>(1e-7));
                lum += throughput * s_int * sun_t / (4.0 * PI);
                f += throughput * s_int;
                throughput *= st;
            }
            if (hits_ground) {
                let p = vec3<f32>(0.0, r, 0.0) + dir * t_ground;
                let up = normalize(p);
                lum += throughput * trans_lookup(R_BOTTOM, dot(sun, up)) * max(dot(sun, up), 0.0) * GROUND_ALBEDO / PI;
            }
            l2 += lum / f32(n * n);
            fms += f / f32(n * n);
        }
    }
    let psi = l2 / (1.0 - fms);
    textureStore(out2d, vec2<i32>(id.xy), vec4<f32>(psi, 1.0));
}

struct Scatter { lum: vec3<f32>, trans: vec3<f32> };

// Single scattering plus the multiple-scattering term along a ray from height r, up to t_max km.
fn integrate(r: f32, dir: vec3<f32>, t_max: f32, steps: i32, path_scale: f32) -> Scatter {
    let sun = g.sun_dir.xyz;
    let c = dot(dir, sun);
    let pr = phase_rayleigh(c);
    let pm = phase_hg(c, MIE_G);
    var throughput = vec3<f32>(1.0);
    var lum = vec3<f32>(0.0);
    let dt = t_max / f32(steps);
    for (var s = 0; s < steps; s++) {
        let t = (f32(s) + 0.3) * dt;
        let p = vec3<f32>(0.0, r, 0.0) + dir * t;
        let ri = length(p);
        let up = p / ri;
        let m = medium(ri);
        let st = exp(-m.ext * (dt * path_scale));
        let mu_s = dot(sun, up);
        var sun_t = trans_lookup(ri, mu_s);
        // The planet's shadow.
        if (ray_sphere(ri, mu_s, R_BOTTOM) > 0.0) { sun_t = vec3<f32>(0.0); }
        let ms = ms_lookup(ri, mu_s);
        let scat = m.rayleigh * pr + vec3<f32>(m.mie * pm);
        let s = scat * sun_t + (m.rayleigh + vec3<f32>(m.mie)) * ms;
        lum += throughput * (s - s * st) / max(m.ext, vec3<f32>(1e-7));
        throughput *= st;
    }
    var o: Scatter;
    o.lum = lum;
    o.trans = throughput;
    return o;
}

@compute @workgroup_size(8, 8)
fn skyview(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<f32>(textureDimensions(out2d));
    if (f32(id.x) >= size.x || f32(id.y) >= size.y) { return; }
    let uv = (vec2<f32>(id.xy) + 0.5) / size;
    let r = cam_r();
    let v_horizon = sqrt(max(r * r - R_BOTTOM * R_BOTTOM, 0.0));
    let beta = acos(clamp(v_horizon / r, -1.0, 1.0));
    let zenith_horizon = PI - beta;
    var zen: f32;
    if (uv.y < 0.5) {
        let c = 1.0 - 2.0 * uv.y;
        zen = zenith_horizon * (1.0 - c * c);
    } else {
        let c = uv.y * 2.0 - 1.0;
        zen = zenith_horizon + beta * c * c;
    }
    let clv = -((uv.x * uv.x) * 2.0 - 1.0);
    let slv = sqrt(max(1.0 - clv * clv, 0.0));
    // Local frame: y up, x toward the sun's azimuth.
    let sun_xz = length(g.sun_dir.xz);
    let ax = select(vec2<f32>(1.0, 0.0), g.sun_dir.xz / sun_xz, sun_xz > 1e-4);
    let az = vec2<f32>(-ax.y, ax.x);
    let h = vec2<f32>(clv, slv);
    let flat = ax * h.x + az * h.y;
    let dir = vec3<f32>(flat.x * sin(zen), cos(zen), flat.y * sin(zen));
    let t_ground = ray_sphere(r, dir.y, R_BOTTOM);
    let t_top = ray_sphere(r, dir.y, R_TOP);
    let t_max = select(t_top, t_ground, t_ground > 0.0);
    let s = integrate(r, dir, max(t_max, 0.0), 30, 1.0);
    textureStore(out2d, vec2<i32>(id.xy), vec4<f32>(s.lum, 1.0));
}

// Froxels: screen uv by distance slice (quadratic, to AP_KM). rgb = in-scattered light, a = mean
// transmittance.
@compute @workgroup_size(4, 4, 4)
fn aerial(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec3<f32>(textureDimensions(out3d));
    if (any(vec3<f32>(id) >= size)) { return; }
    let uv = (vec2<f32>(id.xy) + 0.5) / size.xy;
    let dir = view_dir_from_uv(uv);
    let slice = f32(id.z) / (size.z - 1.0);
    let dist = AP_KM * slice * slice;
    let r = cam_r();
    let steps = max(2, i32(id.z) + 1);
    // Tamriel's peaks are compressed into a few kilometres. Lengthen the optical path
    // through the landscape while sampling the air at the actual scene elevations.
    let s = integrate(r, dir, dist, steps, 4.0);
    textureStore(out3d, vec3<i32>(id), vec4<f32>(s.lum, dot(s.trans, vec3<f32>(1.0 / 3.0))));
}

// Sky irradiance as L2 SH, from the sky-view LUT plus a ground bounce below the horizon. Values
// are per unit sun illuminance; the lighting pass scales them.
var<workgroup> acc: array<array<vec3<f32>, 9>, 64>;

@compute @workgroup_size(64)
fn sky_sh(@builtin(local_invocation_index) li: u32) {
    var c: array<vec3<f32>, 9>;
    for (var k = 0; k < 9; k++) { c[k] = vec3<f32>(0.0); }
    let n_theta = 32u;
    let n_phi = 64u;
    let r = cam_r();
    let sun = g.sun_dir.xyz;
    let ground_t = trans_lookup(R_BOTTOM + 0.001, sun.y);
    // The ground's own radiance: lit by the sun and roughly by the zenith sky.
    let zen_uv = skyview_uv(r, 1.0, 1.0);
    let ground_lum = GROUND_ALBEDO / PI * (ground_t * max(sun.y, 0.0) + PI * textureSampleLevel(t_sky, lut_samp, zen_uv, 0.0).rgb * 0.5);
    for (var i = li; i < n_theta * n_phi; i += 64u) {
        let it = i / n_phi;
        let ip = i % n_phi;
        let cos_t = 1.0 - 2.0 * (f32(it) + 0.5) / f32(n_theta);
        let phi = 2.0 * PI * (f32(ip) + 0.5) / f32(n_phi);
        let sin_t = sqrt(1.0 - cos_t * cos_t);
        let d = vec3<f32>(sin_t * cos(phi), cos_t, sin_t * sin(phi));
        var lum = textureSampleLevel(t_sky, lut_samp, skyview_uv(r, d.y, cos_light_view(d)), 0.0).rgb;
        if (d.y < 0.0) { lum += ground_lum; }
        let w = 4.0 * PI / f32(n_theta * n_phi);
        let b = sh_basis(vec3<f32>(d.x, d.z, d.y));
        for (var k = 0; k < 9; k++) { c[k] += lum * b[k] * w; }
    }
    for (var k = 0; k < 9; k++) { acc[li][k] = c[k]; }
    workgroupBarrier();
    if (li == 0u) {
        for (var k = 0; k < 9; k++) {
            var s = vec3<f32>(0.0);
            for (var t = 0; t < 64; t++) { s += acc[t][k]; }
            sh_out[k] = vec4<f32>(s, 0.0);
        }
    }
}
