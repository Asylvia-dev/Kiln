use crate::{body, gpu, player_body, world, Camera, Gpu, Vec3};

#[test]
fn tiny_offscreen_frames_render_without_an_install() {
    let instance = wgpu::Instance::new(&Default::default());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("offscreen adapter");
    let gpu = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    let cam = Camera { pos: Vec3::ZERO, yaw: 0., pitch: 0., fov_y: 1. };
    for (w, h) in [(1, 1), (2, 31), (62, 1), (1, 63)] {
        assert_eq!(gpu.frames(&cam, w, h, 1).len(), (w * h * 4) as usize);
    }
}

/// Renders a sequence of poses from one camera and tiles them into a film strip.
pub(crate) fn film(w: &world::WorldData, cam: &Camera, ch: &body::Character, poses: &[Vec<glam::Mat4>], model: glam::Mat4, out: &str) {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None, force_fallback_adapter: false })).expect("no GPU adapter");
    let mut g = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    g.upload(w);
    let ids: Vec<usize> = ch.parts.iter().enumerate().map(|(pi, part)| {
        let v = ch.skin(pi, &poses[0]);
        g.add_dynamic(&v, &part.indices, &part.texture, part.alpha_test, part.two_sided)
    }).collect();
    let (fw, fh) = (640, 400);
    let mut frames = Vec::new();
    for pose in poses {
        for (pi, id) in ids.iter().enumerate() {
            g.update_dynamic(*id, &ch.skin(pi, pose), model);
        }
        frames.push(g.capture(cam, fw, fh));
    }
    let (img, tw, th) = gpu::tile(&frames, fw, fh, (frames.len() as u32).min(4));
    gpu::write_png(std::path::Path::new(out), tw, th, &img).expect("write film strip");
    println!("kiln: wrote {out} ({} frames)", poses.len());
}

/// Film the same equipped avatar and physical sword that the game window draws.
pub(crate) fn film_scene(w: &world::WorldData, cam: &Camera, ch: &body::Character, prop: &body::Prop, (avatar, placement, yaw, first): (&mut player_body::PlayerBody, impl Fn(usize) -> (Vec3, Vec3), f32, bool), frames: &[(Vec<glam::Mat4>, glam::Mat4, Vec<glam::Mat4>)], incoming: &[Option<glam::Mat4>], model: glam::Mat4, out: &str) {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None, force_fallback_adapter: false })).expect("no GPU adapter");
    let mut g = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    g.upload(w);
    let ids: Vec<usize> = ch.parts.iter().enumerate().map(|(pi, part)| g.add_dynamic(&ch.skin(pi, &frames[0].0), &part.indices, &part.texture, part.alpha_test, part.two_sided)).collect();
    let pids: Vec<usize> = prop.parts.iter().map(|(v, i, t, a, two)| g.add_dynamic(v, i, t, *a, *two)).collect();
    avatar.upload(&mut g);
    let (fw, fh) = (640, 400);
    let mut shots = Vec::new();
    let mut incoming_ids = Vec::new();
    for (index, (pose, pm, arm_pose)) in frames.iter().enumerate() {
        for (pi, id) in ids.iter().enumerate() {
            g.update_dynamic(*id, &ch.skin(pi, pose), model);
        }
        let (feet, eye) = placement(index);
        avatar.draw(&mut g, arm_pose, feet, yaw, first, false);
        for (k, id) in pids.iter().enumerate() {
            g.update_dynamic(*id, &prop.parts[k].0, *pm);
        }
        if let Some(Some(transform)) = incoming.get(index) {
            if incoming_ids.is_empty() {
                incoming_ids = prop.parts.iter().map(|(v, i, t, a, two)| g.add_dynamic(v, i, t, *a, *two)).collect();
            }
            for (part, id) in prop.parts.iter().zip(&incoming_ids) {
                g.update_dynamic(*id, &part.0, *transform);
            }
        }
        let pos = if first { avatar.clear_collar(eye, cam.yaw, arm_pose, feet, yaw) } else { eye };
        let frame_cam = Camera { pos, yaw: cam.yaw, pitch: cam.pitch, fov_y: cam.fov_y };
        shots.push(g.capture(&frame_cam, fw, fh));
    }
    let columns = if incoming.is_empty() { 4 } else { 3 };
    let (img, tw, th) = gpu::tile(&shots, fw, fh, (shots.len() as u32).min(columns));
    gpu::write_png(std::path::Path::new(out), tw, th, &img).expect("write film strip");
    println!("kiln: wrote {out} ({} frames)", frames.len());
}

pub(crate) fn shot(w: &world::WorldData, cam: &Camera, out: &str) {
    shot_with(w, cam, out, &[]);
}

/// An offscreen frame with characters posed in it.
pub(crate) fn shot_with(w: &world::WorldData, cam: &Camera, out: &str, chars: &[(&body::Character, Vec<glam::Mat4>, glam::Mat4)]) {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None, force_fallback_adapter: false })).expect("no GPU adapter");
    let mut g = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    g.upload(w);
    for (ch, pose, model) in chars {
        for (pi, part) in ch.parts.iter().enumerate() {
            let v = ch.skin(pi, pose);
            let id = g.add_dynamic(&v, &part.indices, &part.texture, part.alpha_test, part.two_sided);
            g.update_dynamic(id, &v, *model);
        }
    }
    g.screenshot(cam, 1600, 900, std::path::Path::new(out)).expect("write screenshot");
    println!("kiln: wrote {out} (camera {:.1} {:.1} {:.1})", cam.pos.x, cam.pos.y, cam.pos.z);
}
