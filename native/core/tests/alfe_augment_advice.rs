use std::sync::atomic::AtomicBool;
use swtor_core::{alfe::*, Catalog, Character, Item, RawStats};

fn item(category: &str, rating: u32, critical: i64) -> Item {
    Item {
        name: format!("Test {category} {rating} {critical}"),
        aliases: vec![],
        category: category.into(),
        quality: "gold".into(),
        icon: String::new(),
        rating,
        price: 1,
        statmodifiers: String::new(),
        secondarystat: 0,
        components: if category == "augment" {
            vec![]
        } else {
            vec!["augment".into()]
        },
        stats: RawStats {
            critical,
            ..RawStats::default()
        },
    }
}

fn fixture() -> (Catalog, Character, AugmentRequest) {
    let catalog = Catalog {
        items: vec![
            item("chest", 344, 0),
            item("gloves", 344, 0),
            item("waist", 344, 0),
            item("legs", 344, 0),
            item("augment", 300, 130),
            item("augment", 318, 162),
        ],
    };
    let mut c = Character::default();
    c.base.accuracy = 2862;
    c.base.alacrity = 2200;
    for index in 0..4 {
        let b = c.buy(&catalog, index).unwrap();
        let parent = c.inventory[b].unwrap();
        c.equip(&catalog, b).unwrap();
        let b = c.buy(&catalog, 4).unwrap();
        let module = c.inventory[b].unwrap();
        c.install_modification(&catalog, parent, b, module).unwrap();
    }
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.accuracy_goal = Some(AccuracyGoal::Rating(0));
    request.alacrity_goal = Some(0);
    request.stim = Some(Stim::None);
    let order = AugmentRequest {
        advice: AdviceRequest::new(request),
        target_rating: 318,
        quantity: AugmentQuantity::ExactReplacements(4),
    };
    (catalog, c, order)
}

#[test]
fn pve_upgrade_plans_reject_a_tier_with_only_expertise_augments() {
    let (mut catalog, current, request) = fixture();
    catalog.items.iter_mut().filter(|item| item.rating == request.target_rating)
        .for_each(|item| item.stats.expertise = 200);
    let result = plan_augments(&catalog, &current, &request, &AtomicBool::new(false));
    assert!(result.unwrap_err().contains("rating is not available"));
}

#[test]
fn four_catalog_upgrades_replay_two_and_four_with_real_deltas() {
    let (catalog, c, request) = fixture();
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    let result = &report.options[0];
    assert_eq!(result.replacements, 4);
    assert_eq!(result.option.purchases, 4);
    assert_eq!(result.safe_prefix_replacements, vec![1, 2, 3, 4]);
    let two = replay_stages(&catalog, &c, &result.option, 2).unwrap();
    let four = replay_stages(&catalog, &c, &result.option, 4).unwrap();
    assert_eq!(
        two.stats(&catalog).raw.critical - c.stats(&catalog).raw.critical,
        64
    );
    assert_eq!(
        four.stats(&catalog).raw.critical - c.stats(&catalog).raw.critical,
        128
    );
    assert_eq!(four.equipment, c.equipment);
    assert_eq!(four.buffs, c.buffs);
    assert_eq!(result.option.character, four);
}

#[test]
fn purchase_cap_counts_owned_installations_separately_and_keeps_mixed_augments() {
    let (catalog, mut c, mut request) = fixture();
    c.buy(&catalog, 5).unwrap();
    request.quantity = AugmentQuantity::NewPurchases(2);
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    let paid = report
        .options
        .iter()
        .find(|r| r.option.purchases == 2)
        .unwrap();
    assert_eq!(paid.replacements, 3);
    assert_eq!(paid.owned_installations, 1);
    assert_eq!(
        paid.option.stats.raw.critical - c.stats(&catalog).raw.critical,
        96
    );
    assert!(report
        .options
        .iter()
        .any(|r| r.option.purchases == 0 && r.replacements == 1));
    let final_c = replay_stages(&catalog, &c, &paid.option, paid.option.stages.len()).unwrap();
    request.quantity = AugmentQuantity::ExactReplacements(2);
    let report = plan_augments(&catalog, &final_c, &request, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.eligible_sockets, 1);
    assert!(
        report.options.is_empty(),
        "installed 318s are not reinstallations"
    );
}

