use super::{row, AlfeController, CalculatorWindow};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Clipboard, Key, Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, LogicalPosition, Model, PhysicalSize, PlatformError, Rgb8Pixel, VecModel,
    Window,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

// Use the calculator's software renderer and a private clipboard for pointer and keyboard tests.
struct ChatPlatform {
    window: Rc<MinimalSoftwareWindow>,
    clipboard: Rc<RefCell<String>>,
    clipboard_reads: Rc<Cell<usize>>,
}

impl Platform for ChatPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }

    fn set_clipboard_text(&self, text: &str, clipboard: Clipboard) {
        if clipboard == Clipboard::DefaultClipboard {
            self.clipboard.replace(text.to_owned());
        }
    }

    fn clipboard_text(&self, clipboard: Clipboard) -> Option<String> {
        self.clipboard_reads.set(self.clipboard_reads.get() + 1);
        (clipboard == Clipboard::DefaultClipboard).then(|| self.clipboard.borrow().clone())
    }
}

fn shortcut(window: &Window, letter: &str) {
    modified_key(window, Key::Control, letter);
}

fn modified_key(window: &Window, modifier: Key, letter: &str) {
    for key in [modifier.into(), letter.into()] {
        window.dispatch_event(WindowEvent::KeyPressed { text: key });
    }
    for key in [letter.into(), modifier.into()] {
        window.dispatch_event(WindowEvent::KeyReleased { text: key });
    }
}

#[test]
fn saved_key_copies_and_pastes_into_load_dialog_in_both_layouts() {
    use crate::{DialogKind, Dialogs, Page, SavedBuild};

    let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let clipboard = Rc::new(RefCell::new(String::new()));
    slint::platform::set_platform(Box::new(ChatPlatform {
        window: adapter.clone(),
        clipboard: clipboard.clone(),
        clipboard_reads: Default::default(),
    }))
    .unwrap();
    let ui = CalculatorWindow::new().unwrap();
    let key = "82db47902ca04bb0b3473e96cf2d457f";
    ui.set_saved_builds(
        Rc::new(VecModel::from(vec![SavedBuild {
            name: "Хил".into(),
            key: key.into(),
        }]))
        .into(),
    );
    ui.set_page(Page::Builds);
    ui.show().unwrap();
    adapter.set_size(PhysicalSize::new(1500, 745));
    let mut pixels = vec![Rgb8Pixel::default(); 1500 * 745];
    let mut draw = || {
        adapter.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, 1500);
        });
    };
    let click = |x, y| {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        ui.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        ui.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    let dialog = ui.global::<Dialogs>();
    for (select_all, copy, paste) in [("a", "c", "v"), ("ф", "с", "м"), ("Ф", "С", "М")] {
        draw();
        click(713.0, 260.0);
        clipboard.replace("previous".into());
        shortcut(ui.window(), select_all);
        shortcut(ui.window(), paste);
        shortcut(ui.window(), copy);
        assert_eq!(
            clipboard.borrow().as_str(),
            key,
            "copy saved key with Ctrl+{copy}"
        );

        dialog.invoke_open(DialogKind::Load, "old".into(), "".into());
        draw();
        shortcut(ui.window(), select_all);
        shortcut(ui.window(), paste);
        assert_eq!(
            dialog.get_value().as_str(),
            key,
            "paste key with Ctrl+{paste}"
        );
        clipboard.borrow_mut().clear();
        shortcut(ui.window(), select_all);
        shortcut(ui.window(), copy);
        assert_eq!(clipboard.borrow().as_str(), key, "copy from load dialog");
        dialog.invoke_close();
        draw();
    }

    ui.set_page(Page::Home);
    ui.set_shop_search("Крит 296".into());
    draw();
    click(90.0, 237.0);
    shortcut(ui.window(), "ф");
    shortcut(ui.window(), "с");
    assert_eq!(clipboard.borrow().as_str(), "Крит 296", "copy shop search");
}

