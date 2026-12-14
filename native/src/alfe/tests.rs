use super::provider;
#[path = "tests/build_dialogue.rs"]
mod build_dialogue;
#[path = "tests/build_choices.rs"]
mod build_choices;
#[path = "tests/augment_orders.rs"]
mod augment_orders;
#[path = "tests/mixed_augments.rs"]
mod mixed_augments;
#[path = "tests/refit.rs"]
mod refit;
#[path = "tests/gear_advice.rs"]
mod gear_advice;
#[path = "tests/advice_history.rs"]
mod advice_history;
#[path = "tests/role_builds.rs"]
mod role_builds;
#[path = "tests/theory_scope.rs"]
mod theory_scope;
use serde_json::json;
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::atomic::AtomicBool,
};

fn server(reply: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut bytes = [0; 8192];
        socket.read(&mut bytes).unwrap();
        socket.write_all(reply.as_bytes()).unwrap();
    });
    base
}

#[test]
fn local_http_reads_content_length_and_chunked() {
    let body = r#"{"data":[{"id":"local"}]}"#;
    for reply in [
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body),
        format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x};extension=yes\r\n{}\r\n0\r\nX-Test: ok\r\n\r\n", body.len(), body)
    ] {
        let result = provider::request(&server(reply), "/models", None, &AtomicBool::new(false), 2000).unwrap();
        assert_eq!(result, json!({"data":[{"id":"local"}]}));
    }
}

#[test]
fn transport_rejects_remote_addresses_and_cancel() {
    assert!(provider::request(
        "http://example.org/v1",
        "/models",
        None,
        &AtomicBool::new(false),
        20
    )
    .is_err());
    assert!(provider::request(
        "http://127.0.0.1:9/v1",
        "/models",
        None,
        &AtomicBool::new(true),
        20
    )
    .unwrap_err()
    .contains("cancel"));
}

