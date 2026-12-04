use swtor_core::{alfe::*, Catalog, Character, EQUIPMENT_SLOTS};

fn assert_damage_sources(catalog: &Catalog, character: &Character) {
    for (slot, owned) in character.equipment.iter().enumerate() {
        let owned = owned.expect("complete equipment");
        let parent = &catalog.items[owned.item];
        if ![2, 3, 4, 6, 9].contains(&slot) {
            assert_eq!(
                parent.stats.accuracy, 0,
                "{} intrinsic",
                EQUIPMENT_SLOTS[slot]
            );
        }
        for component in character
            .modifications
            .get(&owned.id)
            .into_iter()
            .flatten()
            .flatten()
        {
            let item = &catalog.items[component.item];
            if slot == 0 || (item.category != "augment" && ![2, 3, 4, 6, 9].contains(&slot)) {
                assert_eq!(
                    item.stats.accuracy, 0,
                    "{} {}",
                    EQUIPMENT_SLOTS[slot], item.name
                );
            }
        }
    }
}

#[test]
fn default_real_catalog_vengeance_respects_both_rating_floors_and_sources() {
    let catalog = Catalog::load();
    let character = assemble(&catalog, &BuildRequest::for_discipline("Vengeance")).unwrap();
    let stats = character.stats(&catalog);
    assert!(
        stats.buffed_accuracy >= 2694,
        "accuracy {}",
        stats.buffed_accuracy
    );
    assert!(stats.alacrity >= 2054, "alacrity {}", stats.alacrity);
    // Independent count enumeration: five legal intrinsic sources of 640,
    // thirteen legal accuracy augment hosts of 108, optional 264 from a stim.
    let minimum = (0..=5)
        .flat_map(|pieces| {
            (0..=13)
                .flat_map(move |augments| [0, 264].map(|stim| pieces * 640 + augments * 108 + stim))
        })
        .filter(|accuracy| *accuracy >= 2694)
        .min()
        .unwrap();
    assert_eq!(minimum, 2724);
    assert_eq!(stats.buffed_accuracy, minimum);
    assert!(character.buffs.stim_accuracy);
    assert_eq!(stats.buffed_accuracy - stats.accuracy, 264);
    assert_damage_sources(&catalog, &character);
}

#[test]
fn accuracy_in_boots_can_meet_a_higher_target_without_augments() {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.augments = Augments::None;
    request.guild = Some(GuildBonus::Alacrity);
    request.accuracy_goal = Some(AccuracyGoal::Rating(3100));
    let gear = assemble(&catalog, &request).unwrap();
    assert_eq!(gear.stats(&catalog).buffed_accuracy, 3200);
    assert!(gear.stats(&catalog).alacrity >= 560);
    let boots = gear.equipment[4].unwrap();
    assert_eq!(catalog.items[boots.item].stats.accuracy, 640);
    assert_damage_sources(&catalog, &gear);
}

#[test]
fn complete_slot_lists_keep_both_dps_minimums_for_explicit_low_targets() {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.slots = Some((0..EQUIPMENT_SLOTS.len()).collect());
    request.alacrity_goal = Some(500);
    for goal in [AccuracyGoal::Rating(2000), AccuracyGoal::Percent(105.0)] {
        request.accuracy_goal = Some(goal);
        let gear = assemble(&catalog, &request).unwrap();
        let stats = gear.stats(&catalog);
        assert!(stats.buffed_accuracy >= 2694 && stats.accuracy_white_percent >= 110.0);
        assert!(stats.alacrity >= 2054);
    }
}

#[test]
fn explicit_versatile_stim_reaches_the_closest_unstimulated_accuracy_floor() {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.stim = Some(Stim::Versatile);
    let character = assemble(&catalog, &request).unwrap();
    let stats = character.stats(&catalog);
    let minimum = (0..=5)
        .flat_map(|pieces| (0..=13).map(move |augments| pieces * 640 + augments * 108))
        .filter(|accuracy| *accuracy >= 2694)
        .min()
        .unwrap();
    assert_eq!(minimum, 2776);
    assert_eq!(stats.buffed_accuracy, minimum);
    assert_eq!(stats.buffed_accuracy, stats.accuracy);
    assert!(stats.alacrity >= 2054);
    assert_damage_sources(&catalog, &character);
}

fn assert_no_improving_augment_swap(catalog: &Catalog, character: &Character) {
    let hosts: Vec<_> = character
        .equipment
        .iter()
        .enumerate()
        .map(|(slot, owned)| {
            let owned = owned.unwrap();
            let mut host = catalog.items[owned.item].stats;
            let mut augment = None;
            for component in character.modifications[&owned.id].iter().flatten() {
                let item = &catalog.items[component.item];
                if item.category == "augment" {
                    augment = Some(item.stats);
                } else {
                    host += item.stats;
                }
            }
            (slot, host, augment.unwrap())
        })
        .collect();
    let matches = |host: swtor_core::RawStats, aug: swtor_core::RawStats| {
        [
            (host.accuracy, aug.accuracy),
            (host.alacrity, aug.alacrity),
            (host.critical, aug.critical),
            (host.shield, aug.shield),
            (host.absorb, aug.absorb),
            (host.defense, aug.defense),
        ]
        .into_iter()
        .any(|(a, b)| a > 0 && b > 0) as usize
    };
    for &(a, ah, aa) in &hosts {
        for &(b, bh, ba) in &hosts {
            if a == b || (a == 0 && ba.accuracy > 0) || (b == 0 && aa.accuracy > 0) {
                continue;
            }
            assert!(
                matches(ah, aa) + matches(bh, ba) >= matches(ah, ba) + matches(bh, aa),
                "augment exchange between {} and {} improves matching",
                EQUIPMENT_SLOTS[a],
                EQUIPMENT_SLOTS[b]
            );
        }
    }
}

