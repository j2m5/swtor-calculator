use swtor_core::{alfe::*, Catalog, Character, EQUIPMENT_SLOTS};

#[test]
fn watchman_build_choices() {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Watchman");
    request.entity_helmet = Some(true);
    request.rating = Some(380);
    request.guild = Some(GuildBonus::Fortune);
    request.stim = Some(Stim::Versatile);
    request.augments = Augments::Rating(318);
    request.gcd = Some(GcdTarget::Standard);
    request.alacrity_reserve = Some(AlacrityReserve::Range150To200);
    for priority in [DpsPriority::Accuracy, DpsPriority::Balanced] {
        request.dps_priority = Some(priority);
        let character = assemble(&catalog, &request).unwrap();
        let stats = character.stats(&catalog);
        assert_eq!(
            (stats.buffed_accuracy, stats.alacrity, stats.buffed_critical),
            (2916, 2376, 6238)
        );
        assert_eq!(
            dps_fit(&request, &character, &catalog).unwrap(),
            DpsFit::Ready
        );
        assert_damage_sources(&catalog, &character);
    }
    request.alacrity_reserve = Some(AlacrityReserve::None);
    let character = assemble(&catalog, &request).unwrap();
    let stats = character.stats(&catalog);
    // Balanced, with no extra reserve requested: the all-stock loadout meets
    // both floors. A paid conversion could trade some overcap for more crit.
    assert!(character.equipment.iter().flatten().all(|o| catalog.items[o.item].kalikoran_stat_change().is_none()));
    assert_eq!(
        (stats.buffed_accuracy, stats.alacrity, stats.buffed_critical),
        (2970, 2322, 6238)
    );
}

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
fn entity_ready_vengeance_respects_both_rating_floors_and_sources() {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.entity_helmet = Some(true);
    let character = assemble(&catalog, &request).unwrap();
    let stats = character.stats(&catalog);
    assert!(character
        .equipment
        .iter()
        .flatten()
        .all(|owned| catalog.items[owned.item].rating == 380));
    assert!(
        stats.buffed_accuracy >= 2862,
        "accuracy {}",
        stats.buffed_accuracy
    );
    assert!(stats.alacrity >= 2182, "alacrity {}", stats.alacrity);
    // Independent count enumeration: five legal intrinsic sources of 918,
    // thirteen legal rating-276 accuracy augments of 95, optional 264 from a stim.
    let minimum = (0..=5)
        .flat_map(|pieces| {
            (0..=13)
                .flat_map(move |augments| [0, 264].map(|stim| pieces * 918 + augments * 95 + stim))
        })
        .filter(|accuracy| *accuracy >= 2862)
        .min()
        .unwrap();
    assert_eq!(minimum, 2881);
    assert_eq!(stats.buffed_accuracy, minimum);
    assert!(character.buffs.stim_mastery);
    assert_eq!(stats.buffed_accuracy - stats.accuracy, 0);
    assert_damage_sources(&catalog, &character);
}

#[test]
fn accuracy_in_boots_can_meet_a_higher_target_without_augments() {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.entity_helmet = Some(true);
    request.augments = Augments::None;
    request.guild = Some(GuildBonus::Alacrity);
    request.accuracy_goal = Some(AccuracyGoal::Rating(3100));
    let gear = assemble(&catalog, &request).unwrap();
    assert_eq!(gear.stats(&catalog).buffed_accuracy, 3672);
    assert!(gear.stats(&catalog).alacrity >= 595);
    let boots = gear.equipment[4].unwrap();
    assert!(
        catalog.items[boots.item].stats.accuracy == 0
            || catalog.items[boots.item].stats.accuracy == 918
    );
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
        assert!(stats.buffed_accuracy >= 2862 && stats.accuracy_white_percent >= 110.0);
        assert!(stats.alacrity >= 2182);
    }
}

#[test]
fn explicit_versatile_stim_reaches_the_closest_unstimulated_accuracy_floor() {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.entity_helmet = Some(true);
    request.augments = Augments::Rating(286);
    request.stim = Some(Stim::Versatile);
    let character = assemble(&catalog, &request).unwrap();
    let stats = character.stats(&catalog);
    let minimum = (0..=5)
        .flat_map(|pieces| (0..=13).map(move |augments| pieces * 918 + augments * 108))
        .filter(|accuracy| *accuracy >= 2862)
        .min()
        .unwrap();
    assert_eq!(minimum, 2862);
    assert_eq!(stats.buffed_accuracy, minimum);
    assert_eq!(stats.buffed_accuracy, stats.accuracy);
    assert!(stats.alacrity >= 2182);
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
        let mut request = BuildRequest::for_discipline(&profile.name);
        request.entity_helmet = Some(true);
        let character = assemble(&catalog, &request).unwrap();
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
                    stats.buffed_accuracy >= 2862,
                    "{}: {}",
                    profile.name,
                    stats.buffed_accuracy
                );
                let floor = if profile.passive == Passive::Alacrity {
                    1193
                } else {
                    2182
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
    request.entity_helmet = Some(true);
    let modular = assemble(&catalog, &request).unwrap();
    assert_eq!(modular.equipment[0].unwrap().item, shell);
    assert_damage_sources(&catalog, &modular);
    assert!(modular.stats(&catalog).buffed_accuracy >= 2862);
    assert!(modular.stats(&catalog).alacrity >= 2182);

    let mut character = modular.clone();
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
    assert!(character.stats(&catalog).alacrity >= 2182);
    assert_damage_sources(&catalog, &character);
}

