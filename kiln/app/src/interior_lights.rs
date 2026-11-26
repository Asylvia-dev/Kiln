//! Fixed player-height views of the installed Trader counter and the inn fire pit.
use crate::{gpu::Camera, interiors::Result, road_trip::offscreen_gpu, world::WorldFiles};
use glam::Vec3;
use std::path::Path;

pub(super) fn run(data: &Path, shot: Option<&str>, size: (u32, u32)) -> Result<()> {
    let files = WorldFiles::open(data)?;
    let mut gpu = offscreen_gpu()?;
    for (cell_name, name, eye, yaw, pitch) in [
        ("RiverwoodRiverwoodTrader", "trader", [-2.70, 1.68, 4.70], -38_f32, -11_f32),
        ("RiverwoodSleepingGiantInn", "inn", [-3.65, 1.70, 3.55], 46_f32, -12_f32),
    ] {
        let cell = files.index().interior_by_edid[cell_name];
        let room = files.load_interior(cell, &Default::default())?;
        let camera = Camera {
            pos: Vec3::from(eye), yaw: yaw.to_radians(), pitch: pitch.to_radians(), fov_y: 65_f32.to_radians(),
        };
        gpu.upload(&room);
        println!("kiln: {cell_name} {cell:06X}, camera {eye:?}, yaw {yaw}, pitch {pitch}, vertical FOV 65");
        if let Some(path) = shot.map(Path::new) {
            let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("invalid interior capture path")?;
            let out = path.with_file_name(format!("{stem}-{name}.png"));
            gpu.screenshot(&camera, size.0, size.1, &out)?;
            println!("kiln: wrote {}", out.display());
        }
    }
    Ok(())
}
