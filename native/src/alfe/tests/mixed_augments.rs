use super::{call, chat, server, AtomicBool, Catalog, Character, ChatMessage};
use crate::alfe::{game_tools, run, validation::OrderValidation, ProviderConfig};
use serde_json::json;
use std::collections::BTreeMap;
use swtor_core::alfe::{assemble, Augments, BuildRequest};

const ORDER: &str = "пересобери чтобы половина аугов была 300 другая половина 318";

fn arsenal_chat(retry: bool) -> Vec<ChatMessage> {
    let mut history = chat("Собери билд для Arsenal");
    let facts = json!([{"tool":"prepare_requested_build","result":[{"action":"assemble","detail":"Arsenal/Gunnery"}]}]);
    let receipt = ChatMessage {
        role: "assistant".into(),
        content: format!("Билд собран.\n[Calculator results] {facts}"),
    };
    history.push(receipt.clone());
    history.extend(chat("пересобери под 318 ауги"));
    history.push(receipt);
    history.extend(chat(ORDER));
    if retry {
        history.push(ChatMessage {
            role: "assistant".into(),
            content: "Какую дисциплину использовать для билда?".into(),
        });
        history.extend(chat(ORDER));
    }
    history
}

fn split_arguments() -> serde_json::Value {
    json!({"discipline":"Arsenal/Gunnery","augments":{"split":[300,318]}})
}

