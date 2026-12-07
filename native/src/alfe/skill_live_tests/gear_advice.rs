//! Run either language explicitly (PowerShell):
//! $env:ALFE_GEAR_ADVICE_EVAL='1'
//! cargo test --release --locked --manifest-path native/Cargo.toml live_gear_advice_en -- --ignored --nocapture
//! Replace `_en` with `_ru` for Russian. Each case uses four ordinary turns plus
//! at most one option clarification; the runtime bounds each turn to 20 model steps.
use super::*;
use swtor_core::{
    alfe::{
        self as core, AlacrityReserve, AugmentQuantity, Augments, BuildRequest, DpsPriority,
        GcdTarget, GuildBonus, Stim,
    },
    saves::{BuildStore, TurnStatus},
    Stats,
};

#[test]
#[ignore = "explicit ALFE_GEAR_ADVICE_EVAL=1; up to five synthetic provider turns, temporary SQLite only"]
fn live_gear_advice_en() {
    dialogue(false);
}

#[test]
#[ignore = "explicit ALFE_GEAR_ADVICE_EVAL=1; up to five synthetic provider turns, temporary SQLite only"]
fn live_gear_advice_ru() {
    dialogue(true);
}

fn fixture(catalog: &Catalog) -> (Character, BuildRequest) {
    let mut order = BuildRequest::for_discipline("Watchman");
    order.gcd = Some(GcdTarget::Standard);
    order.guild = Some(GuildBonus::None);
    order.stim = Some(Stim::None);
    order.alacrity_reserve = Some(AlacrityReserve::None);
    order.dps_priority = Some(DpsPriority::Balanced);
    order.augments = Augments::Rating(300);
    order.entity_helmet = Some(true);
    let mut character = core::assemble(catalog, &order).unwrap();
    let alacrity = catalog
        .items
        .iter()
        .position(|i| i.category == "augment" && i.rating == 300 && i.stats.alacrity == 130)
        .unwrap();
    // Leave three real, owned critical augments in the bag and deliberately
    // create excess alacrity. Nothing is fabricated or written to user storage.
    let mut swapped = 0;
    for (slot, gear) in character.equipment.into_iter().enumerate() {
        let Some(gear) = gear else { continue };
        if slot == 0 {
            continue;
        }
        let Some(socket) = character.modifications.get(&gear.id).and_then(|v| {
            v.iter().position(|m| {
                m.is_some_and(|m| {
                    catalog.items[m.item].category == "augment"
                        && catalog.items[m.item].stats.critical == 130
                })
            })
        }) else {
            continue;
        };
        character
            .extract_modification(catalog, gear, socket)
            .unwrap();
        let bag = character.buy(catalog, alacrity).unwrap();
        let module = character.inventory[bag].unwrap();
        character
            .install_modification(catalog, gear, bag, module)
            .unwrap();
        swapped += 1;
        if swapped == 3 {
            break;
        }
    }
    assert_eq!(swapped, 3);
    (character, order)
}

fn successful<'a>(reply: &'a TurnResult, name: &str) -> &'a ToolReport {
    reply
        .reports
        .iter()
        .rfind(|r| r.tool == name && r.result.get("error").is_none())
        .unwrap_or_else(|| {
            panic!(
                "Missing verified {name}; tools: {:?}",
                reply.reports.iter().map(|r| &r.tool).collect::<Vec<_>>()
            )
        })
}

