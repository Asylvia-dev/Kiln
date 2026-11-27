use crate::{interior_trip, province, whiterun, whiterun_trip, Region};

#[derive(Clone, Copy)]
pub(crate) enum RegionCommand {
    Audit(Option<Region>),
    Views(Option<Region>),
    Routes(Option<Region>),
    Play(Region),
    Bench(Region),
}

pub(crate) struct Args {
    pub(crate) data: Option<String>,
    pub(crate) load: Option<std::path::PathBuf>,
    pub(crate) start_hour: u8,
    pub(crate) show_clock: bool,
    pub(crate) trip: Option<interior_trip::Phase>,
    pub(crate) interior_lights: bool,
    pub(crate) cell: (i32, i32),
    pub(crate) radius: i32,
    pub(crate) spawn: Option<(f32, f32)>,
    pub(crate) shot: Option<String>,
    pub(crate) top: bool,
    pub(crate) cam: Option<[f32; 5]>,
    pub(crate) walk: bool,
    pub(crate) exterior: Option<kiln_formats::exterior::Source>,
    pub(crate) world: Option<kiln_formats::exterior::Source>,
    pub(crate) check_textures: bool,
    pub(crate) road_crossing: bool,
    pub(crate) road_play: bool,
    pub(crate) whiterun_play: bool,
    pub(crate) whiterun_check: bool,
    pub(crate) whiterun_view: bool,
    pub(crate) whiterun_bench: bool,
    pub(crate) road_bench: bool,
    pub(crate) road_trip: bool,
    pub(crate) road_trip_views: bool,
    pub(crate) static_bench: bool,
    pub(crate) region: Option<RegionCommand>,
    pub(crate) size: Option<(u32, u32)>,
    pub(crate) body: bool,
    pub(crate) magic: bool,
    pub(crate) cast: bool,
    pub(crate) player: bool,
    pub(crate) sound: bool,
    pub(crate) fight: bool,
    pub(crate) live_shot: bool,
    pub(crate) gait: bool,
    pub(crate) frames: Option<u32>,
}

