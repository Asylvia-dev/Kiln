//! Photograph the late arrival and retirement of two exterior tiles on the Whiterun road.
//! Hold the eye still to isolate streaming, then move it over the gate benchmark's cobbles.
use crate::collision::Collision;
use crate::gpu::{tile, write_png, Camera, Gpu};
use crate::stream::{Stream, Tile};
use crate::world::WorldFiles;
use glam::{Vec2, Vec3};
use kiln_core::player::Ground;
use std::{
    error::Error,
    path::Path,
    time::{Duration, Instant},
};

pub(crate) const START_CELL: (i32, i32) = (6, -6);
// RoadChunkM04 ref 03AB18 above Honningbrew. Dragonsreach is between the roofs and pines.
const START: Vec2 = Vec2::new(459.27, 303.44);
const CASTLE: Vec2 = Vec2::new(404.52, -24.78); // WRCastleMainBuilding01LOD, ref 05D2BE
const GATE: Vec2 = Vec2::new(245.0, 122.0);
const W: u32 = 640;
const H: u32 = 360;

fn feet(ground: &Collision, road: Vec2) -> Result<Vec3, Box<dyn Error>> {
    let land = ground
        .terrain(road.x, road.y)
        .ok_or_else(|| format!("missing Whiterun road LAND at {road}"))?;
    Ok(Vec3::new(road.x, ground.floor(road.x, land + 0.5, road.y), road.y))
}

pub(crate) fn player_start(ground: &Collision) -> Result<(Vec3, f32), Box<dyn Error>> {
    let d = START - CASTLE;
    Ok((feet(ground, START)?, d.x.atan2(d.y)))
}

fn camera(ground: &Collision, road: Vec2, target: Vec2) -> Result<Camera, Box<dyn Error>> {
    let d = road - target;
    Ok(Camera {
        pos: feet(ground, road)? + crate::EYE * Vec3::Y,
        yaw: d.x.atan2(d.y),
        pitch: 0.03,
        fov_y: 70f32.to_radians(),
    })
}

#[derive(Clone, Copy)]
struct Region {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

const HORIZON: Region = Region {
    x: 0,
    y: 88,
    width: W,
    height: 184,
};

impl Region {
    // Centre the gate measurement on WRWallMainGate01EXT ref 05D2B9.
    fn landmark(camera: &Camera, centre: Vec3) -> Self {
        let clip = camera.proj(W as f32 / H as f32) * camera.view() * centre.extend(1.0);
        let x = ((clip.x / clip.w + 1.0) * 0.5 * W as f32).round() as i32;
        let y = ((1.0 - clip.y / clip.w) * 0.5 * H as f32).round() as i32;
        Self {
            x: (x - 40).clamp(0, W as i32 - 80) as u32,
            y: (y - 24).clamp(0, H as i32 - 48) as u32,
            width: 80,
            height: 48,
        }
    }

