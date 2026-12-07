use std::sync::atomic::AtomicBool;
use swtor_core::{alfe::*, Catalog, Character, Item, RawStats};

fn item(category: &str, accuracy: i64, alacrity: i64, critical: i64, price: u64) -> Item {
    Item {
        name: format!("Test {category} {accuracy} {alacrity} {critical}"),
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
            critical,
            ..RawStats::default()
        },
    }
}

fn qualified() -> (Catalog, Character, BuildRequest) {
    let catalog = Catalog {
        items: vec![
            item("chest", 2862, 2400, 0, 20),
            item("chest", 2862, 2200, 200, 30),
            item("chest", 2862, 2200, 300, 40),
        ],
    };
    let mut c = Character::default();
    let b = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, b).unwrap();
    c.buy(&catalog, 1).unwrap();
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.stim = Some(Stim::None);
    (catalog, c, request)
}

#[test]
fn qualified_gear_still_explores_critical_improvements() {
    let (catalog, c, request) = qualified();
    let order = AdviceRequest::new(request.clone());
    let result = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    let owned = result
        .options
        .iter()
        .find(|o| o.kind == AdviceKind::OwnedOnly)
        .unwrap();
    assert!(owned.reached);
    assert!(owned.stats.raw.critical > c.stats(&catalog).raw.critical);
    assert_eq!(owned.character.equipment[2], c.inventory[0]);
    assert_eq!(owned.cost, 0);
    assert_eq!(
        replay_stages(&catalog, &c, owned, owned.stages.len()).unwrap(),
        owned.character
    );
    assert_eq!(
        refit(&catalog, &c, &request, &[], false, &AtomicBool::new(false))
            .unwrap()
            .character,
        c
    );
}

fn oracle() -> (Catalog, Character, AdviceRequest) {
    let mut catalog = Catalog {
        items: vec![
            item("chest", 2862, 2600, 100, 1),
            item("chest", 2862, 2400, 300, 10),
            item("chest", 2862, 2182, 518, 21),
        ],
    };
    for (i, item) in catalog.items.iter_mut().enumerate() {
        item.rating = 380;
        item.name = format!(
            "Kalikoran Decimator's Test {i}{}",
            if i == 2 { " (Critical)" } else { "" }
        );
    }
    let mut c = Character::default();
    let b = c.buy(&catalog, 0).unwrap();
    c.equip(&catalog, b).unwrap();
    c.buy(&catalog, 1).unwrap();
    let mut order = AdviceRequest::new(BuildRequest::for_discipline("Watchman"));
    order.request.slots = Some(vec![2]);
    order.limits.max_edits = 1;
    order.limits.max_stat_changes = 1;
    (catalog, c, order)
}

#[test]
fn tiny_catalog_matches_all_owned_stock_and_paid_choices() {
    let (catalog, c, order) = oracle();
    let report = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    let free = report
        .options
        .iter()
        .find(|o| o.kind == AdviceKind::OwnedOnly)
        .unwrap();
    let paid = report
        .options
        .iter()
        .find(|o| o.kind == AdviceKind::Conversions)
        .unwrap();
    assert_eq!(
        (
            free.stats.raw.critical,
            free.cost,
            free.purchases,
            free.stat_changes
        ),
        (300, 0, 0, 0)
    );
    assert_eq!(
        (
            paid.stats.raw.critical,
            paid.cost,
            paid.purchases,
            paid.stat_changes
        ),
        (518, 21, 1, 1)
    );
    assert_eq!(free.character.equipment[2], c.inventory[0]);
    for option in &report.options {
        assert_eq!(option.stats, option.character.stats(&catalog));
        assert_eq!(
            replay_stages(&catalog, &c, option, option.stages.len()).unwrap(),
            option.character
        );
    }
    // Independent one-slot enumeration: every candidate is one real equip.
    let stats: Vec<_> = (0..3).map(|i| catalog.items[i].stats.critical).collect();
    assert_eq!(paid.stats.raw.critical, *stats.iter().max().unwrap());
    let mut no_conversion = order.clone();
    no_conversion.limits.max_stat_changes = 0;
    let report = analyze_gear(&catalog, &c, &no_conversion, &AtomicBool::new(false)).unwrap();
    assert!(report.options.iter().all(|o| o.stat_changes == 0));
    assert_eq!(report.options[0].stats.raw.critical, 300);
}

