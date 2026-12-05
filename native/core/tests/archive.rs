use swtor_core::{ActionError, Catalog, Character};

#[test]
fn rakata_raw_rows_remain_but_active_filters_and_direct_purchases_reject_them() {
    let catalog = Catalog::load();
    let archived: Vec<_> = catalog
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.name.starts_with("Rakata "))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(archived.len(), 106);
    assert_eq!(archived[0], 9);
    let active = catalog.filter(&[], &[], &[]);
    assert_eq!(active.len() + archived.len(), catalog.items.len());
    let mut character = Character::default();
    for index in archived {
        assert!(!active.contains(&index));
        let before = character.clone();
        assert_eq!(
            character.buy(&catalog, index),
            Err(ActionError::InvalidItem)
        );
        assert_eq!(character, before);
    }
}

#[test]
fn search_and_action_purchase_cannot_reintroduce_archived_raw_ids() {
    use swtor_core::alfe::{prepare, search_catalog, CatalogQuery, GameAction};
    let catalog = Catalog::load();
    let character = Character::default();
    assert!(search_catalog(
        &catalog,
        &CatalogQuery {
            text: "Rakata".into(),
            ..Default::default()
        }
    )
    .is_empty());
    assert!(search_catalog(&catalog, &CatalogQuery::default())
        .iter()
        .all(|&id| !catalog.items[id].is_archived()));
    assert!(prepare(
        &catalog,
        &character,
        &[
            GameAction::Buy {
                item: 0,
                quantity: 1
            },
            GameAction::Buy {
                item: 9,
                quantity: 1
            }
        ]
    )
    .is_err());
    assert_eq!(character, Character::default());
    for name in [
        "Advanced Accuracy Augment 74",
        "Superior Accuracy Augment 86",
        "Crest of the Dread Master",
        "Legendary Item with Critical",
    ] {
        let id = catalog
            .items
            .iter()
            .position(|item| item.name == name)
            .unwrap();
        assert!(!catalog.items[id].is_archived());
        assert!(catalog.filter(&[], &[], &[]).contains(&id));
    }
}
