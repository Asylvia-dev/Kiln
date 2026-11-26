//! Install-and-GPU test of real worker publication, reversal and repeated exterior eviction.
use crate::{
    collision::Collision,
    gpu::Gpu,
    road_crossing,
    stream::{Stream, Tile},
    world,
};
use glam::Vec2;
use kiln_core::player::Ground;
use std::time::{Duration, Instant};

const HOME: (i32, i32) = (6, -9);
const NORTH: (i32, i32) = (6, -6);
const FAR: (i32, i32) = (6, -3);

fn center((x, y): (i32, i32)) -> Vec2 {
    Vec2::new(x as f32 + 0.5, -(y as f32 + 0.5)) * (4096.0 * kiln_formats::UNIT_M)
}

fn settle(stream: &mut Stream, gpu: &mut Gpu, ground: &mut Collision, at: Vec2) {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        stream.update(gpu, ground, at, Vec2::ZERO).unwrap();
        if stream.settled() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "exterior stream did not settle at {at:?}"
        );
        gpu.device.poll(wgpu::Maintain::Poll);
        std::thread::sleep(Duration::from_millis(5));
    }
    stream.wait_for_retire().unwrap();
    gpu.device.poll(wgpu::Maintain::Wait);
}

#[test]
#[ignore = "reads the Skyrim SE install and uploads real exterior tiles to a GPU"]
fn repeated_exterior_residency() {
    let data = world::find_data_dir(None).expect("Skyrim SE Data directory");
    let files = world::WorldFiles::open(&data).unwrap();
    let cells = files.land_cells();
    let east = cells.iter().map(|c| c.0).max().unwrap();
    let empty = center((east + 8, HOME.1)); // the full prefetch ring is outside authored LAND
    let road = road_crossing::road_spawn();
    let road_xz = Vec2::new(road.x, road.z);
    let adapter = pollster::block_on(wgpu::Instance::default().request_adapter(
        &wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        },
    ))
    .expect("GPU for real exterior uploads");
    let mut gpu = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    let mut uploader = gpu.stream_uploader();
    let mut ground = {
        let scene = files.load_start(HOME.0, HOME.1, 1).unwrap();
        gpu.set_chunk(HOME, uploader.prepare(&scene));
        Collision::build(&scene)
    };
    let original_floor = ground.floor(road.x, road.y, road.z);
    let reference = files.load_collision(NORTH.0, NORTH.1, 1).unwrap();
    let north_xz = center(NORTH);
    let north_land = reference
        .terrain(north_xz.x, north_xz.y)
        .expect("north LAND");
    let north_floor = reference.floor(north_xz.x, north_land, north_xz.y);
    drop(reference);
    let mut stream = Stream::new(
        files,
        uploader,
        Tile {
            centre: HOME,
            radius: 1,
        },
    );

    // Request the next populated tile and immediately retreat beyond retention distance.
    // A completed but stale worker result must be discarded even on a fast device.
    settle(&mut stream, &mut gpu, &mut ground, road_xz);
    assert!(gpu.tile_counts().contains_key(&NORTH));
    stream
        .update(&mut gpu, &mut ground, center(FAR), Vec2::ZERO)
        .unwrap();
    assert!(
        !stream.settled(),
        "expected a request for the next populated tile"
    );
    settle(&mut stream, &mut gpu, &mut ground, center(HOME));
    assert!(ground.land_heights(FAR).is_none() && !gpu.tile_counts().contains_key(&FAR));

    let mut first_return = None;
    for lap in 1..=2 {
        settle(&mut stream, &mut gpu, &mut ground, road_xz);
        settle(&mut stream, &mut gpu, &mut ground, north_xz);
        assert!((ground.floor(north_xz.x, north_land, north_xz.y) - north_floor).abs() < 0.02);
        settle(&mut stream, &mut gpu, &mut ground, center(FAR));
        assert!(ground.land_heights(FAR).is_some() && gpu.tile_counts().contains_key(&FAR));
        assert!(
            ground.land_heights(HOME).is_none() && !gpu.tile_counts().contains_key(&HOME),
            "old road tile survived travel beyond retention distance"
        );

        settle(&mut stream, &mut gpu, &mut ground, empty);
        assert!(
            gpu.tile_counts().is_empty(),
            "geometry persisted outside the authored world"
        );
        assert_eq!(ground.triangle_count(), 0);
        assert!(ground.terrain(empty.x, empty.y).is_none());

        for at in [center(FAR), north_xz, road_xz] {
            settle(&mut stream, &mut gpu, &mut ground, at);
        }
        let tiles = gpu.tile_counts();
        assert!(
            tiles.contains_key(&HOME) && tiles.contains_key(&NORTH) && !tiles.contains_key(&FAR)
        );
        assert!(tiles
            .values()
            .all(|&(parts, instances)| parts > 0 && instances > 0));
        assert!(ground.land_heights(FAR).is_none());
        let support = ground
            .floor_normal(road.x, original_floor, road.z)
            .expect("restored road cobble")
            .0;
        assert!(
            (support - original_floor).abs() < 0.02,
            "restored road height {support} vs {original_floor}"
        );
        let triangles = ground.triangle_count();
        let bytes = gpu.resident_bytes();
        println!("residency lap {lap}: {tiles:?} (parts, instances), {triangles} collision triangles, {bytes} tracked GPU bytes, road {support:.4} m");
        if let Some((first_tiles, first_triangles, first_bytes)) = &first_return {
            assert_eq!(&tiles, first_tiles, "returned GPU placements changed");
            assert_eq!(
                &triangles, first_triangles,
                "returned collision geometry changed"
            );
            assert_eq!(
                &bytes, first_bytes,
                "tracked GPU residency changed between identical returns"
            );
        } else {
            first_return = Some((tiles, triangles, bytes));
        }
    }
}
