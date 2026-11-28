use super::{loot::TemplateFlags as Flags, *};
use std::collections::{BTreeMap, BTreeSet};

pub const CATEGORIES: &[(u16, &str)] = &[
    (Flags::TRAITS, "traits"),
    (Flags::STATS, "stats"),
    (Flags::FACTIONS, "factions"),
    (Flags::SPELL_LIST, "spell-list"),
    (Flags::AI_DATA, "ai-data"),
    (Flags::AI_PACKAGES, "ai-packages"),
    (Flags::MODEL_ANIMATION, "model-animation"),
    (Flags::BASE_DATA, "base-data"),
    (Flags::INVENTORY, "inventory"),
    (Flags::SCRIPT, "script"),
    (Flags::DEFAULT_PACKAGE_LIST, "default-package-list"),
    (Flags::ATTACK_DATA, "attack-data"),
    (Flags::KEYWORDS, "keywords"),
];

#[derive(Debug, PartialEq, Eq)]
pub struct CategoryChain {
    pub category: u16,
    /// The queried actor first, then each readable NPC from which this category inherits.
    pub actors: Vec<u32>,
    /// Continue from the spawn's shared pick for Suppliers::leveled.
    pub needs_pick: bool,
}

/// A spawn makes one pick from `leveled` and reuses that actor for *all* categories
/// marked `needs_pick`. For those categories continue at the picked actor. For the
/// others use the last NPC in their chain. Broken branches retain the nearest
/// readable NPC and an issue. Level, chance and encounter-zone policy belong to the caller.
#[derive(Debug)]
pub struct Suppliers {
    pub categories: Vec<CategoryChain>,
    pub leveled: Link,
    pub issues: Vec<String>,
    /// Unique on the queried NPC itself. None if its ACBS was unreadable or absent.
    pub recorded_unique: Option<bool>,
    /// Unique on the Base Data supplier. A pending pick, broken Base Data
    /// chain or missing ACBS leaves this unknown. The quest lookup rule when
    /// the two bits differ is unverified.
    pub base_data_unique: Option<bool>,
}

/// Compact relationships, independent of localized text and appearance payloads.
#[derive(Debug)]
pub struct RosterIndex {
    /// Live NPC_ and ACHR winners skipped by `build`, with plugin, form and read error.
    pub issues: Vec<String>,
    templates: BTreeMap<u32, (Flags, Link)>,
    lists: BTreeSet<u32>,
    unique: BTreeMap<u32, bool>,
    placements: BTreeMap<u32, Vec<u32>>,
}

impl RosterIndex {
    /// Start an audited scan. Add each decoded NPC and ACHR winner from this
    /// snapshot in any order. Use `build` to scan all winners and collect read errors.
    pub fn new(ix: &MergedIndex) -> Self {
        let lists = ix
            .records()
            .filter(|(_, r)| &r.header.tag == b"LVLN" && r.header.flags & REC_DELETED == 0)
            .map(|(id, _)| id)
            .collect();
        Self {
            issues: Vec::new(),
            templates: BTreeMap::new(),
            lists,
            unique: BTreeMap::new(),
            placements: BTreeMap::new(),
        }
    }
    /// Read the relationships directly from all live winning NPCs and placements.
    pub fn build(ix: &MergedIndex) -> R<Self> {
        let mut index = Self::new(ix);
        for (id, rec) in ix
            .records()
            .filter(|(_, r)| r.header.flags & REC_DELETED == 0)
        {
            let result = match &rec.header.tag {
                b"NPC_" => npc(ix, id).map(|row| index.add_npc(&row.value)),
                b"ACHR" => placed(ix, id).map(|row| index.add_placement(&row.value)),
                _ => continue,
            };
            if let Err(error) = result {
                index.issues.push(format!(
                    "{} {} {id:08X} at {}: {error}",
                    ix.order().plugins()[rec.contributor].header.name,
                    latin1(&rec.header.tag),
                    rec.header.offset
                ));
            }
        }
        index.issues.sort_unstable();
        Ok(index)
    }
    pub fn add_npc(&mut self, npc: &Npc) {
        self.templates
            .insert(npc.form, (npc.template_flags, npc.template));
        if npc.configuration.is_some() {
            self.unique.insert(npc.form, npc.is_unique());
        } else {
            self.unique.remove(&npc.form);
        }
    }
    pub fn add_placement(&mut self, actor: &PlacedActor) {
        if let Some(base) = actor.base {
            let placed = self.placements.entry(base).or_default();
            if let Err(i) = placed.binary_search(&actor.form) {
                placed.insert(i, actor.form);
            }
        }
    }
    /// Every live placement of the queried base, including bases whose own and
    /// inherited unique bits disagree. Use this base's refs for either interpretation.
    pub fn placements(&self, base: u32) -> &[u32] {
        self.placements.get(&base).map_or(&[], Vec::as_slice)
    }
    /// Placement index keyed by the queried base's own unique bit. See
    /// [`Suppliers::base_data_unique`] for the other interpretation.
    pub fn unique(&self, base: u32) -> Option<&[u32]> {
        (self.unique.get(&base) == Some(&true)).then(|| self.placements(base))
    }
    pub fn unique_placements(&self) -> impl Iterator<Item = (u32, &[u32])> {
        self.unique
            .iter()
            .filter(|(_, unique)| **unique)
            .map(|(&base, _)| (base, self.placements(base)))
    }
    pub fn suppliers(&self, id: u32) -> R<Suppliers> {
        if !self.templates.contains_key(&id) {
            return Err(EsmError(format!("no decoded NPC_ {id:08X}")));
        }
        let mut result = Suppliers {
            categories: CATEGORIES
                .iter()
                .map(|&(category, _)| CategoryChain {
                    category,
                    actors: vec![id],
                    needs_pick: false,
                })
                .collect(),
            leveled: None,
            issues: Vec::new(),
            recorded_unique: self.unique.get(&id).copied(),
            base_data_unique: None,
        };
        let mut seen = BTreeSet::from([id]);
        let mut current = id;
        let mut active = CATEGORIES.iter().fold(0, |bits, (flag, _)| bits | flag);
        loop {
            let (flags, next) = self.templates[&current];
            active &= flags.0;
            if active == 0 {
                break;
            }
            let Some(next) = next else {
                result.issues.push(format!(
                    "{current:08X} inherits {active:#06x} without a template"
                ));
                break;
            };
            let list = self.lists.contains(&next);
            if !list && !self.templates.contains_key(&next) {
                result.issues.push(format!(
                    "{current:08X} inherits {active:#06x} from unavailable {next:08X}"
                ));
                break;
            }
            if !seen.insert(next) {
                result.issues.push(format!(
                    "template cycle {current:08X} -> {next:08X} for {active:#06x}"
                ));
                break;
            }
            for chain in result
                .categories
                .iter_mut()
                .filter(|c| c.category & active != 0)
            {
                if list {
                    chain.needs_pick = true;
                } else {
                    chain.actors.push(next);
                }
            }
            if list {
                result.leveled = Some(next);
                break;
            }
            current = next;
        }
        result.base_data_unique = result
            .categories
            .iter()
            .find(|c| c.category == Flags::BASE_DATA && !c.needs_pick)
            .and_then(|c| c.actors.last())
            .filter(|id| !self.templates[id].0.uses(Flags::BASE_DATA))
            .and_then(|id| self.unique.get(id).copied());
        Ok(result)
    }
}
