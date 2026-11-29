//! Reads Skyrim's HUD movie and its fonts from the install and checks the parts Kiln's HUD is
//! built from: swf_probe <Skyrim SE Data directory>. Read-only. Fails on a part that is missing
//! or of the wrong kind, and prints what the reader did not interpret.
use kiln_formats::bsa::Archives;
use kiln_formats::loadorder::LoadOrder;
use kiln_formats::swf::{self, Character, Fill, Movie};
use std::collections::BTreeMap;
use std::error::Error;
use std::path::PathBuf;

fn census(name: &str, movie: &Movie) {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut solid, mut gradient, mut bitmap, mut outlined) = (0, 0, 0, 0);
    for c in movie.characters.values() {
        *kinds.entry(match c {
            Character::Shape(_) => "shapes", Character::Sprite(_) => "sprites", Character::Bitmap(_) => "bitmaps",
            Character::Font(_) => "fonts", Character::Text(_) => "text fields", Character::Import(_) => "imports",
        }).or_default() += 1;
        if let Character::Shape(s) = c {
            outlined += s.outlined_edges;
            for r in &s.regions {
                match r.fill { Fill::Solid(_) => solid += 1, Fill::Gradient { .. } => gradient += 1, Fill::Bitmap { .. } => bitmap += 1 }
            }
        }
    }
    println!("{name}: stage {}x{}, {kinds:?}", movie.stage[0], movie.stage[1]);
    println!("  fills: {solid} solid, {gradient} gradient, {bitmap} bitmap; {outlined} outlined edges not drawn");
    println!("  tags not interpreted (code: count): {:?}", movie.skipped);
}

fn main() -> Result<(), Box<dyn Error>> {
    let data = PathBuf::from(std::env::args_os().nth(1).ok_or("usage: swf_probe <Skyrim SE Data directory>")?);
    let assets = Archives::from_load_order(&LoadOrder::open(&data)?)?;
    let open = |path: &str| -> Result<Movie, Box<dyn Error>> {
        let bytes = assets.read(path)?.ok_or_else(|| format!("{path} is in no archive or loose folder"))?;
        Ok(swf::read(&bytes).map_err(|e| format!("{path}: {e}"))?)
    };
    let hud = open(r"interface\hudmenu.swf")?;
    census("hudmenu.swf", &hud);
    let mut failed = false;
    // Each part Kiln draws, and whether it is a sprite the movie places by that name.
    for part in ["Compass", "CompassFrame", "CompassMask_mc", "DirectionRect", "Health", "HealthMeter_mc", "Magica",
        "MagickaMeter_mc", "Stamina", "StaminaMeter_mc", "EnemyHealth_mc", "BracketsInstance", "Crosshair"] {
        match hud.named(part) {
            Some(p) if hud.sprite(p.id).is_some() => println!("PASS {part}: sprite {} with {} frames", p.id, hud.sprite(p.id).unwrap().len()),
            Some(p) => { failed = true; println!("FAIL {part}: character {} is not a sprite", p.id); }
            None => { failed = true; println!("FAIL {part}: nothing in the movie has that name"); }
        }
    }
    for field in ["RolloverNameInstance", "ActivateButton_tf"] {
        match hud.named(field).and_then(|p| hud.characters.get(&p.id)) {
            Some(Character::Text(t)) => println!("PASS {field}: text {} px, colour {:?}, font {:?}", t.height, t.colour, t.font.and_then(|f| hud.characters.get(&f))),
            _ => { failed = true; println!("FAIL {field}: no text field of that name"); }
        }
    }
    let fonts = open(r"interface\fonts_en.swf")?;
    census("fonts_en.swf", &fonts);
    // fontconfig.txt maps the HUD's $EverywhereMediumFont to this face.
    match fonts.font("Futura Condensed", false) {
        Some(f) => {
            let have = |c: char| f.glyph(c).is_some_and(|g| !g.edges.is_empty() && g.advance > 0.0);
            let missing: Vec<char> = ('A'..='Z').chain('a'..='z').chain('0'..='9').filter(|&c| !have(c)).collect();
            if missing.is_empty() && f.ascent > 0.0 {
                println!("PASS Futura Condensed: {} glyphs, ascent {:.3} em, descent {:.3} em, every letter and digit has an outline and an advance", f.glyphs.len(), f.ascent, f.descent);
            } else { failed = true; println!("FAIL Futura Condensed lacks {missing:?} or its layout"); }
        }
        None => { failed = true; println!("FAIL fonts_en.swf has no Futura Condensed"); }
    }
    if failed { return Err("the HUD movie is not as Kiln expects".into()); }
    Ok(())
}