fn pair_fixture() -> (Catalog, Character, AugmentRequest) {
    let mut catalog = Catalog {
        items: vec![
            item("chest", 344, 0),
            item("ear", 344, 0),
            item("augment", 300, 0),
            item("augment", 300, 0),
            item("augment", 318, 0),
            item("augment", 318, 0),
        ],
    };
    catalog.items[0].stats.alacrity = 50;
    catalog.items[1].stats.accuracy = 50;
    catalog.items[2].stats.accuracy = 130;
    catalog.items[3].stats.alacrity = 130;
    catalog.items[4].stats.accuracy = 162;
    catalog.items[5].stats.alacrity = 162;
    let mut c = Character::default();
    c.base.accuracy = 2862 + 20 - 180;
    c.base.alacrity = 2182 + 20 - 180;
    for i in 0..2 {
        let b = c.buy(&catalog, i).unwrap();
        let parent = c.inventory[b].unwrap();
        c.equip(&catalog, b).unwrap();
        let b = c.buy(&catalog, i + 2).unwrap();
        let module = c.inventory[b].unwrap();
        c.install_modification(&catalog, parent, b, module).unwrap();
    }
    let mut advice = AdviceRequest::new(BuildRequest::for_discipline("Vengeance"));
    advice.request.stim = Some(Stim::None);
    advice.request.alacrity_reserve = Some(AlacrityReserve::None);
    (
        catalog,
        c,
        AugmentRequest {
            advice,
            target_rating: 318,
            quantity: AugmentQuantity::ExactReplacements(2),
        },
    )
}

#[test]
fn coupled_cross_stat_upgrade_exposes_only_the_safe_pair() {
    let (catalog, c, request) = pair_fixture();
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    let result = &report.options[0];
    assert_eq!(result.safe_prefix_replacements, vec![2]);
    assert_eq!(
        result.option.stats.buffed_accuracy - report.goals.accuracy_floor,
        52
    );
    assert_eq!(
        result.option.stats.alacrity - report.goals.alacrity_floor,
        52
    );
    let actions = &result.option.stages[0].actions;
    for action in actions {
        let single =
            build_advice_option(&catalog, &c, &result.option.order, &[action.clone()]).unwrap();
        assert!(!single.reached);
        assert!(single.accuracy_shortfall == 110.0 || single.alacrity_shortfall == 110);
        assert!(single.stages.is_empty());
    }
    assert_eq!(
        replay_stages(&catalog, &c, &result.option, 1).unwrap(),
        result.option.character
    );
    assert!(replay_stages(&catalog, &result.option.character, &result.option, 1).is_err());
}

#[test]
fn initially_missing_thresholds_group_until_recovered_and_impossible_has_no_stages() {
    let (catalog, mut c, request) = pair_fixture();
    c.base.accuracy -= 30;
    c.base.alacrity -= 30;
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    let result = &report.options[0];
    assert!(result.option.reached);
    assert_eq!(result.safe_prefix_replacements, vec![2]);
    c.base.accuracy -= 1000;
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    assert!(report
        .options
        .iter()
        .all(|o| !o.option.reached && o.option.stages.is_empty()));
    assert!(!report.diagnostics.is_empty());
}

#[test]
fn zero_counts_locked_sockets_full_bag_and_empty_budget_are_real_constraints() {
    let (catalog, mut c, mut request) = fixture();
    for quantity in [
        AugmentQuantity::ExactReplacements(0),
        AugmentQuantity::UpToReplacements(0),
    ] {
        request.quantity = quantity;
        let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.options[0].option.character, c);
        assert_eq!(report.options[0].replacements, 0);
    }
    let owned_bag = c.buy(&catalog, 5).unwrap();
    let owned = c.inventory[owned_bag].unwrap();
    request.quantity = AugmentQuantity::NewPurchases(0);
    request.advice.locked_slots = vec![2];
    let locked = c.modifications[&c.equipment[2].unwrap().id].clone();
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.options[0].owned_installations, 1);
    assert_eq!(report.options[0].option.purchases, 0);
    assert_eq!(
        report.options[0].option.character.modifications[&c.equipment[2].unwrap().id],
        locked
    );
    assert!(report.options[0]
        .option
        .character
        .modifications
        .values()
        .flatten()
        .any(|o| *o == Some(owned)));
    request.quantity = AugmentQuantity::ExactReplacements(4);
    assert!(
        plan_augments(&catalog, &c, &request, &AtomicBool::new(false))
            .unwrap()
            .options
            .is_empty()
    );
    request.advice.locked_slots.clear();
    request.quantity = AugmentQuantity::NewPurchases(4);
    c.balance = 0;
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    assert!(report.funds_rejections > 0);
    assert!(report.options.iter().all(|o| o.option.purchases == 0));
    c.balance = 1_000_000;
    while c.inventory.iter().any(Option::is_none) {
        c.buy(&catalog, 0).unwrap();
    }
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    assert!(report.capacity_rejections > 0);
    assert_eq!(report.options[0].option.character, c);
}