// Reopen on every message, including the explanation and confirmation. Typed
// proof context comes only from persisted reports, never from assistant prose.
fn turn(
    path: &std::path::Path,
    chat: &mut Option<String>,
    config: &ProviderConfig,
    catalog: &Catalog,
    character: &Character,
    prompt: &str,
) -> TurnResult {
    let db = BuildStore::open(path).unwrap();
    let handle = db.begin_turn(chat.as_deref(), prompt).unwrap();
    *chat = Some(handle.chat_id.clone());
    let rows = db.turns(&handle.chat_id).unwrap();
    let context = BuildContext::restore(&rows, &handle.id);
    let mut history = Vec::new();
    for row in &rows {
        if row.status == TurnStatus::Done || row.id == handle.id {
            history.push(ChatMessage {
                role: "user".into(),
                content: row.prompt.clone(),
            });
            if row.status == TurnStatus::Done {
                history.push(ChatMessage {
                    role: "assistant".into(),
                    content: row.answer.clone(),
                });
            }
        }
    }
    let reply = run_with_context(
        config,
        catalog,
        character,
        &history,
        &context,
        &AtomicBool::new(false),
        |_| {},
    )
    .expect("Live gear-advice turn");
    assert!(!reply.text.trim().is_empty());
    assert!(reply.save_name.is_none() && !reply.ask_save_name);
    let reports = serde_json::to_string(&reply.reports).unwrap();
    assert!(
        db.finish_turn(&handle, &reply.text, &reports, None)
            .unwrap()
            .applied
    );
    assert!(
        !db.finish_turn(&handle, &reply.text, &reports, None)
            .unwrap()
            .applied
    );
    drop(db);
    let rows = BuildStore::open(path)
        .unwrap()
        .turns(&handle.chat_id)
        .unwrap();
    let saved = rows.iter().find(|r| r.id == handle.id).unwrap();
    assert_eq!(saved.status, TurnStatus::Done);
    assert_eq!(saved.answer, reply.text);
    assert_eq!(saved.reports, reports);
    eprintln!(
        "GEAR_ADVICE_EVAL {}",
        json!({"prompt":prompt,"text":reply.text,
        "mutated":reply.character.is_some(),"tools":reply.reports.iter().map(|r|&r.tool).collect::<Vec<_>>()})
    );
    reply
}

