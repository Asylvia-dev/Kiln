// World-space radiance accumulates into the pre-exposed HDR scene after water and before TAA and bloom.
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var scene_albedo: texture_2d<f32>;
@group(0) @binding(3) var scene_normal: texture_2d<f32>;
@group(1) @binding(0) var art_image: texture_2d<f32>;
@group(1) @binding(1) var art_sample: sampler;

struct Source {
    @location(0) center_size: vec4<f32>,
    @location(1) color_power: vec4<f32>,
    @location(2) axis_phase: vec4<f32>,
};
struct Vary {
    @builtin(position) p: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) radiance: vec3<f32>,
    @location(2) source: vec4<f32>,
    @location(3) phase: f32,
};
fn corner(id: u32) -> vec2<f32> {
    var corners = array<vec2<f32>,6>(vec2(-1.,-1.),vec2(1.,-1.),vec2(-1.,1.),vec2(-1.,1.),vec2(1.,-1.),vec2(1.,1.));
    return corners[id];
}
fn vary(s: Source) -> Vary {
    var v: Vary;
    v.radiance = s.color_power.rgb * s.color_power.w * (12000.0 * g.params.x);
    v.source = s.center_size;
    v.phase = s.axis_phase.w;
    return v;
}
@vertex fn vs_sprite(s: Source, @builtin(vertex_index) id: u32) -> Vary {
    var v = vary(s);
    v.uv = corner(id);
    let offset = transpose(g.view) * vec4(v.uv * s.center_size.w, 0., 0.);
    v.p = g.view_proj * vec4(s.center_size.xyz + offset.xyz, 1.);
    return v;
}
@fragment fn fs_sprite(i: Vary) -> @location(0) vec4<f32> {
    let r = length(i.uv);
    let theta = atan2(i.uv.y, i.uv.x);
    let edge = 0.85 + 0.10*sin(3.0*theta + i.phase*6.28 + g.params.y*3.0) + 0.05*sin(7.0*theta - g.params.y*4.0);
    let mask = max(1.0 - r/edge, 0.0);
    let hot = mask*mask*mask;
    let surface_z = textureLoad(scene_depth,vec2<i32>(i.p.xy),0);
    let clearance = g.proj.y/max(surface_z,1e-8) - 1.0/i.p.w;
    let soft = smoothstep(0.0,max(i.source.w*0.55,0.015),clearance);
    return vec4((i.radiance * (mask*mask + hot*2.2) + dot(i.radiance,vec3(0.17))*hot*hot)*soft, 0.);
}
@vertex fn vs_model(s: Source, @location(3) position: vec3<f32>, @location(4) uv: vec2<f32>, @location(5) color: vec4<f32>, @location(6) billboard: vec3<f32>, @location(7) fixed_axis: vec3<f32>) -> Vary {
    var v = vary(s);
    let forward = s.axis_phase.xyz;
    let ref_up = select(vec3(0.,1.,0.),vec3(0.,0.,1.),abs(forward.y)>0.95);
    let right = normalize(cross(forward,ref_up));
    let up = cross(right,forward);
    let basis = mat3x3(right,forward,up);
    var facing = (transpose(g.view)*vec4(billboard,0.)).xyz;
    if (dot(fixed_axis,fixed_axis) > 0.5) {
        let axis = basis * fixed_axis;
        let side = cross(axis,g.cam_pos.xyz-s.center_size.xyz);
        // End-on the trail foreshortens behind the rigid camera-facing head.
        var lateral = right;
        if (dot(side,side)>1e-8) { lateral = normalize(side); }
        facing = lateral*billboard.x + cross(lateral,axis)*billboard.z;
    }
    let world = s.center_size.xyz + (basis*position + facing)*s.center_size.w;
    v.p = g.view_proj * vec4(world,1.);
    v.uv = uv;
    v.radiance *= color.rgb * color.a;
    return v;
}
@fragment fn fs_model(i: Vary) -> @location(0) vec4<f32> {
    let texel = textureSample(art_image, art_sample, i.uv);
    return vec4(i.radiance * texel.rgb * texel.a, 0.);
}

// Conservative projection of a light-sized box. When it crosses the eye plane the screen
// bounds cover the viewport. The fragment still tests the true light sphere against world depth.
@vertex fn vs_light(s: Source, @builtin(vertex_index) id: u32) -> Vary {
    var v = vary(s);
    let c = g.view_proj * vec4(s.center_size.xyz, 1.);
    let radius = s.center_size.w;
    let xy = corner(id);
    var screen = xy;
    if (c.w > radius + g.proj.y) {
        let halfsize = radius * vec2(2.*g.proj.x*g.screen.z,2.*g.proj.x*g.screen.w);
        let a = (c.xy + xy*halfsize) / (c.w-radius);
        let b = (c.xy + xy*halfsize) / (c.w+radius);
        screen = select(min(a,b),max(a,b),xy>vec2(0.));
    } else if (c.w < -radius) { screen = vec2(2.0); }
    v.p = vec4(screen,0.5,1.);
    return v;
}
@fragment fn fs_light(i: Vary) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(i.p.xy);
    let depth = textureLoad(scene_depth, coord, 0);
    if (depth <= 0.0) { discard; }
    let delta = i.source.xyz - world_from_depth(i.p.xy*g.screen.zw,depth);
    let d2 = dot(delta,delta);
    let weight = 1.0 - d2/(i.source.w*i.source.w);
    if (weight <= 0.0) { discard; }
    let normal = oct_decode(textureLoad(scene_normal,coord,0).xy);
    let material = textureLoad(scene_albedo,coord,0).rgb;
    // Finite-source Lambert term, including a broad highlight on dark metal.
    let ndl = clamp((dot(normal,delta) + 0.08) * inverseSqrt(d2+0.0064),0.,1.);
    let irradiance = i.radiance * (weight*weight)/(1.0+3.0*d2);
    return vec4(irradiance * (material + 0.035) * ndl, 0.);
}
