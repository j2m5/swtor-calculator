use std::path::PathBuf;
use swtor_core::saves::{BuildStore, TurnStatus};
use swtor_core::{Catalog, Character};

struct TestFile(PathBuf);
impl TestFile {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        Self(std::env::temp_dir().join(format!(
            "swtor-alfe-chats-{}-{}.sqlite3",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )))
    }
    fn open(&self) -> BuildStore {
        BuildStore::open(&self.0).unwrap()
    }
}
impl Drop for TestFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn history_survives_restart_and_a_repeated_prompt_is_a_new_turn() {
    let file = TestFile::new();
    let db = file.open();
    assert!(db.begin_turn(None, "  ").is_err());
    assert!(db.chats().unwrap().is_empty());
    let first = db.begin_turn(None, "Купи два").unwrap();
    let other = db.begin_turn(None, "Совет для танка").unwrap();
    assert_ne!(other.chat_id, first.chat_id);
    assert!(
        db.finish_turn(&first, "Куплено два", "[]", None)
            .unwrap()
            .applied
    );
    let second = db.begin_turn(Some(&first.chat_id), "Купи два").unwrap();
    assert_ne!(first.id, second.id);
    drop(db);
    let db = file.open();
    let turns = db.turns(&first.chat_id).unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].answer, "Куплено два");
    assert_eq!(turns[1].status, TurnStatus::Pending);
    assert_eq!(db.chats().unwrap()[0].id, first.chat_id);
    assert_eq!(db.turns(&other.chat_id).unwrap().len(), 1);
    assert!(db.list().unwrap().is_empty());
}

#[test]
fn retry_supersedes_an_interrupted_attempt_and_explicit_save_is_atomic() {
    let file = TestFile::new();
    let first_db = file.open();
    let original = first_db.begin_turn(None, "Сохрани билд").unwrap();
    let db = file.open();
    let retry = db.retry_turn(&original.chat_id, &original.id).unwrap();
    let catalog = Catalog::load();
    let subject = Character::default();
    assert!(first_db
        .finish_turn(&original, "Устарело", "[]", None)
        .is_err());
    assert!(db
        .finish_turn(&retry, "Есть", "[]", Some((" ", &subject, &catalog)))
        .is_err());
    assert!(db.list().unwrap().is_empty());
    assert_eq!(
        db.turns(&retry.chat_id).unwrap()[0].status,
        TurnStatus::Pending
    );
    let result = db
        .finish_turn(
            &retry,
            "Готово",
            "[]",
            Some(("Мой билд", &subject, &catalog)),
        )
        .unwrap();
    assert!(result.applied);
    let repeat = first_db
        .finish_turn(
            &original,
            "Ещё раз",
            "[]",
            Some(("Другой", &subject, &catalog)),
        )
        .unwrap();
    assert!(!repeat.applied);
    assert_eq!(result.saved_key, repeat.saved_key);
    assert_eq!(db.list().unwrap().len(), 1);
    assert_eq!(
        db.load(&result.saved_key.unwrap(), &catalog).unwrap(),
        subject
    );
    assert!(db.retry_turn(&retry.chat_id, &retry.id).is_err());
}

#[test]
fn failed_or_cancelled_turns_keep_the_user_message_and_can_retry() {
    let file = TestFile::new();
    let db = file.open();
    let first = db.begin_turn(None, "Hello").unwrap();
    db.fail_turn(&first, "Соединение прервано").unwrap();
    assert!(db.finish_turn(&first, "Поздний ответ", "[]", None).is_err());
    let retry = db.retry_turn(&first.chat_id, &first.id).unwrap();
    assert!(db.fail_turn(&first, "Другая ошибка").is_err());
    db.finish_turn(&retry, "Hello again", "[]", None).unwrap();
    let history = file.open().turns(&first.chat_id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].prompt, "Hello");
    assert_eq!(history[0].answer, "Hello again");
    assert_eq!(history[0].status, TurnStatus::Done);
}

#[test]
fn naming_a_completed_turn_uses_the_same_build_key_on_repeat() {
    let file = TestFile::new();
    let db = file.open();
    let catalog = Catalog::load();
    let character = Character::default();
    let request = db.begin_turn(None, "Сохрани").unwrap();
    assert!(db
        .name_turn_build(&request, "Test", &character, &catalog)
        .is_err());
    db.finish_turn(&request, "Как назвать билд?", "[]", None)
        .unwrap();
    let key = db
        .name_turn_build(&request, "Рейд", &character, &catalog)
        .unwrap();
    assert_eq!(
        db.name_turn_build(&request, "Повтор", &character, &catalog)
            .unwrap(),
        key
    );
    assert_eq!(db.list().unwrap().len(), 1);
    let history = file.open().turns(&request.chat_id).unwrap();
    assert_eq!(history[0].saved_key.as_ref(), Some(&key));
    assert!(!history[0].created.is_empty());
}

#[test]
fn chat_title_keeps_the_discipline_at_the_end_of_an_ordinary_request() {
    let file = TestFile::new();
    let db = file.open();
    let request = "Хочу собрать билд для ситха джаггернаута в дисциплине венженс";
    db.begin_turn(None, request).unwrap();
    assert_eq!(db.chats().unwrap()[0].title, request);
    db.begin_turn(None, &"вещь ".repeat(100)).unwrap();
    let title = &db.chats().unwrap()[0].title;
    assert!(title.ends_with('…') && title.chars().count() <= 161);
}

