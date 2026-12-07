use super::*;
use swtor_core::alfe::{Augments, BuildRequest, GcdTarget, GuildBonus};

fn mixed_summary_request(discipline: &str) -> BuildRequest {
    let mut request = BuildRequest::for_discipline(discipline);
    request.augments = serde_json::from_value(json!({"split": [286, 300]})).unwrap();
    request
}

#[test]
fn mixed_summary_reports_measured_shortfalls_and_requested_gcd() {
    let catalog = Catalog::load();
    let mut request = mixed_summary_request("Arsenal");
    request.slots = Some(vec![0]);
    request.accuracy_goal = Some(swtor_core::alfe::AccuracyGoal::Rating(100));
    request.alacrity_goal = Some(2054);
    request.gcd = Some(GcdTarget::Standard);
    for (russian, accuracy, alacrity) in [
        (
            false,
            "Accuracy is 100 rating below target (0 of 100)",
            "Alacrity is 2054 rating below target (0 of 2054)",
        ),
        (
            true,
            "До порога точности не хватает 100 ед. (0 из 100)",
            "До порога алакрити не хватает 2054 ед. (0 из 2054)",
        ),
    ] {
        let summary = build_summary(&catalog, &Character::default(), &request, true, russian, "");
        assert!(summary.contains(accuracy), "{summary}");
        assert!(summary.contains(alacrity), "{summary}");
        assert!(
            summary.contains(if russian {
                "для цели ГКД 1,4 с"
            } else {
                "for target GCD 1.4s"
            }),
            "{summary}"
        );
        assert!(!summary.contains("unreachable"));
    }
}

#[test]
fn mixed_summary_uses_percentage_points_and_tank_shield_deficit() {
    let catalog = Catalog::load();
    let character = Character::default();
    let actual = character.stats(&catalog).accuracy_white_percent;
    let mut request = mixed_summary_request("Arsenal");
    request.slots = Some(vec![0]);
    request.accuracy_goal = Some(swtor_core::alfe::AccuracyGoal::Percent(actual + 1.25));
    let summary = build_summary(&catalog, &character, &request, true, false, "");
    assert!(
        summary.contains("Accuracy is 1.25 percentage points below target"),
        "{summary}"
    );
    let summary = build_summary(&catalog, &character, &request, true, true, "");
    assert!(summary.contains("До порога точности не хватает 1,25 п.п."), "{summary}");
    let mut tank = mixed_summary_request("Shield Tech/Shield Specialist");
    tank.shield_goal = Some(2000);
    let summary = build_summary(&catalog, &character, &tank, true, false, "");
    assert!(
        summary.contains("Shield is 2000 rating below target (0 of 2000)"),
        "{summary}"
    );
    assert!(!summary.contains("Accuracy is"));
    assert!(!summary.contains("Alacrity is"));
}

#[test]
fn mixed_summary_preserves_tiny_percentage_deficits_in_both_languages() {
    let catalog = Catalog::load();
    let character = Character::default();
    let actual = character.stats(&catalog).accuracy_white_percent;
    let mut request = mixed_summary_request("Arsenal");
    request.slots = Some(vec![0]);
    request.accuracy_goal = Some(swtor_core::alfe::AccuracyGoal::Percent(actual + 0.0001));
    for (russian, expected) in [
        (false, "Accuracy is 0.0001 percentage points below target"),
        (true, "До порога точности не хватает 0,0001 п.п."),
    ] {
        let summary = build_summary(&catalog, &character, &request, true, russian, "");
        assert!(summary.contains(expected), "{summary}");
        assert!(!summary.contains("-0.00%"), "{summary}");
        let target = format!("{:.4}%", actual + 0.0001);
        assert!(summary.contains(&if russian { target.replace('.', ",") } else { target }), "{summary}");
    }
}

#[test]
fn mixed_summary_describes_an_empty_augment_distribution_naturally() {
    let catalog = Catalog::load();
    let request = mixed_summary_request("Arsenal");
    for (russian, expected) in [(false, "No augments are installed."), (true, "Аугменты не установлены.")] {
        let summary = build_summary(&catalog, &Character::default(), &request, true, russian, "");
        assert!(summary.contains(expected), "{summary}");
    }
}

#[test]
fn mixed_partial_summary_does_not_treat_unstated_defaults_as_player_targets() {
    let catalog = Catalog::load();
    let mut request = mixed_summary_request("Arsenal");
    request.slots = Some(vec![0]);
    let summary = build_summary(&catalog, &Character::default(), &request, true, false, "");
    assert!(!summary.contains("below target"), "{summary}");
}