    // Count 8x8 blocks whose mean RGB changes by over six display levels.
    // Average before subtraction so subpixel jitter and dither don't read as missing geometry.
    fn changed(self, a: &[u8], b: &[u8]) -> f32 {
        let mut count = 0;
        for y in (self.y..self.y + self.height).step_by(8) {
            for x in (self.x..self.x + self.width).step_by(8) {
                let mut delta = [0i32; 3];
                for yy in y..y + 8 {
                    for xx in x..x + 8 {
                        let i = ((yy * W + xx) * 4) as usize;
                        for c in 0..3 {
                            delta[c] += i32::from(a[i + c]) - i32::from(b[i + c]);
                        }
                    }
                }
                count += u32::from(delta.iter().map(|v| v.abs()).sum::<i32>() > 6 * 64 * 3);
            }
        }
        100.0 * count as f32 / (self.width * self.height / 64) as f32
    }
}

#[derive(Default)]
struct Peak {
    band: f32,
    landmark: f32,
}

impl Peak {
    fn observe(&mut self, landmark: Region, a: &[u8], b: &[u8]) {
        self.band = self.band.max(HORIZON.changed(a, b));
        self.landmark = self.landmark.max(landmark.changed(a, b));
    }
}

fn save(out: &Path, frames: &[Vec<u8>]) -> Result<(), Box<dyn Error>> {
    let (pixels, width, height) = tile(frames, W, H, 4);
    write_png(out, width, height, &pixels)?;
    Ok(())
}

fn travel(files: WorldFiles, gpu: &mut Gpu, out: &Path) -> Result<(), Box<dyn Error>> {
    let replay = crate::road_crossing::RoadReplay::whiterun(&files)?;
    let path: Vec<_> = replay.path().collect();
    let initial = Tile {
        centre: (6, -3),
        radius: 1,
    };
    let world = files.load_start(6, -3, 1)?;
    let mut ground = Collision::build(&world);
    let mut uploader = gpu.stream_uploader();
    gpu.set_chunk(initial.centre, uploader.prepare(&world));
    gpu.reset_history();
    drop(world);
    let mut stream = Stream::new(files, uploader, initial);
    stream.prefetch(path[0], crate::stream::spawn_velocity(replay.heading()))?;
    // Follow the benchmark's recorded player coordinates, looking towards the gate on both legs.
    let length: f32 = path.windows(2).map(|p| p[0].distance(p[1])).sum();
    let turn = path
        .iter()
        .enumerate()
        .min_by(|a, b| a.1.x.total_cmp(&b.1.x))
        .unwrap()
        .0;
    let end = path.len() - 1;
    let sample = [
        0,
        turn / 3,
        2 * turn / 3,
        turn,
        turn + 1,
        turn + (end - turn) / 3,
        turn + 2 * (end - turn) / 3,
        end,
    ];
    let mut strip = Vec::new();
    let mut last = path[0];
    let mut tick = 0;
    let mut ever_published = false;
    let started = Instant::now();
    while let Some(&at) = path.get(tick) {
        let frame_start = Instant::now();
        gpu.set_transition_time(2.0 + started.elapsed().as_secs_f32());
        if let Some(p) = stream.update(gpu, &mut ground, at, (at - last) * 60.0)? {
            ever_published |= p.tile.centre == (3, -3);
        }
        if started.elapsed() > Duration::from_secs(100) {
            return Err("gate travel timed out waiting for ground".into());
        }
        if ground.terrain(at.x, at.y).is_some() {
            let cam = camera(&ground, at, GATE)?;
            let pixels = gpu.frames(&cam, W, H, 1);
            if sample.contains(&tick) {
                strip.push(pixels);
            }
            last = at;
            tick += 1;
        }
        // Keep wall-clock worker preparation meaningful even on a fast offscreen GPU.
        std::thread::sleep(
            Duration::from_secs_f64(1.0 / 60.0).saturating_sub(frame_start.elapsed()),
        );
    }
    if !ever_published {
        return Err("the gate road did not publish its western tile".into());
    }
    let stem = out.file_stem().unwrap_or_default().to_string_lossy();
    let motion = out.with_file_name(format!("{stem}-travel.png"));
    save(&motion, &strip)?;
    println!(
        "kiln: Whiterun gate road {:.1} m out and back, {} rendered frames -> {}",
        length,
        tick,
        motion.display()
    );
    Ok(())
}

fn offscreen_gpu() -> Result<Gpu, Box<dyn Error>> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok_or("no offscreen GPU adapter")?;
    Ok(Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb))
}

