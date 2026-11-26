//! Offscreen geometry proof. Flat materials keep the silhouette of the decoded visual
//! strips and the relief of the installed LAND visible without a title-specific texture loader.

use super::Result;
use crate::collision::Collision;
use crate::gpu::{Camera, Gpu};
use crate::world::{Part, TexData, WaterLook, WorldData};
use glam::Vec3;
use kiln_formats::{dds::Format, exterior::Source};
use std::path::Path;
use std::sync::Arc;

fn pixel(rgba: [u8; 4]) -> TexData {
    TexData {
        format: Format::Rgba8,
        width: 1,
        height: 1,
        levels: vec![rgba.to_vec()],
    }
}

fn normals(part: &mut Part) {
    let mut sums = vec![Vec3::ZERO; part.vertices.len()];
    for tri in part.indices.chunks_exact(3) {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| Vec3::from(part.vertices[i as usize].pos));
        let normal = (b - a).cross(c - a);
        for &i in tri {
            sums[i as usize] += normal;
        }
    }
    for (v, sum) in part.vertices.iter_mut().zip(sums) {
        v.normal = sum.normalize_or(Vec3::Y).to_array();
    }
}

pub(super) fn render(path: &Path, mut lands: Vec<Part>, mut visual: Part, source: Source) -> Result<()> {
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for v in &visual.vertices {
        lo = lo.min(v.pos.into());
        hi = hi.max(v.pos.into());
    }
    let (centre, size) = ((lo + hi) * 0.5, hi - lo);
    let ground = Collision::from_parts((0, 0), &lands, vec![], Default::default());
    // Face the opening from the lakeshore and the lighthouse from its landward approach.
    let approach = match source {
        Source::Oblivion => Vec3::new(0.9, 0., -0.55),
        Source::Morrowind => Vec3::new(0.7, 0., -0.85),
    }
    .normalize();
    let distance = size.y.max(size.x.max(size.z) / 1.6) * 1.65;
    let mut eye = centre + approach * distance;
    let floor = ground
        .floor_normal(eye.x, f32::MAX, eye.z)
        .ok_or("camera lies outside the decoded LAND")?
        .0;
    eye.y = (floor + 1.65).max(centre.y + 0.12 * size.y);
    let dir = (centre - eye).normalize();
    let cam = Camera {
        pos: eye,
        yaw: (-dir.x).atan2(-dir.z),
        pitch: dir.y.asin(),
        fov_y: 50f32.to_radians(),
    };

    for part in &mut lands {
        normals(part);
    }
    normals(&mut visual);
    visual.texture = 1;
    lands.push(visual);
    // The shared uploader binds a water normal and flow texture even for wholly dry geometry.
    let world = WorldData {
        point_lights: Vec::new(),
        interior_light: None,
        interior_instances: Vec::new(),
        centre: (0, 0),
        water: vec![],
        placed: vec![],
        parts: lands,
        terrain: Default::default(),
        textures: vec![
            Arc::new(pixel([120, 115, 84, 255])),
            Arc::new(pixel([181, 170, 151, 255])),
            Arc::new(pixel([128, 128, 255, 255])),
        ],
        texture_keys: ["plain:earth", "plain:stone", "plain:normal"]
            .map(String::from)
            .to_vec(),
        land_textures: vec![],
        snow_maps: [None; 4],
        cloud_maps: None,
        stats: String::new(),
        water_look: WaterLook {
            flow: pixel([128, 128, 0, 255]),
            flow_origin: [0.; 2],
            flow_size: 1.,
            still: 2,
            flowing: 2,
        },
    };
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok_or("no GPU adapter for exterior shot")?;
    let mut gpu = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    if std::env::var_os("KILN_SUN").is_none() {
        gpu.look.sun_azimuth = 90.;
    }
    gpu.upload(&world);
    gpu.screenshot(&cam, 1600, 900, path)?;
    println!(
        "{} geometry proof written to {}",
        source.edition(),
        path.display()
    );
    Ok(())
}
