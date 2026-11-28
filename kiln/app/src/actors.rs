//! How the game names a character, or any other reference, across sessions and saves.
//!
//! In a session a reference is a `RefId`: for one the records place, the session FormID
//! the load order gives it, which is what the merged index and the rest of the game
//! already use. On disk it is three fields, the same identity `save.rs` writes for places
//! and items: the source game, the plugin that owns the reference and its local number.
//! A reference made while playing is written as Kiln's own, by its serial. The actor
//! store, and the rows a save keeps for an actor, arrive with the actors lane.

use kiln_core::refs::{Made, RefId};
use kiln_formats::loadorder::{FormId, LoadOrder};
use std::io;

/// The numbering of the Skyrim SE load order's session FormIDs.
pub const SKYRIM: u8 = 0;
/// Skyrim reserves reference 000014 for the player, and its scripts and quests name them by it.
/// No record places it (the installed order has none; their base, NPC_ 000007, is a record),
/// so a walk over placed actors never meets the player: the game adds them itself.
pub const PLAYER: RefId = RefId::placed(SKYRIM, 0x14);

// The yard bandit gets a record identity when actors are placed from records.
// Until then, Kiln's encounter space sorts after Skyrim and has no save owner.
pub(crate) const ENCOUNTER: u8 = 1;
pub(crate) const BANDIT: RefId = RefId::placed(ENCOUNTER, 1);

pub const SKYRIM_SOURCE: &str = "SkyrimSE";
const MADE_SOURCE: &str = "Kiln";
const MADE_OWNER: &str = "made";

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub const fn placed(global: u32) -> RefId { RefId::placed(SKYRIM, global) }

#[derive(Clone, Copy)]
pub struct PluginForm<'a> {
    pub owner: &'a str,
    pub local: u32,
}

impl std::fmt::Display for PluginForm<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}\t{:06x}", self.owner, self.local)
    }
}

pub enum SavedRef<'a> { Skyrim(PluginForm<'a>), Made(u64) }

impl<'a> SavedRef<'a> {
    // V1 and V2 rows can carry only Skyrim references.
    pub fn skyrim(self) -> io::Result<PluginForm<'a>> {
        match self {
            Self::Skyrim(form) => Ok(form),
            Self::Made(serial) => Err(invalid(format!("made reference {serial:x} has no plugin owner"))),
        }
    }
}

impl std::fmt::Display for SavedRef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Skyrim(form) => write!(f, "{SKYRIM_SOURCE}\t{form}"),
            Self::Made(serial) => write!(f, "{MADE_SOURCE}\t{MADE_OWNER}\t{serial:x}"),
        }
    }
}

pub fn saved_form(order: &LoadOrder, global: u32) -> io::Result<PluginForm<'_>> {
    let form = order.identity(global).ok_or_else(|| invalid(format!("no plugin owns form {global:08x}")))?;
    let owner = order.plugins().iter().map(|p| &p.header.name).find(|name| name.to_lowercase() == form.plugin())
        .ok_or_else(|| invalid(format!("no active plugin is named {}", form.plugin())))?;
    Ok(PluginForm { owner, local: form.local })
}

pub fn saved(order: &LoadOrder, id: RefId) -> io::Result<SavedRef<'_>> {
    if let Some(serial) = id.serial() { return Ok(SavedRef::Made(serial)); }
    match id.as_placed() {
        Some((SKYRIM, global)) => Ok(SavedRef::Skyrim(saved_form(order, global)?)),
        _ => Err(invalid(format!("{id:?} is not in a numbering a save can write"))),
    }
}

pub fn restored_form(order: &LoadOrder, owner: &str, number: &str) -> io::Result<u32> {
    let local = u32::from_str_radix(number, 16).map_err(|_| invalid(format!("invalid local form ID {owner} {number}")))?;
    let form = FormId::new(owner, local);
    let global = form.global(order).map_err(|e| {
        if order.plugins().iter().any(|p| p.header.name.to_lowercase() == form.plugin()) {
            invalid(e.to_string())
        } else {
            io::Error::new(io::ErrorKind::NotFound, format!("inactive plugin {owner}"))
        }
    })?;
    if global == 0 { return Err(invalid(format!("null saved form {owner} {number}"))); }
    Ok(global)
}

