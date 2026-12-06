use super::{call, chat, run_with_backend, Catalog, Character, ChatMessage, Script};
use crate::alfe::{run, ProviderConfig};
use serde_json::json;
use std::sync::atomic::AtomicBool;

fn offline() -> ProviderConfig {
    ProviderConfig {
        base_url: "http://127.0.0.1:9/v1".into(),
        model: Some("offline".into()),
        timeout_ms: 100,
        ..Default::default()
    }
}

#[test]
fn unrelated_questions_return_a_scope_reminder_even_when_offline() {
    for (prompt, russian) in [
        ("Какая столица Австралии?", true),
        ("Сколько минут в двух часах?", true),
        ("Who built the Jedi Temple in SWTOR?", false),
        ("Как сварить гречку?", true),
    ] {
        let mut history = chat("собери билд на мерка или опера хила без аугментов");
        history.push(ChatMessage {
            role: "assistant".into(),
            content: "Какую дисциплину использовать для билда — Operative (Medicine) или Mercenary (Bodyguard)?".into(),
        });
        history.extend(chat(prompt));
        let mut events = Vec::new();
        let catalog = Catalog::load();
        let result = run(
            &offline(),
            &catalog,
            &Character::default(),
            &history,
            &AtomicBool::new(false),
            |event| events.push(event.label()),
        )
        .unwrap();
        assert!(result.text.contains("SWTOR"), "{prompt}: {}", result.text);
        assert!(crate::alfe::language::matches(
            &result.text,
            russian,
            &catalog
        ));
        assert!(
            events.is_empty() && result.reports.is_empty(),
            "{prompt}: {events:?}"
        );
        assert!(result.character.is_none() && result.save_name.is_none() && !result.ask_save_name);
    }
}

#[test]
fn capability_questions_describe_real_actions_without_resuming_a_pending_build() {
    let catalog = Catalog::load();
    for (prompt, russian) in [
        ("с чем ты сможешь помочь?", true),
        (
            "Привет, Alfe! Подскажи, пожалуйста, чем ты можешь мне помочь?",
            true,
        ),
        ("А что ты вообще умеешь делать в этом калькуляторе?", true),
        ("Расскажи о своих возможностях", true),
        ("Какие у тебя функции?", true),
        ("А на что ты способен?", true),
        ("Чем ты можешь быть полезен?", true),
        ("Что умеет этот помощник?", true),
        ("Что я могу у тебя спросить?", true),
        ("С какими задачами ты помогаешь?", true),
        ("Что умеет Alfe?", true),
        ("What can you help me with?", false),
        ("Hey Alfe, what else can you do for me?", false),
        ("How could you help me in SWTOR?", false),
        ("What are your capabilities?", false),
        ("What tools do you have?", false),
        ("What can Alfe do in this calculator?", false),
        ("What kinds of questions can I ask you?", false),
    ] {
        let mut history = chat("Собери билд на джагу");
        history.push(ChatMessage {
            role: "assistant".into(),
            content: "Какую дисциплину использовать для билда?".into(),
        });
        history.extend(chat(prompt));
        let mut events = Vec::new();
        let reply = run(
            &offline(),
            &catalog,
            &Character::default(),
            &history,
            &AtomicBool::new(false),
            |event| events.push(event.label()),
        )
        .unwrap();
        let text = reply.text.to_lowercase();
        let capabilities = if russian {
            ["swtor", "билд", "аугмент", "сравн", "сохран"]
        } else {
            ["swtor", "build", "augment", "compar", "save"]
        };
        assert!(
            capabilities.iter().all(|word| text.contains(word)),
            "{prompt}: {}",
            reply.text
        );
        assert!(
            text.contains("dps") && (text.contains("симуляц") || text.contains("simulat")),
            "{prompt}: {}",
            reply.text
        );
        assert!(
            !text.contains("не смогу") && !text.contains("can't help"),
            "{prompt}: {}",
            reply.text
        );
        assert!(
            crate::alfe::language::matches(&reply.text, russian, &catalog),
            "{prompt}: {}",
            reply.text
        );
        assert!(events.is_empty() && reply.reports.is_empty(), "{prompt}");
        assert!(
            reply.character.is_none() && reply.save_name.is_none() && !reply.ask_save_name,
            "{prompt}"
        );
    }
}

