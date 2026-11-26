//! Resolve the Riverwood stops once against Skyrim.esm. The XTEL on the door being
//! used owns the destination transform, in the other place's coordinate frame.
mod play;
mod avatar;
pub(crate) use avatar::IndoorAvatar;
pub(crate) use play::restored_body;

use crate::save::{Place, Save};
use crate::world::{self, ActivationMeshes, WorldData, WorldFiles};
use glam::Vec3;
use kiln_formats::esm::{self, Reference};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::path::Path;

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
    objects: BTreeMap<Place, Vec<Target>>,
    names: HashMap<u32, String>,
    pub save: Save,
    pub meshes: ActivationMeshes,
    inventory_cursor: usize,
}

impl Visits {
    pub fn open(files: &WorldFiles, data: &Path, save: Save) -> Result<Self> {
        let ix = files.index();
        let names = ix.item_names(files.archives(), data, files.plugin())?;
        let exterior = Place::world(files.world_id());
        let mut objects = BTreeMap::from([(exterior, Vec::new())]);
        for edid in ["RiverwoodRiverwoodTrader", "RiverwoodSleepingGiantInn"] {
            let &cell = ix.interior_by_edid.get(edid).ok_or_else(|| format!("missing {edid}"))?;
            let inside = Place::interior(cell);
            let group = ix.interiors[&cell].children.ok_or_else(|| format!("no references in {edid}"))?;
            let mut contents = Vec::new();
            for r in esm::Index::references(files.plugin(), group)?.into_iter().filter(|r| files.visible(r)) {
                if let Some(link) = r.teleport {
                    // An interior door can also open into another interior. Only a reciprocal
                    // reference in Tamriel establishes an exterior destination.
                    let at = world::game_to_render().transform_point3(link.pos.into());
                    let reverse = files.references_at(world::terrain_cell(at.x, at.z), 1)?.into_iter()
                        .find(|other| other.form == link.door && files.visible(other) &&
                              other.teleport.is_some_and(|back| back.door == r.form));
                    if let Some(other) = reverse {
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
        let mut visits = Self { objects, names, save, meshes: Default::default(), inventory_cursor: 0 };
        visits.validate(&visits.save)?;
        visits.meshes = visits.targets(files, &visits.save)?;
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
        Err(format!("no reciprocal passage from {outside} to {inside}").into())
    }

    /// Browse the carried stacks in the same brief HUD line as pickup feedback.
    pub fn inventory_line(&mut self) -> String {
        let mut stacks = BTreeMap::new();
        for item in self.save.inventory.values() {
            let name = &self.names[&item.base.local];
            *stacks.entry((name, item.base.local)).or_insert(0u64) += u64::from(item.count);
        }
        let count = stacks.len();
        if count == 0 { return "Inventory is empty".into(); }
        let index = self.inventory_cursor % count;
        let ((name, _), quantity) = stacks.into_iter().nth(index).unwrap();
        self.inventory_cursor = (index + 1) % count;
        format!("Inventory {}/{}   {name} ×{quantity}", index + 1, count)
    }

    pub fn validate(&self, save: &Save) -> Result<()> {
        if !self.objects.contains_key(&save.place) { return Err("unknown saved place".into()); }
        for (id, item) in &save.inventory {
            let valid = self.objects.get(&id.place).is_some_and(|targets| targets.iter().any(|t|
                t.destination.is_none() && t.reference.form == id.local() &&
                t.reference.base == item.base.local && t.reference.count == item.count));
            if !valid { return Err(format!("saved placement {:06X} no longer matches the install", id.local()).into()); }
        }
        Ok(())
    }

    pub fn targets(&self, files: &WorldFiles, save: &Save) -> Result<ActivationMeshes> {
        let refs: Vec<_> = self.objects.get(&save.place).ok_or("unsupported place")?.iter()
            .filter(|t| !save.is_taken(&save.place.reference(t.reference.form)))
            .map(|t| t.reference.clone()).collect();
        files.activation_meshes(&refs)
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

pub(super) fn scene(files: &WorldFiles, save: &Save, radius: i32, streaming: bool) -> Result<WorldData> {
    if save.place.is_interior() {
        let taken: HashSet<_> = save.inventory.keys().filter(|id| id.place == save.place).map(|id| id.local()).collect();
        let world = files.load_interior(save.place.local(), &taken)?;
        if world.placed.iter().any(|r| taken.contains(&r.form)) { return Err("taken reference still in interior geometry".into()); }
        Ok(world)
    } else {
        if save.place != Place::world(files.world_id()) { return Err("unsupported saved worldspace".into()); }
        let [x, _, z] = save.position;
        let cell = world::terrain_cell(x, z);
        // Check membership before doing arithmetic on arbitrary coordinates supplied by a save.
        if !files.index().cells.contains_key(&(files.world_id(), cell.0, cell.1)) { return Err("saved position outside Tamriel".into()); }
        if streaming { files.load_start(cell.0, cell.1, radius) }
        else { files.load_static(cell.0, cell.1, radius) }
    }
}
