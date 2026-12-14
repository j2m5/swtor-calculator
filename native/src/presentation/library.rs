use super::*;
use crate::{DialogKind, Dialogs, ItemEditorController, OperationsController, Page, SavedBuild};
use swtor_core::saves::BuildStore;

impl Screen {
    pub(super) fn store(&self) -> Result<&BuildStore, String> {
        if let Some(store) = self.database.get() {
            return Ok(store);
        }
        let opened = BuildStore::open_default()?;
        Ok(self.database.get_or_init(|| opened))
    }

    pub(super) fn list_builds(&self, window: &CalculatorWindow) {
        match self.store().and_then(BuildStore::list) {
            Ok(entries) => {
                window.set_builds_unavailable(false);
                window.set_saved_builds(model(
                    entries
                        .into_iter()
                        .map(|b| SavedBuild {
                            key: b.key.into(),
                            name: b.name.into(),
                        })
                        .collect(),
                ));
            }
            Err(error) => {
                window.set_builds_unavailable(true);
                window.set_saved_builds(model(Vec::new()));
                window.set_status(format!("Не удалось открыть список билдов. {error}").into());
            }
        }
    }

    fn navigate(&mut self, window: &CalculatorWindow, page: Page) {
        if page == window.get_page() && page == Page::Home {
            return;
        }
        window.global::<ItemEditorController>().invoke_close();
        window.global::<Dialogs>().invoke_close();
        self.pending_deletion = None;
        window.set_status("".into());
        window.set_page(page);
        match page {
            Page::Home => {
                self.filters = Filters::for_catalog(&self.catalog);
                self.show_shop(window);
                window.set_vendor_comment(self.vendor.greeting().into());
            }
            Page::Dashboard => self.show_dashboard(window),
            Page::Operations => window.global::<OperationsController>().invoke_back(),
            Page::Builds => self.list_builds(window),
        }
    }

    fn show_dashboard(&self, window: &CalculatorWindow) {
        crate::dashboard::refresh(
            window,
            &self.character.stats(&self.catalog),
            &self.character,
            &self.catalog,
        );
    }

    pub(super) fn publish_character(&mut self, window: &CalculatorWindow, character: Character) {
        window.global::<ItemEditorController>().invoke_close();
        self.pending_deletion = None;
        if self.character != character {
            self.character_changed(window);
        }
        self.character = character;
        let bag = self
            .character
            .inventory
            .iter()
            .map(|owned| self.owned_slot_row("", *owned))
            .collect::<Vec<_>>();
        self.bag = Rc::new(VecModel::from(bag));
        window.set_bag_rows(self.bag.clone().into());
        for i in 0..EQUIPMENT_SLOTS.len() {
            self.show_gear_slot(i);
        }
        for i in 0..self.buffs.row_count() {
            let mut row = self.buffs.row_data(i).expect("known buff");
            row.active = self.character.buffs.active(i);
            self.buffs.set_row_data(i, row);
        }
        window.set_balance(self.character.balance.to_string().into());
        self.show_stats(window);
    }

    fn restore(&mut self, window: &CalculatorWindow, character: Character) {
        self.publish_character(window, character);
        if window.get_page() == Page::Home {
            self.filters = Filters::for_catalog(&self.catalog);
            self.show_shop(window);
            window.set_vendor_comment(self.vendor.greeting().into());
            window.invoke_reset_home_view();
        } else {
            self.navigate(window, Page::Home);
        }
    }

    fn load_by_key(&mut self, window: &CalculatorWindow, key: &str) -> Result<(), String> {
        if key.trim().is_empty() {
            return Err("Введи ключ билда".into());
        }
        let character = self.store()?.load(key, &self.catalog)?;
        self.restore(window, character);
        window.set_status("Билд загружен".into());
        Ok(())
    }

