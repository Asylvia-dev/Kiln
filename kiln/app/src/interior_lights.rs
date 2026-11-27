//! Fixed player-height views of the installed Trader counter and the inn fire pit.
use crate::{
    gpu::{Camera, Gpu}, interiors::{IndoorAvatar, Result}, road_trip::offscreen_gpu,
    world::{Part, Pbr, Surface, Vertex, WorldData, WorldFiles},
    Body, Collision,
};
use glam::{Mat4, Vec3};
use kiln_core::player::Ground;
use std::path::Path;

pub(super) fn run(data: &Path, shot: Option<&str>, size: (u32, u32)) -> Result<()> {
    let files = crate::modes::open_check_world(data);
    let mut gpu = offscreen_gpu()?;
    let bench = std::env::var("KILN_BENCH").ok().and_then(|n| n.parse::<u32>().ok()).filter(|&n| n > 0);
    // Independent Skyrim.esm REFR survey, including the two placed hearth lights.
    let trader = [(0x05a198, 5.7205), (0x05a358, 5.0999), (0x05abcd, 8.2273), (0x05c00e, 2.4497), (0x05c03b, 2.7601)];
    let inn = [(0x0539e1, 3.5863), (0x0539e9, 5.4346), (0x05ed8c, 5.7215), (0x05ed8d, 6.3910),
        (0x05ed8f, 3.5863), (0x060147, 2.6322), (0x093ba2, 7.1721), (0x09dcf1, 7.4535)];
    for (shot_index, (cell_name, name, eye, yaw, pitch, expected)) in [
        ("RiverwoodRiverwoodTrader", "trader", [-2.70, 1.68, 4.70], -38_f32, -11_f32, &trader[..]),
        ("RiverwoodSleepingGiantInn", "inn", [-3.65, 1.70, 3.55], 46_f32, -12_f32, &inn[..]),
    ].into_iter().enumerate() {
        let cell = *files.index().interior_by_edid().get(cell_name).ok_or_else(|| format!("missing interior {cell_name}"))?;
        let room = files.load_interior(cell, &Default::default())?;
        let mut actual: Vec<_> = room.point_lights.iter().map(|light| (light.form, light.radius)).collect();
        actual.sort_by_key(|&(id, _)| id);
        if actual.len() != expected.len() || !actual.iter().zip(expected).all(|(&(id, r), &(want, metres))| id == want && (r-metres).abs() < 0.001) {
            return Err(format!("{cell_name} placed IDs and radii {actual:?}, expected {expected:?}").into());
        }
        let camera = Camera {
            pos: Vec3::from(eye), yaw: yaw.to_radians(), pitch: pitch.to_radians(), fov_y: 65_f32.to_radians(),
        };
        gpu.upload(&room);
        gpu.set_light_tick(0);
        // Match the ambient executable's sequence of two stills, independent of bench length.
        gpu.rewind_capture(shot_index as u32);
        println!("kiln: {cell_name} {cell:06X}, {} placed lights, camera {eye:?}, yaw {yaw}, pitch {pitch}, vertical FOV 65", actual.len());
        if let Some(path) = shot.map(Path::new) {
            let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("invalid interior capture path")?;
            let out = path.with_file_name(format!("{stem}-{name}.png"));
            gpu.screenshot(&camera, size.0, size.1, &out)?;
            println!("kiln: wrote {}", out.display());
        } else if let Some(n) = bench {
            gpu.bench(&camera, size.0, size.1, n);
        }
        if let Some(n) = bench.filter(|_| std::env::var("KILN_BENCH_ACTOR").as_deref() == Ok("1")) {
            bench_actor(&files, &room, &mut gpu, &camera, size, n)?;
        }
        let capture = |gpu: &Gpu, tick| {
            gpu.set_light_tick(tick);
            gpu.rewind_capture(0);
            gpu.capture(&camera, 256, 144)
        };
        let first = capture(&gpu, 0);
        if capture(&gpu, 137) == first { return Err(format!("{cell_name} flicker remained static across 137 ticks").into()); }
        drop(room);
        let rebuilt = files.load_interior(cell, &Default::default())?;
        gpu.upload(&rebuilt);
        if capture(&gpu, 0) != first { return Err(format!("{cell_name} freshly uploaded replay changed pixels at the same tick").into()); }
        check_radii(&mut gpu, rebuilt)?;
        println!("PASS {cell_name}: {} GPU radius controls, hearth blocker control, deterministic lit frames", actual.len());
    }
    Ok(())
}

