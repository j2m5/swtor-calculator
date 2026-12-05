use serde_json::json;
use std::path::PathBuf;
use swtor_core::{saves::BuildStore, Catalog, Character, OwnedItem};
type Result<T> = std::result::Result<T, String>;
#[path = "../src/saves/sqlite.rs"]
mod sqlite;

struct TestDb(PathBuf);
impl TestDb {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "swtor-save-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("Билды 🧩.sqlite3")
    }
    fn open(&self) -> BuildStore {
        BuildStore::open(self.path()).unwrap()
    }
    fn connection(&self) -> sqlite::Connection {
        sqlite::Connection::open(&self.path()).unwrap()
    }
}
impl Drop for TestDb {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn columns(connection: &sqlite::Connection) -> Vec<String> {
    connection
        .query("PRAGMA table_info(builds)", &[])
        .unwrap()
        .into_iter()
        .map(|row| row[1].clone())
        .collect()
}
fn modded(catalog: &Catalog) -> Character {
    let index = |name| catalog.items.iter().position(|i| i.name == name).unwrap();
    let mut character = Character::default();
    // Existing native-save fixture, with the original raw catalog identity.
    let mut value = serde_json::to_value(&character).unwrap();
    value["inventory"][0] = json!(OwnedItem {
        id: 1,
        item: index("Rakata Force Lord's Helmet")
    });
    value["next_id"] = json!(2);
    character = serde_json::from_value(value).unwrap();
    let bag = 0;
    character.equip(catalog, bag).unwrap();
    let parent = character.equipment[0].unwrap();
    let bag = character
        .buy(catalog, index("Advanced Accuracy Augment 74"))
        .unwrap();
    let augment = character.inventory[bag].unwrap();
    character
        .install_modification(catalog, parent, bag, augment)
        .unwrap();
    for _ in 0..2 {
        let bag = character
            .buy(catalog, index("Legendary Item with Critical"))
            .unwrap();
        character.equip(catalog, bag).unwrap();
    }
    let bag = character.buy(catalog, 0).unwrap();
    character.move_item(bag, 97).unwrap();
    for i in [0, 9, 15, 17] {
        character.buffs.toggle(i).unwrap();
    }
    character
}
fn overfilled(character: Character, item: usize) -> Character {
    let mut value = serde_json::to_value(character).unwrap();
    let mut next = 6;
    let inventory = value["inventory"].as_array_mut().unwrap();
    for slot in inventory.iter_mut() {
        if slot.is_null() {
            *slot = json!(OwnedItem { id: next, item });
            next += 1;
        }
    }
    inventory.push(json!(OwnedItem { id: next, item }));
    next += 1;
    value["next_id"] = json!(next);
    serde_json::from_value(value).unwrap()
}

#[test]
fn new_database_has_only_native_build_columns() {
    let db = TestDb::new();
    drop(db.open());
    assert_eq!(
        columns(&db.connection()),
        vec!["key", "name", "version", "data"]
    );
}

#[test]
fn saves_unique_keys_reopens_real_sqlite_and_deletes_by_key() {
    let db = TestDb::new();
    let catalog = Catalog::load();
    let mut character = Character::default();
    character.buy(&catalog, 0).unwrap();
    character.move_item(0, 100).unwrap();
    let key;
    {
        let store = db.open();
        key = store.save("Мой билд", &character, &catalog).unwrap();
        assert_ne!(key, store.save("Мой билд", &character, &catalog).unwrap());
        assert_eq!(store.list().unwrap().len(), 2);
    }
    assert_eq!(
        &std::fs::read(db.path()).unwrap()[..16],
        b"SQLite format 3\0"
    );
    let store = db.open();
    assert_eq!(store.load(&key, &catalog).unwrap(), character);
    assert!(store.delete(&key).unwrap());
    assert!(!store.delete(&key).unwrap());
    assert!(store.load(&key, &catalog).is_err());
    assert_eq!(store.list().unwrap().len(), 1);
}

#[test]
fn previous_native_schema_preserves_optional_source_and_all_character_state() {
    let db = TestDb::new();
    let catalog = Catalog::load();
    let character = overfilled(modded(&catalog), 0);
    let data = serde_json::to_string(&character).unwrap();
    let key = "Предыдущий ключ 🧩 ' OR 1=1 --";
    let name = "Предыдущий билд — Тест 🧩";
    {
        let connection = db.connection();
        connection.query("CREATE TABLE builds (key TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, version INTEGER NOT NULL, data TEXT NOT NULL, source TEXT)",&[]).unwrap();
        connection
            .transaction(|| {
                connection.query(
                    "INSERT INTO builds (key,name,version,data,source) VALUES (?1,?2,1,?3,?4)",
                    &[key, name, &data, "Preserve this old optional metadata"],
                )?;
                Ok(())
            })
            .unwrap();
    }
    let store = db.open();
    assert_eq!(store.list().unwrap()[0].key, key);
    assert_eq!(store.list().unwrap()[0].name, name);
    let restored = store.load(key, &catalog).unwrap();
    assert_eq!(restored, character);
    assert_eq!(restored.inventory.len(), 109);
    assert_eq!(restored.stats(&catalog).accuracy, 748);
    assert_eq!(restored.stats(&catalog).buffed_accuracy, 1012);
    assert_eq!(restored.modifications[&1][0].unwrap().id, 2);
    assert!(restored.buffs.guild_critical);
    assert!(restored.buffs.discipline_accuracy);
    let new_key = store.save("Новый 🧩", &restored, &catalog).unwrap();
    assert_eq!(store.load(&new_key, &catalog).unwrap(), restored);
    let connection = db.connection();
    assert_eq!(
        columns(&connection),
        vec!["key", "name", "version", "data", "source"]
    );
    assert_eq!(
        connection
            .query("SELECT data,source FROM builds WHERE key=?1", &[key])
            .unwrap()[0],
        vec![data, "Preserve this old optional metadata".into()]
    );
    assert!(store.delete(key).unwrap());
    assert_eq!(store.list().unwrap().len(), 1);
    assert!(store.load(&new_key, &catalog).is_ok());
}

#[test]
fn previous_native_record_without_modifications_field_still_loads() {
    let db = TestDb::new();
    let store = db.open();
    let catalog = Catalog::load();
    let mut value = serde_json::to_value(Character::default()).unwrap();
    value.as_object_mut().unwrap().remove("modifications");
    db.connection()
        .query(
            "INSERT INTO builds (key,name,version,data) VALUES (?1,?2,1,?3)",
            &["older-native", "Старый нативный билд", &value.to_string()],
        )
        .unwrap();
    assert_eq!(
        store.load("older-native", &catalog).unwrap(),
        Character::default()
    );
}

#[test]
fn native_modifications_bonuses_and_unicode_round_trip_recompute_stats() {
    let db = TestDb::new();
    let catalog = Catalog::load();
    let character = modded(&catalog);
    let store = db.open();
    let key = store
        .save("Экипировка — Тест 🧩", &character, &catalog)
        .unwrap();
    let restored = store.load(&key, &catalog).unwrap();
    assert_eq!(restored, character);
    assert_eq!(store.list().unwrap()[0].name, "Экипировка — Тест 🧩");
    let stats = restored.stats(&catalog);
    assert_eq!(stats.mastery, 4871);
    assert_eq!(stats.endurance, 5591);
    assert_eq!(stats.power, 3005);
    assert_eq!(stats.accuracy, 748);
    assert_eq!(stats.critical, 1228);
    assert_eq!(stats.buffed_mastery, 5095);
    assert_eq!(stats.buffed_accuracy, 1012);
}

#[test]
fn invalid_native_state_is_rejected_without_changing_existing_builds() {
    let db = TestDb::new();
    let catalog = Catalog::load();
    let store = db.open();
    let character = modded(&catalog);
    let key = store.save("Исходный", &character, &catalog).unwrap();
    let mut invalid = character.clone();
    invalid.inventory[0] = invalid.inventory[97];
    assert!(store.save("Повтор ID", &invalid, &catalog).is_err());
    let mut invalid = character.clone();
    invalid.inventory[97].as_mut().unwrap().item = catalog.items.len();
    assert!(store.save("Нет предмета", &invalid, &catalog).is_err());
    let mut invalid = character.clone();
    invalid.inventory[97].as_mut().unwrap().id = u64::MAX - 1;
    assert!(store.save("Счётчик", &invalid, &catalog).is_err());
    let mut invalid = character.clone();
    let sockets = invalid.modifications.remove(&1).unwrap();
    invalid.modifications.insert(999, sockets);
    assert!(store.save("Нет родителя", &invalid, &catalog).is_err());
    let mut invalid = character.clone();
    invalid.modifications.get_mut(&1).unwrap()[0]
        .as_mut()
        .unwrap()
        .item = 0;
    assert!(store.save("Не тот мод", &invalid, &catalog).is_err());
    let mut invalid = character.clone();
    invalid.buffs.stim_mastery = true;
    assert!(store.save("Бонусы", &invalid, &catalog).is_err());
    assert!(store.save("  ", &character, &catalog).is_err());
    assert_eq!(store.list().unwrap().len(), 1);
    assert_eq!(store.load(&key, &catalog).unwrap(), character);
}

#[test]
fn bad_native_records_fail_without_replacing_current_character_or_other_records() {
    let db = TestDb::new();
    let catalog = Catalog::load();
    let store = db.open();
    let current = modded(&catalog);
    let before = current.clone();
    let good = store.save("Хороший", &current, &catalog).unwrap();
    let connection = db.connection();
    connection
        .query(
            "INSERT INTO builds (key,name,version,data) VALUES (?1,?2,?3,?4)",
            &["bad-json", "Ошибка", "1", "{}"],
        )
        .unwrap();
    connection
        .query(
            "INSERT INTO builds (key,name,version,data) VALUES (?1,?2,?3,?4)",
            &[
                "bad-version",
                "Версия",
                "999",
                &serde_json::to_string(&current).unwrap(),
            ],
        )
        .unwrap();
    assert!(store
        .load("bad-json", &catalog)
        .unwrap_err()
        .contains("Некорректные данные"));
    assert!(store
        .load("bad-version", &catalog)
        .unwrap_err()
        .contains("не поддерживается"));
    assert_eq!(current, before);
    assert_eq!(store.load(&good, &catalog).unwrap(), before);
}

#[test]
fn quote_characters_are_bound_and_ordinary_errors_are_russian() {
    let db = TestDb::new();
    let catalog = Catalog::load();
    let store = db.open();
    let name = "Билд '); DROP TABLE builds; --";
    let key = store.save(name, &Character::default(), &catalog).unwrap();
    assert_eq!(store.list().unwrap()[0].name, name);
    assert!(!store.delete("' OR 1=1 --").unwrap());
    assert!(store.load("' OR 1=1 --", &catalog).is_err());
    assert!(store.load(&key, &catalog).is_ok());
    assert_eq!(
        store.load("Нет такого ключа", &catalog).unwrap_err(),
        "Билд не найден"
    );
    assert!(store
        .save("  ", &Character::default(), &catalog)
        .unwrap_err()
        .contains("Имя билда"));
}

#[test]
fn native_sparse_tails_keep_base_positions_and_empty_large_arrays_return_to_normal_size() {
    let db = TestDb::new();
    let catalog = Catalog::load();
    let store = db.open();
    let mut character = Character::default();
    for _ in 0..5 {
        character.buy(&catalog, 0).unwrap();
    }
    character.move_item(1, 107).unwrap();
    character.inventory.resize(115, None);
    character.inventory[110] = character.inventory[2].take();
    character.inventory[113] = character.inventory[4].take();
    let key = store.save("Дырявый хвост", &character, &catalog).unwrap();
    let restored = store.load(&key, &catalog).unwrap();
    assert_eq!(restored.inventory.len(), 108);
    for (slot, id) in [(0, 1), (1, 3), (2, 5), (3, 4), (107, 2)] {
        assert_eq!(restored.inventory[slot].unwrap().id, id);
    }
    let mut empty = Character::default();
    empty.inventory.resize(100_001, None);
    let name = "Длинное имя 🧩".repeat(500);
    let key = store.save(&name, &empty, &catalog).unwrap();
    assert_eq!(store.load(&key, &catalog).unwrap().inventory.len(), 108);
    assert_eq!(store.list().unwrap()[1].name, name);
}

#[test]
fn loaded_native_overflow_preserves_ids_and_recovers_normal_purchase_capacity() {
    let db = TestDb::new();
    let catalog = Catalog::load();
    let store = db.open();
    let character = overfilled(modded(&catalog), 0);
    let key = store.save("Переполнение", &character, &catalog).unwrap();
    let mut restored = store.load(&key, &catalog).unwrap();
    assert_eq!(restored, character);
    assert!(restored.buy(&catalog, 0).is_err());
    restored
        .delete_inventory_item(0, restored.inventory[0].unwrap())
        .unwrap();
    assert_eq!(restored.inventory.len(), 108);
    assert!(restored.buy(&catalog, 0).is_err());
    restored
        .delete_inventory_item(0, restored.inventory[0].unwrap())
        .unwrap();
    let bag = restored.buy(&catalog, 0).unwrap();
    assert_eq!(restored.inventory[bag].unwrap().id, 114);
    let ids = restored
        .inventory
        .iter()
        .flatten()
        .map(|i| i.id)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 108);
}

