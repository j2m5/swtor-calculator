use super::{call, chat, Script};
use crate::alfe::run_with_backend;
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use swtor_core::{alfe::*, Catalog, Character};

fn fixture() -> (Catalog, Character) {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Watchman");
    request.gcd = Some(GcdTarget::Standard);
    request.guild = Some(GuildBonus::None);
    request.stim = Some(Stim::None);
    request.alacrity_reserve = Some(AlacrityReserve::None);
    request.augments = Augments::Rating(300);
    let character = assemble(&catalog, &request).unwrap();
    (catalog, character)
}

fn inputs() -> Value {
    json!({"discipline":"Watchman","gcd":"1.4","alacrity_reserve":"none","locked_slots":[0],"max_purchases":0})
}

#[test]
fn advice_routes_natural_ru_en_questions_to_computed_read_only_evidence() {
    let (catalog, character) = fixture();
    for prompt in [
        "Почему у моего Watchman столько алакрити? Хочу больше крита, шлем оставь под маску. ГКД 1,4 без запаса.",
        "Could my equipped Watchman spare some haste for critical rating? Keep the helmet for my mask and 1.4s GCD, no reserve.",
    ] {
        let mut model = Script { replies: vec![
            call("a", "analyze_gear", inputs()),
            call("b", "explain_gear", json!({"view":"contributions","stat":"alacrity"})),
            json!({"role":"assistant","content":"999999 critical: fabricated model answer"}),
        ], seen: vec![] };
        let reply = run_with_backend(&mut model, &catalog, &character, &chat(prompt), &AtomicBool::new(false), |_| {}).unwrap();
        assert!(reply.character.is_none() && reply.save_name.is_none());
        let report = reply.reports.iter().find(|r| r.tool == "analyze_gear").expect(&reply.text);
        assert!(report.result.get("error").is_none(), "{}", report.result);
        assert!(report.result["offer"].is_object());
        assert!(reply.text.contains(&character.stats(&catalog).alacrity.to_string()), "{}", reply.text);
        assert!(!reply.text.contains("999999"));
        for messages in &model.seen {
            for message in messages.iter().filter(|m| m["role"] == "tool") {
                assert!(!message["content"].as_str().unwrap().contains("\"offer\""));
            }
        }
    }
}

