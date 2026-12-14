//! Alfe model runtime. The caller publishes a returned draft at most once.
#[path = "alfe/provider.rs"]
pub mod provider;
#[path = "alfe/device.rs"]
mod device;
#[path = "alfe/hosted.rs"]
mod hosted;
pub(crate) use hosted::{fetch_quota, Quota};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};
use swtor_core::{Catalog, Character};
#[path = "alfe/catalog_names.rs"]
mod catalog_names;
#[path = "alfe/build_choices.rs"]
mod build_choices;
#[path = "alfe/entity_helmet.rs"]
mod entity_helmet;
#[path = "alfe/build_dialogue.rs"]
mod build_dialogue;
pub(crate) use build_dialogue::BuildContext;
#[path = "alfe/clarification.rs"]
mod clarification;
#[path = "alfe/topic.rs"]
mod topic;
#[path = "alfe/theory_facts.rs"]
mod theory_facts;
#[path = "alfe/stim_preview.rs"]
mod stim_preview;
#[path = "alfe/item_facts.rs"]
mod item_facts;
#[path = "alfe/bonuses.rs"]
mod bonuses;
#[path = "alfe/diagnostics.rs"]
pub(crate) mod diagnostics;
#[path = "alfe/game_tools.rs"]
mod game_tools;
#[path = "alfe/glossary.rs"]
mod glossary;
#[path = "alfe/language.rs"]
pub(crate) mod language;
#[path = "alfe/named_buy.rs"]
mod named_buy;
#[path = "alfe/rating_offer.rs"]
mod rating_offer;
#[path = "alfe/refit_intent.rs"]
mod refit_intent;
#[path = "alfe/refit.rs"]
mod refit;
#[path = "alfe/advice.rs"]
pub(crate) mod advice;
pub(crate) use refit::{pending_refit, refit_choice};
#[path = "alfe/ratings.rs"]
mod ratings;
#[path = "alfe/reply_text.rs"]
mod reply_text;
#[path = "alfe/save.rs"]
mod save;
#[path = "alfe/validation.rs"]
mod validation;

#[path = "alfe/settings.rs"]
mod settings;
pub use settings::ProviderConfig;

fn system_message(task: impl std::fmt::Display) -> Value {
    let skill = include_str!("../skills/swtor-gear/SKILL.md").trim();
    json!({"role": "system", "content": format!("{skill}\n\n## Current task\n\n{task}")})
}

fn cloud_model(name: &str) -> bool {
    name.to_ascii_lowercase().contains("cloud")
}
fn local_model_help() -> String {
    "No local tool-capable model is available. Ollama cloud models are not used. Configure an already installed local model with ALFE_MODEL and ALFE_BASE_URL (for example http://127.0.0.1:11434/v1), or a local llama.cpp server. No model was downloaded.".into()
}

struct HttpBackend {
    config: ProviderConfig,
    model: String,
    hosted: Option<hosted::Client>,
}
impl HttpBackend {
    fn connect(config: &ProviderConfig, cancel: &AtomicBool) -> Result<Self, String> {
        cancelled(cancel)?;
        if config.base_url.is_empty() {
            return Err("AI service invalid development endpoint".into());
        }
        if config.is_hosted() {
            let model = String::new();
            return Ok(Self {
                config: config.clone(),
                model,
                hosted: Some(hosted::Client::connect(config)?),
            });
        }
        provider::validate_base(&config.base_url)?;
        if config.model.as_deref().is_some_and(cloud_model) {
            return Err(local_model_help());
        }
        let models = if config.model.is_none() {
            Some(provider::request(
                &config.base_url,
                "/models",
                None,
                cancel,
                config.timeout_ms,
            )?)
        } else {
            None
        };
        let model = config
            .model
            .clone()
            .or_else(|| {
                models
                    .as_ref()?
                    .get("data")?
                    .as_array()?
                    .iter()
                    .filter_map(|m| m["id"].as_str())
                    .find(|m| !cloud_model(m))
                    .map(str::to_owned)
            })
            .ok_or_else(local_model_help)?;
        // Ollama can expose a cloud proxy through a loopback URL. Inspect its
        // own metadata before submitting any conversation, including aliases.
        let is_ollama = config.base_url.contains(":11434")
            || models
                .as_ref()
                .and_then(|m| m["data"].as_array())
                .is_some_and(|models| models.iter().any(|m| m["owned_by"] == "ollama"));
        if is_ollama {
            let root = config
                .base_url
                .trim_end_matches('/')
                .trim_end_matches("/v1");
            let show = provider::request(
                root,
                "/api/show",
                Some(&json!({"model":model})),
                cancel,
                config.timeout_ms,
            )?;
            if has_remote_metadata(&show) {
                return Err(local_model_help());
            }
        }
        Ok(Self {
            config: config.clone(),
            model,
            hosted: None,
        })
    }
}
fn has_remote_metadata(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, value)| {
            ((key == "remote_host" || key == "remote_model")
                && value.as_str().is_some_and(|s| !s.is_empty()))
                || has_remote_metadata(value)
        }),
        Value::Array(values) => values.iter().any(has_remote_metadata),
        _ => false,
    }
}
impl HttpBackend {
    fn completion(
        &mut self,
        messages: &[Value],
        tools: &[Value],
        cancel: &AtomicBool,
        retry_overload: bool,
    ) -> Result<Value, String> {
        let mut payload = json!({
            "model": self.model, "messages": messages, "stream": false,
            "temperature": 0.1, "max_tokens": 4096
        });
        if !tools.is_empty() {
            payload["tools"] = json!(tools);
            payload["tool_choice"] = json!("auto");
        }
        let response = match &self.hosted {
            Some(hosted) if !retry_overload => hosted.complete_once(&payload, cancel)?,
            Some(hosted) => hosted.complete(&payload, cancel)?,
            None => provider::request(
                &self.config.base_url,
                "/chat/completions",
                Some(&payload),
                cancel,
                self.config.timeout_ms,
            )?,
        };
        let choice = response
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .ok_or("Model response has no choices")?;
        if matches!(
            choice["finish_reason"].as_str(),
            Some("length" | "content_filter")
        ) {
            return Err("Model response was interrupted; no changes were applied.".into());
        }
        choice
            .get("message")
            .filter(|v| v["role"] == "assistant")
            .cloned()
            .ok_or_else(|| "Model response has no assistant message".into())
    }
}

impl ModelBackend for HttpBackend {
    fn next(
        &mut self,
        messages: &[Value],
        tools: &[Value],
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        self.completion(messages, tools, cancel, true)
    }

    fn confirm_grounded(
        &mut self,
        messages: &[Value],
        tool: &Value,
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        self.completion(messages, std::slice::from_ref(tool), cancel, false)
    }
}

#[cfg(test)]
pub fn run(
    config: &ProviderConfig,
    catalog: &Catalog,
    character: &Character,
    conversation: &[ChatMessage],
    cancel: &AtomicBool,
    progress: impl FnMut(ProgressEvent),
) -> Result<TurnResult, String> {
    run_with_context(config, catalog, character, conversation, &BuildContext::default(), cancel, progress)
}

pub(crate) fn run_with_context(
    config: &ProviderConfig, catalog: &Catalog, character: &Character,
    conversation: &[ChatMessage], context: &BuildContext, cancel: &AtomicBool,
    progress: impl FnMut(ProgressEvent),
) -> Result<TurnResult, String> {
    scoped_turn(catalog, character, conversation, context, cancel, |messages, upgrade| {
        if let Some((order, apply)) = upgrade {
            let mut backend = HttpBackend::connect(config, cancel)?;
            return refit::run(&mut backend, catalog, character, messages, order, apply, cancel, progress);
        }
        run_inner(config, catalog, character, messages, context, cancel, progress)
    })
}

fn scoped_turn(
    catalog: &Catalog,
    character: &Character,
    conversation: &[ChatMessage],
    context: &BuildContext,
    cancel: &AtomicBool,
    execute: impl FnOnce(&[ChatMessage], Option<(refit::Order, bool)>) -> Result<TurnResult, String>,
) -> Result<TurnResult, String> {
    cancelled(cancel)?;
    if conversation.last().is_none_or(|m| m.role != "user") {
        return Err("A user message is required".into());
    }
    if conversation.len() > 200
        || conversation.iter().map(|m| m.content.len()).sum::<usize>() > 512 * 1024
    {
        return Err("Conversation is too long; start a new chat.".into());
    }
    if let Some(answer) = topic::augment_catalog_topic(catalog, conversation, context.has_pending()) {
        return Ok(TurnResult::answer(answer));
    }
    let mut narrowed;
    if context.has_pending() || context.restores_rebuild(&conversation.last().unwrap().content) {
        if let Some(reply) = build_dialogue::route(context, catalog, character, conversation, cancel) {
            return reply;
        }
    }
    let (messages, note) = match topic::assess_with_advice(catalog, conversation, !context.advice.receipts.is_empty()) {
        topic::Decision::Answer(text) => return Ok(TurnResult::answer(text)),
        topic::Decision::Clarify { question, options } => {
            return Ok(clarification::builtin(question, options));
        }
        topic::Decision::Continue => (conversation, None),
        topic::Decision::Partial { prompt, note } => {
            narrowed = conversation.to_vec();
            narrowed.last_mut().unwrap().content = prompt;
            (narrowed.as_slice(), Some(note))
        }
    };
    if let Some(reply) = advice::route(&context.advice, catalog, character, messages, cancel) {
        return reply.map(|mut reply| {
            if let Some(note) = note { add_scope_note(&mut reply, note, messages); }
            reply
        });
    }
    if let Some(reply) = build_dialogue::route(context, catalog, character, messages, cancel) {
        return reply.map(|mut reply| {
            if let Some(note) = note { add_scope_note(&mut reply, note, messages); }
            reply
        });
    }
    // An unrelated message closes the pending build question. Do not replay
    // its original equip command into the model's permission calculation.
    let messages = if context.has_pending() { &messages[messages.len() - 1..] } else { messages };
    let full_order = build_dialogue::initial(catalog, messages).is_some();
    let intent = if full_order { refit_intent::Intent::Other } else { refit_intent::parse(catalog, character, messages) };
    let mut reply = match intent {
        refit_intent::Intent::Other => {
            let local = (!full_order).then(|| {
                (!advice::references_option(messages, &context.advice)).then(||stim_preview::answer(catalog, character, messages, context)).flatten()
                    .or_else(|| (!advice::owned_reference(messages,character)).then(||item_facts::answer(catalog, character, messages)).flatten())
            }).flatten().or_else(|| {
                note.as_ref()?;
                let scope = game_tools::Scope::from_conversation(messages);
                if !scope.allowed.is_empty() || scope.save || explicit_build_advice(messages) {
                    return None;
                }
                theory_facts::answer(catalog, character, messages, &[]).map(TurnResult::answer)
            });
            let reply = match local {
                Some(reply) => reply,
                None => execute(messages, None)?,
            };
            clarification::finish(reply, catalog, messages)
        }
        refit_intent::Intent::Cancelled => TurnResult::answer(if language::russian(messages) {
            "Оставляю текущую экипировку."
        } else {
            "Keeping your current gear."
        }.into()),
        _ if character.equipment.iter().all(Option::is_none) => {
            TurnResult::answer(if language::russian(messages) {
                "Сейчас на персонаже нет экипировки для досборки. Надень предметы, загрузи сохранённый билд или попроси меня собрать новый билд с нуля."
            } else {
                "Your character has no equipped gear to improve. Equip some items, load a saved build, or ask me to put together a new build from scratch."
            }.into())
        }
        refit_intent::Intent::Clarify { question, options } => clarification::builtin(question, options),
        refit_intent::Intent::Plan { mut request, locked, cheapest, apply } => {
            request.entity_helmet = request.entity_helmet.or_else(|| context.refit_helmet(&request.discipline));
            if let Some(active) = context.active_request(catalog, character).filter(|r| r.discipline == request.discipline) {
                request.gcd = request.gcd.or(active.gcd);
                request.lightning_alacrity = request.lightning_alacrity.or(active.lightning_alacrity);
            }
            let order = refit::Order { request, locked, cheapest };
            execute(messages, Some((order, apply)))?
        }
    };
    cancelled(cancel)?;
    if !reply.reports.iter().any(|r| r.tool == "build_choices_completed") {
        if let Some(draft) = build_dialogue::initial(catalog, messages).filter(|d| d.to_request().is_ok()) {
            if (reply.character.is_some() || draft.mode == build_choices::BuildMode::Preview)
                && reply.reports.iter().any(|r| matches!(r.tool.as_str(), "prepare_requested_build" | "simulate_requested_build" | "prepare_actions" | "simulate")
                && r.result.get("error").is_none()
                && r.result["facts"].as_array().is_some_and(|facts| facts.iter().any(|f| f["action"] == "assemble"))) {
                reply.reports.push(build_dialogue::completed(draft));
            }
        }
    }
    if let Some(note) = note {
        add_scope_note(&mut reply, note, messages);
    }
    Ok(reply)
}