#[test]
fn exhausted_purchase_identity_fails_without_changing_character() {
    let catalog = Catalog::load();
    let mut value = serde_json::to_value(Character::default()).unwrap();
    value["next_id"] = json!(u64::MAX - 1);
    let mut character: Character = serde_json::from_value(value).unwrap();
    character.buy(&catalog, 0).unwrap();
    let before = character.clone();
    assert!(character
        .buy(&catalog, 0)
        .unwrap_err()
        .to_string()
        .contains("идентификатор"));
    assert_eq!(character, before);
}

#[test]
fn historical_sqlite_rakata_equipment_and_bag_remain_editable_after_archiving() {
    let db = TestDb::new();
    let store = db.open();
    let catalog = Catalog::load();
    let augment = catalog
        .items
        .iter()
        .position(|i| i.name == "Advanced Accuracy Augment 74")
        .unwrap();
    let mut value = serde_json::to_value(Character::default()).unwrap();
    value["equipment"][0] = json!(OwnedItem { id: 1, item: 9 });
    value["inventory"][42] = json!(OwnedItem { id: 2, item: 10 });
    value["modifications"] = json!({"1": [OwnedItem { id: 3, item: augment }]});
    value["next_id"] = json!(4);
    db.connection()
        .query(
            "INSERT INTO builds (key,name,version,data) VALUES (?1,?2,1,?3)",
            &["historical-rakata", "Historical Rakata", &value.to_string()],
        )
        .unwrap();
    let mut restored = store.load("historical-rakata", &catalog).unwrap();
    assert_eq!(restored.equipment[0], Some(OwnedItem { id: 1, item: 9 }));
    assert_eq!(restored.inventory[42], Some(OwnedItem { id: 2, item: 10 }));
    assert_eq!(catalog.items[9].name, "Rakata Force Lord's Helmet");
    assert_eq!(restored.stats(&catalog).accuracy, 748);
    let parent = restored.equipment[0].unwrap();
    let slot = restored.extract_modification(&catalog, parent, 0).unwrap();
    assert_eq!(restored.stats(&catalog).accuracy, 640);
    let modification = restored.inventory[slot].unwrap();
    restored
        .install_modification(&catalog, parent, slot, modification)
        .unwrap();
    let slot = restored.unequip(&catalog, 0).unwrap();
    restored.equip(&catalog, slot).unwrap();
    restored.equip(&catalog, 42).unwrap();
    assert_eq!(restored.equipment[2].unwrap().item, 10);
    let slot = restored.unequip(&catalog, 2).unwrap();
    let owned = restored.inventory[slot].unwrap();
    restored.delete_inventory_item(slot, owned).unwrap();
    let key = store
        .save("Edited archived equipment", &restored, &catalog)
        .unwrap();
    assert_eq!(store.load(&key, &catalog).unwrap(), restored);
}