#[test]
fn gcd_targets_and_real_builds_include_guild_and_discipline_alacrity() {
    let catalog = Catalog::load();
    for (discipline, guild, gcd, expected) in [
        ("Vengeance", GuildBonus::Fortune, GcdTarget::Standard, 2182),
        ("Vengeance", GuildBonus::None, GcdTarget::Standard, 2182),
        ("Vengeance", GuildBonus::None, GcdTarget::Fast, 5770),
        ("Arsenal", GuildBonus::None, GcdTarget::Fast, 4272),
        ("Vengeance", GuildBonus::Alacrity, GcdTarget::Standard, 595),
        ("Vengeance", GuildBonus::Alacrity, GcdTarget::Fast, 3409),
        ("Arsenal", GuildBonus::Fortune, GcdTarget::Standard, 1193),
        ("Arsenal", GuildBonus::Alacrity, GcdTarget::Standard, 0),
        ("Arsenal", GuildBonus::Alacrity, GcdTarget::Fast, 2268),
    ] {
        let profile = resolve_discipline(discipline).unwrap();
        let mut request = BuildRequest::for_discipline(discipline);
        request.entity_helmet = Some(true);
        request.guild = Some(guild);
        request.gcd = Some(gcd);
        assert_eq!(request.alacrity_target(&profile, guild).unwrap(), expected);
        let character = assemble(&catalog, &request).unwrap();
        let stats = character.stats(&catalog);
        assert!(
            stats.buffed_accuracy >= 2862,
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
#[test]
fn all_discipline_reference_entries_match_the_character_rating_curve() {
    for profile in profiles() {
        let buffs = swtor_core::Buffs {
            discipline_alacrity: profile.passive == Passive::Alacrity,
            ..Default::default()
        };
        let expected_accuracy = if profile.role == Role::Damage {
            swtor_core::Stats::accuracy_rating_floor(110.0, &buffs)
        } else {
            0
        };
        let expected_alacrity = if profile.role == Role::Tank {
            0
        } else {
            swtor_core::Stats::alacrity_rating_floor(1.4, &buffs)
        };
        assert_eq!(
            profile.stats_requirement.accuracy, expected_accuracy,
            "{}",
            profile.name
        );
        assert_eq!(
            profile.stats_requirement.alacrity, expected_alacrity,
            "{}",
            profile.name
        );
    }
}

#[test]
fn level_85_rating_boundaries_are_derived_without_display_rounding() {
    assert_eq!(swtor_core::Stats::LEVEL, 85);
    let profile = resolve_discipline("Vengeance").unwrap();
    let passive = resolve_discipline("Arsenal").unwrap();
    for (profile, guild, standard, fast) in [
        (&profile, GuildBonus::None, 2182, 5770),
        (&passive, GuildBonus::None, 1193, 4272),
        (&profile, GuildBonus::Alacrity, 595, 3409),
        (&passive, GuildBonus::Alacrity, 0, 2268),
    ] {
        let mut request = BuildRequest::for_discipline(&profile.name);
        assert_eq!(request.alacrity_target(profile, guild).unwrap(), standard);
        request.gcd = Some(GcdTarget::Fast);
        assert_eq!(request.alacrity_target(profile, guild).unwrap(), fast);
    }
    let catalog = Catalog { items: vec![] };
    let mut character = Character::default();
    character.base.accuracy = 2861;
    assert!(character.stats(&catalog).accuracy_white_percent < 110.0);
    character.base.accuracy = 2862;
    assert!(character.stats(&catalog).accuracy_white_percent >= 110.0);
    character.buffs.companion_accuracy = false;
    character.base.accuracy = 3253;
    assert!(character.stats(&catalog).accuracy_white_percent < 110.0);
    character.base.accuracy = 3254;
    assert!(character.stats(&catalog).accuracy_white_percent >= 110.0);
    character.buffs.discipline_accuracy = true;
    character.base.accuracy = 0;
    assert_eq!(character.stats(&catalog).accuracy_white_percent, 110.0);
}
#[test]
fn invalid_or_unreachable_rating_helpers_terminate() {
    let buffs = swtor_core::Buffs::default();
    for target in [f64::NAN, f64::INFINITY, 131.0, 200.0] {
        assert_eq!(
            swtor_core::Stats::accuracy_rating_floor(target, &buffs),
            i64::MAX
        );
    }
    for gcd in [f64::NAN, 0.0, -1.0, f64::NEG_INFINITY] {
        assert_eq!(
            swtor_core::Stats::alacrity_rating_floor(gcd, &buffs),
            i64::MAX
        );
    }
}
#[test]
fn effective_accuracy_target_uses_supplied_buffs() {
    let profile = resolve_discipline("Vengeance").unwrap();
    let request = BuildRequest::for_discipline("Vengeance");
    let mut buffs = swtor_core::Buffs::default();
    assert_eq!(
        request.accuracy_target_with_buffs(&profile, &buffs),
        AccuracyGoal::Rating(2862)
    );
    buffs.companion_accuracy = false;
    assert_eq!(
        request.accuracy_target_with_buffs(&profile, &buffs),
        AccuracyGoal::Rating(3254)
    );
}