#[test]
fn every_real_profile_obeys_role_sources_and_augment_placement() {
    let catalog = Catalog::load();
    for profile in profiles() {
        let character = assemble(&catalog, &BuildRequest::for_discipline(&profile.name)).unwrap();
        let stats = character.stats(&catalog);
        assert_eq!(
            character.equipment.iter().flatten().count(),
            14,
            "{}",
            profile.name
        );
        match profile.role {
            Role::Damage => {
                assert!(
                    stats.buffed_accuracy >= 2694,
                    "{}: {}",
                    profile.name,
                    stats.buffed_accuracy
                );
                let floor = if profile.passive == Passive::Alacrity {
                    1123
                } else {
                    2054
                };
                assert!(
                    stats.alacrity >= floor,
                    "{}: {}",
                    profile.name,
                    stats.alacrity
                );
                assert_damage_sources(&catalog, &character);
            }
            Role::Healer => assert_eq!(stats.buffed_accuracy, 0, "{}", profile.name),
            Role::Tank => {
                assert_eq!(stats.buffed_accuracy, 0);
                assert_eq!(stats.alacrity, 0);
                assert!(stats.shield > 0);
            }
        }
        assert_no_improving_augment_swap(&catalog, &character);
    }
}

#[test]
fn modular_helmet_and_real_equipment_swap_preserve_rating_floors() {
    let catalog = Catalog::load();
    let shell = catalog
        .items
        .iter()
        .position(|i| i.category == "helmet" && i.rating == 0)
        .unwrap();
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.modular.insert(0, shell);
    let modular = assemble(&catalog, &request).unwrap();
    assert_eq!(modular.equipment[0].unwrap().item, shell);
    assert_damage_sources(&catalog, &modular);
    assert!(modular.stats(&catalog).buffed_accuracy >= 2694);
    assert!(modular.stats(&catalog).alacrity >= 2054);

    let mut character = assemble(&catalog, &BuildRequest::for_discipline("Vengeance")).unwrap();
    let before = character.stats(&catalog).buffed_accuracy;
    let head = character.equipment[0].unwrap();
    let old_parts = character.modifications[&head.id].clone();
    let bag = character.buy(&catalog, shell).unwrap();
    let replacement = character.inventory[bag].unwrap();
    // Keep the existing augment type on the new modular shell and fill
    // its other sockets from the explicit modular solution.
    let donor = modular.equipment[0].unwrap();
    let parts = modular.modifications[&donor.id].clone();
    let augment = old_parts
        .iter()
        .flatten()
        .find(|p| catalog.items[p.item].category == "augment")
        .unwrap()
        .item;
    for part in parts.iter().flatten() {
        let item = if catalog.items[part.item].category == "augment" {
            augment
        } else {
            part.item
        };
        let bought = character.buy(&catalog, item).unwrap();
        character
            .install_modification(
                &catalog,
                replacement,
                bought,
                character.inventory[bought].unwrap(),
            )
            .unwrap();
    }
    character.unequip(&catalog, 0).unwrap();
    character.equip(&catalog, bag).unwrap();
    assert_eq!(character.stats(&catalog).buffed_accuracy, before);
    assert!(character.stats(&catalog).alacrity >= 2054);
    assert_damage_sources(&catalog, &character);
}

#[test]
fn gcd_targets_and_real_builds_include_guild_and_discipline_alacrity() {
    let catalog = Catalog::load();
    for (discipline, guild, gcd, expected) in [
        ("Vengeance", GuildBonus::Fortune, GcdTarget::Standard, 2054),
        ("Vengeance", GuildBonus::None, GcdTarget::Standard, 2054),
        ("Vengeance", GuildBonus::Alacrity, GcdTarget::Standard, 560),
        ("Vengeance", GuildBonus::Alacrity, GcdTarget::Fast, 3209),
        ("Arsenal", GuildBonus::Fortune, GcdTarget::Standard, 1123),
        ("Arsenal", GuildBonus::Alacrity, GcdTarget::Standard, 0),
        ("Arsenal", GuildBonus::Alacrity, GcdTarget::Fast, 2134),
    ] {
        let profile = resolve_discipline(discipline).unwrap();
        let mut request = BuildRequest::for_discipline(discipline);
        request.guild = Some(guild);
        request.gcd = Some(gcd);
        assert_eq!(request.alacrity_target(&profile, guild).unwrap(), expected);
        let character = assemble(&catalog, &request).unwrap();
        let stats = character.stats(&catalog);
        assert!(
            stats.buffed_accuracy >= 2694,
            "{discipline} {guild:?} {gcd:?}: {}",
            stats.buffed_accuracy
        );
        assert!(
            stats.alacrity >= expected,
            "{discipline} {guild:?} {gcd:?}: {}",
            stats.alacrity
        );
        assert_damage_sources(&catalog, &character);
    }
}
