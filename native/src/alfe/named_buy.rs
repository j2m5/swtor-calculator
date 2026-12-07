//! Closed full-title purchase path for small local models. Rust resolves and
//! validates the player's order; model output never broadens that order.
use super::{
    game_tools, validation, ChatMessage, ModelBackend, ProgressEvent, ToolReport, TurnResult,
};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use swtor_core::{alfe::GameAction, Catalog, Character};

pub(super) fn tie_question(options: &[String], russian: bool) -> String {
    let question = if russian {
        "Какой именно предмет купить"
    } else {
        "Which exact item should I buy"
    };
    if russian {
        format!("{question} — {}?", options.join(" или "))
    } else {
        format!("{question}, {}?", options.join(" or "))
    }
}

fn quantity_question(title: &str, russian: bool) -> String {
    if russian {
        format!("Сколько экземпляров {title} купить?")
    } else {
        format!("How many copies of {title} should I buy?")
    }
}

// Only numeric malformed counts (including signs/decimals) and explicit zero
// words enter this path. Modifiers such as 'only' or 'не' are never counts.
fn missing_quantity(
    conversation: &[ChatMessage],
    catalog: &Catalog,
) -> Option<(String, String, String)> {
    let scope = game_tools::Scope::from_conversation(conversation);
    if scope.allowed.len() != 1 || !scope.allowed.contains("buy") || scope.save {
        return None;
    }
    let text = game_tools::request_text(conversation);
    if text.contains(['?', '\n']) || validation::named_purchase(&text, catalog).is_some() {
        return None;
    }
    let names = super::catalog_names::full_names(&text, catalog);
    let [matched] = names.as_slice() else {
        return None;
    };
    if !text[matched.end..]
        .chars()
        .all(|c| c.is_whitespace() || c == '.' || c == '!')
    {
        return None;
    }
    let prefix = text[..matched.start].split_whitespace().collect::<Vec<_>>();
    let [command, count] = prefix.as_slice() else {
        return None;
    };
    if !["buy", "купи"].contains(command) {
        return None;
    }
    if !["zero", "ноль"].contains(count)
        && !(count.chars().any(|c| c.is_ascii_digit())
            && count
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.')))
    {
        return None;
    }
    if validation::OrderValidation::new(conversation)
        .unresolved_purchase(catalog)
        .as_deref()
        != Some("Clarify the exact purchase quantity before buying")
    {
        return None;
    }
    let title = text[matched.start..matched.end].to_owned();
    let canonical = super::catalog_names::candidates(catalog, matched.items.iter().copied())
        .join(if scope.russian { " или " } else { " or " });
    Some((
        (*command).to_owned(),
        title,
        quantity_question(&canonical, scope.russian),
    ))
}

fn supplied_quantity(conversation: &[ChatMessage], catalog: &Catalog) -> Option<Vec<ChatMessage>> {
    let last = conversation.len().checked_sub(1)?;
    let answer = &conversation[last];
    let question = conversation.get(last.checked_sub(1)?)?;
    if answer.role != "user"
        || question.role != "assistant"
        || answer.content.split_whitespace().count() != 1
    {
        return None;
    }
    let (command, title, expected) = missing_quantity(&conversation[..last - 1], catalog)?;
    if question.content != expected {
        return None;
    }
    let request = format!("{command} {} {title}", answer.content.trim());
    let _resolved = validation::named_purchase(&game_tools::normalize_request(&request), catalog)?;
    Some(vec![ChatMessage {
        role: "user".into(),
        content: request,
    }])
}

// Only an exact canonical answer to this path's own unresolved tie may replace
// its ambiguous title. Retain the original command and quantity verbatim.
fn selected_order(conversation: &[ChatMessage], catalog: &Catalog) -> Option<Vec<ChatMessage>> {
    let last = conversation.len().checked_sub(1)?;
    let answer = &conversation[last];
    if answer.role != "user" {
        return None;
    }
    let question = conversation.get(last.checked_sub(1)?)?;
    if question.role != "assistant" {
        return None;
    }
    let previous = conversation[..last - 1]
        .iter()
        .rposition(|message| message.role == "user")?;
    let prior = &conversation[..=previous];
    let text = game_tools::request_text(prior);
    let Err(options) = validation::named_purchase(&text, catalog)? else {
        return None;
    };
    let scope = game_tools::Scope::from_conversation(prior);
    if scope.allowed.len() != 1
        || !scope.allowed.contains("buy")
        || scope.save
        || question.content != tie_question(&options, scope.russian)
    {
        return None;
    }
    let selected = answer.content.trim().to_lowercase().replace('ё', "е");
    let canonical = options
        .iter()
        .find(|name| name.to_lowercase().replace('ё', "е") == selected)?;
    let names = super::catalog_names::full_names(&text, catalog);
    let [matched] = names.as_slice() else {
        return None;
    };
    let prefix = text[..matched.start].trim_end();
    Some(vec![ChatMessage {
        role: "user".into(),
        content: format!("{prefix} {canonical}"),
    }])
}

pub(super) fn run(
    backend: &mut impl ModelBackend,
    catalog: &Catalog,
    character: &Character,
    conversation: &[ChatMessage],
    cancel: &AtomicBool,
    progress: &mut impl FnMut(ProgressEvent),
) -> Option<Result<TurnResult, String>> {
    let reply_russian = super::language::russian(conversation);
    let stat_purchase = validation::clarified_stat_purchase(conversation, catalog);
    let selected =
        selected_order(conversation, catalog).or_else(|| supplied_quantity(conversation, catalog));
    let conversation = selected.as_deref().unwrap_or(conversation);
    let scope = game_tools::Scope::from_conversation(conversation);
    if scope.allowed.len() != 1 || !scope.allowed.contains("buy") || scope.save {
        return None;
    }
    if let Some((_, _, question)) = missing_quantity(conversation, catalog) {
        return Some(super::cancelled(cancel).map(|_| TurnResult {
            text: question,
            character: None,
            save_name: None,
            ask_save_name: false,
            reports: vec![],
        }));
    }
    let resolved = stat_purchase
        .map(Ok)
        .or_else(|| validation::bag_only_purchase(&game_tools::request_text(conversation), catalog))
        .or_else(|| validation::named_purchase(&game_tools::request_text(conversation), catalog))?;
    Some((|| {
        super::cancelled(cancel)?;
        let action = match resolved {
            Ok(action) => action,
            Err(options) => {
                return Ok(TurnResult {
                    text: tie_question(&options, reply_russian),
                    character: None,
                    save_name: None,
                    ask_save_name: false,
                    reports: vec![],
                });
            }
        };
        let GameAction::Buy { item, quantity } = action else {
            return Err("Expected an explicit purchase".into());
        };
        let actions = [GameAction::Buy { item, quantity }];
        scope.validate(&actions, catalog)?;
        let order = validation::OrderValidation::new(conversation);
        order.check(&actions, &[], character, catalog)?;
        order.finish(&actions, catalog)?;
        let name = &catalog.items[item].name;
        let tool_name = "buy_requested_item";
        let tool = json!({"type":"function","function":{
            "name":tool_name,
            "description":format!("Buy exactly {quantity} copies of {name}. The exact catalog identity and quantity have been validated by Rust. Call with {{}}."),
            "parameters":{"type":"object","properties":{},"additionalProperties":false}
        }});
        let messages = [
            super::system_message(format!("The player ordered {quantity} copies of {name}. Call {tool_name} with {{}}. /no_think")),
            json!({"role":"user","content":conversation.iter().rev().find(|m| m.role == "user").map(|m| m.content.as_str()).unwrap_or_default()}),
        ];
        progress(ProgressEvent(format!("Alfe: {tool_name}")));
        let source = super::grounded_source(backend, &messages, &tool, &json!({}), cancel)?;
        let prepared = swtor_core::alfe::prepare(catalog, character, &actions)?;
        super::cancelled(cancel)?;
        let text = if reply_russian {
            format!("Куплено {name} × {quantity} за {} кр.", prepared.cost)
        } else {
            format!("Bought {name} × {quantity} for {} credits.", prepared.cost)
        };
        let report = ToolReport {
            tool: tool_name.into(),
            arguments: json!({"item":item,"quantity":quantity}),
            result: json!({"source":source,"facts":prepared.facts,"cost":prepared.cost,"character":game_tools::snapshot(catalog,&prepared.character)}),
        };
        Ok(TurnResult {
            text: source.reply(text, reply_russian),
            character: Some(prepared.character),
            save_name: None,
            ask_save_name: false,
            reports: vec![report],
        })
    })())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::sync::atomic::Ordering;

    struct Script {
        reply: Result<Value, String>,
        cancel_on_reply: bool,
        calls: usize,
    }
    impl ModelBackend for Script {
        fn next(
            &mut self,
            _: &[Value],
            tools: &[Value],
            cancel: &AtomicBool,
        ) -> Result<Value, String> {
            self.calls += 1;
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0]["function"]["name"], "buy_requested_item");
            if self.cancel_on_reply {
                cancel.store(true, Ordering::Relaxed);
            }
            self.reply.clone()
        }
    }
    fn model() -> Script {
        Script {
            reply: Ok(json!({"role":"assistant","content":"Done"})),
            cancel_on_reply: false,
            calls: 0,
        }
    }
    fn catalog(names: &[&str]) -> Catalog {
        Catalog {
            items: names
                .iter()
                .map(|name| {
                    serde_json::from_value(json!({
            "name":name,"category":"augment","rating":300,"quality":"gold","icon":"","price":17
        })).unwrap()
                })
                .collect(),
        }
    }
    fn chat(text: &str) -> Vec<ChatMessage> {
        vec![ChatMessage {
            role: "user".into(),
            content: text.into(),
        }]
    }
    #[test]
    fn known_item_is_bought_once_when_the_model_is_overloaded() {
        let catalog = catalog(&["Advanced Accuracy Augment 74"]);
        let mut backend = model();
        backend.reply = Err("AI service HTTP 429 (1305)".into());
        let reply = run(
            &mut backend,
            &catalog,
            &Character::default(),
            &chat("Купи два Advanced Accuracy Augment 74"),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap()
        .unwrap();
        assert_eq!(backend.calls, 1);
        assert_eq!(reply.reports.len(), 1);
        assert_eq!(
            reply.reports[0].result["source"],
            "local_calculator_on_overload"
        );
        let after = reply.character.unwrap();
        assert_eq!(after.inventory.iter().flatten().count(), 2);
        assert_eq!(after.balance, Character::default().balance - 34);
    }

    #[test]
    fn buy_without_equipping_at_product_entrypoint_buys_exact_copies_into_bag() {
        let catalog = catalog(&["Advanced Accuracy Augment 74"]);
        for prompt in [
            "Buy two Advanced Accuracy Augment 74, do not equip them",
            "Buy two copies of Advanced Accuracy Augment 74, don't equip them",
            "Buy two Advanced Accuracy Augment 74, but do not equip them",
            "Buy two copies of catalog item 0, do not equip them",
            "Купи два Advanced Accuracy Augment 74, не надевай их",
            "Купи два экземпляра предмета каталога 0, не экипируй их",
            "Купи два экземпляра предмета с индексом 0, но не надевай их",
        ] {
            let before = Character::default();
            let mut backend = model();
            backend.reply = Ok(json!({"role":"assistant","content":""}));
            let result = super::super::run_with_backend(&mut backend, &catalog, &before, &chat(prompt), &AtomicBool::new(false), |_| {}).unwrap();
            let after = result.character.as_ref().expect(prompt);
            let copies = after.inventory.iter().flatten().collect::<Vec<_>>();
            assert_eq!(copies.len(), 2, "{prompt}: {}", result.text);
            assert!(copies.iter().all(|copy| copy.item == 0));
            assert_eq!(after.equipment, before.equipment);
            assert_eq!(after.modifications, before.modifications);
            assert_eq!(after.balance, before.balance - 34);
            assert!(result.text.contains("× 2"), "{prompt}: {}", result.text);
            assert_eq!(backend.calls, 1);
            assert_eq!(result.reports.len(), 1);
            assert_eq!(result.reports[0].tool, "buy_requested_item");
        }
    }

    #[test]
    fn no_equip_prohibition_keeps_builds_and_other_previews_read_only() {
        let catalog = catalog(&["Advanced Accuracy Augment 74"]);
        for prompt in [
            "Build Arsenal, do not equip anything",
            "Собери билд на мерка, не надевай ничего",
            "Buy two Advanced Accuracy Augment 74, just preview, do not equip them",
            "Купи два Advanced Accuracy Augment 74, только посмотреть результат, не надевай их",
            "Buy two Advanced Accuracy Augment 74, do not buy them, do not equip them",
        ] {
            let scope = game_tools::Scope::from_conversation(&chat(prompt));
            assert!(scope.validate(&[GameAction::Buy { item: 0, quantity: 2 }], &catalog).is_err(), "{prompt}");
        }
        for prompt in [
            "Buy two Advanced Accuracy Augment 74 and build Arsenal, do not equip them",
            "Купи два Advanced Accuracy Augment 74 и собери билд, не надевай их",
        ] {
            let history = chat(prompt);
            let scope = game_tools::Scope::from_conversation(&history);
            let assemble = GameAction::Assemble { request: swtor_core::alfe::BuildRequest::for_discipline("Arsenal/Gunnery") };
            assert!(scope.validate(&[assemble], &catalog).is_err(), "{prompt}");
            let buy = GameAction::Buy { item: 0, quantity: 2 };
            assert!(validation::OrderValidation::new(&history).check(&[buy], &[], &Character::default(), &catalog).is_err(), "{prompt}");
        }
    }

    #[test]
    fn explicit_named_buy_corrects_typos_and_reports_canonical_quantity_and_cost() {
        let catalog = catalog(&[
            "Advanced Accuracy Augment 74",
            "Advanced Accuracy Augment 73",
        ]);
        for (text, russian) in [
            ("buy two Advanced Accuraccy Augmnt 74", false),
            ("купи два Advanced Accuraccy Augmnt 74", true),
            ("buy two Advanced Accuracy Augment 74", false),
            ("купи два Advanced Accuracy Augment 74", true),
        ] {
            let initial = Character::default();
            let before = initial.clone();
            let mut backend = model();
            let result = run(
                &mut backend,
                &catalog,
                &initial,
                &chat(text),
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .unwrap()
            .unwrap();
            assert_eq!(backend.calls, 1);
            let after = result.character.unwrap();
            assert_eq!(initial, before);
            assert_eq!(
                after
                    .inventory
                    .iter()
                    .flatten()
                    .filter(|owned| owned.item == 0)
                    .count(),
                2
            );
            assert_eq!(after.balance, initial.balance - 34);
            assert_eq!(after.equipment, initial.equipment);
            assert_eq!(after.modifications, initial.modifications);
            assert_eq!(result.reports[0].arguments, json!({"item":0,"quantity":2}));
            assert_eq!(result.reports[0].result["cost"], 34);
            assert_eq!(
                result.reports[0].result["source"],
                "validated_explicit_command"
            );
            assert!(result.text.contains("Advanced Accuracy Augment 74 × 2"));
            assert!(result.text.contains("34"));
            assert!(result.text.starts_with(if russian {
                "Куплено "
            } else {
                "Bought "
            }));
            assert!(result.save_name.is_none() && !result.ask_save_name);
        }
    }
    #[test]
    fn explicit_named_buy_ties_ask_before_model_or_actions() {
        let catalog = catalog(&["Advanced Blast Augment 74", "Advanced Blest Augment 74"]);
        for (text, russian) in [
            ("buy two Advanced Blist Augment 74", false),
            ("купи два Advanced Blist Augment 74", true),
        ] {
            let mut backend = model();
            let initial = Character::default();
            let before = initial.clone();
            let result = run(
                &mut backend,
                &catalog,
                &initial,
                &chat(text),
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .unwrap()
            .unwrap();
            assert_eq!(initial, before);
            assert_eq!(backend.calls, 0);
            assert!(result.character.is_none() && result.reports.is_empty());
            assert!(result.text.contains("Advanced Blast Augment 74"));
            assert!(result.text.contains("Advanced Blest Augment 74"));
            assert!(result
                .text
                .contains(if russian { "Какой" } else { "Which" }));
            assert!(game_tools::is_clarification(&result.text));
        }
    }
    #[test]
    fn explicit_named_buy_canonical_tie_answer_retains_quantity() {
        let catalog = catalog(&["Advanced Blast Augment 74", "Advanced Blest Augment 74"]);
        for (prompt, quantity) in [
            ("buy two Advanced Blist Augment 74", 2),
            ("купи два Advanced Blist Augment 74", 2),
            ("buy Advanced Blist Augment 74", 1),
            ("купи Advanced Blist Augment 74", 1),
        ] {
            let mut backend = model();
            let initial = Character::default();
            let mut conversation = chat(prompt);
            let question = run(
                &mut backend,
                &catalog,
                &initial,
                &conversation,
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .unwrap()
            .unwrap();
            conversation.push(ChatMessage {
                role: "assistant".into(),
                content: question.text,
            });
            conversation.push(ChatMessage {
                role: "user".into(),
                content: "Advanced Blest Augment 74".into(),
            });
            let selected = run(
                &mut backend,
                &catalog,
                &initial,
                &conversation,
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                selected.reports[0].arguments,
                json!({"item":1,"quantity":quantity})
            );
            assert_eq!(
                selected.character.unwrap().balance,
                initial.balance - 17 * quantity
            );
            assert_eq!(backend.calls, 1);
            // Unoffered names and added commands cannot select a tie silently.
            for answer in [
                "Advanced Blast Augment 73",
                "Advanced Blest Augment 74 and equip",
                "Advanced Blist Augment 74",
            ] {
                conversation.last_mut().unwrap().content = answer.into();
                assert!(selected_order(&conversation, &catalog).is_none());
            }
        }
    }
    #[test]
    fn malformed_quantity_questions_preserve_item_for_standalone_count_answer() {
        let catalog = catalog(&["Advanced Accuracy Augment 74"]);
        for (command, answer) in [("купи", "два"), ("buy", "two")] {
            let initial = Character::default();
            let mut backend = model();
            let mut conversation = chat(&format!("{command} 0 Advanced Accuraccy Augmnt 74"));
            let question = run(
                &mut backend,
                &catalog,
                &initial,
                &conversation,
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .expect("quantity clarification")
            .unwrap();
            assert!(question.character.is_none() && question.reports.is_empty());
            assert!(game_tools::is_clarification(&question.text));
            assert_eq!(backend.calls, 0);
            conversation.push(ChatMessage {
                role: "assistant".into(),
                content: question.text,
            });
            conversation.push(ChatMessage {
                role: "user".into(),
                content: answer.into(),
            });
            let result = run(
                &mut backend,
                &catalog,
                &initial,
                &conversation,
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .expect("resolved count")
            .unwrap();
            assert_eq!(result.reports[0].arguments, json!({"item":0,"quantity":2}));
            assert_eq!(result.character.unwrap().balance, initial.balance - 34);
            assert_eq!(backend.calls, 1);
        }
        for invalid in [
            "купи только Advanced Accuracy Augment 74",
            "купи не Advanced Accuracy Augment 74",
            "buy only Advanced Accuracy Augment 74",
            "buy 0 Advanced Accuracy Augment 74 rating 344",
            "buy 0 Advanced Accuracy Augment 74 and equip",
        ] {
            let mut conversation = chat(invalid);
            assert!(
                missing_quantity(&conversation, &catalog).is_none(),
                "{invalid}"
            );
            conversation.push(ChatMessage {
                role: "assistant".into(),
                content: quantity_question(
                    "Advanced Accuracy Augment 74",
                    invalid.starts_with("купи"),
                ),
            });
            conversation.push(ChatMessage {
                role: "user".into(),
                content: "two".into(),
            });
            assert!(
                supplied_quantity(&conversation, &catalog).is_none(),
                "{invalid}"
            );
        }
    }
    #[test]
    fn explicit_named_buy_preserves_state_on_backend_error_cancel_and_prepare_error() {
        let catalog = catalog(&["Advanced Accuracy Augment 74"]);
        for scenario in 0..4 {
            let mut backend = model();
            let mut initial = Character::default();
            if scenario == 0 {
                backend.reply = Err("connection failed".into());
            }
            if scenario == 1 {
                backend.cancel_on_reply = true;
            }
            if scenario == 3 {
                initial.balance = 17;
            }
            let before = initial.clone();
            let cancel = AtomicBool::new(scenario == 2);
            let error = run(
                &mut backend,
                &catalog,
                &initial,
                &chat("buy two Advanced Accuracy Augment 74"),
                &cancel,
                &mut |_| {},
            )
            .unwrap()
            .unwrap_err();
            assert_eq!(initial, before);
            if scenario == 0 {
                assert_eq!(error, "connection failed");
            }
            if scenario == 1 || scenario == 2 {
                assert!(error.contains("cancel"));
            }
            if scenario == 2 {
                assert_eq!(backend.calls, 0);
            }
        }
    }
    #[test]
    fn explicit_named_buy_does_not_intercept_other_scopes_or_constraints() {
        let catalog = catalog(&["Advanced Accuracy Augment 74"]);
        for text in [
            "buy two Advanced Accuracy Augment 74 and equip",
            "buy two Advanced Accuracy Augment 74 and save",
            "should I buy two Advanced Accuracy Augment 74?",
            "buy two Advanced Accuracy Augment 74 rating 344",
            "Preview buying two Advanced Accuracy Augment 74, do not equip them",
            "Buy two Advanced Accuracy Augment 74, just preview, do not equip them",
            "Buy two Advanced Accuracy Augment 74, do not buy them, do not equip them",
            "Buy two Advanced Accuracy Augment 74 and install them, do not equip them",
            "Buy two copies of catalog item 999, do not equip them",
            "Buy -2 copies of catalog item 0, do not equip them",
            "Buy +2 Advanced Accuracy Augment 74, do not equip them",
            "Buy 2.5 copies of catalog item 0, do not equip them",
            "Buy two copies of catalog item -0, do not equip them",
            "Buy two copies of catalog item +0, do not equip them",
            "Купи два Advanced Accuracy Augment 74, ничего не меняй, не надевай их",
            "Купи два Advanced Accuracy Augment 74 и сохрани билд, не надевай их",
            "Не покупай два Advanced Accuracy Augment 74, не надевай их",
        ] {
            let mut backend = model();
            assert!(
                run(
                    &mut backend,
                    &catalog,
                    &Character::default(),
                    &chat(text),
                    &AtomicBool::new(false),
                    &mut |_| {}
                )
                .is_none(),
                "{text}"
            );
            assert_eq!(backend.calls, 0);
        }
    }

    #[test]
    fn stat_item_clarification_continues_only_the_explicit_purchase() {
        let mut catalog = catalog(&["Critical item A", "Critical item B", "Accuracy item"]);
        catalog.items[0].stats.critical = 1;
        catalog.items[1].stats.critical = 1;
        catalog.items[2].stats.accuracy = 1;
        for (request, question, answer, item) in [
            (
                "Купи два на крит",
                "Какой именно предмет на крит купить?",
                "Предмет с индексом 1",
                1,
            ),
            (
                "Buy two critical items",
                "Which item should I buy?",
                "Catalog item 0",
                0,
            ),
        ] {
            let mut conversation = chat(request);
            conversation.push(ChatMessage {
                role: "assistant".into(),
                content: question.into(),
            });
            conversation.push(ChatMessage {
                role: "user".into(),
                content: answer.into(),
            });
            let mut backend = model();
            backend.reply = Ok(json!({"role":"assistant","content":""}));
            let result = run(
                &mut backend,
                &catalog,
                &Character::default(),
                &conversation,
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .expect("bounded stat purchase continuation")
            .unwrap();
            let character = result.character.unwrap();
            assert_eq!(backend.calls, 1);
            assert_eq!(
                character
                    .inventory
                    .iter()
                    .flatten()
                    .filter(|owned| owned.item == item)
                    .count(),
                2
            );
            assert_eq!(character.inventory.iter().flatten().count(), 2);
            assert_eq!(
                result.reports[0].arguments,
                json!({"item":item,"quantity":2})
            );
        }

        for (request, question, answer) in [
            (
                "Купи два на крит",
                "Какой именно предмет на крит купить?",
                "Предмет с индексом 2",
            ),
            (
                "Купи два на крит",
                "Какой именно предмет на крит купить?",
                "Предмет с индексом -1",
            ),
            (
                "Купи два на крит рейтинг 344",
                "Какой именно предмет на крит купить?",
                "Предмет с индексом 1",
            ),
            (
                "buy -2 critical",
                "Which critical item should I buy?",
                "Catalog item 1",
            ),
            (
                "buy two noncritical",
                "Which noncritical item should I buy?",
                "Catalog item 1",
            ),
            (
                "Стоит ли купить два на крит?",
                "Какой именно предмет на крит купить?",
                "Предмет с индексом 1",
            ),
            (
                "Купи два на крит",
                "Куплено. Какой именно предмет на крит купить?",
                "Предмет с индексом 1",
            ),
        ] {
            let mut conversation = chat(request);
            conversation.push(ChatMessage {
                role: "assistant".into(),
                content: question.into(),
            });
            conversation.push(ChatMessage {
                role: "user".into(),
                content: answer.into(),
            });
            let mut backend = model();
            assert!(
                run(
                    &mut backend,
                    &catalog,
                    &Character::default(),
                    &conversation,
                    &AtomicBool::new(false),
                    &mut |_| {},
                )
                .is_none(),
                "{request} / {question} / {answer}"
            );
            assert_eq!(backend.calls, 0);
        }

        let mut conversation = chat("old unrelated request");
        conversation.extend([
            ChatMessage {
                role: "assistant".into(),
                content: "Old response.".into(),
            },
            ChatMessage {
                role: "user".into(),
                content: "Купи два на крит".into(),
            },
            ChatMessage {
                role: "assistant".into(),
                content: "Какой именно предмет на крит купить?".into(),
            },
            ChatMessage {
                role: "user".into(),
                content: "Предмет с индексом 1".into(),
            },
        ]);
        let mut backend = model();
        backend.reply = Ok(json!({"role":"assistant","content":""}));
        assert!(run(
            &mut backend,
            &catalog,
            &Character::default(),
            &conversation,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap()
        .is_ok());

        let stale = vec![
            ChatMessage {
                role: "user".into(),
                content: "Купи два на крит".into(),
            },
            ChatMessage {
                role: "assistant".into(),
                content: "Какой именно предмет на крит купить?".into(),
            },
            ChatMessage {
                role: "user".into(),
                content: "Предмет с индексом 1".into(),
            },
            ChatMessage {
                role: "assistant".into(),
                content: "Куплено.".into(),
            },
            ChatMessage {
                role: "user".into(),
                content: "Предмет с индексом 1".into(),
            },
        ];
        let mut backend = model();
        assert!(run(
            &mut backend,
            &catalog,
            &Character::default(),
            &stale,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .is_none());
        assert_eq!(backend.calls, 0);
    }
}