#[test]
fn mixed_summary_does_not_warn_for_met_floors_or_change_single_tier_summaries() {
    let catalog = Catalog::load();
    let mut request = mixed_summary_request("Arsenal");
    request.slots = Some(vec![0]);
    request.accuracy_goal = Some(swtor_core::alfe::AccuracyGoal::Rating(0));
    request.alacrity_goal = Some(0);
    let summary = build_summary(&catalog, &Character::default(), &request, true, false, "");
    assert!(!summary.contains("below target"), "{summary}");
    request.augments = Augments::Rating(300);
    request.accuracy_goal = Some(swtor_core::alfe::AccuracyGoal::Rating(100));
    let summary = build_summary(&catalog, &Character::default(), &request, true, false, "");
    assert!(!summary.contains("below target"), "{summary}");
    assert!(!summary.contains("Installed augment ratings are"), "{summary}");
}

#[test]
fn mixed_summary_counts_only_installed_augments_on_equipped_items() {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Arsenal");
    request.slots = Some(vec![0, 1, 2]);
    request.augments = Augments::Rating(300);
    let mut character = swtor_core::alfe::assemble(&catalog, &request).unwrap();
    // Keep an unequipped parent's modifications in the map: they are not installed gear.
    character.equipment[2] = None;
    request.augments = mixed_summary_request("Arsenal").augments;
    for (russian, expected) in [
        (false, "Installed augment ratings are 300 × 2"),
        (true, "Установлены аугменты 300 × 2"),
    ] {
        let summary = build_summary(&catalog, &character, &request, true, russian, "");
        assert!(summary.contains(expected), "{summary}");
        assert!(!summary.contains("286 ×"), "{summary}");
    }
}

struct Script {
    arguments: Value,
    tool: Value,
}
impl ModelBackend for Script {
    fn next(&mut self, _: &[Value], tools: &[Value], _: &AtomicBool) -> Result<Value, String> {
        assert_eq!(tools.len(), 1);
        self.tool = tools[0].clone();
        Ok(
            json!({"role":"assistant","tool_calls":[{"id":"contract","type":"function","function":{
                "name":tools[0]["function"]["name"],"arguments":self.arguments.to_string()
            }}]}),
        )
    }
}

