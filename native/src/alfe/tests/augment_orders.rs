use super::{call, chat, server, AtomicBool, Catalog, Character, ChatMessage};
use crate::alfe::{run, ProviderConfig};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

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

fn check_guild_rebuild(config: &ProviderConfig, after_simulation: bool) {
    let mut history = last_augmented_build();
    if after_simulation {
        history.extend(chat(GUILD_REBUILD));
        history.push(ChatMessage {
            role: "assistant".into(),
            content: "По правилам калькулятора нужно 560 рейтинга.\n[Calculator results] [{\"tool\":\"simulate\",\"result\":[{\"action\":\"assemble\"}]},{\"tool\":\"simulate\",\"result\":[{\"action\":\"assemble\"}]}]".into(),
        });
    }
    history.extend(chat(GUILD_REBUILD));
    let catalog = Catalog::load();
    let mut previous = swtor_core::alfe::BuildRequest::for_discipline("Annihilation");
    previous.augments = swtor_core::alfe::Augments::Rating(318);
    let current = swtor_core::alfe::prepare(
        &catalog,
        &Character::default(),
        &[swtor_core::alfe::GameAction::Assemble { request: previous }],
    )
    .unwrap()
    .character;
    let resolved = crate::alfe::game_tools::grounded_build(&history)
        .expect("A guild/GCD rebuild must reach the single-call build path");
    assert_eq!(resolved.guild, Some(swtor_core::alfe::GuildBonus::Alacrity));
    let result = run(
        config,
        &catalog,
        &current,
        &history,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let [report] = result.reports.as_slice() else {
        panic!("Expected one build receipt")
    };
    assert_eq!(report.tool, "prepare_requested_build");
    assert_eq!(report.result["source"], "model_tool_call");
    assert_eq!(report.arguments["tool_arguments"], guild_rebuild_inputs());
    let player = result.character.expect("the equipment must be applied");
    assert!(player.buffs.guild_alacrity && !player.buffs.guild_critical);
    assert_equipped_grade(&catalog, &player, 86, 318);
    assert!(
        result.text.contains("560") && result.text.contains("Zeal"),
        "{}",
        result.text
    );
}

fn guild_rebuild_inputs() -> serde_json::Value {
    json!({"discipline":"Annihilation/Watchman","augments":{"rating":318},"guild":"alacrity","gcd":"1.4"})
}

#[test]
fn guild_rebuild_applies_one_compact_order_even_after_a_read_only_answer() {
    for after_simulation in [false, true] {
        let body = json!({"choices":[{"finish_reason":"tool_calls","message":
            call("build", "prepare_requested_build", guild_rebuild_inputs())}]})
        .to_string();
        let base = server(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        let config =
            ProviderConfig::from_settings(Some(base), Some("fixture".into()), 3000).unwrap();
        check_guild_rebuild(&config, after_simulation);
    }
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
    check_guild_rebuild(&ProviderConfig::default(), true);
}

fn check_engineering_augment_orders(config_for: impl Fn(Option<u32>) -> ProviderConfig) {
    let catalog = Catalog::load();
    let empty = Character::default();
    let turn = |messages: &[ChatMessage], player: &Character, requested: Option<u32>| {
        let prompt = &messages.last().unwrap().content;
        let result = run(
            &config_for(requested),
            &catalog,
            player,
            messages,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap_or_else(|error| panic!("{prompt}: {error}"));
        let report = result
            .reports
            .iter()
            .find(|r| r.tool == "prepare_requested_build")
            .unwrap_or_else(|| panic!("{prompt}: {}", result.text));
        assert_eq!(report.result["source"], "model_tool_call", "{prompt}");
        let inputs = &report.arguments["tool_arguments"];
        assert_eq!(inputs["discipline"], "Engineering/Saboteur");
        assert_eq!(
            inputs["augments"],
            requested.map_or(json!("lowest"), |r| json!({"rating":r}))
        );
        assert!(inputs.get("rating").is_none(), "{prompt}: {inputs}");
        let player = result.character.expect("the build must be applied");
        let (series, rating) = requested.map_or((74, 286), |rating| (86, rating));
        assert_equipped_grade(&catalog, &player, series, rating);
        let facts = json!([{"tool": report.tool, "result": report.result["facts"]}]);
        let answer = ChatMessage {
            role: "assistant".into(),
            content: format!("{}\n[Calculator results] {facts}", result.text),
        };
        (player, answer)
    };
    let mut history = chat("собери шмот на снайпера инженера");
    let (player, answer) = turn(&history, &empty, None);
    history.push(answer);
    history.extend(chat("пересобери на 86-е аугменты"));
    turn(&history, &player, Some(318));
    for text in [
        "собери билд на снайпера инженера с аугментами 318 рейтинга",
        "собери шмот на снайпера инженера с 86-ми аугментами",
    ] {
        turn(&chat(text), &empty, Some(318));
    }
}

fn engineering_fixture(rating: Option<u32>) -> ProviderConfig {
    let arguments = json!({"discipline":"Engineering/Saboteur",
        "augments":rating.map_or(json!("lowest"), |r| json!({"rating":r}))});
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
    check_engineering_augment_orders(engineering_fixture);
}

#[test]
fn every_catalog_augment_grade_equips_by_rating_and_series() {
    let catalog = Catalog::load();
    let mut grades = BTreeMap::<u32, BTreeSet<u32>>::new();
    for item in catalog
        .items
        .iter()
        .filter(|item| item.category == "augment")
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
            if ratings.last() == Some(&rating) {
                modifiers.push(format!("с {series}-ми аугментами"));
            }
            for modifier in modifiers {
                let prompt = format!("собери билд на снайпера инженера {modifier}");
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
                assert_eq!(report.result["source"], "model_tool_call", "{prompt}");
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
#[ignore = "four synthetic build requests to the configured hosted API"]
fn live_hosted_engineering_augment_orders() {
    let config = ProviderConfig::from_env().unwrap();
    assert!(config.is_hosted(), "Set AI_BASE_URL and AI_MODEL for this live check");
    check_engineering_augment_orders(|_| config.clone());
}