/// Full-resolution visual controls use the game's normal prefetch, residency and renderer.
pub(crate) fn views(data: &Path, out: &Path, (w, h): (u32, u32)) -> Result<(), Box<dyn Error>> {
    let files = crate::modes::open_check_world(data);
    let mut gpu = offscreen_gpu()?;
    let mut uploader = gpu.stream_uploader();
    let initial = Tile { centre: START_CELL, radius: 1 };
    let scene = files.load_start(START_CELL.0, START_CELL.1, 1)?;
    let mut ground = Collision::build(&scene);
    gpu.set_chunk(START_CELL, uploader.prepare(&scene));
    drop(scene);
    let mut stream = Stream::new(files, uploader, initial);
    let start = Instant::now();
    let mut offset = 0.0;
    let stem = out.file_stem().unwrap_or_default().to_string_lossy();
    // Player-height cameras, then a fixed eye on Whiterun's eastern wall walk looking out over
    // the farm. A fixed eye stores its height, yaw and pitch.
    for (suffix, pos, target, pitch, fixed) in [
        ("", START, CASTLE, 0.03, None),
        ("-river", Vec2::new(450.53, 235.46), Vec2::new(311., 165.), 0.01, None),
        ("-castle", Vec2::new(483., 14.), CASTLE, 0.42, None),
        // RoadChunkS02 at the river, looking along the road toward RoadChunkS03 outside the gate.
        ("-road", Vec2::new(450.53, 235.46), Vec2::new(305.76, 214.85), -0.03, None),
        ("-wall", Vec2::new(442., 48.), Vec2::ZERO, 0.0, Some(Vec3::new(-25.0, -152f32.to_radians(), -4f32.to_radians()))),
        // Open tundra east of the river road, looking north up the field toward the city.
        ("-tundra", Vec2::new(500., 170.), Vec2::new(500., 70.), -0.05, None),
    ] {
        let yaw = fixed.map_or((pos.x - target.x).atan2(pos.y - target.y), |f| f.y);
        stream.prefetch(pos, crate::stream::spawn_velocity(yaw))?;
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            gpu.set_transition_time(start.elapsed().as_secs_f32() + offset);
            stream.update(&mut gpu, &mut ground, pos, Vec2::ZERO)?;
            if stream.settled() { break; }
            if Instant::now() > deadline { return Err(format!("exterior stream timed out at {pos}").into()); }
            gpu.device.poll(wgpu::Maintain::Poll);
            std::thread::sleep(Duration::from_millis(5));
        }
        offset += 1.0;
        gpu.set_transition_time(start.elapsed().as_secs_f32() + offset);
        let mut cam = camera(&ground, pos, target)?;
        cam.pitch = pitch;
        if let Some(f) = fixed {
            (cam.pos, cam.yaw, cam.pitch) = (Vec3::new(pos.x, f.x, pos.y), f.y, f.z);
        }
        let path = if suffix.is_empty() { out.to_owned() } else { out.with_file_name(format!("{stem}{suffix}.png")) };
        write_png(&path, w, h, &gpu.capture(&cam, w, h))?;
        println!("kiln: {} at {:?}, {} MiB tracked", path.display(), cam.pos, gpu.resident_bytes() >> 20);
        // GPU pass times at each streamed view, as `KILN_BENCH` gives for a static shot.
        if let Some(n) = std::env::var("KILN_BENCH").ok().and_then(|v| v.parse::<u32>().ok()) {
            gpu.bench(&cam, w, h, n);
        }
    }
    Ok(())
}

