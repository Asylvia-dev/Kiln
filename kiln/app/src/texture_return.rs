//! Install-and-GPU check that Riverwood's textures come back at launch quality after the walk to
//! Honningbrew Meadery and home. A tile reloaded while the road's tiles still hold memory
//! arrives with smaller texture mips; the streamer must restore it once that memory is freed.
use crate::{collision::Collision, gpu::Gpu, stream::{Stream, Tile}, world};
use glam::Vec2;
use std::time::{Duration, Instant};

const START: Tile = Tile { centre: (5, -11), radius: 3 };
/// Road waypoints from Riverwood's three-way junction past the meadery door to the river road,
/// where the starting block is out of retention range (render X/Z, metres).
const ROAD: [(f32, f32); 8] = [
    (315.95, 638.44), (359.89, 588.91), (335.10, 540.51), (386.81, 499.72), (409.59, 416.06), (439.0, 330.0), (439.98, 257.85),
    (450.53, 235.46),
];

/// Stand at `at` until the streamer has been idle for longer than a tile's fade-in, as a player
/// standing still would: a texture upgrade starts only once its tile is fully shown.
fn settle(stream: &mut Stream, gpu: &mut Gpu, ground: &mut Collision, at: Vec2, peak: &mut u64) {
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut idle = None;
    loop {
        stream.update(gpu, ground, at, Vec2::ZERO).unwrap();
        *peak = (*peak).max(gpu.resident_bytes());
        if !stream.settled() {
            idle = None;
        } else if idle.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(700) {
            break;
        }
        assert!(Instant::now() < deadline, "exterior stream did not settle at {at:?}");
        gpu.device.poll(wgpu::Maintain::Poll);
        std::thread::sleep(Duration::from_millis(5));
    }
    stream.wait_for_retire().unwrap();
    gpu.device.poll(wgpu::Maintain::Wait);
}

#[test]
#[ignore = "reads the Skyrim SE install and uploads real exterior tiles to a GPU"]
fn riverwood_textures_return_to_launch_quality() {
    let data = world::find_data_dir(None).expect("Skyrim SE Data directory");
    let files = world::WorldFiles::open(&data).unwrap();
    let adapter = pollster::block_on(wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .expect("GPU for real exterior uploads");
    let mut gpu = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    let mut uploader = gpu.stream_uploader();
    let mut ground = {
        let scene = files.load_start(START.centre.0, START.centre.1, START.radius).unwrap();
        gpu.set_chunk(START.centre, uploader.prepare(&scene));
        Collision::build(&scene)
    };
    let mut stream = Stream::new(files, uploader, START);
    let home = Vec2::new(ROAD[0].0, ROAD[0].1);
    let mut peak = 0;
    settle(&mut stream, &mut gpu, &mut ground, home, &mut peak);
    let launch = gpu.texture_edges();
    let launch_bytes = gpu.resident_bytes();
    println!("launch: texture edges {launch:?}, {} MiB tracked", launch_bytes >> 20);
    let mut arrivals = Vec::new();
    for trip in 1..=2 {
        for &(x, z) in ROAD.iter().skip(1) {
            settle(&mut stream, &mut gpu, &mut ground, Vec2::new(x, z), &mut peak);
        }
        assert!(!gpu.texture_edges().contains_key(&START.centre), "trip {trip}: Riverwood should retire at the river road");
        for &(x, z) in ROAD.iter().rev().skip(1) {
            settle(&mut stream, &mut gpu, &mut ground, Vec2::new(x, z), &mut peak);
        }
        // The edge the block arrived with, before any upgrade, was printed by the streamer.
        let edges = gpu.texture_edges();
        let bytes = gpu.resident_bytes();
        println!("trip {trip} home: texture edges {edges:?}, {} MiB tracked, {} MiB peak so far", bytes >> 20, peak >> 20);
        arrivals.push(bytes);
        for (tile, &edge) in &launch {
            if let Some(&now) = edges.get(tile) {
                assert_eq!(now, edge, "trip {trip}: tile {tile:?} textures at {now} px, launched at {edge} px");
            }
        }
        assert_eq!(edges.get(&START.centre), launch.get(&START.centre), "trip {trip}: Riverwood's block is not at launch quality");
    }
    assert!(arrivals[1] <= arrivals[0] + (16 << 20), "repeat returns should hold the same memory: {arrivals:?}");
    // An upgrade may briefly hold both copies, up to seven eighths of the configured memory.
    let configured = std::env::var("KILN_GPU_MB").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(6144) << 20;
    assert!(peak <= configured / 8 * 7, "tracked GPU memory peaked at {} MiB", peak >> 20);
}