fn add_scope_note(reply: &mut TurnResult, note: String, messages: &[ChatMessage]) {
    let question = reply.text.clone();
    reply.text = format!("{question}\n\n{note}");
    for report in &mut reply.reports {
        if matches!(report.tool.as_str(), "clarify" | "build_choices_state") && report.result["question"] == question {
            report.result["question"] = json!(reply.text);
        }
    }
    reply.reports.push(ToolReport { tool: "theorycraft_scope".into(), arguments: json!({"request":messages.last().unwrap().content}), result: json!({"note":note}) });
}

pub(crate) fn scope_history(
    prompt: &str,
    answer: &str,
    reports: &mut [ToolReport],
) -> (String, String) {
    let annotation = reports
        .iter()
        .find(|r| r.tool == "theorycraft_scope" && r.result.get("error").is_none())
        .and_then(|r| {
            Some((
                r.arguments["request"].as_str()?.to_owned(),
                r.result["note"].as_str()?,
            ))
        });
    if let Some((request, note)) = annotation {
        if let Some((base, receipt)) = answer.rsplit_once(&format!("\n\n{note}")) {
            let content = format!("{base}{receipt}");
            for report in reports {
                if report.tool == "clarify" && report.result["question"] == answer {
                    report.result["question"] = json!(content);
                }
            }
            return (request, content);
        }
    }
    (prompt.to_owned(), answer.to_owned())
}

fn run_inner(
    config: &ProviderConfig,
    catalog: &Catalog,
    character: &Character,
    conversation: &[ChatMessage],
    context: &BuildContext,
    cancel: &AtomicBool,
    mut progress: impl FnMut(ProgressEvent),
) -> Result<TurnResult, String> {
    if let Some(message) = conversation.last().filter(|m| m.role == "user") {
        if let Some(reply) = save::current_build(&message.content)? {
            cancelled(cancel)?;
            return Ok(reply);
        }
    }
    if let Some(question) = game_tools::pending_build_nudge(conversation, language::russian(conversation)) {
        cancelled(cancel)?;
        return Ok(TurnResult::answer(question));
    }
    if let [.., question, reply] = conversation {
        if question.role == "assistant"
            && reply.role == "user"
            && game_tools::is_clarification(&question.content)
            && game_tools::declines_request(&reply.content.to_lowercase())
        {
            cancelled(cancel)?;
            let russian = language::russian(conversation);
            return Ok(TurnResult::answer(if russian {
                "Хорошо, отменил запрос.".into()
            } else {
                "Request cancelled.".into()
            }));
        }
    }
    if let Some(reply) = conversation
        .last()
        .filter(|m| m.role == "user")
        .and_then(|m| glossary::answer(&m.content))
    {
        cancelled(cancel)?;
        return Ok(TurnResult::answer(reply));
    }
    let russian = language::russian(conversation);
    let typed_build = build_dialogue::initial(catalog, conversation).and_then(|draft| draft.to_request().ok());
    if let Some(question) = typed_build.is_none().then(|| game_tools::gcd_question(conversation, russian)).flatten() {
        cancelled(cancel)?;
        return Ok(TurnResult::answer(question));
    }
    let scope = game_tools::Scope::from_conversation(conversation);
    if typed_build.is_none() && ((scope.allowed.len() == 1 && scope.allowed.contains("assemble"))
        || explicit_build_advice(conversation))
    {
        let query = game_tools::request_text(conversation);
        let query = game_tools::without_preview_modifiers(&query);
        if ratings::split_error(&query) {
            cancelled(cancel)?;
            return Ok(TurnResult::answer(game_tools::split_question(scope.russian).into()));
        }
        let named_set = ratings::parse(&query)
            .ok()
            .filter(|r| r.kalikoran_family.is_some());
        let terms = named_set.as_ref().map_or(query.as_str(), |r| r.residual.as_str());
        let options = swtor_core::alfe::search_disciplines(terms);
        if let (Some(ratings), [profile]) = (&named_set, options.as_slice()) {
            if let Some(note) = ratings.family_note(profile, scope.russian) {
                return Ok(TurnResult::answer(note));
            }
        }
        let revision_without_profile =
            options.is_empty() && ratings::BuildUpdate::from_prompt(&query).is_some();
        if options.is_empty()
            && (revision_without_profile || swtor_core::alfe::needs_discipline_class(&query))
        {
            cancelled(cancel)?;
            let question = match (revision_without_profile, scope.russian) {
                (true, true) => "Для какой дисциплины пересобрать билд?",
                (true, false) => "Which discipline should I rebuild for?",
                (false, true) => "Для какого класса собрать билд?",
                (false, false) => "Which class should I build for?",
            };
            return Ok(TurnResult::answer(question.into()));
        }
        if options.len() > 1 {
            cancelled(cancel)?;
            return Ok(TurnResult {
                text: game_tools::discipline_question(&options, &query, scope.russian),
                character: None,
                save_name: None,
                ask_save_name: false,
                reports: vec![],
            });
        }
    }
    progress(ProgressEvent(match (config.is_hosted(), russian) {
        (true, true) => "Подключение к сервису…",
        (true, false) => "Connecting to the service…",
        (false, true) => "Подключение к локальной модели…",
        (false, false) => "Connecting to the local model…",
    }.into()));
    let mut backend = HttpBackend::connect(config, cancel)?;
    if let Some(message) = conversation.iter().rev().find(|m| m.role == "user") {
        let prompt = message.content.trim().to_lowercase();
        let check = match prompt.trim_end_matches(['.', '!', '?']).trim_end() {
            "проверка связи" | "тест связи" | "тест" => Some(true),
            "connection test" | "ping" | "test" => Some(false),
            _ => None,
        };
        if let Some(russian) = check {
            let reply = backend.next(
                &[system_message("This is a connection test. Reply with OK."), json!({"role":"user","content":"Reply with OK. /no_think"})],
                &[],
                cancel,
            )?;
            cancelled(cancel)?;
            if reply["content"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                return Err(if russian {
                    "Сервер доступен, но модель вернула пустой ответ."
                } else {
                    "The server is reachable, but the model returned an empty reply."
                }
                .into());
            }
            return Ok(TurnResult {
                text: match (config.is_hosted(), russian) {
                    (true, true) => "Alfe на связи.".into(),
                    (true, false) => "Alfe is connected.".into(),
                    (false, true) => format!("На связи. Отвечает локальная модель {}.", backend.model),
                    (false, false) => format!("Connected. Local model {} responded.", backend.model),
                },
                character: None,
                save_name: None,
                ask_save_name: false,
                reports: vec![],
            });
        }
    }
    if let Some(reply) = rating_offer_reply(catalog, conversation, cancel)? {
        return Ok(reply);
    }
    if let Some(draft) = build_dialogue::initial(catalog, conversation) {
        if let Ok(request) = draft.to_request() {
            return run_grounded_build(&mut backend, catalog, character, conversation, request,
                draft.mode == build_choices::BuildMode::Preview, cancel, progress);
        }
    }
    if let Some(request) = game_tools::grounded_build(conversation) {
        return run_grounded_build(
            &mut backend,
            catalog,
            character,
            conversation,
            request,
            false,
            cancel,
            progress,
        );
    }
    if let Some(request) = grounded_build_advice(conversation) {
        return run_grounded_build(
            &mut backend,
            catalog,
            character,
            conversation,
            request,
            true,
            cancel,
            progress,
        );
    }
    if let Some(purchase) = named_buy::run(
        &mut backend,
        catalog,
        character,
        conversation,
        cancel,
        &mut progress,
    ) {
        return purchase;
    }
    if snapshot_question(conversation) {
        progress(ProgressEvent("Alfe: read_character".into()));
        let current = game_tools::snapshot(catalog, character);
        let tool = json!({"type":"function","function":{"name":"read_character","description":"Read the player's actual current character stats. Call with no arguments.","parameters":{"type":"object","properties":{},"additionalProperties":false}}});
        let latest = conversation
            .iter()
            .rev()
            .find(|m| m.role == "user")
            .unwrap();
        let messages = [
            system_message("Call read_character with {} for the actual current character stats."),
            json!({"role":"user","content":latest.content}),
        ];
        let source = grounded_source(&mut backend, &messages, &tool, &json!({}), cancel)?;
        let russian = game_tools::Scope::from_conversation(conversation).russian;
        return Ok(TurnResult {
            text: source.reply(
                factual_summary(catalog, character, russian).trim().to_owned(),
                russian,
            ),
            character: None,
            save_name: None,
            ask_save_name: false,
            reports: vec![ToolReport {
                tool: "read_character".into(),
                arguments: json!({}),
                result: json!({"source":source,"character":current}),
            }],
        });
    }
    run_with_backend_advice(
        &mut backend,
        catalog,
        character,
        conversation,
        context,
        cancel,
        progress,
    )
}

fn grounded_build_advice(conversation: &[ChatMessage]) -> Option<swtor_core::alfe::BuildRequest> {
    let text = normalized_build_advice(conversation)?;
    game_tools::grounded_build(&[ChatMessage {
        role: "user".into(),
        content: text,
    }])
}