#[test]
fn deleting_chat_removes_only_its_history_and_preserves_named_builds_after_restart() {
    let file = TestFile::new();
    let db = file.open();
    let catalog = Catalog::load();
    let character = Character::default();
    let first = db.begin_turn(None, "duplicate title").unwrap();
    db.finish_turn(&first, "first answer", "[1]", None).unwrap();
    let saved_key = db
        .name_turn_build(&first, "Keep me", &character, &catalog)
        .unwrap();
    let second = db.begin_turn(None, "duplicate title").unwrap();
    db.finish_turn(&second, "second answer", "[2]", None)
        .unwrap();

    assert!(db.delete_chat(&first.chat_id).unwrap());
    assert!(!db.delete_chat(&first.chat_id).unwrap());
    drop(db);

    let reopened = file.open();
    let chats = reopened.chats().unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0].id, second.chat_id);
    assert_eq!(reopened.turns(&first.chat_id).unwrap().len(), 0);
    assert_eq!(reopened.turns(&second.chat_id).unwrap().len(), 1);
    assert_eq!(reopened.list().unwrap().len(), 1);
    assert_eq!(reopened.load(&saved_key, &catalog).unwrap(), character);
}

#[test]
fn deleting_chat_invalidates_stale_pending_saves_across_connections() {
    let file = TestFile::new();
    let deleter = file.open();
    let pending = deleter.begin_turn(None, "pending request").unwrap();
    let completed = deleter.begin_turn(None, "completed request").unwrap();
    deleter
        .finish_turn(&completed, "reply", "[]", None)
        .unwrap();
    let other = file.open();
    let catalog = Catalog::load();
    let character = Character::default();

    assert!(deleter.delete_chat(&pending.chat_id).unwrap());
    assert!(deleter.delete_chat(&completed.chat_id).unwrap());
    assert!(other
        .finish_turn(
            &pending,
            "late answer",
            "[]",
            Some(("must not save", &character, &catalog)),
        )
        .is_err());
    assert!(other
        .name_turn_build(&completed, "must not save", &character, &catalog)
        .is_err());
    assert!(other.list().unwrap().is_empty());
    assert!(other.chats().unwrap().is_empty());
}

#[test]
fn deleting_chat_rejects_an_empty_id() {
    let file = TestFile::new();
    let store = file.open();
    for id in ["  ", "\0"] {
        let error = store.delete_chat(id).unwrap_err();
        assert!(error.starts_with("Идентификатор чата "), "{error}");
    }
}

fn clarification_report(question: &str, options: &[&str]) -> String {
    serde_json::json!([{"tool":"clarify","result":{"question":question,"options":options}}])
        .to_string()
}

#[test]
fn clarification_choices_are_validated_and_can_be_replied_to_once_after_restart() {
    let file = TestFile::new();
    let db = file.open();
    let question = "Which discipline?";
    let asked = db.begin_turn(None, "help me").unwrap();
    db.finish_turn(
        &asked,
        question,
        &clarification_report(question, &["Arsenal  Plus", "Medicine"]),
        None,
    )
    .unwrap();
    drop(db);

    let reopened = file.open();
    let stored = &reopened.turns(&asked.chat_id).unwrap()[0];
    assert_eq!(stored.reply_options(), vec!["Arsenal  Plus", "Medicine"]);
    let choice = reopened
        .begin_choice(&asked.chat_id, &asked.id, "Arsenal  Plus")
        .unwrap()
        .unwrap();
    assert_eq!(
        reopened.turns(&asked.chat_id).unwrap()[1].prompt,
        "Arsenal  Plus"
    );
    let second_connection = file.open();
    assert!(second_connection
        .begin_choice(&asked.chat_id, &asked.id, "Medicine")
        .unwrap()
        .is_none());
    assert_eq!(choice.chat_id, asked.chat_id);
}

#[test]
fn clarification_choices_reject_stale_wrong_chat_and_unoffered_clicks() {
    let file = TestFile::new();
    let db = file.open();
    let first = db.begin_turn(None, "first").unwrap();
    db.finish_turn(&first, "Pick", &clarification_report("Pick", &["A"]), None)
        .unwrap();
    let second = db.begin_turn(Some(&first.chat_id), "manual").unwrap();
    assert!(db
        .begin_choice(&first.chat_id, &first.id, "A")
        .unwrap()
        .is_none());
    assert!(db
        .begin_choice(&second.chat_id, &first.id, "A")
        .unwrap()
        .is_none());
    assert!(db
        .begin_choice(&first.chat_id, &first.id, "B")
        .unwrap()
        .is_none());
    let other = db.begin_turn(None, "other chat").unwrap();
    assert!(db
        .begin_choice(&other.chat_id, &first.id, "A")
        .unwrap()
        .is_none());

    let failed = db.begin_turn(Some(&other.chat_id), "newer").unwrap();
    db.fail_turn(&failed, "unavailable").unwrap();
    assert!(db
        .begin_choice(&other.chat_id, &other.id, "A")
        .unwrap()
        .is_none());
}

#[test]
fn clarification_report_ignores_mismatched_malformed_and_excess_choices() {
    let file = TestFile::new();
    let db = file.open();
    let turn = db.begin_turn(None, "question").unwrap();
    let reports = serde_json::json!([
      {"tool":"clarify","result":{"question":"other","options":["wrong"]}},
      {"tool":"clarify","error":"failed"},
      {"tool":"clarify","result":{"question":"Q","error":"failed","options":["must not appear"]}},
      {"tool":"clarify","result":{"question":"Q","options":["A","", "a", "B\nC","B\tC","B\u{1}C","B","C","D","E","F","G","X" ]}}
    ]).to_string();
    db.finish_turn(&turn, "Q", &reports, None).unwrap();
    assert_eq!(
        db.turns(&turn.chat_id).unwrap()[0].reply_options(),
        vec!["A", "B", "C", "D", "E", "F"]
    );
}