use super::{run_with_backend, ChatMessage, ModelBackend};
use serde_json::Value;
use swtor_core::{Catalog, Character};
struct Script {
    replies: Vec<Value>,
    seen: Vec<Vec<Value>>,
}
impl ModelBackend for Script {
    fn next(&mut self, messages: &[Value], _: &[Value], _: &AtomicBool) -> Result<Value, String> {
        self.seen.push(messages.to_vec());
        if self.replies.is_empty() {
            return Err("Script exhausted".into());
        }
        Ok(self.replies.remove(0))
    }
}
fn call(id: &str, name: &str, args: Value) -> Value {
    json!({"role":"assistant","content":null,"reasoning_content":"opaque metadata", "tool_calls":[
        {"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}}
    ]})
}
fn chat(text: &str) -> Vec<ChatMessage> {
    vec![ChatMessage {
        role: "user".into(),
        content: text.into(),
    }]
}

// These contract fixtures exercise arbitrary model tool questions and replies.
// The public build wizard has separate SQLite and production-entry coverage.
fn model_tool_turn(
    backend: &mut impl ModelBackend, catalog: &Catalog, character: &Character,
    messages: &[ChatMessage], cancel: &AtomicBool, progress: impl FnMut(super::ProgressEvent),
) -> Result<super::TurnResult, String> {
    super::run_with_backend_inner(backend, catalog, character, messages, cancel, progress)
        .map(|reply| super::clarification::finish(reply, catalog, messages))
}

#[test]
fn glm_build_arguments_cannot_override_the_players_order_or_count_as_a_valid_call() {
    let catalog = Catalog::load();
    let conversation = chat("собери сина танка без аугментов");
    let request = super::game_tools::grounded_build(&conversation).unwrap();
    let mut model = Script {
        replies: vec![call(
            "1",
            "prepare_requested_build",
            json!({"discipline":"Darkness/Kinetic Combat","augments":"lowest"}),
        )],
        seen: vec![],
    };
    let result = super::run_grounded_build(
        &mut model,
        &catalog,
        &Character::default(),
        &conversation,
        request,
        false,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        result.reports[0].result["source"],
        "validated_explicit_command"
    );
    let character = result.character.unwrap();
    assert_eq!(character.equipment.iter().flatten().count(), 14);
    assert!(!character
        .modifications
        .values()
        .flatten()
        .flatten()
        .any(|i| catalog.items[i.item].category == "augment"));
}

#[test]
fn calculator_dispatches_the_tank_order_and_vengeance_preview_to_their_distinct_tools() {
    let catalog = Catalog::load();
    let mut active = Character::default();
    for (prompt, tool, preview) in [
        (
            "Собери с нуля билд на ПТ танка с самыми простыми аугментами, Fortune, синий стим.",
            "prepare_requested_build",
            false,
        ),
        (
            "Посоветуй билд на джагу в венге с Zeal и ГКД 1,3, с самыми простыми аугментами, жёлтый стим, без запаса, точность к 110%, под рейдовую маску. Хочу только посмотреть результат, ничего не надевай и не сохраняй.",
            "simulate_requested_build",
            true,
        ),
    ] {
        let inputs = if preview {
            json!({"discipline":"Vengeance/Vigilance","augments":"lowest","guild":"alacrity","gcd":"1.3","stim":"proficient","entity_helmet":true,"alacrity_reserve":"none","dps_priority":"accuracy"})
        } else {
            json!({"discipline":"Shield Tech/Shield Specialist","augments":"lowest","guild":"fortune","stim":"fortitude"})
        };
        let response = call("build", tool, inputs.clone());
        let body = json!({"choices":[{"finish_reason":"tool_calls","message":response}]}).to_string();
        let base = server(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        let config =
            super::ProviderConfig::from_settings(Some(base), Some("fixture".into()), 3000).unwrap();
        let result = super::run(
            &config,
            &catalog,
            &active,
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        ).unwrap();
        assert_eq!(result.reports.len(), 2, "{prompt}: {}", result.text);
        let report = &result.reports[0];
        assert_eq!(report.tool, tool);
        assert_eq!(report.arguments["tool_arguments"], inputs);
        assert_eq!(report.result["source"], "model_tool_call");
        assert_eq!(report.result["simulation"], preview);
        if preview {
            assert!(result.character.is_none());
            assert!(result.text.contains("Vengeance"));
            let request = serde_json::from_value(inputs.clone()).unwrap();
            let calculated = swtor_core::alfe::assemble(&catalog, &request).unwrap().stats(&catalog);
            assert_eq!(report.result["character"]["stats"]["buffed_accuracy"], calculated.buffed_accuracy);
            assert_eq!(report.result["character"]["stats"]["alacrity"], calculated.alacrity);
            assert!(calculated.accuracy_white_percent >= 110.0);
        } else {
            active = result.character.unwrap();
            assert_eq!(active.equipment.iter().flatten().count(), 14);
            assert!(result.text.contains("Shield Tech"));
            assert!(active.buffs.stim_endurance && active.buffs.discipline_accuracy);
        }
    }
}

#[test]
fn sorc_medic_order_equips_corruption_and_answers_in_russian() {
    let message = call(
        "healer",
        "prepare_requested_build",
        json!({"discipline": "Corruption/Seer", "augments": "lowest", "guild":"fortune","stim":"versatile"}),
    );
    let body = json!({"choices":[{"finish_reason":"tool_calls","message":message}]}).to_string();
    let base = server(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ));
    let config =
        super::ProviderConfig::from_settings(Some(base), Some("fixture".into()), 3000).unwrap();
    let catalog = Catalog::load();
    let result = super::run(
        &config,
        &catalog,
        &Character::default(),
        &chat("сделай билд на сорка медика, простые ауги, Fortune, красный стим"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(result.reports.len(), 2);
    assert_eq!(result.reports[0].tool, "prepare_requested_build");
    assert_eq!(result.reports[0].result["source"], "model_tool_call");
    let active = result
        .character
        .expect("the order must equip the active character");
    assert_eq!(active.equipment.iter().flatten().count(), 14);
    assert!(active.buffs.stim_mastery && active.buffs.guild_critical);
    assert!(
        result.text.contains("Sorcerer") && result.text.contains("Corruption"),
        "{}",
        result.text
    );
    assert!(result.text.contains("Билд собран"));
}

#[test]
fn service_overload_keeps_the_requested_vengeance_build_and_preview() {
    let catalog = Catalog::load();
    let initial = Character::default();
    for (prompt, preview, reason) in [
        (
            "собери билд на джагу в венге",
            false,
            "AI service HTTP 429 (1305)",
        ),
        ("собери билд на джагу в венге", false, "AI service HTTP 503"),
        (
            "Recommend a Vengeance build with Zeal and GCD 1.3",
            true,
            "AI service HTTP 503",
        ),
    ] {
        let history = chat(prompt);
        let request = if preview {
            super::grounded_build_advice(&history)
        } else {
            super::game_tools::grounded_build(&history)
        }
        .unwrap();
        let expected = swtor_core::alfe::assemble(&catalog, &request).unwrap().stats(&catalog);
        let backend = &mut Unavailable {
            reason,
            calls: 0,
            stop: false,
        };
        let reply = super::run_grounded_build(
            backend,
            &catalog,
            &initial,
            &history,
            request,
            preview,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(backend.calls, 1);
        assert_eq!(reply.character.is_none(), preview);
        assert_eq!(reply.reports.len(), 1);
        let result = &reply.reports[0].result;
        assert_eq!(result["source"], "local_calculator_on_overload");
        assert_eq!(result["simulation"], preview);
        assert_eq!(result["character"]["stats"]["buffed_accuracy"], expected.buffed_accuracy);
        assert_eq!(result["character"]["stats"]["alacrity"], expected.alacrity);
        assert!(expected.buffed_accuracy >= 2862);
        assert!(reply.text.contains(if preview {
            "locally"
        } else {
            "локально"
        }));
    }
}

struct Unavailable {
    reason: &'static str,
    calls: usize,
    stop: bool,
}

impl ModelBackend for Unavailable {
    fn next(&mut self, _: &[Value], _: &[Value], cancel: &AtomicBool) -> Result<Value, String> {
        self.calls += 1;
        if self.stop {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        }
        Err(self.reason.into())
    }
}

#[test]
fn local_overload_recovery_respects_cancellation_and_other_service_errors() {
    let catalog = Catalog::load();
    let initial = Character::default();
    let history = chat("собери билд на джагу в венге");
    for (message, stop) in [
        ("AI service HTTP 401", false),
        ("AI service HTTP 429 (1308)", false),
        ("AI service HTTP 429 (1305)", true),
        ("AI service HTTP 402", false),
        ("AI service HTTP 429", false),
        ("AI service HTTP 503", true),
    ] {
        let request = super::game_tools::grounded_build(&history).unwrap();
        let mut backend = Unavailable {
            reason: message,
            calls: 0,
            stop,
        };
        let result = super::run_grounded_build(
            &mut backend,
            &catalog,
            &initial,
            &history,
            request,
            false,
            &AtomicBool::new(false),
            |_| {},
        );
        let error = result.unwrap_err();
        if stop {
            assert!(error.contains("cancel"), "{error}");
        } else {
            assert_eq!(error, message);
        }
    }
    let freeform = chat("Why should I use a red stim?");
    let mut backend = Unavailable {
        reason: "AI service HTTP 429 (1305)",
        calls: 0,
        stop: false,
    };
    assert_eq!(
        run_with_backend(
            &mut backend,
            &catalog,
            &initial,
            &freeform,
            &AtomicBool::new(false),
            |_| {}
        )
        .unwrap_err(),
        backend.reason
    );
}

#[test]
fn glm_receives_catalog_values_and_active_stim_before_answering_in_either_language() {
    let catalog = Catalog::load();
    let mut character = Character::default();
    character.buffs.stim_endurance = true;
    for (prompt, answer) in [
        (
            "Почему выбран синий стим?",
            "Он даёт выносливость и защиту.",
        ),
        (
            "Why did you pick the blue stim?",
            "It adds endurance and defense.",
        ),
    ] {
        let mut model = Script {
            replies: vec![json!({"role":"assistant","content":answer})],
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model,
            &catalog,
            &character,
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(result.character.is_none());
        let context = model.seen[0][0]["content"].as_str().unwrap();
        assert!(
            context.contains("Advanced Kyrprax Fortitude Stim")
                && context.contains("\"defense\":109")
                && context.contains("\"endurance\":264")
                && context.contains("\"active\":true"),
            "{context}"
        );
    }
}

#[test]
fn saved_service_errors_distinguish_overload_and_credentials_in_the_players_language() {
    let catalog = Catalog::load();
    for (msg, ru, en) in [
        ("Z.ai HTTP 429 (1305)", "перегруж", "overload"),
        ("Z.ai HTTP 429 (13050)", "лимит", "limit"),
        ("Z.ai HTTP 401", "авторизац", "authorization"),
        ("DeepSeek HTTP 401", "авторизац", "authorization"),
        ("DeepSeek HTTP 402", "недоступ", "unavailable"),
        ("DeepSeek HTTP 429", "лимит", "limit"),
        ("DeepSeek HTTP 503", "перегруж", "overload"),
        (
            "DeepSeek AI_API_KEY belongs to another service",
            "сервис",
            "service",
        ),
    ] {
        assert!(super::diagnostics::for_player(msg, true, &catalog).contains(ru));
        assert!(super::diagnostics::for_player(msg, false, &catalog).contains(en));
    }
}

#[test]
fn chat_connection_errors_keep_the_remedy_without_naming_the_service_or_model() {
    let catalog = Catalog::load();
    for reason in [
        "missing AI_API_KEY",
        "invalid .env",
        "missing AI_MODEL",
        "missing AI_BASE_URL",
        "invalid AI_EXTRA_BODY",
        "HTTP 401",
        "HTTP 403",
        "HTTP 429 (1305)",
        "HTTP 429",
        "HTTP 503",
        "network error",
        "request timed out",
        "invalid response",
    ] {
        for russian in [true, false] {
            let text =
                super::diagnostics::for_player(&format!("AI service {reason}"), russian, &catalog);
            assert!(
                !text.contains("Z.ai") && !text.contains("glm-4.5-flash"),
                "{text}"
            );
            assert_eq!(
                super::diagnostics::for_player(&text, russian, &catalog),
                text,
                "reopened error"
            );
        }
    }
    for (saved, reason) in [
        (
            "Сервис Z.ai временно перегружен (HTTP 429, код 1305). Повтори запрос чуть позже.",
            "HTTP 429 (1305)",
        ),
        (
            "Z.ai rejected the key (HTTP 401). Check AI_API_KEY.",
            "HTTP 401",
        ),
    ] {
        for russian in [true, false] {
            let current =
                super::diagnostics::for_player(&format!("Z.ai {reason}"), russian, &catalog);
            assert_eq!(
                super::diagnostics::for_player(saved, russian, &catalog),
                current
            );
            assert_eq!(
                super::diagnostics::for_player(&current, russian, &catalog),
                current
            );
        }
    }
}

#[test]
fn default_gateway_does_not_use_a_client_model() {
    let config =
        super::ProviderConfig::from_settings(None, Some("private-model".into()), 3000).unwrap();
    assert_eq!(config.base_url, "https://78.17.221.62:18443/v1");
    assert!(config.model.is_none());
}
#[test]
fn remote_http_and_ambiguous_urls_are_rejected_but_local_discovery_still_works() {
    for base in [
        "http://models.example/v1",
        "https://user@models.example/v1",
        "https://models.example/v1?token=private",
        "https://models.example/#path",
        "file:///etc",
        "https:///v1",
        "https://models.example\\\\@other.example",
        "https://models.example/has space",
    ] {
        assert!(
            super::ProviderConfig::from_settings(Some(base.into()), Some("lab".into()), 1000)
                .is_err(),
            "{base}"
        );
    }
    let local =
        super::ProviderConfig::from_settings(Some("http://127.0.0.1:11434/v1".into()), None, 1000)
            .unwrap();
    assert!(!local.is_hosted());
    assert!(local.model.is_none());
}

#[test]
#[ignore = "calls the fixed gateway with a synthetic one-turn build; requires device approval"]
fn live_gateway_engineering_318_build() {
    let config = super::ProviderConfig::default();
    let catalog = Catalog::load();
    let result = super::run(
        &config,
        &catalog,
        &Character::default(),
        &chat("Собери шмот на снайпера инженера с 86-ми аугментами"),
        &AtomicBool::new(false),
        |_| {},
    );
    let build = result.unwrap_or_else(|error| {
        let public = super::diagnostics::for_player(&error, false, &catalog);
        eprintln!("{public}");
        panic!("Gateway deployment smoke did not complete: {public}");
    });
    let report = build
        .reports
        .iter()
        .find(|report| report.tool == "prepare_requested_build")
        .expect("build receipt");
    assert_eq!(report.result["source"], "model_tool_call");
    assert_eq!(
        report.arguments["tool_arguments"],
        json!({"discipline":"Engineering/Saboteur","augments":{"rating":318}})
    );
    let player = build.character.expect("Engineering build");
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
        assert_eq!(augment.rating, 318);
        assert!(augment.name.ends_with(" 86"));
    }
}
#[test]
fn read_only_question_cannot_buy_and_buy_cannot_equip() {
    let catalog = Catalog::load();
    let initial = Character::default();
    for (prompt, actions) in [
        (
            "Посчитай характеристики, ничего не покупай",
            json!([{"type":"buy","item":0,"quantity":1}]),
        ),
        (
            "Only buy one item",
            json!([{"type":"buy","item":0,"quantity":1},{"type":"equip","id":1}]),
        ),
    ] {
        let mut model = Script {
            replies: vec![
                call("1", "prepare_actions", json!({"actions":actions})),
                json!({"role":"assistant","content":"Cannot apply."}),
            ],
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model,
            &catalog,
            &initial,
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(result.character.is_none());
        assert!(result.reports[0].result["error"].is_string());
    }
}

#[test]
fn multiple_steps_preserve_metadata_and_deduplicate_mutation() {
    let catalog = Catalog::load();
    let mut model = Script {
        replies: vec![
            call("read", "read_character", json!({})),
            call(
                "buy",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":0,"quantity":2}]}),
            ),
            call(
                "buy",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":0,"quantity":2}]}),
            ),
            json!({"role":"assistant","content":"Bought two."}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &chat("Купи два предмета с индексом 0"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        result.character.unwrap().inventory.iter().flatten().count(),
        2
    );
    assert!(model.seen[1]
        .iter()
        .any(|m| m["reasoning_content"] == "opaque metadata"));
    assert!(model.seen[1]
        .iter()
        .any(|m| m["role"] == "tool" && m["tool_call_id"] == "read"));
}

#[test]
fn advice_simulates_real_build_without_changing_character() {
    let mut model = Script {
        replies: vec![
            call(
                "s",
                "simulate",
                json!({"actions":[{"type":"assemble","request":{"discipline":"Vengeance","augments":"none","guild":"alacrity","gcd":"1.4","stim":"none","entity_helmet":true,"alacrity_reserve":"none","dps_priority":"balanced"}}]}),
            ),
            json!({"role":"assistant","content":"I have applied this build to your character."}),
        ],
        seen: vec![],
    };
    let result = model_tool_turn(
        &mut model,
        &Catalog::load(),
        &Character::default(),
        &chat("Recommend a Vengeance build without augments with Zeal, GCD 1.4, no stim, no reserve, balance, raid mask swap"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(result.character.is_none());
    assert_eq!(result.reports[0].result["simulation"], true, "{:?}", result.reports);
    assert!(!result.text.contains("I have applied"), "{}", result.text);
    assert!(result.text.contains("Vengeance"), "{}", result.text);
    let wire = model.seen[1].iter().find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap();
    let simulation: Value = serde_json::from_str(wire).unwrap();
    assert!(wire.len() < 5000, "A single build preview sent {} bytes back to the model", wire.len());
    assert_eq!(simulation["character"]["stats"], result.reports[0].result["character"]["stats"]);
    assert_eq!(simulation["facts"], result.reports[0].result["facts"]);
    assert_eq!(
        result.reports[0].result["character"]["equipment"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| !s["item"].is_null())
            .count(),
        14
    );
}

#[test]
fn infeasible_explicit_no_augment_target_reports_the_missing_rating_without_equipping() {
    let catalog = Catalog::load();
    let initial = Character::default();
    let conversation = chat("Собери билд венженс без аугментов с алакрити 10000");
    let mut request = swtor_core::alfe::BuildRequest::for_discipline("Vengeance");
    request.augments = swtor_core::alfe::Augments::None;
    request.alacrity_goal = Some(10000);
    let mut model = Script {
        replies: vec![],
        seen: vec![],
    };
    let reply = super::run_grounded_build(
        &mut model,
        &catalog,
        &initial,
        &conversation,
        request,
        false,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(reply.character.is_none() && model.seen.is_empty());
    assert!(
        reply.text.contains("алакрити")
            && reply.text.contains("10000"),
        "{}",
        reply.text
    );
}

#[test]
fn build_advice_rejects_a_model_substituting_a_slower_gcd_in_its_preview() {
    let mut model = Script {
        replies: vec![
            call(
                "preview",
                "simulate",
                json!({"actions":[{"type":"assemble","request":{
                    "discipline":"Vengeance","guild":"alacrity","gcd":"1.4","augments":"none","stim":"none","entity_helmet":true,"alacrity_reserve":"none","dps_priority":"balanced"
                }}]}),
            ),
            json!({"role":"assistant","content":"Which GCD should I use?"}),
        ],
        seen: vec![],
    };
    let answer = model_tool_turn(
        &mut model,
        &Catalog::load(),
        &Character::default(),
        &chat("Recommend a Vengeance build with Zeal and GCD 1.3, no augments, no stim, no reserve, balance, raid mask swap"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(answer.character.is_none());
    assert!(answer.reports[0].result["error"]
        .as_str()
        .is_some_and(|e| e.contains("GCD")), "{:?}", answer.reports);
    assert!(answer.reports[0].result["character"].is_null());
}

#[test]
fn clarification_continues_order_but_completed_history_does_not_authorize_mutations() {
    let catalog = Catalog::load();
    let mut model = Script {
        replies: vec![call(
            "clarify",
            "clarify",
            json!({"question":"Какие именно предметы купить?"}),
        )],
        seen: vec![],
    };
    let first = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &chat("Купи два на крит"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(first.character.is_none());
    let mut conversation = chat("Купи два на крит");
    conversation.push(ChatMessage {
        role: "assistant".into(),
        content: first.text,
    });
    conversation.push(ChatMessage {
        role: "user".into(),
        content: "Предмет с индексом 0".into(),
    });
    let mut model = Script {
        replies: vec![
            call(
                "b",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":0,"quantity":2}]}),
            ),
            json!({"role":"assistant","content":"Готово."}),
        ],
        seen: vec![],
    };
    let second = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &conversation,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        second.character.unwrap().inventory.iter().flatten().count(),
        2
    );
    conversation[1].content = "Bought them.".into();
    conversation[2].content = "What build should I buy next?".into();
    let mut model = Script {
        replies: vec![
            call(
                "b",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":0,"quantity":2}]}),
            ),
            json!({"role":"assistant","content":"No change."}),
        ],
        seen: vec![],
    };
    assert!(run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &conversation,
        &AtomicBool::new(false),
        |_| {}
    )
    .unwrap()
    .character
    .is_none());
}

#[test]
fn build_constraints_and_save_require_explicit_request() {
    let catalog = Catalog::load();
    let initial = Character::default();
    for (prompt, args) in [
        (
            "Собери билд Vengeance без аугментов",
            json!({"actions":[{"type":"assemble","request":{"discipline":"Vengeance"}}]}),
        ),
        (
            "Build only weapons for Vengeance",
            json!({"actions":[{"type":"assemble","request":{"discipline":"Vengeance"}}]}),
        ),
    ] {
        let mut model = Script {
            replies: vec![
                call("a", "prepare_actions", args),
                json!({"role":"assistant","content":"Done"}),
            ],
            seen: vec![],
        };
        assert!(run_with_backend(
            &mut model,
            &catalog,
            &initial,
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {}
        )
        .unwrap()
        .character
        .is_none());
    }
    for (prompt, args, expected, ask) in [
        (
            "Сохрани билд под именем Личный",
            json!({"name":"Личный"}),
            Some("Личный"),
            false,
        ),
        ("Save my build", json!({}), None, true),
        ("What is my build?", json!({"name":"Invented"}), None, false),
    ] {
        let mut model = Script {
            replies: vec![
                call("save", "save_build", args),
                json!({"role":"assistant","content":"Ready."}),
            ],
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model,
            &catalog,
            &initial,
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(result.save_name.as_deref(), expected);
        assert_eq!(result.ask_save_name, ask);
    }
}

#[test]
fn current_save_command_uses_the_equipped_character_even_without_a_model_tool_call() {
    let catalog = Catalog::load();
    let character = swtor_core::alfe::assemble(
        &catalog,
        &swtor_core::alfe::BuildRequest::for_discipline("Sawbones"),
    )
    .unwrap();
    let config = super::ProviderConfig {
        base_url: "http://127.0.0.1:9/v1".into(),
        model: Some("offline".into()),
        timeout_ms: 100,
        ..Default::default()
    };
    let title = "Скаундрель Медик Ω 7.0";
    for (prompt, explicit_name) in [
        ("сохрани этот билд", None),
        ("Пожалуйста, сохрани текущий билд в библиотеку.", None),
        (
            "Сохрани этот билд под именем «Скаундрель Медик Ω 7.0»",
            Some(title),
        ),
        ("Save my build", None),
        ("Save this build as Sawbones PvE", Some("Sawbones PvE")),
    ] {
        let mut history = chat("собери билд на скаундреля медика");
        history.push(ChatMessage {
            role: "assistant".into(),
            content: "Билд собран. Scoundrel — Sawbones.".into(),
        });
        history.extend(chat(prompt));
        let reply = super::run(
            &config,
            &catalog,
            &character,
            &history,
            &AtomicBool::new(false),
            |_| {},
        )
        .expect(prompt);
        assert_eq!(reply.save_name.as_deref(), explicit_name);
        assert_eq!(reply.ask_save_name, explicit_name.is_none());
        assert!(reply.character.is_none());
        assert_eq!(reply.reports.len(), 1);
        assert_eq!(reply.reports[0].tool, "save_build");
        assert_eq!(
            reply.reports[0].result["source"],
            "validated_explicit_command"
        );

        let db = swtor_core::saves::BuildStore::open(":memory:").unwrap();
        let turn = db.begin_turn(None, prompt).unwrap();
        let commit = db
            .finish_turn(
                &turn,
                &reply.text,
                &serde_json::to_string(&reply.reports).unwrap(),
                reply
                    .save_name
                    .as_deref()
                    .map(|name| (name, &character, &catalog)),
            )
            .unwrap();
        let key = if reply.ask_save_name {
            assert!(db.list().unwrap().is_empty());
            db.name_turn_build(&turn, title, &character, &catalog)
                .unwrap()
        } else {
            commit.saved_key.unwrap()
        };
        assert_eq!(db.list().unwrap().len(), 1);
        assert_eq!(db.list().unwrap()[0].name, explicit_name.unwrap_or(title));
        assert_eq!(db.load(&key, &catalog).unwrap(), character);
    }
}

#[test]
fn save_tool_cannot_act_on_a_negated_order_or_a_question_about_saving() {
    let catalog = Catalog::load();
    for prompt in [
        "не сохрани этот билд",
        "не надо сохранять этот билд",
        "I would prefer not to save this build",
        "Можно ли сохранить эту сборку?",
        "Can I save this loadout?",
    ] {
        let result = run_with_backend(
            &mut Script {
                replies: vec![
                    call("s", "save_build", json!({})),
                    json!({"role":"assistant","content":"OK"}),
                ],
                seen: vec![],
            },
            &catalog,
            &Character::default(),
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(
            !result.ask_save_name && result.save_name.is_none() && result.character.is_none(),
            "{prompt}"
        );
    }
}

#[test]
fn save_tool_asks_for_a_name_if_the_model_supplies_an_unconfirmed_one() {
    let catalog = Catalog::load();
    for (prompt, proposed) in [
        ("сохрани эту сборку", "Vanguard Plasmatech"),
        (
            "сохрани сборку для меня под названием Vanguard Plasmatech",
            "Vanguard Plasmatech /think",
        ),
    ] {
        let result = run_with_backend(
            &mut Script {
                replies: vec![
                    call("s", "save_build", json!({"name":proposed})),
                    json!({"role":"assistant","content":"Всё сохранено!"}),
                ],
                seen: vec![],
            },
            &catalog,
            &Character::default(),
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(
            result.ask_save_name && result.save_name.is_none(),
            "{prompt}"
        );
        assert!(
            result.text.contains("имя") && !result.text.contains(proposed),
            "{}",
            result.text
        );
        assert_eq!(result.reports[0].result["persisted"], false);
        assert!(result.character.is_none());
    }
}

#[test]
fn late_error_or_cancellation_discards_entire_draft() {
    let catalog = Catalog::load();
    let initial = Character::default();
    let mut model = Script {
        replies: vec![
            call(
                "b",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":0,"quantity":1}]}),
            ),
            call(
                "x",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":usize::MAX,"quantity":1}]}),
            ),
            json!({"role":"assistant","content":"Claimed success"}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &initial,
        &chat("Buy two copies of catalog item 0"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(result.character.is_none());
    assert!(!result.text.contains("Claimed success"));
    let cancel = AtomicBool::new(false);
    let mut model = Script {
        replies: vec![
            call(
                "b",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":0,"quantity":1}]}),
            ),
            json!({"role":"assistant","content":"Done"}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &initial,
        &chat("Buy one copy of catalog item 0"),
        &cancel,
        |event| {
            if event.label() == "Processing request · step 2" {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
    );
    assert!(result.unwrap_err().contains("cancel"));
    assert_eq!(initial, Character::default());
}

#[test]
fn fake_http_multistep_calls_real_tools_and_preserves_wire_metadata() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let responses = vec![
            call("b", "buy_items", json!({"item":0,"quantity":2})),
            call("r", "read_character", json!({})),
            json!({"role":"assistant","content":"Bought two actual items."}),
        ];
        let mut requests = vec![];
        for (index, response) in responses.into_iter().enumerate() {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut received = vec![];
            let request = loop {
                let mut bytes = [0; 8192];
                let n = socket.read(&mut bytes).unwrap();
                assert!(n > 0);
                received.extend_from_slice(&bytes[..n]);
                if let Some(end) = received.windows(4).position(|w| w == b"\r\n\r\n") {
                    let header = std::str::from_utf8(&received[..end]).unwrap();
                    assert!(header.starts_with("POST /v1/chat/completions HTTP/1.1"));
                    let len = header
                        .lines()
                        .find_map(|line| line.strip_prefix("Content-Length: "))
                        .unwrap()
                        .parse::<usize>()
                        .unwrap();
                    if received.len() >= end + 4 + len {
                        break serde_json::from_slice::<Value>(&received[end + 4..end + 4 + len])
                            .unwrap();
                    }
                }
            };
            requests.push(request);
            let body=json!({"choices":[{"finish_reason":if index==2{"stop"}else{"tool_calls"},"message":response}]}).to_string();
            let reply = if index == 1 {
                format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",body.len())
            } else {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
            };
            socket.write_all(reply.as_bytes()).unwrap();
        }
        requests
    });
    let result = super::run(
        &super::ProviderConfig {
            base_url,
            model: Some("fixture".into()),
            timeout_ms: 5000,
            ..Default::default()
        },
        &Catalog::load(),
        &Character::default(),
        &chat("Купи два предмета с индексом 0"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let requests = server.join().unwrap();
    let skill = include_str!("../../skills/swtor-gear/SKILL.md");
    for request in &requests {
        let messages = request["messages"].as_array().unwrap();
        let system: Vec<_> = messages.iter().filter(|m| m["role"] == "system").collect();
        assert_eq!(system.len(), 1);
        assert_eq!(system[0]["content"].as_str().unwrap().matches(skill.trim()).count(), 1);
    }
    assert_eq!(
        result.character.unwrap().inventory.iter().flatten().count(),
        2
    );
    assert!(requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["reasoning_content"] == "opaque metadata"));
    assert!(requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["tool_call_id"] == "b"));
    assert!(requests[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["function"]["name"] == "buy_items"));
}

#[test]
fn equipped_slot_facts_use_the_actual_item_and_installed_augment() {
    let catalog = Catalog::load();
    let mut player = Character::default();
    let helmet = catalog.items.iter().position(|i| i.name == "Kalikoran Lifebinder's Helmet").unwrap();
    let augment = catalog.items.iter().position(|i| i.name == "Advanced Accuracy Augment 74").unwrap();
    let bag = player.buy(&catalog, helmet).unwrap();
    let slot = player.equip(&catalog, bag).unwrap();
    let bag = player.buy(&catalog, augment).unwrap();
    player.install_modification(&catalog, player.equipment[slot].unwrap(), bag, player.inventory[bag].unwrap()).unwrap();

    for prompt in ["Какие статы у моего шлема?", "What stats does my helmet have?"] {
        let mut model = Script { replies: vec![json!({"role":"assistant","content":"I can't tell."})], seen: vec![] };
        let answer = run_with_backend(&mut model, &catalog, &player, &chat(prompt), &AtomicBool::new(false), |_| {}).unwrap();
        assert!(answer.text.contains("Kalikoran Lifebinder's Helmet"), "{prompt}: {}", answer.text);
        assert!(answer.text.contains("108") && answer.text.contains("918"), "{prompt}: {}", answer.text);
        assert!(answer.character.is_none() && answer.save_name.is_none());
    }
}

#[test]
fn a_missing_gear_fact_asks_for_the_specific_missing_detail() {
    let catalog = Catalog::load();
    for (prompt, detail) in [
        ("Does the set bonus on my gear stack?", "bonus"),
        ("Суммируется ли бонус комплекта моей экипировки?", "бонус"),
    ] {
        let mut model = Script { replies: vec![
            call("snapshot", "read_character", json!({})),
            json!({"role":"assistant","content":"Yes, it definitely stacks 999 times."}),
        ], seen: vec![] };
        let answer = run_with_backend(&mut model, &catalog, &Character::default(), &chat(prompt), &AtomicBool::new(false), |_| {}).unwrap();
        assert!(answer.text.ends_with('?') && answer.text.to_lowercase().contains(detail), "{prompt}: {}", answer.text);
        assert!(!answer.text.contains("999"));
        assert!(answer.character.is_none() && answer.save_name.is_none());

        let mut history = chat(prompt);
        history.push(ChatMessage { role: "assistant".into(), content: answer.text });
        history.push(ChatMessage { role: "user".into(), content: "Kalikoran Lifebinder's Helmet".into() });
        let mut model = Script { replies: Vec::new(), seen: Vec::new() };
        let reply = run_with_backend(&mut model, &catalog, &Character::default(), &history,
            &AtomicBool::new(false), |_| {}).unwrap();
        assert!(reply.text.contains("Kalikoran Lifebinder's Helmet") && reply.text.contains("380"), "{}", reply.text);
        assert!(reply.text.contains("stack") || reply.text.contains("суммир"), "{}", reply.text);
        assert!(reply.character.is_none() && reply.save_name.is_none());
    }
}

#[test]
fn gear_skill_reads_the_requested_implant_and_recovers_known_facts_from_an_empty_reply() {
    let catalog = Catalog::load();
    let character = Character::default();
    let result = run_with_backend(
        &mut Script { replies: Vec::new(), seen: Vec::new() },
        &catalog, &character, &chat("Покажи характеристики моего второго импланта"),
        &AtomicBool::new(false), |_| {},
    ).unwrap();
    assert_eq!(result.text.lines().count(), 1, "{}", result.text);
    assert!(result.text.contains(super::summary_slot_labels(true)[11]));

    let mut model = Script {
        replies: vec![json!({"role":"assistant","content":""})],
        seen: Vec::new(),
    };
    let result = run_with_backend(&mut model, &catalog, &character,
        &chat("What is the accuracy threshold for Vengeance?"), &AtomicBool::new(false), |_| {},
    ).unwrap();
    assert!(result.text.contains("3254"), "{}", result.text);
    assert!(result.character.is_none() && result.save_name.is_none());
}

#[test]
fn trying_on_a_build_uses_the_preview_tool_with_the_player_choices() {
    let catalog = Catalog::load();
    for prompt in [
        "Try on an Arsenal build with GCD 1.4, 318 augments, Fortune, no stim, no reserve, balance, raid mask swap",
        "Примерь билд на арсенала, ГКД 1,4, 318 ауги, Fortune, без стима, без запаса, баланс, под рейдовую маску",
    ] {
        let mut model = Script { replies: vec![json!({"role":"assistant","content":""})], seen: vec![] };
        let result = run_with_backend(&mut model, &catalog, &Character::default(), &chat(prompt), &AtomicBool::new(false), |_| {}).unwrap();
        let report = result.reports.iter().find(|r| r.tool == "simulate_requested_build")
            .unwrap_or_else(|| panic!("{prompt}: {}", result.text));
        assert_eq!(report.arguments["request"]["augments"]["rating"], 318);
        assert_eq!(report.result["simulation"], true);
        assert!(result.character.is_none() && result.save_name.is_none());
    }
}

#[test]
fn gcd_build_commands_ground_bilingual_targets_and_explicit_guild() {
    for (prompt, gcd, guild) in [
        (
            "собери билд на джагу в венге с гильдбафом на алакрити и ГКД 1,3 с",
            "1.3",
            "alacrity",
        ),
        (
            "Build Vengeance with Zeal and a 1.3s GCD",
            "1.3",
            "alacrity",
        ),
        ("Build Vengeance with GCD 1.4", "1.4", "fortune"),
        ("собери билд венженс с ГКД 1.4 секунды", "1.4", "fortune"),
        (
            "Build Vengeance with guild alacrity and GCD 1.4",
            "1.4",
            "alacrity",
        ),
    ] {
        let request = super::game_tools::grounded_build(&chat(prompt)).expect(prompt);
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(value["gcd"], gcd, "{prompt}");
        assert_eq!(
            value["guild"].as_str().unwrap_or("fortune"),
            guild,
            "{prompt}"
        );
        super::validation::OrderValidation::new(&chat(prompt))
            .check(
                &[swtor_core::alfe::GameAction::Assemble { request }],
                &[],
                &Character::default(),
                &Catalog::load(),
            )
            .unwrap();
    }
    for prompt in [
        "Build Vengeance with Zeal and GCD 1.3 and unknown restrictions",
        "Build Vengeance with Zeal and GCD 1.3 and alacrity 2000",
        "Build Vengeance with GCD 1.2",
    ] {
        assert!(
            super::game_tools::grounded_build(&chat(prompt)).is_none(),
            "{prompt}"
        );
    }
}

#[test]
fn gcd_clarification_followups_keep_the_pending_build_and_change_only_the_choice() {
    for (reply, gcd, guild) in [
        ("GCD 1.3 with Zeal", "1.3", "alacrity"),
        ("1.3 with Zeal", "1.3", "alacrity"),
        ("тогда 1,4", "1.4", "fortune"),
        ("then 1.4", "1.4", "fortune"),
    ] {
        let mut history = chat("Build Vengeance without augments with GCD 1.2");
        let question = super::game_tools::gcd_question(&history, false).unwrap();
        history.push(ChatMessage {
            role: "assistant".into(),
            content: question,
        });
        history.push(ChatMessage {
            role: "user".into(),
            content: reply.into(),
        });
        assert!(
            super::game_tools::gcd_question(&history, false).is_none(),
            "{reply}"
        );
        let request = super::game_tools::grounded_build(&history).expect(reply);
        let value = serde_json::to_value(request).unwrap();
        assert_eq!(value["discipline"], "Vengeance/Vigilance");
        assert_eq!(value["gcd"], gcd, "{reply}");
        assert_eq!(
            value["guild"].as_str().unwrap_or("fortune"),
            guild,
            "{reply}"
        );
        assert_eq!(value["augments"], "none");
    }
}

#[test]
fn gcd_parser_keeps_unsafe_modifiers_and_stat_ratings_out_of_grounded_builds() {
    for prompt in [
        "Build Vengeance with Zeal and GCD 1.3bananas",
        "Build Vengeance with Zeal and GCD 1.3%",
        "Build Vengeance with GCD -1.4",
        "Build Vengeance with GCD 1.4 or 1.3",
        "Build Vengeance with алакрити рейтинг 300",
        "Build Vengeance with GCD 1.4 and item rating 344,5",
    ] {
        assert!(
            super::game_tools::grounded_build(&chat(prompt)).is_none(),
            "{prompt}"
        );
    }
    for prompt in ["What does GCD 1.3 mean?", "Buy two augments with GCD 1.2"] {
        assert!(
            super::game_tools::gcd_question(&chat(prompt), false).is_none(),
            "{prompt}"
        );
    }
}

#[test]
fn gcd_tool_arguments_cannot_drop_targets_or_change_explicit_guild() {
    use swtor_core::alfe::{BuildRequest, GameAction};
    let catalog = Catalog::load();
    for (prompt, value) in [
        (
            "Build Vengeance with Zeal and GCD 1.3",
            json!({"discipline":"Vengeance", "guild":"alacrity"}),
        ),
        (
            "Build Vengeance with Zeal and GCD 1.3",
            json!({"discipline":"Vengeance", "guild":"alacrity", "gcd":"1.4"}),
        ),
        (
            "Build Vengeance with Zeal and GCD 1.4",
            json!({"discipline":"Vengeance", "gcd":"1.4"}),
        ),
        (
            "Build Vengeance with Fortune and GCD 1.4",
            json!({"discipline":"Vengeance", "guild":"alacrity", "gcd":"1.4"}),
        ),
        (
            "Build Vengeance with GCD 1.3",
            json!({"discipline":"Vengeance", "guild":"alacrity", "gcd":"1.3"}),
        ),
        (
            "Build Vengeance with алакрити рейтинг 300",
            json!({"discipline":"Vengeance", "alacrity_goal":301}),
        ),
        (
            "Build Vengeance with Zeal and GCD 1.3",
            json!({"discipline":"Vengeance", "guild":"alacrity", "gcd":"1.3", "alacrity_goal":50000}),
        ),
        (
            "Build Vengeance",
            json!({"discipline":"Vengeance", "guild":"alacrity"}),
        ),
        (
            "Build Vengeance with GCD 1.4 and item rating 344,5",
            json!({"discipline":"Vengeance", "gcd":"1.4", "rating":344}),
        ),
    ] {
        let request: BuildRequest = serde_json::from_value(value).unwrap();
        assert!(
            super::validation::OrderValidation::new(&chat(prompt))
                .check(
                    &[GameAction::Assemble { request }],
                    &[],
                    &Character::default(),
                    &catalog,
                )
                .is_err(),
            "{prompt}"
        );
    }
}

#[test]
fn grounded_commands_preserve_known_constraints_and_reject_unknown_details() {
    let request = super::game_tools::grounded_build(&chat(
        "Собери билд для ситха джаггернаута в дисциплине венженс",
    ))
    .unwrap();
    assert_eq!(request.discipline, "Vengeance/Vigilance");
    assert!(matches!(
        request.augments,
        swtor_core::alfe::Augments::Lowest
    ));
    let request =
        super::game_tools::grounded_build(&chat("Build Vengeance only weapons without augments"))
            .unwrap();
    assert_eq!(request.slots, Some(vec![7, 8]));
    assert!(matches!(request.augments, swtor_core::alfe::Augments::None));
    for prompt in [
        "хочу собрать билд для ситха джаггернаута в дисциплине венженс",
        "я хочу собрать билд для венженс джаггера без аугментов",
        "I'd like to build a Vengeance Jugg",
        "I would like to build a Vengeance Jugg",
        "I want to build a Vengeance Jugg",
    ] {
        assert!(
            super::game_tools::grounded_build(&chat(prompt)).is_some(),
            "{prompt}"
        );
    }
    for prompt in [
        "не хочу собрать билд венженс",
        "я не хочу собрать билд венженс",
        "I don't want to build a Vengeance Jugg",
        "I would not like to build a Vengeance Jugg",
        "If I'd like to build a Vengeance Jugg",
        "Если хочу собрать билд венженс",
        "хочу собрать билд венженс со странным модулем",
    ] {
        assert!(
            super::game_tools::grounded_build(&chat(prompt)).is_none(),
            "{prompt}"
        );
    }
    for prompt in [
        "Посоветуй билд венженс",
        "What is a Vengeance build?",
        "Build Vengeance without unknown modules",
        "Build Vengeance 380",
        "Build Vengeance only helmet",
        "Build a Juggernaut",
    ] {
        assert!(
            super::game_tools::grounded_build(&chat(prompt)).is_none(),
            "{prompt}"
        );
    }
}

#[test]
fn order_validation_rejects_excess_quantity_across_calls_and_ambiguous_quantities() {
    let catalog = Catalog::load();
    for (prompt, calls) in [
        (
            "Купи два предмета с индексом 0",
            vec![json!([{"type":"buy","item":0,"quantity":3}])],
        ),
        (
            "Купи два предмета с индексом 0",
            vec![
                json!([{"type":"buy","item":0,"quantity":1}]),
                json!([{"type":"buy","item":0,"quantity":2}]),
            ],
        ),
        (
            "Buy two items",
            vec![
                json!([{"type":"buy","item":0,"quantity":2}]),
                json!([{"type":"buy","item":1,"quantity":1}]),
            ],
        ),
        (
            "Купи несколько аугментов",
            vec![json!([{"type":"buy","item":0,"quantity":108}])],
        ),
        (
            "Buy a few items",
            vec![json!([{"type":"buy","item":0,"quantity":1}])],
        ),
        (
            "Buy two items with index 0 and three items with index 1",
            vec![
                json!([{"type":"buy","item":0,"quantity":3},{"type":"buy","item":1,"quantity":2}]),
            ],
        ),
        (
            "Buy two items with index 0",
            vec![json!([{"type":"buy","item":0,"quantity":1}])],
        ),
        (
            "Купи двадцать один предмет с индексом 0",
            vec![json!([{"type":"buy","item":0,"quantity":20}])],
        ),
    ] {
        let mut replies: Vec<_> = calls
            .into_iter()
            .enumerate()
            .map(|(i, actions)| {
                call(
                    &i.to_string(),
                    "prepare_actions",
                    json!({"actions":actions}),
                )
            })
            .collect();
        replies.push(json!({"role":"assistant","content":"Done"}));
        let mut model = Script {
            replies,
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model,
            &catalog,
            &Character::default(),
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        );
        assert!(
            result.is_err() || result.unwrap().character.is_none(),
            "{prompt}"
        );
    }
}

#[test]
fn order_validation_preserves_multiple_purchase_quantities_and_clarification_context() {
    let catalog = Catalog::load();
    let mut model = Script {
        replies: vec![
            call(
                "a",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":0,"quantity":2}]}),
            ),
            call(
                "b",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":1,"quantity":3}]}),
            ),
            json!({"role":"assistant","content":"Done"}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &chat("Buy two items with index 0 and three items with index 1"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let character = result.character.unwrap();
    assert_eq!(
        character
            .inventory
            .iter()
            .flatten()
            .filter(|o| o.item == 0)
            .count(),
        2
    );
    assert_eq!(
        character
            .inventory
            .iter()
            .flatten()
            .filter(|o| o.item == 1)
            .count(),
        3
    );
}

#[test]
fn order_validation_rejects_wrong_discipline_and_explicit_build_parameters() {
    let catalog = Catalog::load();
    for (prompt, request) in [
        ("Build Vengeance", json!({"discipline":"Corruption"})),
        (
            "Build Vengeance with red stim",
            json!({"discipline":"Vengeance","stim":"proficient"}),
        ),
        (
            "Build Vengeance without guild bonus",
            json!({"discipline":"Vengeance"}),
        ),
        (
            "Build Vengeance with accuracy 2700 and alacrity 2000",
            json!({"discipline":"Vengeance","accuracy_goal":{"rating":2600},"alacrity_goal":2100}),
        ),
        (
            "Build Vengeance with augments 300",
            json!({"discipline":"Vengeance"}),
        ),
    ] {
        let mut model = Script {
            replies: vec![
                call(
                    "a",
                    "prepare_actions",
                    json!({"actions":[{"type":"assemble","request":request}]}),
                ),
                json!({"role":"assistant","content":"Done"}),
            ],
            seen: vec![],
        };
        assert!(
            run_with_backend(
                &mut model,
                &catalog,
                &Character::default(),
                &chat(prompt),
                &AtomicBool::new(false),
                |_| {}
            )
            .unwrap()
            .character
            .is_none(),
            "{prompt}"
        );
    }
}

#[test]
fn order_validation_excludes_installing_an_existing_augment() {
    let catalog = Catalog::load();
    let augment = catalog
        .items
        .iter()
        .position(|i| i.category == "augment")
        .unwrap();
    let mut character = Character::default();
    let parent = character.buy(&catalog, 0).unwrap();
    let parent = character.inventory[parent].unwrap().id;
    let modification = character.buy(&catalog, augment).unwrap();
    let modification = character.inventory[modification].unwrap().id;
    let mut model = Script {
        replies: vec![
            call(
                "a",
                "prepare_actions",
                json!({"actions":[{"type":"install","parent_id":parent,"modification_id":modification}]}),
            ),
            json!({"role":"assistant","content":"Done"}),
        ],
        seen: vec![],
    };
    assert!(run_with_backend(
        &mut model,
        &catalog,
        &character,
        &chat("Установи модуль без аугментов"),
        &AtomicBool::new(false),
        |_| {}
    )
    .unwrap()
    .character
    .is_none());
}

#[test]
fn order_validation_accepts_explicit_build_parameters_and_stat_units() {
    use swtor_core::alfe::{BuildRequest, GameAction};
    let catalog = Catalog::load();
    for (prompt,value) in [
        ("Build Vigilance with item rating 344 and augment rating 300, accuracy 110 %, alacrity 2000, red stim, without guild bonus",json!({"discipline":"Vengeance","rating":344,"augments":{"rating":300},"accuracy_goal":{"percent":110.0},"alacrity_goal":2000,"stim":"versatile","guild":"none"})),
        ("Собери венженс только оружие без аугментов",json!({"discipline":"Vengeance","slots":[7,8],"augments":"none"})),
    ] {
        let request:BuildRequest=serde_json::from_value(value).unwrap();
        let validator=super::validation::OrderValidation::new(&chat(prompt));
        validator.check(&[GameAction::Assemble{request}],&[],&Character::default(),&catalog).unwrap();
    }
}

#[test]
fn explicit_no_stim_is_validated_and_reported_in_both_languages() {
    use swtor_core::alfe::{BuildRequest, GameAction};
    let catalog = Catalog::load();
    let request: BuildRequest =
        serde_json::from_value(json!({"discipline":"Vengeance","stim":"none"})).unwrap();
    for (prompt, russian, label) in [
        ("Build Vengeance without stim", false, "Stim: none"),
        ("Собери венженс без стима", true, "Стим: нет"),
    ] {
        let validator = super::validation::OrderValidation::new(&chat(prompt));
        validator
            .check(
                &[GameAction::Assemble { request: request.clone() }],
                &[],
                &Character::default(),
                &catalog,
            )
            .unwrap();
        let mut automatic = request.clone();
        automatic.stim = None;
        assert!(validator
            .check(
                &[GameAction::Assemble { request: automatic }],
                &[],
                &Character::default(),
                &catalog,
            )
            .is_err());
        let character = swtor_core::alfe::assemble(&catalog, &request).unwrap();
        let summary = super::build_summary(&catalog, &character, &request, true, russian, "");
        assert!(summary.contains(label), "{summary}");
    }
}

#[test]
fn order_validation_carries_a_resolved_item_reference_and_rejects_an_ambiguous_one() {
    let catalog = Catalog::load();
    for (suggestion, item, accepted) in [
        ("I suggest catalog item 0.", 0, true),
        ("I suggest catalog item 0.", 1, false),
        ("Choose catalog item 0 or catalog item 1.", 0, false),
    ] {
        let conversation = vec![
            ChatMessage {
                role: "assistant".into(),
                content: suggestion.into(),
            },
            ChatMessage {
                role: "user".into(),
                content: "Buy two of those".into(),
            },
        ];
        let mut model = Script {
            replies: vec![
                call(
                    "a",
                    "prepare_actions",
                    json!({"actions":[{"type":"buy","item":item,"quantity":2}]}),
                ),
                json!({"role":"assistant","content":"Done"}),
            ],
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model,
            &catalog,
            &Character::default(),
            &conversation,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(
            result.character.is_some(),
            accepted,
            "{suggestion} item {item}"
        );
    }
}

#[test]
fn order_validation_requires_item_clarification_before_an_ambiguous_critical_purchase() {
    let catalog = Catalog::load();
    let item = catalog
        .items
        .iter()
        .position(|i| i.stats.critical > 0 && !i.is_archived())
        .unwrap();
    let mut model = Script {
        replies: vec![
            call(
                "a",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":item,"quantity":2}]}),
            ),
            json!({"role":"assistant","content":"Done"}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &chat("Купи два на крит"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(result.character.is_none());
    let prompt = format!("Купи два {}", catalog.items[item].name);
    let mut model = Script {
        replies: vec![
            call(
                "b",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":item,"quantity":2}]}),
            ),
            json!({"role":"assistant","content":"Done"}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &chat(&prompt),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        result.character.unwrap().inventory.iter().flatten().count(),
        2
    );
}

#[test]
fn order_validation_counts_compound_number_words_without_using_the_item_name_rating() {
    let catalog = Catalog::load();
    let item = catalog
        .items
        .iter()
        .position(|i| i.category == "augment")
        .unwrap();
    for (prompt, quantity, item) in [
        ("Купи двадцать один предмет с индексом 0".into(), 21, 0),
        ("Buy twenty one copies of catalog item 0".into(), 21, 0),
        (format!("Buy {}", catalog.items[item].name), 1, item),
    ] {
        let mut model = Script {
            replies: vec![
                call(
                    "a",
                    "prepare_actions",
                    json!({"actions":[{"type":"buy","item":item,"quantity":quantity}]}),
                ),
                json!({"role":"assistant","content":"Done"}),
            ],
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model,
            &catalog,
            &Character::default(),
            &chat(&prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(
            result.character.unwrap().inventory.iter().flatten().count(),
            quantity as usize
        );
    }
}

/// Requires an already running, local-only tool-capable Ollama model. Does not
/// publish a character to the UI or the user's database.
#[test]
#[ignore = "requires an explicitly configured local model"]
fn live_local_discipline_clarifications_respect_mode_and_modifiers() {
    let config = super::ProviderConfig::from_env().unwrap();
    assert!(!config.is_hosted(), "Select a local model for this test.");
    assert!(config.model.is_some());
    let catalog = Catalog::load();
    let initial = Character::default();
    for (prompt, choice, side, equipped, preview) in [
        (
            "Посоветуй билд на танка без аугментов",
            "гард",
            "Guardian — Defense",
            14,
            true,
        ),
        (
            "Собери билд венженс или вируленс только оружие",
            "на ганса без аугментов",
            "Gunslinger — Dirty Fighting",
            2,
            false,
        ),
        (
            "Собери билд на джагу, только не рейдж, без аугментов",
            "венженс",
            "Juggernaut — Vengeance",
            14,
            false,
        ),
    ] {
        let invoke = |conversation: &[ChatMessage]| {
            super::run(
                &config,
                &catalog,
                &initial,
                conversation,
                &AtomicBool::new(false),
                |_| {},
            )
            .unwrap()
        };
        let mut conversation = chat(prompt);
        let question = invoke(&conversation);
        assert!(
            super::game_tools::is_clarification(&question.text) && question.character.is_none(),
            "{}",
            question.text
        );
        if prompt.contains("не рейдж") {
            assert!(!question.text.contains("Rage/Focus"));
        }
        conversation.push(ChatMessage {
            role: "assistant".into(),
            content: question.text,
        });
        conversation.extend(chat(choice));
        let answer = invoke(&conversation);
        let summary = answer.text.lines().take(2).collect::<Vec<_>>().join(" ");
        eprintln!("{prompt} → {choice} → {summary}");
        assert!(
            summary.contains(side)
                && summary.contains(&format!("Экипировано: {equipped}"))
                && summary.contains("Аугментов: 0"),
            "{summary}"
        );
        assert_eq!(answer.character.is_none(), preview);
        if let Some(character) = answer.character {
            assert_eq!(character.equipment.iter().flatten().count(), equipped);
            assert!(character
                .modifications
                .values()
                .flatten()
                .flatten()
                .all(|i| catalog.items[i.item].category != "augment"));
        }
        assert!(answer.save_name.is_none() && !answer.ask_save_name);
    }
}

/// Requires an already running, local-only tool-capable Ollama model. Does not
/// download models, start services or publish a GUI character.
#[test]
#[ignore = "requires an explicitly configured local model; set ALFE_MODEL and ALFE_LIVE_PROMPT"]
fn live_local_model_turn() {
    let config = super::ProviderConfig::from_env().unwrap();
    assert!(!config.is_hosted(), "Select a local model for this test.");
    assert!(
        config.model.is_some(),
        "Set ALFE_MODEL explicitly for this live check"
    );
    let prompt = std::env::var("ALFE_LIVE_PROMPT")
        .unwrap_or_else(|_| "Собери билд для ситха джаггернаута в дисциплине венженс".into());
    let result = super::run(
        &config,
        &Catalog::load(),
        &Character::default(),
        &chat(&prompt),
        &AtomicBool::new(false),
        |p| eprintln!("{}", p.label()),
    )
    .unwrap();
    for report in &result.reports {
        eprintln!(
            "TOOL {} {} source={} error={}",
            report.tool,
            report.arguments,
            report.result.get("source").unwrap_or(&Value::Null),
            report.result.get("error").unwrap_or(&Value::Null)
        );
    }
    eprintln!(
        "CHANGED={} SAVE={:?}\n{}",
        result.character.is_some(),
        result.save_name,
        result.text
    );
    if std::env::var("ALFE_LIVE_EXPECT_CHANGE").as_deref() == Ok("1") {
        assert!(
            result.character.is_some(),
            "Expected an actual prepared character"
        );
    }
    if std::env::var("ALFE_LIVE_EXPECT_CHANGE").as_deref() == Ok("0") {
        assert!(
            result.character.is_none(),
            "Read-only turn changed character"
        );
    }
    if let Some(character) = result.character.as_ref() {
        if prompt.to_lowercase().contains("без ауг") {
            let catalog = Catalog::load();
            assert!(character
                .modifications
                .values()
                .flatten()
                .flatten()
                .all(|owned| catalog.items[owned.item].category != "augment"));
        }
        if super::game_tools::grounded_build(&chat(&prompt))
            .is_some_and(|request| request.slots.is_none())
        {
            assert_eq!(character.equipment.iter().flatten().count(), 14);
        }
    }
}

#[test]
fn build_advice_clarification_keeps_preview_constraints_and_permissions() {
    let catalog = Catalog::load();
    for (prompt, question, reply, discipline, side) in [
        ("посоветуй билд на танка без аугментов", "Какую дисциплину использовать для билда — Immortal/Defense или Darkness/Kinetic Combat или Shield Tech/Shield Specialist?", "гард", "Immortal/Defense", "Guardian"),
        ("recommend a build for a Guardian without augments", "Which discipline should I use for the build, Immortal/Defense or Vengeance/Vigilance or Rage/Focus?", "Defense", "Immortal/Defense", "Guardian"),
    ] {
        let mut conversation = chat(prompt);
        conversation.push(ChatMessage { role: "assistant".into(), content: question.into() });
        conversation.extend(chat(reply));
        let request = super::grounded_build_advice(&conversation).expect("clarified advice must compute a preview");
        assert_eq!(request.discipline, discipline);
        assert_eq!(request.augments, swtor_core::alfe::Augments::None);
        let profile = swtor_core::alfe::resolve_discipline(&request.discipline).unwrap();
        assert_eq!(profile.mentioned_side(&super::game_tools::request_text(&conversation)).unwrap().0, side);
        let scope = super::game_tools::Scope::from_conversation(&conversation);
        assert!(scope.allowed.is_empty());
        assert!(!scope.save);
        let result = super::run_grounded_build(
            &mut Script { replies: vec![json!({"role":"assistant","content":null})], seen: vec![] },
            &catalog, &Character::default(), &conversation, request, true,
            &AtomicBool::new(false), |_| {},
        ).unwrap();
        assert!(result.character.is_none());
        assert!(result.save_name.is_none());
        assert!(!result.ask_save_name);
        assert_eq!(result.reports[0].result["simulation"], true);
        for unrelated in ["buy a relic", "save Test", "apply Defense", "thanks"] {
            conversation.last_mut().unwrap().content = unrelated.into();
            assert!(super::grounded_build_advice(&conversation).is_none(), "{unrelated}");
        }
        conversation[1].content = result.text;
        conversation.last_mut().unwrap().content = reply.into();
        assert!(super::grounded_build_advice(&conversation).is_none(), "completed advice must not repeat");
    }
}

#[test]
fn ambiguous_build_advice_asks_for_discipline_without_changing_character() {
    for prompt in [
        "посоветуй билд на танка без аугментов",
        "recommend a build for a Guardian without augments",
    ] {
        let conversation = chat(prompt);
        let result = run_with_backend(
            &mut Script {
                replies: vec![json!({"role":"assistant","content":null})],
                seen: vec![],
            },
            &Catalog::load(),
            &Character::default(),
            &conversation,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(result.text.contains("Immortal/Defense"), "{}", result.text);
        assert!(result.text.ends_with('?'));
        assert!(result.character.is_none());
        assert!(result.save_name.is_none());
    }
}

#[test]
fn asking_for_a_stim_does_not_start_a_full_build_preview() {
    let result = run_with_backend(
        &mut Script {
            replies: vec![
                json!({"role":"assistant","content":"Для танка подходит синий стим Fortitude."}),
            ],
            seen: vec![],
        },
        &Catalog::load(),
        &Character::default(),
        &chat("Посоветуй стим для танка"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(result.text.contains("Fortitude"), "{}", result.text);
    assert!(result.character.is_none());
}

#[test]
fn cancelling_a_pending_choice_closes_it_locally() {
    let config = super::ProviderConfig {
        base_url: "http://127.0.0.1:9/v1".into(),
        model: Some("no-server".into()),
        timeout_ms: 100,
        ..Default::default()
    };
    for (first, question, decline) in [
        (
            "собери билд на джагу",
            "Какую дисциплину использовать для билда?",
            "отмена",
        ),
        (
            "Build a Guardian",
            "Which discipline should I use for the build?",
            "no thanks",
        ),
    ] {
        let mut conversation = chat(first);
        conversation.push(ChatMessage {
            role: "assistant".into(),
            content: question.into(),
        });
        conversation.extend(chat(decline));
        let reply = super::run(
            &config,
            &Catalog::load(),
            &Character::default(),
            &conversation,
            &AtomicBool::new(false),
            |_| {},
        )
        .expect("declining a question does not need a model");
        assert!(
            reply.character.is_none()
                && reply.save_name.is_none()
                && !reply.ask_save_name
                && reply.reports.is_empty()
        );
        assert!(!super::game_tools::is_clarification(&reply.text));
        conversation.push(ChatMessage {
            role: "assistant".into(),
            content: reply.text,
        });
        conversation.extend(chat("Vengeance"));
        assert!(super::game_tools::grounded_build(&conversation).is_none());
    }
}

#[test]
fn grounded_model_fallback_is_exact_and_advice_remains_read_only() {
    let catalog = Catalog::load();
    let initial = Character::default();
    for simulation in [false, true] {
        let prompt = if simulation {
            "Посоветуй билд венженс без аугментов с Zeal"
        } else {
            "Собери билд венженс без аугментов с Zeal"
        };
        let conversation = chat(prompt);
        let request = if simulation {
            super::grounded_build_advice(&conversation)
        } else {
            super::game_tools::grounded_build(&conversation)
        }
        .unwrap();
        let mut model = Script {
            replies: vec![json!({"role":"assistant","content":"Unverified model text"})],
            seen: vec![],
        };
        let result = super::run_grounded_build(
            &mut model,
            &catalog,
            &initial,
            &conversation,
            request,
            simulation,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(result.character.is_none(), simulation);
        assert_eq!(
            result.reports[0].result["source"],
            "validated_explicit_command"
        );
        assert_eq!(result.reports[0].result["simulation"], simulation);
        assert!(!result.text.contains("Unverified model text"));
        assert!(result.text.contains("Точность"));
        assert!(!result.text.contains("Accuracy rating"));
        assert!(!result.text.contains("Щит 0 из 0"));
    }
    assert!(
        super::grounded_build_advice(&chat("Посоветуй билд венженс без неизвестных модулей"))
            .is_none()
    );
    assert!(!super::snapshot_question(&chat(
        "What is my accuracy if I install an augment?"
    )));
    assert!(super::snapshot_question(&chat(
        "What is my current accuracy? Read only, do not change anything."
    )));
}

#[test]
fn character_stats_shortcut_reports_the_active_character() {
    let catalog = Catalog::load();
    let empty = Character::default();
    let geared = swtor_core::alfe::assemble(
        &catalog,
        &swtor_core::alfe::BuildRequest::for_discipline("Vengeance"),
    )
    .unwrap();
    for (prompt, character, label) in [
        ("Покажи характеристики персонажа", &empty, "Точность"),
        ("Покажи характеристики персонажа", &geared, "Точность"),
        (" Show   character stats? ", &geared, "Accuracy"),
    ] {
        let body =
            json!({"choices":[{"message":{"role":"assistant","content":"Готово."}}]}).to_string();
        let base = server(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        let config =
            super::ProviderConfig::from_settings(Some(base), Some("fixture".into()), 3000).unwrap();
        let reply = super::run(
            &config,
            &catalog,
            character,
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();

        let accuracy = character.stats(&catalog).buffed_accuracy;
        assert!(reply.text.contains(&format!("{label}: {accuracy} (")), "{}", reply.text);
        assert!(reply.character.is_none() && reply.save_name.is_none() && !reply.ask_save_name);
        let report = reply.reports.iter().find(|r| r.tool == "read_character")
            .expect("current character snapshot");
        assert_eq!(report.result["character"]["stats"]["buffed_accuracy"], accuracy);
    }
    assert!(!super::snapshot_question(&chat(
        "Покажи характеристики персонажа после замены шлема",
    )));
}

#[test]
fn russian_build_orders_with_inflected_class_names_equip_the_requested_profile() {
    let catalog = Catalog::load();
    for (prompt, name) in [
        (
            "собери билд на снайпера в дисциплине вируленс",
            "Virulence/Dirty Fighting",
        ),
        ("собери билд на джаггерната венженс", "Vengeance/Vigilance"),
        ("собери билд на джагу в венге", "Vengeance/Vigilance"),
    ] {
        let conversation = chat(prompt);
        let request = super::game_tools::grounded_build(&conversation).expect(prompt);
        assert_eq!(request.discipline, name);
        let mut model = Script {
            replies: vec![json!({"role":"assistant","content":null})],
            seen: vec![],
        };
        let result = super::run_grounded_build(
            &mut model,
            &catalog,
            &Character::default(),
            &conversation,
            request,
            false,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let equipped = result.character.expect("completed build");
        assert_eq!(equipped.equipment.iter().flatten().count(), 14);
        assert_eq!(
            equipped
                .modifications
                .values()
                .flatten()
                .flatten()
                .filter(|owned| catalog.items[owned.item].category == "augment")
                .count(),
            14
        );
        assert!(result.text.contains(name));
    }
    assert!(super::game_tools::grounded_build(&chat("собери билд на снайпера венженс")).is_none());
    assert!(
        super::game_tools::grounded_build(&chat("собери билд на снайпера вируленс без шлема"))
            .is_none()
    );
    assert!(super::game_tools::grounded_build(&chat(
        "собери билд вируленс без аугментов без оружия"
    ))
    .is_none());
    assert_eq!(
        super::game_tools::grounded_build(&chat("собери билд на снайпера вируленс без аугментов"))
            .unwrap()
            .augments,
        swtor_core::alfe::Augments::None
    );
}

#[test]
fn discipline_followup_respects_the_original_class_and_gear_constraints() {
    let mut conversation = chat("собери билд на снайпера без аугментов");
    conversation.push(ChatMessage {
        role: "assistant".into(),
        content: "Какую дисциплину использовать для билда?".into(),
    });
    conversation.extend(chat("вируленс"));
    let request = super::game_tools::grounded_build(&conversation).expect("complete sniper order");
    assert_eq!(request.discipline, "Virulence/Dirty Fighting");
    assert_eq!(request.augments, swtor_core::alfe::Augments::None);
    let profile = swtor_core::alfe::resolve_discipline(&request.discipline).unwrap();
    assert_eq!(
        profile.mentioned_side(&super::game_tools::request_text(&conversation)),
        Some(("Sniper", "Virulence"))
    );
    conversation.last_mut().unwrap().content = "венженс".into();
    assert!(super::game_tools::grounded_build(&conversation).is_none());
}

#[test]
fn typo_in_build_command_or_game_term_keeps_the_requested_action_and_modifiers() {
    for (prompt, name) in [
        (
            "собреи билд на снапйера в дисицплине вирулесн без аугметнов",
            "Virulence/Dirty Fighting",
        ),
        (
            "Buidl a Vengence Jugernaut without augmnets",
            "Vengeance/Vigilance",
        ),
    ] {
        let request = super::game_tools::grounded_build(&chat(prompt)).expect(prompt);
        assert_eq!(request.discipline, name);
        assert_eq!(request.augments, swtor_core::alfe::Augments::None);
    }
    for text in [
        "не собреи билд венжнс",
        "guild vengeance",
        "if I buidl vengeance",
        "как собрат билд венжнс",
        "собери билд венженс или вирулесн",
    ] {
        assert!(
            super::game_tools::grounded_build(&chat(text)).is_none(),
            "{text}"
        );
    }
}

#[test]
fn player_contributed_descriptions_reach_the_build_and_advice_paths() {
    for (prompt, name) in [
        (
            "собери билд на дот-мерка",
            "Innovative Ordnance/Assault Specialist",
        ),
        ("собери танкового шадоу", "Darkness/Kinetic Combat"),
        (
            "собери билд на бурстового вангарда без аугментов",
            "Advanced Prototype/Tactics",
        ),
        (
            "дай билд на пиротехника для вангарда",
            "Pyrotech/Plasmatech",
        ),
        ("собери билд на арса мерка", "Arsenal/Gunnery"),
        ("собери билд для дрели-медика", "Medicine/Sawbones"),
    ] {
        let request = super::game_tools::grounded_build(&chat(prompt)).expect(prompt);
        assert_eq!(request.discipline, name);
        if prompt.contains("без аугментов") {
            assert_eq!(request.augments, swtor_core::alfe::Augments::None);
        }
    }
    let advice = chat("посоветуй билд на коммандо-медика");
    for vague in ["собери билд для рейдов", "собери билд на джагу для рейда"]
    {
        assert!(
            super::game_tools::grounded_build(&chat(vague)).is_none(),
            "{vague}"
        );
    }
    assert!(super::game_tools::grounded_build(&advice).is_none());
    assert_eq!(
        super::grounded_build_advice(&advice).unwrap().discipline,
        "Bodyguard/Combat Medic"
    );
    for query in [
        "как дать билд на дот-мерка?",
        "не давай билд на пиротехника",
        "собери дот-мерка без брони",
        "собери дот-мерка танка",
    ] {
        assert!(
            super::game_tools::grounded_build(&chat(query)).is_none(),
            "{query}"
        );
    }
}

#[test]
fn choosing_an_offered_discipline_keeps_the_original_augment_constraint() {
    let mut conversation = chat("собери билд венженс или вирулесн без аугментов");
    let clarify = run_with_backend(
        &mut Script {
            replies: vec![json!({"role":"assistant","content":null})],
            seen: vec![],
        },
        &Catalog::load(),
        &Character::default(),
        &conversation,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(clarify.character.is_none());
    assert!(
        clarify.text.contains("Vengeance")
            && clarify.text.contains("Virulence")
            && clarify.text.ends_with('?'),
        "{}",
        clarify.text
    );
    conversation.push(ChatMessage {
        role: "assistant".into(),
        content: clarify.text,
    });
    conversation.extend(chat("вирулесн"));
    let build = super::game_tools::grounded_build(&conversation)
        .expect("player selected one of the offered disciplines");
    assert_eq!(build.discipline, "Virulence/Dirty Fighting");
    assert_eq!(build.augments, swtor_core::alfe::Augments::None);
}

#[test]
fn saved_arsenal_chat_recovers_both_ratings_when_the_player_points_back() {
    let question = "Какие предметы или бонусы нужно учесть в билде Arsenal/Gunnery?";
    let mut conversation = chat("собери билд на мерсенари в арсенале");
    for (role, content) in [
        ("assistant", question),
        ("user", "300 аугменты, 344 рейтинг"),
        ("assistant", question),
        ("user", "я же написал какие"),
    ] {
        conversation.push(ChatMessage {
            role: role.into(),
            content: content.into(),
        });
    }
    let request =
        super::game_tools::grounded_build(&conversation).expect("the order is already specified");
    assert_eq!(request.discipline, "Arsenal/Gunnery");
    assert_eq!(request.augments, swtor_core::alfe::Augments::Rating(300));
    assert_eq!(request.rating, Some(344));
    assert!(super::game_tools::grounded_build(&chat("я же написал какие")).is_none());
}

#[test]
fn a_rating_only_followup_edits_only_the_last_completed_build_in_the_chat() {
    let mut conversation = chat("собери билд на мерсенари в дисциплине арсенал");
    conversation.push(ChatMessage{role:"assistant".into(),
        content:"Билд собран.\nArsenal/Gunnery · Экипировано: 14\n[Calculator results] [{\"tool\":\"prepare_requested_build\",\"result\":[]}]".into()});
    conversation.extend(chat("300 аугменты, 344 рейтинг"));
    let request = super::game_tools::grounded_build(&conversation)
        .expect("ratings refine the last actual build");
    assert_eq!(request.discipline, "Arsenal/Gunnery");
    assert_eq!(request.augments, swtor_core::alfe::Augments::Rating(300));
    assert_eq!(request.rating, Some(344));
    for tool in ["simulate_requested_build", "buy_items", "read_character"] {
        conversation[1].content =
            format!("Результат\n[Calculator results] [{{\"tool\":\"{tool}\",\"result\":[]}}]");
        assert!(super::game_tools::grounded_build(&conversation).is_none());
    }
    assert!(super::game_tools::grounded_build(&chat("300 аугменты, 344 рейтинг")).is_none());
}

#[test]
fn strict_arsenal_order_asks_about_the_two_implants_before_applying_anything() {
    let mut request = swtor_core::alfe::BuildRequest::for_discipline("Arsenal/Gunnery");
    request.rating = Some(344);
    request.augments = swtor_core::alfe::Augments::Rating(300);
    let result = super::run_grounded_build(
        &mut Script {
            replies: vec![json!({"role":"assistant","content":null})],
            seen: vec![],
        },
        &Catalog::load(),
        &Character::default(),
        &chat("Build Arsenal with item rating 344 and augment rating 300"),
        request,
        false,
        &AtomicBool::new(false),
        |_| {},
    )
    .expect("offer the actual available implants");
    assert!(
        result.character.is_none() && result.text.ends_with('?'),
        "{}",
        result.text
    );
    assert!(
        ["344", "380", "300", "unavailable"]
            .iter()
            .all(|word| result.text.to_lowercase().contains(word)),
        "{}",
        result.text
    );
}

#[test]
fn rating_exception_applies_only_the_displayed_offer_and_preserves_every_augment() {
    let catalog = Catalog::load();
    let mut messages = chat("собери билд на мерка в арсенале, 300 аугменты, 344 рейтинг");
    let request = super::game_tools::grounded_build(&messages).unwrap();
    let offer = super::rating_offer::proposed(&catalog, &request, true).unwrap();
    messages.push(ChatMessage {
        role: "assistant".into(),
        content: offer.question.clone(),
    });
    messages.extend(chat("да"));
    let resolve = |messages: &[ChatMessage]| {
        super::rating_offer_reply(&catalog, messages, &AtomicBool::new(false)).unwrap()
    };
    let applied = resolve(&messages).unwrap();
    let character = applied.character.unwrap();
    assert_eq!(character, offer.character);
    assert!(character.buffs.discipline_alacrity);
    assert!(applied.text.contains("Arsenal/Gunnery") && applied.save_name.is_none());
    assert_eq!(
        applied.reports[0].result["cost"],
        Character::default().balance - character.balance
    );
    let augment_ratings = character
        .modifications
        .values()
        .flatten()
        .flatten()
        .filter_map(|owned| {
            let item = &catalog.items[owned.item];
            (item.category == "augment").then_some(item.rating)
        })
        .collect::<Vec<_>>();
    assert_eq!(augment_ratings, vec![300; 14]);
    messages[2].content = "нет".into();
    assert!(resolve(&messages).unwrap().character.is_none());
    messages[2].content = "да, но без аугментов".into();
    assert!(resolve(&messages).is_none());
    messages[2].content = "да".into();
    messages[1].content = offer.question.replace("380", "379");
    assert!(resolve(&messages).is_none());
    assert!(resolve(&chat("да")).is_none());

    messages[1].content = offer.question;
    messages[2].content = "да".into();
    messages.push(ChatMessage {
        role: "assistant".into(),
        content: format!("{}\n[Calculator results] [{{\"tool\":\"prepare_requested_build\",\"source\":\"confirmed_catalog_alternative\"}}]", applied.text),
    });
    messages.extend(chat("310 аугменты."));
    let updated =
        super::game_tools::grounded_build(&messages).expect("refine the confirmed character");
    assert_eq!(updated.discipline, request.discipline);
    assert_eq!(updated.rating, Some(344));
    assert_eq!(updated.augments, swtor_core::alfe::Augments::Rating(310));
}

#[test]
fn silent_model_asks_about_unresolved_build_details_in_the_players_language() {
    let mut model = Script {
        replies: vec![json!({"role":"assistant","content":null})],
        seen: vec![],
    };
    let result = model_tool_turn(
        &mut model,
        &Catalog::load(),
        &Character::default(),
        &chat("собери билд на снайпера вируленс с необычным набором"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(
        result.text.contains("Virulence") && result.text.ends_with('?'),
        "{}",
        result.text
    );
    assert!(result.character.is_none() && result.save_name.is_none());
}

#[test]
fn read_only_tools_do_not_complete_build_orders_or_publish_promised_stats() {
    let mut resumed = chat("собери билд на сина танка");
    resumed.push(ChatMessage {
        role: "assistant".into(),
        content: "Какую дисциплину использовать для билда?".into(),
    });
    resumed.push(ChatMessage {
        role: "user".into(),
        content: "даркнесс".into(),
    });
    let promise = "The correct discipline is Darkness. Accuracy (344). Let me prepare the actions for your build.";
    for (conversation, expected_prefix, save_first, final_reply) in [
        (resumed, "Как", false, promise),
        (
            chat("Собери билд Darkness с сопротивлением огню"),
            "Какие предметы или бонусы",
            false,
            promise,
        ),
        (
            chat("Build Darkness with fire resistance"),
            "Which items or bonuses",
            false,
            promise,
        ),
        (
            chat("Собери билд Darkness с сопротивлением огню и сохрани Танк"),
            "Какие предметы или бонусы",
            true,
            promise,
        ),
        (
            chat("Собери билд Darkness с сопротивлением огню"),
            "Какие предметы должны давать сопротивление огню?",
            false,
            "Какие предметы должны давать сопротивление огню?",
        ),
    ] {
        let mut replies = vec![call(
            "profile",
            "read_disciplines",
            json!({"query":"Darkness"}),
        )];
        if save_first {
            replies.push(call("save", "save_build", json!({"name":"Танк"})));
        }
        replies.push(json!({"role":"assistant","content":final_reply}));
        let mut model = Script {
            replies,
            seen: vec![],
        };
        let result = model_tool_turn(
            &mut model,
            &Catalog::load(),
            &Character::default(),
            &conversation,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(result.text.starts_with(expected_prefix), "{}", result.text);
        assert!(result.text.ends_with('?'));
        assert!(!result.text.contains("344") && !result.text.contains("Let me prepare"));
        assert!(result.character.is_none() && result.save_name.is_none() && !result.ask_save_name);
        assert_eq!(result.reports[0].tool, "read_disciplines");
        assert!(result
            .reports
            .iter()
            .all(|report| report.tool != "prepare_actions"));
        assert_eq!(model.seen.len(), if save_first { 3 } else { 2 });
    }
}

#[test]
fn explicit_connection_check_reports_the_responding_model_only_after_a_completion() {
    for (status, content, error) in [
        ("200 OK", "Test /think", None),
        ("503 Service Unavailable", "", Some("503")),
        ("200 OK", " ", Some("пустой ответ")),
    ] {
        let body=json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":content}}]}).to_string();
        let config = super::ProviderConfig {
            model: Some("local-fixture".into()),
            timeout_ms: 2000,
            base_url: server(format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )),
            ..Default::default()
        };
        let result = super::run(
            &config,
            &Catalog::load(),
            &Character::default(),
            &chat("проверка связи"),
            &AtomicBool::new(false),
            |_| {},
        );
        if let Some(error) = error {
            assert!(result.unwrap_err().contains(error));
        } else {
            let reply = result.unwrap();
            assert!(reply.text.contains("На связи") && reply.text.contains("local-fixture"));
            assert!(reply.character.is_none() && reply.save_name.is_none());
        }
    }
}

#[test]
fn cloud_model_names_and_remote_ollama_metadata_are_rejected() {
    for model in ["gpt-oss:120b-cloud", "remote-cloud:latest", "CLOUD-ALIAS"] {
        let config = super::ProviderConfig {
            base_url: "http://127.0.0.1:9/v1".into(),
            model: Some(model.into()),
            timeout_ms: 10,
            ..Default::default()
        };
        let result = super::HttpBackend::connect(&config, &AtomicBool::new(false));
        assert!(matches!(result,Err(error) if error.contains("cloud models are not used")));
    }
    assert!(super::has_remote_metadata(
        &json!({"remote_host":"https://remote.invalid"})
    ));
    assert!(super::has_remote_metadata(
        &json!({"details":{"remote_model":"alias"}})
    ));
    assert!(!super::has_remote_metadata(
        &json!({"remote_host":"","details":{"family":"qwen3"}})
    ));
}

#[test]
fn reply_language_repairs_wrong_prose_and_clarifications_without_tools() {
    struct BilingualModel {
        clarification: Option<Value>,
        translation: Option<Value>,
    }
    impl ModelBackend for BilingualModel {
        fn next(&mut self, _: &[Value], tools: &[Value], _: &AtomicBool) -> Result<Value, String> {
            if let Some(clarification) = self.clarification.take() {
                return Ok(clarification);
            }
            assert!(tools.is_empty(), "a translation has no calculator tools");
            Ok(self.translation.take().expect("only one translation call"))
        }
    }
    let catalog = Catalog::load();
    for (prompt, wrong, fixed, clarification) in [
        (
            "Расскажи о Darkness",
            "Here is an explanation of Darkness.",
            "Darkness — танковая дисциплина.",
            false,
        ),
        (
            "Explain the term «син»",
            "Это сокращение названия класса.",
            "It is short for Assassin.",
            false,
        ),
        (
            "Объясни выбор щита",
            "Конечно.\nYou should use more shield rating.",
            "Щит помогает танку поглощать часть входящего урона.",
            false,
        ),
        (
            "Расскажи о поправке",
            "The adjustment is -1.5%.",
            "Поправка составляет −1,5 %.",
            false,
        ),
        (
            "Помоги с экипировкой",
            "Which slot should I use?",
            "Какой слот экипировки выбрать?",
            true,
        ),
        (
            "Help me choose gear",
            "Какой слот использовать?",
            "Which equipment slot should I use?",
            true,
        ),
    ] {
        let mut model = BilingualModel {
            clarification: clarification
                .then(|| call("clarify", "clarify", json!({"question":wrong}))),
            translation: Some(json!({"role":"assistant","content":fixed})),
        };
        if !clarification {
            // Test the translator itself: unsupported factual prose may no longer
            // pass through the player-facing theorycraft policy.
            let translated = super::reply_text::verified(
                &mut model,
                &catalog,
                wrong,
                super::language::russian(&chat(prompt)),
                false,
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(translated, fixed, "{prompt}");
            assert!(model.translation.is_none());
            continue;
        }
        let result = run_with_backend(
            &mut model,
            &catalog,
            &Character::default(),
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(result.text, fixed, "{prompt}");
        assert!(model.clarification.is_none() && model.translation.is_none());
        assert!(result.character.is_none() && result.save_name.is_none());
    }
}

#[test]
fn reply_language_rejects_another_wrong_answer_or_actions_during_a_rewrite() {
    for (first, second) in [
        (
            "The shield rating is 5000.",
            json!({"role":"assistant","content":"Another English answer."}),
        ),
        (
            "The shield rating is 5000.",
            json!({"role":"assistant","content":"Тебе потребуется 999 щита."}),
        ),
        (
            "Your deficit is -500.",
            json!({"role":"assistant","content":"Твой дефицит 500."}),
        ),
        (
            "Your chance is 10%.",
            json!({"role":"assistant","content":"Шанс составляет 10."}),
        ),
        (
            "Use Mark of Power.",
            json!({"role":"assistant","content":"Используй Unnatural Might."}),
        ),
        (
            "This build uses Darkness.",
            json!({"role":"assistant","content":"Этот билд использует Hatred."}),
        ),
        (
            "This choice improves shielding.",
            json!({"role":"assistant","content":"?"}),
        ),
        (
            "The shield rating is 5000.",
            call("s", "save_build", json!({"name":"Invented"})),
        ),
    ] {
        let mut model = Script {
            replies: vec![second],
            seen: vec![],
        };
        let result = super::reply_text::verified(
            &mut model,
            &Catalog::load(),
            first,
            true,
            false,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(result.contains("по-русски"), "{result}");
        assert_eq!(model.seen.len(), 1);
    }
}

#[test]
#[ignore = "requires an explicitly configured local model"]
fn live_local_chat_switches_reply_language_with_the_players_question() {
    let config = super::ProviderConfig::from_env().unwrap();
    assert!(!config.is_hosted(), "Select a local model for this test.");
    assert!(config.model.is_some());
    let catalog = Catalog::load();
    let mut conversation = Vec::new();
    for (prompt, russian) in [
        ("Объясни одним предложением, зачем танку щит.", true),
        ("How does a shield help a tank?", false),
        ("Что означает Darkness?", true),
        ("What does син mean?", false),
    ] {
        conversation.extend(chat(prompt));
        let reply = super::run(
            &config,
            &catalog,
            &Character::default(),
            &conversation,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(
            super::language::matches(&reply.text, russian, &catalog),
            "{}",
            reply.text
        );
        assert!(
            !reply.text.contains("Не удалось сформулировать")
                && !reply.text.contains("couldn't phrase"),
            "{}",
            reply.text
        );
        assert!(reply.character.is_none() && reply.save_name.is_none());
        eprintln!("{prompt} → {}", reply.text.lines().next().unwrap());
        conversation.push(ChatMessage {
            role: "assistant".into(),
            content: reply.text,
        });
    }
}

#[test]
fn greetings_and_help_introduce_scope_in_the_players_language_without_tool_calls() {
    let catalog = Catalog::load();
    for (prompt, russian) in [
        ("Привет", true),
        ("Hello", false),
        ("Что ты умеешь?", true),
        ("What can you do?", false),
    ] {
        let mut model = Script {
            replies: vec![],
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model,
            &catalog,
            &Character::default(),
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(
            result.text.contains("SWTOR")
                && super::language::matches(&result.text, russian, &catalog)
        );
        assert!(model.seen.is_empty() && result.reports.is_empty() && result.character.is_none());
    }
}

#[test]
fn buy_tool_accepts_unambiguous_decimal_strings_from_small_models() {
    let mut model = Script {
        replies: vec![
            call("b", "buy_items", json!({"item":"0","quantity":"2"})),
            json!({"role":"assistant","content":"Bought two."}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &Catalog::load(),
        &Character::default(),
        &chat("Buy two copies of catalog item 0"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        result.character.unwrap().inventory.iter().flatten().count(),
        2
    );
}

#[test]
fn buy_two_then_install_one_preserves_remaining_copy_across_turns() {
    let catalog = Catalog::load();
    let augment = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.rating == 286)
        .unwrap();
    let mut initial = Character::default();
    let helmet_slot = initial.buy(&catalog, 0).unwrap();
    initial.equip(&catalog, helmet_slot).unwrap();
    let parent = initial.equipment[0].unwrap().id;
    let prompt = format!("Купи два предмета с индексом {augment}");
    let mut model = Script {
        replies: vec![
            call("buy", "buy_items", json!({"item":augment,"quantity":2})),
            json!({"role":"assistant","content":"Куплены два аугмента."}),
        ],
        seen: vec![],
    };
    let bought = run_with_backend(
        &mut model,
        &catalog,
        &initial,
        &chat(&prompt),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let bought_character = bought.character.unwrap();
    let modification = bought_character
        .inventory
        .iter()
        .flatten()
        .find(|o| o.item == augment)
        .unwrap()
        .id;
    let mut conversation = chat(&prompt);
    conversation.push(ChatMessage {
        role: "assistant".into(),
        content: bought.text,
    });
    conversation.push(ChatMessage {
        role: "user".into(),
        content: "Установи один из этих аугментов в шлем".into(),
    });
    let mut model = Script {
        replies: vec![
            call("read", "read_character", json!({})),
            call(
                "install",
                "prepare_actions",
                json!({"actions":[{"type":"install","parent_id":parent,"modification_id":modification}]}),
            ),
            json!({"role":"assistant","content":"Один установлен."}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &bought_character,
        &conversation,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap()
    .character
    .unwrap();
    assert_eq!(
        result
            .inventory
            .iter()
            .flatten()
            .filter(|o| o.item == augment)
            .count(),
        1
    );
    assert_eq!(
        result.modifications[&parent]
            .iter()
            .flatten()
            .filter(|o| o.item == augment)
            .count(),
        1
    );
    assert_eq!(initial.inventory.iter().flatten().count(), 0);
    assert_eq!(bought_character.inventory.iter().flatten().count(), 2);
}

#[test]
fn ambiguous_purchase_plain_reply_becomes_specific_question_and_short_answer_continues() {
    let catalog = Catalog::load();
    let initial = Character::default();
    let prompt = "Купи два на крит";
    for (reply, expected) in [
        ("Готово.", "Какой именно предмет на крит купить?"),
        (
            "Какой именно предмет на крит купить?",
            "Какой именно предмет на крит купить?",
        ),
        (
            "Какие именно аугменты купить?",
            "Какие именно аугменты купить?",
        ),
    ] {
        let mut model = Script {
            replies: vec![json!({"role":"assistant","content":reply})],
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model,
            &catalog,
            &initial,
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(result.text, expected);
        assert!(result.character.is_none());
        let item = catalog
            .items
            .iter()
            .position(|i| i.category == "augment" && i.stats.critical > 0)
            .unwrap();
        let mut context = chat(prompt);
        context.push(ChatMessage {
            role: "assistant".into(),
            content: result.text,
        });
        context.push(ChatMessage {
            role: "user".into(),
            content: format!("Предмет с индексом {item}"),
        });
        let mut model = Script {
            replies: vec![
                call("b", "buy_items", json!({"item":item,"quantity":2})),
                json!({"role":"assistant","content":"Куплены два."}),
            ],
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model,
            &catalog,
            &initial,
            &context,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(
            result.character.unwrap().inventory.iter().flatten().count(),
            2
        );
    }
}

#[test]
fn named_purchase_clarification_attaches_the_copy_count_to_the_selected_item() {
    let catalog = Catalog::load();
    let initial = Character::default();
    let item = catalog.items.iter()
        .position(|i| i.name == "Advanced Critical Augment 74")
        .unwrap();
    for (order, question, answer) in [
        (
            "Купи два на крит",
            "Какой именно предмет на крит купить?",
            "Нужны Advanced Critical Augment 74, две штуки",
        ),
        (
            "Buy two critical items",
            "Which item should I buy?",
            "Advanced Critical Augment 74, two copies.",
        ),
    ] {
        let mut history = chat(order);
        history.push(ChatMessage {
            role: "assistant".into(),
            content: question.into(),
        });
        history.push(ChatMessage {
            role: "user".into(),
            content: answer.into(),
        });
        let mut model = Script {
            replies: vec![
                call("buy", "buy_items", json!({"item":item,"quantity":2})),
                json!({"role":"assistant","content":"OK"}),
            ],
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model, &catalog, &initial, &history, &AtomicBool::new(false), |_| {},
        ).unwrap();
        let after = result.character.unwrap_or_else(|| panic!("{answer}: {}", result.text));
        let bought: Vec<_> = after.inventory.iter().flatten().map(|copy| copy.item).collect();
        assert_eq!(bought, [item, item]);
        assert_eq!(initial.balance - after.balance, 2 * catalog.items[item].price);
    }
}

#[test]
fn trailing_copy_counts_stay_with_their_own_items_and_reject_conflicts() {
    use super::validation::OrderValidation;
    use swtor_core::alfe::GameAction;

    let catalog = Catalog::load();
    let initial = Character::default();
    let buy = |item, quantity| GameAction::Buy { item, quantity };
    let actions = [buy(0, 2), buy(1, 3)];
    let order = OrderValidation::new(&chat(
        "Buy catalog item 0, two copies and catalog item 1, three copies",
    ));
    order.check(&actions, &[], &initial, &catalog).unwrap();
    order.finish(&actions, &catalog).unwrap();
    assert!(order.check(&[buy(0, 3), buy(1, 2)], &[], &initial, &catalog).is_err());
    for invalid in [
        "Buy two copies of catalog item 0, three copies",
        "Buy catalog item 0, -2 copies",
        "Buy catalog item 0, 0 copies",
        "Buy catalog item 0, two copies of something else",
    ] {
        let order = OrderValidation::new(&chat(invalid));
        assert!(order.check(&[buy(0, 2)], &[], &initial, &catalog).is_err(), "{invalid}");
    }
}

#[test]
fn rejected_ambiguous_purchase_asks_instead_of_showing_technical_error() {
    let catalog = Catalog::load();
    let item = catalog
        .items
        .iter()
        .position(|i| i.stats.critical > 0 && !i.is_archived())
        .unwrap();
    let mut model = Script {
        replies: vec![
            call("b", "buy_items", json!({"item":item,"quantity":2})),
            json!({"role":"assistant","content":"Done"}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &chat("Купи два на крит"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(result.text, "Какой именно предмет на крит купить?");
    assert!(result.character.is_none());
}

#[test]
fn completed_quoted_question_does_not_authorize_another_purchase() {
    let catalog = Catalog::load();
    let mut context = chat("Buy two copies of catalog item 0");
    context.push(ChatMessage {
        role: "assistant".into(),
        content: "Bought two. Earlier you asked \"Which item?\"".into(),
    });
    context.push(ChatMessage {
        role: "user".into(),
        content: "Catalog item 0".into(),
    });
    let mut model = Script {
        replies: vec![
            call("b", "buy_items", json!({"item":0,"quantity":2})),
            json!({"role":"assistant","content":"Done"}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(result.character.is_none());
}

#[test]
fn funds_failure_keeps_actual_reason_instead_of_a_clarification() {
    let catalog = Catalog::load();
    let mut initial = Character::default();
    initial.balance = 0;
    let mut model = Script {
        replies: vec![
            call("b", "buy_items", json!({"item":0,"quantity":2})),
            json!({"role":"assistant","content":"Done"}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &initial,
        &chat("Купи два предмета с индексом 0"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(result.text.contains("Недостаточно кредитов"));
    assert!(!result.text.ends_with('?'));
    assert!(result.character.is_none());
}

#[test]
fn repeated_clarifications_keep_the_original_order_until_the_player_selects_an_item() {
    let catalog = Catalog::load();
    let item = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.stats.critical > 0)
        .unwrap();
    let mut context = chat("Купи два на крит");
    context.push(ChatMessage {
        role: "assistant".into(),
        content: "Какой именно предмет на крит купить?".into(),
    });
    context.push(ChatMessage {
        role: "user".into(),
        content: "Аугменты".into(),
    });
    context.push(ChatMessage{role:"assistant".into(),content:"Какие именно аугменты купить?\n[Calculator results] [{\"tool\":\"search_catalog\",\"result\":[]}]".into()});
    context.push(ChatMessage {
        role: "user".into(),
        content: format!("Предмет с индексом {item}"),
    });
    let mut model = Script {
        replies: vec![
            call("b", "buy_items", json!({"item":item,"quantity":2})),
            json!({"role":"assistant","content":"Куплены два."}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        result.character.unwrap().inventory.iter().flatten().count(),
        2
    );
}

#[test]
fn a_model_request_to_specify_an_item_keeps_the_purchase_open() {
    let catalog = Catalog::load();
    let item = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.stats.critical > 0)
        .unwrap();
    for (prompt, request, choice, bought) in [
        (
            "Купи два на крит",
            "Пожалуйста, укажите, что именно купить и сколько (например, 2).",
            format!("Предмет с индексом {item}"),
            "Куплены два предмета.",
        ),
        (
            "Buy two critical items",
            "Please tell me which item you want.",
            format!("Catalog item {item}"),
            "Bought two items.",
        ),
    ] {
        let mut context = chat(prompt);
        let mut model = Script {
            replies: vec![
                call("q", "clarify", json!({"question":request})),
                call("b", "buy_items", json!({"item":item,"quantity":2})),
                json!({"role":"assistant","content":bought}),
            ],
            seen: vec![],
        };
        let initial = Character::default();
        let cancel = AtomicBool::new(false);
        let first =
            run_with_backend(&mut model, &catalog, &initial, &context, &cancel, |_| {}).unwrap();
        assert!(first.character.is_none());
        context.push(ChatMessage {
            role: "assistant".into(),
            content: first.text,
        });
        context.extend(chat(&choice));
        let reply =
            run_with_backend(&mut model, &catalog, &initial, &context, &cancel, |_| {}).unwrap();
        let character = reply
            .character
            .expect("the item choice should complete the earlier order");
        let items: Vec<_> = character
            .inventory
            .iter()
            .flatten()
            .map(|owned| owned.item)
            .collect();
        assert_eq!(items, [item, item], "{prompt}");
    }
}

#[test]
fn unresolved_discipline_and_english_purchase_receive_concrete_questions() {
    for (prompt, expected) in [
        (
            "Собери билд для джаггера",
            "Какую дисциплину использовать для билда — Immortal/Defense или Vengeance/Vigilance или Rage/Focus?",
        ),
        (
            "Buy two critical items",
            "Which critical item should I buy?",
        ),
    ] {
        let mut model = Script {
            replies: vec![json!({"role":"assistant","content":"Done"})],
            seen: vec![],
        };
        let result = run_with_backend(
            &mut model,
            &Catalog::load(),
            &Character::default(),
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(result.text, expected);
        assert!(result.character.is_none());
    }
}

#[test]
fn empty_search_before_unresolved_purchase_still_returns_a_question() {
    let mut model = Script {
        replies: vec![
            call("s", "search_catalog", json!({"query":"на крит"})),
            json!({"role":"assistant","content":"No catalog item named that. Provide the exact name."}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &Catalog::load(),
        &Character::default(),
        &chat("Купи два на крит"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(result.text, "Какой именно предмет на крит купить?");
    assert!(result.character.is_none());
}

#[test]
#[ignore = "requires explicitly configured local model; performs an isolated two-turn draft purchase"]
fn live_local_clarification_purchase() {
    let config = super::ProviderConfig::from_env().unwrap();
    assert!(!config.is_hosted(), "Select a local model for this test.");
    assert!(config.model.is_some());
    let catalog = Catalog::load();
    let initial = Character::default();
    let mut context = chat("Купи два на крит");
    let first = super::run(
        &config,
        &catalog,
        &initial,
        &context,
        &AtomicBool::new(false),
        |p| eprintln!("{}", p.label()),
    )
    .unwrap();
    eprintln!("QUESTION={}", first.text);
    assert!(first.character.is_none());
    assert!(first.text.ends_with('?'));
    let item = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.stats.critical > 0 && i.rating == 286)
        .unwrap();
    context.push(ChatMessage {
        role: "assistant".into(),
        content: first.text,
    });
    context.push(ChatMessage {
        role: "user".into(),
        content: format!("Предмет с индексом {item}"),
    });
    let result = super::run(
        &config,
        &catalog,
        &initial,
        &context,
        &AtomicBool::new(false),
        |p| eprintln!("{}", p.label()),
    )
    .unwrap();
    for report in &result.reports {
        eprintln!(
            "TOOL {} {} error={}",
            report.tool,
            report.arguments,
            report.result.get("error").unwrap_or(&Value::Null)
        );
    }
    eprintln!("ANSWER={}", result.text);
    let changed = result
        .character
        .expect("A concrete player choice should buy the requested copies");
    assert_eq!(changed.inventory.iter().flatten().count(), 2);
    assert!(changed
        .inventory
        .iter()
        .flatten()
        .all(|owned| owned.item == item));
    assert_eq!(
        changed.balance,
        initial.balance - 2 * catalog.items[item].price
    );
    assert_eq!(changed.equipment, initial.equipment);
}

#[test]
fn factual_summaries_localize_slots_buffs_and_preserve_values_and_game_names() {
    use swtor_core::alfe::{set_stim, Stim};
    let catalog = Catalog::load();
    let mut initial = Character::default();
    let helmet = initial.buy(&catalog, 0).unwrap();
    initial.equip(&catalog, helmet).unwrap();
    let augment = catalog
        .items
        .iter()
        .position(|item| item.category == "augment")
        .unwrap();
    let bag_slot = initial.buy(&catalog, augment).unwrap();
    initial
        .install_modification(
            &catalog,
            initial.equipment[0].unwrap(),
            bag_slot,
            initial.inventory[bag_slot].unwrap(),
        )
        .unwrap();
    for (stim, russian_stim, english_stim) in [
        (
            Stim::Proficient,
            "Proficient Stim (+264 к рейтингу точности, +109 к рейтингу крита)",
            "Proficient Stim (+264 Accuracy, +109 Critical)",
        ),
        (
            Stim::Versatile,
            "Versatile Stim (+264 к мастерству, +109 к мощности)",
            "Versatile Stim (+264 Mastery, +109 Power)",
        ),
        (
            Stim::Fortitude,
            "Fortitude Stim (+264 к выносливости, +109 к рейтингу защиты)",
            "Fortitude Stim (+264 Endurance, +109 Defense)",
        ),
    ] {
        let mut character = initial.clone();
        set_stim(&mut character, stim);
        character.buffs.guild_alacrity = stim == Stim::Proficient;
        character.buffs.guild_critical = !character.buffs.guild_alacrity;
        character.buffs.discipline_accuracy = stim == Stim::Fortitude;
        character.buffs.discipline_alacrity = stim == Stim::Proficient;
        let stats = character.stats(&catalog);
        let before = character.clone();
        let russian = super::factual_summary(&catalog, &character, true);
        let english = super::factual_summary(&catalog, &character, false);
        assert!(
            russian.contains(&format!(
                "Шлем: {} ({})",
                catalog.items[0].name, catalog.items[0].rating
            )),
            "{russian}"
        );
        assert!(english.contains(&format!(
            "Helmet: {} ({})",
            catalog.items[0].name, catalog.items[0].rating
        )));
        let installed = &catalog.items[augment];
        assert!(russian.contains(&format!("{} ({})", installed.name, installed.rating)));
        assert!(english.contains(&format!("{} ({})", installed.name, installed.rating)));
        assert!(russian.contains(russian_stim), "{russian}");
        assert!(english.contains(english_stim));
        if character.buffs.guild_alacrity {
            assert!(russian.contains("Zeal (+5% к алакрити)"));
            assert!(english.contains("Zeal (+5% Alacrity)"));
        } else {
            assert!(russian.contains("Fortune (+5% к шансу крита)"));
            assert!(english.contains("Fortune (+5% Critical)"));
        }
        for label in [
            "Классовый бонус к мастерству",
            "Классовый бонус к мощности",
            "Классовый бонус к шансу крита",
            "Классовый бонус к выносливости",
            "Бонус компаньона к здоровью",
            "Бонус компаньона к шансу крита",
            "Бонус компаньона к критическому множителю",
            "Бонус компаньона к точности",
            "Бонус компаньона к получаемому лечению",
            "Датакроны мастерства",
            "Датакроны выносливости",
        ] {
            assert!(russian.contains(label), "Missing {label}: {russian}");
        }
        assert!(russian.contains(&format!(
            "Точность: {} ({:.2}%)",
            stats.buffed_accuracy, stats.accuracy_white_percent
        )));
        assert!(english.contains(&format!(
            "Accuracy: {} ({:.2}%)",
            stats.buffed_accuracy, stats.accuracy_white_percent
        )));
        assert!(russian.contains(&format!("Баланс: {}", character.balance)));
        assert!(english.contains(&format!("Balance: {}", character.balance)));
        assert!(
            !russian.contains("class mastery")
                && !russian.contains("companion ")
                && !russian.contains("datacron ")
        );
        assert!(!english.chars().any(|c| ('а'..='я').contains(&c)));
        assert_eq!(character, before);
    }
}

#[test]
fn build_summaries_show_only_the_discipline_bonuses_actually_enabled() {
    let catalog = Catalog::load();
    let request = swtor_core::alfe::BuildRequest::for_discipline("Darkness");
    let mut character = swtor_core::alfe::assemble(&catalog, &request).unwrap();
    let before = character.clone();
    for (russian, expected) in [
        (true, "Бонус дисциплины: +10% к точности"),
        (false, "Discipline bonus: +10% Accuracy"),
    ] {
        let text = super::build_summary(&catalog, &character, &request, false, russian, "Darkness");
        assert!(text.contains(expected), "{text}");
        assert!(
            text.contains("Fortitude")
                && text.contains("Fortune")
                && text.contains("Darkness/Kinetic Combat")
        );
        for owned in character
            .equipment
            .iter()
            .flatten()
            .chain(character.modifications.values().flatten().flatten())
        {
            let item = &catalog.items[owned.item];
            assert!(text.contains(&format!("{} ({})", item.name, item.rating)));
        }
        assert_eq!(character, before);
    }
    character.buffs.discipline_accuracy = false;
    let text = super::build_summary(&catalog, &character, &request, false, true, "Darkness");
    assert!(!text.contains("+10% к точности"));
    character.buffs.discipline_alacrity = true;
    let russian = super::build_summary(&catalog, &character, &request, false, true, "Darkness");
    let english = super::build_summary(&catalog, &character, &request, false, false, "Darkness");
    assert!(russian.contains("Бонус дисциплины: +3% к алакрити"));
    assert!(english.contains("Discipline bonus: +3% Alacrity"));
}

#[test]
fn clickable_clarification_tool_preserves_question_and_filters_options() {
    let catalog = Catalog::load();
    let question = "Which activity do you mean?";
    let mut model = Script {
        replies: vec![call(
            "1",
            "clarify",
            json!({
                "question": question,
                "options": ["Operations", "Flashpoints", "Operations", "  ", "line\nbreak", "Рейды", 7]
            }),
        )],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &chat("Help me choose gear for an activity"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(result.text, question);
    assert!(result.character.is_none());
    let report = result.reports.iter().find(|r| r.tool == "clarify").unwrap();
    assert_eq!(report.result["question"], result.text);
    assert_eq!(
        report.result["options"],
        json!(["Operations", "Flashpoints"])
    );
    assert_ne!(report.result["source"], "calculator");
}

#[test]
fn clickable_clarification_legacy_freeform_stays_available() {
    let catalog = Catalog::load();
    let question = "Which equipment slot should I check?";
    let mut model = Script {
        replies: vec![call("1", "clarify", json!({"question":question}))],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &Character::default(),
        &chat("Help me compare my equipment"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(result.text, question);
    assert_eq!(result.reports[0].result["options"], json!([]));
    let mut history = chat("Help me compare my equipment");
    history.push(ChatMessage {
        role: "assistant".into(),
        content: result.text,
    });
    history.push(ChatMessage {
        role: "user".into(),
        content: "The helmet".into(),
    });
    let mut continuation = Script {
        replies: vec![json!({"role":"assistant","content":"I will check that slot."})],
        seen: vec![],
    };
    let next = run_with_backend(
        &mut continuation,
        &catalog,
        &Character::default(),
        &history,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(next.character.is_none());
    assert!(continuation.seen[0]
        .iter()
        .any(|m| m["role"] == "user" && m["content"] == "The helmet"));
}

#[test]
fn clickable_clarification_discipline_choices_keep_original_constraints_and_side() {
    let catalog = Catalog::load();
    let config = super::ProviderConfig {
        base_url: "http://127.0.0.1:9/v1".into(),
        model: Some("offline".into()),
        timeout_ms: 100,
        ..Default::default()
    };
    for (prompt, expected) in [
        (
            "собери мерка или опера хила без аугментов",
            vec!["Mercenary", "Operative"],
        ),
        (
            "build Guardian without augments",
            vec!["Guardian", "Guardian", "Guardian"],
        ),
    ] {
        let history = chat(prompt);
        let result = super::run(
            &config,
            &catalog,
            &Character::default(),
            &history,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let report = result.reports.iter().find(|r| r.tool == "clarify").unwrap();
        assert_eq!(report.result["question"], result.text);
        assert_eq!(report.result["source"], "calculator");
        let options = report.result["options"].as_array().unwrap();
        assert_eq!(options.len(), expected.len());
        for side in &expected {
            assert!(options.iter().any(|o| o.as_str().unwrap().contains(side)));
        }
        for option in options {
            let option = option.as_str().unwrap();
            let side = *expected
                .iter()
                .find(|side| option.contains(**side))
                .expect(option);
            let mut selected = history.clone();
            selected.push(ChatMessage {
                role: "assistant".into(),
                content: result.text.clone(),
            });
            selected.push(ChatMessage {
                role: "user".into(),
                content: option.into(),
            });
            let request = super::game_tools::grounded_build(&selected).expect(option);
            assert_eq!(request.augments, swtor_core::alfe::Augments::None);
            let profile = swtor_core::alfe::resolve_discipline(&request.discipline).unwrap();
            assert_eq!(
                profile
                    .mentioned_side(&super::game_tools::request_text(&selected))
                    .unwrap()
                    .0,
                side
            );
        }
    }
}

#[test]
fn clickable_clarification_gcd_choices_are_ordinary_working_replies() {
    let catalog = Catalog::load();
    for prompt in [
        "Build Vengeance with GCD 1.2 and Fortune without augments",
        "собери венгу с ГКД 1,2 и Fortune без аугментов",
        "Build Vengeance with GCD 1.2 and Fortune without augments",
    ] {
        let history = chat(prompt);
        let mut model = Script {
            replies: vec![],
            seen: vec![],
        };
        let result = model_tool_turn(
            &mut model,
            &catalog,
            &Character::default(),
            &history,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let options = result
            .reports
            .iter()
            .find(|r| r.tool == "clarify")
            .unwrap()
            .result["options"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(options.len(), 2);
        for (index, option) in options.iter().enumerate() {
            let mut selected = history.clone();
            selected.push(ChatMessage {
                role: "assistant".into(),
                content: result.text.clone(),
            });
            selected.push(ChatMessage {
                role: "user".into(),
                content: option.as_str().unwrap().into(),
            });
            let request = super::game_tools::grounded_build(&selected).unwrap_or_else(|| {
                panic!(
                    "{prompt}; {option}; merged={}; gcd_reply={:?}",
                    super::game_tools::request_text(&selected),
                    super::game_tools::constraints::gcd_reply(
                        &super::game_tools::request_text(&history),
                        option.as_str().unwrap()
                    )
                )
            });
            assert_eq!(request.augments, swtor_core::alfe::Augments::None);
            assert_eq!(
                request.gcd,
                Some(if index == 0 {
                    swtor_core::alfe::GcdTarget::Fast
                } else {
                    swtor_core::alfe::GcdTarget::Standard
                })
            );
            assert_eq!(
                request.guild,
                Some(swtor_core::alfe::GuildBonus::Fortune)
            );
        }
        assert!(model.seen.is_empty());
    }
}

#[test]
fn clickable_clarification_catalog_ambiguity_does_not_require_a_provider() {
    let config = super::ProviderConfig {
        base_url: "https://example.invalid/v1".into(),
        model: Some("offline".into()),
        timeout_ms: 100,
        ..Default::default()
    };
    let result = super::run(
        &config,
        &Catalog::load(),
        &Character::default(),
        &chat("build Guardian without augments"),
        &AtomicBool::new(false),
        |_| {},
    )
    .expect("catalog ambiguity needs no provider");
    assert_eq!(
        result
            .reports
            .iter()
            .find(|r| r.tool == "clarify")
            .unwrap()
            .result["options"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn clickable_clarification_named_purchase_tie_preserves_quantity_for_each_visible_answer() {
    let catalog = Catalog { items: ["Advanced Blast Augment 74", "Advanced Blest Augment 74"].into_iter().map(|name| serde_json::from_value(json!({"name":name,"category":"augment","rating":300,"quality":"gold","icon":"","price":17})).unwrap()).collect() };
    let config = super::ProviderConfig {
        base_url: "http://127.0.0.1:9/v1".into(),
        model: Some("offline".into()),
        timeout_ms: 100,
        ..Default::default()
    };
    for prompt in [
        "buy two Advanced Blist Augment 74",
        "купи два Advanced Blist Augment 74",
    ] {
        let history = chat(prompt);
        let question = super::run(
            &config,
            &catalog,
            &Character::default(),
            &history,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let report = question
            .reports
            .iter()
            .find(|r| r.tool == "clarify")
            .unwrap();
        assert_eq!(report.result["question"], question.text);
        assert_eq!(
            report.result["options"],
            json!(["Advanced Blast Augment 74", "Advanced Blest Augment 74"])
        );
        for (index, option) in report.result["options"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let mut selected = history.clone();
            selected.push(ChatMessage {
                role: "assistant".into(),
                content: question.text.clone(),
            });
            selected.push(ChatMessage {
                role: "user".into(),
                content: option.as_str().unwrap().into(),
            });
            let mut model = Script {
                replies: vec![json!({"role":"assistant","content":null})],
                seen: vec![],
            };
            let result = super::named_buy::run(
                &mut model,
                &catalog,
                &Character::default(),
                &selected,
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .unwrap()
            .unwrap();
            let built = result.character.unwrap();
            assert_eq!(
                built
                    .inventory
                    .iter()
                    .flatten()
                    .filter(|i| i.item == index)
                    .count(),
                2
            );
            assert_eq!(built.balance, Character::default().balance - 34);
        }
    }
}

#[test]
fn clickable_clarification_rating_offer_buttons_authorize_only_the_exact_offer() {
    let catalog = Catalog::load();
    for prompt in [
        "Build Arsenal with item rating 344 and augment rating 300",
        "собери мерка в арсенале 344 рейтинг с аугментами 300",
    ] {
        let history = chat(prompt);
        let request = super::game_tools::grounded_build(&history).unwrap();
        let mut model = Script {
            replies: vec![],
            seen: vec![],
        };
        let offered = super::run_grounded_build(
            &mut model,
            &catalog,
            &Character::default(),
            &history,
            request,
            false,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(offered.reports[0].tool, "clarify");
        assert_eq!(offered.reports[0].result["question"], offered.text);
        assert!(offered.character.is_none());
        let options = offered.reports[0].result["options"].as_array().unwrap();
        assert_eq!(options.len(), 2);
        for (index, answer) in options.iter().enumerate() {
            let mut selected = history.clone();
            selected.push(ChatMessage {
                role: "assistant".into(),
                content: offered.text.clone(),
            });
            selected.push(ChatMessage {
                role: "user".into(),
                content: answer.as_str().unwrap().into(),
            });
            let result = super::rating_offer_reply(&catalog, &selected, &AtomicBool::new(false))
                .unwrap()
                .unwrap();
            assert_eq!(result.character.is_some(), index == 0);
            selected[1].content = if super::language::russian(&history) {
                "Какие предметы использовать?"
            } else {
                "Which items should I use?"
            }
            .into();
            assert!(
                super::rating_offer_reply(&catalog, &selected, &AtomicBool::new(false))
                    .unwrap()
                    .is_none()
            );
        }
        assert!(model.seen.is_empty());
    }
}

#[test]
fn clickable_clarification_freeworded_tool_question_keeps_scope_only_with_matching_history_fact() {
    let catalog = Catalog::load();
    let mut model = Script {
        replies: vec![call(
            "1",
            "clarify",
            json!({"question":"Рейд или соло?","options":["Для рейда","Для соло"]}),
        )],
        seen: vec![],
    };
    let mut history = chat("собери венгу без аугментов");
    let result = model_tool_turn(
        &mut model,
        &catalog,
        &Character::default(),
        &history,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(result.text, "Рейд или соло?");
    let fact = super::clarification_history_fact(&result.text, &result.reports)
        .expect("freely worded tool question needs a history marker");
    let assistant = format!("{}\n[Calculator results] {}", result.text, json!([fact]));
    history.push(ChatMessage {
        role: "assistant".into(),
        content: assistant,
    });
    history.push(ChatMessage {
        role: "user".into(),
        content: "Для рейда".into(),
    });
    assert!(super::game_tools::is_clarification(&history[1].content));
    assert!(super::game_tools::request_text(&history).contains("без аугментов"));
    assert!(super::game_tools::Scope::from_conversation(&history)
        .allowed
        .contains("assemble"));
    history[1].content = format!("Другой вопрос?\n[Calculator results] {}", json!([fact]));
    assert!(!super::game_tools::Scope::from_conversation(&history)
        .allowed
        .contains("assemble"));
    history[1].content = format!(
        "{}\n[Calculator results] {}",
        result.text,
        json!([fact,{"tool":"prepare_requested_build","result":[]}])
    );
    assert!(!super::game_tools::Scope::from_conversation(&history)
        .allowed
        .contains("assemble"));
}

#[test]
fn clickable_clarification_long_option_on_recognized_model_question_keeps_constraints() {
    let catalog = Catalog::load();
    let question = "Which activity should I prepare for?";
    let option = "For operations with my friends and a focus on fights against bosses";
    assert!(option.split_whitespace().count() > 10);
    let mut model = Script {
        replies: vec![call(
            "1",
            "clarify",
            json!({"question":question,"options":[option,"For solo play"]}),
        )],
        seen: vec![],
    };
    let mut history = chat("Build Vengeance without augments");
    let result = model_tool_turn(
        &mut model,
        &catalog,
        &Character::default(),
        &history,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let fact = super::clarification_history_fact(&result.text, &result.reports)
        .expect("ordinary model questions retain their options");
    history.push(ChatMessage {
        role: "assistant".into(),
        content: format!("{}\n[Calculator results] {}", result.text, json!([fact])),
    });
    history.push(ChatMessage {
        role: "user".into(),
        content: option.into(),
    });
    let scope = super::game_tools::Scope::from_conversation(&history);
    assert!(scope.allowed.contains("assemble"));
    assert!(super::game_tools::request_text(&history).contains("without augments"));
}

#[test]
fn clickable_clarification_offered_build_words_keep_limits_without_authorizing_new_actions() {
    let catalog = Catalog::load();
    let question = "Which activity should I prepare for?";
    for (prompt, expected) in [
        (
            "Build Vengeance without augments",
            vec!["An operations build", "Build Vengeance for operations"],
        ),
        (
            "Recommend a build for Vengeance without augments",
            vec!["An operations build"],
        ),
        ("Explain gear advice", vec!["An operations build"]),
    ] {
        let mut history = chat(prompt);
        let initial_scope = super::game_tools::Scope::from_conversation(&history);
        let mut model = Script {
            replies: vec![call(
                "1",
                "clarify",
                json!({"question":question,"options":["An operations build", "Build Vengeance for operations", "Buy two relics", "Save newName"]}),
            )],
            seen: vec![],
        };
        let result = model_tool_turn(
            &mut model,
            &catalog,
            &Character::default(),
            &history,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let options = &result
            .reports
            .iter()
            .find(|r| r.tool == "clarify")
            .unwrap()
            .result["options"];
        assert_eq!(*options, json!(expected), "{prompt}");
        let fact = super::clarification_history_fact(&result.text, &result.reports).unwrap();
        history.push(ChatMessage {
            role: "assistant".into(),
            content: format!("{}\n[Calculator results] {}", result.text, json!([fact])),
        });
        history.push(ChatMessage {
            role: "user".into(),
            content: String::new(),
        });
        for option in expected {
            history.last_mut().unwrap().content = option.into();
            let scope = super::game_tools::Scope::from_conversation(&history);
            assert_eq!(scope.allowed, initial_scope.allowed, "{prompt}: {option}");
            assert_eq!(
                scope.no_augments, initial_scope.no_augments,
                "{prompt}: {option}"
            );
        }
        history.last_mut().unwrap().content = "Cancel".into();
        assert!(super::game_tools::Scope::from_conversation(&history)
            .allowed
            .is_empty());
        history.last_mut().unwrap().content = "Build Rage".into();
        let fresh = super::game_tools::Scope::from_conversation(&history);
        assert!(fresh.allowed.contains("assemble"));
        assert!(
            !fresh.no_augments,
            "a new manual command is independent of the old order"
        );
    }
}

#[test]
fn factual_character_summary_includes_raw_expertise_when_present() {
    let mut character = Character::default();
    character.base.expertise = 260;
    for russian in [false, true] {
        let summary = super::factual_summary(&Catalog::load(), &character, russian);
        assert!(summary.contains("Expertise: 260"), "{summary}");
        assert!(!summary.contains("Expertise: 260%"));
    }
    let summary = super::factual_summary(&Catalog::load(), &Character::default(), false);
    assert!(!summary.contains("Expertise:"));
}