fn grounded(request: BuildRequest, simulation: bool, arguments: Value) -> (TurnResult, Value) {
    let prompt = if simulation {
        "Посоветуй билд на джагу в венге с Zeal и ГКД 1,3. Хочу только посмотреть результат, ничего не надевай и не сохраняй."
    } else {
        "Собери с нуля билд на ПТ танка с самыми простыми аугментами."
    };
    let mut model = Script {
        arguments,
        tool: Value::Null,
    };
    let result = run_grounded_build(
        &mut model,
        &Catalog::load(),
        &Character::default(),
        &[ChatMessage {
            role: "user".into(),
            content: prompt.into(),
        }],
        request,
        simulation,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    (result, model.tool)
}

#[test]
fn grounded_build_accepts_only_the_actual_typed_player_inputs() {
    for (simulation, discipline, expected) in [
        (
            false,
            "Shield Tech/Shield Specialist",
            json!({"discipline":"Shield Tech/Shield Specialist","augments":"lowest"}),
        ),
        (
            true,
            "Vengeance/Vigilance",
            json!({"discipline":"Vengeance/Vigilance","augments":"lowest","guild":"alacrity","gcd":"1.3"}),
        ),
    ] {
        let mut request = BuildRequest::for_discipline(discipline);
        if simulation {
            request.guild = Some(GuildBonus::Alacrity);
            request.gcd = Some(GcdTarget::Fast);
        }
        let (result, tool) = grounded(request, simulation, expected.clone());
        let report = &result.reports[0];
        assert_eq!(report.result["source"], "model_tool_call");
        assert_eq!(report.arguments["tool_arguments"], expected);
        assert_eq!(result.character.is_none(), simulation);
        assert!(!result.ask_save_name && result.save_name.is_none());
        let schema = &tool["function"]["parameters"];
        assert_eq!(schema["additionalProperties"], false);
        let properties = schema["properties"].as_object().unwrap();
        assert_eq!(properties.len(), expected.as_object().unwrap().len());
        for (key, value) in expected.as_object().unwrap() {
            assert_eq!(properties[key]["type"], "string", "{key}");
            assert_eq!(properties[key]["enum"], json!([value]), "{key}");
            assert!(
                schema["required"].as_array().unwrap().contains(&json!(key)),
                "{key}"
            );
        }
    }
}

#[test]
fn named_kalikoran_orders_keep_the_gear_tier_and_requested_family() {
    let catalog = Catalog::load();
    for (prompt, name) in [
        ("Build Arsenal with Kalikoran gear", "Arsenal/Gunnery"),
        ("Собери билд для Arsenal в каликоране", "Arsenal/Gunnery"),
        (
            "Build Arsenal in the Kalikoran Quickstrike set",
            "Arsenal/Gunnery",
        ),
        ("Build Arsenal in the Kalikoran Decimator set", "Arsenal/Gunnery"),
    ] {
        let history = [ChatMessage {
            role: "user".into(),
            content: prompt.into(),
        }];
        let request = game_tools::grounded_build(&history).expect(prompt);
        assert_eq!(request.discipline, name);
        assert_eq!(request.rating, Some(380));
        if prompt.contains("Decimator") {
            assert_eq!(request.armor_family.as_deref(), Some("Decimator"));
            let built = swtor_core::alfe::assemble(&catalog, &request).unwrap();
            for slot in 0..=8 {
                let expected = if slot <= 6 { "Decimator" } else { "Quickstrike" };
                assert_eq!(catalog.items[built.equipment[slot].unwrap().item].kalikoran_family(), Some(expected));
            }
        }
        assert!(validation::OrderValidation::new(&history)
            .build(&request, &catalog)
            .is_ok());
    }
    let mut request = BuildRequest::for_discipline("Arsenal/Gunnery");
    request.rating = Some(380);
    for title in ["Kalikoran Adept Device", "Kalikoran Decimator's Headgear"] {
        let order = format!("keep {title}");
        let parsed = ratings::parse(&order).unwrap();
        assert_eq!(parsed.gear, None);
        assert_eq!(parsed.kalikoran_family, None);
        assert_eq!(parsed.residual, order.to_lowercase());
    }
    let history = [ChatMessage {
        role: "user".into(),
        content: "Build Arsenal in the Kalikoran Quickstrike set and set Zeal".into(),
    }];
    assert!(game_tools::Scope::from_conversation(&history)
        .allowed
        .contains("set_buff"));
    for prompt in [
        "Build Arsenal in the Kalikoran Everguard set",
        "Build Arsenal with Kalikoran gear at item rating 344",
        "Build Arsenal without Kalikoran gear",
    ] {
        let history = [ChatMessage {
            role: "user".into(),
            content: prompt.into(),
        }];
        assert!(game_tools::grounded_build(&history).is_none(), "{prompt}");
        assert!(validation::OrderValidation::new(&history)
            .build(&request, &catalog)
            .is_err(), "{prompt}");
    }
    let config = ProviderConfig::from_settings(
        Some("http://127.0.0.1:1/v1".into()),
        Some("fixture".into()),
        100,
    )
    .unwrap();
    for prompt in [
        "Build Arsenal in the Kalikoran Everguard set",
        "Собери билд для Arsenal в Kalikoran Everguard",
    ] {
        let history = [ChatMessage {
            role: "user".into(),
            content: prompt.into(),
        }];
        let reply = run(
            &config, &catalog, &Character::default(), &history,
            &AtomicBool::new(false), |_| {},
        )
        .unwrap();
        assert!(reply.character.is_none());
        assert!(
            reply.text.contains("Quickstrike") && reply.text.contains("Everguard"),
            "{}", reply.text
        );
    }
}

#[test]
fn the_players_380_request_equips_the_correct_set_and_identifies_the_stat_level() {
    let catalog = Catalog::load();
    for (prompt, level) in [
        ("Собери билд для Arsenal с рейтингом экипировки 380", "уровня 85"),
        ("Build Arsenal with item rating 380", "level 85"),
    ] {
        let history = [ChatMessage {
            role: "user".into(),
            content: prompt.into(),
        }];
        let request = game_tools::grounded_build(&history).expect(prompt);
        assert_eq!(request.rating, Some(380));
        let mut model = Script {
            arguments: compact_build_inputs(&request),
            tool: Value::Null,
        };
        let result = run_grounded_build(
            &mut model, &catalog, &Character::default(), &history,
            request, false, &AtomicBool::new(false), |_| {},
        )
        .unwrap();
        let player = result.character.expect("explicit order equips the build");
        let equipped: Vec<_> = player.equipment.iter()
            .map(|slot| &catalog.items[slot.expect("all slots filled").item])
            .collect();
        assert!(equipped.iter().all(|item| item.rating == 380));
        assert!(equipped[..7].iter().all(|item| matches!(item.kalikoran_family(), Some("Decimator" | "Quickstrike" | "Lifebinder"))));
        assert!(equipped[7..=8].iter().all(|item| item.kalikoran_family() == Some("Quickstrike")));
        assert!(result.text.contains(level), "{}", result.text);
    }
}

#[test]
fn watchman_helmet_choice_is_reflected_in_the_equipped_gear_and_conversion_receipt() {
    let catalog = Catalog::load();
    for (russian, protected, label, paid) in [
        (true, false, "обычный шлем", "нужна платная смена стата"),
        (true, true, "с учетом Dreadful Entity/Hateful Entity", "нужна платная смена стата"),
        (false, false, "not for Dreadful Entity", "requires a paid stat change"),
        (false, true, "for Hateful Entity", "requires a paid stat change"),
    ] {
        let prompt = if russian {
            format!("Собери Watchman, ГКД 1,4, 318 ауги, Fortune, красный стим, запас 150–200, баланс, {label}")
        } else {
            format!("Build Watchman, GCD 1.4, 318 augments, Fortune, red stim, reserve 150–200, balance, {label}")
        };
        let draft = build_choices::BuildDraft::start(&prompt, &catalog, russian).unwrap();
        let request = draft.to_request().unwrap();
        assert_eq!(request.entity_helmet, Some(protected));
        let built = swtor_core::alfe::assemble(&catalog, &request).unwrap();
        assert_eq!(swtor_core::alfe::dps_fit(&request, &built, &catalog).unwrap(), swtor_core::alfe::DpsFit::Ready);
        let head = built.equipment[0].unwrap();
        assert_eq!(built.item_stats(&catalog, head).accuracy == 0, protected);
        let summary = build_summary(&catalog, &built, &request, false, russian, &prompt);
        let conversions = built.equipment.iter().flatten().filter(|o| catalog.items[o.item].kalikoran_stat_change().is_some()).count();
        // With the mask, the only stock Accuracy pieces are legs and ear.
        // The +194 reserve needs one 918 Alacrity piece plus nine augments.
        // Head and offhand cannot both keep stock Alacrity, and the five
        // remaining augments need a third Accuracy piece to reach the floor.
        assert_eq!(conversions, if protected { 2 } else { 0 }, "{summary}");
        assert_eq!(summary.matches(paid).count(), conversions);
        if !protected {
            let mut raid_request = request.clone();
            raid_request.entity_helmet = Some(true);
            assert!(matches!(swtor_core::alfe::dps_fit(&raid_request, &built, &catalog).unwrap(),
                swtor_core::alfe::DpsFit::AccuracyInEntityHelmet { .. }));
        }
    }
}

#[test]
fn explicit_fast_gcd_without_zeal_reaches_the_grounded_packet() {
    let catalog = Catalog::load();
    for prompt in ["Build Vengeance with GCD 1.3 without guild bonus", "Собери венгу на ГКД 1,3 без гильдейского бонуса"] {
        let history = [ChatMessage { role: "user".into(), content: prompt.into() }];
        let request = game_tools::grounded_build(&history).expect(prompt);
        assert_eq!(request.gcd, Some(GcdTarget::Fast));
        assert_eq!(request.guild, Some(GuildBonus::None));
        let mut model = Script { arguments: compact_build_inputs(&request), tool: Value::Null };
        let result = run_grounded_build(&mut model, &catalog, &Character::default(), &history,
            request, false, &AtomicBool::new(false), |_| {}).unwrap();
        let player = result.character.expect(&result.text);
        assert!(!player.buffs.guild_alacrity);
        assert!(player.stats(&catalog).alacrity >= 5770, "{}", result.text);
        assert!(!result.text.contains("requires Zeal"));
    }
}

#[test]
fn retired_gear_tier_offers_active_gear_without_applying_it() {
    let catalog = Catalog::load();
    let mut request = BuildRequest::for_discipline("Arsenal");
    request.rating = Some(344);
    for (russian, unavailable) in [(false, "unavailable"), (true, "недоступ")] {
        let offer = rating_offer::proposed(&catalog, &request, russian).expect("active alternative");
        assert!(offer.question.contains("344") && offer.question.contains("380") && offer.question.contains(unavailable), "{}", offer.question);
        assert!(offer.character.equipment.iter().flatten().all(|o| catalog.items[o.item].rating == 380));
    }
    request.augments = Augments::None;
    for (russian, wording) in [(false, "without augments"), (true, "без аугментов")] {
        let offer = rating_offer::proposed(&catalog, &request, russian).unwrap();
        assert!(offer.question.contains(wording), "{}", offer.question);
    }
}

#[test]
fn owned_archive_can_be_inspected_and_locked_but_never_purchased() {
    let catalog = Catalog::load();
    let index = catalog.items.iter().position(|i| i.is_archived() && i.category == "helmet").unwrap();
    let item = &catalog.items[index];
    let mut current = Character::default();
    current.equipment[0] = Some(swtor_core::OwnedItem { id: 1, item: index });
    let history = [ChatMessage { role: "user".into(), content: format!("Improve my current Vengeance build, keep {}", item.name) }];
    let refit_intent::Intent::Plan { locked, .. } = refit_intent::parse(&catalog, &current, &history) else { panic!("archive lock lost") };
    assert_eq!(locked, vec![0]);
    let question = [ChatMessage { role: "user".into(), content: format!("What stats does {} have?", item.name) }];
    let answer = theory_facts::answer(&catalog, &current, &question, &[]).expect("owned item facts");
    assert!(answer.contains(&item.statmodifiers), "{answer}");
    assert!(answer.contains("archived"), "{answer}");
    assert!(theory_facts::answer(&catalog, &Character::default(), &question, &[]).is_none());
    let order = [ChatMessage { role: "user".into(), content: format!("Buy 1 item {index}") }];
    let action = swtor_core::alfe::GameAction::Buy { item: index, quantity: 1 };
    assert!(validation::OrderValidation::new(&order).check(&[action], &[], &current, &catalog).is_err());
    let order = [ChatMessage { role: "user".into(), content: format!("Buy 1 {}", item.name) }];
    let active = catalog.items.iter().position(|i| !i.is_archived() && i.category == "helmet").unwrap();
    let substitute = swtor_core::alfe::GameAction::Buy { item: active, quantity: 1 };
    assert!(validation::OrderValidation::new(&order).check(&[substitute], &[], &current, &catalog).is_err());
}

#[test]
fn discipline_reference_tool_exposes_current_stat_level_and_all_gcd_floors() {
    let rules = game_tools::disciplines(&json!({}));
    assert_eq!(rules["stat_level"], 85);
    assert_eq!(rules["accuracy_110"]["with_companion"], 2862);
    assert_eq!(rules["accuracy_110"]["without_companion"], 3254);
    assert_eq!(rules["gcd_floors"], json!([
        {"bonus_percent":0,"1.4":2182,"1.3":5770},
        {"bonus_percent":3,"1.4":1193,"1.3":4272},
        {"bonus_percent":5,"1.4":595,"1.3":3409},
        {"bonus_percent":8,"1.4":0,"1.3":2268}
    ]));
}

#[test]
fn grounded_build_does_not_attribute_empty_wrong_or_extra_inputs_to_the_model() {
    let expected = BuildRequest::for_discipline("Shield Tech/Shield Specialist");
    for arguments in [
        json!({}),
        json!({"discipline":"Shield Tech/Shield Specialist"}),
        json!({"discipline":"Shield Tech/Shield Specialist","augments":"none"}),
        json!({"discipline":"Vengeance/Vigilance","augments":"lowest"}),
        json!({"discipline":"Shield Tech/Shield Specialist","augments":"lowest","rating":344}),
        json!({"discipline":"Shield Tech/Shield Specialist","augments":0}),
        json!([]),
    ] {
        let (result, _) = grounded(expected.clone(), false, arguments.clone());
        assert_eq!(
            result.reports[0].result["source"], "validated_explicit_command",
            "{arguments}"
        );
        assert!(result.reports[0].arguments.get("tool_arguments").is_none());
        let built = result.character.unwrap();
        assert_eq!(built.equipment.iter().flatten().count(), 14);
        assert_eq!(
            result.reports[0].arguments["request"]["augments"],
            json!(Augments::Lowest)
        );
    }
}