#[test]
fn composer_pastes_multiline_clipboard_at_selection_with_layout_and_command_shortcuts() {
    let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let clipboard = Rc::new(RefCell::new("Синий стим\nEndurance +264".to_owned()));
    let clipboard_reads = Rc::new(Cell::new(0));
    slint::platform::set_platform(Box::new(ChatPlatform {
        window: adapter.clone(),
        clipboard: clipboard.clone(),
        clipboard_reads: clipboard_reads.clone(),
    }))
    .unwrap();
    let ui = CalculatorWindow::new().unwrap();
    let chat = ui.global::<AlfeController>();
    let sends = Rc::new(RefCell::new(Vec::new()));
    let recorded = sends.clone();
    let weak = ui.as_weak();
    chat.on_send(move || {
        recorded.borrow_mut().push(
            weak.upgrade()
                .unwrap()
                .global::<AlfeController>()
                .get_draft(),
        );
    });
    chat.set_opened(true);
    ui.show().unwrap();
    adapter.set_size(PhysicalSize::new(1500, 745));
    let mut pixels = vec![Rgb8Pixel::default(); 1500 * 745];
    adapter.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, 1500);
    });
    // Winit dispatches Command as Control on macOS, for either side of the keyboard.
    for modifier in [Key::Control, Key::ControlR] {
        for paste in ["v", "V", "м", "М"] {
            chat.set_draft("Заменить черновик".into());
            modified_key(ui.window(), modifier, "a");
            modified_key(ui.window(), modifier, paste);
            assert_eq!(
                chat.get_draft().as_str(),
                "Синий стим\nEndurance +264",
                "{modifier:?}+{paste:?} replaces selection"
            );
            modified_key(ui.window(), modifier, paste);
            assert_eq!(
                chat.get_draft().as_str(),
                "Синий стим\nEndurance +264Синий стим\nEndurance +264",
                "{modifier:?}+{paste:?} inserts at caret"
            );
            assert!(sends.borrow().is_empty(), "pasting newlines must not send");
        }
    }
    modified_key(
        ui.window(),
        Key::Shift,
        slint::SharedString::from(Key::Return).as_str(),
    );
    assert!(chat.get_draft().ends_with('\n'));
    assert!(sends.borrow().is_empty(), "Shift+Enter must keep editing");
    let reads = clipboard_reads.get();
    for modifier in [Key::Meta, Key::MetaR] {
        modified_key(ui.window(), modifier, "v");
        assert_eq!(
            clipboard_reads.get(),
            reads,
            "Meta+V must not read the paste clipboard"
        );
    }
    let unchanged = chat.get_draft();
    // U+0016 is Slint's Right Control key, not an unambiguous paste character.
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::ControlR.into(),
    });
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::ControlR.into(),
    });
    assert_eq!(
        chat.get_draft(),
        unchanged,
        "Right Control alone must not paste"
    );
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Return.into(),
    });
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Return.into(),
    });
    assert_eq!(sends.borrow().len(), 1, "Enter still sends exactly once");
    assert_eq!(sends.borrow()[0], chat.get_draft());
    let draft = "left RIGHT tail";
    chat.set_draft(draft.into());
    // Home scrolls on macOS. Arrow keys move the caret on all three platforms.
    let to_start = std::iter::repeat_n(Key::LeftArrow, draft.len());
    let past_prefix = std::iter::repeat_n(Key::RightArrow, "left ".len());
    for key in to_start.chain(past_prefix) {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    }
    for _ in 0..5 {
        modified_key(
            ui.window(),
            Key::Shift,
            slint::SharedString::from(Key::RightArrow).as_str(),
        );
    }
    let previous = clipboard.borrow().clone();
    shortcut(ui.window(), "с");
    assert_eq!(
        clipboard.borrow().as_str(),
        "RIGHT",
        "copy only the selection"
    );
    clipboard.replace(previous);
    shortcut(ui.window(), "м");
    assert_eq!(
        chat.get_draft().as_str(),
        "left Синий стим\nEndurance +264 tail",
        "paste replaces only the selected range"
    );
    assert_eq!(sends.borrow().len(), 1, "multiline paste must not send");
    assert_eq!(&*clipboard.borrow(), "Синий стим\nEndurance +264");
}

