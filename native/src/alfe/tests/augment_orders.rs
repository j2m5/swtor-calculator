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
