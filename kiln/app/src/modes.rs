//! Modes that finish before opening a save or loading the starting world.
use crate::{
    audio, exterior_walk, interior_lights, interior_trip, interiors, province, region_routes,
    region_views, regions, road_crossing, road_trip, whiterun, whiterun_trip, world, Args,
    RegionCommand,
};
use std::path::PathBuf;

type Mode = (fn(&Args) -> bool, fn(Args));

// The first match wins, including when several flags are present.
pub(crate) const EARLY_MODES: &[Mode] = &[
    (|a| a.exterior.is_some(), exterior),
    (|a| a.interior_lights, lights),
    (|a| a.whiterun_view, whiterun_view),
    (|a| a.road_trip_views, road_trip_views),
    (|a| a.whiterun_check, whiterun_check),
    (|a| matches!(a.region, Some(RegionCommand::Routes(_) | RegionCommand::Audit(_) | RegionCommand::Views(_))), region_check),
    (|a| a.road_crossing, crossing),
    (|a| a.sound, sound),
    (|a| a.trip == Some(interior_trip::Phase::Parent), trader_trip),
    (|a| a.trip == Some(interior_trip::Phase::CityParent), city_trip),
];

pub(crate) fn install_error(action: &str, error: impl std::fmt::Display) -> ! {
    eprintln!("kiln: could not {action}: {error}\nCheck --data or SKYRIM_DATA, enable the required masters and load them first, or repair or disable the affected plugin.");
    std::process::exit(1)
}

pub(crate) fn open_check_world(data: &std::path::Path) -> world::WorldFiles {
    world::WorldFiles::open(data).unwrap_or_else(|e| install_error("open Skyrim world", e))
}

pub(crate) fn installed<T, E: std::fmt::Display>(action: &str, result: Result<T, E>) -> T {
    result.unwrap_or_else(|e| install_error(action, e))
}

pub(crate) fn check_bone(skel: &crate::body::Skeleton, name: &str) -> usize {
    skel.find(name).unwrap_or_else(|| install_error("find skeleton bone", name))
}

// A headless check reports its first failed observation to its command-line caller.
macro_rules! require {
    ($condition:expr) => {
        if !($condition) { return Err(stringify!($condition).into()); }
    };
    ($condition:expr, $($message:tt)+) => {
        if !($condition) { return Err(format!($($message)+).into()); }
    };
}
macro_rules! require_eq {
    ($a:expr, $b:expr) => { require_eq!($a, $b, "{}", stringify!($a)); };
    ($a:expr, $b:expr, $($message:tt)+) => {
        match (&$a, &$b) {
            (actual, expected) if actual != expected => return Err(format!("{}: got {actual:?}, expected {expected:?}", format_args!($($message)+)).into()),
            _ => {}
        }
    };
}
pub(crate) use {require, require_eq};

pub(crate) fn check_failed(check: &str, error: impl std::fmt::Display) -> ! {
    eprintln!("FAIL {check}: {error}");
    std::process::exit(1)
}

pub(crate) fn data_dir(a: &Args) -> PathBuf {
    let data = match a.world {
        Some(source) => province::data_dir(source, a.data.clone()),
        None => world::find_data_dir(a.data.clone()).unwrap_or_else(|| install_error("find Skyrim", "Data folder missing")),
    };
    println!("kiln: reading {}", data.display());
    data
}

fn exterior(a: Args) {
    let source = a.exterior.unwrap();
    if let Err(e) = exterior_walk::run(source, a.data, a.shot) {
        eprintln!("FAIL {} exterior walk: {e}", source.edition());
        std::process::exit(1);
    }
}

fn lights(a: Args) {
    let data = data_dir(&a);
    interior_lights::run(&data, a.shot.as_deref(), a.size.unwrap_or((1600, 900)))
        .unwrap_or_else(|e| check_failed("placed interior lights", e));
}