pub(crate) fn args() -> Args {
    let v: Vec<String> = std::env::args().skip(1).collect();
    let mut a = Args {
        cell: (5, -11), radius: 3, spawn: None,
        start_hour: 12, show_clock: false, load: None, trip: None, interior_lights: false, data: None, shot: None, top: false, cam: None, walk: false, exterior: None,
        world: None, check_textures: false,
        road_crossing: false, road_play: false, road_bench: false, road_trip: false, road_trip_views: false, static_bench: false,
        whiterun_play: false, whiterun_check: false, whiterun_view: false, whiterun_bench: false,
        region: None, size: None,
        body: false, magic: false, cast: false, player: false, sound: false, fight: false, live_shot: false, gait: false, frames: None,
    };
    let num = |i: usize| -> f32 { v.get(i).and_then(|s| s.parse().ok()).unwrap_or(0.0) };
    let mut i = 0;
    while i < v.len() {
        match v[i].as_str() {
            "--load" => { a.load = Some(v.get(i + 1).filter(|s| !s.starts_with("--")).unwrap_or_else(|| { eprintln!("--load requires a save file"); std::process::exit(2) }).into()); i += 1; }
            "--npc-day" => a.trip = Some(interior_trip::Phase::Resident),
            "--clock" => a.show_clock = true,
            "--start-hour" => {
                a.start_hour = v.get(i+1).and_then(|s| s.parse().ok()).filter(|&h| h < 24)
                    .unwrap_or_else(|| { eprintln!("--start-hour requires an integer from 0 to 23"); std::process::exit(2) });
                i += 1;
            }
            "--whiterun-trip" => a.trip = Some(interior_trip::Phase::CityParent),
            "--whiterun-trip-enter" => a.trip = Some(interior_trip::Phase::CityEnter),
            "--whiterun-trip-return" => a.trip = Some(interior_trip::Phase::CityReturn),
            "--interior-lights" => a.interior_lights = true,
            "--interior-trip" => a.trip = Some(interior_trip::Phase::Parent),
            "--interior-trip-write" => a.trip = Some(interior_trip::Phase::Write),
            "--interior-trip-read" => a.trip = Some(interior_trip::Phase::Read),
            "--interior-trip-resume" => a.trip = Some(interior_trip::Phase::Resume),
            "--data" => { a.data = v.get(i + 1).cloned(); i += 1; }
            "--cell" => { a.cell = (num(i + 1) as i32, num(i + 2) as i32); i += 2; }
            "--radius" => { a.radius = num(i + 1) as i32; i += 1; }
            "--spawn" => { a.spawn = Some((num(i + 1), num(i + 2))); i += 2; }
            "--shot" => { a.shot = v.get(i + 1).cloned(); i += 1; }
            "--top" => a.top = true,
            "--cam" => { a.cam = Some([num(i + 1), num(i + 2), num(i + 3), num(i + 4), num(i + 5)]); i += 5; }
            "--world" => {
                use kiln_formats::exterior::Source;
                a.world = match v.get(i + 1).map(String::as_str) {
                    Some("morrowind") => Some(Source::Morrowind),
                    Some("oblivion") => Some(Source::Oblivion),
                    Some("skyrim") => None,
                    _ => { eprintln!("--world requires skyrim, morrowind or oblivion"); std::process::exit(2); }
                };
                i += 1;
            }
            "--check-textures" => a.check_textures = true,
            "--walk" => a.walk = true,
            "--seyda-neen-walk" => a.exterior = Some(kiln_formats::exterior::Source::Morrowind),
            "--imperial-sewer-walk" => a.exterior = Some(kiln_formats::exterior::Source::Oblivion),
            "--road-crossing" => a.road_crossing = true,
            "--road-play" => a.road_play = true,
            "--whiterun-play" => a.whiterun_play = true,
            "--whiterun-check" => a.whiterun_check = true,
            "--whiterun-view" => a.whiterun_view = true,
            "--whiterun-bench" => { a.whiterun_bench = true; a.road_bench = true; }
            "--road-bench" => a.road_bench = true,
            "--road-trip-bench" => { a.road_bench = true; a.road_trip = true; }
            "--road-trip-views" => a.road_trip_views = true,
            "--road-bench-static" => { a.road_bench = true; a.static_bench = true; }
            "--skyrim-audit" => a.region = Some(RegionCommand::Audit(None)),
            "--skyrim-views" => a.region = Some(RegionCommand::Views(None)),
            "--skyrim-routes" => a.region = Some(RegionCommand::Routes(None)),
            "--region-check" | "--region-view" | "--region-route" | "--region-play" |
            "--region-bench" | "--region-bench-static" => {
                let coord = |j| v.get(j).and_then(|s: &String| s.parse::<i32>().ok());
                let (Some(x), Some(y)) = (coord(i + 1), coord(i + 2)) else {
                    eprintln!("{} requires two signed integer region coordinates", v[i]);
                    std::process::exit(2);
                };
                a.region = Some(match v[i].as_str() {
                    "--region-view" => RegionCommand::Views(Some((x, y))),
                    "--region-route" => RegionCommand::Routes(Some((x, y))),
                    "--region-play" => RegionCommand::Play((x, y)),
                    "--region-bench" | "--region-bench-static" => {
                        a.road_bench = true;
                        a.static_bench = v[i] == "--region-bench-static";
                        RegionCommand::Bench((x, y))
                    }
                    _ => RegionCommand::Audit(Some((x, y))),
                });
                i += 2;
            }
            "--size" => {
                let dim = |j| v.get(j).and_then(|s: &String| s.parse::<u32>().ok()).filter(|&n| n > 0 && n <= 8192).expect("--size requires width and height in 1..8192");
                a.size = Some((dim(i+1), dim(i+2))); i += 2;
            }
            "--body" => a.body = true,
            "--magic" => a.magic = true,
            "--cast" => a.cast = true,
            "--player" => a.player = true,
            "--sound" => a.sound = true,
            "--fight" => { a.fight = true; a.body = true; }
            "--gait" => { a.gait = true; a.body = true; }
            "--live-shot" => a.live_shot = true,
            "--frames" => { a.frames = Some(num(i + 1) as u32); i += 1; }
            other => eprintln!("kiln: unknown argument {other}"),
        }
        i += 1;
    }
    if let Some(source) = a.world {
        if a.load.is_some() || a.trip.is_some() || a.region.is_some() || a.road_bench || a.road_play ||
            a.road_crossing || a.whiterun_play || a.whiterun_view || a.whiterun_check || a.road_trip_views ||
            a.walk || a.body || a.player || a.magic || a.cast || a.sound || a.exterior.is_some() {
            eprintln!("Choose either a playable province or a separate scripted trip or Skyrim save.");
            std::process::exit(2);
        }
        if !v.iter().any(|s| s == "--cell") { a.cell = province::start_cell(source); }
        if a.shot.is_some() { a.frames.get_or_insert(2); a.live_shot = true; }
    } else if a.check_textures {
        eprintln!("--check-textures requires --world morrowind or oblivion");
        std::process::exit(2);
    } else if a.trip == Some(interior_trip::Phase::CityEnter) { a.cell = whiterun_trip::START_CELL; a.radius = 1; }
    // Cold city restore uses the player's ordinary --load radius.
    else if a.trip.is_some_and(|p| p != interior_trip::Phase::CityReturn) { a.cell = (5, -11); a.radius = 1; }
    else if a.whiterun_play { a.cell = whiterun::START_CELL; a.radius = 1; }
    else if a.whiterun_bench { a.cell = (6, -3); a.radius = 1; }
    else if a.road_trip { a.cell = (5, -11); a.radius = 3; }
    else if a.road_play || a.road_bench { a.cell = (6,-9); a.radius = 1; }
    else if v.iter().any(|s| s == "--cell") && !v.iter().any(|s| s == "--spawn") {
        let unit = 4096.0 * kiln_formats::UNIT_M;
        a.spawn = Some(((a.cell.0 as f32 + 0.5) * unit, -(a.cell.1 as f32 + 0.5) * unit));
    }
    a
}