fn dialogue(ru: bool) {
    assert_eq!(
        std::env::var("ALFE_GEAR_ADVICE_EVAL").as_deref(),
        Ok("1"),
        "Set ALFE_GEAR_ADVICE_EVAL=1 explicitly; this test calls the configured provider"
    );
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("gear-advice.sqlite3");
    let catalog = Catalog::load();
    let mut config = ProviderConfig::from_env().unwrap();
    config.timeout_ms = config.timeout_ms.min(30_000);
    let (before, order) = fixture(&catalog);
    let mut chat = None;
    let prompts = if ru {
        ["Посмотри мой вочман: откуда столько алакрити и можно ли вернуть часть в крит? ГКД 1,4, без запаса, без гильдбафа и стима, сбалансированный приоритет. Шлем оставь под маску, сначала посмотри, что есть в сумке.",
         "А если шмот и стим вообще не трогать? У меня хватает денег купить только четыре ауга 318. Покажи, какие менять первыми.",
         "А почему именно эти слоты? То, что в сумке, тоже учтено?",
         "Примени первые две замены из этого плана."]
    } else {
        ["My current Watchman has more alacrity than I want. Where does it come from, and could my bag give me more crit? Keep 1.4s GCD, no reserve, no guild buff or stim, balanced priority, and keep accuracy off the raid-mask slot.",
         "Keep every piece of armor and my stim. I can buy just four 318 augments. Which sockets would you upgrade first?",
         "Why those slots first? Did you count what I already own?",
         "Apply the first two replacements from that plan."]
    };
    let analysis = turn(&path, &mut chat, &config, &catalog, &before, prompts[0]);
    assert!(
        analysis.character.is_none(),
        "Analysis mutated the character"
    );
    let gear: core::GearAdvice = serde_json::from_value(
        successful(&analysis, "analyze_gear").result["offer"]["analysis"]["gear"].clone(),
    )
    .unwrap();
    assert_eq!(gear.baseline, before);
    assert_eq!(gear.baseline_stats, before.stats(&catalog));
    assert!(!gear.contributions.is_empty());

    let plan = turn(&path, &mut chat, &config, &catalog, &before, prompts[1]);
    assert!(
        plan.character.is_none(),
        "Hypothetical budget changed the character"
    );
    let receipt: advice::AdviceReceipt =
        serde_json::from_value(successful(&plan, "plan_augments").result["offer"].clone()).unwrap();
    let advice::AdviceAnalysis::Augments(offers) = &receipt.analysis else {
        panic!("Expected a computed augment plan");
    };
    assert_eq!(receipt.baseline, before);
    assert_eq!(offers.baseline_stats, before.stats(&catalog));
    assert_eq!(offers.request.target_rating, 318);
    assert_eq!(offers.request.quantity, AugmentQuantity::NewPurchases(4));
    let candidates: Vec<_> = offers
        .options
        .iter()
        .enumerate()
        .filter_map(|(i, o)| {
            assert!(o.option.purchases <= 4);
            if !o.option.reached {
                return None;
            }
            o.safe_prefix_replacements
                .iter()
                .position(|&n| n == 2)
                .map(|prefix| {
                    (
                        format!("option-{}", i + 1),
                        core::replay_stages(&catalog, &before, &o.option, prefix + 1).unwrap(),
                    )
                })
        })
        .collect();
    assert!(
        !candidates.is_empty(),
        "Fixture requires a safe two-replacement prefix"
    );
    let rows = BuildStore::open(&path)
        .unwrap()
        .turns(chat.as_deref().unwrap())
        .unwrap();
    let plan_turn = rows.last().unwrap().id.clone();

    let explanation = turn(&path, &mut chat, &config, &catalog, &before, prompts[2]);
    assert!(
        explanation.character.is_none(),
        "Explanation mutated the character"
    );
    let evidence = successful(&explanation, "explain_gear");
    assert_eq!(evidence.result["source"], "calculator");
    let explained_id = evidence.result["analysis_id"]
        .as_str()
        .expect("Persisted analysis reference");
    assert!(
        explained_id.starts_with(&plan_turn),
        "Explanation must use the persisted budget-four plan"
    );

    let mut applied = turn(&path, &mut chat, &config, &catalog, &before, prompts[3]);
    if applied.character.is_none() {
        // Several calculated orders may legitimately need a choice. Select a
        // real visible option, with the original first-two instruction retained.
        successful(&applied, "clarify");
        let rows = BuildStore::open(&path)
            .unwrap()
            .turns(chat.as_deref().unwrap())
            .unwrap();
        let choices = rows.last().unwrap().reply_options();
        assert!(
            !choices.is_empty(),
            "Application clarification must offer concrete choices"
        );
        applied = turn(&path, &mut chat, &config, &catalog, &before, &choices[0]);
    }
    let application = successful(&applied, "apply_gear_advice");
    assert_eq!(application.result["simulation"], false);
    assert_eq!(application.result["replacements"], 2);
    assert_eq!(application.result["analysis_id"], explained_id);
    let chosen_id = application.result["option_id"]
        .as_str()
        .expect("Applied option ID");
    let expected = &candidates
        .iter()
        .find(|(id, _)| id == chosen_id)
        .expect("Application must select an offered safe two-replacement prefix")
        .1;
    assert_eq!(
        application.result["cost"],
        before.balance - expected.balance
    );
    let persisted_after: Character =
        serde_json::from_value(application.result["after"].clone()).unwrap();
    assert_eq!(&persisted_after, expected);
    let after = applied
        .character
        .expect("Explicit application must return a character");
    assert_eq!(&after, expected,
        "Applied character must equal the selected first-two prefix, including all IDs, bag contents and credits");
    assert_eq!(after.stats(&catalog), expected.stats(&catalog));
    assert_eq!(after.equipment, before.equipment);
    assert_eq!(after.buffs, before.buffs);
    assert_eq!(
        after.equipment[0].map(|g| &after.modifications[&g.id]),
        before.equipment[0].map(|g| &before.modifications[&g.id])
    );
    let stats = after.stats(&catalog);
    assert!(stats.buffed_accuracy >= Stats::accuracy_rating_floor(110.0, &after.buffs));
    assert!(stats.alacrity >= order.base_gcd_floor(&after.buffs));
    let changed: Vec<_> = before
        .equipment
        .iter()
        .flatten()
        .filter(|g| before.modifications.get(&g.id) != after.modifications.get(&g.id))
        .collect();
    assert_eq!(changed.len(), 2);
    for gear in changed {
        let removed = before.modifications[&gear.id]
            .iter()
            .flatten()
            .find(|m| catalog.items[m.item].category == "augment")
            .unwrap();
        assert!(
            after.inventory.iter().flatten().any(|m| m == removed),
            "Removed augment identity must survive in the bag"
        );
    }
}
