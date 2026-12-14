use super::{call, chat, server, AtomicBool, Catalog, Character, ChatMessage};
use crate::alfe::{run, ProviderConfig};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use super::build_dialogue::Dialogue;

fn assert_equipped_grade(catalog: &Catalog, player: &Character, series: u32, rating: u32) {
    let suffix = format!(" {series}");
    assert_eq!(player.equipment.iter().flatten().count(), 14);
    for owned in player.equipment.iter().flatten() {
        let socket = catalog.items[owned.item]
            .components
            .iter()
            .position(|c| c == "augment")
            .expect("augment socket");
        let installed = player.modifications[&owned.id][socket].expect("installed augment");
        let augment = &catalog.items[installed.item];
        assert_eq!(augment.category, "augment");
        assert_eq!(augment.rating, rating, "{}", augment.name);
        assert_eq!(augment.stats.expertise, 0, "{}", augment.name);
        assert!(augment.name.ends_with(&suffix), "{}", augment.name);
    }
}

const GUILD_REBUILD: &str =
    "давай еще пересоберем под гильдейский бафф алакрити чтобы было 1.4с гкд";

fn last_augmented_build() -> Vec<ChatMessage> {
    let mut history = chat("Собери билд для Annihilation");
    let receipt = ChatMessage {
        role: "assistant".into(),
        content: "Билд собран.\n[Calculator results] [{\"tool\":\"prepare_requested_build\",\"result\":[{\"action\":\"assemble\"}]}]".into(),
    };
    history.push(receipt.clone());
    history.extend(chat("пересобери с 318 аугментами"));
    history.push(receipt);
    history
}

pub(super) fn legacy_dialogue(catalog: &Catalog, request: swtor_core::alfe::BuildRequest) -> Dialogue {
    let mut d = Dialogue::new();
    let old = d.begin(&format!("Build {}", request.discipline));
    let prepared = swtor_core::alfe::prepare(catalog, &d.current, &[swtor_core::alfe::GameAction::Assemble { request: request.clone() }]).unwrap();
    let reports = json!([{"tool":"prepare_requested_build","arguments":{"request":request},"result":{"simulation":false,"facts":prepared.facts}}]);
    d.db.finish_turn(&old, "Build assembled.", &reports.to_string(), None).unwrap();
    d.current = prepared.character;
    d.db = swtor_core::saves::BuildStore::open(&d.path).unwrap();
    d
}

pub(super) fn finish_choices(d: &mut Dialogue, mut result: crate::alfe::TurnResult, catalog: &Catalog) -> crate::alfe::TurnResult {
    for _ in 0..8 {
        let Some(state) = result.reports.iter().find(|r| r.tool == "build_choices_state") else { return result };
        let draft: crate::alfe::build_choices::BuildDraft = serde_json::from_value(state.result["draft"].clone()).unwrap();
        use crate::alfe::build_choices::BuildField;
        let question = draft.next_question(catalog).unwrap();
        let index = match question.field {
            BuildField::Gcd => 0,
            BuildField::LightningAlacrity => 0,
            BuildField::Guild => 0,
            BuildField::Stim => question.options.len() - 1,
            BuildField::Reserve => 0,
            BuildField::EntityHelmet => 1,
            BuildField::Priority => 1,
            other => panic!("unexpected field {other:?}: {}", result.text),
        };
        let choice = &question.options[index];
        assert!(result.character.is_none());
        result = d.choose(choice, catalog);
    }
    panic!("choices did not finish: {}", result.text)
}

