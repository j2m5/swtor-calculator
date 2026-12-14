//! A catalog-backed preview; callers must ask before applying its character.
use std::collections::BTreeMap;
use swtor_core::{
    alfe::{
        assemble, assemble_with_defaults, build_defaults, resolve_discipline, Augments,
        BuildRequest,
    },
    Catalog, Character, EQUIPMENT_SLOTS,
};

pub(super) struct Offer {
    pub question: String,
    pub character: Character,
}

pub(super) fn proposed(catalog: &Catalog, request: &BuildRequest, russian: bool) -> Option<Offer> {
    let target = request.rating?;
    if !request.modular.is_empty() {
        return None;
    }
    let active_rating = build_defaults().target_rating;
    if target < active_rating
        && catalog
            .items
            .iter()
            .any(|item| item.rating == target && item.is_archived())
    {
        let mut active = request.clone();
        active.rating = Some(active_rating);
        let character = assemble(catalog, &active).ok()?;
        let counts = super::installed_augment_counts(catalog, &character)
            .iter()
            .map(|(rating, count)| format!("{rating} × {count}"))
            .collect::<Vec<_>>()
            .join(", ");
        let discipline = &request.discipline;
        let question = if russian {
            let augments = if counts.is_empty() {
                "без аугментов".into()
            } else {
                format!("с аугментами ({counts})")
            };
            format!("Экипировка рейтинга {target} недоступна. Могу собрать {discipline} в экипировке рейтинга {active_rating} {augments}. Собрать так?")
        } else {
            let augments = if counts.is_empty() {
                "without augments".into()
            } else {
                format!("with augments ({counts})")
            };
            format!("Equipment rating {target} is unavailable. I can equip {discipline} in rating {active_rating} gear {augments}. Use this build?")
        };
        return Some(Offer {
            question,
            character,
        });
    }
    // Only an unavailable equipment tier qualifies. Invalid requests, unsupported
    // augments, socket errors and affordability failures retain their own errors.
    let error = assemble(catalog, request).err()?;
    let (category, reason) = error.split_once(": ")?;
    if !(EQUIPMENT_SLOTS.contains(&category) || category == "crystal")
        || reason != format!("No compatible item at requested rating {target}")
    {
        return None;
    }
    let mut relaxed = request.clone();
    relaxed.rating = None;
    let mut defaults = build_defaults();
    defaults.target_rating = target;
    let character = assemble_with_defaults(catalog, &relaxed, &defaults).ok()?;
    let slots = request.slots.clone().unwrap_or_else(|| (0..14).collect());
    let mut lower = BTreeMap::<(&str, u32), usize>::new();
    let mut crystals = BTreeMap::<u32, usize>::new();
    let mut matching = 0;
    for (slot, equipped) in character.equipment.iter().enumerate() {
        if !slots.contains(&slot) {
            if equipped.is_some() {
                return None;
            }
            continue;
        }
        let owned = equipped.as_ref()?;
        let item = catalog.items.get(owned.item)?;
        if item.rating > target
            || item
                .components
                .iter()
                .any(|c| c != "augment" && c != "crystal")
        {
            return None;
        }
        if item.rating < target {
            *lower
                .entry((item.category.as_str(), item.rating))
                .or_default() += 1;
        } else {
            matching += 1;
        }
        let installed = character.modifications.get(&owned.id);
        for (index, component) in item.components.iter().enumerate() {
            if component == "augment" && request.augments == Augments::None {
                continue;
            }
            let modification = catalog.items.get(installed?.get(index)?.as_ref()?.item)?;
            if modification.category != *component {
                return None;
            }
            if component == "augment" {
                if modification.is_pvp_augment()
                    || matches!(request.augments, Augments::Rating(r) if r != modification.rating) {
                    return None;
                }
            } else {
                if modification.rating > target {
                    return None;
                }
                *crystals.entry(modification.rating).or_default() += 1;
            }
        }
    }
    let augment_counts = super::installed_augment_counts(catalog, &character);
    if let Augments::Split([a, b]) = request.augments {
        let (low, high) = (a.min(b), a.max(b));
        let total: usize = augment_counts.values().sum();
        if low == high
            || total == 0
            || augment_counts.get(&low).copied().unwrap_or(0) != total / 2
            || augment_counts.get(&high).copied().unwrap_or(0) != total - total / 2
            || augment_counts
                .keys()
                .any(|rating| *rating != low && *rating != high)
        {
            return None;
        }
    }
    let crystals_only = lower.is_empty();
    if crystals_only && !crystals.keys().any(|&rating| rating < target) {
        return None;
    }
    let discipline = resolve_discipline(&request.discipline).ok()?.name;
    let affected = lower
        .into_iter()
        .map(|((category, rating), count)| {
            let label = category_label(category, count, russian);
            if russian {
                format!("{count} {label} рейтинга {rating}")
            } else {
                format!("{count} {label} at {rating}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let augment = match (request.augments, russian) {
        (Augments::Rating(r), true) => format!("с аугментами {r}"),
        (Augments::Rating(r), false) => format!("with augments {r}"),
        (Augments::None, true) => "без аугментов".into(),
        (Augments::None, false) => "without augments".into(),
        (Augments::Lowest, true) => "с аугментами минимального доступного рейтинга".into(),
        (Augments::Lowest, false) => "with the lowest available augment rating".into(),
        (Augments::Split(_), russian) => {
            let distribution = augment_counts
                .iter()
                .map(|(rating, count)| format!("{rating} × {count}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{} {distribution}",
                if russian {
                    "со смешанными аугментами"
                } else {
                    "with mixed augments"
                }
            )
        }
    };
    let crystal_text = crystals
        .into_iter()
        .map(|(rating, count)| {
            if russian {
                format!(" Рейтинг кристаллов — {rating} ({count} шт.).")
            } else {
                format!(" Crystal rating is {rating} ({count} installed).")
            }
        })
        .collect::<String>();
    let question = if crystals_only && russian {
        format!("Для {discipline} могу собрать экипировку рейтинга {target} {augment}.{crystal_text} Собрать так?")
    } else if crystals_only {
        format!(
            "I can equip {discipline} at rating {target} {augment}.{crystal_text} Use this build?"
        )
    } else if russian {
        let rest = if matching > 0 {
            format!(" Остальная экипировка будет рейтинга {target} ({matching} шт.).")
        } else {
            String::new()
        };
        format!("Для {discipline} с экипировкой {target} {augment} могу поставить {affected}.{rest}{crystal_text} Собрать так?")
    } else {
        let rest = if matching > 0 {
            format!(" The other {matching} pieces have rating {target}.")
        } else {
            String::new()
        };
        format!("For a {target} {discipline} build {augment}, I can equip {affected}.{rest}{crystal_text} Use this build?")
    };
    Some(Offer {
        question,
        character,
    })
}

fn category_label(category: &str, count: usize, russian: bool) -> &str {
    match (category, russian, count) {
        ("implant", false, 1) => "implant",
        ("implant", false, _) => "implants",
        ("relic", false, 1) => "relic",
        ("relic", false, _) => "relics",
        ("implant", true, 1) => "имплант",
        ("implant", true, 2..=4) => "импланта",
        ("implant", true, _) => "имплантов",
        ("relic", true, 1) => "реликвия",
        ("relic", true, _) => "реликвии",
        ("helmet", true, _) => "шлем",
        ("wrist", true, _) => "наручи",
        ("chest", true, _) => "нагрудник",
        ("gloves", true, _) => "перчатки",
        ("boots", true, _) => "ботинки",
        ("waist", true, _) => "пояс",
        ("legs", true, _) => "поножи",
        ("mainhand", true, _) => "основное оружие",
        ("offhand", true, _) => "дополнительное оружие",
        ("ear", true, _) => "ушное устройство",
        _ => category,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_core::alfe::Augments;

    fn request(rating: u32) -> BuildRequest {
        let mut request = BuildRequest::for_discipline("Arsenal");
        request.rating = Some(rating);
        request.augments = Augments::Rating(300);
        request
    }

    #[test]
    fn mixed_augment_offer_describes_the_actual_installed_distribution() {
        let catalog = Catalog::load();
        let mut selected = request(344);
        selected.slots = Some(vec![0, 10, 11]);
        selected.augments =
            serde_json::from_value(serde_json::json!({"split": [286, 300]})).unwrap();
        for (russian, expected) in [(false, "286 × 1, 300 × 2"), (true, "286 × 1, 300 × 2")] {
            let offer = proposed(&catalog, &selected, russian).expect("mixed preview");
            assert!(offer.question.contains(expected), "{}", offer.question);
            assert_eq!(offer.character.equipment.iter().flatten().count(), 3);
        }
    }

    #[test]
    fn retired_rating_offer_describes_actual_equipment_and_augments() {
        let catalog = Catalog::load();
        let offer =
            proposed(&catalog, &request(344), false).expect("active equipment preview");
        assert!(offer.question.contains("Arsenal"));
        assert!(offer.question.contains("344"));
        assert!(offer.question.contains("300"));
        assert!(
            offer.question.contains("rating 380 gear"),
            "{}",
            offer.question
        );
        assert!(offer.question.contains("unavailable"));
        for owned in offer.character.equipment.iter() {
            let item = &catalog.items[owned.unwrap().item];
            assert_eq!(item.rating, 380);
            for modification in offer
                .character
                .modifications
                .get(&owned.unwrap().id)
                .into_iter()
                .flatten()
                .flatten()
            {
                let modification = &catalog.items[modification.item];
                if modification.category == "augment" {
                    assert_eq!(modification.rating, 300);
                }
            }
        }
    }

    #[test]
    fn future_rating_lists_every_affected_category_without_claiming_other_pieces_match() {
        let offer = proposed(&Catalog::load(), &request(384), false).expect("bounded preview");
        for name in [
            "helmet", "wrist", "chest", "gloves", "boots", "waist", "legs", "mainhand", "offhand",
            "ear", "implants", "relics",
        ] {
            assert!(
                offer.question.contains(name),
                "missing {name}: {}",
                offer.question
            );
        }
        assert!(!offer.question.contains("other 0 pieces"));
    }

    #[test]
    fn selected_slots_and_explicit_augment_constraints_are_preserved() {
        let catalog = Catalog::load();
        let mut selected = request(344);
        selected.slots = Some(vec![10]);
        let offer = proposed(&catalog, &selected, true).expect("one implant preview");
        assert_eq!(offer.character.equipment.iter().flatten().count(), 1);
        assert!(offer.question.contains("380"), "{}", offer.question);
        selected.augments = Augments::Rating(999);
        assert!(proposed(&catalog, &selected, false).is_none());
    }

    #[test]
    fn exact_builds_invalid_requests_and_modular_requests_have_no_offer() {
        let catalog = Catalog::load();
        let mut selected = request(380);
        selected.slots = Some(vec![0]);
        assert!(proposed(&catalog, &selected, false).is_none());
        selected.slots = Some(vec![99]);
        assert!(proposed(&catalog, &selected, false).is_none());
        selected.slots = Some(vec![10]);
        selected.modular.insert(10, 0);
        assert!(proposed(&catalog, &selected, false).is_none());
    }

    #[test]
    fn weapons_at_the_requested_rating_can_offer_their_real_crystal_tier() {
        let catalog = Catalog::load();
        let mut weapons = request(384);
        weapons.slots = Some(vec![7, 8]);
        let offer = proposed(&catalog, &weapons, true).expect("only the crystal tier differs");
        assert_eq!(offer.character.equipment.iter().flatten().count(), 2);
        assert!(
            offer.question.contains("384")
                && offer.question.contains("136")
                && !offer.question.contains("имплант"),
            "{}",
            offer.question
        );
    }
}
