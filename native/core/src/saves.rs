//! Versioned local character builds in the user's SQLite database.
mod chats;
mod sqlite;
use crate::{Catalog, Character, OwnedItem, EQUIPMENT_SLOTS};
pub use chats::{ChatSummary, ChatTurnHandle, StoredTurn, TurnCommit, TurnStatus};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, String>;
const VERSION: &str = "1";
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildSummary {
    pub key: String,
    pub name: String,
}
pub struct BuildStore {
    connection: sqlite::Connection,
}

impl BuildStore {
    /// SWTOR_DATA_DIR overrides the complete application data directory, including
    /// for isolated smoke tests. Otherwise use this operating system's user data.
    pub fn open_default() -> Result<Self> {
        Self::open(Self::default_path()?)
    }
    pub fn default_path() -> Result<PathBuf> {
        if let Some(path) = std::env::var_os("SWTOR_DATA_DIR").filter(|p| !p.is_empty()) {
            return Ok(PathBuf::from(path).join("builds.sqlite3"));
        }
        #[cfg(target_os = "windows")]
        let directory = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or("Не удалось определить каталог данных пользователя: LOCALAPPDATA не задана")?;
        #[cfg(target_os = "macos")]
        let directory = PathBuf::from(
            std::env::var_os("HOME")
                .ok_or("Не удалось определить домашний каталог: HOME не задана")?,
        )
        .join("Library/Application Support");
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let directory = match std::env::var_os("XDG_DATA_HOME").filter(|p| !p.is_empty()) {
            Some(path) if PathBuf::from(&path).is_absolute() => PathBuf::from(path),
            _ => PathBuf::from(
                std::env::var_os("HOME")
                    .ok_or("Не удалось определить домашний каталог: HOME не задана")?,
            )
            .join(".local/share"),
        };
        Ok(directory.join("swtor-calculator").join("builds.sqlite3"))
    }
    /// Opens an explicit file path. Tests should use their own temporary directory.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Не удалось создать каталог сохранений: {e}"))?;
        }
        let connection = sqlite::Connection::open(path)?;
        connection.query("CREATE TABLE IF NOT EXISTS builds (key TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, version INTEGER NOT NULL, data TEXT NOT NULL)", &[])?;
        let store = Self { connection };
        store.initialize_chats()?;
        Ok(store)
    }
    pub fn list(&self) -> Result<Vec<BuildSummary>> {
        Ok(self
            .connection
            .query("SELECT key,name FROM builds ORDER BY rowid", &[])?
            .into_iter()
            .map(|r| BuildSummary {
                key: r[0].clone(),
                name: r[1].clone(),
            })
            .collect())
    }
    pub fn save(&self, name: &str, character: &Character, catalog: &Catalog) -> Result<String> {
        self.connection
            .transaction(|| self.insert_build(name, character, catalog))
    }

    fn new_key(&self) -> Result<String> {
        Ok(self
            .connection
            .query("SELECT lower(hex(randomblob(16)))", &[])?[0][0]
            .clone())
    }

    fn insert_build(&self, name: &str, character: &Character, catalog: &Catalog) -> Result<String> {
        let name = validate_text(name, "Имя билда")?;
        validate(character, catalog)?;
        let data = serde_json::to_string(character).map_err(|e| e.to_string())?;
        let key = self.new_key()?;
        self.connection.query(
            "INSERT INTO builds (key,name,version,data) VALUES (?1,?2,?3,?4)",
            &[&key, name, VERSION, &data],
        )?;
        Ok(key)
    }
    /// Returns a new validated character; callers replace current state only on Ok.
    pub fn load(&self, key: &str, catalog: &Catalog) -> Result<Character> {
        validate_text(key, "Ключ билда")?;
        let rows = self
            .connection
            .query("SELECT version,data FROM builds WHERE key=?1", &[key])?;
        let row = rows.first().ok_or("Билд не найден")?;
        if row[0] != VERSION {
            return Err("Эта версия сохранённого билда не поддерживается".into());
        }
        let mut character: Character = serde_json::from_str(&row[1])
            .map_err(|e| format!("Некорректные данные сохранённого билда: {e}"))?;
        validate(&character, catalog)?;
        let next = all_items(&character).map(|i| i.id).max().unwrap_or(0) + 1;
        character.next_id = character.next_id.max(next);
        character.normalize_inventory();
        Ok(character)
    }
    pub fn delete(&self, key: &str) -> Result<bool> {
        validate_text(key, "Ключ билда")?;
        self.connection.transaction(|| {
            self.connection
                .query("DELETE FROM builds WHERE key=?1", &[key])?;
            Ok(self.connection.query("SELECT changes()", &[])?[0][0] != "0")
        })
    }
}

fn validate_text<'a>(text: &'a str, label: &str) -> Result<&'a str> {
    if text.trim().is_empty() || text.contains('\0') {
        return Err(format!(
            "{label} не может быть пустым или содержать нулевой символ"
        ));
    }
    Ok(text)
}
fn all_items(character: &Character) -> impl Iterator<Item = &OwnedItem> {
    character
        .inventory
        .iter()
        .chain(character.equipment.iter())
        .flatten()
        .chain(
            character
                .modifications
                .values()
                .flat_map(|slots| slots.iter().flatten()),
        )
}
fn validate(character: &Character, catalog: &Catalog) -> Result<()> {
    if character.inventory.len() > i32::MAX as usize {
        return Err("Число ячеек инвентаря превышает адресуемый интерфейсом диапазон".into());
    }
    let mut ids = BTreeSet::new();
    for owned in all_items(character) {
        if owned.id == 0
            || owned.id == u64::MAX
            || !ids.insert(owned.id)
            || owned.item >= catalog.items.len()
        {
            return Err("Некорректная или повторяющаяся ссылка на предмет".into());
        }
    }
    if character.next_id == u64::MAX || character.next_id <= ids.last().copied().unwrap_or(0) {
        return Err("Некорректный или исчерпанный счётчик идентификаторов предметов".into());
    }
    for (i, owned) in character.equipment.iter().enumerate() {
        if let Some(owned) = owned {
            if catalog.items[owned.item].category != EQUIPMENT_SLOTS[i] {
                return Err("Предмет находится в несовместимой ячейке экипировки".into());
            }
        }
    }
    let roots = character
        .inventory
        .iter()
        .chain(character.equipment.iter())
        .flatten()
        .map(|i| (i.id, *i))
        .collect::<BTreeMap<_, _>>();
    for (parent, slots) in &character.modifications {
        let parent = roots
            .get(parent)
            .ok_or("Предмет с установленной модификацией отсутствует в сумке и экипировке")?;
        let components = &catalog.items[parent.item].components;
        if slots.len() != components.len() {
            return Err("Количество гнёзд модификаций не соответствует предмету".into());
        }
        for (index, owned) in slots.iter().enumerate() {
            if let Some(owned) = owned {
                if catalog.items[owned.item].category != components[index] {
                    return Err("Категория модификации несовместима с гнездом".into());
                }
            }
        }
    }
    for range in [9..12, 14..16, 16..18] {
        if range.filter(|&i| character.buffs.active(i)).count() > 1 {
            return Err("Одновременно включены несовместимые бонусы".into());
        }
    }
    let raw = serde_json::to_value(character.base).map_err(|e| e.to_string())?;
    if raw
        .as_object()
        .unwrap()
        .values()
        .any(|v| v.as_i64().is_none_or(|v| !(0..=1_000_000_000).contains(&v)))
    {
        return Err("Некорректные базовые характеристики персонажа".into());
    }
    Ok(())
}
