//! Resolve the playable doors once against the installed records. The XTEL on the door being
//! used owns the destination transform, in the other place's coordinate frame.
mod play;
mod avatar;
pub(crate) use avatar::{third_person_camera, IndoorAvatar};
pub(crate) use play::restored_body;

use crate::save::{Place, Save};
use crate::world::{self, ActivationMeshes, WorldData, WorldFiles};
use glam::Vec3;
use kiln_formats::esm::{self, Reference};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::sync::Arc;

pub(super) type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub(super) const REACH: f32 = 2.0;

pub(super) fn start_error(action: &str, error: impl std::fmt::Display) -> ! {
    eprintln!("kiln: could not {action}: {error}");
    std::process::exit(1)
}

struct Target {
    reference: Reference,
    destination: Option<Place>,
}

pub(super) struct Visits {
    pub(super) tamriel: Arc<WorldFiles>,
    city: Arc<WorldFiles>,
    objects: BTreeMap<Place, Vec<Target>>,
    names: HashMap<u32, String>,
    /// What the install calls each place a door leads to, for the prompt.
    place_names: BTreeMap<Place, String>,
    pub save: Save,
    pub meshes: ActivationMeshes,
    inventory_cursor: usize,
}

impl Visits {
    pub fn open(files: &Arc<WorldFiles>, mut save: Save) -> Result<Self> {
        let ix = files.index();
        let names = files.item_names()?;
        let exterior = Place::world(files.world_id());
        let mut objects = BTreeMap::from([(exterior, Vec::new())]);
        for edid in ["RiverwoodRiverwoodTrader", "RiverwoodSleepingGiantInn"] {
            let &cell = ix.interior_by_edid().get(edid).ok_or_else(|| format!("missing {edid}"))?;
            let inside = Place::interior(cell);
            let mut contents = Vec::new();
            for r in ix.placements(cell)?.into_iter().filter(|r| files.visible(r)) {
                if let Some(link) = r.teleport {
                    // An interior door can also open into another interior. Only a reciprocal
                    // reference in Tamriel establishes an exterior destination.
                    if let Some(other) = reciprocal(files, r.form, link)? {
                        objects.get_mut(&exterior).unwrap().push(Target { reference: other, destination: Some(inside) });
                        contents.push(Target { reference: r, destination: Some(exterior) });
                    }
                } else if names.contains_key(&r.base) {
                    contents.push(Target { reference: r, destination: None });
                }
            }
            if !contents.iter().any(|t| t.destination == Some(exterior)) {
                return Err(format!("{edid} has no linked Tamriel door").into());
            }
            objects.insert(inside, contents);
        }
        let city = files.child_world("WhiterunWorld")?;
        let city_place = Place::world(city.world_id());
        let parent_doors: HashMap<_, _> = files.persistent_doors().map(|r| (r.form, r)).collect();
        let mut gates = Vec::new();
        for door in city.persistent_doors() {
            let Some(&other) = door.teleport.and_then(|link| parent_doors.get(&link.door)) else { continue };
            if other.teleport.is_some_and(|back| back.door == door.form) {
                objects.get_mut(&exterior).unwrap().push(Target { reference: other.clone(), destination: Some(city_place) });
                gates.push(Target { reference: door.clone(), destination: Some(exterior) });
            }
        }
        if gates.is_empty() { return Err("WhiterunWorld has no reciprocal Tamriel gate".into()); }
        objects.insert(city_place, gates);
        Self::reconcile(&objects, &mut save)?;
        // A place's name is its record's FULL, through the string tables of the plugin that
        // supplied it. A door whose place has none still opens; its prompt says "Door".
        let strings = esm::strings::Strings::load(ix, files.assets(), "english")
            .map_err(|e| eprintln!("kiln: door prompts have no place names: {e}")).ok();
        let place_names = objects.keys().filter_map(|&place| {
            let rec = ix.get(place.global)?;
            let data = ix.data(rec).ok()?;
            let full = esm::subrecords(&data).into_iter().find(|(tag, _)| tag == b"FULL")?.1;
            let text = strings.as_ref()?.text(rec, esm::strings::Table::Strings, full).ok()??;
            Some((place, text.utf8_or_windows1252().into_owned())).filter(|(_, name)| !name.is_empty())
        }).collect();
        let mut visits = Self { tamriel: files.clone(), city, objects, names, place_names, save, meshes: Default::default(), inventory_cursor: 0 };
        visits.meshes = visits.targets(visits.files_for(visits.save.place), &visits.save)?;
        Ok(visits)
    }

