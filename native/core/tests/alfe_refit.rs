use std::sync::atomic::AtomicBool;
use swtor_core::{alfe::*, Catalog, Character, Item, RawStats};

fn item(category: &str, accuracy: i64, alacrity: i64, price: u64) -> Item {
    Item {
        name: format!("Test {category} {accuracy} {alacrity}"),
        aliases: vec![],
        category: category.into(),
        quality: "gold".into(),
        icon: String::new(),
        rating: 344,
        price,
        statmodifiers: String::new(),
        components: vec![],
        secondarystat: 0,
        stats: RawStats {
            accuracy,
            alacrity,
            ..RawStats::default()
        },
    }
}
fn request() -> BuildRequest {
    let mut r = BuildRequest::for_discipline("Vengeance");
    r.entity_helmet = Some(true);
    r.stim = Some(Stim::Versatile);
    r
}

#[test]
fn no_op_keeps_real_identity_inventory_and_balance() {
    let catalog = Catalog::load();
    let current = assemble(&catalog, &request()).unwrap();
    let result = refit(
        &catalog,
        &current,
        &request(),
        &[0, 10, 11],
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(result.reached);
    assert_eq!(result.character, current);
    assert_eq!(result.cost, 0);
    assert!(result.changed_slots.is_empty());
    assert!(result.search_complete);
}

#[test]
fn reuses_real_bag_copy_and_retains_displaced_item() {
    let catalog = Catalog {
        items: vec![item("chest", 0, 2182, 20), item("chest", 2862, 2182, 100)],
    };
    let mut c = Character::default();
    let first = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, first).unwrap();
    let old = c.equipment[2].unwrap();
    let bag = c.buy(&catalog, 1).unwrap();
    let replacement = c.inventory[bag].unwrap();
    c.balance = 0;
    let before = c.clone();
    let result = refit(&catalog, &c, &request(), &[], true, &AtomicBool::new(false)).unwrap();
    assert!(result.reached, "{:?}", result);
    assert_eq!(result.cost, 0);
    assert_eq!(result.character.equipment[2], Some(replacement));
    assert!(result.character.inventory.contains(&Some(old)));
    assert_eq!(c, before);
}

#[test]
fn locks_return_actual_shortfall_and_cancel_is_error() {
    let catalog = Catalog {
        items: vec![item("chest", 0, 2182, 20), item("chest", 2862, 2182, 100)],
    };
    let mut c = Character::default();
    let bag = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, bag).unwrap();
    let first = refit(
        &catalog,
        &c,
        &request(),
        &(0..14).collect::<Vec<_>>(),
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(!first.reached);
    assert_eq!(first.character.equipment, c.equipment);
    assert_eq!(first.accuracy_shortfall, 2862.0);
    assert_eq!(
        first,
        refit(
            &catalog,
            &c,
            &request(),
            &(0..14).collect::<Vec<_>>(),
            true,
            &AtomicBool::new(false)
        )
        .unwrap()
    );
    assert!(
        refit(&catalog, &c, &request(), &[], true, &AtomicBool::new(true))
            .unwrap_err()
            .contains("cancel")
    );
}

#[test]
fn cheapest_and_fewest_touched_slots_are_distinct_objectives() {
    let mut chest = item("chest", 0, 2182, 20);
    chest.components = vec!["augment".into()];
    let mut ear = item("ear", 0, 0, 20);
    ear.components = vec!["augment".into()];
    let catalog = Catalog {
        items: vec![
            chest,
            ear,
            item("chest", 2862, 2182, 10),
            item("augment", 1431, 0, 1),
        ],
    };
    let mut c = Character::default();
    for i in [0, 1] {
        let b = c.buy(&catalog, i).unwrap();
        c.equip(&catalog, b).unwrap();
    }
    let default = refit(
        &catalog,
        &c,
        &request(),
        &[],
        false,
        &AtomicBool::new(false),
    )
    .unwrap();
    let cheap = refit(&catalog, &c, &request(), &[], true, &AtomicBool::new(false)).unwrap();
    assert!(default.reached && cheap.reached);
    assert_eq!((default.changed_slots.len(), default.cost), (1, 10));
    assert_eq!((cheap.changed_slots.len(), cheap.cost), (2, 2));
}

