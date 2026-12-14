use super::*;
use crate::{EditorSocket, ItemEditorController};

fn ensure_modifiable(catalog: &Catalog, owned: OwnedItem) -> Result<(), String> {
    if catalog
        .items
        .get(owned.item)
        .is_some_and(|item| !item.components.is_empty())
    {
        Ok(())
    } else {
        Err("Этот предмет нельзя модифицировать".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_item_detail_includes_expertise() {
        let stats = swtor_core::RawStats { expertise: 260, ..Default::default() };
        assert_eq!(raw_lines(stats), ["Expertise: +260"]);
    }

    #[test]
    fn socket_summary_shows_every_augment_value_in_catalog_order() {
        let catalog = Catalog::load();
        let augment = catalog
            .items
            .iter()
            .find(|item| item.name == "Advanced Accuracy Augment 74")
            .unwrap();
        assert_eq!(socket_summary(augment), "+144 +108 +144");
    }

    #[test]
    fn standalone_augment_cannot_replace_the_open_editor_parent() {
        let catalog = Catalog::load();
        let parent = OwnedItem {
            id: 1,
            item: catalog
                .items
                .iter()
                .position(|i| !i.components.is_empty())
                .unwrap(),
        };
        let augment = OwnedItem {
            id: 2,
            item: catalog
                .items
                .iter()
                .position(|i| i.category == "augment")
                .unwrap(),
        };
        ensure_modifiable(&catalog, parent).unwrap();
        assert_eq!(
            ensure_modifiable(&catalog, augment),
            Err("Этот предмет нельзя модифицировать".into())
        );
    }
}

fn raw_lines(stats: swtor_core::RawStats) -> Vec<String> {
    [
        ("Mastery", stats.mastery),
        ("Endurance", stats.endurance),
        ("Power", stats.power),
        ("ForceTech Power", stats.ft_power),
        ("Accuracy Rating", stats.accuracy),
        ("Alacrity Rating", stats.alacrity),
        ("Critical Rating", stats.critical),
        ("Shield Rating", stats.shield),
        ("Absorption Rating", stats.absorb),
        ("Defense Rating", stats.defense),
        ("Expertise", stats.expertise),
    ]
    .into_iter()
    .filter(|(_, value)| *value != 0)
    .map(|(name, value)| format!("{name}: +{value}"))
    .collect()
}

fn socket_summary(item: &Item) -> String {
    item.statmodifiers
        .split(',')
        .filter_map(|stat| stat.split_once(':'))
        .map(|(_, value)| format!("+{}", value.trim()))
        .collect::<Vec<_>>()
        .join(" ")
}

impl Screen {
    pub(super) fn owned_item_row(&self, owned: OwnedItem) -> ItemRow {
        let Some(mut row) = self.items.get(owned.item).cloned() else {
            return ItemRow::default();
        };
        let item = &self.catalog.items[owned.item];
        let mut detail = raw_lines(self.character.item_stats(&self.catalog, owned));
        for (index, category) in item.components.iter().enumerate() {
            let modification = self
                .character
                .modifications
                .get(&owned.id)
                .and_then(|s| s.get(index))
                .copied()
                .flatten();
            let name = modification
                .and_then(|m| self.catalog.items.get(m.item))
                .map(|m| m.name.as_str())
                .unwrap_or("Пустой слот");
            detail.push(format!("{}: {name}", capitalized(category)));
        }
        row.detail = detail.join("\n").into();
        row
    }

    pub(super) fn owned_slot_row(&self, label: &str, owned: Option<OwnedItem>) -> SlotRow {
        SlotRow {
            label: label.into(),
            occupied: owned.is_some(),
            item: owned.map(|o| self.owned_item_row(o)).unwrap_or_default(),
        }
    }

    fn editor_parent(&self, window: &CalculatorWindow) -> Result<OwnedItem, String> {
        let controller = window.global::<ItemEditorController>();
        if !controller.get_opened() {
            return Err("Редактор предмета закрыт".into());
        }
        let id = controller
            .get_parent_id()
            .parse::<u64>()
            .map_err(|_| "Предмет не найден".to_string())?;
        self.character
            .inventory
            .iter()
            .chain(self.character.equipment.iter())
            .flatten()
            .find(|o| o.id == id && o.item == controller.get_parent().id as usize)
            .copied()
            .ok_or_else(|| "Предмет больше не принадлежит персонажу".into())
    }

    pub(super) fn open_editor(
        &self,
        window: &CalculatorWindow,
        owned: OwnedItem,
    ) -> Result<(), String> {
        ensure_modifiable(&self.catalog, owned)?;
        if !self
            .character
            .inventory
            .iter()
            .chain(self.character.equipment.iter())
            .flatten()
            .any(|o| *o == owned)
        {
            return Err("Предмет больше не принадлежит персонажу".into());
        }
        let controller = window.global::<ItemEditorController>();
        controller.set_parent(self.owned_item_row(owned));
        controller.set_parent_id(owned.id.to_string().into());
        controller.set_opened(true);
        self.refresh_editor(window);
        Ok(())
    }

    pub(super) fn refresh_editor(&self, window: &CalculatorWindow) {
        let controller = window.global::<ItemEditorController>();
        if !controller.get_opened() {
            return;
        }
        let Ok(parent) = self.editor_parent(window) else {
            controller.set_opened(false);
            controller.set_parent_id("".into());
            return;
        };
        controller.set_parent(self.owned_item_row(parent));
        let sockets = self.catalog.items[parent.item]
            .components
            .iter()
            .enumerate()
            .map(|(index, category)| {
                let owned = self
                    .character
                    .modifications
                    .get(&parent.id)
                    .and_then(|s| s.get(index))
                    .copied()
                    .flatten();
                EditorSocket {
                    label: capitalized(category).into(),
                    occupied: owned.is_some(),
                    item: owned.map(|o| self.owned_item_row(o)).unwrap_or_default(),
                    summary: owned
                        .map(|o| socket_summary(&self.catalog.items[o.item]).into())
                        .unwrap_or_default(),
                }
            })
            .collect();
        controller.set_sockets(model(sockets));
    }

    fn refresh_editor_parent(&self, window: &CalculatorWindow, parent: OwnedItem) {
        if let Some(slot) = self
            .character
            .inventory
            .iter()
            .position(|o| *o == Some(parent))
        {
            self.show_bag_cell(slot);
        }
        if let Some(slot) = self
            .character
            .equipment
            .iter()
            .position(|o| *o == Some(parent))
        {
            self.show_gear_slot(slot);
        }
        self.show_stats(window);
        self.refresh_editor(window);
    }

    pub(super) fn editor_install(
        &mut self,
        window: &CalculatorWindow,
        bag_slot: usize,
    ) -> Result<(), String> {
        let parent = self.editor_parent(window)?;
        let expected = self
            .character
            .inventory
            .get(bag_slot)
            .copied()
            .flatten()
            .ok_or_else(|| "Ячейка пуста".to_string())?;
        self.character
            .install_modification(&self.catalog, parent, bag_slot, expected)
            .map_err(|e| e.to_string())?;
        self.character_changed(window);
        self.show_bag_cell(bag_slot);
        self.refresh_editor_parent(window, parent);
        window.set_status("Модификация установлена".into());
        Ok(())
    }

    pub(super) fn editor_extract(
        &mut self,
        window: &CalculatorWindow,
        socket: usize,
    ) -> Result<(), String> {
        let parent = self.editor_parent(window)?;
        let bag = self
            .character
            .extract_modification(&self.catalog, parent, socket)
            .map_err(|e| e.to_string())?;
        self.character_changed(window);
        self.show_bag_cell(bag);
        self.refresh_editor_parent(window, parent);
        window.set_status("Модификация извлечена".into());
        Ok(())
    }

    pub(super) fn delete_bag_item(
        &mut self,
        window: &CalculatorWindow,
        slot: usize,
        expected: OwnedItem,
    ) -> Result<(), String> {
        self.character
            .delete_inventory_item(slot, expected)
            .map_err(|e| e.to_string())?;
        self.character_changed(window);
        self.show_bag_cell(slot);
        self.refresh_editor(window);
        window.set_status("Предмет удалён".into());
        Ok(())
    }
}

pub(super) fn attach(window: &CalculatorWindow, screen: Rc<RefCell<Screen>>) {
    let weak = window.as_weak();
    window.global::<ItemEditorController>().on_close(move || {
        if let Some(window) = weak.upgrade() {
            let controller = window.global::<ItemEditorController>();
            controller.set_opened(false);
            controller.set_parent_id("".into());
        }
    });
    let weak = window.as_weak();
    window
        .global::<ItemEditorController>()
        .on_extract(move |socket| {
            let Some(window) = weak.upgrade() else {
                return;
            };
            if let Err(message) = screen.borrow_mut().editor_extract(&window, socket as usize) {
                window.set_status(message.into());
            }
        });
}