fn normalized_build_advice(conversation: &[ChatMessage]) -> Option<String> {
    // request_text only inherits a pending clarification, preserving its
    // restrictions without reviving completed advice or unrelated commands.
    let text = game_tools::request_text(conversation);
    let preview = game_tools::preview_only(&text);
    let text = game_tools::without_preview_modifiers(&text);
    if let Some((prefix, replacement)) = [
        ("посоветуй ", "собери "),
        ("примерь билд ", "собери билд "),
        ("примерить билд ", "собери билд "),
        ("recommend a build ", "build "),
        ("recommend build ", "build "),
        ("advise a build ", "build "),
    ]
    .into_iter()
    .find(|(prefix, _)| text.starts_with(prefix))
    {
        return Some(format!("{replacement}{}", text.strip_prefix(prefix)?));
    }
    if preview && ["собери ", "собрать ", "соберите ", "создай ", "build ", "assemble "]
        .iter().any(|prefix| text.starts_with(prefix))
    {
        return Some(text);
    }
    let rest = text.strip_prefix("recommend ")
        .or_else(|| text.strip_prefix("advise "))
        .or_else(|| text.strip_prefix("preview "))
        .or_else(|| text.strip_prefix("try on "))?;
    rest.split(|c: char| !c.is_alphanumeric())
        .any(|word| word == "build")
        .then(|| format!("build {rest}"))
}

fn explicit_build_advice(conversation: &[ChatMessage]) -> bool {
    normalized_build_advice(conversation).is_some_and(|command| recommends_full_build(&command))
}

fn recommends_full_build(command: &str) -> bool {
    command.starts_with("build ")
        || command.split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "билд" | "комплект" | "снаряжение"))
}

fn snapshot_question(conversation: &[ChatMessage]) -> bool {
    let scope = game_tools::Scope::from_conversation(conversation);
    if !scope.allowed.is_empty() || scope.save { return false; }
    let Some(message) = conversation.iter().rev().find(|m| m.role == "user") else { return false; };
    let text = message.content.to_lowercase().replace('ё', "е");
    let mut words: Vec<_> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // These optional suffixes describe read-only execution, not another question.
    for suffix in [
        &["read", "only", "do", "not", "change", "anything"][..],
        &["read", "only"][..], &["do", "not", "change", "anything"][..], &["ничего", "не", "меняй"][..],
    ] {
        if words.ends_with(suffix) { words.truncate(words.len() - suffix.len()); }
    }
    if words.first() == Some(&"please") { words.remove(0); }
    let (tail, direct) = match words.as_slice() {
        ["show" | "display" | "покажи" | "покажите", tail @ ..] => (tail, true),
        ["what", "is" | "are" | "s", tail @ ..] | ["how", "much", tail @ ..] => (tail, false),
        ["какая" | "какие" | "какой" | "сколько", tail @ ..] => (tail, false),
        _ => return false,
    };
    let stat = |word: &str| matches!(word, "accuracy" | "stats" | "critical" | "crit" | "alacrity" | "health")
        || ["точност", "характеристик", "статы", "крит", "алакрити", "здоров"].iter().any(|prefix| word.starts_with(prefix));
    // A direct noun-phrase query may use the shortcut. Additional predicates,
    // conditions or comparison clauses must reach the discussion loop.
    tail.iter().any(|w| stat(w))
        && (direct || tail.iter().any(|w| matches!(*w, "my" | "current" | "i" | "character" | "меня" | "моего" | "персонажа")))
        && tail.iter().all(|w| stat(w) || matches!(*w,
            "my" | "me" | "current" | "character" | "rating" | "ratings" | "percent" | "percentage" | "and" | "do" | "i" | "have" | "right" | "now" |
            "у" | "меня" | "мне" | "мои" | "моя" | "мой" | "моего" | "персонажа" | "сейчас" | "текущая" | "текущие" | "текущий" | "рейтинг" | "и" | "пожалуйста"))
}
fn advice_explanation_only(conversation: &[ChatMessage], context: &advice::AdviceContext) -> bool {
    if context.receipts.is_empty() { return false; }
    let text = conversation.last().map(|m| m.content.to_lowercase()).unwrap_or_default();
    let text = text.trim().trim_start_matches("а ").trim_start_matches("and ");
    let words: Vec<_> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let ownership = ["did you count", "did you consider", "was my bag", "учтена ли", "учтено ли"]
        .iter().any(|prefix| text.starts_with(prefix));
    let recorded_subject = words.iter().any(|w| matches!(*w,"option"|"options"|"order"|"plan"|"stage") || w.starts_with("вариант") || w.starts_with("поряд"))
        || (words.iter().any(|w|matches!(*w,"these"|"those"|"chosen"|"selected"|"эти"|"этих"))
            && words.iter().any(|w|matches!(*w,"slots"|"replacements") || w.starts_with("слот")))
        || (ownership && words.iter().any(|w|matches!(*w,"bag"|"inventory"|"own") || w.starts_with("сумк")));
    // A receipt can lack slot contributions, and current equipment may have changed.
    // Mixed current-stat/previous-option questions may also need fresh measures.
    let current_stat_question = words.iter().any(|w|matches!(*w,"current"|"now"|"my"|"меня"|"сейчас"))
        && words.iter().any(|w|matches!(*w,"stats"|"alacrity"|"critical"|"crit"|"accuracy") || w.starts_with("алакрити") || w.starts_with("крит") || w.starts_with("точност"));
    let explanation = ["why ", "почему ", "did you count", "did you consider", "was my bag", "учтена ли", "учтено ли"]
        .iter().any(|prefix| text.starts_with(prefix));
    explanation && recorded_subject && !current_stat_question && !words.iter().any(|w|
        matches!(*w, "if" | "unless" | "instead" | "allow" | "change" | "replace" | "could" | "если" | "вместо" | "допустим" | "можно" | "заменим" | "поменять"))
}

fn run_grounded_build(
    backend: &mut impl ModelBackend,
    catalog: &Catalog,
    character: &Character,
    conversation: &[ChatMessage],
    request: swtor_core::alfe::BuildRequest,
    simulation: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(ProgressEvent),
) -> Result<TurnResult, String> {
    cancelled(cancel)?;
    let scope = game_tools::Scope::from_conversation(conversation);
    let actions = vec![swtor_core::alfe::GameAction::Assemble {
        request: request.clone(),
    }];
    let exact_choices = build_dialogue::initial(catalog, conversation)
        .and_then(|draft| draft.to_request().ok()).as_ref() == Some(&request);
    if !simulation && !exact_choices {
        scope.validate(&actions, catalog)?;
        let validation = validation::OrderValidation::new(conversation);
        validation.check(&actions, &[], character, catalog)?;
        validation.finish(&actions, catalog)?;
    }
    let prepared = match swtor_core::alfe::prepare(catalog, character, &actions) {
        Ok(prepared) => prepared,
        Err(error) => {
            if let Some(explanation) = diagnostics::missed_floor(&error, scope.russian) {
                cancelled(cancel)?;
                return Ok(TurnResult::answer(explanation));
            }
            if !simulation {
                if let Some(offer) = rating_offer::proposed(catalog, &request, scope.russian) {
                    cancelled(cancel)?;
                    return Ok(clarification::builtin(offer.question, if scope.russian {
                        vec!["Да".into(), "Нет".into()]
                    } else {
                        vec!["Yes".into(), "No".into()]
                    }));
                }
            }
            return Err(error);
        }
    };
    if let Some(text) = build_dialogue::fit_diagnostic(&request, &prepared.character, catalog, scope.russian)? {
        return Ok(TurnResult::answer(text));
    }
    let tool_name = if simulation {
        "simulate_requested_build"
    } else {
        "prepare_requested_build"
    };
    let arguments = compact_build_inputs(&request);
    let tool = json!({"type":"function","function":{"name":tool_name,"description":"Pass the player's resolved discipline and explicit build inputs to the Rust calculator. Use the exact typed values permitted by this request's schema. Rust calculates the build and supplies unstated defaults.","parameters":exact_value_schema(&arguments)}});
    let messages = vec![
        system_message(format!("Call {tool_name} with these resolved player choices, exactly as typed in its schema: {arguments}.")),
        json!({"role":"user","content":conversation.iter().rev().find(|m|m.role=="user").map(|m|m.content.as_str()).unwrap_or_default()}),
    ];
    progress(ProgressEvent(format!("Alfe: {tool_name}")));
    let source = grounded_source(backend, &messages, &tool, &arguments, cancel)?;
    let mut report_arguments = json!({"request":request});
    if matches!(source, GroundedSource::ModelToolCall) {
        // The entire parsed tool input was checked for exact equality above.
        report_arguments["tool_arguments"] = arguments;
    }
    let report = ToolReport {
        tool: tool_name.into(),
        arguments: report_arguments,
        result: json!({"source":source,"simulation":simulation,"facts":prepared.facts,"cost":prepared.cost,"character":game_tools::snapshot(catalog,&prepared.character)}),
    };
    let text = build_summary(
        catalog,
        &prepared.character,
        &request,
        simulation,
        scope.russian,
        &game_tools::request_text(conversation),
    );
    Ok(TurnResult {
        text: source.reply(text, scope.russian),
        character: (!simulation).then_some(prepared.character),
        save_name: None,
        ask_save_name: false,
        reports: vec![report],
    })
}

/// Send real user constraints, omitting unset fields and empty shell choices.
/// Qualitative lowest augments remain explicit; all numeric defaults stay Rust's.
fn compact_build_inputs(request: &swtor_core::alfe::BuildRequest) -> Value {
    let mut value = serde_json::to_value(request).expect("BuildRequest is serializable");
    value.as_object_mut().expect("BuildRequest is an object").retain(|_, value| {
        !value.is_null() && !value.as_object().is_some_and(|object| object.is_empty())
            && !value.as_array().is_some_and(|array| array.is_empty())
    });
    value
}

/// A small, typed per-request schema cannot authorize a different build.
fn exact_value_schema(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let properties: serde_json::Map<String, Value> = object.iter()
                .map(|(key, value)| (key.clone(), exact_value_schema(value))).collect();
            json!({"type":"object","properties":properties,"required":object.keys().collect::<Vec<_>>(),"additionalProperties":false,"enum":[value]})
        }
        Value::Array(values) => json!({"type":"array","items":{"anyOf":values.iter().map(exact_value_schema).collect::<Vec<_>>()},"enum":[value]}),
        Value::String(_) => json!({"type":"string","enum":[value]}),
        Value::Number(number) => json!({"type":if number.is_i64() || number.is_u64() {"integer"} else {"number"},"enum":[value]}),
        Value::Bool(_) => json!({"type":"boolean","enum":[value]}),
        Value::Null => json!({"type":"null","enum":[value]}),
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum GroundedSource {
    ModelToolCall,
    ValidatedExplicitCommand,
    ValidatedExplicitQuestion,
    LocalCalculatorOnOverload,
}

impl GroundedSource {
    fn reply(self, answer: String, russian: bool) -> String {
        if matches!(self, Self::LocalCalculatorOnOverload) {
            let note = if russian {
                "Сервис ИИ временно перегружен. Калькулятор выполнил запрос локально."
            } else {
                "The AI service is temporarily overloaded. The calculator handled your request locally."
            };
            format!("{note}\n\n{answer}")
        } else {
            answer
        }
    }
}

