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
    ] {
        let history = [ChatMessage {
            role: "user".into(),
            content: prompt.into(),
        }];
        let request = game_tools::grounded_build(&history).expect(prompt);
        assert_eq!(request.discipline, name);
        assert_eq!(request.rating, Some(380));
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
        "Build Arsenal in the Kalikoran Decimator set",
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
        "Build Arsenal in the Kalikoran Decimator set",
        "Собери билд для Arsenal в Kalikoran Decimator",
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
            reply.text.contains("Quickstrike") && reply.text.contains("Decimator"),
            "{}", reply.text
        );
    }
}

#[test]
fn the_players_380_request_equips_the_correct_set_and_identifies_the_stat_level() {
    let catalog = Catalog::load();
    for (prompt, level) in [
        ("Собери билд для Arsenal с рейтингом экипировки 380", "уровня 80"),
        ("Build Arsenal with item rating 380", "level 80"),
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
        assert!(equipped[..9].iter()
            .all(|item| item.name.starts_with("Kalikoran Quickstrike's ")));
        assert!(result.text.contains(level), "{}", result.text);
    }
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
