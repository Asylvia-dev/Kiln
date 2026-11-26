struct ClusterGrid {
    origin_step: vec4<f32>,
    dims: vec4<u32>,
};
struct PlacedLight {
    position_radius: vec4<f32>,
    intensity_slot: vec4<f32>,
    clip_bias: vec4<f32>,
};
@group(1) @binding(0) var<uniform> grid: ClusterGrid;
@group(1) @binding(1) var<storage, read> cluster_list: array<u32>;
@group(1) @binding(2) var<storage, read> points: array<PlacedLight>;

fn placed_lighting(p: vec3<f32>, n: vec3<f32>, v: vec3<f32>, albedo: vec3<f32>, f0: vec3<f32>, a: f32, nv: f32) -> vec3<f32> {
    let cell = vec3<i32>(floor((p - grid.origin_step.xyz) / grid.origin_step.w));
    if (any(cell < vec3<i32>(0)) || any(vec3<u32>(cell) >= grid.dims.xyz)) { return vec3<f32>(0.0); }
    let c = vec3<u32>(cell);
    let cluster = c.x + grid.dims.x * (c.y + grid.dims.y * c.z);
    var total = vec3<f32>(0.0);
    let end = cluster_list[cluster + 1u];
    for (var i = cluster_list[cluster]; i < end; i++) {
        let light = points[cluster_list[i]];
        let ray = light.position_radius.xyz - p;
        let d2 = dot(ray, ray);
        let radius = light.position_radius.w;
        let u2 = d2 / (radius * radius);
        if (u2 >= 1.0) { continue; }
        let l = ray * inverseSqrt(max(1e-8, d2));
        let nl = dot(n, l);
        if (nl <= 0.0) { continue; }
        let hv = l + v;
        let h = hv * inverseSqrt(max(dot(hv,hv), 1e-8));
        let nh = max(dot(n, h), 0.0);
        let vh = max(dot(v, h), 0.0);
        let f = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
        let brdf = albedo * (1.0 - f) / PI + f * d_ggx(nh, a) * v_smith(nv, nl, a);
        let window = 1.0 - u2 * u2;
        // Regularize the inverse square over a 12 cm emitter and go smoothly to zero at R.
        let falloff = window * window / (d2 + 0.0144);
        let vis = point_visibility(i32(light.intensity_slot.w), -ray, n, radius, light.clip_bias.x, light.clip_bias.y);
        total += brdf * light.intensity_slot.rgb * (nl * falloff * vis);
    }
    return total;
}
