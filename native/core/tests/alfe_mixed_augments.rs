use std::{collections::BTreeMap, sync::atomic::AtomicBool, time::Instant};
use swtor_core::{alfe::*, Catalog, Character, Item, RawStats};

fn mixed(pair: [u32; 2]) -> BuildRequest {
    serde_json::from_value(serde_json::json!({
        "discipline": "Arsenal", "augments": {"split": pair}, "entity_helmet": true
    }))
    .expect("split augment requests must deserialize")
}

fn grades(catalog: &Catalog, character: &Character) -> BTreeMap<u32, usize> {
    let mut result = BTreeMap::new();
    for parent in character.equipment.iter().flatten() {
        for module in character
            .modifications
            .get(&parent.id)
            .into_iter()
            .flatten()
            .flatten()
        {
            let item = &catalog.items[module.item];
            if item.category == "augment" {
                *result.entry(item.rating).or_default() += 1;
            }
        }
    }
    result
}

#[test]
fn complete_arsenal_split_uses_seven_of_each_and_meets_floors() {
    let catalog = Catalog::load();
    let start = Instant::now();
    let c = assemble(&catalog, &mixed([300, 318])).unwrap();
    eprintln!("complete Arsenal split: {:?}", start.elapsed());
    assert!(c.equipment.iter().all(Option::is_some));
    assert_eq!(grades(&catalog, &c), BTreeMap::from([(300, 7), (318, 7)]));
    assert!(c.stats(&catalog).buffed_accuracy >= 2862);
    assert!(c.stats(&catalog).raw.alacrity >= 1193);
    let helmet = c.equipment[0].unwrap();
    assert_eq!(catalog.items[helmet.item].stats.accuracy, 0);
    assert!(c.modifications[&helmet.id]
        .iter()
        .flatten()
        .all(|m| catalog.items[m.item].stats.accuracy == 0));
}

#[test]
fn odd_split_counts_physical_sockets_and_orders_ratings() {
    let catalog = Catalog::load();
    let mut request = mixed([318, 300]);
    request.slots = Some(vec![0, 2, 9]);
    let c = assemble(&catalog, &request).unwrap();
    assert_eq!(grades(&catalog, &c), BTreeMap::from([(300, 1), (318, 2)]));
    request.augments = mixed([300, 318]).augments;
    assert_eq!(c, assemble(&catalog, &request).unwrap());
}

#[test]
fn invalid_split_never_substitutes_a_grade() {
    let catalog = Catalog::load();
    for pair in [[300, 300], [0, 318], [300, 999]] {
        let mut request = mixed(pair);
        request.slots = Some(vec![0, 9]);
        assert!(assemble(&catalog, &request).is_err(), "{pair:?}");
    }
}

#[test]
fn mixed_full_build_returns_best_available_when_a_floor_is_unreachable() {
    let catalog = Catalog::load();
    for accuracy in [true, false] {
        let mut request = mixed([300, 318]);
        if accuracy {
            request.accuracy_goal = Some(AccuracyGoal::Rating(1_000_000));
        } else {
            request.alacrity_goal = Some(1_000_000);
        }
        let c = assemble(&catalog, &request).unwrap();
        assert!(c.equipment.iter().all(Option::is_some));
        assert_eq!(grades(&catalog, &c), BTreeMap::from([(300, 7), (318, 7)]));
        assert!(
            if accuracy {
                c.stats(&catalog).buffed_accuracy
            } else {
                c.stats(&catalog).raw.alacrity
            } < 1_000_000
        );
        request.augments = Augments::Rating(318);
        assert!(assemble(&catalog, &request)
            .unwrap_err()
            .contains("floor is unreachable"));
    }
}

fn item(category: &str, rating: u32, accuracy: i64, critical: i64) -> Item {
    Item {
        name: format!("Test {category} {rating} {accuracy}"),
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
            accuracy,
            critical,
            ..RawStats::default()
        },
    }
}

