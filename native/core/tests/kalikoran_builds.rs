use std::sync::atomic::AtomicBool;
use swtor_core::{alfe::*, Catalog, Character, Item, RawStats, EQUIPMENT_SLOTS};

fn item(name: &str, category: &str) -> Item {
    Item {
        name: name.into(),
        aliases: vec![],
        category: category.into(),
        quality: "legendary".into(),
        icon: String::new(),
        rating: 380,
        price: 1,
        statmodifiers: String::new(),
        components: vec![],
        secondarystat: 0,
        stats: RawStats::default(),
    }
}

fn partial(discipline: &str, slots: Vec<usize>) -> BuildRequest {
    let mut request = BuildRequest::for_discipline(discipline);
    request.rating = Some(380);
    request.slots = Some(slots);
    request.augments = Augments::None;
    request.alacrity_goal = Some(0);
    request.accuracy_goal = Some(AccuracyGoal::Rating(0));
    request
}

fn expected_family(profile: &Discipline) -> &'static str {
    match (profile.role, profile.bound_to_class.as_str()) {
        (Role::Healer, _) => "Lifebinder",
        (Role::Tank, "Assassin/Shadow") => "Guardkeeper",
        (Role::Tank, _) => "Everguard",
        (
            Role::Damage,
            "Juggernaut/Guardian" | "Marauder/Sentinel" | "Assassin/Shadow" | "Sorcerer/Sage",
        ) => "Decimator",
        (Role::Damage, _) => "Quickstrike",
    }
}

#[test]
fn fresh_kalikoran_builds_use_stock_stats_before_buying_a_stat_change() {
    let catalog = Catalog::load();
    for (discipline, slot, accuracy, alacrity, shield, family, changed) in [
        ("Fury", 3, 0, 918, 0, "Decimator", false),
        ("Fury", 4, 0, 918, 0, "Quickstrike", false),
        ("Fury", 2, 0, 918, 0, "Lifebinder", false),
        ("Arsenal", 0, 0, 918, 0, "Lifebinder", false),
        ("Bodyguard", 2, 0, 0, 0, "Quickstrike or Decimator", false),
        ("Darkness", 3, 0, 0, 876, "Everguard", false),
        ("Immortal", 3, 0, 0, 0, "Guardkeeper", false),
        ("Fury", 2, 918, 0, 0, "Decimator", true),
        ("Darkness", 2, 0, 0, 0, "Guardkeeper", true),
    ] {
        let mut request = partial(discipline, vec![slot]);
        request.stim = Some(Stim::None);
        request.accuracy_goal = Some(AccuracyGoal::Rating(accuracy));
        request.alacrity_goal = Some(alacrity);
        request.shield_goal = Some(shield);
        let built = assemble(&catalog, &request).unwrap();
        let equipped = &catalog.items[built.equipment[slot].unwrap().item];
        assert!(
            family
                .split(" or ")
                .any(|name| equipped.name.starts_with(&format!("Kalikoran {name}'s "))),
            "{discipline} {}: expected {family}, got {}",
            EQUIPMENT_SLOTS[slot],
            equipped.name
        );
        assert_eq!(equipped.name.ends_with(')'), changed, "{}", equipped.name);
        if discipline == "Bodyguard" {
            assert_eq!(equipped.stats.accuracy, 0);
            assert_eq!(equipped.stats.critical, 918);
        }
        assert!(equipped.stats.accuracy >= accuracy && equipped.stats.alacrity >= alacrity);
    }
}

#[test]
fn entity_helmets_can_be_swapped_without_losing_accuracy() {
    let catalog = Catalog::load();
    for protect in [false, true] {
        let mut request = partial("Fury", vec![0]);
        request.entity_helmet = Some(protect);
        request.stim = Some(Stim::None);
        request.accuracy_goal = Some(AccuracyGoal::Rating(1500));
        request.augments = Augments::Rating(318);
        let built = assemble(&catalog, &request).unwrap();
        let helmet = built.equipment[0].unwrap();
        let rating = built.item_stats(&catalog, helmet).accuracy;
        if protect {
            assert_eq!(rating, 0);
        } else {
            assert!(catalog.items[helmet.item].stats.accuracy > 0);
            assert!(rating > catalog.items[helmet.item].stats.accuracy);
        }
    }
}