fn whiterun_view(a: Args) {
    let data = data_dir(&a);
    let out = std::path::Path::new(a.shot.as_deref().unwrap_or("shots/whiterun-view.png"));
    if let Err(e) = whiterun::views(&data, out, a.size.unwrap_or((1600, 900))) {
        check_failed("Whiterun views", e);
    }
}

fn road_trip_views(a: Args) {
    let data = data_dir(&a);
    // Walked and direct views replace the whole world but belong to the same run.
    let _session = world::SkyrimFiles::open(&data).unwrap_or_else(|e| install_error("index Skyrim", e));
    let out = std::path::Path::new(a.shot.as_deref().unwrap_or("shots/road-trip-views.png"));
    if let Err(e) = road_trip::views(&data, out, a.size.unwrap_or((1280, 720))) {
        check_failed("road trip views", e);
    }
}

fn whiterun_check(a: Args) {
    let data = data_dir(&a);
    let out = std::path::Path::new(a.shot.as_deref().unwrap_or("shots/whiterun-approach.png"));
    if let Err(e) = whiterun::run(&data, out) {
        check_failed("Whiterun approach", e);
    }
}

fn region_check(a: Args) {
    let data = data_dir(&a);
    let result = match a.region {
        Some(RegionCommand::Routes(region)) => region_routes::run(&data, region),
        Some(RegionCommand::Audit(region)) => regions::run(&data, region),
        Some(RegionCommand::Views(region)) => {
            let out = a.shot.clone().unwrap_or_else(|| match region {
                Some((x, y)) => format!("shots/skyrim-region-{x}-{y}.png"),
                None => "shots/skyrim-regions.png".into(),
            });
            region_views::run(&data, region, std::path::Path::new(&out))
        }
        _ => unreachable!(),
    };
    if let Err(e) = result {
        check_failed("exterior region check", e);
    }
}

fn crossing(a: Args) {
    let data = data_dir(&a);
    if let Err(error) = road_crossing::run(&data) {
        check_failed("road crossing", error);
    }
}

fn sound(a: Args) {
    let data = data_dir(&a);
    // The sound check: the fight's sounds load from the install and the device plays them.
    let session = world::SkyrimFiles::open(&data).unwrap_or_else(|e| install_error("index Skyrim", e));
    let s = audio::Sounds::load(&session.assets);
    println!("{} the fight's sounds load from your install ({} of 14)", if s.count() == 14 { "PASS" } else { "FAIL" }, s.count());
    let Some(out) = audio::Audio::start() else {
        println!("FAIL no sound device opened");
        std::process::exit(1);
    };
    let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    out.play(&s.swing[0], 0.8, 1.0, 0.3);
    pause(180);
    out.play(&s.flesh[0], 1.0, 1.0, 0.0);
    pause(600);
    out.play(&s.swing_heavy[0], 0.9, 1.0, -0.3);
    pause(200);
    out.play(&s.armor[0], 1.0, 1.0, 0.0);
    pause(800);
    let n = out.played.load(std::sync::atomic::Ordering::Relaxed);
    // 1.78 s of 20 ms buffers is 89; allow for startup.
    let pass = n >= 70 && s.count() == 14;
    println!("{} the sound device played {n} buffers in 1.8 s (a swing, a flesh hit, a heavy swing, a hit on leather)", if pass { "PASS" } else { "FAIL" });
    std::process::exit(if pass { 0 } else { 1 });
}

fn trader_trip(a: Args) {
    let data = data_dir(&a);
    interior_trip::launch(&data, a.shot.as_deref()).unwrap_or_else(|e| { eprintln!("FAIL interior trip: {e}"); std::process::exit(1) });
}

fn city_trip(a: Args) {
    let data = data_dir(&a);
    whiterun_trip::launch(&data, a.shot.as_deref()).unwrap_or_else(|e| interiors::start_error("finish Whiterun trip", e));
}
