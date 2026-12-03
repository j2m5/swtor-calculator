use crate::{BuffRow, CalculatorWindow, FilterOption, ItemRow, SlotRow, StatRow};
use serde::Deserialize;
use slint::{Color, ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use swtor_core::{Catalog, Character, Item, OwnedItem, Stats, EQUIPMENT_SLOTS};

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

#[cfg(test)]
mod tests;

const CATEGORIES: &[&str] = &[
    "helmet",
    "wrist",
    "chest",
    "gloves",
    "boots",
    "waist",
    "legs",
    "mainhand",
    "offhand",
    "ear",
    "implant",
    "relic",
    "armoring",
    "weapon",
    "mod",
    "enhancement",
    "augment",
    "crystal",
];
const QUALITIES: &[&str] = &["prototype", "artifact", "legendary"];
const RATINGS: &[&str] = &["340", "344"];

fn choices(group: &str) -> &'static [&'static str] {
    match group {
        "category" => CATEGORIES,
        "quality" => QUALITIES,
        "rating" => RATINGS,
        _ => &[],
    }
}

fn capitalized(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

#[derive(Default)]
struct Filters {
    categories: Vec<&'static str>,
    qualities: Vec<&'static str>,
    ratings: Vec<u32>,
}

fn toggle_value<T: PartialEq>(selected: &mut Vec<T>, value: T) {
    if let Some(position) = selected.iter().position(|v| *v == value) {
        selected.remove(position);
    } else {
        selected.push(value);
    }
}

impl Filters {
    fn toggle(&mut self, group: &str, value: &str) {
        let Some(&known) = choices(group).iter().find(|v| **v == value) else {
            return;
        };
        match group {
            "category" => toggle_value(&mut self.categories, known),
            "quality" => toggle_value(&mut self.qualities, known),
            "rating" => toggle_value(
                &mut self.ratings,
                known.parse().expect("numeric rating option"),
            ),
            _ => {}
        }
    }

    fn options(&self, group: &str) -> Vec<FilterOption> {
        choices(group)
            .iter()
            .map(|&value| FilterOption {
                label: capitalized(value).into(),
                value: value.into(),
                selected: match group {
                    "category" => self.categories.contains(&value),
                    "quality" => self.qualities.contains(&value),
                    "rating" => value.parse().is_ok_and(|r| self.ratings.contains(&r)),
                    _ => false,
                },
            })
            .collect()
    }

    fn visible(&self, catalog: &Catalog) -> Vec<usize> {
        catalog.filter(&self.categories, &self.ratings, &self.qualities)
    }
}

fn stat_rows(stats: &Stats) -> Vec<StatRow> {
    let percent = |n: f64| format!("{n:.2}%");
    [
        ("Ratings", "Mastery", stats.buffed_mastery.to_string()),
        ("Ratings", "Endurance", stats.buffed_endurance.to_string()),
        ("Ratings", "Power", stats.buffed_power.to_string()),
        ("Ratings", "Accuracy", stats.buffed_accuracy.to_string()),
        ("Ratings", "Alacrity", stats.alacrity.to_string()),
        ("Ratings", "Critical", stats.buffed_critical.to_string()),
        ("Ratings", "Shield", stats.shield.to_string()),
        ("Ratings", "Absorb", stats.absorb.to_string()),
        ("Ratings", "Defense", stats.buffed_defense.to_string()),
        ("Defense", "Health", stats.health.to_string()),
        ("Defense", "Shield chance", percent(stats.shield_percent)),
        (
            "Defense",
            "Shield absorption",
            percent(stats.absorb_percent),
        ),
        ("Defense", "Defense chance", percent(stats.defense_percent)),
        (
            "Ranged/Melee",
            "Bonus damage",
            stats.bonus_damage_white.to_string(),
        ),
        (
            "Ranged/Melee",
            "Accuracy",
            percent(stats.accuracy_white_percent),
        ),
        (
            "Ranged/Melee",
            "Critical chance",
            percent(stats.critical_chance_percent),
        ),
        (
            "Ranged/Melee",
            "Critical multiplier",
            percent(stats.critical_multiplier_percent),
        ),
        (
            "Force/Tech",
            "Bonus damage",
            stats.bonus_damage_yellow.to_string(),
        ),
        (
            "Force/Tech",
            "Bonus healing",
            stats.bonus_healing.to_string(),
        ),
        (
            "Force/Tech",
            "Accuracy",
            percent(stats.accuracy_yellow_percent),
        ),
        (
            "Force/Tech",
            "Critical chance",
            percent(stats.critical_chance_percent),
        ),
        (
            "Force/Tech",
            "Critical multiplier",
            percent(stats.critical_multiplier_percent),
        ),
        (
            "Force/Tech",
            "Energy regen rate",
            format!("{:.2}", stats.energy_regen),
        ),
        ("Force/Tech", "Alacrity", percent(stats.alacrity_percent)),
    ]
    .into_iter()
    .map(|(group, label, value)| StatRow {
        group: group.into(),
        label: label.into(),
        value: value.into(),
    })
    .collect()
}

#[derive(Deserialize)]
struct BuffInfo {
    name: String,
    description: String,
    icon: String,
    group: String,
}

#[derive(Default)]
struct Icons(HashMap<String, Image>);

impl Icons {
    fn get(&mut self, name: &str) -> Image {
        self.0
            .entry(name.to_owned())
            .or_insert_with(|| {
                Image::load_from_data(icon_bytes(name), Some("png")).expect("decode game icon")
            })
            .clone()
    }
}

fn item_row(index: usize, item: &Item, icons: &mut Icons) -> ItemRow {
    let color = match item.quality.as_str() {
        "prototype" => Color::from_rgb_u8(0x1d, 0x8c, 0xfe),
        "artifact" => Color::from_rgb_u8(0x6c, 0x14, 0xc8),
        _ => Color::from_rgb_u8(0xe9, 0xbd, 0x54),
    };
    let rating = if item.rating == 0 {
        "не определён".into()
    } else {
        item.rating.to_string()
    };
    let mut detail = vec![format!("Рейтинг {rating}")];
    for modifier in item
        .statmodifiers
        .split(',')
        .filter_map(|s| s.trim().split_once(':'))
    {
        detail.push(format!("{}: +{}", modifier.0, modifier.1.trim()));
    }
    for slot in &item.components {
        detail.push(format!("{}: Пустой слот", capitalized(slot)));
    }
    detail.push(format!("Цена: {}", item.price));
    ItemRow {
        id: index as i32,
        name: item.name.as_str().into(),
        icon: icons.get(&item.icon),
        quality: color.into(),
        detail: detail.join("\n").into(),
        price: item.price.to_string().into(),
    }
}

fn slot_row(label: &str, owned: Option<OwnedItem>, items: &[ItemRow]) -> SlotRow {
    SlotRow {
        label: label.into(),
        occupied: owned.is_some(),
        item: owned
            .map(|owned| items[owned.item].clone())
            .unwrap_or_default(),
    }
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(rows)).into()
}

