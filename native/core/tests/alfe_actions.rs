use swtor_core::{alfe::*, Catalog, Character};

#[test]
fn buy_two_install_one() {
    let catalog = Catalog::load();
    let item = catalog
        .items
        .iter()
        .position(|i| i.name == "Advanced Accuracy Augment 74")
        .unwrap();
    let parent = catalog
        .items
        .iter()
        .position(|i| i.category == "helmet" && i.rating == 380 && !i.is_archived())
        .unwrap();
    let mut current = Character::default();
    let bag = current.buy(&catalog, parent).unwrap();
    let parent_id = current.inventory[bag].unwrap().id;
    current.equip(&catalog, bag).unwrap();
    let bought = prepare(&catalog, &current, &[GameAction::Buy { item, quantity: 2 }]).unwrap();
    let copies: Vec<_> = bought
        .character
        .inventory
        .iter()
        .flatten()
        .copied()
        .collect();
    assert_eq!(copies.len(), 2);
    assert_ne!(copies[0].id, copies[1].id);
    let result = prepare(
        &catalog,
        &bought.character,
        &[GameAction::Install {
            parent_id,
            modification_id: copies[0].id,
        }],
    )
    .unwrap();
    assert_eq!(
        result
            .character
            .inventory
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>(),
        vec![copies[1]]
    );
    assert_eq!(
        result.character.stats(&catalog).buffed_accuracy,
        current.stats(&catalog).buffed_accuracy + 108
    );
    assert_eq!(
        result.character.balance,
        current.balance - 2 * catalog.items[item].price
    );
}

#[test]
fn last_item_failure_is_atomic() {
    let catalog = Catalog::load();
    let mut c = Character::default();
    c.balance = catalog.items[0].price;
    let old = c.clone();
    assert!(prepare(
        &catalog,
        &c,
        &[GameAction::Buy {
            item: 0,
            quantity: 2
        }]
    )
    .is_err());
    assert_eq!(c, old);
    c.balance = u64::MAX;
    for _ in 0..107 {
        c.buy(&catalog, 0).unwrap();
    }
    let old = c.clone();
    assert!(prepare(
        &catalog,
        &c,
        &[GameAction::Buy {
            item: 0,
            quantity: 2
        }]
    )
    .is_err());
    assert_eq!(c, old);
    assert!(prepare(&catalog, &c, &[GameAction::Equip { id: 9999 }]).is_err());
    assert_eq!(c, old);
}

#[test]
fn occupied_socket_rolls_back_whole_order_and_extract_preserves_identity() {
    let catalog = Catalog::load();
    let item = catalog
        .items
        .iter()
        .position(|i| i.name == "Advanced Accuracy Augment 74")
        .unwrap();
    let mut c = Character::default();
    let bag = c.buy(&catalog, 0).unwrap();
    let parent = c.inventory[bag].unwrap();
    let bag = c.buy(&catalog, item).unwrap();
    let modification = c.inventory[bag].unwrap();
    c.install_modification(&catalog, parent, bag, modification)
        .unwrap();
    let bag = c.buy(&catalog, item).unwrap();
    let spare = c.inventory[bag].unwrap();
    let old = c.clone();
    assert!(prepare(
        &catalog,
        &c,
        &[
            GameAction::Buy { item, quantity: 1 },
            GameAction::Install {
                parent_id: parent.id,
                modification_id: spare.id
            }
        ]
    )
    .is_err());
    assert_eq!(c, old);
    let extracted = prepare(
        &catalog,
        &c,
        &[GameAction::Extract {
            parent_id: parent.id,
            socket: 3,
        }],
    )
    .unwrap();
    assert!(extracted
        .character
        .inventory
        .iter()
        .any(|o| *o == Some(modification)));
    assert!(!extracted.character.modifications.contains_key(&parent.id));
}

#[test]
fn rebuild_is_fresh_and_buffs_are_idempotent() {
    let catalog = Catalog::load();
    let mut c = Character::default();
    c.base.accuracy = 99999;
    c.balance = 0;
    c.buffs.discipline_accuracy = true;
    c.buffs.stim_endurance = true;
    let next = prepare(
        &catalog,
        &c,
        &[GameAction::Assemble {
            request: BuildRequest::for_discipline("Corruption"),
        }],
    )
    .unwrap();
    assert_eq!(next.character.base, Character::default().base);
    assert!(next.character.buffs.stim_mastery && !next.character.buffs.discipline_accuracy);
    assert_eq!(
        next.cost,
        Character::default().balance - next.character.balance
    );
    let action = GameAction::SetBuff {
        index: 9,
        enabled: true,
    };
    let first = prepare(&catalog, &next.character, &[action.clone()]).unwrap();
    let second = prepare(&catalog, &first.character, &[action]).unwrap();
    assert_eq!(first.character, second.character);
    assert!(second.character.buffs.stim_accuracy && !second.character.buffs.stim_mastery);
}

#[test]
fn tool_json_roundtrip_and_invalid_quantities() {
    let action: GameAction =
        serde_json::from_str(r#"{"type":"assemble","request":{"discipline":"Vengeance"}}"#)
            .unwrap();
    let again: GameAction = serde_json::from_str(&serde_json::to_string(&action).unwrap()).unwrap();
    assert_eq!(action, again);
    let catalog = Catalog::load();
    for quantity in [0, 109, u32::MAX] {
        assert!(prepare(
            &catalog,
            &Character::default(),
            &[GameAction::Buy { item: 0, quantity }]
        )
        .is_err());
    }
    assert!(serde_json::from_str::<GameAction>(
        r#"{"type":"buy","item":0,"quantity":2,"unexpected":true}"#
    )
    .is_err());
}
