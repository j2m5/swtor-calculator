//! Clarification answers are ordinary visible chat replies, never action payloads.
use super::{game_tools, language, validation, ChatMessage, ToolReport, TurnResult};
use serde_json::{json, Value};
use swtor_core::Catalog;

pub(super) fn filter_options(
    value: Option<&Value>,
    russian: bool,
    catalog: &Catalog,
) -> Vec<String> {
    swtor_core::alfe::clarification_options(
        value
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
        |text| language::matches(text, russian, catalog),
    )
}

pub(super) fn builtin(question: String, options: Vec<String>) -> TurnResult {
    let report = ToolReport {
        tool: "clarify".into(),
        arguments: json!({}),
        result: json!({"question":question,"options":options,"source":"calculator"}),
    };
    TurnResult {
        reports: vec![report],
        ..TurnResult::answer(question)
    }
}

fn valid_options(value: &Value) -> bool {
    value.as_array().is_some_and(|options| {
        !options.is_empty()
            && swtor_core::alfe::clarification_options(
                options.iter().filter_map(Value::as_str),
                |_| true,
            )
            .len()
                == options.len()
    })
}

/// A bounded marker for a real tool clarification with a freely phrased question.
/// This is conversational evidence only; permissions still come from user text.
pub(super) fn structured_question(visible: &str, facts: &str) -> bool {
    if facts.trim().is_empty() {
        return false;
    }
    serde_json::from_str::<Vec<Value>>(facts).is_ok_and(|reports| {
        reports.iter().any(|report| {
            report["tool"] == "clarify"
                && report["result"]["question"] == visible
                && valid_options(&report["result"]["options"])
        })
    })
}

pub(super) fn history_fact(answer: &str, reports: &[ToolReport]) -> Option<Value> {
    // These parsers intentionally compare the full visible question. Their
    // short exact replies work without adding any history marker.
    let strict_question = answer.starts_with("Which exact item should I buy")
        || answer.starts_with("Какой именно предмет купить")
        || answer.starts_with("How many copies of ")
        || answer.starts_with("Сколько экземпляров ")
        || answer.ends_with("Use this build?")
        || answer.ends_with("Собрать так?")
        || answer.starts_with("Should I assemble the ")
        || answer.starts_with("Собрать билд ");
    if strict_question
        || answer.trim().is_empty()
        || answer.len() > 1000
        || answer.contains("[Calculator results]")
        || reports.iter().any(|report| {
            matches!(
                report.tool.as_str(),
                "prepare_actions"
                    | "buy_items"
                    | "buy_requested_item"
                    | "prepare_requested_build"
                    | "save_build"
            ) && report.result.get("error").is_none()
        })
    {
        return None;
    }
    let report = reports.iter().rev().find(|report| {
        report.tool == "clarify"
            && report.result["question"] == answer
            && report.result["source"] != "calculator"
            && valid_options(&report.result["options"])
    })?;
    Some(json!({"tool":"clarify","result":{"question":answer,"options":report.result["options"]}}))
}

pub(super) fn offered_reply(content: &str, reply: &str) -> bool {
    let Some((visible, facts)) = content.split_once("\n[Calculator results] ") else {
        return false;
    };
    if !structured_question(visible, facts) {
        return false;
    }
    serde_json::from_str::<Vec<Value>>(facts).is_ok_and(|reports| {
        reports.iter().any(|report| {
            report["tool"] == "clarify"
                && report["result"]["question"] == visible
                && report["result"]["options"]
                    .as_array()
                    .is_some_and(|options| {
                        options.iter().any(|option| {
                            option.as_str().is_some_and(|option| {
                                game_tools::normalize_request(option) == reply
                            })
                        })
                    })
        })
    })
}

/// Add the report after language verification and fallback selection, so its
/// question always matches what the player actually sees. Preserve other facts.
pub(super) fn finish(
    mut turn: TurnResult,
    catalog: &Catalog,
    conversation: &[ChatMessage],
) -> TurnResult {
    if turn.character.is_some() || turn.save_name.is_some() || turn.ask_save_name {
        return turn;
    }
    let existing = turn
        .reports
        .iter()
        .rposition(|r| r.tool == "clarify" && r.result["question"].is_string());
    if existing.is_none() && !game_tools::is_clarification(&turn.text) {
        return turn;
    }
    let russian = language::russian(conversation);
    let text = &turn.text;
    let query = game_tools::without_preview_modifiers(&game_tools::request_text(conversation));
    let profiles = swtor_core::alfe::search_disciplines(&query);
    let mut builtin_options = None;
    let discipline_question = text.starts_with("Какую дисциплину использовать")
        || text.starts_with("Which discipline should I use");
    if discipline_question && profiles.len() > 1 && profiles.len() <= 6 {
        builtin_options = Some(
            profiles
                .iter()
                .map(|profile| {
                    if let Some((class, spec)) = profile.mentioned_side(&query) {
                        format!("{class} ({spec})")
                    } else {
                        profile.name.clone()
                    }
                })
                .collect::<Vec<_>>(),
        );
    }
    if let Some(Err(options)) = validation::named_purchase(&query, catalog) {
        if *text == super::named_buy::tie_question(&options, russian) {
            builtin_options = Some(options);
        }
    }
    if game_tools::gcd_question(conversation, russian).as_ref() == Some(text) {
        builtin_options = Some(if russian {
            vec!["ГКД 1,3".into(), "1,4".into()]
        } else {
            vec!["GCD 1.3".into(), "1.4".into()]
        });
    }
    if existing.is_none() && builtin_options.is_none() && !game_tools::is_clarification(text) {
        return turn;
    }
    let (mut options, calculator) = if let Some(options) = builtin_options {
        (
            filter_options(Some(&json!(options)), russian, catalog),
            true,
        )
    } else if let Some(index) = existing {
        (
            filter_options(turn.reports[index].result.get("options"), russian, catalog),
            turn.reports[index].result["source"] == "calculator",
        )
    } else {
        (vec![], false)
    };
    if !calculator {
        let original = game_tools::request_text(conversation);
        options.retain(|option| {
            !super::topic::unrelated_suggestion(option)
                && game_tools::option_fits_request(option, &original)
        });
    }
    if let Some(index) = existing {
        let report = &mut turn.reports[index];
        report.result["question"] = json!(turn.text);
        report.result["options"] = json!(options);
        if calculator {
            report.result["source"] = json!("calculator");
        }
    } else {
        let mut result = json!({"question":turn.text,"options":options});
        if calculator {
            result["source"] = json!("calculator");
        }
        turn.reports.push(ToolReport {
            tool: "clarify".into(),
            arguments: json!({}),
            result,
        });
    }
    turn
}