#[test]
fn mixed_augment_and_dps_keeps_catalog_values_but_never_invents_combat_output() {
    let catalog = Catalog::load();
    for prompt in [
        "Что даст Advanced Accuracy Augment 74 по статам и сколько прибавит DPS?",
        "What stats does Advanced Accuracy Augment 74 give and how much DPS will it add?",
    ] {
        let mut model = Script {
            replies: vec![json!({"role":"assistant","content":"Guaranteed DPS gain: 32767."})],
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
            result.text.contains("108") && result.text.contains("144"),
            "{prompt}: {}",
            result.text
        );
        assert!(
            result.text.to_uppercase().contains("DPS")
                || result.text.to_lowercase().contains("урон"),
            "{prompt}: {}",
            result.text
        );
        assert!(!result.text.contains("32767") && result.character.is_none());
    }
}

#[test]
fn mixed_build_and_combat_question_keeps_the_requested_action_or_preview() {
    let catalog = Catalog::load();
    for (order, tool, apply) in [
        (
            "Build Vengeance with Zeal and GCD 1.4",
            "prepare_requested_build",
            true,
        ),
        (
            "Recommend a Vengeance build with Zeal and GCD 1.4",
            "simulate_requested_build",
            false,
        ),
    ] {
        let mut model = Script {
            replies: Vec::new(),
            seen: Vec::new(),
        };
        let question = run_with_backend(
            &mut model,
            &catalog,
            &Character::default(),
            &chat(&format!("{order} and how much DPS will it do?")),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(question.character.is_none());
        assert!(question
            .reports
            .iter()
            .any(|r| r.tool == "clarify" && r.result["question"] == question.text));
        assert!(
            question.text.contains("DPS") && question.text.contains("combat"),
            "{}",
            question.text
        );
        assert!(model.seen.is_empty());
        model.replies.push(call("gear", tool, json!({
            "discipline":"Vengeance/Vigilance","guild":"alacrity","gcd":"1.4",
            "augments":{"rating":318},"stim":"versatile","entity_helmet":true,"dps_priority":"balanced","alacrity_reserve":"none"
        })));
        let prompt = format!(
            "{order}, 318 augments, red stim, no reserve, balance, raid mask swap and how much DPS will it do?"
        );
        let answer = run_with_backend(
            &mut model,
            &catalog,
            &Character::default(),
            &chat(&prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(
            answer
                .reports
                .iter()
                .any(|r| r.tool == tool && r.result["error"].is_null()),
            "{order}: {}",
            answer.text
        );
        assert_eq!(answer.character.is_some(), apply, "{order}");
        assert!(
            answer.text.contains("DPS") && answer.text.contains("combat"),
            "{}",
            answer.text
        );
    }
}

#[test]
fn an_unrelated_successful_tool_call_cannot_substantiate_a_made_up_gear_fact() {
    let mut model = Script {
        replies: vec![
            call("snap", "read_character", json!({})),
            json!({"role":"assistant","content":"Your alacrity grants a secret 32767 damage bonus."}),
        ],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &Catalog::load(),
        &Character::default(),
        &chat("Does the secret bonus on my alacrity gear stack?"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(!result.text.contains("32767"), "{}", result.text);
    assert!(result.character.is_none() && result.save_name.is_none());
}

#[test]
fn a_gear_clarification_offers_only_relevant_topics() {
    let catalog = Catalog::load();
    for (question, options) in [
        (
            "Which part of your gear should I check?",
            vec!["Equipment stats", "Tell me the SWTOR story"],
        ),
        ("How do I cook buckwheat?", vec!["Tell me the SWTOR story"]),
        (
            "Your equipment already grants 32767 mastery. Which slot should I check?",
            vec!["Equipment stats"],
        ),
        ("Your equipment already grants 32767 mastery.", vec![]),
    ] {
        let mut model = Script {
            replies: vec![call(
                "q",
                "clarify",
                json!({"question":question,"options":options}),
            )],
            seen: vec![],
        };
        let reply = run_with_backend(
            &mut model,
            &catalog,
            &Character::default(),
            &chat("Help me choose gear"),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(
            !reply.text.contains("buckwheat")
                && !reply.text.contains("32767")
                && reply.character.is_none(),
            "{}",
            reply.text
        );
        let choices: Vec<_> = reply
            .reports
            .iter()
            .filter(|r| r.tool == "clarify")
            .flat_map(|r| r.result["options"].as_array().into_iter().flatten())
            .collect();
        assert!(!choices
            .iter()
            .any(|option| **option == "Tell me the SWTOR story"));
        if question.contains("gear") {
            assert!(choices.iter().any(|option| **option == "Equipment stats"));
        }
    }
}
