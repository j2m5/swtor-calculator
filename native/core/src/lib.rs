pub mod alfe;
mod catalog;
mod modifications;
pub mod saves;
mod stats;
pub use catalog::{Catalog, Item};
pub use stats::{Buffs, RawStats, Stats};

pub const INVENTORY_SIZE: usize = 108;
/// Original equipment-limit order; duplicate categories are separate destinations.
pub const EQUIPMENT_SLOTS: [&str; 14] = [
    "helmet", "wrist", "chest", "gloves", "boots", "waist", "legs", "mainhand", "offhand", "ear",
    "implant", "implant", "relic", "relic",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OwnedItem {
    pub id: u64,
    pub item: usize,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Character {
    pub balance: u64,
    pub inventory: Vec<Option<OwnedItem>>,
    pub equipment: [Option<OwnedItem>; 14],
    #[serde(default)]
    pub modifications: std::collections::BTreeMap<u64, Vec<Option<OwnedItem>>>,
    pub buffs: Buffs,
    pub base: RawStats,
    next_id: u64,
}
impl Default for Character {
    fn default() -> Self {
        Self {
            balance: 2_500_000_000,
            inventory: vec![None; INVENTORY_SIZE],
            equipment: [None; 14],
            modifications: Default::default(),
            buffs: Buffs::default(),
            base: RawStats {
                mastery: 1150,
                endurance: 1035,
                ..RawStats::default()
            },
            next_id: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionError {
    InvalidItem,
    InvalidSlot,
    EmptySlot,
    OccupiedSlot,
    InventoryFull,
    InsufficientFunds,
    NotEquippable,
    StaleItem,
    IncompatibleModification,
    AlreadyBound,
    SelfModification,
    ItemIdentityExhausted,
}
impl std::fmt::Display for ActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::ItemIdentityExhausted => "Закончились доступные идентификаторы предметов",
            Self::StaleItem => "Предмет изменился или больше не принадлежит персонажу",
            Self::IncompatibleModification => "Модификация несовместима с предметом",
            Self::AlreadyBound => "Модификация уже установлена или привязка повреждена",
            Self::SelfModification => "Нельзя установить предмет в самого себя",
            Self::InvalidItem => "Предмет не найден",
            Self::InvalidSlot => "Ячейка не найдена",
            Self::EmptySlot => "Ячейка пуста",
            Self::OccupiedSlot => "Место уже занято",
            Self::InventoryFull => "В сумке нет свободного места",
            Self::InsufficientFunds => "Недостаточно кредитов",
            Self::NotEquippable => "Этот предмет нельзя экипировать",
        })
    }
}
impl std::error::Error for ActionError {}

impl Character {
    /// Keep the first 108 locations; recover real tail items in order into holes
    /// and retain only occupied overflow cells. Loading calls this after validation.
    pub(crate) fn normalize_inventory(&mut self) {
        self.inventory
            .resize(self.inventory.len().max(INVENTORY_SIZE), None);
        let tail = self.inventory.split_off(INVENTORY_SIZE);
        let mut extra = tail.into_iter().flatten();
        for slot in self.inventory.iter_mut().filter(|slot| slot.is_none()) {
            match extra.next() {
                Some(owned) => *slot = Some(owned),
                None => break,
            }
        }
        self.inventory.extend(extra.map(Some));
    }
    pub(crate) fn free_inventory_slot(&self) -> Result<usize, ActionError> {
        if self.inventory.len() > INVENTORY_SIZE {
            return Err(ActionError::InventoryFull);
        }
        self.inventory
            .iter()
            .position(Option::is_none)
            .ok_or(ActionError::InventoryFull)
    }
    /// The caller validates the item before committing an operation. Overflow
    /// shrinks by one and the last recovered copy fills the vacated location.
    pub(crate) fn take_inventory_item(&mut self, slot: usize) -> Option<OwnedItem> {
        let removed = self.inventory.get_mut(slot)?.take()?;
        if self.inventory.len() > INVENTORY_SIZE {
            let last = self.inventory.pop().flatten();
            if slot < self.inventory.len() {
                self.inventory[slot] = last;
            }
        }
        Some(removed)
    }
    pub fn buy(&mut self, catalog: &Catalog, item: usize) -> Result<usize, ActionError> {
        let entry = catalog.items.get(item).ok_or(ActionError::InvalidItem)?;
        if entry.is_archived() {
            return Err(ActionError::InvalidItem);
        }
        let slot = self.free_inventory_slot()?;
        if self.balance < entry.price {
            return Err(ActionError::InsufficientFunds);
        }
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or(ActionError::ItemIdentityExhausted)?;
        self.inventory[slot] = Some(OwnedItem {
            id: self.next_id,
            item,
        });
        self.next_id = next_id;
        self.balance -= entry.price;
        Ok(slot)
    }
    pub fn move_item(&mut self, from: usize, to: usize) -> Result<(), ActionError> {
        if from >= self.inventory.len() || to >= self.inventory.len() {
            return Err(ActionError::InvalidSlot);
        }
        if self.inventory[from].is_none() {
            return Err(ActionError::EmptySlot);
        }
        if self.inventory[to].is_some() {
            return Err(ActionError::OccupiedSlot);
        }
        self.inventory[to] = self.inventory[from].take();
        Ok(())
    }
    pub fn equip(&mut self, catalog: &Catalog, bag_slot: usize) -> Result<usize, ActionError> {
        let owned = self
            .inventory
            .get(bag_slot)
            .ok_or(ActionError::InvalidSlot)?
            .ok_or(ActionError::EmptySlot)?;
        let item = catalog
            .items
            .get(owned.item)
            .ok_or(ActionError::InvalidItem)?;
        if !EQUIPMENT_SLOTS.contains(&item.category.as_str()) {
            return Err(ActionError::NotEquippable);
        }
        let slot = EQUIPMENT_SLOTS
            .iter()
            .enumerate()
            .find(|(i, category)| **category == item.category && self.equipment[*i].is_none())
            .map(|(i, _)| i)
            .ok_or(ActionError::OccupiedSlot)?;
        self.equipment[slot] = self.take_inventory_item(bag_slot);
        Ok(slot)
    }
    pub fn unequip(&mut self, catalog: &Catalog, gear_slot: usize) -> Result<usize, ActionError> {
        let owned = self
            .equipment
            .get(gear_slot)
            .ok_or(ActionError::InvalidSlot)?
            .ok_or(ActionError::EmptySlot)?;
        catalog
            .items
            .get(owned.item)
            .ok_or(ActionError::InvalidItem)?;
        let bag = self.free_inventory_slot()?;
        self.inventory[bag] = self.equipment[gear_slot].take();
        Ok(bag)
    }
    /// Recompute from equipment, avoiding accumulated rounding or repeated removal.
    pub fn stats(&self, catalog: &Catalog) -> Stats {
        let mut raw = self.base;
        for owned in self.equipment.iter().flatten() {
            raw += self.item_stats(catalog, *owned);
        }
        Stats::calculate(raw, &self.buffs)
    }
}