#[test]
fn bound_bag_augment_is_owned_and_duplicate_equipment_categories_stay_distinct() {
    let (mut catalog, mut c, mut request) = fixture();
    catalog.items.push(item("relic", 344, 0));
    catalog.items[6].name = "Test Focused Retribution".into();
    catalog.items.push(item("relic", 344, 0));
    catalog.items[7].name = "Test Serendipitous Assault".into();
    for i in 6..8 {
        let b = c.buy(&catalog, i).unwrap();
        let parent = c.inventory[b].unwrap();
        c.equip(&catalog, b).unwrap();
        let b = c.buy(&catalog, 4).unwrap();
        let module = c.inventory[b].unwrap();
        c.install_modification(&catalog, parent, b, module).unwrap();
    }
    for _ in 0..2 {
        let b = c.buy(&catalog, 0).unwrap();
        let parent = c.inventory[b].unwrap();
        let b = c.buy(&catalog, 5).unwrap();
        let module = c.inventory[b].unwrap();
        c.install_modification(&catalog, parent, b, module).unwrap();
    }
    request.advice.request.slots = Some(vec![12, 13]);
    request.quantity = AugmentQuantity::ExactReplacements(2);
    request.advice.limits.max_purchases = 0;
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    let result = &report.options[0];
    assert_eq!(result.option.changed_slots, vec![12, 13]);
    assert_eq!(result.owned_installations, 2);
    assert_eq!(result.option.purchases, 0);
    assert_eq!(
        replay_stages(&catalog, &c, &result.option, result.option.stages.len()).unwrap(),
        result.option.character
    );
}

#[test]
fn real_catalog_fourteen_upgrades_are_bounded_and_do_not_rebuy_installed_targets() {
    let catalog = Catalog::load();
    let mut build = BuildRequest::for_discipline("Vengeance");
    build.augments = Augments::Rating(300);
    let mut c = assemble(&catalog, &build).unwrap();
    let old = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.rating == 300 && i.stats.critical == 130)
        .unwrap();
    let new = catalog
        .items
        .iter()
        .find(|i| i.category == "augment" && i.rating == 318 && i.stats.critical == 162)
        .unwrap();
    assert_eq!(new.stats.critical - catalog.items[old].stats.critical, 32);
    c.base.accuracy += 10_000;
    c.base.alacrity += 10_000;
    for parent in c.equipment.into_iter().flatten() {
        let socket = catalog.items[parent.item]
            .components
            .iter()
            .position(|s| s == "augment")
            .unwrap();
        c.extract_modification(&catalog, parent, socket).unwrap();
        let b = c.buy(&catalog, old).unwrap();
        let module = c.inventory[b].unwrap();
        c.install_modification(&catalog, parent, b, module).unwrap();
    }
    let mut request = AugmentRequest {
        advice: AdviceRequest::new(build),
        target_rating: 318,
        quantity: AugmentQuantity::ExactReplacements(14),
    };
    let start = std::time::Instant::now();
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    eprintln!(
        "14 real upgrades: {:?}, {} states",
        start.elapsed(),
        report.inspected_states
    );
    let result = &report.options[0];
    assert_eq!(result.replacements, 14);
    assert_eq!(
        result.option.stats.raw.critical - c.stats(&catalog).raw.critical,
        14 * 32
    );
    assert_eq!(result.option.character.equipment, c.equipment);
    assert_eq!(result.option.character.buffs, c.buffs);
    assert_eq!(
        replay_stages(&catalog, &c, &result.option, 14).unwrap(),
        result.option.character
    );
    for (count, delta) in [(2, 64), (4, 128)] {
        let partial = replay_stages(&catalog, &c, &result.option, count).unwrap();
        assert_eq!(
            partial.stats(&catalog).raw.critical - c.stats(&catalog).raw.critical,
            delta
        );
        assert_eq!(
            partial.stats(&catalog).raw.accuracy,
            c.stats(&catalog).raw.accuracy
        );
        assert_eq!(
            partial.stats(&catalog).raw.alacrity,
            c.stats(&catalog).raw.alacrity
        );
    }
    request.quantity = AugmentQuantity::NewPurchases(14);
    let second = plan_augments(
        &catalog,
        &result.option.character,
        &request,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(second.eligible_sockets, 0);
    assert_eq!(second.options[0].replacements, 0);
    request.quantity = AugmentQuantity::UpToReplacements(4);
    request.advice.locked_slots = vec![0];
    let locked = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    let best = &locked.options[0].option;
    let helmet = c.equipment[0].unwrap();
    assert_eq!(
        best.character.modifications.get(&helmet.id),
        c.modifications.get(&helmet.id)
    );
    for parent in c.equipment.into_iter().flatten() {
        for (socket, category) in catalog.items[parent.item].components.iter().enumerate() {
            if category != "augment" {
                assert_eq!(
                    best.character.modifications[&parent.id][socket],
                    c.modifications[&parent.id][socket]
                );
            }
        }
    }
    let new_index = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.rating == 318 && i.stats.critical == 162)
        .unwrap();
    for _ in 0..14 {
        c.buy(&catalog, new_index).unwrap();
    }
    request.quantity = AugmentQuantity::ExactReplacements(14);
    request.advice.locked_slots.clear();
    request.advice.limits.max_purchases = 0;
    let all_owned = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    assert!(
        !all_owned.options.is_empty(),
        "14 identical owned copies must fit the normal search budget"
    );
    assert_eq!(all_owned.options[0].owned_installations, 14);
    assert_eq!(all_owned.options[0].option.purchases, 0);
}

