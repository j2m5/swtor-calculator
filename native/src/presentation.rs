use crate::{BuffRow, CalculatorWindow, FilterOption, ItemRow, SlotRow, StatRow};
use serde::Deserialize;
use slint::{Color, ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use swtor_core::{
    saves::BuildStore, ActionError, Catalog, Character, Item, OwnedItem, Stats, EQUIPMENT_SLOTS,
};

mod alfe;
mod editor;
mod library;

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
const QUALITIES: &[&str] = &["prototype", "artifact", "legendary", "moddable"];

fn choices(group: &str) -> &'static [&'static str] {
    match group {
        "category" => CATEGORIES,
        "quality" => QUALITIES,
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

struct Filters {
    name: slint::SharedString,
    categories: Vec<&'static str>,
    qualities: Vec<&'static str>,
    ratings: Vec<u32>,
    rating_choices: Vec<u32>,
}

#[cfg(test)]
impl Default for Filters {
    fn default() -> Self {
        Self::for_catalog(&Catalog::load())
    }
}

fn toggle_value<T: PartialEq>(selected: &mut Vec<T>, value: T) {
    if let Some(position) = selected.iter().position(|v| *v == value) {
        selected.remove(position);
    } else {
        selected.push(value);
    }
}

impl Filters {
    fn for_catalog(catalog: &Catalog) -> Self {
        let mut augment_ratings: Vec<_> = catalog
            .items
            .iter()
            .filter(|item| item.category == "augment" && !item.is_archived())
            .map(|item| item.rating)
            .collect();
        augment_ratings.sort_unstable();
        augment_ratings.dedup();
        let mut rating_choices = vec![340, 380];
        for rating in augment_ratings {
            if !rating_choices.contains(&rating) {
                rating_choices.push(rating);
            }
        }
        Self {
            name: Default::default(),
            categories: Vec::new(),
            qualities: Vec::new(),
            ratings: Vec::new(),
            rating_choices,
        }
    }

    fn toggle(&mut self, group: &str, value: &str) {
        if group == "rating" {
            if let Ok(rating) = value.parse::<u32>() {
                if self.rating_choices.contains(&rating) {
                    toggle_value(&mut self.ratings, rating);
                }
            }
            return;
        }
        let Some(&known) = choices(group).iter().find(|v| **v == value) else {
            return;
        };
        match group {
            "category" => toggle_value(&mut self.categories, known),
            "quality" => toggle_value(&mut self.qualities, known),
            _ => {}
        }
    }

    fn options(&self, group: &str) -> Vec<FilterOption> {
        if group == "rating" {
            return self
                .rating_choices
                .iter()
                .map(|rating| {
                    let value: slint::SharedString = rating.to_string().into();
                    FilterOption {
                        label: value.clone(),
                        value,
                        selected: self.ratings.contains(rating),
                    }
                })
                .collect();
        }
        choices(group)
            .iter()
            .map(|&value| FilterOption {
                label: capitalized(value).into(),
                value: value.into(),
                selected: match group {
                    "category" => self.categories.contains(&value),
                    "quality" => self.qualities.contains(&value),
                    _ => false,
                },
            })
            .collect()
    }

    fn visible(&self, catalog: &Catalog) -> Vec<usize> {
        let mut ids = catalog.filter(&self.categories, &self.ratings, &self.qualities);
        let query = self.name.trim().to_lowercase();
        if !query.is_empty() {
            ids.retain(|&id| {
                catalog.items[id]
                    .names()
                    .any(|name| name.to_lowercase().contains(&query))
            });
        }
        ids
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
    .chain((stats.expertise > 0).then(|| ("Ratings", "Expertise", stats.expertise.to_string())))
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VendorComments {
    on_load: Vec<String>,
    on_buy: Vec<String>,
}

impl VendorComments {
    fn load() -> Self {
        serde_json::from_str(include_str!("../data/vendor-comments.json"))
            .expect("parse vendor dialogue")
    }

    fn greeting(&self) -> &str {
        &self.on_load[fastrand::usize(..self.on_load.len())]
    }

    fn after_purchase(&self, previous: &str) -> &str {
        let count = self.on_buy.len();
        let choice = match self.on_buy.iter().position(|line| line == previous) {
            Some(last) if count > 1 => (last + fastrand::usize(1..count)) % count,
            _ => fastrand::usize(..count),
        };
        &self.on_buy[choice]
    }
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
    let rgb = Color::from_rgb_u8;
    let gold = rgb(0xe9, 0xbd, 0x54);
    let (quality, name_color) = match item.quality.as_str() {
        "prototype" => (rgb(0x1d, 0x8c, 0xfe), rgb(0x61, 0xaf, 0xff)),
        "artifact" => (rgb(0x6c, 0x14, 0xc8), rgb(0xb6, 0x8b, 0xf1)),
        "moddable" => (rgb(0xd9, 0x78, 0x0e), rgb(0xff, 0xa2, 0x45)),
        _ => (gold, gold),
    };
    let rating = if item.rating == 0 {
        "не определён".into()
    } else {
        item.rating.to_string()
    };
    let mut detail = Vec::new();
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
    // The source name of the default Kalikoran variant omits its tertiary stat.
    let display_name = item.aliases.iter().find(|alias| {
        item.rating == 380 && alias.strip_prefix(item.name.as_str()).is_some_and(|suffix| {
            matches!(suffix, " (Accuracy)" | " (Alacrity)" | " (Critical)" | " (Absorb)" | " (Shield)")
        })
    }).unwrap_or(&item.name);
    ItemRow {
        id: index as i32,
        name: display_name.as_str().into(),
        icon: icons.get(&item.icon),
        quality,
        name_color,
        detail: detail.join("\n").into(),
        rating: format!("Рейтинг {rating}").into(),
        price: item.price.to_string().into(),
    }
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(rows)).into()
}

struct Screen {
    catalog: Catalog,
    character: Character,
    vendor: VendorComments,
    items: Vec<ItemRow>,
    filters: Filters,
    bag: Rc<VecModel<SlotRow>>,
    gear: Rc<VecModel<SlotRow>>,
    buffs: Rc<VecModel<BuffRow>>,
    database: std::cell::OnceCell<BuildStore>,
    revision: u64,
    alfe_undo: Option<alfe::UndoChange>,
    undo_notes: HashMap<String, String>,
    agent_save_request: Option<(swtor_core::saves::ChatTurnHandle, Character)>,
    pending_deletion: Option<(usize, OwnedItem)>,
}

impl Screen {
    fn character_changed(&mut self, window: &CalculatorWindow) {
        self.revision += 1;
        self.alfe_undo = None;
        window
            .global::<crate::AlfeController>()
            .set_undo_id("".into());
    }

    fn new(window: &CalculatorWindow) -> Self {
        window.set_stat_level(Stats::LEVEL);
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
                .map(|label| SlotRow {
                    label: (*label).into(),
                    ..SlotRow::default()
                })
                .collect::<Vec<_>>(),
        ));
        window.set_bag_rows(bag.clone().into());
        window.set_gear_rows(gear.clone().into());
        window.set_buff_rows(buffs.clone().into());
        window.set_balance(character.balance.to_string().into());
        let vendor = VendorComments::load();
        window.set_vendor_comment(vendor.greeting().into());
        let filters = Filters::for_catalog(&catalog);
        let screen = Self {
            catalog,
            character,
            vendor,
            items,
            filters,
            bag,
            gear,
            buffs,
            database: std::cell::OnceCell::new(),
            revision: 0,
            alfe_undo: None,
            undo_notes: HashMap::new(),
            agent_save_request: None,
            pending_deletion: None,
        };
        screen.show_shop(window);
        screen.show_stats(window);
        screen
    }

    fn show_shop(&self, window: &CalculatorWindow) {
        window.set_shop_search(self.filters.name.clone());
        window.set_type_filters(model(self.filters.options("category")));
        window.set_quality_filters(model(self.filters.options("quality")));
        window.set_rating_filters(model(self.filters.options("rating")));
        self.show_shop_rows(window);
    }

    fn show_shop_rows(&self, window: &CalculatorWindow) {
        let rows = self
            .filters
            .visible(&self.catalog)
            .into_iter()
            .map(|i| self.items[i].clone())
            .collect();
        window.set_shop_rows(model(rows));
    }

    fn show_stats(&self, window: &CalculatorWindow) {
        let stats = self.character.stats(&self.catalog);
        window.set_stat_rows(model(stat_rows(&stats)));
        if window.get_page() == crate::Page::Dashboard {
            crate::dashboard::refresh(window, &stats, &self.character, &self.catalog);
        }
    }

    fn show_bag_cell(&self, i: usize) {
        // Taking a legacy overflow item moves the last cell into its place.
        // Only the source and the old tail can change.
        while self.bag.row_count() > self.character.inventory.len() {
            self.bag.remove(self.bag.row_count() - 1);
        }
        if let Some(&owned) = self.character.inventory.get(i) {
            self.bag.set_row_data(i, self.owned_slot_row("", owned));
        }
    }

    fn show_gear_slot(&self, i: usize) {
        self.gear.set_row_data(
            i,
            self.owned_slot_row(EQUIPMENT_SLOTS[i], self.character.equipment[i]),
        );
    }

    fn apply(
        &mut self,
        window: &CalculatorWindow,
        action: Action,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let before = self.character.clone();
        let status = match action {
            Action::Buy(index) => {
                let i = usize::try_from(index)?;
                let cell = self.character.buy(&self.catalog, i)?;
                self.show_bag_cell(cell);
                window.set_balance(self.character.balance.to_string().into());
                window.set_vendor_comment(
                    self.vendor
                        .after_purchase(window.get_vendor_comment().as_str())
                        .into(),
                );
                format!("Куплено: {}", self.items[i].name)
            }
            Action::Equip(cell) => {
                let cell = usize::try_from(cell)?;
                let slot = match self.character.equip(&self.catalog, cell) {
                    Err(ActionError::NotEquippable) => {
                        if !window.global::<crate::ItemEditorController>().get_opened() {
                            return Err("Сначала открой предмет для установки модификации".into());
                        }
                        self.editor_install(window, cell)?;
                        return Ok(());
                    }
                    result => result?,
                };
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
                self.refresh_editor(window);
                format!("Снято: {}", self.bag.row_data(cell).unwrap().item.name)
            }
            Action::Move(from, to) => {
                let (from, to) = (usize::try_from(from)?, usize::try_from(to)?);
                self.character.move_item(from, to)?;
                self.show_bag_cell(from);
                self.show_bag_cell(to);
                format!("Предмет перемещён в ячейку {}", to + 1)
            }
            Action::Edit(equipped, index) => {
                let index = usize::try_from(index)?;
                let slots = if equipped {
                    self.character.equipment.as_slice()
                } else {
                    &self.character.inventory
                };
                let owned = slots.get(index).copied().flatten().ok_or("Ячейка пуста")?;
                self.open_editor(window, owned)?;
                String::new()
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
        if self.character != before {
            self.character_changed(window);
        }
        window.set_status(status.into());
        Ok(())
    }
}

enum Action {
    Buy(i32),
    Equip(i32),
    Unequip(i32),
    Move(i32, i32),
    Edit(bool, i32),
    Buff(i32),
}

pub fn attach(window: &CalculatorWindow) {
    let screen = Rc::new(RefCell::new(Screen::new(window)));
    editor::attach(window, screen.clone());
    library::attach(window, screen.clone());
    alfe::attach(window, screen.clone());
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
    let edit = dispatch.clone();
    window.on_edit_item(move |equipped, i| edit(Action::Edit(equipped, i)));
    window.on_move_item(move |from, to| dispatch(Action::Move(from, to)));

    let app = window.as_weak();
    let filtering = screen.clone();
    window.on_shop_search_edited(move |name| {
        if let Some(window) = app.upgrade() {
            let mut screen = filtering.borrow_mut();
            screen.filters.name = name;
            screen.show_shop_rows(&window);
        }
    });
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
            screen.filters = Filters::for_catalog(&screen.catalog);
            screen.show_shop(&window);
        }
    });
}
