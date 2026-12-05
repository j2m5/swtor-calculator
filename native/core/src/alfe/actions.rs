use super::*;
use crate::{Catalog, Character, OwnedItem, Stats, INVENTORY_SIZE};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum GameAction {
    Buy {
        item: usize,
        quantity: u32,
    },
    Equip {
        id: u64,
    },
    Unequip {
        id: u64,
    },
    Install {
        parent_id: u64,
        modification_id: u64,
    },
    Extract {
        parent_id: u64,
        socket: usize,
    },
    SetBuff {
        index: usize,
        enabled: bool,
    },
    ApplyProfile {
        discipline: String,
        #[serde(default)]
        guild: Option<GuildBonus>,
        #[serde(default)]
        stim: Option<Stim>,
        #[serde(default)]
        accuracy_goal: Option<AccuracyGoal>,
    },
    Assemble {
        request: BuildRequest,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionFact {
    pub action: String,
    pub item: Option<usize>,
    pub ids: Vec<u64>,
    pub cost: u64,
    pub detail: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreparedChange {
    pub character: Character,
    pub facts: Vec<ActionFact>,
    pub cost: u64,
    pub stats: Stats,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogQuery {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub ratings: Vec<u32>,
}
pub fn search_catalog(catalog: &Catalog, query: &CatalogQuery) -> Vec<usize> {
    let text = query.text.to_lowercase();
    catalog
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            !item.is_archived()
                && (query.categories.is_empty() || query.categories.contains(&item.category))
                && (query.ratings.is_empty() || query.ratings.contains(&item.rating))
                && text.split_whitespace().all(|word| {
                    item.names().any(|name| name.to_lowercase().contains(word))
                        || item.statmodifiers.to_lowercase().contains(word)
                })
        })
        .map(|(i, _)| i)
        .collect()
}
fn owned(character: &Character, id: u64) -> Result<OwnedItem, String> {
    let items: Vec<_> = character
        .inventory
        .iter()
        .chain(character.equipment.iter())
        .flatten()
        .filter(|o| o.id == id)
        .copied()
        .collect();
    if items.len() == 1 {
        Ok(items[0])
    } else {
        Err(format!("Stale or ambiguous owned item ID {id}"))
    }
}
/// Prepare the entire order on a snapshot. Failure never publishes partial actions.
/// Persistence and authorization belong to the caller; preview uses this same method.
pub fn prepare(
    catalog: &Catalog,
    current: &Character,
    actions: &[GameAction],
) -> Result<PreparedChange, String> {
    if actions.len() > 256 {
        return Err("Too many actions in one order".into());
    }
    let mut character = current.clone();
    let mut facts = vec![];
    let mut cost = 0u64;
    for (n, action) in actions.iter().enumerate() {
        let mut fact = ActionFact {
            action: String::new(),
            item: None,
            ids: vec![],
            cost: 0,
            detail: String::new(),
        };
        match action {
            GameAction::Buy { item, quantity } => {
                if *quantity == 0 || *quantity as usize > INVENTORY_SIZE {
                    return Err("Quantity must be between 1 and inventory capacity".into());
                }
                let entry = catalog.items.get(*item).ok_or("Unknown catalog item")?;
                fact.action = "buy".into();
                fact.item = Some(*item);
                fact.detail = entry.name.clone();
                fact.cost = entry
                    .price
                    .checked_mul(*quantity as u64)
                    .ok_or("Price overflow")?;
                for _ in 0..*quantity {
                    let slot = character.buy(catalog, *item).map_err(|e| e.to_string())?;
                    fact.ids.push(character.inventory[slot].unwrap().id);
                }
            }
            GameAction::Equip { id } => {
                owned(&character, *id)?;
                let bag = character
                    .inventory
                    .iter()
                    .position(|o| o.is_some_and(|o| o.id == *id))
                    .ok_or("Owned item is not in inventory")?;
                character.equip(catalog, bag).map_err(|e| e.to_string())?;
                fact.action = "equip".into();
                fact.ids.push(*id);
            }
            GameAction::Unequip { id } => {
                owned(&character, *id)?;
                let slot = character
                    .equipment
                    .iter()
                    .position(|o| o.is_some_and(|o| o.id == *id))
                    .ok_or("Owned item is not equipped")?;
                character
                    .unequip(catalog, slot)
                    .map_err(|e| e.to_string())?;
                fact.action = "unequip".into();
                fact.ids.push(*id);
            }
            GameAction::Install {
                parent_id,
                modification_id,
            } => {
                let parent = owned(&character, *parent_id)?;
                let modification = owned(&character, *modification_id)?;
                let bag = character
                    .inventory
                    .iter()
                    .position(|o| *o == Some(modification))
                    .ok_or("Modification is not in inventory")?;
                character
                    .install_modification(catalog, parent, bag, modification)
                    .map_err(|e| e.to_string())?;
                fact.action = "install".into();
                fact.ids = vec![*parent_id, *modification_id];
                fact.item = Some(modification.item);
            }
            GameAction::Extract { parent_id, socket } => {
                let parent = owned(&character, *parent_id)?;
                let bag = character
                    .extract_modification(catalog, parent, *socket)
                    .map_err(|e| e.to_string())?;
                fact.action = "extract".into();
                fact.ids = vec![*parent_id, character.inventory[bag].unwrap().id];
            }
            GameAction::SetBuff { index, enabled } => {
                if *index >= 18 {
                    return Err("Unknown buff".into());
                }
                if *enabled {
                    let group = match index {
                        9..=11 => Some(9..=11),
                        14..=15 => Some(14..=15),
                        16..=17 => Some(16..=17),
                        _ => None,
                    };
                    if let Some(group) = group {
                        for other in group {
                            if other != *index && character.buffs.active(other) {
                                character.buffs.toggle(other).map_err(str::to_string)?;
                            }
                        }
                    }
                }
                if character.buffs.active(*index) != *enabled {
                    character.buffs.toggle(*index).map_err(str::to_string)?;
                }
                fact.action = "set_buff".into();
                fact.detail = format!("{index}={enabled}");
            }
            GameAction::ApplyProfile {
                discipline,
                guild,
                stim,
                accuracy_goal,
            } => {
                let profile = resolve_discipline(discipline)?;
                apply_profile(
                    &mut character,
                    catalog,
                    &profile,
                    *guild,
                    *stim,
                    *accuracy_goal,
                )?;
                fact.action = "apply_profile".into();
                fact.detail = profile.name;
            }
            GameAction::Assemble { request } => {
                if n != 0 {
                    return Err("Full rebuild must be the first action".into());
                }
                character = assemble(catalog, request)?;
                fact.action = "assemble".into();
                let profile = resolve_discipline(&request.discipline)?;
                let actual = character.stats(catalog);
                let goal = request.accuracy_target(&profile);
                let (accuracy, target, unit) = match goal {
                    AccuracyGoal::Rating(target) => {
                        (actual.buffed_accuracy as f64, target as f64, "rating")
                    }
                    AccuracyGoal::Percent(target) => {
                        (actual.accuracy_white_percent, target, "percent")
                    }
                };
                let alacrity = request.alacrity_target(
                    &profile,
                    request.guild.unwrap_or_else(|| build_defaults().guild),
                )?;
                let shield = request
                    .shield_goal
                    .unwrap_or(profile.stats_requirement.shield);
                fact.detail = format!("{}; Accuracy {unit}: {accuracy:.3}, target {target:.3}, deviation {:.3}; Alacrity rating: {}, target {alacrity}, deviation {}; Shield rating: {}, target {shield}, deviation {}. Profile implants: {}", profile.name,goal.deviation(&actual),actual.alacrity,(actual.alacrity-alacrity).abs(),actual.shield,(actual.shield-shield).abs(),profile.implants.join(", "));
                fact.cost = Character::default().balance - character.balance;
                fact.ids = character.equipment.iter().flatten().map(|o| o.id).collect();
            }
        }
        cost = cost.checked_add(fact.cost).ok_or("Price overflow")?;
        facts.push(fact);
    }
    let stats = character.stats(catalog);
    Ok(PreparedChange {
        character,
        facts,
        cost,
        stats,
    })
}