#[test]
fn helmet_may_take_either_grade_to_achieve_the_optimum() {
    let catalog = Catalog {
        items: vec![
            item("helmet", 344, 0, 0),
            item("ear", 344, 0, 0),
            item("augment", 300, 100, 0),
            item("augment", 300, 0, 10),
            item("augment", 318, 200, 0),
            item("augment", 318, 0, 20),
        ],
    };
    for (target, helmet_grade, expected_critical) in
        [(100, 318, 20), (200, 300, 10), (300, 300, 10)]
    {
        let mut request = mixed([300, 318]);
        request.slots = Some(vec![0, 9]);
        request.stim = Some(Stim::Versatile);
        request.accuracy_goal = Some(AccuracyGoal::Rating(target));
        request.alacrity_goal = Some(0);
        let c = assemble(&catalog, &request).unwrap();
        let helmet = c.equipment[0].unwrap();
        let augment = c.modifications[&helmet.id][0].unwrap();
        assert_eq!(catalog.items[augment.item].rating, helmet_grade);
        assert_eq!(catalog.items[augment.item].stats.accuracy, 0);
        assert_eq!(c.stats(&catalog).buffed_accuracy, target.min(200));
        assert_eq!(c.stats(&catalog).buffed_critical, expected_critical);
    }
}

#[test]
fn split_uses_actual_socket_count_even_with_unaugmented_selected_gear() {
    let mut helmet = item("helmet", 344, 0, 0);
    helmet.components.clear();
    let catalog = Catalog {
        items: vec![
            helmet,
            item("ear", 344, 0, 0),
            item("augment", 300, 0, 10),
            item("augment", 318, 0, 20),
        ],
    };
    let mut request = mixed([300, 318]);
    request.slots = Some(vec![0, 9]);
    let c = assemble(&catalog, &request).unwrap();
    assert_eq!(grades(&catalog, &c), BTreeMap::from([(318, 1)]));
}

#[test]
fn split_rejects_an_impossible_helmet_assignment() {
    let catalog = Catalog {
        items: vec![
            item("helmet", 344, 0, 0),
            item("ear", 344, 0, 0),
            item("augment", 300, 100, 0),
            item("augment", 318, 200, 0),
        ],
    };
    let mut request = mixed([300, 318]);
    request.slots = Some(vec![0, 9]);
    assert!(assemble(&catalog, &request).is_err());
    request.slots = Some(vec![9]);
    let c = assemble(&catalog, &request).unwrap();
    assert_eq!(grades(&catalog, &c), BTreeMap::from([(318, 1)]));
}

#[test]
fn healer_and_tank_split_builds_preserve_role_stat_restrictions() {
    let catalog = Catalog::load();
    for discipline in ["Corruption", "Darkness"] {
        let mut request = mixed([300, 318]);
        request.discipline = discipline.into();
        let c = assemble(&catalog, &request).unwrap();
        assert!(c.equipment.iter().all(Option::is_some));
        assert_eq!(grades(&catalog, &c), BTreeMap::from([(300, 7), (318, 7)]));
        let stats = c.stats(&catalog);
        assert_eq!(stats.raw.accuracy, 0);
        if discipline == "Corruption" {
            assert!(stats.raw.alacrity >= 2182);
            assert_eq!(stats.raw.shield + stats.raw.absorb + stats.raw.defense, 0);
        } else {
            assert_eq!(stats.raw.alacrity + stats.raw.critical, 0);
        }
    }
}

#[test]
fn mixed_owned_refit_is_explicitly_rejected_without_mutating_current() {
    let current = Character::default();
    let result = refit(
        &Catalog::load(),
        &current,
        &mixed([300, 318]),
        &[],
        false,
        &AtomicBool::new(false),
    );
    assert_eq!(
        result.unwrap_err(),
        "Mixed augment ratings require a full rebuild"
    );
    assert_eq!(current, Character::default());
}
