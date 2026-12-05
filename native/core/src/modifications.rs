use crate::{ActionError, Catalog, Character, OwnedItem, RawStats};

impl Character {
    fn top_level_count(&self, id: u64) -> usize {
        self.inventory
            .iter()
            .chain(self.equipment.iter())
            .flatten()
            .filter(|o| o.id == id)
            .count()
    }
    fn binding_count(&self, id: u64) -> usize {
        self.modifications
            .values()
            .flat_map(|s| s.iter())
            .flatten()
            .filter(|o| o.id == id)
            .count()
    }
    fn validate_parent(&self, catalog: &Catalog, parent: OwnedItem) -> Result<(), ActionError> {
        if self.top_level_count(parent.id) != 1
            || !self
                .inventory
                .iter()
                .chain(self.equipment.iter())
                .flatten()
                .any(|o| *o == parent)
        {
            return Err(ActionError::StaleItem);
        }
        if self.binding_count(parent.id) != 0 {
            return Err(ActionError::AlreadyBound);
        }
        let item = catalog
            .items
            .get(parent.item)
            .ok_or(ActionError::InvalidItem)?;
        if self
            .modifications
            .get(&parent.id)
            .is_some_and(|s| s.len() != item.components.len())
        {
            return Err(ActionError::AlreadyBound);
        }
        Ok(())
    }
    pub fn install_modification(
        &mut self,
        catalog: &Catalog,
        parent: OwnedItem,
        bag_slot: usize,
        expected: OwnedItem,
    ) -> Result<usize, ActionError> {
        self.validate_parent(catalog, parent)?;
        let candidate = self
            .inventory
            .get(bag_slot)
            .ok_or(ActionError::InvalidSlot)?
            .ok_or(ActionError::EmptySlot)?;
        if candidate != expected {
            return Err(ActionError::StaleItem);
        }
        if candidate.id == parent.id {
            return Err(ActionError::SelfModification);
        }
        if self.top_level_count(candidate.id) != 1
            || self.binding_count(candidate.id) != 0
            || self
                .modifications
                .get(&candidate.id)
                .is_some_and(|s| s.iter().any(Option::is_some))
        {
            return Err(ActionError::AlreadyBound);
        }
        let modification = catalog
            .items
            .get(candidate.item)
            .ok_or(ActionError::InvalidItem)?;
        let components = &catalog.items[parent.item].components;
        let socket = components
            .iter()
            .position(|c| *c == modification.category)
            .ok_or(ActionError::IncompatibleModification)?;
        if self
            .modifications
            .get(&parent.id)
            .is_some_and(|s| s[socket].is_some())
        {
            return Err(ActionError::OccupiedSlot);
        }
        self.modifications
            .entry(parent.id)
            .or_insert_with(|| vec![None; components.len()])[socket] = Some(candidate);
        self.take_inventory_item(bag_slot);
        Ok(socket)
    }
    pub fn extract_modification(
        &mut self,
        catalog: &Catalog,
        parent: OwnedItem,
        socket: usize,
    ) -> Result<usize, ActionError> {
        self.validate_parent(catalog, parent)?;
        let category = catalog.items[parent.item]
            .components
            .get(socket)
            .ok_or(ActionError::InvalidSlot)?;
        let modification = self
            .modifications
            .get(&parent.id)
            .and_then(|s| s.get(socket))
            .copied()
            .flatten()
            .ok_or(ActionError::EmptySlot)?;
        let item = catalog
            .items
            .get(modification.item)
            .ok_or(ActionError::InvalidItem)?;
        if &item.category != category {
            return Err(ActionError::IncompatibleModification);
        }
        if self.top_level_count(modification.id) != 0 || self.binding_count(modification.id) != 1 {
            return Err(ActionError::AlreadyBound);
        }
        let bag = self.free_inventory_slot()?;
        self.inventory[bag] = Some(modification);
        self.modifications.get_mut(&parent.id).unwrap()[socket] = None;
        if self.modifications[&parent.id].iter().all(Option::is_none) {
            self.modifications.remove(&parent.id);
        }
        Ok(bag)
    }
    pub fn delete_inventory_item(
        &mut self,
        slot: usize,
        expected: OwnedItem,
    ) -> Result<(), ActionError> {
        let owned = self
            .inventory
            .get(slot)
            .ok_or(ActionError::InvalidSlot)?
            .ok_or(ActionError::EmptySlot)?;
        if owned != expected {
            return Err(ActionError::StaleItem);
        }
        if self.top_level_count(owned.id) != 1 || self.binding_count(owned.id) != 0 {
            return Err(ActionError::AlreadyBound);
        }
        if let Some(sockets) = self.modifications.get(&owned.id) {
            if sockets.iter().flatten().any(|m| {
                self.binding_count(m.id) != 1 || self.top_level_count(m.id) != 0 || m.id == owned.id
            }) {
                return Err(ActionError::AlreadyBound);
            }
        }
        if let Some(sockets) = self.modifications.remove(&owned.id) {
            for modification in sockets.into_iter().flatten() {
                self.modifications.remove(&modification.id);
            }
        }
        self.take_inventory_item(slot);
        Ok(())
    }
    pub fn item_stats(&self, catalog: &Catalog, owned: OwnedItem) -> RawStats {
        let mut stats = catalog
            .items
            .get(owned.item)
            .map(|i| i.stats)
            .unwrap_or_default();
        if let Some(sockets) = self.modifications.get(&owned.id) {
            for modification in sockets.iter().flatten() {
                if let Some(item) = catalog.items.get(modification.item) {
                    stats += item.stats;
                }
            }
        }
        stats
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (Catalog, Character, OwnedItem, OwnedItem) {
        let catalog = Catalog::load();
        let parent = catalog
            .items
            .iter()
            .position(|i| i.name.contains("Rakata") && i.stats.accuracy == 640)
            .unwrap();
        let augment = catalog
            .items
            .iter()
            .position(|i| i.category == "augment" && i.stats.accuracy == 108)
            .unwrap();
        let mut c = Character::default();
        // Historical ownership is restored directly; archived shells cannot be purchased.
        let mut saved = serde_json::to_value(&c).unwrap();
        saved["inventory"][0] = serde_json::json!(OwnedItem {
            id: 1,
            item: parent
        });
        saved["next_id"] = serde_json::json!(2);
        c = serde_json::from_value(saved).unwrap();
        c.buy(&catalog, augment).unwrap();
        let p = c.inventory[0].unwrap();
        let m = c.inventory[1].unwrap();
        (catalog, c, p, m)
    }
    #[test]
    fn equipped_parent_install_extract_and_delete_are_lossless() {
        let (catalog, mut c, p, m) = setup();
        c.equip(&catalog, 0).unwrap();
        assert_eq!(c.stats(&catalog).buffed_accuracy, 640);
        assert_eq!(c.install_modification(&catalog, p, 1, m), Ok(0));
        assert_eq!(c.inventory[1], None);
        assert_eq!(c.stats(&catalog).buffed_accuracy, 748);
        let slot = c.extract_modification(&catalog, p, 0).unwrap();
        assert_eq!(c.inventory[slot], Some(m));
        assert_eq!(c.stats(&catalog).buffed_accuracy, 640);
        c.install_modification(&catalog, p, slot, m).unwrap();
        let slot = c.unequip(&catalog, 0).unwrap();
        c.delete_inventory_item(slot, p).unwrap();
        assert_eq!(c.inventory[slot], None);
        assert!(!c.modifications.contains_key(&p.id));
    }
    #[test]
    fn full_inventory_extraction_is_atomic_and_occupied_socket_is_not_replaced() {
        let (catalog, mut c, p, m) = setup();
        c.install_modification(&catalog, p, 1, m).unwrap();
        for i in 1..c.inventory.len() {
            c.buy(&catalog, m.item).unwrap();
            assert!(c.inventory[i].is_some());
        }
        let before = c.clone();
        assert_eq!(
            c.extract_modification(&catalog, p, 0),
            Err(ActionError::InventoryFull)
        );
        assert_eq!(c, before);
        let candidate = c.inventory[1].unwrap();
        assert_eq!(
            c.install_modification(&catalog, p, 1, candidate),
            Err(ActionError::OccupiedSlot)
        );
        assert_eq!(c, before);
    }
    #[test]
    fn stale_parent_self_incompatible_and_duplicate_binding_are_rejected() {
        let (catalog, mut c, p, m) = setup();
        let before = c.clone();
        assert_eq!(
            c.install_modification(&catalog, OwnedItem { id: 999, ..p }, 1, m),
            Err(ActionError::StaleItem)
        );
        assert_eq!(
            c.install_modification(&catalog, p, 0, p),
            Err(ActionError::SelfModification)
        );
        assert_eq!(
            c.install_modification(&catalog, p, 1, OwnedItem { id: 999, ..m }),
            Err(ActionError::StaleItem)
        );
        assert_eq!(
            c.delete_inventory_item(0, OwnedItem { id: 999, ..p }),
            Err(ActionError::StaleItem)
        );
        assert_eq!(c, before);
        c.modifications.insert(999, vec![Some(m)]);
        let broken = c.clone();
        assert_eq!(
            c.install_modification(&catalog, p, 1, m),
            Err(ActionError::AlreadyBound)
        );
        assert_eq!(c, broken);
    }
    #[test]
    fn bound_augment_changes_item_stats() {
        let catalog = Catalog::load();
        let parent = catalog
            .items
            .iter()
            .position(|i| {
                i.name.contains("Rakata")
                    && i.stats.accuracy == 640
                    && i.components.iter().any(|c| c == "augment")
            })
            .unwrap();
        let augment = catalog
            .items
            .iter()
            .position(|i| i.category == "augment" && i.stats.accuracy == 108)
            .unwrap();
        let mut character = Character::default();
        let owned = OwnedItem {
            id: 1,
            item: parent,
        };
        character.modifications.insert(
            1,
            vec![Some(OwnedItem {
                id: 2,
                item: augment,
            })],
        );
        assert_eq!(character.item_stats(&catalog, owned).accuracy, 748);
    }
}
