use super::*;
use swtor_core::alfe::{Augments, BuildRequest, GcdTarget, GuildBonus};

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