#[test]
fn rearranges_real_augment_and_never_uses_a_locked_donor() {
    let mut helmet = item("helmet", 0, 0, 1);
    helmet.components = vec!["augment".into()];
    let mut chest = item("chest", 0, 2182, 1);
    chest.components = vec!["augment".into()];
    let catalog = Catalog {
        items: vec![helmet, chest, item("augment", 2862, 0, 1)],
    };
    let mut c = Character::default();
    for i in [0, 1] {
        let b = c.buy(&catalog, i).unwrap();
        c.equip(&catalog, b).unwrap();
    }
    let b = c.buy(&catalog, 2).unwrap();
    let augment = c.inventory[b].unwrap();
    c.install_modification(&catalog, c.equipment[0].unwrap(), b, augment)
        .unwrap();
    c.balance = 0;
    let free = refit(&catalog, &c, &request(), &[], true, &AtomicBool::new(false)).unwrap();
    assert!(free.reached, "{:?}", free.diagnostics);
    assert_eq!(free.cost, 0);
    assert_eq!(
        free.character.modifications[&c.equipment[2].unwrap().id][0],
        Some(augment)
    );
    assert_eq!(
        free.character
            .item_stats(&catalog, free.character.equipment[0].unwrap())
            .accuracy,
        0
    );
    let locked = refit(
        &catalog,
        &c,
        &request(),
        &[0],
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(!locked.reached);
    assert!(locked.constraint_violations > 0);
    assert_eq!(locked.character.equipment[0], c.equipment[0]);
    assert_eq!(
        locked.character.modifications[&c.equipment[0].unwrap().id],
        c.modifications[&c.equipment[0].unwrap().id]
    );
}

#[test]
fn real_deficit_refit_preserves_locked_mask_implants_and_all_owned_ids() {
    let catalog = Catalog::load();
    let mut c = assemble(&catalog, &request()).unwrap();
    let mask_index = catalog
        .items
        .iter()
        .position(|item| item.name == "Crest of the Dread Master")
        .unwrap();
    let previous_helmet = c.equipment[0].unwrap();
    c.unequip(&catalog, 0).unwrap();
    let b = c.buy(&catalog, mask_index).unwrap();
    c.equip(&catalog, b).unwrap();
    let mask = c.equipment[0].unwrap();
    for category in ["armoring", "mod", "enhancement"] {
        let index = catalog
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                i.category == category
                    && i.rating <= 344
                    && i.stats.accuracy == 0
                    && i.stats.alacrity == 0
                    && i.stats.defense == 0
                    && i.stats.shield == 0
                    && i.stats.absorb == 0
            })
            .max_by_key(|(_, i)| (i.rating, i.stats.critical))
            .unwrap()
            .0;
        let b = c.buy(&catalog, index).unwrap();
        let m = c.inventory[b].unwrap();
        c.install_modification(&catalog, mask, b, m).unwrap();
    }
    if c.modifications
        .get(&previous_helmet.id)
        .is_some_and(|s| s[0].is_some())
    {
        let b = c
            .extract_modification(&catalog, previous_helmet, 0)
            .unwrap();
        let m = c.inventory[b].unwrap();
        c.install_modification(&catalog, mask, b, m).unwrap();
    }
    // Remove one accuracy augment to make a real default build miss its floor.
    let (parent, socket) = c
        .equipment
        .iter()
        .flatten()
        .find_map(|p| {
            c.modifications
                .get(&p.id)?
                .iter()
                .enumerate()
                .find(|(_, m)| m.is_some_and(|m| catalog.items[m.item].stats.accuracy > 0))
                .map(|(s, _)| (*p, s))
        })
        .unwrap();
    let bag = c.extract_modification(&catalog, parent, socket).unwrap();
    let module = c.inventory[bag].unwrap();
    assert!(c.stats(&catalog).buffed_accuracy < 2862);
    let before = c.clone();
    let result = refit(
        &catalog,
        &c,
        &request(),
        &[0, 10, 11],
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(result.reached, "{:?}", result);
    assert_eq!(result.cost, c.balance - result.character.balance);
    for slot in [0, 10, 11] {
        let owned = c.equipment[slot].unwrap();
        assert_eq!(result.character.equipment[slot], Some(owned));
        assert_eq!(
            result.character.modifications.get(&owned.id),
            c.modifications.get(&owned.id)
        );
    }
    assert!(result
        .character
        .modifications
        .values()
        .flatten()
        .any(|m| *m == Some(module)));
    let ids = |c: &Character| {
        let mut ids = c
            .inventory
            .iter()
            .chain(c.equipment.iter())
            .flatten()
            .chain(c.modifications.values().flatten().flatten())
            .map(|o| o.id)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    };
    let remaining = ids(&result.character);
    assert!(ids(&c).iter().all(|id| remaining.contains(id)));
    assert_eq!(c, before);
}