#[test]
fn opening_alfe_picks_a_build_example_that_stays_until_reopened() {
    let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(ChatPlatform {
        window: adapter.clone(),
        clipboard: Default::default(),
        clipboard_reads: Default::default(),
    }))
    .unwrap();
    let ui = CalculatorWindow::new().unwrap();
    let screen = Rc::new(RefCell::new(super::Screen::new(&ui)));
    let store = swtor_core::saves::BuildStore::open(":memory:").unwrap();
    screen.borrow().database.set(store).ok().unwrap();
    super::attach(&ui, screen);
    ui.show().unwrap();
    adapter.set_size(PhysicalSize::new(1500, 745));
    let chat = ui.global::<AlfeController>();
    let quota_reads = Rc::new(std::cell::Cell::new(0));
    let reads = quota_reads.clone();
    chat.on_refresh_quota(move || reads.set(reads.get() + 1));
    let mut pixels = vec![Rgb8Pixel::default(); 1500 * 745];
    let mut draw = || {
        adapter.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, 1500);
        });
    };
    let click = |x| {
        let position = LogicalPosition::new(x, 474.0);
        let button = PointerEventButton::Left;
        ui.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        ui.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        chat.get_draft().to_string()
    };

    let mut previous = String::new();
    for opened in 1..=3 {
        chat.invoke_open();
        assert_eq!(quota_reads.get(), opened);
        draw();
        let prompt = click(690.0);
        let profile =
            swtor_core::alfe::resolve_discipline(&prompt).expect("playable build example");
        assert!(profile
            .name
            .split('/')
            .any(|name| prompt == format!("Собери билд для {name}")));
        assert_ne!(
            prompt, previous,
            "reopening the panel should change the suggestion"
        );
        assert_eq!(click(1040.0), "Покажи характеристики персонажа");
        chat.invoke_new_chat();
        draw();
        assert_eq!(
            click(690.0),
            prompt,
            "the example should stay the same inside the open panel"
        );
        assert_eq!(
            chat.get_messages().row_count(),
            0,
            "clicking an example only fills the draft"
        );
        previous = prompt;
        chat.invoke_close();
        draw();
    }
}

#[test]
fn clicking_a_stored_clarification_sends_one_visible_choice_and_keeps_the_draft() {
    let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(ChatPlatform {
        window: adapter.clone(),
        clipboard: Default::default(),
        clipboard_reads: Default::default(),
    }))
    .unwrap();
    let ui = CalculatorWindow::new().unwrap();
    let screen = Rc::new(RefCell::new(super::Screen::new(&ui)));
    let store = swtor_core::saves::BuildStore::open(":memory:").unwrap();
    let original = store.begin_turn(None, "Собери билд на сорка").unwrap();
    let question = "Какую дисциплину использовать для билда?";
    let reports = serde_json::json!([{"tool":"clarify","arguments":{},"result":{
        "question":question,"options":["Отмена","Corruption"]
    }}]);
    store
        .finish_turn(&original, question, &reports.to_string(), None)
        .unwrap();
    let other = store.begin_turn(None, "Ещё один билд").unwrap();
    store
        .finish_turn(&other, question, &reports.to_string(), None)
        .unwrap();
    screen.borrow().database.set(store).ok().unwrap();
    super::attach(&ui, screen.clone());
    ui.show().unwrap();
    adapter.set_size(PhysicalSize::new(1500, 745));
    let chat = ui.global::<AlfeController>();
    chat.on_refresh_quota(|| {});
    chat.invoke_open();
    chat.invoke_select_chat(original.chat_id.as_str().into());
    chat.set_draft("Мой ещё не отправленный вопрос".into());
    let mut pixels = vec![Rgb8Pixel::default(); 1500 * 745];
    adapter.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, 1500);
    });
    // First reply directly beneath the assistant's single-line question.
    let position = LogicalPosition::new(485.0, 341.0);
    for _ in 0..2 {
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    }
    let turns = screen
        .borrow()
        .store()
        .unwrap()
        .turns(&original.chat_id)
        .unwrap();
    assert_eq!(
        turns.len(),
        2,
        "one click must post a user turn, double-click must not repeat it"
    );
    assert_eq!(turns[1].prompt, "Отмена");
    assert_eq!(chat.get_draft().as_str(), "Мой ещё не отправленный вопрос");
    let old = chat.get_messages().row_data(1).unwrap();
    assert!(!old.choices_active && old.options.row_count() == 2);

    chat.invoke_select_chat(other.chat_id.as_str().into());
    let open = chat.get_messages().row_data(1).unwrap();
    assert!(open.choices_active);
    chat.set_draft("Отбой".into());
    chat.invoke_send();
    chat.invoke_choose_reply(open.id, "Corruption".into());
    let turns = screen
        .borrow()
        .store()
        .unwrap()
        .turns(&other.chat_id)
        .unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1].prompt, "Отбой");
    assert!(!chat.get_messages().row_data(1).unwrap().choices_active);
    chat.invoke_select_chat(original.chat_id.as_str().into());
    assert_eq!(chat.get_draft().as_str(), "Мой ещё не отправленный вопрос");
}

