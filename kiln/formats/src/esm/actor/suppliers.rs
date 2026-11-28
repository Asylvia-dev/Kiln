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
}

/// Compact relationships, independent of localized text and appearance payloads.
#[derive(Debug)]
pub struct RosterIndex {
    templates: BTreeMap<u32, (Flags, Link)>,
    lists: BTreeSet<u32>,
}

impl RosterIndex {
    /// Start a scan of this merged index. Add each successfully decoded NPC winner.
    pub fn new(ix: &MergedIndex) -> Self {
        let lists = ix
            .records()
            .filter(|(_, r)| &r.header.tag == b"LVLN" && r.header.flags & REC_DELETED == 0)
            .map(|(id, _)| id)
            .collect();
        Self {
            templates: BTreeMap::new(),
            lists,
        }
    }
    pub fn add_npc(&mut self, npc: &Npc) {
        self.templates
            .insert(npc.form, (npc.template_flags, npc.template));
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
        Ok(result)
    }
}