#[test]
fn a_locked_accuracy_helmet_is_valid_only_for_a_standard_damage_refit() {
    let catalog = Catalog::load();
    let mut current = Character::default();
    current.base.alacrity = 2182;
    current.base.accuracy = 2862;
    let head = catalog
        .items
        .iter()
        .position(|i| {
            i.category == "helmet"
                && i.kalikoran_family() == Some("Decimator")
                && i.kalikoran_stat_change().is_none()
        })
        .unwrap();
    let bag = current.buy(&catalog, head).unwrap();
    current.equip(&catalog, bag).unwrap();
    for protected in [false, true] {
        let mut request = partial("Fury", vec![0]);
        request.entity_helmet = Some(protected);
        let result = refit(
            &catalog,
            &current,
            &request,
            &[0],
            true,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(result.reached, !protected);
        assert_eq!(result.character.equipment[0], current.equipment[0]);
        assert_eq!(result.cost, 0);
    }
}

#[test]
fn reaching_the_stat_goal_precedes_currency_and_currency_precedes_extra_crit() {
    let mut stock = item("Kalikoran Lifebinder's Chest", "chest");
    stock.stats.alacrity = 918;
    let mut converted = item("Kalikoran Decimator's Chest (Alacrity)", "chest");
    converted.stats.alacrity = 918;
    converted.stats.critical = 20;
    let mut catalog = Catalog {
        items: vec![converted, stock],
    };
    let mut request = partial("Fury", vec![2]);
    request.alacrity_goal = Some(918);
    request.stim = Some(Stim::None);
    let chosen = |c: &Catalog| assemble(c, &request).unwrap().equipment[2].unwrap().item;
    assert_eq!(chosen(&catalog), 1);
    catalog.items[1].stats.alacrity = 917;
    assert_eq!(chosen(&catalog), 0);
}

#[test]
fn refit_buys_stock_from_another_set_and_reuses_an_owned_conversion_even_when_locked() {
    let catalog = Catalog::load();
    let mut current = Character::default();
    current.base.accuracy = 2862;
    current.base.alacrity = 2000;
    let mut request = partial("Fury", vec![2]);
    request.stim = Some(Stim::None);
    let refitted = |c: &Character, locked: &[usize]| {
        refit(&catalog, c, &request, locked, true, &AtomicBool::new(false)).unwrap()
    };
    let purchase = refitted(&current, &[]);
    assert!(purchase.reached);
    let item = &catalog.items[purchase.character.equipment[2].unwrap().item];
    assert_eq!(item.kalikoran_family(), Some("Lifebinder"));
    assert_eq!(item.kalikoran_stat_change(), None);
    let converted = catalog
        .items
        .iter()
        .position(|i| {
            i.category == "chest"
                && i.kalikoran_family() == Some("Quickstrike")
                && i.kalikoran_stat_change() == Some("Alacrity")
        })
        .unwrap();
    let bag = current.buy(&catalog, converted).unwrap();
    let owned = current.inventory[bag];
    let reused = refitted(&current, &[]);
    assert!(reused.reached);
    assert_eq!(reused.cost, 0);
    assert_eq!(reused.character.equipment[2], owned);
    let locked = refitted(&reused.character, &[2]);
    assert!(locked.reached);
    assert!(locked.changed_slots.is_empty());
}

#[test]
fn stock_kalikoran_tertiaries_follow_the_pts_distribution() {
    let catalog = Catalog::load();
    let categories = [
        "mainhand", "offhand", "helmet", "chest", "gloves", "legs", "boots",
    ];
    for (family, expected) in [
        (
            "Decimator",
            [
                "Critical", "Alacrity", "Accuracy", "Critical", "Alacrity", "Accuracy", "Critical",
            ],
        ),
        (
            "Quickstrike",
            [
                "Critical", "Alacrity", "Accuracy", "Critical", "Alacrity", "Accuracy", "Alacrity",
            ],
        ),
        (
            "Lifebinder",
            [
                "Critical", "Alacrity", "Alacrity", "Alacrity", "Critical", "Alacrity", "Critical",
            ],
        ),
        (
            "Everguard",
            [
                "Shield", "Absorb", "Absorb", "Shield", "Shield", "Absorb", "Shield",
            ],
        ),
        (
            "Guardkeeper",
            [
                "Shield", "Absorb", "Absorb", "Shield", "Absorb", "Absorb", "Shield",
            ],
        ),
    ] {
        for (category, native_stat) in categories.into_iter().zip(expected) {
            let rows = catalog
                .items
                .iter()
                .filter(|i| i.category == category && i.kalikoran_family() == Some(family));
            let mut stock_count = 0;
            for item in rows {
                let stat = item.kalikoran_stat_change().unwrap_or_else(|| {
                    stock_count += 1;
                    native_stat
                });
                let raw = item.stats;
                let points = match stat {
                    "Accuracy" => raw.accuracy,
                    "Alacrity" => raw.alacrity,
                    "Critical" => raw.critical,
                    "Shield" => raw.shield,
                    "Absorb" => raw.absorb,
                    _ => unreachable!(),
                };
                assert!(points > 0, "{} should give {stat}", item.name);
            }
            assert_eq!(stock_count, 1, "{family} {category}");
        }
    }
}

#[test]
fn all_disciplines_prefer_their_base_set_for_equivalent_stock_pieces() {
    let families = [
        "Decimator",
        "Quickstrike",
        "Lifebinder",
        "Everguard",
        "Guardkeeper",
    ];
    let catalog = Catalog {
        items: families
            .into_iter()
            .flat_map(|family| {
                EQUIPMENT_SLOTS[..9].iter().map(move |category| {
                    item(&format!("Kalikoran {family}'s {category}"), category)
                })
            })
            .collect(),
    };
    for profile in profiles() {
        let expected = expected_family(&profile);
        let request = partial(&profile.name, (0..9).collect());
        let character =
            assemble(&catalog, &request).unwrap_or_else(|e| panic!("{}: {e}", profile.name));
        for owned in character.equipment[..9].iter().flatten() {
            assert!(
                catalog.items[owned.item].name.contains(expected),
                "{}: expected {expected}, got {}",
                profile.name,
                catalog.items[owned.item].name
            );
        }
    }
}

#[test]
fn production_catalog_completes_every_profile_at_380() {
    let catalog = Catalog::load();
    for profile in profiles() {
        let mut request = BuildRequest::for_discipline(&profile.name);
        request.rating = Some(380);
        request.entity_helmet = Some(true);
        let built =
            assemble(&catalog, &request).unwrap_or_else(|e| panic!("{}: {e}", profile.name));
        for (slot, owned) in built.equipment.iter().enumerate() {
            let item = &catalog.items[owned.unwrap().item];
            assert_eq!(item.rating, 380, "{}: {}", profile.name, item.name);
            if slot <= 8 {
                let family = item.kalikoran_family().unwrap();
                if matches!(slot, 1 | 5 | 7 | 8) || item.kalikoran_stat_change().is_some() {
                    assert_eq!(family, expected_family(&profile));
                } else {
                    assert!(profile.kalikoran_armor_families().contains(&family));
                }
            }
            if (10..=11).contains(&slot) {
                let expected = profile.implants[slot - 10].split(" (").next().unwrap();
                assert!(
                    item.names()
                        .any(|name| name == expected || name.starts_with(&format!("{expected} ("))),
                    "{}: {}",
                    profile.name,
                    item.name
                );
                if expected == "Force Resistance Package" {
                    assert!(item.name.contains(&profile.bound_to_class));
                }
            }
        }
        if profile.role == Role::Damage {
            assert!(built.stats(&catalog).buffed_accuracy >= profile.stats_requirement.accuracy);
            assert_eq!(
                built
                    .item_stats(&catalog, built.equipment[0].unwrap())
                    .accuracy,
                0
            );
        }
        assert!(built.stats(&catalog).alacrity >= profile.stats_requirement.alacrity);
    }
}

#[test]
fn legendary_effect_is_required_instead_of_another_effect_with_better_stats() {
    let mut wrong = item("Other Effect Package", "implant");
    wrong.stats.critical = 9000;
    let mut first = item("Fearless Victor Package", "implant");
    first.stats.critical = 100;
    let mut second = item("Champion's Precision Package (Alacrity)", "implant");
    second.aliases = vec!["Champion Precision Package".into()];
    second.stats.alacrity = 100;
    let catalog = Catalog {
        items: vec![wrong, first, second],
    };
    let character = assemble(&catalog, &partial("Vengeance", vec![10, 11])).unwrap();
    assert_eq!(character.equipment[10].unwrap().item, 1);
    assert_eq!(character.equipment[11].unwrap().item, 2);
}

#[test]
fn force_resistance_variants_keep_their_source_class_ability() {
    let mut items = vec![];
    for class in ["Juggernaut/Guardian", "Assassin/Shadow"] {
        let mut shield = item(
            &format!("Force Resistance Package ({class}, Shield)"),
            "implant",
        );
        shield.aliases = vec!["Force Resistance Package".into()];
        shield.stats.shield = 100;
        let mut absorb = item(
            &format!("Force Resistance Package ({class}, Absorb)"),
            "implant",
        );
        absorb.aliases = vec!["Force Resistance Package".into()];
        absorb.stats.absorb = 200;
        items.extend([shield, absorb]);
    }
    let catalog = Catalog { items };
    for (discipline, slot, expected) in [("Immortal", 11, 1), ("Darkness", 10, 3)] {
        let mut request = partial(discipline, vec![slot]);
        request.shield_goal = Some(0);
        let built = assemble(&catalog, &request).unwrap();
        assert_eq!(built.equipment[slot].unwrap().item, expected);
        let mut current = Character::default();
        let wrong_class = if expected == 1 { 3 } else { 1 };
        let bag = current.buy(&catalog, wrong_class).unwrap();
        let equipped = current.equip(&catalog, bag).unwrap();
        current.equipment.swap(equipped, slot);
        let repaired = refit(
            &catalog,
            &current,
            &request,
            &[],
            true,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(repaired.reached);
        assert!(
            catalog.items[repaired.character.equipment[slot].unwrap().item]
                .name
                .contains(if discipline == "Immortal" {
                    "Juggernaut/Guardian"
                } else {
                    "Assassin/Shadow"
                })
        );
    }
}

#[test]
fn shield_tech_can_use_its_required_critical_legendary_effect() {
    let mut critical = item("Mandalorian Armaments Package (Critical)", "implant");
    critical.stats.critical = 918;
    let mut alacrity = item("Mandalorian Armaments Package (Alacrity)", "implant");
    alacrity.stats.alacrity = 918;
    let catalog = Catalog {
        items: vec![critical, alacrity],
    };
    let mut request = partial("Shield Tech", vec![11]);
    request.shield_goal = Some(0);
    let built = assemble(&catalog, &request).unwrap();
    assert_eq!(built.equipment[11].unwrap().item, 0);
    let result = refit(
        &catalog,
        &built,
        &request,
        &[],
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(result.reached);
    assert_eq!(result.character, built);
}

#[test]
fn strict_weapon_rating_keeps_auxiliary_crystal_at_its_own_tier() {
    let mut weapon = item("Kalikoran Decimator's Mainhand", "mainhand");
    weapon.components = vec!["crystal".into()];
    let mut crystal = item("Advanced Eviscerating Crystal", "crystal");
    crystal.rating = 136;
    crystal.stats.critical = 41;
    let catalog = Catalog {
        items: vec![weapon, crystal],
    };
    let character = assemble(&catalog, &partial("Vengeance", vec![7])).unwrap();
    let weapon = character.equipment[7].unwrap();
    assert_eq!(character.modifications[&weapon.id][0].unwrap().item, 1);
}

#[test]
fn legacy_strict_weapon_rating_still_reports_the_crystal_exception() {
    let mut weapon = item("Active Pummeler Mainhand", "mainhand");
    weapon.rating = 344;
    weapon.components = vec!["crystal".into()];
    let mut crystal = item("Advanced Eviscerating Crystal", "crystal");
    crystal.rating = 136;
    let catalog = Catalog {
        items: vec![weapon, crystal],
    };
    let mut request = partial("Vengeance", vec![7]);
    request.rating = Some(344);
    assert!(assemble(&catalog, &request)
        .unwrap_err()
        .starts_with("crystal:"));
}

#[test]
fn refit_repairs_wrong_family_even_when_stat_targets_are_met() {
    let catalog = Catalog {
        items: vec![
            item("Kalikoran Everguard's Chest", "chest"),
            item("Kalikoran Decimator's Chest", "chest"),
        ],
    };
    let mut character = Character::default();
    let bag = character.buy(&catalog, 0).unwrap();
    character.equip(&catalog, bag).unwrap();
    let mut request = partial("Vengeance", vec![2]);
    request.accuracy_goal = Some(AccuracyGoal::Rating(2862));
    request.guild = Some(GuildBonus::Alacrity);
    // Targets are supplied by the existing character; the only necessary action is a family replacement.
    character.base.accuracy = 2862;
    character.base.alacrity = 2182;
    let result = refit(
        &catalog,
        &character,
        &request,
        &[],
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(result.reached, "{:?}", result.diagnostics);
    assert_eq!(result.character.equipment[2].unwrap().item, 1);
    let locked = refit(
        &catalog,
        &character,
        &request,
        &[2],
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(!locked.reached);
    assert!(locked.constraint_violations > 0);
}

#[test]
fn tank_kalikoran_relic_build_and_refit_keep_two_different_effects() {
    let mut matrix = item("Kalikoran Relic of the Shield Matrix", "relic");
    matrix.stats.absorb = 100;
    let avoidance = item("Kalikoran Relic of Avoidance", "relic");
    let catalog = Catalog {
        items: vec![matrix, avoidance],
    };
    let mut request = partial("Immortal", vec![12, 13]);
    request.shield_goal = Some(0);
    let built = assemble(&catalog, &request).unwrap();
    assert_eq!(built.equipment[12].unwrap().item, 0);
    assert_eq!(built.equipment[13].unwrap().item, 1);
    let mut character = Character::default();
    for _ in 0..2 {
        let bag = character.buy(&catalog, 0).unwrap();
        character.equip(&catalog, bag).unwrap();
    }
    let result = refit(
        &catalog,
        &character,
        &request,
        &[],
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(result.reached);
    assert_eq!(result.character.equipment[13].unwrap().item, 1);
}

#[test]
fn explicit_kalikoran_shell_cannot_override_the_discipline_family() {
    let mut shell = item("Kalikoran Quickstrike's Mainhand", "mainhand");
    shell.components = vec!["crystal".into()];
    let catalog = Catalog { items: vec![shell] };
    let mut request = partial("Vengeance", vec![7]);
    request.modular.insert(7, 0);
    assert!(assemble(&catalog, &request)
        .unwrap_err()
        .contains("shell is incompatible"));
    assert!(refit(
        &catalog,
        &Character::default(),
        &request,
        &[],
        true,
        &AtomicBool::new(false)
    )
    .unwrap_err()
    .contains("shell is incompatible"));
}
#[test]
fn archived_items_are_never_new_solver_choices() {
    let mut retired = item("Rakata Adept Device", "ear");
    retired.rating = 344;
    retired.stats.critical = 100;
    let mut active = retired.clone();
    active.name = "Active Adept Device".into();
    active.rating = 340;
    let catalog = Catalog {
        items: vec![retired, active],
    };
    let request = partial("Vengeance", vec![9]);
    let mut request = request;
    request.rating = Some(344);
    assert!(assemble(&catalog, &request).is_err());
    request.rating = None;
    assert_eq!(
        assemble(&catalog, &request).unwrap().equipment[9]
            .unwrap()
            .item,
        1
    );
}