fn check_guild_rebuild(after_simulation: bool) {
    let mut history = last_augmented_build();
    history.extend(chat(GUILD_REBUILD));
    let resolved = crate::alfe::game_tools::grounded_build(&history).expect("historical guild/GCD intent");
    assert_eq!(resolved.guild, Some(swtor_core::alfe::GuildBonus::Alacrity));
    let catalog = Catalog::load();
    let mut previous = swtor_core::alfe::BuildRequest::for_discipline("Annihilation/Watchman");
    previous.augments = swtor_core::alfe::Augments::Rating(318);
    let mut d = legacy_dialogue(&catalog, previous);
    if after_simulation {
        let read = d.begin("Show current stats");
        d.db.finish_turn(&read, "Current stats.", "[]", None).unwrap();
    }
    let result = d.text(GUILD_REBUILD, &catalog);
    let result = finish_choices(&mut d, result, &catalog);
    let report = result.reports.iter().find(|r| r.tool == "prepare_requested_build").expect(&result.text);
    assert_eq!(report.result["source"], "local_build_choices");
    assert_eq!(report.arguments["request"]["discipline"], "Annihilation/Watchman");
    let player = result.character.expect("equipment applied");
    assert!(player.buffs.guild_alacrity && !player.buffs.guild_critical);
    assert_equipped_grade(&catalog, &player, 86, 318);
    assert!(result.text.contains("595") && result.text.contains("Zeal"), "{}", result.text);
    assert!(d.model.seen.is_empty());
}

#[test]
fn guild_rebuild_applies_one_compact_order_even_after_a_read_only_answer() {
    for after_simulation in [false, true] { check_guild_rebuild(after_simulation); }
}

