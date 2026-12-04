use swtor_core::*;

#[test]
fn buff_indices_match_source_groups_and_independent_bonuses_toggle_reversibly() {
    let mut b = Buffs::default();
    assert_eq!(
        (0..18).map(|i| b.active(i)).collect::<Vec<_>>(),
        vec![
            true, true, true, true, true, true, true, true, true, false, false, false, true, true,
            false, false, false, false
        ]
    );
    for index in 0..18 {
        let before = b.clone();
        let active = b.active(index);
        b.toggle(index).unwrap();
        assert_eq!(b.active(index), !active);
        b.toggle(index).unwrap();
        assert_eq!(b, before);
    }
    b.toggle(0).unwrap();
    assert!(!b.class_mastery);
    b.toggle(1).unwrap();
    assert!(!b.class_power);
    b.toggle(2).unwrap();
    assert!(!b.class_critical);
    b.toggle(3).unwrap();
    assert!(!b.class_endurance);
    b.toggle(4).unwrap();
    assert!(!b.companion_health);
    b.toggle(5).unwrap();
    assert!(!b.companion_multiplier);
    b.toggle(6).unwrap();
    assert!(!b.companion_healing);
    b.toggle(7).unwrap();
    assert!(!b.companion_critical);
    b.toggle(8).unwrap();
    assert!(!b.companion_accuracy);
    b.toggle(9).unwrap();
    assert!(b.stim_accuracy);
    b.toggle(9).unwrap();
    b.toggle(10).unwrap();
    assert!(b.stim_mastery);
    b.toggle(10).unwrap();
    b.toggle(11).unwrap();
    assert!(b.stim_endurance);
    b.toggle(12).unwrap();
    assert!(!b.datacron_mastery);
    b.toggle(13).unwrap();
    assert!(!b.datacron_endurance);
    b.toggle(14).unwrap();
    assert!(b.discipline_alacrity);
    b.toggle(14).unwrap();
    b.toggle(15).unwrap();
    assert!(b.discipline_accuracy);
    b.toggle(16).unwrap();
    assert!(b.guild_alacrity);
    b.toggle(16).unwrap();
    b.toggle(17).unwrap();
    assert!(b.guild_critical);
    let before = b.clone();
    assert!(!b.active(18));
    assert!(!b.active(usize::MAX));
    assert!(b.toggle(18).is_err());
    assert!(b.toggle(usize::MAX).is_err());
    assert_eq!(b, before);
}

#[test]
fn stim_discipline_and_guild_groups_reject_a_second_bonus_without_mutating() {
    for group in [&[9, 10, 11][..], &[14, 15][..], &[16, 17][..]] {
        for &first in group {
            let mut b = Buffs::default();
            b.toggle(first).unwrap();
            for &second in group.iter().filter(|&&i| i != first) {
                let before = b.clone();
                assert!(b.toggle(second).is_err());
                assert_eq!(b, before);
            }
            b.toggle(first).unwrap();
            for &second in group {
                b.toggle(second).unwrap();
                b.toggle(second).unwrap();
            }
        }
    }
    // The three exclusive groups do not exclude each other.
    let mut b = Buffs::default();
    b.toggle(9).unwrap();
    b.toggle(14).unwrap();
    b.toggle(16).unwrap();
    assert!(b.stim_accuracy && b.discipline_alacrity && b.guild_alacrity);
}

#[test]
fn catalog_can_be_loaded_without_external_files() {
    let catalog = Catalog::load();
    assert_eq!(catalog.items.len(), 178);
    assert_eq!(catalog.items[0].name, "Intelligence Agent's Helmet");
    assert_eq!(catalog.items[175].name, "Advanced Red War Heros's Crystal");
}

