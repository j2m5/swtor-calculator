use super::{call, chat, Script};
use crate::alfe::{self, advice, BuildContext, ProviderConfig, ToolReport};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use swtor_core::{alfe::*, saves::BuildStore, Catalog, Character};

fn fixture() -> (Catalog, Character, Vec<ToolReport>) {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Watchman");
    request.gcd = Some(GcdTarget::Standard);
    request.guild = Some(GuildBonus::None);
    request.stim = Some(Stim::None);
    request.alacrity_reserve = Some(AlacrityReserve::None);
    request.augments = Augments::Rating(300);
    let character = assemble(&catalog, &request).unwrap();
    let mut session = advice::Session::new(&Default::default());
    let args = json!({"discipline":"Watchman","gcd":"1.4","alacrity_reserve":"none","target_rating":318,"quantity":{"exact_replacements":4},"max_purchases":4,"locked_slots":[0]});
    let result = session
        .execute(
            "plan_augments",
            &args,
            &catalog,
            &character,
            &BuildContext::default(),
            &chat("Show exactly four 318 upgrades for my Watchman, 1.4s GCD, no reserve."),
            &AtomicBool::new(false),
        )
        .unwrap();
    (
        catalog,
        character,
        vec![ToolReport {
            tool: "plan_augments".into(),
            arguments: args,
            result,
        }],
    )
}
fn config() -> ProviderConfig {
    ProviderConfig {
        base_url: "http://127.0.0.1:1/v1".into(),
        model: Some("unused".into()),
        timeout_ms: 100,
        ..Default::default()
    }
}