struct Screen {
    catalog: Catalog,
    character: Character,
    items: Vec<ItemRow>,
    filters: Filters,
    bag: Rc<VecModel<SlotRow>>,
    gear: Rc<VecModel<SlotRow>>,
    buffs: Rc<VecModel<BuffRow>>,
}

impl Screen {
    fn new(window: &CalculatorWindow) -> Self {
        let catalog = Catalog::load();
        let character = Character::default();
        let mut icons = Icons::default();
        let items: Vec<_> = catalog
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| item_row(i, item, &mut icons))
            .collect();
        let buffs: Vec<BuffInfo> =
            serde_json::from_str(include_str!("../data/buffs.json")).expect("parse bonus table");
        let buffs = Rc::new(VecModel::from(
            buffs
                .into_iter()
                .enumerate()
                .map(|(i, buff)| BuffRow {
                    label: buff.name.into(),
                    active: character.buffs.active(i),
                    icon: icons.get(&buff.icon),
                    group: buff.group.into(),
                    detail: buff.description.into(),
                })
                .collect::<Vec<_>>(),
        ));
        let bag = Rc::new(VecModel::from(vec![
            SlotRow::default();
            character.inventory.len()
        ]));
        let gear = Rc::new(VecModel::from(
            EQUIPMENT_SLOTS
                .iter()
                .map(|label| slot_row(label, None, &items))
                .collect::<Vec<_>>(),
        ));
        window.set_bag_rows(bag.clone().into());
        window.set_gear_rows(gear.clone().into());
        window.set_buff_rows(buffs.clone().into());
        window.set_balance(character.balance.to_string().into());
        let screen = Self {
            catalog,
            character,
            items,
            filters: Filters::default(),
            bag,
            gear,
            buffs,
        };
        screen.show_shop(window);
        screen.show_stats(window);
        screen
    }

    fn show_shop(&self, window: &CalculatorWindow) {
        window.set_type_filters(model(self.filters.options("category")));
        window.set_quality_filters(model(self.filters.options("quality")));
        window.set_rating_filters(model(self.filters.options("rating")));
        let rows = self
            .filters
            .visible(&self.catalog)
            .into_iter()
            .map(|i| self.items[i].clone())
            .collect();
        window.set_shop_rows(model(rows));
    }

    fn show_stats(&self, window: &CalculatorWindow) {
        window.set_stat_rows(model(stat_rows(&self.character.stats(&self.catalog))));
    }

    fn show_bag_cell(&self, i: usize) {
        self.bag
            .set_row_data(i, slot_row("", self.character.inventory[i], &self.items));
    }

    fn show_gear_slot(&self, i: usize) {
        self.gear.set_row_data(
            i,
            slot_row(EQUIPMENT_SLOTS[i], self.character.equipment[i], &self.items),
        );
    }

    fn apply(
        &mut self,
        window: &CalculatorWindow,
        action: Action,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let status = match action {
            Action::Buy(index) => {
                let i = usize::try_from(index)?;
                let cell = self.character.buy(&self.catalog, i)?;
                self.show_bag_cell(cell);
                window.set_balance(self.character.balance.to_string().into());
                format!("Куплено: {}", self.items[i].name)
            }
            Action::Equip(cell) => {
                let cell = usize::try_from(cell)?;
                let slot = self.character.equip(&self.catalog, cell)?;
                self.show_bag_cell(cell);
                self.show_gear_slot(slot);
                self.show_stats(window);
                format!(
                    "Экипировано: {}",
                    self.gear.row_data(slot).unwrap().item.name
                )
            }
            Action::Unequip(slot) => {
                let slot = usize::try_from(slot)?;
                let cell = self.character.unequip(&self.catalog, slot)?;
                self.show_gear_slot(slot);
                self.show_bag_cell(cell);
                self.show_stats(window);
                format!("Снято: {}", self.bag.row_data(cell).unwrap().item.name)
            }
            Action::Move(from, to) => {
                let (from, to) = (usize::try_from(from)?, usize::try_from(to)?);
                self.character.move_item(from, to)?;
                self.show_bag_cell(from);
                self.show_bag_cell(to);
                format!("Предмет перемещён в ячейку {}", to + 1)
            }
            Action::Buff(index) => {
                let i = usize::try_from(index)?;
                self.character.buffs.toggle(i)?;
                let mut row = self.buffs.row_data(i).expect("known bonus index");
                row.active = self.character.buffs.active(i);
                self.buffs.set_row_data(i, row);
                self.show_stats(window);
                String::new()
            }
        };
        window.set_status(status.into());
        Ok(())
    }
}

