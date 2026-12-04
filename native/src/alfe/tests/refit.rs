use super::{call, chat, run_with_backend, Catalog, Character, ModelBackend};
use crate::alfe::{pending_refit, refit_choice, TurnResult};
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use swtor_core::alfe::{assemble, BuildRequest};
use swtor_core::saves::{StoredTurn, TurnStatus};

struct RequestedTool;
impl ModelBackend for RequestedTool {
    fn next(&mut self, _: &[Value], tools: &[Value], _: &AtomicBool) -> Result<Value, String> {
        assert_eq!(
            tools.len(),
            1,
            "refit must receive a single constrained tool"
        );
        let function = &tools[0]["function"];
        Ok(call(
            "refit",
            function["name"].as_str().unwrap(),
            function["parameters"]["enum"][0].clone(),
        ))
    }
}

#[test]
#[ignore = "one synthetic upgrade request to the configured hosted provider"]
fn live_hosted_current_gear_refit() {
    let catalog = Catalog::load();
    let mut player = assemble(&catalog, &BuildRequest::for_discipline("Vengeance")).unwrap();
    let full = player.clone();
    let slot = (0..10)
        .find(|&slot| {
            player
                .item_stats(&catalog, player.equipment[slot].unwrap())
                .accuracy
                > 200
        })
        .unwrap();
    player.unequip(&catalog, slot).unwrap();
    let config = crate::alfe::ProviderConfig::from_env().unwrap();
    assert!(config.hosted_provider().is_some());
    let request = "Улучши мой текущий билд на венгу. Оставь оба импланта. Что дешевле всего поменять, чтобы добрать точность и сохранить ГКД 1,4?";
    let cancel = AtomicBool::new(false);
    let preview =
        crate::alfe::run(&config, &catalog, &player, &chat(request), &cancel, |_| {}).unwrap();
    assert!(preview.character.is_none());
    let evidence = preview
        .reports
        .iter()
        .find(|r| r.tool == "preview_current_refit")
        .expect(&preview.text);
    assert_eq!(evidence.result["source"], "model_tool_call");
    assert_eq!(evidence.result["cost"], 0);
    let label = "Применить замены";
    let rows = [
        stored("p", request, Some(&preview)),
        stored("a", label, None),
    ];
    let offer = pending_refit(&rows, "a").unwrap();
    let confirmed = refit_choice(Some(&offer), &catalog, &player, &chat(label), &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(confirmed.character.as_ref(), Some(&full));
}

fn stored(id: &str, prompt: &str, answer: Option<&TurnResult>) -> StoredTurn {
    StoredTurn {
        id: id.into(),
        prompt: prompt.into(),
        answer: answer.map(|r| r.text.clone()).unwrap_or_default(),
        status: if answer.is_some() {
            TurnStatus::Done
        } else {
            TurnStatus::Pending
        },
        reports: answer
            .map(|r| serde_json::to_string(&r.reports).unwrap())
            .unwrap_or_else(|| "[]".into()),
        created: String::new(),
        updated: String::new(),
        saved_key: None,
    }
}

#[test]
fn current_refit_preview_uses_real_items_and_only_the_current_shown_offer_can_be_applied() {
    let catalog = Catalog::load();
    let ready = assemble(&catalog, &BuildRequest::for_discipline("Vengeance")).unwrap();
    let mut player = ready.clone();
    let slot = (0..10)
        .find(|&slot| {
            player
                .item_stats(&catalog, player.equipment[slot].unwrap())
                .accuracy
                > 200
        })
        .unwrap();
    player.unequip(&catalog, slot).unwrap();
    let prompt = "Improve my current Vengeance build, keep both implants. What is the cheapest way to reach a 1.4s GCD and the accuracy target?";
    let cancel = AtomicBool::new(false);
    let reply = run_with_backend(
        &mut RequestedTool,
        &catalog,
        &player,
        &chat(prompt),
        &cancel,
        |_| {},
    )
    .unwrap();
    assert!(
        reply.character.is_none() && reply.save_name.is_none() && !reply.ask_save_name,
        "{}",
        reply.text
    );
    let report = reply
        .reports
        .iter()
        .find(|r| r.tool == "preview_current_refit")
        .unwrap_or_else(|| panic!("{}", reply.text));
    assert_eq!(report.result["cost"], 0);
    assert_eq!(report.result["source"], "model_tool_call");
    for word in [
        "Vengeance",
        "Implant 1",
        "Implant 2",
        "Accuracy",
        "Alacrity",
        "0",
    ] {
        assert!(reply.text.contains(word), "{word}: {}", reply.text);
    }
    let turns = [
        stored("p", prompt, Some(&reply)),
        stored("a", "Apply changes", None),
    ];
    assert!(turns[0]
        .reply_options()
        .iter()
        .any(|o| o == "Apply changes"));
    let offer = pending_refit(&turns, "a").expect("preview must survive reloading the chat");
    let applied = refit_choice(
        Some(&offer),
        &catalog,
        &player,
        &chat("Apply changes"),
        &cancel,
    )
    .unwrap()
    .unwrap();
    let after = applied.character.as_ref().unwrap();
    assert_eq!(&after.equipment[10..12], &player.equipment[10..12]);
    assert_eq!(after.balance, player.balance);
    assert!(after.stats(&catalog).buffed_accuracy >= 2694);
    assert_eq!(after.equipment.iter().flatten().count(), 14);
    assert!(applied
        .reports
        .iter()
        .any(|r| r.tool == "apply_current_refit" && r.result["simulation"] == false));
    let mut changed = player.clone();
    changed.buy(&catalog, 0).unwrap();
    let stale = refit_choice(
        Some(&offer),
        &catalog,
        &changed,
        &chat("Apply changes"),
        &cancel,
    )
    .unwrap()
    .unwrap();
    assert!(
        stale.character.is_none() && stale.text.contains("changed"),
        "{}",
        stale.text
    );
    let declined = refit_choice(
        Some(&offer),
        &catalog,
        &player,
        &chat("Keep current gear"),
        &cancel,
    )
    .unwrap()
    .unwrap();
    assert!(declined.character.is_none() && declined.reports.is_empty());
    let intervening = [
        stored("p", prompt, Some(&reply)),
        stored("f", "another question", None),
        stored("a", "Apply changes", None),
    ];
    assert!(pending_refit(&intervening, "a").is_none());
}

#[test]
fn empty_character_refit_gives_a_local_next_step_without_buying_a_new_build() {
    let reply = run_with_backend(
        &mut RequestedTool,
        &Catalog::load(),
        &Character::default(),
        &chat("Дособери мой текущий билд на венгу"),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(reply.character.is_none() && reply.reports.is_empty());
    assert!(
        reply.text.contains("экипиров") && reply.text.contains("билд"),
        "{}",
        reply.text
    );
}

#[test]
fn real_raid_masks_are_locked_by_name_including_the_player_alias() {
    let catalog = Catalog::load();
    let ready = assemble(&catalog, &BuildRequest::for_discipline("Vengeance")).unwrap();
    let cancel = AtomicBool::new(false);
    for (name, typed) in [
        ("Crest of the Dread Master", "Crest of the Dread Master"),
        ("Dread Guard's Corrupted Mask", "Dreadful Mask"),
        (
            "Dread Guard's Corrupted Mask",
            "Dread Guard’s Corrupted Mask",
        ),
    ] {
        let mut current = ready.clone();
        let shell = catalog
            .items
            .iter()
            .position(|i| i.name == name)
            .expect(name);
        current.unequip(&catalog, 0).unwrap();
        let bag = current.buy(&catalog, shell).unwrap();
        current.equip(&catalog, bag).unwrap();
        let prompt = format!("Я уже одет в венгу. Оставь {typed} и оба моих импланта. Что дешевле всего поменять, чтобы добрать точность и сохранить ГКД 1,4?");
        let preview = run_with_backend(
            &mut RequestedTool,
            &catalog,
            &current,
            &chat(&prompt),
            &cancel,
            |_| {},
        )
        .unwrap();
        let report = preview
            .reports
            .iter()
            .find(|r| r.tool == "preview_current_refit")
            .expect(&preview.text);
        assert!(preview.character.is_none());
        assert_eq!(
            report.arguments["locked_slots"],
            serde_json::json!([0, 10, 11])
        );
        assert!(preview.text.contains(name) && preview.text.contains("1,4"));
    }
}

#[test]
fn applying_named_refit_changes_without_a_current_offer_never_reaches_a_model() {
    let catalog = Catalog::load();
    for (prompt, expected) in [
        ("Apply the proposed changes", "preview"),
        ("Примени замены", "расчёт"),
    ] {
        let reply = refit_choice(
            None,
            &catalog,
            &Character::default(),
            &chat(prompt),
            &AtomicBool::new(false),
        )
        .expect("an obsolete upgrade confirmation should be handled locally")
        .unwrap();
        assert!(reply.character.is_none() && reply.reports.is_empty());
        assert!(reply.text.contains(expected), "{}", reply.text);
    }
    assert!(refit_choice(
        None,
        &catalog,
        &Character::default(),
        &chat("Yes"),
        &AtomicBool::new(false)
    )
    .is_none());
}