#[test]
fn guild_rebuild_in_a_new_chat_clarifies_the_discipline_without_a_model_call() {
    let mut history = chat(GUILD_REBUILD);
    let unreachable = ProviderConfig::from_settings(
        Some("http://127.0.0.1:1/v1".into()),
        Some("fixture".into()),
        100,
    )
    .unwrap();
    let answer = run(
        &unreachable,
        &Catalog::load(),
        &Character::default(),
        &history,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(
        answer.text.contains("дисциплин") && answer.character.is_none(),
        "{}",
        answer.text
    );
    history.push(ChatMessage {
        role: "assistant".into(),
        content: answer.text,
    });
    history.extend(chat("Annihilation"));
    let request = crate::alfe::game_tools::grounded_build(&history)
        .expect("the discipline reply retains Zeal and GCD");
    assert_eq!(request.guild, Some(swtor_core::alfe::GuildBonus::Alacrity));
    assert_eq!(request.gcd, Some(swtor_core::alfe::GcdTarget::Standard));
}

#[test]
#[ignore = "one compact synthetic guild rebuild on the approved device"]
fn live_gateway_guild_rebuild() {
    check_live_augment(&ProviderConfig::default(), "Build Annihilation with 318 augments, Zeal, GCD 1.4, no stim, no reserve, balance, raid mask swap");
}

fn fury_augment_history() -> Vec<ChatMessage> {
    let mut history = chat("Собери билд для Fury");
    let applied = json!([{"tool":"prepare_requested_build","result":[{"action":"assemble","detail":"Fury/Concentration"}]}]);
    let preview = json!([{"tool":"simulate","result":[{"action":"assemble","detail":"Fury/Concentration"}]},
                         {"tool":"search_catalog","result":[]}]);
    let question = "Какую дисциплину использовать для билда?";
    for (answer, next) in [
        (
            format!("Билд собран.\n[Calculator results] {applied}"),
            "пересобери под 318 ауги",
        ),
        (question.into(), "Fury"),
        (
            format!("Изменения не применены.\n[Calculator results] {preview}"),
            "пересобери билд под 318 аугменты",
        ),
        (question.into(), "пересобери под 318 ауги"),
    ] {
        history.push(ChatMessage {
            role: "assistant".into(),
            content: answer,
        });
        history.extend(chat(next));
    }
    history
}

fn check_fury_augment_rebuild(history: &[ChatMessage]) {
    let request = crate::alfe::game_tools::grounded_build(history)
        .expect("recover the applied Fury build and the requested augment rating");
    assert_eq!(request.discipline, "Fury/Concentration");
    assert_eq!(request.augments, swtor_core::alfe::Augments::Rating(318));
    let catalog = Catalog::load();
    let mut previous = swtor_core::alfe::BuildRequest::for_discipline("Fury/Concentration");
    previous.augments = swtor_core::alfe::Augments::Rating(318);
    let mut d = legacy_dialogue(&catalog, previous);
    for message in history.iter().skip(2).take(history.len() - 3).filter(|m| m.role == "user") {
        let turn = d.begin(&message.content);
        d.db.finish_turn(&turn, "Previous clarification or read-only reply.", "[]", None).unwrap();
    }
    // The historical transcript above independently checks shorthand grounding,
    // including the bare discipline reply. Production revisions restore the
    // applied typed receipt, even when old clarifications intervened.
    let result = d.text("rebuild with 318 augs", &catalog);
    let result = finish_choices(&mut d, result, &catalog);
    let report = result.reports.iter().find(|r| r.tool == "prepare_requested_build").expect(&result.text);
    assert_eq!(report.arguments["request"]["discipline"], "Fury/Concentration");
    assert_equipped_grade(&catalog, result.character.as_ref().expect("rebuilt character"), 86, 318);
    assert!(d.model.seen.is_empty());
}

#[test]
fn fury_augment_shorthand_rebuilds_after_an_applied_build_and_after_the_saved_retries() {
    let history = fury_augment_history();
    for count in [3, 5, 7, 9] {
        check_fury_augment_rebuild(&history[..count]);
    }
}

#[test]
fn augment_shorthand_respects_ratings_exclusions_defaults_and_word_boundaries() {
    use crate::alfe::game_tools::grounded_build;
    use swtor_core::alfe::Augments;
    for (text, expected) in [
        ("Собери билд для Fury под 318 ауги", Augments::Rating(318)),
        ("Собери билд для Fury с 73-ми аугами", Augments::Rating(276)),
        ("Собери билд для Fury под 296-е ауги", Augments::Rating(296)),
        ("Собери билд для Fury с 83-ми аугами", Augments::Rating(296)),
        (
            "Собери билд для Fury с 86-ми аугами 310 рейтинга",
            Augments::Rating(310),
        ),
        ("Собери билд для Fury без аугов", Augments::None),
        (
            "Собери билд для Fury с самыми простыми аугами",
            Augments::Lowest,
        ),
        ("Build Fury with 77 augs", Augments::Rating(300)),
        ("Build Fury with 83 augs", Augments::Rating(296)),
        ("Build Fury without augs", Augments::None),
    ] {
        let request = grounded_build(&chat(text)).expect(text);
        assert_eq!(request.augments, expected, "{text}");
        assert_eq!(request.rating, None, "{text}");
    }
    for text in [
        "Собери билд для Fury без аугов с 318 аугами",
        "Собери билд для Fury под 318 аугустов",
        "Пересобери Fury под 318 ауги только если вырастет крит",
    ] {
        assert!(grounded_build(&chat(text)).is_none(), "{text}");
    }
}

#[test]
fn augment_shorthand_in_a_fresh_chat_asks_once_and_keeps_the_rating() {
    let config = ProviderConfig::from_settings(
        Some("http://127.0.0.1:1/v1".into()),
        Some("fixture".into()),
        100,
    )
    .unwrap();
    let mut history = chat("пересобери под 318 ауги");
    let answer = run(
        &config,
        &Catalog::load(),
        &Character::default(),
        &history,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(
        answer.text.contains("дисциплин") && answer.character.is_none(),
        "{}",
        answer.text
    );
    history.push(ChatMessage {
        role: "assistant".into(),
        content: answer.text,
    });
    history.extend(chat("Fury"));
    let request = crate::alfe::game_tools::grounded_build(&history)
        .expect("discipline reply completes the build");
    assert_eq!(request.augments, swtor_core::alfe::Augments::Rating(318));
}

#[test]
fn augment_shorthand_never_inherits_a_conflicting_or_superseded_build() {
    use crate::alfe::game_tools::grounded_build;
    let history = fury_augment_history();
    let mut switched = history[..7].to_vec();
    switched[4].content = "Arsenal".into();
    assert!(grounded_build(&switched).is_none());
    for (order, answer) in [
        ("Собери билд для мерка", "Какую дисциплину использовать для билда?"),
        ("Надень шлем", "Готово.\n[Calculator results] [{\"tool\":\"prepare_actions\",\"result\":[{\"action\":\"equip\"}]}]"),
    ] {
        let mut history = history[..2].to_vec();
        history.extend(chat(order));
        history.push(ChatMessage { role: "assistant".into(), content: answer.into() });
        history.extend(chat("пересобери под 318 ауги"));
        assert!(grounded_build(&history).is_none(), "{order}");
    }
}

#[test]
#[ignore = "one compact synthetic Fury augment rebuild on the approved device"]
fn live_gateway_fury_augment_shorthand() {
    check_live_augment(&ProviderConfig::default(), "Build Fury with 318 augs, Fortune, GCD 1.4, no stim, no reserve, balance, raid mask swap");
}

fn check_engineering_augment_orders() {
    let catalog = Catalog::load();
    let mut d = Dialogue::new();
    let question = d.text("собери шмот на снайпера инженера", &catalog);
    assert!(question.character.is_none());
    assert!(question.text.contains("аугмент"));
    let result = d.choose("286", &catalog);
    let result = finish_choices(&mut d, result, &catalog);
    assert_equipped_grade(&catalog, result.character.as_ref().expect(&result.text), 74, 286);
    let question = d.text("пересобери на 86-е аугменты", &catalog);
    assert!(question.character.is_none());
    let options = &question.reports.iter().find(|r| r.tool == "clarify").unwrap().result["options"];
    for rating in [302, 310, 318] { assert!(options.as_array().unwrap().iter().any(|o| o.as_str().unwrap().contains(&rating.to_string()))); }
    let result = d.choose("318", &catalog);
    assert_equipped_grade(&catalog, result.character.as_ref().expect(&result.text), 86, 318);
    assert!(d.model.seen.is_empty());
    for text in ["собери билд на снайпера инженера с аугментами 318 рейтинга", "собери шмот на снайпера инженера с 86-ми аугментами"] {
        let mut d = Dialogue::new();
        let mut result = d.text(text, &catalog);
        if text.contains("86-ми") { result = d.choose("318", &catalog); }
        let result = finish_choices(&mut d, result, &catalog);
        let report = result.reports.iter().find(|r| r.tool == "prepare_requested_build").expect(&result.text);
        assert_eq!(report.arguments["request"]["discipline"], "Engineering/Saboteur");
        assert_equipped_grade(&catalog, result.character.as_ref().expect(&result.text), 86, 318);
    }
}

fn engineering_fixture(rating: Option<u32>) -> ProviderConfig {
    augment_fixture("Engineering/Saboteur", rating)
}

fn augment_fixture(discipline: &str, rating: Option<u32>) -> ProviderConfig {
    let prompt = format!("Build {discipline}, {} augments, Fortune, GCD 1.4, no stim, no reserve, balance, raid mask swap", rating.map_or("lowest".into(), |r| r.to_string()));
    let draft = crate::alfe::build_choices::BuildDraft::start(&prompt, &Catalog::load(), false).unwrap();
    let arguments = crate::alfe::compact_build_inputs(&draft.to_request().unwrap());
    let message = call("build", "prepare_requested_build", arguments);
    let body = json!({"choices":[{"finish_reason":"tool_calls","message":message}]}).to_string();
    let base = server(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ));
    ProviderConfig::from_settings(Some(base), Some("fixture".into()), 3000).unwrap()
}

#[test]
fn engineering_augment_orders_apply_to_new_and_completed_builds() {
    check_engineering_augment_orders();
}

#[test]
fn failed_augment_install_reports_the_equipped_ratings_and_the_empty_bag() {
    use swtor_core::alfe::{assemble, Augments, BuildRequest};

    let catalog = Catalog::load();
    let searched_item = catalog.items.iter()
        .position(|item| item.name == "Superior Accuracy Augment 86").unwrap();
    for (prompt, augments, expected, bag_message) in [
        ("новые ауги не появились в вещах, вставь их", Augments::Lowest, "276 × 14", "сумке"),
        ("Install the new augs", Augments::Rating(318), "318 × 14", "inventory"),
    ] {
        let mut history = last_augmented_build();
        history.extend(chat(prompt));
        let mut active = BuildRequest::for_discipline("Focus");
        active.augments = augments;
        let player = assemble(&catalog, &active).unwrap();
        let parent = player.equipment[0].unwrap();
        let mut model = super::Script {
            replies: vec![call("sockets", "prepare_actions", json!({"actions":[{
                "type":"install","parent_id":parent.id,"modification_id":searched_item
            }]}))],
            seen: vec![],
        };
        let reply = super::run_with_backend(
            &mut model, &catalog, &player, &history, &AtomicBool::new(false), |_| {},
        ).unwrap();
        assert!(reply.character.is_none());
        assert!(reply.text.contains(expected) && reply.text.contains(bag_message), "{}", reply.text);
    }
}

#[test]
fn every_pve_augment_grade_equips_by_rating_and_series() {
    let catalog = Catalog::load();
    let mut grades = BTreeMap::<u32, BTreeSet<u32>>::new();
    for item in catalog
        .items
        .iter()
        .filter(|item| item.category == "augment" && item.stats.expertise == 0)
    {
        let series = item
            .name
            .split_whitespace()
            .last()
            .unwrap()
            .parse()
            .expect("augment series");
        grades.entry(series).or_default().insert(item.rating);
    }
    assert!(!grades.is_empty());
    for (series, ratings) in grades {
        for &rating in &ratings {
            let mut modifiers = vec![
                format!("с аугментами {rating} рейтинга"),
                format!("с {series}-ми аугментами {rating} рейтинга"),
            ];
            if ratings.len() == 1 {
                modifiers.push(format!("с {series}-ми аугментами"));
            }
            for modifier in modifiers {
                let prompt = format!("собери билд на снайпера инженера {modifier}, GCD 1.4, Fortune, no stim, no reserve, balance, raid mask swap");
                let result = run(
                    &engineering_fixture(Some(rating)),
                    &catalog,
                    &Character::default(),
                    &chat(&prompt),
                    &AtomicBool::new(false),
                    |_| {},
                )
                .expect(&prompt);
                let report = result
                    .reports
                    .iter()
                    .find(|r| r.tool == "prepare_requested_build")
                    .unwrap_or_else(|| panic!("{prompt}: {}", result.text));
                assert_eq!(report.result["source"], "model_tool_call", "{prompt}: {:?}", result.reports);
                let draft = crate::alfe::build_choices::BuildDraft::start(&prompt, &catalog, true).unwrap();
                assert_eq!(report.arguments["tool_arguments"], crate::alfe::compact_build_inputs(&draft.to_request().unwrap()));
                assert_equipped_grade(
                    &catalog,
                    result.character.as_ref().expect(&prompt),
                    series,
                    rating,
                );
            }
        }
    }
}

#[test]
#[ignore = "one fully specified build request to the configured hosted API"]
fn live_hosted_engineering_augment_orders() {
    let config = ProviderConfig::from_env().unwrap();
    assert!(config.is_hosted(), "Set AI_BASE_URL and AI_MODEL for this live check");
    check_live_augment(&config, "Build Engineering with 318 augments, Fortune, GCD 1.4, no stim, no reserve, balance, raid mask swap");
}


fn check_live_augment(config: &ProviderConfig, prompt: &str) {
    let catalog = Catalog::load();
    let result = run(config, &catalog, &Character::default(), &chat(prompt), &AtomicBool::new(false), |_| {}).unwrap();
    assert_equipped_grade(&catalog, result.character.as_ref().expect(&result.text), 86, 318);
    let report = result.reports.iter().find(|r| r.tool == "prepare_requested_build").expect(&result.text);
    assert_eq!(report.result["source"], "model_tool_call");
}