enum Action {
    Buy(i32),
    Equip(i32),
    Unequip(i32),
    Move(i32, i32),
    Buff(i32),
}

pub fn attach(window: &CalculatorWindow) {
    let screen = Rc::new(RefCell::new(Screen::new(window)));
    let dispatch = {
        let screen = screen.clone();
        let app = window.as_weak();
        move |action| {
            if let Some(window) = app.upgrade() {
                if let Err(error) = screen.borrow_mut().apply(&window, action) {
                    window.set_status(error.to_string().into());
                }
            }
        }
    };
    let buy = dispatch.clone();
    window.on_buy(move |i| buy(Action::Buy(i)));
    let equip = dispatch.clone();
    window.on_equip(move |i| equip(Action::Equip(i)));
    let unequip = dispatch.clone();
    window.on_unequip(move |i| unequip(Action::Unequip(i)));
    let bonus = dispatch.clone();
    window.on_toggle_buff(move |i| bonus(Action::Buff(i)));
    window.on_move_item(move |from, to| dispatch(Action::Move(from, to)));

    let app = window.as_weak();
    let filtering = screen.clone();
    window.on_filter_toggled(move |group, value| {
        if let Some(window) = app.upgrade() {
            let mut screen = filtering.borrow_mut();
            screen.filters.toggle(group.as_str(), value.as_str());
            screen.show_shop(&window);
        }
    });
    let app = window.as_weak();
    window.on_reset_filters(move || {
        if let Some(window) = app.upgrade() {
            let mut screen = screen.borrow_mut();
            screen.filters = Filters::default();
            screen.show_shop(&window);
        }
    });
}