#[test]
fn previously_paid_conversion_uses_its_owned_identity_without_new_cost() {
    let (catalog, mut c, mut order) = oracle();
    let b = c.buy(&catalog, 2).unwrap();
    let owned = c.inventory[b].unwrap();
    c.balance = 0;
    order.limits.max_stat_changes = 0;
    order.limits.max_purchases = 0;
    let report = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    let best = &report.options[0];
    assert_eq!(best.character.equipment[2], Some(owned));
    assert_eq!((best.cost, best.purchases, best.stat_changes), (0, 0, 0));
}

#[test]
fn exact_accuracy_floor_locks_zero_budget_and_cancellation() {
    let (mut catalog, mut c, mut order) = oracle();
    catalog.items[0].stats.accuracy = 2861;
    c.balance = 0;
    order.locked_slots = vec![2];
    let result = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    assert_eq!(
        format!("{:.2}", result.baseline_stats.accuracy_white_percent),
        "110.00"
    );
    assert_eq!(result.goals.accuracy_floor, 2862);
    assert!(!result.options[0].reached);
    assert_eq!(result.options[0].accuracy_shortfall, 1.0);
    assert!(result.options[0].stages.is_empty());
    assert!(replay_stages(&catalog, &c, &result.options[0], 0).is_err());
    assert!(analyze_gear(&catalog, &c, &order, &AtomicBool::new(true)).is_err());
    order.locked_slots.clear();
    order.limits.max_states = 0;
    let limited = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    assert!(!limited.search_complete);
    assert_eq!(limited.inspected_states, 0);
    assert!(limited
        .diagnostics
        .iter()
        .any(|d| d.contains("Among checked")));
}

#[test]
fn baseline_contributions_include_each_real_socket_and_preserve_ids() {
    let (mut catalog, mut c, mut order) = oracle();
    catalog.items[0].components = vec!["augment".into(), "enhancement".into()];
    catalog.items.push(item("augment", 0, 130, 0, 1));
    catalog.items.push(item("enhancement", 0, 0, 200, 1));
    let parent = c.equipment[2].unwrap();
    for index in [3, 4] {
        let b = c.buy(&catalog, index).unwrap();
        let module = c.inventory[b].unwrap();
        c.install_modification(&catalog, parent, b, module).unwrap();
    }
    order.limits.max_edits = 0;
    let report = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    let contribution = &report.contributions[0];
    assert_eq!(contribution.owned, parent);
    assert_eq!(contribution.total, c.item_stats(&catalog, parent));
    let mut sum = contribution.item_stats;
    for socket in &contribution.sockets {
        sum += socket.stats;
        assert!(socket.owned.is_some());
    }
    assert_eq!(sum, contribution.total);
    assert_eq!(
        (sum.accuracy, sum.alacrity, sum.critical),
        (
            report.baseline_stats.raw.accuracy,
            report.baseline_stats.raw.alacrity,
            report.baseline_stats.raw.critical
        )
    );
}

#[test]
fn stale_replay_rejects_changed_balance_prices_or_stage_facts() {
    let (catalog, c, order) = oracle();
    let report = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    let paid = report
        .options
        .iter()
        .find(|o| o.kind == AdviceKind::Conversions)
        .unwrap();
    let mut changed = c.clone();
    changed.balance -= 1;
    assert!(replay_stages(&catalog, &changed, paid, 1).is_err());
    let mut new_catalog = catalog.clone();
    new_catalog.items[2].price += 1;
    assert!(replay_stages(&new_catalog, &c, paid, 1).is_err());
    let mut forged = paid.clone();
    forged.stages[0].stats.raw.critical += 1;
    assert!(replay_stages(&catalog, &c, &forged, 1).is_err());
}

#[test]
fn coupled_replacements_form_one_safe_replayable_stage() {
    let catalog = Catalog {
        items: vec![
            item("chest", 2000, 2072, 100, 1),
            item("ear", 882, 130, 0, 1),
            item("chest", 1870, 2234, 100, 1),
            item("ear", 1044, 0, 0, 1),
        ],
    };
    let mut c = Character::default();
    for i in [0, 1] {
        let b = c.buy(&catalog, i).unwrap();
        c.equip(&catalog, b).unwrap();
    }
    let mut order = AdviceRequest::new(BuildRequest::for_discipline("Watchman"));
    order.limits.max_edits = 2;
    let actions = vec![
        AdviceAction::ReplaceGear {
            slot: 2,
            source: AdviceSource::Buy(2),
        },
        AdviceAction::ReplaceGear {
            slot: 9,
            source: AdviceSource::Buy(3),
        },
    ];
    let option = build_advice_option(&catalog, &c, &order, &actions).unwrap();
    assert!(option.reached);
    assert_eq!(option.stages.len(), 1);
    assert_eq!(option.stages[0].actions.len(), 2);
    assert_eq!(
        (option.stats.buffed_accuracy, option.stats.alacrity),
        (2914, 2234)
    );
    assert_eq!(replay_stages(&catalog, &c, &option, 0).unwrap(), c);
    assert_eq!(
        replay_stages(&catalog, &c, &option, 1).unwrap(),
        option.character
    );
}