#[test]
fn raid_masks_are_distinct_empty_shells_and_keep_their_modules_in_saved_builds() {
    let catalog = Catalog::load();
    let store = swtor_core::saves::BuildStore::open(":memory:").unwrap();
    for (name, icon, quality) in [
        (
            "Dread Guard's Corrupted Mask",
            "dread-guards-corrupted-mask.png",
            "moddable",
        ),
        (
            "Crest of the Dread Master",
            "crest-of-the-dread-master.png",
            "legendary",
        ),
    ] {
        let id = catalog
            .items
            .iter()
            .position(|i| i.name == name)
            .expect(name);
        assert!(id >= 176);
        let item = &catalog.items[id];
        assert_eq!(item.icon, icon);
        assert_eq!(item.price, catalog.items[0].price);
        assert_eq!(
            item.components,
            ["armoring", "mod", "enhancement", "augment"]
        );
        assert!(catalog.filter(&["helmet"], &[0], &[quality]).contains(&id));
        let mut player = Character::default();
        let bag = player.buy(&catalog, id).unwrap();
        assert_eq!(player.equip(&catalog, bag).unwrap(), 0);
        let helmet = player.equipment[0].unwrap();
        assert_eq!(player.item_stats(&catalog, helmet), RawStats::default());
        for (socket, category) in item.components.iter().enumerate() {
            let module = catalog
                .items
                .iter()
                .position(|i| &i.category == category)
                .unwrap();
            let bag = player.buy(&catalog, module).unwrap();
            let owned = player.inventory[bag].unwrap();
            assert_eq!(
                player
                    .install_modification(&catalog, helmet, bag, owned)
                    .unwrap(),
                socket
            );
        }
        assert_eq!(player.modifications[&helmet.id].iter().flatten().count(), 4);
        assert_ne!(player.item_stats(&catalog, helmet), RawStats::default());
        let key = store.save(name, &player, &catalog).unwrap();
        assert_eq!(store.load(&key, &catalog).unwrap(), player);
    }
}

fn find(c: &Catalog, name: &str) -> usize {
    c.items.iter().position(|i| i.name == name).unwrap()
}