#[test]
fn two_socket_orders_match_an_independent_complete_transaction_oracle() {
    let (mut catalog, mut c, mut request) = pair_fixture();
    catalog.items.push(item("augment", 318, 162));
    c.base.accuracy += 130;
    request.advice.limits.beam_width = 256;
    request.advice.request.dps_priority = Some(DpsPriority::Accuracy);
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    assert!(report.search_complete);
    let observed = &report.options[0].option;
    for slots in [[2, 9], [9, 2]] {
        let mut results = Vec::new();
        for first in 4..7 {
            for second in 4..7 {
                let mut trial = c.clone();
                let mut actions = Vec::new();
                for (slot, index) in slots.into_iter().zip([first, second]) {
                    let parent = trial.equipment[slot].unwrap();
                    let b = trial.buy(&catalog, index).unwrap();
                    let module = trial.inventory[b].unwrap();
                    trial.extract_modification(&catalog, parent, 0).unwrap();
                    let b = trial
                        .inventory
                        .iter()
                        .position(|o| *o == Some(module))
                        .unwrap();
                    trial
                        .install_modification(&catalog, parent, b, module)
                        .unwrap();
                    actions.push(AdviceAction::ReplaceModule {
                        parent,
                        socket: 0,
                        source: AdviceSource::Buy(index),
                    });
                }
                let stats = trial.stats(&catalog);
                if stats.buffed_accuracy >= 2862 && stats.alacrity >= 2182 {
                    let option =
                        build_advice_option(&catalog, &c, &observed.order, &actions).unwrap();
                    assert!(option.reached);
                    assert_eq!(
                        replay_stages(&catalog, &c, &option, option.stages.len()).unwrap(),
                        trial
                    );
                    results.push((
                        stats.buffed_accuracy - 2862,
                        stats.alacrity - 2182,
                        -stats.buffed_critical,
                    ));
                }
            }
        }
        let optimum = results.into_iter().min().unwrap();
        assert_eq!(
            (
                observed.stats.buffed_accuracy - 2862,
                observed.stats.alacrity - 2182,
                -observed.stats.buffed_critical
            ),
            optimum
        );
    }
}

#[test]
fn invalid_rating_conflicting_buffs_and_bounded_search_are_explicit() {
    let (catalog, c, mut request) = fixture();
    request.target_rating = 319;
    assert!(
        plan_augments(&catalog, &c, &request, &AtomicBool::new(false))
            .unwrap_err()
            .contains("catalog")
    );
    request.target_rating = 318;
    request.advice.request.stim = Some(Stim::Proficient);
    assert!(
        plan_augments(&catalog, &c, &request, &AtomicBool::new(false))
            .unwrap_err()
            .contains("buffs")
    );
    request.advice.request.stim = Some(Stim::None);
    request.quantity = AugmentQuantity::NewPurchases(4);
    request.advice.limits.max_states = 1;
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    assert!(!report.search_complete);
    assert_eq!(report.inspected_states, 1);
    assert!(!report.diagnostics.is_empty());
    for result in report.options {
        assert_eq!(
            replay_stages(&catalog, &c, &result.option, result.option.stages.len()).unwrap(),
            result.option.character
        );
    }
    assert!(plan_augments(&catalog, &c, &request, &AtomicBool::new(true)).is_err());
}

#[test]
fn matching_preference_includes_non_augment_shell_modules() {
    let (mut catalog, mut c, request) = pair_fixture();
    for (index, slot) in [(0, 2), (1, 9)] {
        let parent = c.equipment[slot].unwrap();
        let mut enhancement = item("enhancement", 344, 0);
        enhancement.components.clear();
        enhancement.stats = catalog.items[index].stats;
        catalog.items[index].stats = RawStats::default();
        catalog.items[index].components.push("enhancement".into());
        c.modifications.get_mut(&parent.id).unwrap().push(None);
        let index = catalog.items.len();
        catalog.items.push(enhancement);
        let b = c.buy(&catalog, index).unwrap();
        let module = c.inventory[b].unwrap();
        c.install_modification(&catalog, parent, b, module).unwrap();
    }
    let report = plan_augments(&catalog, &c, &request, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.options[0].safe_prefix_replacements, vec![2]);
    for parent in c.equipment.into_iter().flatten() {
        assert_eq!(
            report.options[0].option.character.modifications[&parent.id][1],
            c.modifications[&parent.id][1]
        );
    }
}