    fn submit(&mut self, window: &CalculatorWindow) -> Result<(), String> {
        let dialog = window.global::<Dialogs>();
        let input = dialog.get_value();
        let value = input.as_str();
        let message = match dialog.get_kind() {
            DialogKind::Save => {
                let value = value.trim();
                if value.is_empty() {
                    return Err("Введи имя билда".into());
                }
                let key = if dialog.get_subject().is_empty() {
                    self.store()?.save(value, &self.character, &self.catalog)?
                } else {
                    let (turn, character) = self
                        .agent_save_request
                        .as_ref()
                        .filter(|(turn, _)| turn.id == dialog.get_subject().as_str())
                        .ok_or("Запрос на сохранение не найден")?;
                    let key =
                        self.store()?
                            .name_turn_build(turn, value, character, &self.catalog)?;
                    let chat = turn.chat_id.clone();
                    let weak = window.as_weak();
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        if let Some(window) = weak.upgrade() {
                            let panel = window.global::<crate::AlfeController>();
                            if panel.get_opened() && panel.get_selected_id().as_str() == chat {
                                panel.invoke_select_chat(chat.into());
                            }
                        }
                    });
                    key
                };
                self.agent_save_request = None;
                format!("Билд «{value}» сохранён. Ключ {key}")
            }
            DialogKind::Load => {
                self.load_by_key(window, value)?;
                String::from("Билд загружен")
            }
            DialogKind::DeleteBuild => {
                let removed = self.store()?.delete(value)?;
                if removed {
                    format!("Билд «{}» удалён", dialog.get_subject())
                } else {
                    String::from("Эту запись уже удалили")
                }
            }
            DialogKind::ResetCharacter => {
                self.restore(window, Character::default());
                String::from("Текущий билд сброшен")
            }
            DialogKind::DeleteItem => {
                let (slot, owned) = self.pending_deletion.take().ok_or("Предмет не выбран")?;
                self.delete_bag_item(window, slot, owned)?;
                String::from("Предмет удалён")
            }
            DialogKind::None | DialogKind::DeleteChat => return Ok(()),
        };
        dialog.invoke_close();
        window.set_status(message.into());
        if window.get_page() == Page::Builds {
            self.list_builds(window);
        }
        Ok(())
    }
}

pub(super) fn attach(window: &CalculatorWindow, screen: Rc<RefCell<Screen>>) {
    let weak = window.as_weak();
    let state = screen.clone();
    window.on_navigate(move |page| {
        if let Some(window) = weak.upgrade() {
            state.borrow_mut().navigate(&window, page);
        }
    });
    let weak = window.as_weak();
    let state = screen.clone();
    window.on_refresh_builds(move || {
        if let Some(window) = weak.upgrade() {
            window.set_status("".into());
            state.borrow().list_builds(&window);
        }
    });
    let weak = window.as_weak();
    let state = screen.clone();
    window.on_load_build(move |key| {
        if let Some(window) = weak.upgrade() {
            if let Err(message) = state.borrow_mut().load_by_key(&window, key.as_str()) {
                window.set_status(message.into());
            }
        }
    });
    let weak = window.as_weak();
    let state = screen.clone();
    window.on_request_item_deletion(move |index| {
        if let Some(window) = weak.upgrade() {
            let mut screen = state.borrow_mut();
            if let Ok(i) = usize::try_from(index) {
                if let Some(&Some(owned)) = screen.character.inventory.get(i) {
                    screen.pending_deletion = Some((i, owned));
                    let name = &screen.items[owned.item].name;
                    let subject = if screen
                        .character
                        .modifications
                        .get(&owned.id)
                        .is_some_and(|s| s.iter().any(Option::is_some))
                    {
                        format!("«{name}» и установленные в него модификации")
                    } else {
                        name.to_string()
                    };
                    window.global::<Dialogs>().invoke_open(
                        DialogKind::DeleteItem,
                        "".into(),
                        subject.into(),
                    );
                }
            }
        }
    });
    let weak = window.as_weak();
    window
        .global::<Dialogs>()
        .on_submit_calculator_action(move || {
            if let Some(window) = weak.upgrade() {
                if let Err(message) = screen.borrow_mut().submit(&window) {
                    window.global::<Dialogs>().set_error(message.into());
                }
            }
        });
}