#[test]
fn filtered_purchase_uses_source_identity_and_reset_restores_all_items() {
    let c = Catalog::load();
    let indices = c.filter(&["helmet"], &[344], &["artifact"]);
    assert!(!indices.is_empty());
    assert!(indices.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(c.items[indices[0]].name, "Rakata Force Lord's Helmet");
    let mut p = Character::default();
    p.buy(&c, indices[0]).unwrap();
    assert_eq!(p.inventory[0].unwrap().item, indices[0]);
    assert_eq!(c.filter(&[], &[], &[]).len(), c.items.len());
    assert!(c.filter(&["missing"], &[], &[]).is_empty());
}

#[test]
fn multiple_selected_categories_ratings_and_qualities_preserve_legacy_order() {
    let c = Catalog::load();
    let filtered = c.filter(&["chest", "helmet"], &[344], &["artifact"]);
    assert_eq!(
        filtered,
        vec![9, 10, 18, 19, 27, 28, 36, 37, 45, 46, 54, 55, 63, 64, 72, 73, 81, 82, 90, 91]
    );
    // OR within each dimension, AND between dimensions, and no duplicates.
    let filtered = c.filter(&["helmet", "helmet"], &[0, 344], &["artifact", "legendary"]);
    assert_eq!(filtered.len(), 12);
    assert_eq!(c.items[filtered[0]].name, "Intelligence Agent's Helmet");
    assert!(filtered.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn rakata_moves_equips_and_returns_original_stats_once() {
    let c = Catalog::load();
    let mut p = Character::default();
    let before = p.stats(&c);
    p.buy(&c, find(&c, "Rakata Force Lord's Helmet")).unwrap();
    assert_eq!(p.balance, 2_499_999_979);
    p.move_item(0, 107).unwrap();
    assert!(p.inventory[0].is_none());
    assert_eq!(p.equip(&c, 107), Ok(0));
    assert_eq!(p.stats(&c).accuracy, 640);
    assert_eq!(p.stats(&c).mastery, 2425);
    assert_eq!(p.unequip(&c, 0), Ok(0));
    assert_eq!(p.stats(&c), before);
    assert_eq!(p.unequip(&c, 0), Err(ActionError::EmptySlot));
    assert_eq!(p.stats(&c), before);
}

#[test]
fn duplicate_purchases_are_distinct_and_occupied_destinations_are_atomic() {
    let c = Catalog::load();
    let mut p = Character::default();
    p.buy(&c, 0).unwrap();
    p.buy(&c, 0).unwrap();
    assert_ne!(p.inventory[0].unwrap().id, p.inventory[1].unwrap().id);
    let before = p.clone();
    assert_eq!(p.move_item(0, 1), Err(ActionError::OccupiedSlot));
    assert_eq!(p, before);
    p.equip(&c, 0).unwrap();
    let before = p.clone();
    assert_eq!(p.equip(&c, 1), Err(ActionError::OccupiedSlot));
    assert_eq!(p, before);
}

#[test]
fn full_bag_insufficient_funds_and_invalid_commands_preserve_state() {
    let c = Catalog::load();
    let mut p = Character::default();
    for _ in 0..108 {
        p.buy(&c, 0).unwrap();
    }
    let before = p.clone();
    assert_eq!(p.buy(&c, 0), Err(ActionError::InventoryFull));
    assert_eq!(p, before);
    p.equip(&c, 0).unwrap();
    p.buy(&c, 0).unwrap();
    let before = p.clone();
    assert_eq!(p.unequip(&c, 0), Err(ActionError::InventoryFull));
    assert_eq!(p, before);
    let mut p = Character::default();
    p.balance = 20;
    let before = p.clone();
    assert_eq!(p.buy(&c, 0), Err(ActionError::InsufficientFunds));
    assert_eq!(p.buy(&c, 999), Err(ActionError::InvalidItem));
    assert_eq!(p.equip(&c, 108), Err(ActionError::InvalidSlot));
    assert_eq!(p.equip(&c, 0), Err(ActionError::EmptySlot));
    assert_eq!(p.unequip(&c, 14), Err(ActionError::InvalidSlot));
    assert_eq!(p.move_item(0, 108), Err(ActionError::InvalidSlot));
    assert_eq!(p.move_item(0, 1), Err(ActionError::EmptySlot));
    assert_eq!(p, before);
}

#[test]
fn two_implants_and_relics_use_independent_slots_and_third_is_rejected() {
    let c = Catalog::load();
    for (category, first) in [("implant", 10), ("relic", 12)] {
        let mut p = Character::default();
        let index = c.items.iter().position(|i| i.category == category).unwrap();
        for _ in 0..3 {
            p.buy(&c, index).unwrap();
        }
        assert_eq!(p.equip(&c, 0), Ok(first));
        assert_eq!(p.equip(&c, 1), Ok(first + 1));
        let before = p.clone();
        assert_eq!(p.equip(&c, 2), Err(ActionError::OccupiedSlot));
        assert_eq!(p, before);
    }
}

#[test]
fn all_catalog_items_purchase_and_every_wearable_recalculates_reversibly() {
    let c = Catalog::load();
    for (index, item) in c.items.iter().enumerate() {
        let mut p = Character::default();
        let baseline = p.stats(&c);
        p.buy(&c, index).unwrap();
        assert_eq!(p.balance, 2_500_000_000 - item.price);
        if EQUIPMENT_SLOTS.contains(&item.category.as_str()) {
            let slot = p.equip(&c, 0).unwrap();
            assert_eq!(EQUIPMENT_SLOTS[slot], item.category);
            let raw = p.stats(&c).raw;
            // Independent parse of original source strings catches missing or misnamed attributes.
            for entry in item.statmodifiers.split(',').filter(|e| !e.is_empty()) {
                let (name, value) = entry.trim().split_once(':').unwrap();
                let n: i64 = value.trim().parse().unwrap();
                let (actual, base) = match name {
                    "Mastery" => (raw.mastery, 1150),
                    "Endurance" => (raw.endurance, 1035),
                    "Power" => (raw.power, 0),
                    "ForceTech Power" => (raw.ft_power, 0),
                    "Accuracy Rating" => (raw.accuracy, 0),
                    "Alacrity Rating" => (raw.alacrity, 0),
                    "Critical Rating" => (raw.critical, 0),
                    "Shield Rating" => (raw.shield, 0),
                    "Absorption Rating" => (raw.absorb, 0),
                    "Defense Rating" => (raw.defense, 0),
                    other => panic!("unknown source stat {other}"),
                };
                assert_eq!(actual, base + n, "{}: {name}", item.name);
            }
            if item.statmodifiers.is_empty() {
                assert_eq!(p.stats(&c), baseline);
            }
            p.unequip(&c, slot).unwrap();
            assert_eq!(p.stats(&c), baseline, "{}", item.name);
        } else {
            let before = p.clone();
            assert_eq!(p.equip(&c, 0), Err(ActionError::NotEquippable));
            assert_eq!(p, before);
        }
    }
}

#[test]
fn default_bonuses_match_original_calculator() {
    let c = Catalog::load();
    let p = Character::default();
    let s = p.stats(&c);
    assert_eq!((s.buffed_mastery, s.buffed_endurance), (1443, 1163));
    assert_eq!(
        (
            s.bonus_damage_white,
            s.bonus_damage_yellow,
            s.bonus_healing,
            s.health
        ),
        (304, 304, 213, 122591)
    );
    assert_eq!(
        (s.accuracy_white_percent, s.accuracy_yellow_percent),
        (101.0, 101.0)
    );
    assert_eq!(
        (
            s.shield_percent,
            s.absorb_percent,
            s.defense_percent,
            s.critical_multiplier_percent
        ),
        (5.0, 20.0, 5.0, 51.0)
    );
}

#[test]
fn mastery_and_power_bonuses_apply_once_and_force_power_affects_only_yellow() {
    let c = Catalog::load();
    let mut p = Character::default();
    p.buffs.class_mastery = false;
    let s = p.stats(&c);
    assert_eq!(
        (s.buffed_mastery, s.bonus_damage_white, s.bonus_healing),
        (1374, 289, 202)
    );
    p.buffs.class_mastery = true;
    p.buffs.class_power = false;
    let s = p.stats(&c);
    assert_eq!((s.bonus_damage_white, s.bonus_healing), (289, 203));
    p.buffs.class_power = true;
    p.base.ft_power = 1000;
    let s = p.stats(&c);
    assert_eq!(
        (s.bonus_damage_white, s.bonus_damage_yellow, s.bonus_healing),
        (304, 545, 391)
    );
    p.buffs.companion_healing = false;
    assert_eq!(p.stats(&c).bonus_healing, 391);
    p.base.ft_power = 0;
    p.buffs.stim_mastery = true;
    let s = p.stats(&c);
    assert_eq!(
        (
            s.buffed_mastery,
            s.buffed_power,
            s.bonus_damage_white,
            s.bonus_healing
        ),
        (1720, 109, 388, 273)
    );
}

#[test]
fn endurance_stim_and_health_bonuses_match_original_rounding() {
    let c = Catalog::load();
    let mut p = Character::default();
    p.buffs.companion_health = false;
    assert_eq!(p.stats(&c).health, 121377);
    p.buffs.class_endurance = false;
    assert_eq!(p.stats(&c).health, 120593);
    p.buffs.stim_endurance = true;
    assert_eq!(p.stats(&c).buffed_endurance, 1371);
    p.buffs.class_endurance = true;
    let s = p.stats(&c);
    assert_eq!(
        (s.buffed_endurance, s.health, s.buffed_defense),
        (1440, 125255, 109)
    );
    assert_eq!(format!("{:.2}", s.defense_percent), "5.28");
    p.buffs.companion_health = true;
    assert_eq!(p.stats(&c).health, 126508);
}

#[test]
fn percentage_buffs_and_stims_change_their_intended_outputs() {
    let c = Catalog::load();
    let mut p = Character::default();
    p.buffs.companion_accuracy = false;
    assert_eq!(p.stats(&c).accuracy_white_percent, 100.0);
    p.buffs.discipline_accuracy = true;
    assert_eq!(p.stats(&c).accuracy_white_percent, 110.0);
    p.buffs.stim_accuracy = true;
    let s = p.stats(&c);
    assert_eq!(format!("{:.2}", s.accuracy_white_percent), "111.03");
    assert_eq!(s.buffed_critical, 109);
    assert_eq!(format!("{:.2}", s.critical_multiplier_percent), "51.57");
    let baseline = s.critical_chance_percent;
    p.buffs.class_critical = false;
    assert!((baseline - p.stats(&c).critical_chance_percent - 5.0).abs() < 1e-10);
    p.buffs.companion_critical = false;
    p.buffs.guild_critical = true;
    assert!((baseline - p.stats(&c).critical_chance_percent - 1.0).abs() < 1e-10);
    p.buffs.discipline_alacrity = true;
    p.buffs.guild_alacrity = true;
    assert_eq!(p.stats(&c).alacrity_percent, 8.0);
    assert_eq!(p.stats(&c).energy_regen, 5.4);
    p.buffs.datacron_mastery = false;
    p.buffs.datacron_endurance = false;
    assert_eq!(
        (p.stats(&c).buffed_mastery, p.stats(&c).buffed_endurance),
        (1208, 1087)
    );
}