/// Only used for a single tool whose exact arguments the calculator has already resolved.
fn grounded_source(
    backend: &mut impl ModelBackend,
    messages: &[Value],
    tool: &Value,
    expected_arguments: &Value,
    cancel: &AtomicBool,
) -> Result<GroundedSource, String> {
    let name = tool["function"]["name"]
        .as_str()
        .ok_or("Missing grounded tool name")?;
    let response = backend.confirm_grounded(messages, tool, cancel);
    cancelled(cancel)?;
    match response {
        Ok(reply) if called_with_arguments(&reply, name, expected_arguments) => Ok(GroundedSource::ModelToolCall),
        Ok(_) if name == "read_character" => Ok(GroundedSource::ValidatedExplicitQuestion),
        Ok(_) => Ok(GroundedSource::ValidatedExplicitCommand),
        Err(error) if matches!(error.as_str(), hosted::OVERLOADED_429 | hosted::OVERLOADED_503) =>
            Ok(GroundedSource::LocalCalculatorOnOverload),
        Err(error) => Err(error),
    }
}

// These shortcuts already have an independently validated calculator action.
// Only attribute it to the model when the entire typed call matches the request.
fn called_with_arguments(message: &Value, name: &str, expected: &Value) -> bool {
    let Some([call]) = message["tool_calls"].as_array().map(Vec::as_slice) else { return false };
    if call["type"] != "function" || call["function"]["name"] != name { return false; }
    match &call["function"]["arguments"] {
        Value::String(raw) => raw.len() <= 64 * 1024 && serde_json::from_str::<Value>(raw)
            .ok().is_some_and(|args| args == *expected),
        arguments @ Value::Object(_) => arguments == expected,
        _ => false,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolReport {
    pub tool: String,
    pub arguments: Value,
    pub result: Value,
}

/// Preserve freely worded tool questions in model history without changing the
/// exact text used by deterministic purchase and build confirmation paths.
pub(crate) fn clarification_history_fact(answer: &str, reports: &[ToolReport]) -> Option<Value> {
    clarification::history_fact(answer, reports)
}
#[derive(Clone, Debug)]
pub struct TurnResult {
    pub text: String,
    pub character: Option<Character>,
    pub save_name: Option<String>,
    pub ask_save_name: bool,
    pub reports: Vec<ToolReport>,
}
impl TurnResult {
    fn answer(text: String) -> Self {
        Self {
            text,
            character: None,
            save_name: None,
            ask_save_name: false,
            reports: vec![],
        }
    }
}

/// A short yes/no is permission only for the precise catalog alternative shown
/// immediately before it. Re-resolve the original request against current data.
fn rating_offer_reply(
    catalog: &Catalog,
    conversation: &[ChatMessage],
    cancel: &AtomicBool,
) -> Result<Option<TurnResult>, String> {
    let [prior @ .., question, reply] = conversation else {
        return Ok(None);
    };
    if question.role != "assistant" || reply.role != "user" {
        return Ok(None);
    }
    let answer = reply.content.trim().to_lowercase();
    let accept = match answer.trim_end_matches(['.', '!']).trim() {
        "да" | "ага" | "ок" | "окей" | "давай" | "подходит" | "согласен" | "согласна"
        | "да, давай" | "да, собери" | "yes" | "yep" | "ok" | "okay" | "go ahead"
        | "yes please" => true,
        "нет"
        | "не надо"
        | "отмена"
        | "отмени"
        | "нет, спасибо"
        | "no"
        | "no thanks"
        | "cancel" => false,
        _ => return Ok(None),
    };
    let Some(request) = game_tools::grounded_build(prior) else {
        return Ok(None);
    };
    if request.rating.is_none() {
        return Ok(None);
    }
    cancelled(cancel)?;
    let offer_russian = language::russian(prior);
    let Some(offer) = rating_offer::proposed(catalog, &request, offer_russian) else {
        return Ok(None);
    };
    if question.content != offer.question {
        return Ok(None);
    }
    cancelled(cancel)?;
    let russian = language::russian(conversation);
    if !accept {
        return Ok(Some(TurnResult::answer(if russian {
            "Хорошо, оставляю текущую экипировку.".into()
        } else {
            "Okay, keeping your current equipment.".into()
        })));
    }
    let built = offer.character;
    let text = build_summary(
        catalog,
        &built,
        &request,
        false,
        russian,
        &game_tools::request_text(prior),
    );
    let cost = Character::default().balance - built.balance;
    let fact = swtor_core::alfe::ActionFact {
        action: "assemble".into(),
        item: None,
        ids: built.equipment.iter().flatten().map(|o| o.id).collect(),
        cost,
        detail: request.discipline.clone(),
    };
    let report = ToolReport {
        tool: "prepare_requested_build".into(),
        arguments: json!({"request":request,"accepted_alternative":offer.question}),
        result: json!({"source":"confirmed_catalog_alternative","simulation":false,"facts":[fact],"cost":cost,"character":game_tools::snapshot(catalog,&built)}),
    };
    Ok(Some(TurnResult {
        text,
        character: Some(built),
        reports: vec![report],
        save_name: None,
        ask_save_name: false,
    }))
}
#[derive(Clone, Debug)]
pub struct ProgressEvent(pub String);
impl ProgressEvent {
    pub fn label(&self) -> String {
        self.0.clone()
    }
}

pub trait ModelBackend {
    /// Keep the entire assistant JSON object, including opaque provider metadata.
    fn next(
        &mut self,
        messages: &[Value],
        tools: &[Value],
        cancel: &AtomicBool,
    ) -> Result<Value, String>;

    fn confirm_grounded(
        &mut self,
        messages: &[Value],
        tool: &Value,
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        self.next(messages, std::slice::from_ref(tool), cancel)
    }
}

#[cfg(test)]
pub fn run_with_backend(
    backend: &mut impl ModelBackend,
    catalog: &Catalog,
    character: &Character,
    conversation: &[ChatMessage],
    cancel: &AtomicBool,
    progress: impl FnMut(ProgressEvent),
) -> Result<TurnResult, String> {
    run_with_backend_context(backend, catalog, character, conversation, &BuildContext::default(), cancel, progress)
}

#[cfg(test)]
pub(crate) fn run_with_backend_context(
    backend: &mut impl ModelBackend, catalog: &Catalog, character: &Character,
    conversation: &[ChatMessage], context: &BuildContext, cancel: &AtomicBool,
    mut progress: impl FnMut(ProgressEvent),
) -> Result<TurnResult, String> {
    scoped_turn(catalog, character, conversation, context, cancel, |messages, upgrade| {
        match upgrade {
            Some((order, apply)) => refit::run(backend, catalog, character, messages, order, apply, cancel, progress),
            None => {
                if game_tools::purchase_without_equipping(&game_tools::request_text(messages)).is_some() {
                    if let Some(result) = named_buy::run(backend, catalog, character, messages, cancel, &mut progress) {
                        return result;
                    }
                }
                if let Some(draft) = build_dialogue::initial(catalog, messages) {
                    if let Ok(request) = draft.to_request() {
                        return run_grounded_build(backend, catalog, character, messages, request,
                            draft.mode == build_choices::BuildMode::Preview, cancel, progress);
                    }
                }
                run_with_backend_advice(backend, catalog, character, messages, context, cancel, progress)
            },
        }
    })
}

#[cfg(test)]
fn run_with_backend_inner(
    backend: &mut impl ModelBackend,
    catalog: &Catalog,
    character: &Character,
    conversation: &[ChatMessage],
    cancel: &AtomicBool,
    progress: impl FnMut(ProgressEvent),
) -> Result<TurnResult, String> {
    run_with_backend_advice(backend, catalog, character, conversation, &BuildContext::default(), cancel, progress)
}

fn run_with_backend_advice(
    backend: &mut impl ModelBackend,
    catalog: &Catalog,
    character: &Character,
    conversation: &[ChatMessage],
    context: &BuildContext,
    cancel: &AtomicBool,
    mut progress: impl FnMut(ProgressEvent),
) -> Result<TurnResult, String> {
    let mut scope = game_tools::Scope::from_conversation(conversation);
    if advice::discussion(conversation) { scope.allowed.clear(); scope.save = false; }
    let mut advice_session = advice::Session::new(&context.advice);
    if let Some(question) = game_tools::gcd_question(conversation, scope.russian) {
        cancelled(cancel)?;
        return Ok(TurnResult::answer(question));
    }
    let validation = validation::OrderValidation::new(conversation);
    let mut accepted_actions = Vec::new();
    let mut schemas = game_tools::schemas(&scope);
    if scope.allowed.is_empty() && !scope.save { schemas.extend(advice::schemas()); }
    let equipped_advice=scope.allowed.is_empty() && !scope.save && advice::equipped_discussion(conversation,character,&context.advice);
    let explanation_only = equipped_advice && advice_explanation_only(conversation, &context.advice);
    if equipped_advice {
        let text=conversation.last().map(|m|m.content.to_lowercase()).unwrap_or_default();
        let specific_preview=advice::owned_reference(conversation, character)
            || text.split(|c:char|!c.is_alphanumeric()).any(|w| matches!(w,"equip"|"install"|"extract"|"wear"|"item"|"copy"|"socket"|"надеть"|"надень"|"установить"|"предмет"|"экземпляр"|"примерить"));
        let analysis_subject=text.split(|c:char|!c.is_alphanumeric()).any(|w|
            matches!(w,"gear"|"stats"|"accuracy"|"alacrity"|"critical"|"crit")
            || ["augment","conversion","ауг","конверс","экипиров","точност","алакрити","крит"].iter().any(|prefix|w.starts_with(prefix)));
        if explanation_only {
            schemas.retain(|s| matches!(s["function"]["name"].as_str(),Some("explain_gear"|"clarify")));
        } else if !specific_preview && analysis_subject {
            schemas.retain(|s| matches!(s["function"]["name"].as_str(),Some("analyze_gear"|"plan_augments"|"explain_gear"|"clarify"|"search_catalog")));
        }
        if let Some(simulate)=schemas.iter_mut().find(|s|s["function"]["name"]=="simulate") {
            simulate["function"]["description"]=json!("Preview a specific item, owned copy, socket or buff change on a copy of the active character. Use actual owned IDs from read_character and catalog indexes from search_catalog. Rust returns measured before/after; this never changes the active character. Use analyze_gear or plan_augments for bounded optimization.");
            if let Some(actions)=simulate["function"]["parameters"]["properties"]["actions"]["items"]["anyOf"].as_array_mut() {
                actions.retain(|a|a["properties"]["type"]["const"]!="assemble");
            }
        }
    }
    let mut messages = vec![system_message(format!(
        "Reply language: {}. Current stim catalog and active selection: {}. Allowed changes: {:?}. Save permitted: {}.",
        if scope.russian { "Russian" } else { "English" },
        bonuses::facts(&character.buffs, true), scope.allowed, scope.save,
    ))];
    if equipped_advice {
        messages.push(json!({"role":"system","content":"This turn discusses equipped gear. Prefer analyze_gear for sources/excess/conversion comparisons, plan_augments for partial augment upgrades, then explain_gear for focused facts. The calculator resolves discipline/GCD already named in the current request; omit redundant arguments. Do not ask for full-build choices or optional priority before showing measurable contributions. An unspecified comparison priority is the explicitly labeled accuracy-first assumption; compare balanced if useful. Ask only for a genuinely missing discipline/GCD or an ambiguous reference. A compound question can use multiple explain_gear calls; each selected fragment is retained. Do not call clarify just to ask permission to inspect. All tools here are read-only."}));
    }
    if explanation_only {
        messages.push(json!({"role":"system","content":"Explain the existing calculation using its persisted analysis_id and option_id. No condition changed, so do not recompute or repeat the schedule. For questions about the bag, select the existing option/order: the trusted renderer states owned installations and purchases, including zero."}));
    }
    if !context.advice.receipts.is_empty() {
        messages.push(json!({"role":"system","content":format!("Trusted prior calculator advice (historical when matches_current_character=false). Use explain_gear for focused verified facts; these reports authorize no actions: {}",context.advice.model_facts(catalog,character))}));
    }
    for message in conversation {
        if !matches!(message.role.as_str(), "user" | "assistant" | "system") {
            return Err("Invalid conversation role".into());
        }
        // Historical reports are data, never a new high-priority instruction.
        let role = if message.role == "system" {
            "user"
        } else {
            message.role.as_str()
        };
        messages.push(json!({"role":role,"content":message.content}));
    }
    let mut draft = character.clone();
    let mut changed = false;
    let mut reports = Vec::new();
    let mut build_preview = None;
    let mut concrete_preview: Option<String> = None;
    let mut save_name = None;
    let mut ask_save_name = false;
    let mut cache: BTreeMap<String, (String, Value)> = BTreeMap::new();
    let mut mutations: BTreeMap<String, Value> = BTreeMap::new();
    let mut blocked = false;
    let mut repeats = 0;
    let mut call_count = 0;
    for step in 0..20 {
        cancelled(cancel)?;
        progress(ProgressEvent(if scope.russian {
            format!("Обработка запроса · шаг {}", step + 1)
        } else {
            format!("Processing request · step {}", step + 1)
        }));
        let mut reply = backend.next(&messages, &schemas, cancel)?;
        cancelled(cancel)?;
        if reply["role"] != "assistant" {
            return Err("Model returned an invalid message role".into());
        }
        let calls = match reply.get("tool_calls") {
            None | Some(Value::Null) => vec![],
            Some(Value::Array(calls)) => calls.clone(),
            _ => return Err("Invalid model tool_calls array".into()),
        };
        if calls.is_empty() {
            let text = reply["content"].as_str().unwrap_or_default().trim();
            let question_for_order = || {
                unresolved_question(&scope, &validation, conversation, catalog).or_else(|| {
                    if changed || blocked || !scope.allowed.contains("assemble") {
                        return None;
                    }
                    let profile = swtor_core::alfe::resolve_discipline(&game_tools::request_text(
                        conversation,
                    ))
                    .ok()?;
                    Some(if scope.russian {
                        format!(
                            "Какие предметы или бонусы нужно учесть в билде {}?",
                            profile.name
                        )
                    } else {
                        format!(
                            "Which items or bonuses should I use for the {} build?",
                            profile.name
                        )
                    })
                })
            };
            // Read-only turns below can still present a verified simulation or catalog fact.
            if text.is_empty() && (changed || blocked || scope.save || !scope.allowed.is_empty()) {
                if let Some(question) = question_for_order() {
                    return Ok(TurnResult {
                        text: question,
                        character: None,
                        save_name: None,
                        ask_save_name: false,
                        reports,
                    });
                }
                return Err(if scope.russian {
                    "Модель вернула пустой ответ. Повтори запрос."
                } else {
                    "The model returned an empty reply. Try the request again."
                }
                .into());
            }
            let model_text = text;
            let mut text = model_text.to_owned();
            if !changed && !blocked && !ask_save_name && save_name.is_none()
                && (!scope.allowed.is_empty() || scope.save)
            {
                let question = question_for_order();
                if clear_question(&text, scope.russian, catalog) {
                    // A plain assistant question is already a useful result.
                } else if let Some(question) = question {
                    text = question;
                } else {
                    text = if scope.russian {
                        "Модель не вызвала инструменты калькулятора. Уточните запрос, чтобы Alfe выполнил расчёт.".into()
                    } else {
                        "The model did not use the calculator tools. Clarify your request so Alfe can run the calculation.".into()
                    };
                }
            }
            // Read/search calls neither resolve missing player choices nor
            // fulfill a build order. Reuse the same clarification as a silent
            // reply instead of publishing an unexecuted promise or guessed stats.
            if !changed && !blocked {
                if let Some(question) = question_for_order() {
                    if !clear_question(&text, scope.russian, catalog) {
                        text = question;
                    }
                    if scope.allowed.contains("assemble") {
                        // Saving the old active character cannot satisfy a
                        // request to build and save a character not yet prepared.
                        save_name = None;
                        ask_save_name = false;
                    }
                }
            }
            if blocked {
                let failure = reports
                    .iter()
                    .rev()
                    .find_map(|r: &ToolReport| r.result["error"].as_str());
                if let Some(question) =
                    failure.and_then(|error| clarification_for_error(error, &scope, conversation))
                {
                    if !clear_question(&text, scope.russian, catalog) {
                        text = question;
                    }
                } else {
                    text = if scope.russian {
                        "Изменения не применены: один из шагов не прошёл проверку. Уточните запрос или повторите попытку.".into()
                    } else {
                        "No changes were applied: a step failed validation. Clarify the request or retry.".into()
                    };
                    if let Some(error) = reports
                        .iter()
                        .rev()
                        .find_map(|r: &ToolReport| r.result["error"].as_str())
                    {
                        text.push('\n');
                        text.push_str(&diagnostics::for_player(error, scope.russian, catalog));
                    }
                }
            } else if !changed && ask_save_name && scope.allowed.is_empty() {
                text = save::ask_for_name(scope.russian).into();
            } else if let Some(name) = save_name.as_deref().filter(|_| !changed) {
                text = save::confirmation(name, scope.russian);
            } else if !changed && !scope.save && scope.allowed.is_empty() {
                let preview = build_preview.filter(|_| {
                    reports.iter().filter(|r| r.tool == "simulate" && r.result["simulation"] == true).count() == 1
                });
                if let Some(preview) = preview {
                    text = preview;
                } else if let Some(answer) = advice_session.answer.as_ref() {
                    text = answer.clone();
                } else if let Some(answer) = concrete_preview.as_ref() {
                    text = answer.clone();
                } else if !clear_question(&text, scope.russian, catalog) {
                    // An unrelated successful tool call doesn't verify prose.
                    // Publish only explanations we can reconstruct from the calculator.
                    text = theory_facts::answer(catalog, character, conversation, &reports)
                        .unwrap_or_else(|| {
                            let question = &conversation.last().expect("checked user message").content;
                            theory_facts::missing_detail(question, scope.russian).into()
                        });
                }
            }
            if text == model_text && !language::matches(&text, scope.russian, catalog) {
                if changed {
                    text.clear();
                } else if let Some(name) = save_name.as_deref().filter(|_| !blocked) {
                    text = save::confirmation(name, scope.russian);
                } else {
                    text = reply_text::verified(backend, catalog, &text, scope.russian, text.ends_with('?'), cancel)?;
                }
            }
            if !blocked && changed {
                validation.finish(&accepted_actions, catalog)?;
                // Later tool batches can change buffs or items after assembly.
                // Validate the final publication, not just its intermediate build.
                for action in &accepted_actions {
                    if let swtor_core::alfe::GameAction::Assemble { request } = action {
                        if let Some(text) = build_dialogue::fit_diagnostic(request, &draft, catalog, scope.russian)? {
                            for report in &mut reports {
                                if matches!(report.tool.as_str(), "prepare_actions" | "prepare_requested_build") && report.result.get("error").is_none() {
                                    report.result["error"] = json!(text);
                                    report.result["changes_applied"] = json!(false);
                                }
                            }
                            return Ok(TurnResult { reports, ..TurnResult::answer(text) });
                        }
                    }
                }
                text = action_receipt(&accepted_actions, catalog, &draft, scope.russian, conversation);
                let only_mixed_build = matches!(
                    accepted_actions.as_slice(),
                    [swtor_core::alfe::GameAction::Assemble { request }]
                        if matches!(request.augments, swtor_core::alfe::Augments::Split(_))
                );
                if !only_mixed_build {
                    text.push_str(&factual_summary(catalog, &draft, scope.russian));
                }
                text = text.trim_start().to_owned();
            }
            return Ok(TurnResult {
                text,
                character: (!blocked && changed).then_some(draft),
                save_name: if blocked { None } else { save_name },
                ask_save_name: !blocked && ask_save_name,
                reports,
            });
        }
        if calls.len() > 16 {
            return Err("Model requested too many tools at once".into());
        }
        // Preserve all opaque fields (reasoning_content, signatures, etc.). Some
        // compatible servers omit IDs; assign stable turn-local IDs for them.
        for (index, call) in reply["tool_calls"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            if call["id"].as_str().is_none_or(str::is_empty) {
                call["id"] = json!(format!("alfe_{step}_{index}"));
            }
        }
        let calls = reply["tool_calls"].as_array().unwrap().clone();
        messages.push(reply);
        for call in calls {
            cancelled(cancel)?;
            call_count += 1;
            if call_count > 64 {
                return Err(
                    "Model exceeded the 64-tool turn limit; no changes were applied.".into(),
                );
            }
            let id = call["id"]
                .as_str()
                .ok_or("Missing tool call ID")?
                .to_owned();
            let name = call["function"]["name"]
                .as_str()
                .ok_or("Missing tool function name")?
                .to_owned();
            let args = match &call["function"]["arguments"] {
                Value::String(s) => serde_json::from_str::<Value>(s)
                    .map_err(|_| "Model returned invalid tool JSON; no changes were applied")?,
                value if value.is_object() => value.clone(),
                _ => return Err("Invalid tool arguments; expected JSON object".into()),
            };
            if !args.is_object() || args.to_string().len() > 64 * 1024 {
                return Err("Invalid or oversized tool arguments".into());
            }
            let signature = format!("{name}:{}", args);
            let mut duplicate = false;
            let result = if let Some((previous, result)) = cache.get(&id) {
                if previous != &signature {
                    return Err(
                        "Model reused a tool ID with different arguments; no changes were applied"
                            .into(),
                    );
                }
                duplicate = true;
                result.clone()
            } else if let Some(result) = mutations.get(&signature) {
                duplicate = true;
                result.clone()
            } else {
                progress(ProgressEvent(format!("Alfe: {name}")));
                let result = (|| -> Result<Value, String> {
                    if explanation_only && !matches!(name.as_str(),"explain_gear"|"clarify") {
                        return Err("This question concerns existing evidence. Use explain_gear with its persisted reference, or clarify a missing reference.".into());
                    }
                    match name.as_str() {
                        "analyze_gear" | "plan_augments" | "explain_gear" => {
                            if changed || !scope.allowed.is_empty() || scope.save {
                                return Err("Advice tools require a read-only discussion turn".into());
                            }
                            advice_session.execute(&name, &args, catalog, character, context, conversation, cancel)
                        }
                        "read_character" => {
                            fields(&args, &[])?;
                            Ok(game_tools::snapshot(catalog, &draft))
                        }
                        "search_catalog" => {
                            fields(&args, &["query", "category", "rating", "offset", "limit"])?;
                            game_tools::search(catalog, &args)
                        }
                        "read_disciplines" => {
                            fields(&args, &["query"])?;
                            Ok(game_tools::disciplines(&args))
                        }
                        "simulate" | "prepare_actions" | "buy_items" => {
                            let encoded = if name == "buy_items" {
                                fields(&args, &["item", "quantity"])?;
                                json!([{"type":"buy","item":numeric_argument(&args["item"]),"quantity":numeric_argument(&args["quantity"])}])
                            } else {
                                fields(&args, &["actions"])?;
                                args["actions"].clone()
                            };
                            let actions: Vec<swtor_core::alfe::GameAction> =
                                serde_json::from_value(encoded)
                                    .map_err(|e| format!("Invalid actions: {e}"))?;
                            if actions.is_empty() || actions.len() > 128 {
                                return Err("Supply 1–128 actions".into());
                            }
                            for action in &actions {
                                if let swtor_core::alfe::GameAction::Assemble { request } = action {
                                    build_dialogue::validate_model(request, catalog, conversation)?;
                                }
                            }
                            if name != "simulate" {
                                if blocked {
                                    return Err("This turn was invalidated; no further changes can be prepared".into());
                                }
                                scope.validate(&actions, catalog)?;
                                let checked: Vec<_> = actions.iter().filter(|action| !matches!(action, swtor_core::alfe::GameAction::Assemble { request } if build_dialogue::exact_request(request, catalog, conversation))).cloned().collect();
                                if actions.iter().chain(&accepted_actions).filter(|a| matches!(a, swtor_core::alfe::GameAction::Assemble { .. })).count() > 1 { return Err("Only one full build is allowed in one order".into()); }
                                validation.check(&checked, &accepted_actions, &draft, catalog)?;
                            } else if scope.allowed.contains("assemble") || explicit_build_advice(conversation) {
                                for action in &actions {
                                    if let swtor_core::alfe::GameAction::Assemble { request } = action {
                                        if !build_dialogue::exact_request(request, catalog, conversation) { validation.build(request, catalog)?; }
                                    }
                                }
                            }
                            let prepared = swtor_core::alfe::prepare(catalog, &draft, &actions)?;
                            for action in &actions {
                                if let swtor_core::alfe::GameAction::Assemble { request } = action {
                                    if let Some(error) = build_dialogue::fit_diagnostic(request, &prepared.character, catalog, scope.russian)? {
                                        return Err(error);
                                    }
                                }
                            }
                            let result = json!({"simulation":name=="simulate","facts":prepared.facts,"cost":prepared.cost,"character":game_tools::snapshot(catalog,&prepared.character)});
                            if name == "simulate" {
                                if equipped_advice && !actions.iter().any(|a|matches!(a,swtor_core::alfe::GameAction::Assemble{..})) {
                                    concrete_preview=Some(advice::simulation(catalog,&draft,&prepared.character,scope.russian));
                                }
                                if let [swtor_core::alfe::GameAction::Assemble { request }] = actions.as_slice() {
                                    if explicit_build_advice(conversation) {
                                        build_preview = Some(build_summary(
                                            catalog, &prepared.character, request, true,
                                            scope.russian, &game_tools::request_text(conversation),
                                        ));
                                    }
                                }
                            } else {
                                draft = prepared.character;
                                changed = true;
                                accepted_actions.extend(actions);
                            }
                            Ok(result)
                        }
                        "clarify" => {
                            fields(&args, &["question", "options"])?;
                            let question = args["question"]
                                .as_str()
                                .filter(|s| !s.trim().is_empty())
                                .ok_or("Clarification requires a question")?;
                            Ok(json!({"question":question,"options":clarification::filter_options(args.get("options"), scope.russian, catalog)}))
                        }
                        "save_build" => {
                            fields(&args, &["name"])?;
                            if !scope.save || blocked {
                                return Err("Saving was not authorized by the player or this turn failed validation".into());
                            }
                            if let Some(name) = args.get("name") {
                                let name = save::validate_name(
                                    name.as_str().ok_or("Save name must be a string")?,
                                )?;
                                // The model cannot invent a library name on the
                                // player's behalf. Confirm it appears in the
                                // latest request or short clarification answer.
                                let source = conversation
                                    .iter()
                                    .rev()
                                    .find(|m| m.role == "user")
                                    .map(|m| m.content.to_lowercase())
                                    .unwrap_or_default();
                                if source.contains(&name.to_lowercase()) {
                                    if save_name.as_ref().is_some_and(|existing| existing != name) {
                                        return Err(
                                            "Only one named save is allowed per turn".into()
                                        );
                                    }
                                    save_name = Some(name.to_owned());
                                } else if !scope.allowed.is_empty() {
                                    return Err("Use the save name explicitly supplied by the player, or omit name to ask".into());
                                }
                            }
                            ask_save_name = save_name.is_none();
                            Ok(save::tool_result(save_name.as_deref(), "model_tool_call"))
                        }
                        _ => Err(format!("Unknown tool: {name}")),
                    }
                })();
                match result {
                    Ok(result) => {
                        if name == "prepare_actions" || name == "buy_items" || name == "save_build"
                        {
                            mutations.insert(signature.clone(), result.clone());
                        }
                        result
                    }
                    Err(error) => {
                        if name == "prepare_actions" || name == "buy_items" || name == "save_build"
                        {
                            blocked = true;
                        }
                        json!({"error":error,"changes_applied":false})
                    }
                }
            };
            if duplicate {
                repeats += 1;
            } else {
                repeats = 0;
            }
            if repeats > 3 {
                return Err(
                    "Model repeated calls without progress; no changes were applied.".into(),
                );
            }
            cache.insert(id.clone(), (signature, result.clone()));
            if !duplicate {
                reports.push(ToolReport {
                    tool: name.clone(),
                    arguments: args,
                    result: result.clone(),
                });
            }
            if name == "prepare_actions" || (name == "simulate" && explicit_build_advice(conversation)) {
                if let Some(text) = result["error"].as_str()
                    .and_then(|error| diagnostics::missed_floor(error, scope.russian))
                {
                    cancelled(cancel)?;
                    return Ok(TurnResult { reports, ..TurnResult::answer(text) });
                }
            }
            if matches!(
                name.as_str(),
                "prepare_actions" | "buy_items" | "save_build"
            ) {
                if let Some(error) = result["error"].as_str() {
                    let message = diagnostics::augment_install_failure(
                        error, &scope, conversation, catalog, character,
                    ).or_else(|| clarification_for_error(error, &scope, conversation));
                    if let Some(text) = message {
                        return Ok(TurnResult { reports, ..TurnResult::answer(text) });
                    }
                }
            }
            if name == "clarify" {
                if let Some(question) = result["question"].as_str() {
                    // Retain a standalone final question, dropping any unverified
                    // assertion the model prepended. Decimal punctuation is not a boundary.
                    let question = if equipped_advice && !single_question(question) {
                        question.rsplit_once(". ").or_else(||question.rsplit_once("! ")).map(|(_,q)|q).filter(|q|single_question(q)).unwrap_or(question)
                    } else {question};
                    let question = reply_text::verified(
                        backend, catalog, question, scope.russian, true, cancel,
                    )?;
                    // A small model may return a polite instruction. Use the
                    // calculator's question when the next turn needs the order.
                    let has_options = result["options"].as_array().is_some_and(|options| !options.is_empty());
                    let text = if !single_question(&question) || topic::unrelated_suggestion(&question) {
                        unresolved_question(&scope, &validation, conversation, catalog)
                            .unwrap_or_else(|| if scope.russian {
                                "Какую экипировку, характеристику или дисциплину проверить в калькуляторе?".into()
                            } else {
                                "Which gear, stat or discipline would you like to check in the calculator?".into()
                            })
                    } else if game_tools::is_clarification(&question) || has_options {
                        question.clone()
                    } else {
                        unresolved_question(&scope, &validation, conversation, catalog)
                            .unwrap_or_else(|| question.clone())
                    };
                    if text != question {
                        if let Some(report) = reports.iter_mut().rev().find(|r| r.tool == "clarify") {
                            report.result["options"] = json!([]);
                        }
                    }
                    return Ok(TurnResult {
                        text,
                        character: None,
                        save_name: None,
                        ask_save_name: false,
                        reports,
                    });
                }
            }
            messages.push(json!({"role":"tool","tool_call_id":id,"content":game_tools::model_tool_content(&name, &result)}));
        }
    }
    Err("Model exceeded the 20-step limit; no changes were applied.".into())
}

fn clear_question(text: &str, russian: bool, catalog: &Catalog) -> bool {
    single_question(text)
        && game_tools::is_clarification(text)
        && !topic::unrelated_suggestion(text)
        && language::matches(text, russian, catalog)
}

// A model can put unverified assertions in the question field of a tool call.
// Only its standalone question is eligible for display as a clarification.
fn single_question(text: &str) -> bool {
    text.trim().strip_suffix('?').is_some_and(|body| {
        !body.is_empty()
            && !body.split_whitespace().any(|word| word.ends_with(['.', '!', '?']))
    })
}

fn action_receipt(
    actions: &[swtor_core::alfe::GameAction],
    catalog: &Catalog,
    character: &Character,
    russian: bool,
    conversation: &[ChatMessage],
) -> String {
    use swtor_core::alfe::{Augments, GameAction};
    let owned_name = |id: u64| {
        character
            .equipment
            .iter()
            .chain(&character.inventory)
            .flatten()
            .chain(character.modifications.values().flatten().flatten())
            .find(|owned| owned.id == id)
            .and_then(|owned| catalog.items.get(owned.item))
            .map(|item| item.name.clone())
            .unwrap_or_else(|| format!("#{id}"))
    };
    let label = |ru, en| if russian { ru } else { en };
    actions
        .iter()
        .map(|action| match action {
            GameAction::Buy { item, quantity } => format!(
                "{} {} × {quantity}.",
                label("Куплено", "Purchased"),
                catalog.items[*item].name
            ),
            GameAction::Equip { id } => {
                format!("{} {}.", label("Экипировано", "Equipped"), owned_name(*id))
            }
            GameAction::Unequip { id } => {
                format!("{} {}.", label("Снято", "Unequipped"), owned_name(*id))
            }
            GameAction::Install {
                parent_id,
                modification_id,
            } => format!(
                "{} {} → {}.",
                label("Установлено", "Installed"),
                owned_name(*modification_id),
                owned_name(*parent_id)
            ),
            GameAction::Extract { parent_id, socket } => format!(
                "{} {} · {} {}.",
                label("Модуль извлечён из", "Module extracted from"),
                owned_name(*parent_id),
                label("гнездо", "socket"),
                socket + 1
            ),
            GameAction::SetBuff { index, enabled } => {
                let state = if *enabled {
                    label("Включён", "Enabled")
                } else {
                    label("Отключён", "Disabled")
                };
                format!("{state} {}.", bonuses::CATALOG[*index].name)
            }
            GameAction::ApplyProfile { discipline, .. } => format!(
                "{} {discipline}.",
                label("Применён профиль", "Applied profile")
            ),
            GameAction::Assemble { request } if matches!(request.augments, Augments::Split(_)) => {
                build_summary(
                    catalog,
                    character,
                    request,
                    false,
                    russian,
                    &game_tools::request_text(conversation),
                )
            }
            GameAction::Assemble { request } => format!(
                "{} {}.",
                label("Собран билд", "Assembled build"),
                request.discipline
            ),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn unresolved_question(
    scope: &game_tools::Scope,
    validation: &validation::OrderValidation,
    conversation: &[ChatMessage],
    catalog: &Catalog,
) -> Option<String> {
    if scope.allowed.contains("buy") {
        if let Some(error) = validation.unresolved_purchase(catalog) {
            return clarification_for_error(&error, scope, conversation);
        }
    }
    if scope.allowed.contains("assemble")
        || scope.allowed.contains("apply_profile")
        || explicit_build_advice(conversation)
    {
        let text = game_tools::request_text(conversation);
        let text = game_tools::without_preview_modifiers(&text);
        let candidates = swtor_core::alfe::search_disciplines(&text);
        if candidates.len() > 1 {
            return Some(game_tools::discipline_question(&candidates, &text, scope.russian));
        }
        if candidates.is_empty() {
            return clarification_for_error("Clarify the discipline", scope, conversation);
        }
    }
    None
}

fn clarification_for_error(
    error: &str,
    scope: &game_tools::Scope,
    conversation: &[ChatMessage],
) -> Option<String> {
    let error = error.to_lowercase();
    // Transport, credit balance, inventory and compatibility failures retain
    // their real causes. Only unresolved input becomes a question.
    if !error.contains("clarify") && !error.contains("ambiguous") {
        return None;
    }
    let question = if error.contains("discipline") {
        if scope.russian {
            "Какую дисциплину использовать для билда?"
        } else {
            "Which discipline should I use for the build?"
        }
    } else if error.contains("quantity") && !error.contains("different item") {
        if scope.russian {
            "Сколько экземпляров нужно купить?"
        } else {
            "How many copies should I buy?"
        }
    } else if error.contains("accuracy") {
        if scope.russian {
            "Какую цель по точности использовать: рейтинг или проценты, и какое значение?"
        } else {
            "Which accuracy target should I use: rating or percent, and what value?"
        }
    } else if error.contains("slots") {
        if scope.russian {
            "Какие слоты экипировки нужно заполнить?"
        } else {
            "Which equipment slots should I fill?"
        }
    } else if scope.allowed.contains("buy") {
        let text = game_tools::request_text(conversation);
        let critical = text.contains("крит") || text.contains("crit");
        match (scope.russian, critical) {
            (true, true) => "Какой именно предмет на крит купить?",
            (true, false) => "Какой именно предмет купить?",
            (false, true) => "Which critical item should I buy?",
            (false, false) => "Which exact item should I buy?",
        }
    } else {
        if scope.russian {
            "Какой именно предмет нужно изменить?"
        } else {
            "Which exact item should I change?"
        }
    };
    Some(question.into())
}

fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("Alfe request cancelled; no changes were applied.".into())
    } else {
        Ok(())
    }
}
fn numeric_argument(value: &Value) -> Value {
    if let Some(text) = value.as_str() {
        if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(number) = text.parse::<u64>() {
                return json!(number);
            }
        }
    }
    value.clone()
}
fn fields(args: &Value, allowed: &[&str]) -> Result<(), String> {
    if let Some(unknown) = args
        .as_object()
        .unwrap()
        .keys()
        .find(|key| !allowed.contains(&key.as_str()))
    {
        return Err(format!("Unknown argument: {unknown}"));
    }
    Ok(())
}
fn summary_slot_labels(russian: bool) -> [&'static str; 14] {
    if russian {
        [
            "Шлем", "Наручи", "Нагрудник", "Перчатки", "Ботинки", "Пояс", "Поножи",
            "Основная рука", "Вторая рука", "Ухо", "Имплант 1", "Имплант 2",
            "Реликвия 1", "Реликвия 2",
        ]
    } else {
        [
            "Helmet", "Wrists", "Chest", "Gloves", "Boots", "Waist", "Legs",
            "Main hand", "Off hand", "Ear", "Implant 1", "Implant 2", "Relic 1", "Relic 2",
        ]
    }
}

fn summary_buff_label(name: &str, russian: bool) -> &'static str {
    let (ru, en) = match name {
        "class_mastery" => ("Классовый бонус к мастерству", "Class mastery bonus"),
        "class_power" => ("Классовый бонус к мощности", "Class power bonus"),
        "class_critical" => ("Классовый бонус к шансу крита", "Class critical chance bonus"),
        "class_endurance" => ("Классовый бонус к выносливости", "Class endurance bonus"),
        "companion_health" => ("Бонус компаньона к здоровью", "Companion health bonus"),
        "companion_critical" => ("Бонус компаньона к шансу крита", "Companion critical chance bonus"),
        "companion_multiplier" => ("Бонус компаньона к критическому множителю", "Companion critical multiplier bonus"),
        "companion_accuracy" => ("Бонус компаньона к точности", "Companion accuracy bonus"),
        "companion_healing" => ("Бонус компаньона к получаемому лечению", "Companion healing received bonus"),
        "datacron_mastery" => ("Датакроны мастерства", "Mastery datacrons"),
        "datacron_endurance" => ("Датакроны выносливости", "Endurance datacrons"),
        "stim_accuracy" => ("Proficient Stim (+264 к рейтингу точности, +109 к рейтингу крита)", "Proficient Stim (+264 Accuracy, +109 Critical)"),
        "stim_mastery" => ("Versatile Stim (+264 к мастерству, +109 к мощности)", "Versatile Stim (+264 Mastery, +109 Power)"),
        "stim_endurance" => ("Fortitude Stim (+264 к выносливости, +109 к рейтингу защиты)", "Fortitude Stim (+264 Endurance, +109 Defense)"),
        "guild_critical" => ("Fortune (+5% к шансу крита)", "Fortune (+5% Critical)"),
        "guild_alacrity" => ("Zeal (+5% к алакрити)", "Zeal (+5% Alacrity)"),
        "discipline_accuracy" => ("Бонус дисциплины: +10% к точности", "Discipline bonus: +10% Accuracy"),
        "discipline_alacrity" => ("Бонус дисциплины: +3% к алакрити", "Discipline bonus: +3% Alacrity"),
        _ => ("Другой активный бонус", "Other active buff"),
    };
    if russian { ru } else { en }
}

fn factual_summary(catalog: &Catalog, character: &Character, russian: bool) -> String {
    let title = if russian {
        "Фактический результат калькулятора"
    } else {
        "Calculator result"
    };
    let mut text = format!("\n\n{title}:\n");
    let slot_labels = summary_slot_labels(russian);
    for (slot, owned) in character
        .equipment
        .iter()
        .enumerate()
        .filter_map(|(slot, owned)| owned.map(|owned| (slot, owned)))
    {
        if let Some(item) = catalog.items.get(owned.item) {
            text.push_str(&format!(
                "{}: {} ({})",
                slot_labels[slot],
                item.name,
                item.rating
            ));
            if let Some(mods) = character.modifications.get(&owned.id) {
                for modification in mods.iter().flatten() {
                    if let Some(item) = catalog.items.get(modification.item) {
                        text.push_str(&format!("; {} ({})", item.name, item.rating));
                    }
                }
            }
            text.push('\n');
        }
    }
    let stats = character.stats(catalog);
    text.push_str(&format!(
        "{}: {}. {}: {}.\n",
        if russian { "Баланс" } else { "Balance" },
        character.balance,
        if russian {
            "Предметов в сумке"
        } else {
            "Bag items"
        },
        character.inventory.iter().flatten().count()
    ));
    let labels = if russian {
        [
            "Точность",
            "Скорость",
            "Критический шанс",
            "Критический множитель",
            "Здоровье",
            "Мастерство",
            "Выносливость",
            "Мощность",
            "Защита",
            "Щит",
            "Поглощение",
        ]
    } else {
        [
            "Accuracy",
            "Alacrity",
            "Critical chance",
            "Critical multiplier",
            "Health",
            "Mastery",
            "Endurance",
            "Power",
            "Defense",
            "Shield",
            "Absorb",
        ]
    };
    text.push_str(&format!("{}: {} ({:.2}%). {}: {} ({:.2}%).\n{}: {} ({:.2}%). {}: {:.2}%.\n{}: {}. {}: {}. {}: {}. {}: {}.\n{}: {} ({:.2}%). {}: {} ({:.2}%). {}: {} ({:.2}%).",
        labels[0],stats.buffed_accuracy,stats.accuracy_white_percent,labels[1],stats.alacrity,stats.alacrity_percent,
        labels[2],stats.buffed_critical,stats.critical_chance_percent,labels[3],stats.critical_multiplier_percent,
        labels[4],stats.health,labels[5],stats.buffed_mastery,labels[6],stats.buffed_endurance,labels[7],stats.buffed_power,
        labels[8],stats.buffed_defense,stats.defense_percent,labels[9],stats.shield,stats.shield_percent,labels[10],stats.absorb,stats.absorb_percent));
    if stats.expertise > 0 {
        text.push_str(&format!("\nExpertise: {}.", stats.expertise));
    }
    let buffs = serde_json::to_value(&character.buffs).unwrap_or_default();
    if let Some(buffs) = buffs.as_object() {
        text.push_str(&format!(
            "\n{}: {}",
            if russian {
                "Активные бонусы"
            } else {
                "Active buffs"
            },
            buffs
                .iter()
                .filter(|(_, value)| **value == Value::Bool(true))
                .map(|(name, _)| summary_buff_label(name, russian))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    text
}

// Count installed augment items only on currently equipped parents. Orphaned
// modification entries can remain in a character after replacing equipment.
fn installed_augment_counts(catalog: &Catalog, character: &Character) -> BTreeMap<u32, usize> {
    let mut counts = BTreeMap::new();
    for owned in character.equipment.iter().flatten() {
        for modification in character
            .modifications
            .get(&owned.id)
            .into_iter()
            .flatten()
            .flatten()
        {
            if let Some(item) = catalog
                .items
                .get(modification.item)
                .filter(|item| item.category == "augment")
            {
                *counts.entry(item.rating).or_default() += 1;
            }
        }
    }
    counts
}

fn installed_augments_summary(counts: &BTreeMap<u32, usize>, russian: bool) -> String {
    if counts.is_empty() {
        return if russian { "Аугменты не установлены." } else { "No augments are installed." }.into();
    }
    let distribution = counts.iter()
        .map(|(rating, count)| format!("{rating} × {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    if russian {
        format!("Установлены аугменты {distribution}.")
    } else {
        format!("Installed augment ratings are {distribution}.")
    }
}

fn build_summary(
    catalog: &Catalog,
    character: &Character,
    request: &swtor_core::alfe::BuildRequest,
    simulation: bool,
    russian: bool,
    player_request: &str,
) -> String {
    use swtor_core::alfe::{AccuracyGoal, Augments, GcdTarget, GuildBonus, Role};
    let profile = swtor_core::alfe::resolve_discipline(&request.discipline)
        .expect("prepared build has a validated discipline");
    let stats = character.stats(catalog);
    let equipped = character.equipment.iter().flatten().count();
    let mixed = matches!(request.augments, Augments::Split(_));
    let augment_counts = installed_augment_counts(catalog, character);
    let augments: usize = augment_counts.values().sum();
    let title = match (russian, simulation) {
        (true, true) => "Расчёт билда — активный персонаж не изменён.",
        (true, false) => "Билд собран.",
        (false, true) => "Build preview — active character unchanged.",
        (false, false) => "Build assembled.",
    };
    let side = profile
        .mentioned_side(player_request)
        .map(|(class, discipline)| format!(" {class} — {discipline}."))
        .unwrap_or_default();
    let mut text = format!(
        "{title}{side}\n{} · {}: {equipped} · {}: {augments}\n",
        profile.name,
        if russian {
            "Экипировано"
        } else {
            "Equipped"
        },
        if russian {
            "Аугментов"
        } else {
            "Augments"
        }
    );
    if character.equipment.iter().flatten()
        .any(|owned| catalog.items[owned.item].rating == 380)
    {
        let level = swtor_core::Stats::LEVEL;
        text.push_str(&if russian {
            format!("Проценты характеристик и цели ГКД рассчитаны для уровня {level}.\n")
        } else {
            format!("Stat percentages and GCD targets use level {level}.\n")
        });
    }
    if mixed {
        text.push_str(&installed_augments_summary(&augment_counts, russian));
        text.push('\n');
    }
    if request.entity_helmet == Some(true) && profile.role == Role::Damage
        && character.equipment[0].is_some_and(|head| character.item_stats(catalog, head).accuracy == 0)
    {
        text.push_str(if russian { "Шлем можно заменить рейдовой маской без потери точности.\n" } else { "You can swap the helmet for a raid mask without losing Accuracy.\n" });
    }
    let accuracy = request.accuracy_target_with_buffs(&profile, &character.buffs);
    match accuracy {
        AccuracyGoal::Rating(target) if target > 0 || request.accuracy_goal.is_some() => text
            .push_str(&format!(
                "{} {} {} {} ({:+})\n",
                if russian {
                    "Точность"
                } else {
                    "Accuracy"
                },
                stats.buffed_accuracy,
                if russian { "из" } else { "of" },
                target,
                stats.buffed_accuracy - target
            )),
        AccuracyGoal::Percent(target)
            if mixed
                && (request.is_full_build() || request.accuracy_goal.is_some())
                && stats.accuracy_white_percent + 1e-9 < target => {}
        AccuracyGoal::Percent(target) => text.push_str(&format!(
            "{} {:.2}% {} {:.2}% ({:+.2}%)\n",
            if russian {
                "Точность"
            } else {
                "Accuracy"
            },
            stats.accuracy_white_percent,
            if russian { "из" } else { "of" },
            target,
            stats.accuracy_white_percent - target
        )),
        _ => {}
    }
    let gcd = request.gcd_target(&profile);
    if let Some(windows) = reply_text::lightning_windows(request, &character.buffs, russian) {
        text.push_str(&windows);
        text.push('\n');
    } else if let Some(target) = gcd {
        text.push_str(match (russian, target) {
            (true, GcdTarget::Standard) => "Цель ГКД 1,4 с\n",
            (true, GcdTarget::Fast) => "Цель ГКД 1,3 с\n",
            (false, GcdTarget::Standard) => "Target GCD 1.4s\n",
            (false, GcdTarget::Fast) => "Target GCD 1.3s\n",
        });
    }
    let guild_for_gcd = if character.buffs.guild_alacrity {
        GuildBonus::Alacrity
    } else {
        GuildBonus::None
    };
    let (alacrity, effective_gcd) = match request.alacrity_target(&profile, guild_for_gcd) {
        Ok(target) => (target, gcd),
        Err(reason) => {
            // A later action in the same order can turn off the required guild bonus.
            text.push_str(&diagnostics::for_player(&reason, russian, catalog));
            text.push('\n');
            (request.alacrity_goal.unwrap_or_default(), None)
        }
    };
    if mixed {
        let full = request.is_full_build();
        if full || request.accuracy_goal.is_some() {
            match accuracy {
                AccuracyGoal::Rating(target) if stats.buffed_accuracy < target => {
                    let actual = stats.buffed_accuracy;
                    let deficit = target - actual;
                    text.push_str(&if russian {
                        format!("До порога точности не хватает {deficit} ед. ({actual} из {target}).\n")
                    } else {
                        format!("Accuracy is {deficit} rating below target ({actual} of {target}).\n")
                    });
                }
                AccuracyGoal::Percent(target) if stats.accuracy_white_percent + 1e-9 < target => {
                    let actual = stats.accuracy_white_percent;
                    let deficit = target - actual;
                    // Preserve small observed misses instead of displaying a zero
                    // deficit beside an apparently identical actual and target.
                    let precision = (2..=12)
                        .find(|&precision| {
                            format!("{actual:.precision$}") != format!("{target:.precision$}")
                                && format!("{deficit:.precision$}")
                                    .chars()
                                    .any(|c| matches!(c, '1'..='9'))
                        })
                        .unwrap_or(12);
                    let number = |value: f64| {
                        let number = format!("{value:.precision$}");
                        if russian {
                            number.replace('.', ",")
                        } else {
                            number
                        }
                    };
                    let (deficit, actual, target) = (number(deficit), number(actual), number(target));
                    text.push_str(&if russian {
                        format!("До порога точности не хватает {deficit} п.п. ({actual}% из {target}%).\n")
                    } else {
                        format!("Accuracy is {deficit} percentage points below target ({actual}% of {target}%).\n")
                    });
                }
                _ => {}
            }
        }
        if (full || request.alacrity_goal.is_some() || request.gcd.is_some())
            && stats.alacrity < alacrity
        {
            let actual = stats.alacrity;
            let deficit = alacrity - actual;
            let gcd_note = match (russian, effective_gcd) {
                (_, _) if request.lightning_alacrity == Some(swtor_core::alfe::LightningAlacrity::PolarityShift) => "",
                (true, Some(GcdTarget::Standard)) => " для цели ГКД 1,4 с",
                (true, Some(GcdTarget::Fast)) => " для цели ГКД 1,3 с",
                (false, Some(GcdTarget::Standard)) => " for target GCD 1.4s",
                (false, Some(GcdTarget::Fast)) => " for target GCD 1.3s",
                (_, None) => "",
            };
            text.push_str(&if russian {
                format!(
                    "До порога алакрити не хватает {deficit} ед. ({actual} из {alacrity}){gcd_note}.\n"
                )
            } else {
                format!(
                    "Alacrity is {deficit} rating below target ({actual} of {alacrity}){gcd_note}.\n"
                )
            });
        }
        let shield = request
            .shield_goal
            .unwrap_or(profile.stats_requirement.shield);
        if (profile.role == Role::Tank || request.shield_goal.is_some())
            && (full || request.shield_goal.is_some())
            && stats.shield < shield
        {
            let actual = stats.shield;
            let deficit = shield - actual;
            text.push_str(&if russian {
                format!("До порога щита не хватает {deficit} ед. ({actual} из {shield}).\n")
            } else {
                format!("Shield is {deficit} rating below target ({actual} of {shield}).\n")
            });
        }
    }
    for (label, actual, target, show_zero) in [
        (
            if russian {
                "Алакрити"
            } else {
                "Alacrity"
            },
            stats.alacrity,
            alacrity,
            effective_gcd.is_some(),
        ),
        (
            if russian { "Щит" } else { "Shield" },
            stats.shield,
            request
                .shield_goal
                .unwrap_or(profile.stats_requirement.shield),
            false,
        ),
    ] {
        if target > 0 || show_zero {
            text.push_str(&format!(
                "{label} {actual} {} {target} ({:+})\n",
                if russian { "из" } else { "of" },
                actual - target
            ));
        }
    }
    text.push_str(&format!("{} {}\n", if russian { "Рейтинг крита" } else { "Critical rating" }, stats.buffed_critical));
    let stim = if character.buffs.stim_accuracy {
        if russian {
            "Proficient — жёлтый"
        } else {
            "Proficient — yellow"
        }
    } else if character.buffs.stim_mastery {
        if russian {
            "Versatile — красный"
        } else {
            "Versatile — red"
        }
    } else if character.buffs.stim_endurance {
        if russian {
            "Fortitude — синий"
        } else {
            "Fortitude — blue"
        }
    } else {
        if russian {
            "нет"
        } else {
            "none"
        }
    };
    let guild = if character.buffs.guild_critical {
        summary_buff_label("guild_critical", russian)
    } else if character.buffs.guild_alacrity {
        summary_buff_label("guild_alacrity", russian)
    } else {
        if russian {
            "нет"
        } else {
            "none"
        }
    };
    text.push_str(&format!(
        "{}: {stim}\n{}: {guild}\n",
        if russian { "Стим" } else { "Stim" },
        if russian {
            "Гильдбафф"
        } else {
            "Guild bonus"
        }
    ));
    for (name, enabled) in [
        ("discipline_accuracy", character.buffs.discipline_accuracy),
        ("discipline_alacrity", character.buffs.discipline_alacrity),
    ] {
        if enabled {
            text.push_str(summary_buff_label(name, russian));
            text.push('\n');
        }
    }
    text.push_str(&format!(
        "\n{}:\n",
        if russian {
            "Экипировка"
        } else {
            "Equipment"
        }
    ));
    let labels = summary_slot_labels(russian);
    for (slot, owned) in character
        .equipment
        .iter()
        .enumerate()
        .filter_map(|(slot, owned)| owned.map(|owned| (slot, owned)))
    {
        if let Some(item) = catalog.items.get(owned.item) {
            text.push_str(&format!(
                "{}: {} ({})",
                labels[slot], item.name, item.rating
            ));
            if item.kalikoran_stat_change().is_some() {
                text.push_str(if russian { " — нужна платная смена стата" } else { " — requires a paid stat change" });
            }
            if let Some(mods) = character.modifications.get(&owned.id) {
                for owned in mods.iter().flatten() {
                    if let Some(item) = catalog.items.get(owned.item) {
                        text.push_str(&format!("; {} ({})", item.name, item.rating));
                    }
                }
            }
            text.push('\n');
        }
    }
    text.push_str(&format!(
        "\n{}: {:.2}% · {}: {} · {}: {}\n{}: {} · {}: {} · {}: {}",
        if russian {
            "Шанс крита"
        } else {
            "Critical chance"
        },
        stats.critical_chance_percent,
        if russian {
            "Здоровье"
        } else {
            "Health"
        },
        stats.health,
        if russian {
            "Мастерство"
        } else {
            "Mastery"
        },
        stats.buffed_mastery,
        if russian { "Мощность" } else { "Power" },
        stats.buffed_power,
        if russian {
            "Выносливость"
        } else {
            "Endurance"
        },
        stats.buffed_endurance,
        if russian { "Баланс" } else { "Balance" },
        character.balance
    ));
    text
}
#[cfg(test)]
#[path = "alfe/tests.rs"]
mod tests;
#[cfg(test)]
#[path = "alfe/grounded_contract_tests.rs"]
mod grounded_contract_tests;
#[cfg(test)]
#[path = "alfe/skill_live_tests.rs"]
mod skill_live_tests;
