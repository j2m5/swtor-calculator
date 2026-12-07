use swtor_core::{alfe::*, Catalog, Character};

fn watchman_receipt() -> (Catalog, Character, AdviceOption) {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Watchman");
    request.augments = Augments::Rating(300);
    request.guild = Some(GuildBonus::None);
    request.gcd = Some(GcdTarget::Standard);
    request.stim = Some(Stim::None);
    request.alacrity_reserve = Some(AlacrityReserve::None);
    request.dps_priority = Some(DpsPriority::Balanced);
    request.entity_helmet = Some(true);
    let mut baseline = assemble(&catalog, &request).unwrap();
    let alacrity = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.rating == 300 && i.stats.alacrity == 130)
        .unwrap();
    let critical = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.rating == 318 && i.stats.critical == 162)
        .unwrap();
    let mut actions = Vec::new();
    for parent in baseline.equipment.into_iter().flatten() {
        let Some(socket) = baseline.modifications[&parent.id].iter().position(|m| {
            m.is_some_and(|m| {
                catalog.items[m.item].category == "augment"
                    && catalog.items[m.item].stats.critical == 130
            })
        }) else {
            continue;
        };
        baseline
            .extract_modification(&catalog, parent, socket)
            .unwrap();
        let bag = baseline.buy(&catalog, alacrity).unwrap();
        let module = baseline.inventory[bag].unwrap();
        baseline
            .install_modification(&catalog, parent, bag, module)
            .unwrap();
        actions.push(AdviceAction::ReplaceModule {
            parent,
            socket,
            source: AdviceSource::Buy(critical),
        });
        if actions.len() == 3 {
            break;
        }
    }
    assert_eq!(actions.len(), 3);
    request.augments = Augments::Lowest;
    let receipt =
        build_advice_option(&catalog, &baseline, &AdviceRequest::new(request), &actions).unwrap();
    assert_eq!(receipt.stages.len(), 3);
    (catalog, baseline, receipt)
}

#[test]
fn real_receipt_preserves_exact_stats_and_replays_every_prefix_after_json_storage() {
    let (catalog, baseline, receipt) = watchman_receipt();
    let value = serde_json::to_value(&receipt).unwrap();
    // Both direct receipt bytes and the Value -> SQLite TEXT -> Value path
    // must keep every f64 bit: replay deliberately compares exact proof facts.
    let text = serde_json::to_string(&value).unwrap();
    let from_text: serde_json::Value = serde_json::from_str(&text).unwrap();
    let reopened: [AdviceOption; 3] = [
        serde_json::from_slice(&serde_json::to_vec(&receipt).unwrap()).unwrap(),
        serde_json::from_value(value).unwrap(),
        serde_json::from_value(from_text).unwrap(),
    ];
    for restored in reopened {
        assert_eq!(restored.baseline, baseline);
        assert_eq!(restored.baseline.stats(&catalog), baseline.stats(&catalog));
        for count in 0..=receipt.stages.len() {
            let expected = replay_stages(&catalog, &baseline, &receipt, count).unwrap();
            assert_eq!(
                replay_stages(&catalog, &baseline, &restored, count).unwrap(),
                expected
            );
        }
        assert_eq!(restored, receipt);
    }
}

#[test]
fn reopened_receipt_still_rejects_changed_prices_baseline_and_exact_proof_facts() {
    let (catalog, baseline, receipt) = watchman_receipt();
    let text = serde_json::to_string(&serde_json::to_value(&receipt).unwrap()).unwrap();
    let restored: AdviceOption = serde_json::from_str(&text).unwrap();
    let mut changed = baseline.clone();
    changed.balance -= 1;
    assert!(replay_stages(&catalog, &changed, &restored, 1).is_err());

    let mut changed = restored.clone();
    changed.stages[0].cost += 1;
    assert!(replay_stages(&catalog, &baseline, &changed, 1).is_err());
    let mut changed = restored.clone();
    let number = &mut changed.stages[0].stats.alacrity_percent;
    *number = f64::from_bits(number.to_bits() + 1);
    assert!(replay_stages(&catalog, &baseline, &changed, 1).is_err());

    let AdviceAction::ReplaceModule {
        source: AdviceSource::Buy(index),
        ..
    } = restored.stages[0].actions[0]
    else {
        panic!("expected a real purchase")
    };
    let mut changed_catalog = catalog.clone();
    changed_catalog.items[index].price += 1;
    assert!(replay_stages(&changed_catalog, &baseline, &restored, 1).is_err());
    let mut changed_catalog = catalog.clone();
    changed_catalog.items[index].stats.critical += 1;
    assert!(replay_stages(&changed_catalog, &baseline, &restored, 1).is_err());
}
