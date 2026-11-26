@group(1) @binding(3) var t_point_shadows: texture_depth_2d_array;

// The six layers use 90-degree left-handed projections (+X, -X, +Y, -Y, +Z, -Z).
// Their forward depth is the dominant axis, rather than the radial distance to the bulb.
fn point_visibility(slot: i32, from_light: vec3<f32>, n: vec3<f32>, radius: f32, near_clip: f32, shadow_bias: f32) -> f32 {
    if (slot < 0) { return 1.0; }
    let near = min(max(near_clip, 0.002), radius * 0.99);
    let a = abs(from_light);
    let forward = max(a.x, max(a.y, a.z));
    if (forward <= near) { return 1.0; }
    // Normal offset in metres tracks one texel's footprint. XLIG bias 50 adds half a
    // texel. Scaling in texels keeps the correction small on geometry near the light.
    let texel = 2.0 * forward / f32(textureDimensions(t_point_shadows).x);
    let d = from_light + n * (texel * (0.5 + clamp(shadow_bias * 0.01, 0.0, 4.0)));
    let m = abs(d);
    var face: i32;
    var st: vec2<f32>;
    let z = max(m.x, max(m.y, m.z));
    if (z <= near) { return 1.0; }
    if (m.x >= m.y && m.x >= m.z) {
        face = select(1, 0, d.x >= 0.0);
        st = vec2<f32>(select(d.z, -d.z, d.x >= 0.0), -d.y);
    } else if (m.y >= m.z) {
        face = select(3, 2, d.y >= 0.0);
        st = vec2<f32>(d.x, select(-d.z, d.z, d.y >= 0.0));
    } else {
        face = select(5, 4, d.z >= 0.0);
        st = vec2<f32>(select(-d.x, d.x, d.z >= 0.0), -d.y);
    }
    let uv = 0.5 + 0.5 * st / z;
    let depth = radius / (radius - near) * (1.0 - near / z);
    return textureSampleCompareLevel(t_point_shadows, cmp_samp, uv, slot * 6 + face, depth);
}