/// The session id for a saved reference. An error names what no longer resolves, so the
/// caller can drop that one row and say why instead of refusing the save.
pub fn restored(order: &LoadOrder, made: &Made, source: &str, owner: &str, number: &str) -> io::Result<RefId> {
    match source {
        MADE_SOURCE if owner == MADE_OWNER => {
            let serial = u64::from_str_radix(number, 16).map_err(|_| invalid(format!("invalid serial {number}")))?;
            made.restore(serial).ok_or_else(|| invalid(format!("serial {serial:x} was never handed out in this save")))
        }
        SKYRIM_SOURCE => restored_form(order, owner, number).map(placed),
        _ => Err(invalid(format!("unknown reference source {source} {owner}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_install::Profile;

    fn profile() -> Profile {
        let p = Profile::new();
        p.plugin("Skyrim.esm", 1, &[], &[]);
        p
    }

    fn back(order: &LoadOrder, made: &Made, fields: &str) -> io::Result<RefId> {
        let f: Vec<_> = fields.split('\t').collect();
        assert_eq!(f.len(), 3, "{fields}");
        restored(order, made, f[0], f[1], f[2])
    }

    #[test]
    fn the_player_and_embry_are_written_the_way_saves_already_name_them() {
        let order = profile().order("");
        let none = Made::default();
        assert_eq!(saved(&order, PLAYER).unwrap().to_string(), "SkyrimSE\tSkyrim.esm\t000014");
        // The actor of a version 1 `resident` row: its plugin and local number, read under the only source there was.
        let embry = restored(&order, &none, "SkyrimSE", "Skyrim.esm", "03550c").unwrap();
        assert_eq!(embry, RefId::placed(SKYRIM, 0x3550c));
        assert_eq!(saved(&order, embry).unwrap().to_string(), "SkyrimSE\tSkyrim.esm\t03550c");
    }

    #[test]
    fn a_placed_reference_follows_its_owner_through_a_reordered_load_order() {
        let p = profile();
        for name in ["Room.esp", "Earlier.esp", "Item.esl", "Earlier.esl"] {
            p.plugin(name, 0, &["Skyrim.esm"], &[]);
        }
        let (before, after) = (p.order("*Room.esp\n*Item.esl"), p.order("*Earlier.esp\n*Room.esp\n*Earlier.esl\n*Item.esl"));
        let none = Made::default();
        for (plugin, local) in [("Room.esp", 0x900), ("Item.esl", 0x801)] {
            let id = |order: &LoadOrder| RefId::placed(SKYRIM, FormId::new(plugin, local).global(order).unwrap());
            let text = saved(&before, id(&before)).unwrap().to_string();
            assert!(text.contains(plugin), "{text}");
            assert_ne!(id(&before), id(&after));
            assert_eq!(back(&after, &none, &text).unwrap(), id(&after));
            assert_eq!(back(&after, &none, &text.replace(plugin, &plugin.to_uppercase())).unwrap(), id(&after));
        }
        // A row whose plugin is gone names the plugin, and nothing else is disturbed.
        let gone = saved(&before, RefId::placed(SKYRIM, FormId::new("Item.esl", 0x801).global(&before).unwrap())).unwrap().to_string();
        let error = back(&p.order("*Room.esp"), &none, &gone).unwrap_err().to_string();
        assert!(error.to_lowercase().contains("item.esl"), "{error}");
    }

    #[test]
    fn a_made_reference_is_written_by_serial_and_only_restored_if_it_was_handed_out() {
        let order = profile().order("");
        let mut made = Made::default();
        let (first, second) = (made.make().unwrap(), made.make().unwrap());
        assert_eq!(saved(&order, second).unwrap().to_string(), "Kiln\tmade\t1");
        for id in [first, second] {
            assert_eq!(back(&order, &made, &saved(&order, id).unwrap().to_string()).unwrap(), id);
        }
        assert!(back(&order, &Made::resume(1).unwrap(), "Kiln\tmade\t1").is_err());
    }

    #[test]
    fn what_no_save_can_name_is_refused() {
        let order = profile().order("");
        let made = Made::default();
        assert!(saved(&order, RefId::placed(SKYRIM, 0)).is_err());
        assert!(saved(&order, RefId::placed(SKYRIM, 0xff00_0001)).is_err());
        assert!(saved(&order, RefId::placed(SKYRIM, 0x0100_0001)).is_err());
        assert!(PLAYER < BANDIT);
        assert!(saved(&order, BANDIT).is_err());
        assert!(saved(&order, RefId::placed(1, 0x14)).is_err());
        for fields in ["OtherGame\tSkyrim.esm\t000014", "SkyrimSE\tSkyrim.esm\t000000", "SkyrimSE\tSkyrim.esm\tzz",
            "SkyrimSE\tSkyrim.esm\t01000014", "SkyrimSE\tOther.esm\t000014", "Kiln\tmade\tzz", "Kiln\tother\t0"] {
            assert!(back(&order, &made, fields).is_err(), "{fields}");
        }
    }
}