    /// Reciprocal XTEL arrival markers, each in its own coordinate frame.
    pub fn passage(&self, outside: Place, inside: Place) -> Result<(&Reference, &Reference)> {
        for t in &self.objects[&outside] {
            if t.destination != Some(inside) { continue; }
            let entry = t.reference.teleport.ok_or("missing entry XTEL")?;
            let back = self.objects[&inside].iter().find(|r| r.reference.form == entry.door)
                .ok_or("missing linked exit XTEL")?;
            if back.reference.teleport.is_some_and(|link| link.door == t.reference.form) {
                return Ok((&t.reference, &back.reference));
            }
        }
        Err(format!("no reciprocal passage from {outside:?} to {inside:?}").into())
    }

    pub fn files_for(&self, place: Place) -> &Arc<WorldFiles> {
        if place == Place::world(self.city.world_id()) { &self.city } else { &self.tamriel }
    }

    pub fn unopposed(&self, place: Place) -> bool {
        place != Place::world(self.tamriel.world_id())
    }

    /// Browse the carried stacks in the same brief HUD line as pickup feedback.
    pub fn inventory_line(&mut self) -> String {
        let mut stacks = BTreeMap::new();
        for item in self.save.inventory.values() {
            let name = &self.names[&item.base];
            *stacks.entry((name, item.base)).or_insert(0u64) += u64::from(item.count);
        }
        let count = stacks.len();
        if count == 0 { return "Inventory is empty".into(); }
        let index = self.inventory_cursor % count;
        let ((name, _), quantity) = stacks.into_iter().nth(index).unwrap();
        self.inventory_cursor = (index + 1) % count;
        format!("Inventory {}/{}   {name} ×{quantity}", index + 1, count)
    }

    fn reconcile(objects: &BTreeMap<Place, Vec<Target>>, save: &mut Save) -> Result<()> {
        if !objects.contains_key(&save.place) { return Err("unknown saved place".into()); }
        save.inventory.retain(|id, item| {
            let valid = objects.get(&id.place).is_some_and(|targets| targets.iter().any(|t|
                t.destination.is_none() && crate::actors::placed(t.reference.form) == id.global &&
                t.reference.base == item.base && t.reference.count == item.count));
            if !valid { eprintln!("kiln: skipped saved item {:?}: placement, base or count no longer matches the install", id.global); }
            valid
        });
        Ok(())
    }

    pub fn targets(&self, files: &WorldFiles, save: &Save) -> Result<ActivationMeshes> {
        let refs: Vec<_> = self.objects.get(&save.place).ok_or("unsupported place")?.iter()
            .filter(|t| !save.is_taken(&save.place.reference(t.reference.form)))
            .map(|t| t.reference.clone()).collect();
        files.activation_meshes(&refs)
    }

    /// What E does to `form` and what it is called, as the prompt shows it before you press.
    pub fn prompt(&self, form: u32) -> Option<(&'static str, String)> {
        let target = self.objects.get(&self.save.place)?.iter().find(|t| t.reference.form == form)?;
        Some(match target.destination {
            Some(place) => ("Open", self.place_names.get(&place).cloned().unwrap_or_else(|| "Door".into())),
            None => {
                let (name, count) = (self.names.get(&target.reference.base)?, target.reference.count);
                ("Take", if count == 1 { name.clone() } else { format!("{name} ({count})") })
            }
        })
    }