#[test]
fn real_single_owned_augment_repair_stops_at_proven_zero_cost_optimum() {
    let catalog = Catalog::load();
    let mut c = assemble(&catalog, &request()).unwrap();
    let (parent, socket) = c
        .equipment
        .iter()
        .flatten()
        .find_map(|p| {
            c.modifications
                .get(&p.id)?
                .iter()
                .enumerate()
                .find(|(_, m)| m.is_some_and(|m| catalog.items[m.item].stats.accuracy > 0))
                .map(|(s, _)| (*p, s))
        })
        .unwrap();
    c.extract_modification(&catalog, parent, socket).unwrap();
    let result = refit(
        &catalog,
        &c,
        &request(),
        &[0, 10, 11],
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(result.reached && result.search_complete);
    assert_eq!(result.cost, 0);
    assert_eq!(result.changed_slots.len(), 1);
    assert!(result.inspected_states < 1000);
}

#[test]
fn explicit_ratings_apply_to_existing_owned_copies_and_locks() {
    let mut old = item("chest", 2862, 2182, 1);
    old.rating = 340;
    old.components = vec!["augment".into()];
    let mut augment = item("augment", 0, 0, 1);
    augment.rating = 286;
    let mut upgraded = old.clone();
    upgraded.rating = 344;
    let catalog = Catalog {
        items: vec![old, upgraded, augment],
    };
    let mut c = Character::default();
    let b = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, b).unwrap();
    let mut r = request();
    r.rating = Some(344);
    let result = refit(&catalog, &c, &r, &[2], true, &AtomicBool::new(false)).unwrap();
    assert!(!result.reached && result.constraint_violations > 0);
    let result = refit(&catalog, &c, &r, &[], true, &AtomicBool::new(false)).unwrap();
    assert!(result.reached);
    assert_eq!(result.character.equipment[2].unwrap().item, 1);
    let b = c.buy(&catalog, 2).unwrap();
    let m = c.inventory[b].unwrap();
    c.install_modification(&catalog, c.equipment[2].unwrap(), b, m)
        .unwrap();
    r.rating = None;
    r.augments = Augments::Rating(318);
    assert!(
        !refit(&catalog, &c, &r, &[], true, &AtomicBool::new(false))
            .unwrap()
            .reached
    );
}

#[test]
fn insufficient_budget_is_a_nonfulfilled_result_and_bad_input_is_an_error() {
    let catalog = Catalog {
        items: vec![item("chest", 0, 2182, 20), item("chest", 2862, 2182, 100)],
    };
    let mut c = Character::default();
    let b = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, b).unwrap();
    c.balance = 99;
    let result = refit(&catalog, &c, &request(), &[], true, &AtomicBool::new(false)).unwrap();
    assert!(!result.reached);
    assert_eq!(result.cost, 0);
    assert_eq!(result.character.equipment, c.equipment);
    assert!(result.funds_rejections > 0);
    assert_eq!(result.capacity_rejections, 0);
    assert!(refit(
        &catalog,
        &c,
        &request(),
        &[14],
        false,
        &AtomicBool::new(false)
    )
    .is_err());
    c.modifications
        .insert(c.equipment[2].unwrap().id, vec![None]);
    assert!(refit(
        &catalog,
        &c,
        &request(),
        &[],
        false,
        &AtomicBool::new(false)
    )
    .is_err());
}