#[test]
fn copy_selection_and_whole_chat_messages_with_english_and_russian_shortcuts() {
    let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let clipboard = Rc::new(RefCell::new(String::new()));
    slint::platform::set_platform(Box::new(ChatPlatform {
        window: adapter.clone(),
        clipboard: clipboard.clone(),
        clipboard_reads: Rc::new(Cell::new(0)),
    }))
    .unwrap();
    let ui = CalculatorWindow::new().unwrap();
    let chat = ui.global::<AlfeController>();
    chat.set_opened(true);
    chat.set_draft("Мой черновик".into());
    ui.show().unwrap();
    adapter.set_size(PhysicalSize::new(1500, 745));
    let mut pixels = vec![Rgb8Pixel::default(); 1500 * 745];
    let message = "Синий стим\nEndurance +264";
    for (role, revealing, select_all, copy) in [
        ("user", false, "a", "c"),
        ("assistant", true, "ф", "с"),
        ("assistant", false, "a", "c"),
        ("tool", false, "ф", "с"),
        ("error", false, "a", "c"),
    ] {
        let rows = Rc::new(VecModel::from(vec![row("1", role, message, "", false)]));
        chat.set_messages(rows.clone().into());
        chat.set_revealing(revealing);
        adapter.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, 1500);
        });
        clipboard.borrow_mut().clear();
        let x = if role == "user" { 539.0 } else { 447.0 };
        let start = LogicalPosition::new(x, 208.0);
        let end = LogicalPosition::new(x + 115.0, 208.0);
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: start,
            button: PointerEventButton::Left,
        });
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: end });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: end,
            button: PointerEventButton::Left,
        });
        adapter.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, 1500);
        });
        let highlighted = (195..231).any(|y| {
            pixels[y * 1500 + x as usize..y * 1500 + x as usize + 115]
                .iter()
                .any(|pixel| (pixel.r, pixel.g, pixel.b) == (0x32, 0x60, 0x74))
        });
        assert!(highlighted, "the mouse selection must be visible in {role}");
        shortcut(ui.window(), copy);
        assert_eq!(&*clipboard.borrow(), "Синий стим", "selection in {role}");

        let full_text = if revealing {
            let next_words = format!("{message} и Defense +109");
            rows.set_row_data(0, row("1", role, &next_words, "", false));
            adapter.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, 1500);
            });
            clipboard.borrow_mut().clear();
            shortcut(ui.window(), copy);
            assert_eq!(
                &*clipboard.borrow(),
                "Синий стим",
                "selection while revealing more words"
            );
            next_words
        } else {
            message.to_owned()
        };
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Backspace.into(),
        });
        ui.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Backspace.into(),
        });
        shortcut(ui.window(), select_all);
        shortcut(ui.window(), copy);
        assert_eq!(
            &*clipboard.borrow(),
            &full_text,
            "read-only multiline {role}"
        );
        assert_eq!(chat.get_draft().as_str(), "Мой черновик");
    }
}