#[test]
fn sqlite_reopen_why_then_apply_prefix_uses_the_same_calculated_option() {
    let (catalog, character, reports) = fixture();
    let path = std::env::temp_dir().join(format!(
        "swtor-advice-history-{}-{}.sqlite3",
        std::process::id(),
        fastrand::u64(..)
    ));
    let store = BuildStore::open(&path).unwrap();
    let first = store
        .begin_turn(None, "Show my four augment upgrades")
        .unwrap();
    store
        .finish_turn(
            &first,
            "Calculated upgrades",
            &serde_json::to_string(&reports).unwrap(),
            None,
        )
        .unwrap();
    drop(store);
    let store = BuildStore::open(&path).unwrap();
    let why = store
        .begin_turn(Some(&first.chat_id), "Why these slots?")
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &why.id);
    assert_eq!(
        context.advice.receipts.len(),
        1,
        "The persisted calculator result must survive restart"
    );
    let id = context.advice.receipts[0].analysis_id.clone();
    let option = context.advice.receipts[0].options()[0];
    let expected = replay_stages(&catalog, &character, option, 2).unwrap();
    let mut model = Script {
        replies: vec![
            call(
                "why",
                "explain_gear",
                json!({"analysis_id":id,"option_id":"option-1","view":"option"}),
            ),
            json!({"role":"assistant","content":"ignored"}),
        ],
        seen: vec![],
    };
    let reply = alfe::run_with_backend_context(
        &mut model,
        &catalog,
        &character,
        &chat("Why these slots?"),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(reply.character.is_none());
    store
        .finish_turn(
            &why,
            &reply.text,
            &serde_json::to_string(&reply.reports).unwrap(),
            None,
        )
        .unwrap();
    let apply = store
        .begin_turn(Some(&first.chat_id), "Apply the first two replacements")
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &apply.id);
    let reply = alfe::run_with_context(
        &config(),
        &catalog,
        &character,
        &chat("Apply the first two replacements"),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(reply.character.as_ref(), Some(&expected), "{}", reply.text);
    assert!(reply.save_name.is_none());
    let empty = store.begin_turn(None, "Apply the second option").unwrap();
    let context = BuildContext::restore(&store.turns(&empty.chat_id).unwrap(), &empty.id);
    let reply = alfe::run_with_context(
        &config(),
        &catalog,
        &character,
        &chat("Apply the second option"),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(reply.character.is_none());
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn supported_history_is_chat_local_and_recoverable_tool_errors_do_not_hide_offers() {
    let (_, _, reports) = fixture();
    let store = BuildStore::open(":memory:").unwrap();
    let first = store.begin_turn(None, "Show alternatives").unwrap();
    let mut second = reports[0].clone();
    second.result["offer"]["analysis_id"] = json!("analysis-2");
    second.result["offer"]["origin"] =
        json!({"option":{"analysis_id":"analysis-1","option_id":"option-1"}});
    let mut unknown = reports[0].clone();
    unknown.result["offer"]["version"] = json!(999);
    let mixed = vec![
        ToolReport {
            tool: "analyze_gear".into(),
            arguments: json!({}),
            result: json!({"error":"recoverable"}),
        },
        reports[0].clone(),
        second,
        unknown,
    ];
    store
        .finish_turn(
            &first,
            "Two alternatives",
            &serde_json::to_string(&mixed).unwrap(),
            None,
        )
        .unwrap();
    let next = store
        .begin_turn(Some(&first.chat_id), "Why the second?")
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &next.id);
    assert_eq!(context.advice.receipts.len(), 2);
    assert_ne!(
        context.advice.receipts[0].analysis_id,
        context.advice.receipts[1].analysis_id
    );
    match &context.advice.receipts[1].origin {
        advice::AdviceOrigin::Option { analysis_id, .. } => {
            assert_eq!(analysis_id, &context.advice.receipts[0].analysis_id)
        }
        _ => panic!("lost origin"),
    };
    store.fail_turn(&next, "cancelled").unwrap();
    let unrelated = store.begin_turn(None, "Why the second?").unwrap();
    assert!(
        BuildContext::restore(&store.turns(&unrelated.chat_id).unwrap(), &unrelated.id)
            .advice
            .receipts
            .is_empty()
    );
}

#[test]
fn unsupported_apply_counts_never_silently_apply_the_whole_option() {
    let (catalog, character, reports) = fixture();
    let store = BuildStore::open(":memory:").unwrap();
    let first = store.begin_turn(None, "Show upgrades").unwrap();
    store
        .finish_turn(
            &first,
            "Upgrades",
            &serde_json::to_string(&reports).unwrap(),
            None,
        )
        .unwrap();
    for prompt in [
        "примени половину",
        "apply just the last two",
        "примени только вторую замену",
        "примени первые две",
        "Apply the first 0 replacements",
        "Apply the first 99 replacements",
        "Apply the first two replacements without buying",
        "Apply option 1, stage 2",
        "Apply option 1, the first two",
        "Apply option 1 with one purchase",
    ] {
        let next = store.begin_turn(Some(&first.chat_id), prompt).unwrap();
        let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &next.id);
        let reply = alfe::run_with_context(
            &config(),
            &catalog,
            &character,
            &chat(prompt),
            &context,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(reply.character.is_none(), "{prompt}: {}", reply.text);
        assert!(!reply.text.contains("Some("), "{}", reply.text);
        store
            .finish_turn(
                &next,
                &reply.text,
                &serde_json::to_string(&reply.reports).unwrap(),
                None,
            )
            .unwrap();
    }
}

#[test]
fn selected_historical_option_stim_uses_its_verified_basis() {
    let (catalog, character, reports) = fixture();
    let store = BuildStore::open(":memory:").unwrap();
    let first = store.begin_turn(None, "Show upgrades").unwrap();
    store
        .finish_turn(
            &first,
            "Upgrades",
            &serde_json::to_string(&reports).unwrap(),
            None,
        )
        .unwrap();
    let prompt = "What if the first option uses a yellow stim, will I still hit the accuracy cap?";
    let next = store.begin_turn(Some(&first.chat_id), prompt).unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &next.id);
    let basis = context.advice.receipts[0].options()[0].character.clone();
    let mut model = Script {
        replies: vec![
            call(
                "a",
                "analyze_gear",
                json!({"base_option_id":"option-1","stim":"proficient","max_purchases":0}),
            ),
            json!({"role":"assistant","content":"ignored"}),
        ],
        seen: vec![],
    };
    let reply = alfe::run_with_backend_context(
        &mut model,
        &catalog,
        &character,
        &chat(prompt),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let report = reply
        .reports
        .iter()
        .find(|r| r.tool == "analyze_gear")
        .expect(&reply.text);
    assert!(report.result.get("error").is_none(), "{}", report.result);
    assert_eq!(
        serde_json::from_value::<Character>(report.result["offer"]["baseline"].clone()).unwrap(),
        basis
    );
    assert!(reply.character.is_none());
}

#[test]
fn independent_actions_and_foreign_games_never_apply_the_saved_plan() {
    let (catalog, character, reports) = fixture();
    let store = BuildStore::open(":memory:").unwrap();
    let first = store.begin_turn(None, "Show upgrades").unwrap();
    store
        .finish_turn(
            &first,
            "Upgrades",
            &serde_json::to_string(&reports).unwrap(),
            None,
        )
        .unwrap();
    for prompt in [
        "установи аугмент с ID 99 в шлем",
        "apply a yellow stim",
        "Apply Fortune",
        "примени гильдбаф на крит",
        "Apply option 1 in WoW",
    ] {
        let next = store.begin_turn(Some(&first.chat_id), prompt).unwrap();
        let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &next.id);
        let mut model = Script {
            replies: vec![json!({"role":"assistant","content":"Which exact item should I use?"})],
            seen: vec![],
        };
        let reply = alfe::run_with_backend_context(
            &mut model,
            &catalog,
            &character,
            &chat(prompt),
            &context,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(
            reply.reports.iter().all(|r| r.tool != "apply_gear_advice"),
            "{prompt}: {}",
            reply.text
        );
        assert!(reply.character.is_none(), "{prompt}: {}", reply.text);
        store
            .finish_turn(
                &next,
                &reply.text,
                &serde_json::to_string(&reply.reports).unwrap(),
                None,
            )
            .unwrap();
    }
}

#[test]
fn stale_equipment_money_buffs_and_prices_return_new_preview_without_apply() {
    let (catalog, character, reports) = fixture();
    for change in ["purchase", "module", "buffs", "price", "blank"] {
        let store = BuildStore::open(":memory:").unwrap();
        let first = store.begin_turn(None, "Show upgrades").unwrap();
        store
            .finish_turn(
                &first,
                "Upgrades",
                &serde_json::to_string(&reports).unwrap(),
                None,
            )
            .unwrap();
        let next = store
            .begin_turn(Some(&first.chat_id), "Apply option 1")
            .unwrap();
        let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &next.id);
        let mut current = character.clone();
        let mut data = catalog.clone();
        match change {
            "purchase" => {
                let i = data
                    .items
                    .iter()
                    .position(|i| i.category == "augment" && i.rating == 318)
                    .unwrap();
                current.buy(&data, i).unwrap();
            }
            "module" => {
                let parent = current.equipment[0].unwrap();
                let socket = data.items[parent.item]
                    .components
                    .iter()
                    .position(|s| s == "augment")
                    .unwrap();
                current.extract_modification(&data, parent, socket).unwrap();
            }
            "buffs" => {
                current.buffs.stim_accuracy = true;
            }
            "price" => {
                for i in &mut data.items {
                    if i.category == "augment" && i.rating == 318 {
                        i.price += 1;
                    }
                }
            }
            "blank" => current = Character::default(),
            _ => unreachable!(),
        }
        let reply = alfe::run_with_context(
            &config(),
            &data,
            &current,
            &chat("Apply option 1"),
            &context,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(reply.character.is_none(), "{change}: {}", reply.text);
        if change != "blank" {
            let offer = &reply
                .reports
                .iter()
                .find(|r| r.tool == "plan_augments")
                .expect(&reply.text)
                .result["offer"];
            assert_eq!(
                serde_json::from_value::<Character>(offer["baseline"].clone()).unwrap(),
                current
            );
            assert!(offer["analysis_id"].as_str().unwrap().starts_with(&next.id));
        }
        store
            .finish_turn(
                &next,
                &reply.text,
                &serde_json::to_string(&reply.reports).unwrap(),
                None,
            )
            .unwrap();
    }
}

#[test]
fn ambiguous_choice_keeps_requested_prefix_and_expires_after_unrelated_answer() {
    let (catalog, character, mut reports) = fixture();
    let options = reports[0].result["offer"]["analysis"]["augments"]["options"]
        .as_array_mut()
        .unwrap();
    if options.len() == 1 {
        options.push(options[0].clone());
    }
    let store = BuildStore::open(":memory:").unwrap();
    let first = store.begin_turn(None, "Show upgrades").unwrap();
    store
        .finish_turn(
            &first,
            "Upgrades",
            &serde_json::to_string(&reports).unwrap(),
            None,
        )
        .unwrap();
    let question = store
        .begin_turn(Some(&first.chat_id), "Apply the first two replacements")
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &question.id);
    let expected = replay_stages(
        &catalog,
        &character,
        context.advice.receipts[0].options()[1],
        2,
    )
    .unwrap();
    let reply = alfe::run_with_context(
        &config(),
        &catalog,
        &character,
        &chat("Apply the first two replacements"),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(reply.character.is_none());
    store
        .finish_turn(
            &question,
            &reply.text,
            &serde_json::to_string(&reply.reports).unwrap(),
            None,
        )
        .unwrap();
    let asked = store.turns(&first.chat_id).unwrap().pop().unwrap();
    let chips = asked.reply_options();
    assert!(chips.len() >= 2, "{}", asked.answer);
    let clicked = store
        .begin_choice(&first.chat_id, &question.id, &chips[1])
        .unwrap()
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &clicked.id);
    for prompt in [
        "why option 2?",
        "not option 2",
        "почему вариант 2?",
        "не вариант 2",
    ] {
        let mut model = Script {
            replies: vec![
                call(
                    "a",
                    "explain_gear",
                    json!({"view":"option","option_id":"option-2"}),
                ),
                json!({"role":"assistant","content":"ignored"}),
            ],
            seen: vec![],
        };
        let reply = alfe::run_with_backend_context(
            &mut model,
            &catalog,
            &character,
            &chat(prompt),
            &context,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(reply.character.is_none(), "{prompt}: {}", reply.text);
    }
    let reply = alfe::run_with_context(
        &config(),
        &catalog,
        &character,
        &chat(&chips[1]),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(reply.character, Some(expected), "{}", reply.text);
    store.fail_turn(&clicked, "cancelled").unwrap();
    let unrelated = store.begin_turn(Some(&first.chat_id), "Hello").unwrap();
    store.finish_turn(&unrelated, "Hello", "[]", None).unwrap();
    assert!(store
        .begin_choice(&first.chat_id, &question.id, &chips[1])
        .unwrap()
        .is_none());
}

#[test]
fn next_analysis_after_partial_apply_starts_from_new_character_and_keeps_goals() {
    let (catalog, character, reports) = fixture();
    let store = BuildStore::open(":memory:").unwrap();
    let first = store.begin_turn(None, "Show upgrades").unwrap();
    store
        .finish_turn(
            &first,
            "Upgrades",
            &serde_json::to_string(&reports).unwrap(),
            None,
        )
        .unwrap();
    let apply = store
        .begin_turn(
            Some(&first.chat_id),
            "Apply option 1, the first two replacements",
        )
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &apply.id);
    let reply = alfe::run_with_context(
        &config(),
        &catalog,
        &character,
        &chat("Apply option 1, the first two replacements"),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let after = reply.character.as_ref().unwrap();
    store
        .finish_turn(
            &apply,
            &reply.text,
            &serde_json::to_string(&reply.reports).unwrap(),
            None,
        )
        .unwrap();
    let next = store
        .begin_turn(Some(&first.chat_id), "What remains to upgrade?")
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &next.id);
    assert!(context
        .active_request(&catalog, after)
        .unwrap()
        .discipline
        .contains("Watchman"));
    let mut model = Script {
        replies: vec![
            call("a", "analyze_gear", json!({"max_purchases":0})),
            json!({"role":"assistant","content":"ignored"}),
        ],
        seen: vec![],
    };
    let reply = alfe::run_with_backend_context(
        &mut model,
        &catalog,
        after,
        &chat("What remains to upgrade?"),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let report = reply
        .reports
        .iter()
        .find(|r| r.tool == "analyze_gear")
        .expect(&reply.text);
    assert!(report.result.get("error").is_none(), "{}", report.result);
    let receipt: advice::AdviceReceipt =
        serde_json::from_value(report.result["offer"].clone()).unwrap();
    assert_eq!(receipt.baseline, *after);
    assert!(receipt.order().locked_slots.contains(&0));
    assert!(reply.character.is_none());
}

#[test]
fn coupled_replacements_report_real_deficit_and_apply_only_whole_group() {
    use swtor_core::{Item, RawStats};
    let make = |category: &str| Item {
        name: format!("Test {category}"),
        aliases: vec![],
        category: category.into(),
        quality: "gold".into(),
        icon: String::new(),
        rating: if category == "augment" { 300 } else { 344 },
        price: 1,
        statmodifiers: String::new(),
        secondarystat: 0,
        components: if category == "augment" {
            vec![]
        } else {
            vec!["augment".into()]
        },
        stats: RawStats::default(),
    };
    let mut catalog = Catalog {
        items: vec![
            make("chest"),
            make("ear"),
            make("augment"),
            make("augment"),
            make("augment"),
            make("augment"),
        ],
    };
    catalog.items[0].stats.alacrity = 50;
    catalog.items[1].stats.accuracy = 50;
    catalog.items[2].stats.accuracy = 130;
    catalog.items[3].stats.alacrity = 130;
    catalog.items[4].stats.accuracy = 162;
    catalog.items[5].stats.alacrity = 162;
    catalog.items[4].rating = 318;
    catalog.items[5].rating = 318;
    let mut character = Character::default();
    character.base.accuracy = 2862 + 20 - 180;
    character.base.alacrity = 2182 + 20 - 180;
    for i in 0..2 {
        let b = character.buy(&catalog, i).unwrap();
        let parent = character.inventory[b].unwrap();
        character.equip(&catalog, b).unwrap();
        let b = character.buy(&catalog, i + 2).unwrap();
        let module = character.inventory[b].unwrap();
        character
            .install_modification(&catalog, parent, b, module)
            .unwrap();
    }
    let mut order = AdviceRequest::new(BuildRequest::for_discipline("Vengeance"));
    order.request.stim = Some(Stim::None);
    order.request.alacrity_reserve = Some(AlacrityReserve::None);
    let request = AugmentRequest {
        advice: order,
        target_rating: 318,
        quantity: AugmentQuantity::ExactReplacements(2),
    };
    let analysis = plan_augments(&catalog, &character, &request, &AtomicBool::new(false)).unwrap();
    let expected = analysis.options[0].option.character.clone();
    assert_eq!(analysis.options[0].safe_prefix_replacements, vec![2]);
    let mut context = BuildContext::default();
    context.advice.receipts.push(advice::AdviceReceipt {
        version: 1,
        analysis_id: "test-pair".into(),
        origin: advice::AdviceOrigin::Equipped,
        baseline: character.clone(),
        request: advice::AdviceOrder::Augments(request),
        analysis: advice::AdviceAnalysis::Augments(analysis),
    });
    let denied = alfe::run_with_context(
        &config(),
        &catalog,
        &character,
        &chat("Примени первый вариант, первую замену"),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(denied.character.is_none());
    assert!(denied.text.contains("110"), "{}", denied.text);
    assert!(denied.text.contains("2 замен"), "{}", denied.text);
    assert!(!denied.text.contains("Some("));
    let allowed = alfe::run_with_context(
        &config(),
        &catalog,
        &character,
        &chat("Apply option 1, the first two replacements"),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(allowed.character, Some(expected));
}

#[test]
fn malformed_report_and_invalid_stage_boundaries_are_ignored_individually() {
    let (_, _, reports) = fixture();
    let store = BuildStore::open(":memory:").unwrap();
    let first = store.begin_turn(None, "Show upgrades").unwrap();
    let mut invalid = serde_json::to_value(&reports[0]).unwrap();
    invalid["result"]["offer"]["analysis_id"] = json!("analysis-bad");
    invalid["result"]["offer"]["analysis"]["augments"]["options"][0]["safe_prefix_replacements"] =
        json!([]);
    let mixed = json!([{"tool":"legacy-malformed"},reports[0],invalid]);
    store
        .finish_turn(&first, "Calculated upgrades", &mixed.to_string(), None)
        .unwrap();
    let next = store.begin_turn(Some(&first.chat_id), "Why?").unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &next.id);
    assert_eq!(
        context.advice.receipts.len(),
        1,
        "one malformed record cannot hide the valid offer or restore an unsafe boundary table"
    );
}

#[test]
fn option_and_analysis_numbers_bind_separately_from_prefix_counts() {
    let (catalog, character, reports) = fixture();
    let mut receipt: advice::AdviceReceipt =
        serde_json::from_value(reports[0].result["offer"].clone()).unwrap();
    // Give each reference a distinct result; selecting the wrong ordinal can
    // never accidentally pass by comparing equivalent alternatives.
    if let advice::AdviceAnalysis::Augments(a) = &mut receipt.analysis {
        a.options.truncate(1);
    }
    let expected = replay_stages(&catalog, &character, receipt.options()[0], 2).unwrap();
    let mut context = BuildContext::default();
    context.advice.receipts.push(receipt.clone());
    for prompt in [
        "Apply second option, first two replacements",
        "Примени второй вариант, первые две замены",
        "Apply analysis 99, option 1, first two changes",
        "Примени расчёт 99, вариант 1, первые две замены",
        "Apply first option 2, two replacements",
        "Apply 2",
        "Apply option 1, 3",
    ] {
        let reply = alfe::run_with_context(
            &config(),
            &catalog,
            &character,
            &chat(prompt),
            &context,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(reply.character.is_none(), "{prompt}: {}", reply.text);
    }
    for prompt in [
        "Apply the first option, two replacements",
        "Apply first option, first two replacements",
        "Apply option 1, first two changes",
        "Apply two changes from option 1",
        "Apply 2 changes",
        "Apply first two replacements from that plan",
        "Примени первый вариант, первые две замены",
        "Примени два изменения из первого варианта",
    ] {
        let reply = alfe::run_with_context(
            &config(),
            &catalog,
            &character,
            &chat(prompt),
            &context,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(
            reply.character.as_ref(),
            Some(&expected),
            "{prompt}: {}",
            reply.text
        );
    }
    let original = receipt.options()[0];
    let actions: Vec<_> = original
        .stages
        .iter()
        .flat_map(|s| s.actions.iter().cloned())
        .rev()
        .collect();
    let alternative = build_advice_option(&catalog, &character, &original.order, &actions).unwrap();
    assert!(alternative.reached && !alternative.stages.is_empty());
    let expected_second = replay_stages(&catalog, &character, &alternative, 1).unwrap();
    assert_ne!(
        expected_second,
        replay_stages(&catalog, &character, original, 1).unwrap()
    );
    let mut cumulative = 0;
    let boundaries = alternative
        .stages
        .iter()
        .map(|s| {
            cumulative += s
                .actions
                .iter()
                .filter(|a| {
                    matches!(
                        a,
                        AdviceAction::ReplaceGear { .. } | AdviceAction::ReplaceModule { .. }
                    )
                })
                .count();
            cumulative
        })
        .collect();
    if let advice::AdviceAnalysis::Augments(a) = &mut receipt.analysis {
        a.options.push(AugmentOption {
            option: alternative,
            replacements: cumulative,
            owned_installations: 0,
            safe_prefix_replacements: boundaries,
        });
    }
    let mut context = BuildContext::default();
    context.advice.receipts.push(receipt);
    for prompt in [
        "Apply second option, first stage",
        "Примени второй вариант, первый этап",
    ] {
        let reply = alfe::run_with_context(
            &config(),
            &catalog,
            &character,
            &chat(prompt),
            &context,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(
            reply.character.as_ref(),
            Some(&expected_second),
            "{prompt}: {}",
            reply.text
        );
    }
}

#[test]
fn identical_augment_followup_reuses_persisted_analysis_without_new_schedule() {
    let (catalog, character, reports) = fixture();
    let store = BuildStore::open(":memory:").unwrap();
    let first = store.begin_turn(None, "Show my four upgrades").unwrap();
    store
        .finish_turn(
            &first,
            "Calculated upgrades",
            &serde_json::to_string(&reports).unwrap(),
            None,
        )
        .unwrap();
    let next = store
        .begin_turn(Some(&first.chat_id), "Tell me more about that result")
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &next.id);
    let canonical = context.advice.receipts[0].analysis_id.clone();
    let mut session = advice::Session::new(&context.advice);
    let args = json!({"target_rating":318,"quantity":{"exact_replacements":4},"max_purchases":4});
    let result = session
        .execute(
            "plan_augments",
            &args,
            &catalog,
            &character,
            &context,
            &chat("Tell me more about that result"),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(result["analysis_id"], canonical);
    assert_eq!(result["offer"]["analysis_id"], canonical);
    assert_eq!(result["reused"], true);
    assert_eq!(session.context.receipts.len(), 1);
    assert!(!session
        .answer
        .as_ref()
        .unwrap()
        .contains("Replacement plan"));
    let reused = ToolReport {
        tool: "plan_augments".into(),
        arguments: args,
        result,
    };
    let why = session
        .execute(
            "explain_gear",
            &json!({"view":"order","option_id":"option-1"}),
            &catalog,
            &character,
            &context,
            &chat("Why those slots first?"),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(why["analysis_id"], canonical);
    let text = session.answer.as_ref().unwrap();
    assert!(!text.contains("Replacement plan"), "{text}");
    assert!(!text.contains("План замен"), "{text}");
    store
        .finish_turn(
            &next,
            text,
            &serde_json::to_string(&vec![reused]).unwrap(),
            None,
        )
        .unwrap();
    let after = store
        .begin_turn(
            Some(&first.chat_id),
            "Apply option 1, the first two replacements",
        )
        .unwrap();
    let restored = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &after.id);
    assert_eq!(restored.advice.receipts.len(), 1);
    assert_eq!(restored.advice.receipts[0].analysis_id, canonical);
    // A changed condition still creates a newly calculated alternative.
    let result = session
        .execute(
            "plan_augments",
            &json!({"target_rating":318,"quantity":{"exact_replacements":2},"max_purchases":2}),
            &catalog,
            &character,
            &context,
            &chat("Show exactly two upgrades instead"),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_ne!(result["offer"]["analysis_id"], canonical);
    assert_eq!(session.context.receipts.len(), 2);
    assert!(session
        .answer
        .as_ref()
        .unwrap()
        .contains("Replacement plan"));
    let mut fresh = reports[0].arguments.clone();
    fresh["fresh"] = json!(true);
    let result = session
        .execute(
            "plan_augments",
            &fresh,
            &catalog,
            &character,
            &context,
            &chat("Calculate my four upgrades fresh"),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_ne!(result["offer"]["analysis_id"], canonical);
    assert_eq!(session.context.receipts.len(), 3);
}

#[test]
fn reused_older_plan_becomes_default_without_renumbering_persisted_analyses() {
    let (catalog, character, reports) = fixture();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("advice-default.sqlite3");
    let store = BuildStore::open(&path).unwrap();
    let first = store.begin_turn(None, "Show four upgrades").unwrap();
    store
        .finish_turn(
            &first,
            "Four upgrades",
            &serde_json::to_string(&reports).unwrap(),
            None,
        )
        .unwrap();
    let second = store
        .begin_turn(Some(&first.chat_id), "Show two upgrades")
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &second.id);
    let a = context.advice.find(None).unwrap().analysis_id.clone();
    let expected_a = context.advice.find(None).unwrap().options()[0]
        .character
        .clone();
    let mut session = advice::Session::new(&context.advice);
    let two = json!({"target_rating":318,"quantity":{"exact_replacements":2},"max_purchases":2});
    let b_report = session
        .execute(
            "plan_augments",
            &two,
            &catalog,
            &character,
            &context,
            &chat("Show exactly two upgrades"),
            &AtomicBool::new(false),
        )
        .unwrap();
    let b = b_report["offer"]["analysis_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let expected_b = session.context.find(Some(&b)).unwrap().options()[0]
        .character
        .clone();
    assert_ne!(expected_a, expected_b);
    store
        .finish_turn(
            &second,
            session.answer.as_ref().unwrap(),
            &serde_json::to_string(&vec![ToolReport {
                tool: "plan_augments".into(),
                arguments: two,
                result: b_report,
            }])
            .unwrap(),
            None,
        )
        .unwrap();
    let again = store
        .begin_turn(Some(&first.chat_id), "Show four upgrades again")
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &again.id);
    let mut session = advice::Session::new(&context.advice);
    let reused = session
        .execute(
            "plan_augments",
            &reports[0].arguments,
            &catalog,
            &character,
            &context,
            &chat("Show exactly four upgrades again"),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(reused["reused"], true);
    assert_eq!(session.context.find(None).unwrap().analysis_id, a);
    assert_eq!(
        session
            .context
            .receipts
            .iter()
            .map(|r| r.analysis_id.as_str())
            .collect::<Vec<_>>(),
        vec![a.as_str(), b.as_str()]
    );
    let facts = session.context.model_facts(&catalog, &character);
    assert_eq!(facts[0]["analysis_id"], a);
    assert_eq!(facts[0]["analysis_number"], 1);
    assert_eq!(facts[0]["default_analysis"], true);
    assert_eq!(facts[1]["analysis_id"], b);
    assert_eq!(facts[1]["analysis_number"], 2);
    let answer = session.answer.clone().unwrap();
    let why = session
        .execute(
            "explain_gear",
            &json!({"view":"option","option_id":"option-1"}),
            &catalog,
            &character,
            &context,
            &chat("What does that option gain?"),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(why["analysis_id"], a);
    let mut immediate = BuildContext::default();
    immediate.advice = session.context.clone();
    let applied = alfe::run_with_context(
        &config(),
        &catalog,
        &character,
        &chat("Apply option 1"),
        &immediate,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(applied.character.as_ref(), Some(&expected_a));
    // Explicitly naming B still explains/selects B independently of its index.
    let named = session
        .execute(
            "explain_gear",
            &json!({"view":"option","analysis_id":b,"option_id":"option-1"}),
            &catalog,
            &character,
            &context,
            &chat("Explain the two-upgrade alternative"),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(named["analysis_id"], b);
    immediate.advice = session.context.clone();
    let selected = alfe::run_with_context(
        &config(),
        &catalog,
        &character,
        &chat("Apply option 1"),
        &immediate,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(selected.character.as_ref(), Some(&expected_b));
    store
        .finish_turn(
            &again,
            &answer,
            &serde_json::to_string(&vec![ToolReport {
                tool: "plan_augments".into(),
                arguments: reports[0].arguments.clone(),
                result: reused.clone(),
            }])
            .unwrap(),
            None,
        )
        .unwrap();
    drop(store);
    let store = BuildStore::open(&path).unwrap();
    let apply = store
        .begin_turn(Some(&first.chat_id), "Apply option 1")
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &apply.id);
    assert_eq!(context.advice.find(None).unwrap().analysis_id, a);
    assert_eq!(context.advice.receipts.len(), 2);
    let applied = alfe::run_with_context(
        &config(),
        &catalog,
        &character,
        &chat("Apply option 1"),
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(applied.character.as_ref(), Some(&expected_a));
    store
        .fail_turn(&apply, "No publication in this test")
        .unwrap();
    // Within one turn, a later reused offer wins over an earlier explanation.
    let mixed = store
        .begin_turn(Some(&first.chat_id), "Explain B, then show A again")
        .unwrap();
    let records = vec![
        ToolReport {
            tool: "explain_gear".into(),
            arguments: json!({"analysis_id":b,"option_id":"option-1"}),
            result: named,
        },
        ToolReport {
            tool: "plan_augments".into(),
            arguments: reports[0].arguments.clone(),
            result: reused,
        },
    ];
    store
        .finish_turn(
            &mixed,
            &answer,
            &serde_json::to_string(&records).unwrap(),
            None,
        )
        .unwrap();
    let read = store
        .begin_turn(Some(&first.chat_id), "Why this plan?")
        .unwrap();
    assert_eq!(
        BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &read.id)
            .advice
            .find(None)
            .unwrap()
            .analysis_id,
        a
    );
    store
        .fail_turn(&read, "Read-only restoration checked")
        .unwrap();
    let fresh = store
        .begin_turn(Some(&first.chat_id), "Calculate four upgrades fresh")
        .unwrap();
    let context = BuildContext::restore(&store.turns(&first.chat_id).unwrap(), &fresh.id);
    let mut session = advice::Session::new(&context.advice);
    let mut args = reports[0].arguments.clone();
    args["fresh"] = json!(true);
    let fresh = session
        .execute(
            "plan_augments",
            &args,
            &catalog,
            &character,
            &context,
            &chat("Calculate my four upgrades fresh"),
            &AtomicBool::new(false),
        )
        .unwrap();
    let id = fresh["offer"]["analysis_id"].as_str().unwrap();
    assert_ne!(id, a);
    assert_ne!(id, b);
    assert_eq!(session.context.receipts.len(), 3);
    assert_eq!(session.context.find(None).unwrap().analysis_id, id);
    assert_eq!(session.context.receipts[0].analysis_id, a);
    assert_eq!(session.context.receipts[1].analysis_id, b);
    let unrelated = store.begin_turn(None, "Apply option 1").unwrap();
    assert!(
        BuildContext::restore(&store.turns(&unrelated.chat_id).unwrap(), &unrelated.id)
            .advice
            .find(None)
            .is_err()
    );
}