#[test]
fn augment_discussion_distinguishes_purchase_budget_from_exact_installations() {
    let (catalog, character) = fixture();
    for (mode, count) in [("new_purchases", 2), ("exact_replacements", 2)] {
        let mut args = inputs();
        args["max_purchases"] = json!(2);
        args["target_rating"] = json!(318);
        args["quantity"] = json!({mode:count});
        let mut model = Script {
            replies: vec![
                call("a", "plan_augments", args),
                call(
                    "b",
                    "explain_gear",
                    json!({"view":"stage","option_id":"option-1","stage":1}),
                ),
                json!({"role":"assistant","content":"Done"}),
            ],
            seen: vec![],
        };
        let prompt = if mode == "new_purchases" {
            "I can afford two 318 augments for my equipped Watchman. Keep 1.4s GCD and current stim. Show me which sockets to upgrade first."
        } else {
            "Which exactly two sockets should I upgrade to 318 on my equipped Watchman? Keep 1.4s GCD and current stim."
        };
        let reply = run_with_backend(
            &mut model,
            &catalog,
            &character,
            &chat(prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let report = reply
            .reports
            .iter()
            .find(|r| r.tool == "plan_augments")
            .expect(&reply.text);
        assert!(report.result.get("error").is_none(), "{}", report.result);
        assert_eq!(report.result["facts"]["quantity"], json!({mode:count}));
        assert!(reply.character.is_none());
        assert!(report.result["facts"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .all(|o| o["purchases"].as_u64().unwrap() <= 2));
    }
}

#[test]
fn new_partial_plan_order_reply_shows_actions_but_later_why_stays_focused() {
    let (catalog, character) = fixture();
    for (prompt, ru) in [
        ("У меня хватает денег купить только четыре ауга 318 для моего Watchman. ГКД 1,4. Покажи, какие менять первыми.", true),
        ("I can afford only four 318 augments for my equipped Watchman at 1.4s GCD. Show which to change first.", false),
    ] {
        let mut model = Script { replies: vec![
            call("a", "plan_augments", json!({"discipline":"Watchman","gcd":"1.4","target_rating":318,"quantity":{"new_purchases":4}})),
            call("b", "explain_gear", json!({"view":"order","option_id":"option-1"})),
            json!({"role":"assistant","content":"Done"}),
        ], seen: vec![] };
        let reply = run_with_backend(&mut model, &catalog, &character, &chat(prompt), &AtomicBool::new(false), |_| {}).unwrap();
        let report = reply.reports.iter().find(|r| r.tool == "plan_augments").unwrap();
        let receipt: crate::alfe::advice::AdviceReceipt = serde_json::from_value(report.result["offer"].clone()).unwrap();
        let (_, option) = receipt.option("option-1").unwrap();
        assert!(option.purchases > 0 && option.purchases <= 4);
        assert!(reply.character.is_none());
        for stage in &option.stages {
            for action in &stage.actions {
                if let AdviceAction::ReplaceModule { source: AdviceSource::Buy(item), .. } = action {
                    assert!(reply.text.contains(&catalog.items[*item].name), "{}", reply.text);
                }
            }
        }
        for slot in &option.changed_slots {
            assert!(reply.text.contains(crate::alfe::summary_slot_labels(ru)[*slot]), "{}", reply.text);
        }
        for expected in ["318", &option.cost.to_string(), if ru {"Этап 1"} else {"Stage 1"}, if ru {"покупка"} else {"purchase"}, if ru {"проверены на копии"} else {"checked on a copy"}] {
            assert!(reply.text.contains(expected), "missing {expected}: {}", reply.text);
        }
        let mut context = crate::alfe::advice::AdviceContext::default();
        context.receipts.push(receipt);
        let mut later = crate::alfe::advice::Session::new(&context);
        later.execute("explain_gear", &json!({"view":"order","option_id":"option-1"}), &catalog, &character, &Default::default(), &chat(if ru {"Почему такой порядок?"} else {"Why this order?"}), &AtomicBool::new(false)).unwrap();
        let answer = later.answer.unwrap();
        assert!(!answer.contains(if ru {"Этап 1"} else {"Stage 1"}));
        assert!(answer.contains(if ru {"Сумка учтена"} else {"The bag was considered"}), "{answer}");
    }
}

#[test]
fn partial_plan_schedule_distinguishes_owned_copies_from_new_purchases() {
    let (catalog, mut character) = fixture();
    let target = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.rating == 318 && i.stats.critical == 162)
        .unwrap();
    character.buy(&catalog, target).unwrap();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    session_call(
        &mut session,
        &catalog,
        &character,
        "plan_augments",
        json!({"discipline":"Watchman","gcd":"1.4","target_rating":318,"quantity":{"new_purchases":0}}),
    );
    let answer = session.answer.unwrap();
    assert!(answer.contains(&catalog.items[target].name), "{answer}");
    assert!(answer.contains("from bag"), "{answer}");
    assert!(answer.contains("Purchases: 0, owned copies: 1"), "{answer}");
    assert!(answer.contains("Adds +32 critical"), "{answer}");
    assert!(
        answer.contains("You can stop after completing 1 replacement."),
        "{answer}"
    );
}

#[test]
fn partial_plan_rejects_model_quantity_or_rating_that_contradicts_player() {
    let (catalog, character) = fixture();
    let cases = [
        (
            "Replace exactly two 318 augments on my Watchman.",
            json!({"exact_replacements":2}),
        ),
        (
            "Замени ровно два ауга 318 на моем вочмане.",
            json!({"exact_replacements":2}),
        ),
        (
            "I can afford only four 318 augments for my Watchman.",
            json!({"new_purchases":4}),
        ),
        (
            "Могу купить только четыре ауга 318 для вочмана.",
            json!({"new_purchases":4}),
        ),
        (
            "Replace up to two 318 augments on my Watchman.",
            json!({"up_to_replacements":2}),
        ),
        (
            "Замени не больше двух аугов 318 на вочмане.",
            json!({"up_to_replacements":2}),
        ),
        (
            "Replace exactly 2 Augment 86 copies on my Watchman.",
            json!({"exact_replacements":2}),
        ),
    ];
    for (prompt, quantity) in cases {
        let count = quantity.as_object().unwrap().values().next().unwrap();
        let wrong_kind = if quantity.get("exact_replacements").is_some() {
            json!({"new_purchases":count})
        } else {
            json!({"exact_replacements":count})
        };
        for (supplied, rating, valid) in [
            (quantity.clone(), 318, true),
            (wrong_kind, 318, false),
            (json!({"new_purchases":14}), 318, false),
            (quantity.clone(), 300, false),
        ] {
            let mut session = crate::alfe::advice::Session::new(&Default::default());
            let result = session.execute("plan_augments", &json!({"discipline":"Watchman","gcd":"1.4","target_rating":rating,"quantity":supplied}), &catalog, &character, &Default::default(), &chat(prompt), &AtomicBool::new(false));
            assert_eq!(
                result.is_ok(),
                valid,
                "{prompt}: valid={valid}, error={:?}",
                result.as_ref().err()
            );
            assert_eq!(session.context.receipts.len(), usize::from(valid));
        }
    }
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    assert!(session.execute("plan_augments", &json!({"discipline":"Watchman","gcd":"1.4","target_rating":318,"quantity":{"new_purchases":2}}), &catalog, &character, &Default::default(), &chat("I could buy two or four 318 augments for my Watchman. Compare the smaller budget first."), &AtomicBool::new(false)).is_ok());
    let mut model = Script {
        replies: vec![
            call(
                "a",
                "plan_augments",
                json!({"discipline":"Watchman","gcd":"1.4","target_rating":318,"quantity":{"new_purchases":4}}),
            ),
            json!({"role":"assistant","content":"Done"}),
        ],
        seen: vec![],
    };
    let reply = run_with_backend(
        &mut model,
        &catalog,
        &character,
        &chat("Replace exactly two 318 augments on my equipped Watchman."),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let result = &reply
        .reports
        .iter()
        .find(|r| r.tool == "plan_augments")
        .unwrap()
        .result;
    assert!(result.get("error").is_some() && result.get("offer").is_none());
    assert!(reply.character.is_none());
}

#[test]
fn advice_model_facts_keep_sparse_contributions_and_only_changed_sockets() {
    let (catalog, character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    let analysis = session_call(&mut session, &catalog, &character, "analyze_gear", inputs());
    for contribution in analysis["facts"]["contributions"].as_array().unwrap() {
        for stats in [&contribution["item"], &contribution["total"]]
            .into_iter()
            .chain(
                contribution["sockets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| &s["stats"]),
            )
        {
            for (stat, value) in stats.as_object().unwrap() {
                assert!(
                    matches!(stat.as_str(), "accuracy" | "alacrity" | "critical"),
                    "{stat}"
                );
                assert_ne!(value, &json!(0));
            }
        }
    }
    let augments = session_call(
        &mut session,
        &catalog,
        &character,
        "plan_augments",
        json!({"target_rating":318,"quantity":{"new_purchases":2}}),
    );
    for option in augments["facts"]["options"].as_array().unwrap() {
        for change in option["changes"].as_array().unwrap() {
            let modules = change["modules"]
                .as_array()
                .expect("compact changed modules");
            assert!(!modules.is_empty());
            for module in modules {
                assert_ne!(module["before"], module["after"]);
            }
        }
    }
}

#[test]
fn advice_rejects_untrusted_actions_and_does_not_inherit_historical_buy_permission() {
    let (catalog, character) = fixture();
    let mut messages = chat("Buy 4 augments");
    messages.push(crate::alfe::ChatMessage {
        role: "assistant".into(),
        content: "Bought four augments.".into(),
    });
    messages.extend(chat(
        "Why does my Watchman carry this much alacrity? Keep 1.4s GCD.",
    ));
    let mut args = inputs();
    args["item"] = json!(999999);
    let mut model = Script {
        replies: vec![
            call("a", "analyze_gear", args),
            call(
                "b",
                "prepare_actions",
                json!({"actions":[{"type":"buy","item":0,"quantity":1}]}),
            ),
            json!({"role":"assistant","content":"Applied."}),
        ],
        seen: vec![],
    };
    let reply = run_with_backend(
        &mut model,
        &catalog,
        &character,
        &messages,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(reply.character.is_none());
    assert!(reply
        .reports
        .iter()
        .all(|r| r.result.get("error").is_some()));
}

fn session_call(
    session: &mut crate::alfe::advice::Session,
    catalog: &Catalog,
    character: &Character,
    name: &str,
    args: Value,
) -> Value {
    session
        .execute(
            name,
            &args,
            catalog,
            character,
            &crate::alfe::BuildContext::default(),
            &chat("Compare my Watchman gear at 1.4s GCD, keeping current buffs."),
            &AtomicBool::new(false),
        )
        .unwrap()
}

#[test]
fn advice_budget_followup_preserves_hypothetical_buffs_until_fresh() {
    let (catalog, character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    for (args, prompt, guild, stim) in [
        (
            inputs(),
            "Compare my equipped Watchman gear.",
            GuildBonus::None,
            Stim::None,
        ),
        (
            json!({"guild":"alacrity","stim":"proficient"}),
            "What if I use Zeal and a yellow stim?",
            GuildBonus::Alacrity,
            Stim::Proficient,
        ),
        (
            json!({"max_stat_changes":1}),
            "What if we allow one conversion?",
            GuildBonus::Alacrity,
            Stim::Proficient,
        ),
        (
            json!({"fresh":true,"discipline":"Watchman","gcd":"1.4","max_purchases":0}),
            "Start over from my equipped gear.",
            GuildBonus::None,
            Stim::None,
        ),
    ] {
        session
            .execute(
                "analyze_gear",
                &args,
                &catalog,
                &character,
                &Default::default(),
                &chat(prompt),
                &AtomicBool::new(false),
            )
            .unwrap();
        let receipt = session.context.receipts.last().unwrap();
        assert_eq!(receipt.order().request.guild, Some(guild), "{prompt}");
        assert_eq!(receipt.order().request.stim, Some(stim), "{prompt}");
        assert_eq!(receipt.baseline, character);
    }
}

#[test]
fn advice_rejects_model_guild_conflicting_with_explicit_player_choice() {
    let (catalog, character) = fixture();
    for prompt in [
        "Compare my Watchman gear without guild bonus.",
        "Посмотри мой вочман без гильдбафа.",
    ] {
        let mut session = crate::alfe::advice::Session::new(&Default::default());
        let mut args = inputs();
        args["guild"] = json!("alacrity");
        let error = session
            .execute(
                "analyze_gear",
                &args,
                &catalog,
                &character,
                &Default::default(),
                &chat(prompt),
                &AtomicBool::new(false),
            )
            .unwrap_err();
        assert!(error.contains("Guild"), "{error}");
        assert!(session.context.receipts.is_empty());
    }
}

#[test]
fn advice_fresh_after_manual_change_uses_current_and_budget_followup_replaces_zero() {
    let (catalog, mut character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    session_call(&mut session, &catalog, &character, "analyze_gear", inputs());
    let upgraded = session_call(
        &mut session,
        &catalog,
        &character,
        "plan_augments",
        json!({"target_rating":318,"quantity":{"new_purchases":2}}),
    );
    assert!(
        upgraded["facts"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["purchases"] == 2),
        "{upgraded}"
    );
    character.balance -= 1;
    let fresh = session_call(
        &mut session,
        &catalog,
        &character,
        "analyze_gear",
        json!({"fresh":true,"discipline":"Watchman","gcd":"1.4","max_purchases":0}),
    );
    assert_eq!(
        fresh["offer"]["baseline"]["balance"],
        json!(character.balance)
    );
}

#[test]
fn advice_default_basis_returns_to_original_after_explicit_rebase() {
    let (catalog, character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    session_call(
        &mut session,
        &catalog,
        &character,
        "plan_augments",
        json!({"discipline":"Watchman","gcd":"1.4","target_rating":318,"quantity":{"exact_replacements":2}}),
    );
    let rebased = session_call(
        &mut session,
        &catalog,
        &character,
        "analyze_gear",
        json!({"base_option_id":"option-1","max_purchases":0}),
    );
    assert_ne!(
        rebased["offer"]["baseline"],
        serde_json::to_value(&character).unwrap()
    );
    let alternative = session
        .execute(
            "analyze_gear",
            &json!({"max_stat_changes":1}),
            &catalog,
            &character,
            &Default::default(),
            &chat("What if we allow one conversion?"),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(
        alternative["offer"]["baseline"],
        serde_json::to_value(&character).unwrap()
    );
}

#[test]
fn advice_order_checks_alternative_actions_and_stage_reports_marginal_gain() {
    let (catalog, character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    let report = session_call(
        &mut session,
        &catalog,
        &character,
        "plan_augments",
        json!({"discipline":"Watchman","gcd":"1.4","target_rating":318,"quantity":{"exact_replacements":2}}),
    );
    let stages = report["facts"]["options"][0]["stages"].as_array().unwrap();
    assert!(!stages.is_empty());
    let order = session_call(
        &mut session,
        &catalog,
        &character,
        "explain_gear",
        json!({"view":"order","option_id":"option-1"}),
    );
    assert!(
        order["text"].as_str().unwrap().contains("checked"),
        "{order}"
    );
    assert!(!order["text"]
        .as_str()
        .unwrap()
        .contains("has not been verified"));
    if stages.len() > 1 {
        let stage = session_call(
            &mut session,
            &catalog,
            &character,
            "explain_gear",
            json!({"view":"stage","option_id":"option-1","stage":2}),
        );
        assert!(stage["text"].as_str().unwrap().contains(&format!(
            "{:+}",
            stages[1]["marginal_critical"].as_i64().unwrap()
        )));
    }
}

#[test]
fn live_snapshot_shortcut_does_not_consume_analytical_gear_questions() {
    for prompt in [
        "Why is my Watchman alacrity so high?",
        "Почему у моего Watchman столько алакрити? Хочу больше крита",
        "My current Watchman has more alacrity than I want. Where does it come from, and could my bag give me more crit? Keep 1.4s GCD, no reserve, no guild buff or stim, balanced priority, and keep accuracy off the raid-mask slot.",
        "Show my current alacrity and explain where it comes from.",
        "What is my current accuracy compared with the other option?",
        "How much critical could my current gear gain?",
        "My current critical rating seems low. Can my bag help?",
    ] {
        assert!(!crate::alfe::snapshot_question(&chat(prompt)), "{prompt}");
    }
    for prompt in [
        "Покажи характеристики персонажа",
        "Show my current stats",
        "What is my current accuracy? Read only, do not change anything.",
        "How much alacrity do I have right now?",
        "Какая у меня сейчас точность?",
        "Сколько у меня крита?",
    ] {
        assert!(crate::alfe::snapshot_question(&chat(prompt)), "{prompt}");
    }
}

#[test]
fn equipped_discussion_menu_uses_existing_proof_but_allows_changed_conditions() {
    let (catalog, character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    session_call(
        &mut session,
        &catalog,
        &character,
        "plan_augments",
        json!({"discipline":"Watchman","gcd":"1.4","target_rating":318,"quantity":{"new_purchases":2}}),
    );
    let mut context = crate::alfe::BuildContext::default();
    context.advice = session.context;
    struct Menu {
        explain_only: bool,
        calls: usize,
    }
    impl crate::alfe::ModelBackend for Menu {
        fn next(&mut self, _: &[Value], tools: &[Value], _: &AtomicBool) -> Result<Value, String> {
            self.calls += 1;
            let names: Vec<_> = tools
                .iter()
                .filter_map(|s| s["function"]["name"].as_str())
                .collect();
            assert!(!names.contains(&"read_character") && !names.contains(&"read_disciplines"));
            assert!(names.contains(&"explain_gear") && names.contains(&"clarify"));
            assert_eq!(names.contains(&"analyze_gear"), !self.explain_only);
            if self.explain_only {
                assert_eq!(names.len(), 2);
            }
            Ok(if self.calls == 1 {
                call(
                    "proof",
                    "explain_gear",
                    json!({"view":"option","option_id":"option-1"}),
                )
            } else {
                json!({"role":"assistant","content":"Done"})
            })
        }
    }
    for (prompt, explain_only) in [
        (
            "А почему именно эти слоты? То, что в сумке, тоже учтено?",
            true,
        ),
        (
            "Why these slots? Did you consider what I already own?",
            true,
        ),
        ("What if I allow one paid conversion?", false),
        (
            "Why not compare it again if I allow one paid conversion?",
            false,
        ),
    ] {
        let reply = crate::alfe::run_with_backend_context(
            &mut Menu {
                explain_only,
                calls: 0,
            },
            &catalog,
            &character,
            &chat(prompt),
            &context,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(
            reply.reports.iter().all(|r| r.tool == "explain_gear"),
            "{}",
            reply.text
        );
    }
}

#[test]
fn current_stat_questions_can_measure_after_partial_plans_and_manual_gear_changes() {
    let (catalog, original) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    session_call(
        &mut session,
        &catalog,
        &original,
        "plan_augments",
        json!({"discipline":"Watchman","gcd":"1.4","target_rating":318,"quantity":{"new_purchases":2}}),
    );
    let mut context = crate::alfe::BuildContext::default();
    context.advice = session.context;
    let saved_id = context.advice.receipts[0].analysis_id.clone();
    struct Measure {
        next: usize,
        historical: bool,
        saved_id: String,
    }
    impl crate::alfe::ModelBackend for Measure {
        fn next(&mut self, _: &[Value], tools: &[Value], _: &AtomicBool) -> Result<Value, String> {
            let can_analyze = tools
                .iter()
                .any(|t| t["function"]["name"] == "analyze_gear");
            assert_eq!(can_analyze, !self.historical);
            self.next += 1;
            Ok(match (self.next, self.historical) {
                (1, false) => call(
                    "measure",
                    "analyze_gear",
                    json!({"fresh":true,"discipline":"Watchman","gcd":"1.4","max_purchases":0}),
                ),
                (2, false) => call(
                    "sources",
                    "explain_gear",
                    json!({"view":"contributions","stat":"alacrity"}),
                ),
                (1, true) => call(
                    "old",
                    "explain_gear",
                    json!({"analysis_id":self.saved_id,"view":"order","option_id":"option-1"}),
                ),
                _ => json!({"role":"assistant","content":"Done"}),
            })
        }
    }
    for changed in [false, true] {
        let mut current = original.clone();
        if changed {
            let item = catalog
                .items
                .iter()
                .position(|i| i.category == "helmet" && i.stats.alacrity > 0 && !i.is_archived())
                .unwrap();
            let bag = current.buy(&catalog, item).unwrap();
            current.unequip(&catalog, 0).unwrap();
            current.equip(&catalog, bag).unwrap();
            assert_ne!(
                current.stats(&catalog).alacrity,
                original.stats(&catalog).alacrity
            );
        }
        for prompt in [
            "Почему у меня столько алакрити?",
            "Why is my current alacrity so high?",
        ] {
            let reply = crate::alfe::run_with_backend_context(
                &mut Measure {
                    next: 0,
                    historical: false,
                    saved_id: saved_id.clone(),
                },
                &catalog,
                &current,
                &chat(prompt),
                &context,
                &AtomicBool::new(false),
                |_| {},
            )
            .unwrap();
            assert!(reply.character.is_none());
            let report = reply
                .reports
                .iter()
                .find(|r| r.tool == "analyze_gear")
                .unwrap();
            assert_eq!(
                report.result["offer"]["baseline"],
                serde_json::to_value(&current).unwrap()
            );
            assert!(
                reply
                    .reports
                    .iter()
                    .all(|r| r.result.get("error").is_none()),
                "{}",
                reply.text
            );
            assert!(
                reply
                    .text
                    .contains(&current.stats(&catalog).alacrity.to_string()),
                "{}",
                reply.text
            );
        }
        if changed {
            for prompt in [
                "Почему такой порядок в предыдущем варианте?",
                "Why that order in the previous option?",
            ] {
                let reply = crate::alfe::run_with_backend_context(
                    &mut Measure {
                        next: 0,
                        historical: true,
                        saved_id: saved_id.clone(),
                    },
                    &catalog,
                    &current,
                    &chat(prompt),
                    &context,
                    &AtomicBool::new(false),
                    |_| {},
                )
                .unwrap();
                assert!(reply.character.is_none());
                assert_eq!(reply.reports.len(), 1);
                assert_eq!(reply.reports[0].result["analysis_id"], saved_id);
                assert!(
                    reply.text.contains("historical") || reply.text.contains("сохранённый"),
                    "{}",
                    reply.text
                );
            }
        }
    }
}

#[test]
fn advice_resolves_known_prompt_goals_without_making_user_repeat_them() {
    let (catalog, character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    let result=session.execute("analyze_gear",&json!({"max_purchases":0}),&catalog,&character,&Default::default(),
        &chat("Посмотри мой вочман: откуда столько алакрити? ГКД 1,4, без запаса, без гильдбафа и стима. Шлем оставь под маску."),&AtomicBool::new(false)).unwrap();
    assert_eq!(result["facts"]["discipline"], "Annihilation/Watchman");
    assert_eq!(result["offer"]["request"]["gear"]["request"]["gcd"], "1.4");
    assert!(result["offer"]["request"]["gear"]["locked_slots"]
        .as_array()
        .unwrap()
        .contains(&json!(0)));
}

#[test]
fn advice_preserves_locks_and_rejects_mismatched_player_goals() {
    let (catalog, character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    session_call(&mut session, &catalog, &character, "analyze_gear", inputs());
    let next = session_call(
        &mut session,
        &catalog,
        &character,
        "analyze_gear",
        json!({"locked_slots":[10,11]}),
    );
    assert_eq!(
        next["offer"]["request"]["gear"]["locked_slots"],
        json!([0, 10, 11])
    );
    assert!(session
        .execute(
            "analyze_gear",
            &json!({"discipline":"Vengeance"}),
            &catalog,
            &character,
            &Default::default(),
            &chat("Why does my Watchman have excess alacrity? Keep 1.4s GCD."),
            &AtomicBool::new(false)
        )
        .is_err());
}

#[test]
fn arbitrary_followup_uses_named_historical_facts_without_reanalysis_or_mutation() {
    let (catalog, character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    session_call(
        &mut session,
        &catalog,
        &character,
        "plan_augments",
        json!({"discipline":"Watchman","gcd":"1.4","target_rating":318,"quantity":{"exact_replacements":2}}),
    );
    let mut context = crate::alfe::BuildContext::default();
    context.advice = session.context;
    let mut model = Script {
        replies: vec![
            call(
                "a",
                "explain_gear",
                json!({"view":"stage","option_id":"option-1","stage":2}),
            ),
            json!({"role":"assistant","content":"Unverified +100000 critical"}),
        ],
        seen: vec![],
    };
    let result = crate::alfe::run_with_backend_context(
        &mut model,
        &catalog,
        &character,
        &chat("And what does that next step buy me, compared with stopping there?"),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(result.character.is_none());
    assert!(result.text.contains("+32"), "{}", result.text);
    assert!(!result.text.contains("100000"));
    assert!(result.reports.iter().all(|r| r.tool == "explain_gear"));
}

#[test]
fn advice_compound_answer_keeps_both_selected_explanations() {
    let (catalog, character) = fixture();
    let mut model = Script {
        replies: vec![
            call("a", "analyze_gear", inputs()),
            call(
                "b",
                "explain_gear",
                json!({"view":"contributions","stat":"alacrity","slots":[3]}),
            ),
            call(
                "c",
                "explain_gear",
                json!({"view":"option","option_id":"option-1"}),
            ),
            json!({"role":"assistant","content":"Unverified"}),
        ],
        seen: vec![],
    };
    let reply=run_with_backend(&mut model,&catalog,&character,&chat("Where does my Watchman alacrity come from, and could my bag raise crit? Keep 1.4s GCD."),&AtomicBool::new(false),|_|{}).unwrap();
    assert!(reply.text.contains("Gloves:"), "{}", reply.text);
    assert!(reply.text.contains("Option 1"), "{}", reply.text);
}

#[test]
fn equipped_discussion_preserves_final_clarification_question_without_unverified_leadin() {
    let (catalog, character) = fixture();
    let mut model = Script {
        replies: vec![call(
            "a",
            "clarify",
            json!({"question":"Your gear has 999999 critical. Which GCD should I preserve?","options":["1.4s GCD","1.3s GCD"]}),
        )],
        seen: vec![],
    };
    let reply = run_with_backend(
        &mut model,
        &catalog,
        &character,
        &chat("Why does my Watchman have excess alacrity?"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(reply.text, "Which GCD should I preserve?");
    assert!(!reply.text.contains("999999"));
}

#[test]
fn advice_cannot_expand_paid_conversions_without_a_new_player_condition() {
    let (catalog, character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    let result = session.execute(
        "analyze_gear",
        &json!({"discipline":"Watchman","gcd":"1.4","max_stat_changes":14}),
        &catalog,
        &character,
        &Default::default(),
        &chat("Посмотри мой вочман, ГКД 1,4. Сначала посмотри, что есть в сумке."),
        &AtomicBool::new(false),
    );
    assert!(result.is_err());
    let result = session
        .execute(
            "analyze_gear",
            &json!({"discipline":"Watchman","gcd":"1.4","max_stat_changes":1,"max_purchases":0}),
            &catalog,
            &character,
            &Default::default(),
            &chat("What if my Watchman could use one paid conversion, keeping 1.4s GCD?"),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(
        result["offer"]["request"]["gear"]["limits"]["max_stat_changes"],
        1
    );
    assert_eq!(result["facts"]["assumptions"]["dps_priority"], "accuracy");
    assert!(session
        .execute(
            "analyze_gear",
            &json!({"max_stat_changes":14}),
            &catalog,
            &character,
            &Default::default(),
            &chat("What if we allow one paid conversion?"),
            &AtomicBool::new(false)
        )
        .is_err());
}

#[test]
fn advice_comparison_uses_selected_analyses_and_their_common_original_basis() {
    let (catalog, character) = fixture();
    let mut session = crate::alfe::advice::Session::new(&Default::default());
    session_call(
        &mut session,
        &catalog,
        &character,
        "plan_augments",
        json!({"discipline":"Watchman","gcd":"1.4","target_rating":318,"quantity":{"exact_replacements":2}}),
    );
    session_call(
        &mut session,
        &catalog,
        &character,
        "plan_augments",
        json!({"target_rating":318,"quantity":{"exact_replacements":4}}),
    );
    let comparison = session_call(
        &mut session,
        &catalog,
        &character,
        "explain_gear",
        json!({"view":"comparison","analysis_id":"analysis-2","option_id":"option-1","other_analysis_id":"analysis-1","other_option_id":"option-1"}),
    );
    assert!(
        comparison["text"]
            .as_str()
            .unwrap()
            .contains("critical +32, alacrity +32"),
        "{}",
        comparison["text"]
    );
    assert_eq!(session.context.receipts[0].baseline, character);
    assert_eq!(session.context.receipts[1].baseline, character);
}

#[test]
fn equipped_discussion_keeps_specific_owned_copy_simulation_and_verified_deltas() {
    let (catalog, mut character) = fixture();
    let (slot, parent) = character
        .equipment
        .iter()
        .enumerate()
        .find_map(|(slot, owned)| {
            let parent = (*owned)?;
            character
                .modifications
                .get(&parent.id)?
                .iter()
                .flatten()
                .any(|m| {
                    catalog.items[m.item].category == "augment"
                        && catalog.items[m.item].stats.critical == 130
                })
                .then_some((slot, parent))
        })
        .unwrap();
    let socket = catalog.items[parent.item]
        .components
        .iter()
        .position(|c| c == "augment")
        .unwrap();
    let target = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.rating == 318 && i.stats.critical == 162)
        .unwrap();
    let bag = character.buy(&catalog, target).unwrap();
    let augment = character.inventory[bag].unwrap();
    struct Specific {
        next: usize,
        actions: Value,
    }
    impl crate::alfe::ModelBackend for Specific {
        fn next(&mut self, _: &[Value], tools: &[Value], _: &AtomicBool) -> Result<Value, String> {
            self.next += 1;
            if self.next == 1 {
                let schema = tools.iter().find(|t| t["function"]["name"] == "simulate");
                if let Some(schema) = schema {
                    assert!(!schema.to_string().contains("\"const\":\"assemble\""));
                    return Ok(call("s", "simulate", json!({"actions":self.actions})));
                }
            }
            Ok(json!({"role":"assistant","content":"Unverified 999999 critical"}))
        }
    }
    let mut model = Specific {
        next: 0,
        actions: json!([
            {"type":"extract","parent_id":parent.id,"socket":socket},
            {"type":"install","parent_id":parent.id,"modification_id":augment.id}
        ]),
    };
    let prompt=format!("What if I install my owned augment {} into my {} {}? Just compare, leave everything equipped as it is.",augment.id,crate::alfe::summary_slot_labels(false)[slot],parent.id);
    let result = run_with_backend(
        &mut model,
        &catalog,
        &character,
        &chat(&prompt),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(result.character.is_none());
    assert!(
        result
            .reports
            .iter()
            .any(|r| r.tool == "simulate" && r.result["simulation"] == true),
        "{}",
        result.text
    );
    assert!(result.text.contains("+32"), "{}", result.text);
    assert!(!result.text.contains("999999"));
}