#[test]
fn real_watchman_mask_and_lightning_windows_are_retained() {
    let catalog = Catalog::load();
    for (discipline, mode) in [
        ("Watchman", None),
        ("Lightning", Some(LightningAlacrity::FullStacks)),
        ("Lightning", Some(LightningAlacrity::PolarityShift)),
    ] {
        let mut request = BuildRequest::for_discipline(discipline);
        request.entity_helmet = Some(true);
        request.lightning_alacrity = mode;
        let c = assemble(&catalog, &request).unwrap();
        let mut order = AdviceRequest::new(request.clone());
        order.locked_slots = vec![0];
        order.limits.max_states = 100;
        order.limits.max_edits = 1;
        let report = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.goals.base_alacrity, request.base_gcd_floor(&c.buffs));
        assert_eq!(report.goals.gcd_windows, request.gcd_windows(&c.buffs));
        for option in &report.options {
            assert_eq!(option.character.equipment[0], c.equipment[0]);
            assert_eq!(option.character.buffs, c.buffs);
            assert_eq!(option.stats, option.character.stats(&catalog));
            if option.reached {
                assert!(option.stats.alacrity >= report.goals.base_alacrity);
                assert_eq!(
                    option
                        .character
                        .item_stats(&catalog, option.character.equipment[0].unwrap())
                        .accuracy,
                    0
                );
            }
        }
    }
}

#[test]
fn stock_purchases_have_their_own_budgeted_option_and_full_bag_is_observed() {
    let (mut catalog, mut c, mut order) = oracle();
    let mut stock = catalog.items[2].clone();
    stock.name = "Kalikoran Decimator's Stock Test".into();
    stock.stats.alacrity = 2300;
    stock.stats.critical = 400;
    stock.price = 12;
    catalog.items.push(stock);
    let report = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    let bought = report
        .options
        .iter()
        .find(|o| o.kind == AdviceKind::StockPurchases)
        .unwrap();
    assert_eq!(
        (
            bought.stats.raw.critical,
            bought.cost,
            bought.purchases,
            bought.stat_changes
        ),
        (400, 12, 1, 0)
    );
    order.limits.max_purchases = 0;
    let report = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    assert!(report.options.iter().all(|o| o.purchases == 0));
    assert_eq!(report.options[0].stats.raw.critical, 300);
    while c.inventory.iter().any(Option::is_none) {
        c.buy(&catalog, 0).unwrap();
    }
    order.limits.max_purchases = 1;
    let report = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    assert!(report.capacity_rejections > 0);
    assert!(report.options.iter().all(|o| o.character == c));
}

#[test]
fn analysis_rejects_mismatched_weapon_even_when_its_stats_meet_targets() {
    let (mut catalog, mut c, mut order) = oracle();
    catalog.items.push(item("mainhand", 0, 0, 100, 1));
    let b = c.buy(&catalog, 3).unwrap();
    c.equip(&catalog, b).unwrap();
    order.limits.max_edits = 0;
    let report = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    assert!(!report.options[0].reached);
    assert!(report.options[0].constraint_violations > 0);
}

#[test]
fn reserve_and_accuracy_priority_use_existing_dps_rules() {
    let (mut catalog, c, mut order) = oracle();
    order.request.alacrity_reserve = Some(AlacrityReserve::Range150To200);
    catalog.items[1].stats.alacrity = 2350;
    let report = analyze_gear(&catalog, &c, &order, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.goals.base_alacrity, 2182);
    assert_eq!(report.goals.reserve, AlacrityReserve::Range150To200);
    assert_eq!(report.options[0].character.equipment[2], c.inventory[0]);
    let current = report
        .options
        .iter()
        .find(|o| o.kind == AdviceKind::Current)
        .unwrap();
    assert!(
        !current.reached,
        "more than 220 above the base is outside the reserve policy"
    );
}