fn check_arsenal_split(config: &ProviderConfig, retry: bool) {
    let history = arsenal_chat(retry);
    let request =
        game_tools::grounded_build(&history).expect("known Arsenal and both requested ratings");
    assert_eq!(request.discipline, "Arsenal/Gunnery");
    assert_eq!(
        serde_json::to_value(request.augments).unwrap(),
        json!({"split":[300,318]})
    );
    let catalog = Catalog::load();
    let mut previous = BuildRequest::for_discipline("Arsenal/Gunnery");
    previous.augments = Augments::Rating(318);
    let player = assemble(&catalog, &previous).unwrap();
    let result = run(
        config,
        &catalog,
        &player,
        &history,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let [report] = result.reports.as_slice() else {
        panic!("{}", result.text)
    };
    assert_eq!(report.tool, "prepare_requested_build");
    assert_eq!(report.result["source"], "model_tool_call");
    assert_eq!(report.arguments["tool_arguments"], split_arguments());
    let player = result.character.expect("explicit rebuild is applied");
    let mut counts = BTreeMap::<u32, usize>::new();
    for (slot, owned) in player.equipment.iter().enumerate() {
        let parent = owned.expect("all fourteen gear slots equipped");
        let items = &player.modifications[&parent.id];
        let mut augments = items
            .iter()
            .flatten()
            .map(|m| &catalog.items[m.item])
            .filter(|i| i.category == "augment");
        let augment = augments.next().expect("installed augment");
        assert!(augments.next().is_none());
        assert!(slot != 0 || augment.stats.accuracy == 0);
        *counts.entry(augment.rating).or_default() += 1;
    }
    assert_eq!(counts, BTreeMap::from([(300, 7), (318, 7)]));
    let stats = player.stats(&catalog);
    assert!(player.buffs.discipline_alacrity && player.buffs.guild_critical);
    assert!(stats.buffed_accuracy >= 2694 && stats.alacrity >= 1123);
    println!(
        "Arsenal/Gunnery: {counts:?}, accuracy {}, alacrity {}",
        stats.buffed_accuracy, stats.alacrity
    );
}

#[test]
fn arsenal_split_rebuild_applies_to_the_original_chat_including_the_old_clarification() {
    for retry in [false, true] {
        let reply = call("mix", "prepare_requested_build", split_arguments());
        let body = json!({"choices":[{"finish_reason":"tool_calls","message":reply}]}).to_string();
        let base = server(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        let config =
            ProviderConfig::from_settings(Some(base), Some("fixture".into()), 3000).unwrap();
        check_arsenal_split(&config, retry);
    }
}

#[test]
fn split_rebuild_rejects_an_unrequested_pair_or_a_single_grade() {
    let catalog = Catalog::load();
    let expected: BuildRequest =
        serde_json::from_value(split_arguments()).expect("two distinct ratings");
    let validation = OrderValidation::new(&arsenal_chat(false));
    validation
        .build(&expected, &catalog)
        .expect("requested mix");
    for augments in [
        json!({"rating":300}),
        json!({"rating":318}),
        json!({"split":[286,318]}),
        json!("lowest"),
    ] {
        let mut args = split_arguments();
        args["augments"] = augments;
        assert!(validation
            .build(&serde_json::from_value(args).unwrap(), &catalog)
            .is_err());
    }
    assert!(OrderValidation::new(&chat("Собери Arsenal с 318 аугами"))
        .build(&expected, &catalog)
        .is_err());
}

#[test]
fn missing_split_tier_asks_about_the_ratings_locally() {
    let config = ProviderConfig::from_settings(
        Some("http://127.0.0.1:1/v1".into()),
        Some("fixture".into()),
        100,
    )
    .unwrap();
    let mut history = arsenal_chat(false);
    history.last_mut().unwrap().content =
        "пересобери чтобы половина аугов была 300 а другая половина".into();
    let result = run(
        &config,
        &Catalog::load(),
        &Character::default(),
        &history,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(result.character.is_none());
    assert!(
        result.text.contains("рейтинг") && !result.text.contains("дисциплин"),
        "{}",
        result.text
    );
    history.push(ChatMessage {
        role: "assistant".into(),
        content: result.text,
    });
    for reply in ["318", "300 и 318"] {
        let mut completed = history.clone();
        completed.extend(chat(reply));
        let request = game_tools::grounded_build(&completed).expect(reply);
        assert_eq!(request.discipline, "Arsenal/Gunnery");
        assert_eq!(
            serde_json::to_value(request.augments).unwrap(),
            json!({"split":[300,318]})
        );
    }
}

#[test]
fn split_rebuild_identifies_an_unavailable_rating_and_preserves_a_locked_upgrade() {
    let catalog = Catalog::load();
    let error = crate::alfe::diagnostics::for_player(
        "augment: No compatible item at requested rating 317",
        true,
        &catalog,
    );
    assert!(
        error.contains("317") && error.contains("аугмент"),
        "{error}"
    );
    let config = ProviderConfig::from_settings(
        Some("http://127.0.0.1:1/v1".into()),
        Some("fixture".into()),
        100,
    )
    .unwrap();
    let player = assemble(&catalog, &BuildRequest::for_discipline("Arsenal/Gunnery")).unwrap();
    let history = chat("Улучши текущий билд Arsenal с аугментами 300 и 318 пополам, оставь шлем");
    let result = run(
        &config,
        &catalog,
        &player,
        &history,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(result.character.is_none());
    assert!(
        result.text.to_lowercase().contains("пересборк") && result.text.contains("поровну"),
        "{}",
        result.text
    );
}

#[test]
fn split_rebuild_through_prepare_actions_reports_the_actual_accuracy_shortfall() {
    let mut args = split_arguments();
    args["accuracy_goal"] = json!({"rating":10000});
    let catalog = Catalog::load();
    for with_buff in [false, true] {
        let mut prompt =
            "Собери билд для Arsenal с аугментами 300 и 318 пополам, точность 10000".to_owned();
        let mut actions = vec![json!({"type":"assemble","request":args})];
        if with_buff {
            prompt.push_str(", включи Mark of Power");
            actions.push(json!({"type":"set_buff","index":0,"enabled":true}));
        }
        let mut model = super::Script {
            replies: vec![
                call("mixed", "prepare_actions", json!({"actions":actions})),
                json!({"role":"assistant","content":"Готово."}),
            ],
            seen: Vec::new(),
        };
        let result = crate::alfe::run_with_backend(
            &mut model,
            &catalog,
            &Character::default(),
            &chat(&prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let character = result.character.as_ref().expect(&result.text);
        let actual = character.stats(&catalog).buffed_accuracy;
        assert!(actual < 10000);
        assert!(
            result.text.contains(&(10000 - actual).to_string()) && result.text.contains("10000"),
            "{}",
            result.text
        );
        if with_buff {
            assert!(
                result.text.contains("Включён Mark of Power"),
                "{}",
                result.text
            );
        }
    }
}

#[test]
fn mixed_receipt_explains_a_fast_gcd_if_a_later_action_disabled_zeal() {
    let mut request: BuildRequest = serde_json::from_value(split_arguments()).unwrap();
    request.gcd = Some(swtor_core::alfe::GcdTarget::Fast);
    request.guild = Some(swtor_core::alfe::GuildBonus::Alacrity);
    let catalog = Catalog::load();
    let mut player = assemble(&catalog, &request).unwrap();
    player.buffs.guild_alacrity = false;
    for (russian, expected) in [
        (true, "1,3 с нужен гильдбаф Zeal"),
        (false, "1.3s GCD requires the Zeal guild bonus"),
    ] {
        let text = crate::alfe::build_summary(&catalog, &player, &request, false, russian, "");
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
#[ignore = "one synthetic mixed Arsenal rebuild via the configured gateway"]
fn live_gateway_arsenal_split_augments() {
    check_arsenal_split(&ProviderConfig::default(), true);
}
