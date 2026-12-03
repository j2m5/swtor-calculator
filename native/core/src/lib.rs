mod catalog;
mod stats;
pub use catalog::{Catalog, Item};
pub use stats::{Buffs, RawStats, Stats};

pub const INVENTORY_SIZE: usize = 108;
/// Original equipment-limit order; duplicate categories are separate destinations.
pub const EQUIPMENT_SLOTS: [&str; 14] = [
    "helmet", "wrist", "chest", "gloves", "boots", "waist", "legs", "mainhand", "offhand", "ear",
    "implant", "implant", "relic", "relic",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnedItem {
    pub id: u64,
    pub item: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Character {
    pub balance: u64,
    pub inventory: Vec<Option<OwnedItem>>,
    pub equipment: [Option<OwnedItem>; 14],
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
}
impl std::fmt::Display for ActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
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
    pub fn buy(&mut self, catalog: &Catalog, item: usize) -> Result<usize, ActionError> {
        let entry = catalog.items.get(item).ok_or(ActionError::InvalidItem)?;
        let slot = self
            .inventory
            .iter()
            .position(Option::is_none)
            .ok_or(ActionError::InventoryFull)?;
        if self.balance < entry.price {
            return Err(ActionError::InsufficientFunds);
        }
        self.inventory[slot] = Some(OwnedItem {
            id: self.next_id,
            item,
        });
        self.next_id += 1;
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
        self.equipment[slot] = self.inventory[bag_slot].take();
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
        let bag = self
            .inventory
            .iter()
            .position(Option::is_none)
            .ok_or(ActionError::InventoryFull)?;
        self.inventory[bag] = self.equipment[gear_slot].take();
        Ok(bag)
    }
    /// Recompute from equipment, avoiding accumulated rounding or repeated removal.
    pub fn stats(&self, catalog: &Catalog) -> Stats {
        let mut raw = self.base;
        for owned in self.equipment.iter().flatten() {
            if let Some(item) = catalog.items.get(owned.item) {
                raw += item.stats;
            }
        }
        Stats::calculate(raw, &self.buffs)
    }
}