#[test]
fn current_guild_and_stim_are_preserved_and_explicit_gcd_uses_real_passives() {
    let catalog = Catalog {
        items: vec![item("chest", 2598, 595, 1)],
    };
    let mut c = Character::default();
    let b = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, b).unwrap();
    c.buffs.guild_alacrity = true;
    c.buffs.stim_accuracy = true;
    let r = BuildRequest::for_discipline("Vengeance");
    let result = refit(&catalog, &c, &r, &[2], true, &AtomicBool::new(false)).unwrap();
    assert!(result.reached);
    assert_eq!(result.character, c);
    let mut fast = r;
    fast.gcd = Some(GcdTarget::Fast);
    let result = refit(
        &catalog,
        &c,
        &fast,
        &(0..14).collect::<Vec<_>>(),
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(!result.reached);
    assert_eq!(result.alacrity_shortfall, 3409 - 595);
}

#[test]
fn full_inventory_reports_actual_capacity_rejections_separately() {
    let catalog = Catalog {
        items: vec![
            item("chest", 0, 2182, 20),
            item("chest", 2862, 2182, 100),
            item("unused", 0, 0, 0),
        ],
    };
    let mut c = Character::default();
    let b = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, b).unwrap();
    while c.inventory.iter().any(Option::is_none) {
        c.buy(&catalog, 2).unwrap();
    }
    let result = refit(&catalog, &c, &request(), &[], true, &AtomicBool::new(false)).unwrap();
    assert!(!result.reached);
    assert!(result.capacity_rejections > 0);
    assert_eq!(result.funds_rejections, 0);
    assert_eq!(result.character.equipment, c.equipment);
    assert_eq!(result.character.inventory, c.inventory);
    assert_eq!(result.character.balance, c.balance);
}

#[test]
fn bag_copy_of_same_shell_can_have_better_actual_socketed_stats() {
    let mut shell = item("chest", 0, 2182, 1);
    shell.components = vec!["augment".into()];
    let catalog = Catalog {
        items: vec![shell, item("augment", 2862, 0, 1)],
    };
    let mut c = Character::default();
    let b = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, b).unwrap();
    let b = c.buy(&catalog, 0).unwrap();
    let better = c.inventory[b].unwrap();
    let b = c.buy(&catalog, 1).unwrap();
    let module = c.inventory[b].unwrap();
    c.install_modification(&catalog, better, b, module).unwrap();
    c.balance = 0;
    let result = refit(&catalog, &c, &request(), &[], true, &AtomicBool::new(false)).unwrap();
    assert!(result.reached && result.search_complete);
    assert_eq!(result.cost, 0);
    assert_eq!(result.changed_slots, vec![2]);
    assert!(result
        .character
        .modifications
        .values()
        .flatten()
        .any(|m| *m == Some(module)));
}
#[test]
fn refit_uses_the_actual_companion_accuracy_bonus() {
    let catalog = Catalog {
        items: vec![item("chest", 3253, 2182, 1), item("chest", 3254, 2182, 1)],
    };
    let mut c = Character::default();
    c.buffs.companion_accuracy = false;
    let bag = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, bag).unwrap();
    let mut r = request();
    r.stim = Some(Stim::Versatile);
    let result = refit(&catalog, &c, &r, &[], false, &AtomicBool::new(false)).unwrap();
    assert!(result.reached);
    assert_eq!(result.stats.buffed_accuracy, 3254);
    assert!(result.stats.accuracy_white_percent >= 110.0);
}

#[test]
fn archived_owned_piece_may_stay_locked_but_is_never_reacquired() {
    let mut catalog = Catalog {
        items: vec![item("chest", 2862, 2182, 1)],
    };
    let mut c = Character::default();
    let bag = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, bag).unwrap();
    catalog.items[0].name = "Rakata Retired Chest".into();
    let result = refit(
        &catalog,
        &c,
        &request(),
        &[2],
        false,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(result.reached);
    assert_eq!(result.character.equipment, c.equipment);
    let owned = c.equipment[2].unwrap();
    c.unequip(&catalog, 2).unwrap();
    let result = refit(
        &catalog,
        &c,
        &request(),
        &[],
        false,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(!result.reached);
    assert!(result
        .character
        .inventory
        .iter()
        .flatten()
        .any(|o| *o == owned));
}