fn bench_actor(files: &WorldFiles, room: &WorldData, gpu: &mut Gpu, camera: &Camera, size: (u32, u32), n: u32) -> Result<()> {
    let ground = Collision::build(room);
    let position = camera.pos + camera.dir().with_y(0.).normalize() * 1.4;
    let floor = ground.floor(position.x, camera.pos.y - 0.55, position.z);
    if !floor.is_finite() { return Err("no interior floor under the benchmark actor".into()); }
    let mut body = Body::at(&ground, position.x, floor, position.z);
    body.interior = true;
    body.third = true;
    let mut avatar_camera = Camera { pos: camera.pos, yaw: camera.yaw, pitch: camera.pitch, fov_y: camera.fov_y };
    let avatar = IndoorAvatar::new(files, gpu, &ground, &body, &avatar_camera, &Default::default())?;
    avatar.draw(gpu, &ground, &body, &mut avatar_camera, &Default::default(), 1.);
    let visible = gpu.dynamic_visibility().into_iter().filter(|v| *v).count();
    if visible == 0 { return Err("the indoor avatar had no visible skinned or equipped parts".into()); }
    println!("kiln: equipped indoor avatar, {visible} dynamic parts, same room camera");
    gpu.set_light_tick(0);
    gpu.bench(camera, size.0, size.1, n);
    avatar.hide(gpu);
    Ok(())
}

/// A white diffuse wall facing the camera. Coordinates are expressed in radii so the
/// same pixels sample the same fractions of every installed light's effective bounds.
fn wall(center: Vec3, right: Vec3, half_extent: f32) -> Part {
    let vertices = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x,y]| Vertex {
        pos: (center + (right * x + Vec3::Y * y) * half_extent).to_array(), normal: right.cross(Vec3::Y).to_array(),
        color: [255; 4], uv: [0.; 2],
    });
    Part {
        mesh_key: None, lod_cells: vec![], vertices: vertices.into(), indices: vec![0,1,2,0,2,3],
        texture: 0, normal: None, tangents: vec![], surface: Surface::PLAIN, alpha_test: None,
        two_sided: true, instances: vec![Mat4::IDENTITY], solid: true, water: false, land: None, pbr: Pbr::NONE,
    }
}

fn check_radii(gpu: &mut Gpu, mut room: WorldData) -> Result<()> {
    // Isolate each emitter so overlapping radii, shadows from furniture and wall materials
    // cannot conceal a wrong light. Use the room's authored ambient and a real G-buffer.
    room.placed.clear();
    room.textures.truncate(1);
    room.texture_keys.truncate(1);
    let lights = std::mem::take(&mut room.point_lights);
    for light in lights {
        let (r, p, form) = (light.radius, light.pos, light.form);
        // The two hearth blockers exercise different cube faces and off-centre UVs.
        let yaw = if form == 0x09dcf1 { -std::f32::consts::FRAC_PI_2 } else { 0. };
        let mut camera = Camera { pos: p, yaw, pitch: 0., fov_y: 2. * 0.375_f32.atan() };
        let forward = camera.dir();
        let right = forward.cross(Vec3::Y);
        camera.pos -= forward * (1.7 * r);
        room.parts = vec![wall(p + forward * (0.3 * r), right, 2. * r)];
        room.interior_instances = vec![vec![0]];
        let sample = |gpu: &mut Gpu, room: &WorldData| {
            gpu.upload(room);
            gpu.set_light_tick(0);
            gpu.probe_hdr_row(&camera, 128, 64)
        };
        let dark = sample(gpu, &room);
        room.point_lights.push(light);
        let lit = sample(gpu, &room);
        let gain = |x: usize| (lit[x] - dark[x]).max_element();
        // The centre is 0.30R away, the next sample 0.62R, the outside sample 1.11R.
        // Uniform ambient leaves a nonzero control outside the light.
        let (near, mid, outside) = (gain(64), gain(87), gain(109));
        if !(near > mid && mid > 0. && dark[109].min_element() > 0. && lit[109] == dark[109]) {
            return Err(format!("light {form:06X} radius {r:.3} m: inside HDR gains {near:.6}, {mid:.6}, outside {outside:.6}").into());
        }
        println!("kiln: light {form:06X} radius {r:.3} m, near/mid/outside HDR gains {near:.6}/{mid:.6}/{outside:.6}");
        if matches!(form, 0x05abcd | 0x09dcf1) {
            // Block the ray from the hearth to x=87 halfway to the wall. The camera
            // still sees that wall pixel beside the blocker. Its mirror at x=40 stays lit.
            room.parts.push(wall(p + (right * 0.27 + forward * 0.15) * r, right, 0.09 * r));
            room.interior_instances.push(vec![0]);
            let blocked = sample(gpu, &room);
            room.point_lights.clear();
            let blocked_dark = sample(gpu, &room);
            let shadow = (blocked[87] - blocked_dark[87]).max_element();
            let clear = (blocked[40] - blocked_dark[40]).max_element();
            let shadows_off = std::env::var("KILN_POINT_SHADOWS").ok().and_then(|v| v.parse::<usize>().ok()) == Some(0);
            let expected = if shadows_off { shadow > 0.8 * mid } else { shadow < 0.15 * mid };
            if !(expected && clear > 0.8 * gain(40)) {
                return Err(format!("hearth {form:06X} HDR gain {mid:.6}, behind blocker {shadow:.6}, unoccluded control {clear:.6}").into());
            }
            println!("kiln: hearth {form:06X} HDR gain behind blocker {shadow:.6}, beside blocker {clear:.6}");
        }
        room.point_lights.clear();
    }
    Ok(())
}