pub(crate) fn run(data: &Path, out: &Path) -> Result<(), Box<dyn Error>> {
    let files = crate::modes::open_check_world(data);
    let mut gpu = offscreen_gpu()?;
    let mut uploader = gpu.stream_uploader();
    let initial = files.load_start(6, -9, 1)?;
    gpu.set_chunk((6, -9), uploader.prepare(&initial));
    drop(initial);
    let (lower_road, _) = files.load_chunk(6, -6, 1)?.ok_or("missing road")?;
    gpu.set_chunk((6, -6), uploader.prepare(&lower_road));
    drop(lower_road);
    let ground = files.load_collision_rect((3, -7), (8, -2))?;

    let mut strip = Vec::new();
    let mut failures = Vec::new();
    // RoadChunkS02 03AB0F at the river and RoadChunkS03 03AB2D outside the gate.
    // Both camera feet remain on resident LAND throughout the deliberate late arrival.
    for (key, road, target, reference) in [
        (
            (6, -3),
            Vec2::new(450.53, 235.46),
            Vec2::new(380., 150.),
            Vec3::new(349.30, -44.81, 159.79),
        ),
        (
            (3, -3),
            Vec2::new(305.76, 214.85),
            GATE,
            Vec3::new(278.89, -48.0, 107.90),
        ),
    ] {
        let cam = camera(&ground, road, target)?;
        let landmark = Region::landmark(&cam, reference);
        let (scene, _) = files
            .load_chunk(key.0, key.1, 1)?
            .ok_or("missing incoming tile")?;
        let chunk = uploader.prepare(&scene);
        gpu.set_transition_time(0.0);
        let far = gpu.capture(&cam, W, H);
        let mut prev = far.clone();
        strip.push(prev.clone());
        gpu.publish_chunk(key, chunk);
        let mut approach = Peak::default();
        for frame in 0..=40 {
            gpu.set_transition_time(frame as f32 / 60.0);
            let pixels = gpu.frames(&cam, W, H, 1);
            approach.observe(landmark, &prev, &pixels);
            if matches!(frame, 0 | 12 | 40) {
                strip.push(pixels.clone());
            }
            prev = pixels;
        }
        let settled = prev.clone();
        let direct = uploader.prepare(&scene);
        drop(scene);
        drop(gpu.set_chunk(key, direct));
        let near = gpu.capture(&cam, W, H);
        let near_error = HORIZON.changed(&settled, &near);
        let gate_error = landmark.changed(&settled, &near);
        let signal = HORIZON.changed(&far, &near);
        let landmark_signal = landmark.changed(&far, &near);
        if near_error > 1.0 || gate_error > 4.0 {
            failures.push(format!(
                "{key:?} settled near differs from direct upload {near_error:.2}%/{gate_error:.2}%"
            ));
        }
        if signal < 2.0 {
            failures.push(format!("{key:?} no visible scene handoff ({signal:.2}%)"));
        }
        // A perfectly smooth fade from a missing gate would still pass the frame check.
        // Require at least two thirds of its distant patch to agree with the detailed gate.
        if key == (3, -3) && landmark_signal > 100.0 / 3.0 {
            failures.push(format!(
                "distant main gate differs from its direct near view in {landmark_signal:.2}% of the patch (limit one third)"
            ));
        }
        strip.push(near.clone());
        prev = near;
        let mut removed = false;
        let mut retreat = Peak::default();
        for frame in 0..=40 {
            gpu.set_transition_time(1.0 + frame as f32 / 60.0);
            if !removed && !gpu.keep_chunk(key, false) {
                drop(gpu.remove_chunk(key));
                removed = true;
            }
            let pixels = gpu.frames(&cam, W, H, 1);
            retreat.observe(landmark, &prev, &pixels);
            if matches!(frame, 0 | 12 | 40) {
                strip.push(pixels.clone());
            }
            prev = pixels;
        }
        if !removed {
            return Err("retreat failed to release streamed tile".into());
        }
        let far_error = HORIZON.changed(&far, &prev);
        if far_error > 1.0 {
            failures.push(format!(
                "{key:?} retirement did not restore original view ({far_error:.2}%)"
            ));
        }
        println!("kiln: Whiterun {key:?}, eye {:.2?}, horizon / landmark changed area: approach peak {:.2}% / {:.2}%, retreat peak {:.2}% / {:.2}%, endpoints {signal:.2}% / {landmark_signal:.2}%, settled vs direct {near_error:.2}% / {gate_error:.2}%, restored {far_error:.2}%",cam.pos,approach.band,approach.landmark,retreat.band,retreat.landmark);
        for (action, peak) in [("arrival", approach), ("retirement", retreat)] {
            if peak.band > 5.0 || peak.landmark > 15.0 {
                failures.push(format!("{key:?} {action}: {:.2}% of horizon, {:.2}% of landmark jumped in one frame (limits 5% / 15%)",peak.band,peak.landmark));
            }
        }
        if key == (6, -3) {
            // On the next cobble the river tile and adjoining southwest farmland are resident.
            for centre in [key, (3, -6)] {
                let (scene, _) = files
                    .load_chunk(centre.0, centre.1, 1)?
                    .ok_or("missing road")?;
                gpu.set_chunk(centre, uploader.prepare(&scene));
            }
        }
    }
    save(out, &strip)?;
    println!(
        "kiln: {} (rows arrival/retirement by stop; columns prior, first frame, +200 ms, +667 ms)",
        out.display()
    );
    for key in [(6, -9), (6, -6), (6, -3), (3, -6)] {
        drop(gpu.remove_chunk(key));
    }
    drop((ground, uploader));
    travel(files, &mut gpu, out)?;
    if !failures.is_empty() {
        return Err(failures.join(", ").into());
    }
    println!("PASS Whiterun landmark transitions, direct near/far reference frames and streamed road travel");
    Ok(())
}
