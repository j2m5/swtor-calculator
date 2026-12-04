use serde_json::json;
use swtor_core::{ActionError, Catalog, Character, OwnedItem};

fn overflow(catalog: &Catalog) -> Character {
    let helmet = catalog
        .items
        .iter()
        .position(|i| i.category == "helmet" && i.components.iter().any(|c| c == "augment"))
        .unwrap();
    let mut value = serde_json::to_value(Character::default()).unwrap();
    value["inventory"] = json!((1..=109)
        .map(|id| Some(OwnedItem { id, item: helmet }))
        .collect::<Vec<_>>());
    value["next_id"] = json!(1000);
    serde_json::from_value(value).unwrap()
}
fn ids(character: &Character) -> Vec<u64> {
    let mut ids = character
        .inventory
        .iter()
        .chain(character.equipment.iter())
        .flatten()
        .chain(
            character
                .modifications
                .values()
                .flat_map(|s| s.iter().flatten()),
        )
        .map(|i| i.id)
        .collect::<Vec<_>>();
    ids.sort();
    ids
}
#[test]
fn equip_from_overflow_moves_last_copy_into_freed_cell_and_restores_capacity() {
    let c = Catalog::load();
    let mut character = overflow(&c);
    let all = ids(&character);
    let last = character.inventory[108];
    character.equip(&c, 20).unwrap();
    assert_eq!(character.inventory.len(), 108);
    assert_eq!(character.inventory[20], last);
    assert_eq!(ids(&character), all);
    assert_eq!(character.buy(&c, 0), Err(ActionError::InventoryFull));
    let before = character.clone();
    assert_eq!(character.unequip(&c, 0), Err(ActionError::InventoryFull));
    assert_eq!(character, before);
    character
        .delete_inventory_item(21, character.inventory[21].unwrap())
        .unwrap();
    let remaining = ids(&character);
    character.move_item(20, 21).unwrap();
    character.move_item(21, 20).unwrap();
    assert_eq!(ids(&character), remaining);
    let slot = character.buy(&c, 0).unwrap();
    assert_eq!(character.inventory[slot].unwrap().id, 1000);
    let ids = ids(&character);
    assert_eq!(ids.len(), 109);
    assert!(ids.windows(2).all(|p| p[0] != p[1]));
}
#[test]
fn installation_from_overflow_moves_last_copy_and_full_extraction_is_atomic() {
    let c = Catalog::load();
    let mut character = overflow(&c);
    let parent = OwnedItem {
        id: 500,
        item: character.inventory[0].unwrap().item,
    };
    character.equipment[0] = Some(parent);
    character.inventory[30].as_mut().unwrap().item = c
        .items
        .iter()
        .position(|i| i.category == "augment")
        .unwrap();
    let augment = character.inventory[30].unwrap();
    let last = character.inventory[108];
    let all = ids(&character);
    let socket = character
        .install_modification(&c, parent, 30, augment)
        .unwrap();
    assert_eq!(character.inventory.len(), 108);
    assert_eq!(character.inventory[30], last);
    assert_eq!(ids(&character), all);
    let before = character.clone();
    assert_eq!(
        character.extract_modification(&c, parent, socket),
        Err(ActionError::InventoryFull)
    );
    assert_eq!(character, before);
    character
        .delete_inventory_item(10, character.inventory[10].unwrap())
        .unwrap();
    assert_eq!(
        character.extract_modification(&c, parent, socket).unwrap(),
        10
    );
    assert_eq!(character.inventory[10], Some(augment));
}
#[test]
fn deleting_from_overflow_moves_last_copy_and_overflow_holes_do_not_increase_capacity() {
    let c = Catalog::load();
    let mut character = overflow(&c);
    let removed = character.inventory[20].unwrap();
    let last = character.inventory[108];
    let expected = ids(&character)
        .into_iter()
        .filter(|id| *id != removed.id)
        .collect::<Vec<_>>();
    character.delete_inventory_item(20, removed).unwrap();
    assert_eq!(character.inventory.len(), 108);
    assert_eq!(character.inventory[20], last);
    assert_eq!(ids(&character), expected);
    let mut broken = overflow(&c);
    broken.inventory[0] = None;
    let parent = OwnedItem {
        id: 500,
        item: broken.inventory[1].unwrap().item,
    };
    broken.equipment[0] = Some(parent);
    let before = broken.clone();
    assert_eq!(broken.buy(&c, 0), Err(ActionError::InventoryFull));
    assert_eq!(broken.unequip(&c, 0), Err(ActionError::InventoryFull));
    assert_eq!(broken, before);
}

#[test]
fn removing_the_final_overflow_cell_preserves_every_preceding_copy() {
    let c = Catalog::load();
    for operation in 0..3 {
        let mut character = overflow(&c);
        let expected = character.inventory[..108].to_vec();
        match operation {
            0 => {
                character.equip(&c, 108).unwrap();
            }
            1 => {
                let parent = OwnedItem {
                    id: 500,
                    item: character.inventory[0].unwrap().item,
                };
                character.equipment[0] = Some(parent);
                character.inventory[108].as_mut().unwrap().item = c
                    .items
                    .iter()
                    .position(|i| i.category == "augment")
                    .unwrap();
                let owned = character.inventory[108].unwrap();
                character
                    .install_modification(&c, parent, 108, owned)
                    .unwrap();
            }
            _ => {
                character
                    .delete_inventory_item(108, character.inventory[108].unwrap())
                    .unwrap();
            }
        }
        assert_eq!(character.inventory, expected);
        assert_eq!(character.buy(&c, 0), Err(ActionError::InventoryFull));
    }
}