    pub fn use_target(&self, form: u32, feet: Vec3, yaw: f32) -> Result<(Save, Option<String>)> {
        let target = self.objects[&self.save.place].iter().find(|t| t.reference.form == form)
            .ok_or("selected reference is missing")?;
        let r = &target.reference;
        let mut next = self.save.clone();
        if let Some(place) = target.destination {
            let marker = r.teleport.ok_or("door has no XTEL")?;
            next.place = place;
            next.position = world::game_to_render().transform_point3(marker.pos.into()).into();
            next.yaw = -marker.rot[2]; // TES clockwise from north; the camera rotates counterclockwise.
            Ok((next, None))
        } else {
            if !next.take(next.place.reference(form), r.base, r.count) { return Err("item already taken".into()); }
            next.position = feet.into();
            next.yaw = yaw;
            let name = &self.names[&r.base];
            let line = if r.count == 1 { format!("Taken: {name}") } else { format!("Taken: {name} ({})", r.count) };
            Ok((next, Some(line)))
        }
    }
}

#[cfg(test)]
mod save_tests {
    use super::*;
    use crate::test_install::{field, group, record, Profile};

    #[test]
    fn changed_placement_is_skipped_and_the_other_saved_stack_survives() {
        let p = Profile::new();
        let place = Place::interior(0x800);
        let placed = |id, base: u32| record(b"REFR", 0, id, &field(b"NAME", &base.to_le_bytes()));
        let children = |records: &[u8]| group(place.global, esm::G_CELL_CHILDREN, records);
        let original = [placed(0x801, 0x901), placed(0x802, 0x902)].concat();
        p.plugin("Skyrim.esm", 1, &[], &children(&original));
        let mut save = Save::new(place, [1., 2., 3.], 0.5);
        let order = p.order("");
        let ix = esm::MergedIndex::build(&order).unwrap();
        for r in ix.placements(place.global).unwrap() { save.take(place.reference(r.form), r.base, r.count); }
        assert_eq!(save.inventory.len(), 2);
        let path = save.write_trip_in(&p.0.join("saves"), &order).unwrap();
        p.plugin("Replacement.esp", 0, &["Skyrim.esm"], &children(&placed(0x801, 0x903)));
        let active = p.order("*Replacement.esp");
        let mut restored = Save::read(&path, &active).unwrap();
        let ix = esm::MergedIndex::build(&active).unwrap();
        let targets = ix.placements(place.global).unwrap().into_iter()
            .map(|reference| Target { reference, destination: None }).collect();
        Visits::reconcile(&BTreeMap::from([(place, targets)]), &mut restored).unwrap();
        save.inventory.remove(&place.reference(0x801));
        assert_eq!(restored, save);
    }
}

fn reciprocal(files: &WorldFiles, source: u32, link: esm::interior::Teleport) -> Result<Option<Reference>> {
    let at = world::game_to_render().transform_point3(link.pos.into());
    Ok(files.references_at(world::terrain_cell(at.x, at.z), 1)?.into_iter()
        .find(|r| r.form == link.door && files.visible(r) && r.teleport.is_some_and(|back| back.door == source)))
}

pub(super) fn scene(files: &WorldFiles, save: &Save, radius: i32, streaming: bool) -> Result<WorldData> {
    if save.place.is_interior() {
        let taken: HashSet<_> = save.inventory.keys().filter(|id| id.place == save.place).filter_map(|id| match id.global.as_placed() {
            Some((crate::actors::SKYRIM, form)) => Some(form), _ => None,
        }).collect();
        let world = files.load_interior(save.place.global, &taken)?;
        if world.placed.iter().any(|r| taken.contains(&r.form)) { return Err("taken reference still in interior geometry".into()); }
        Ok(world)
    } else {
        if save.place != Place::world(files.world_id()) { return Err("unsupported saved worldspace".into()); }
        let [x, _, z] = save.position;
        let cell = world::terrain_cell(x, z);
        // Check membership before doing arithmetic on arbitrary coordinates supplied by a save.
        if !files.has_land(cell) { return Err("saved position outside playable worldspace LAND".into()); }
        if streaming { files.load_start(cell.0, cell.1, radius) }
        else { files.load_static(cell.0, cell.1, radius) }
    }
}
