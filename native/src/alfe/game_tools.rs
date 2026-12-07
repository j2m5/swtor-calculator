use super::ChatMessage;
#[path = "constraints.rs"]
pub(super) mod constraints;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use swtor_core::{
    alfe::{self, GameAction},
    Catalog, Character,
};

pub(super) fn grounded_build(conversation: &[ChatMessage]) -> Option<alfe::BuildRequest> {
    let scope = Scope::from_conversation(conversation);
    if scope.allowed.len() != 1 || !scope.allowed.contains("assemble") || scope.save {
        return None;
    }
    let text = request_text(conversation);
    let (helmet, text) = super::entity_helmet::parse(&text).ok()?;
    let constraints = constraints::parse(&text).ok()?;
    let ratings = super::ratings::parse(&constraints.residual).ok()?;
    let (profile, build_terms) = alfe::resolve_build_terms(&ratings.residual)?;
    if ratings.family_note(&profile, scope.russian).is_some() {
        return None;
    }
    let filler = words("я хочу собери собрать соберите создай дай билд комплект шмот снаряжение для ситх ситха в на дисциплине дисциплина спек спека спеке спеком пожалуйста мне полный готовый и i d would like want to build assemble please a an the for in discipline spec sith gear full and");
    let mut request = alfe::BuildRequest::for_discipline(&profile.name);
    request.gcd = constraints.gcd;
    if constraints.lightning_alacrity.is_some() && !profile.supports_lightning_alacrity() {
        return None;
    }
    request.lightning_alacrity = constraints.lightning_alacrity;
    request.guild = constraints.guild;
    request.rating = ratings.gear;
    request.armor_family = ratings.kalikoran_family.map(str::to_owned);
    request.entity_helmet = helmet.filter(|_| profile.role == alfe::Role::Damage);
    if let Some(augments) = ratings.augment_policy() {
        request.augments = augments;
    }
    // Consume complete modifiers so that an extra restriction cannot disappear.
    // Unknown words stay in the model's normal tool-and-clarification loop.
    let tokens = words(&build_terms);
    let mut remaining = tokens.as_slice();
    while !remaining.is_empty() {
        if let Some(length) = super::ratings::lowest_augment_phrase(remaining) {
            remaining = &remaining[length..];
            continue;
        }
        remaining = match remaining {
            ["с" | "with", rest @ ..] if super::ratings::lowest_augment_phrase(rest).is_some() => {
                rest
            }
            ["с", "нуля", rest @ ..] | ["from", "scratch", rest @ ..] => rest,
            ["чтобы", role, rest @ ..] if profile.recognizes_role(role) => rest,
            ["без", "аугментов", rest @ ..] | ["without" | "no", "augments", rest @ ..] =>
            {
                request.augments = alfe::Augments::None;
                rest
            }
            ["только", "оружие" | "оружия", rest @ ..]
            | ["only", "weapon" | "weapons", rest @ ..]
            | ["weapons", "only", rest @ ..] => {
                request.slots = Some(vec![7, 8]);
                rest
            }
            [word, rest @ ..] if filler.contains(word) || profile.recognizes_word(word) => rest,
            _ => return None,
        };
    }
    Some(request)
}

pub(super) fn split_question(russian: bool) -> &'static str {
    if russian {
        "Какие два разных рейтинга аугментов поставить поровну?"
    } else {
        "Which two augment ratings should I split evenly?"
    }
}

/// Stop invalid GCD requests before any model tool can mutate the character.
pub(super) fn gcd_question(conversation: &[ChatMessage], russian: bool) -> Option<String> {
    let text = request_text(conversation);
    let scope = Scope::from_conversation(conversation);
    if !scope.allowed.contains("assemble")
        && !(is_advice(&text) && (text.contains("build") || text.contains("билд")))
    {
        return None;
    }
    constraints::parse(&text).err()?;
    if russian {
        Some("Какой ГКД использовать — 1,3 или 1,4 секунды, и какой гильдейский бонус выбрать?".into())
    } else {
        Some("Which GCD should I use — 1.3 or 1.4 seconds, and which guild bonus?".into())
    }
}

/// Conservative execution gate independent of model output. Semantic item and
/// discipline resolution remains the model's job, grounded by catalog tools.
pub(super) struct Scope {
    pub allowed: BTreeSet<String>,
    pub save: bool,
    pub no_augments: bool,
    pub weapon_only: bool,
    pub russian: bool,
}
impl Scope {
    pub fn from_conversation(conversation: &[ChatMessage]) -> Self {
        let text = request_text(conversation);
        let mut scope = Self {
            allowed: BTreeSet::new(),
            save: false,
            no_augments: contains_any(
                &text,
                &["без ауг", "без аугм", "no augment", "without augment"],
            ),
            weapon_only: contains_any(&text, &["только оруж", "only weapon", "weapons only"]),
            russian: super::language::russian(conversation),
        };
        if is_advice(&text) {
            return scope;
        }
        let words = words(&text);
        let any = |forms: &[&str]| forms.iter().any(|v| words.contains(v));
        let build_command = any(&["собери", "собрать", "соберите", "создай", "assemble"])
            || words.windows(2).any(|pair| pair == ["дай", "билд"])
            || text.trim_start().starts_with("build ")
            || contains_any(
                &text,
                &[
                    "please build ",
                    "can you build ",
                    "could you build ",
                    "and build ",
                    "like to build ",
                    "want to build ",
                ],
            );
        if build_command
            && !contains_any(
                &text,
                &[
                    "не собирай",
                    "не собери",
                    "не собрать",
                    "не дай",
                    "не давай",
                    "не хочу",
                    "не хотел",
                    "don't build",
                    "do not build",
                    "don't want",
                    "do not want",
                    "not like",
                    "wouldn't",
                    "would not",
                ],
            )
        {
            scope.allowed.insert("assemble".into());
        }
        if any(&["купи", "купить", "купите", "закупи", "buy", "purchase"])
            && !contains_any(
                &text,
                &[
                    "не покупай",
                    "не купи",
                    "don't buy",
                    "do not buy",
                    "without buying",
                ],
            )
        {
            scope.allowed.insert("buy".into());
        }
        if any(&["надень", "одень", "экипируй", "экипировать", "equip"])
            && !contains_any(
                &text,
                &["не надевай", "не экипируй", "don't equip", "do not equip"],
            )
        {
            scope.allowed.insert("equip".into());
        }
        if any(&["сними", "снять", "unequip"]) {
            scope.allowed.insert("unequip".into());
        }
        if any(&[
            "установи",
            "установить",
            "поставь",
            "вставь",
            "install",
            "insert",
        ]) {
            scope.allowed.insert("install".into());
        }
        if any(&["извлеки", "извлечь", "вытащи", "extract", "remove"]) {
            scope.allowed.insert("extract".into());
        }
        let set_command = words.iter().enumerate().any(|(i, word)| {
            *word == "set" && !super::ratings::kalikoran_set_noun(&words[..i])
        });
        if set_command || any(&[
            "включи",
            "выключи",
            "активируй",
            "отключи",
            "enable",
            "disable",
            "activate",
            "apply",
            "выставь",
        ]) {
            scope
                .allowed
                .extend(["set_buff".into(), "apply_profile".into()]);
        }
        scope.save = any(&["сохрани", "сохранить", "сохраните", "сохраним", "save"])
            && !contains_any(
                &text,
                &[
                    "не сохраняй",
                    "не сохрани",
                    "не надо сохра",
                    "не нужно сохра",
                    "не хочу сохра",
                    "не будем сохра",
                    "можно ли сохра",
                    "могу ли я сохра",
                    "can i save",
                    "could i save",
                    "should i save",
                    "don't save",
                    "don’t save",
                    "not save",
                    "not to save",
                ],
            );
        if contains_any(
            &text,
            &[
                "только купи",
                "только купить",
                "only buy",
                "buy only",
                "just buy",
            ],
        ) {
            scope.allowed.retain(|v| v == "buy");
        }
        if purchase_without_equipping(&text).is_some() {
            // This exception only grants bag purchases. The complete closed
            // order parser must still reject any mixed or ambiguous remainder.
            scope.allowed.retain(|kind| kind == "buy");
            scope.save = false;
        }
        scope
    }
    pub fn validate(&self, actions: &[GameAction], catalog: &Catalog) -> Result<(), String> {
        if actions.is_empty() || actions.len() > 128 {
            return Err("Supply between 1 and 128 actions".into());
        }
        for action in actions {
            let value = serde_json::to_value(action).map_err(|e| e.to_string())?;
            let kind = value["type"].as_str().ok_or("Missing action type")?;
            if !self.allowed.contains(kind) {
                return Err(format!("Action {kind} is outside the player's request. This turn will not change the character."));
            }
            if self.no_augments {
                if kind == "assemble" && value["request"]["augments"] != "none" {
                    return Err("The player requested no augments; set augments to none".into());
                }
                if kind == "buy"
                    && value["item"]
                        .as_u64()
                        .and_then(|i| catalog.items.get(i as usize))
                        .is_some_and(|i| i.category == "augment")
                {
                    return Err("The player excluded augments".into());
                }
            }
            if self.weapon_only && kind == "assemble" {
                let slots = value["request"]["slots"]
                    .as_array()
                    .ok_or("The player requested weapons only; explicitly set slots [7,8]")?;
                if slots.is_empty() || slots.iter().any(|v| !matches!(v.as_u64(), Some(7 | 8))) {
                    return Err("Only weapon slots 7 and 8 were requested".into());
                }
            }
        }
        Ok(())
    }
}
/// Clarification replies and explicit confirmations of a still-unfulfilled
/// build inherit its user-written order. Completed requests never contribute
/// permissions to a new command.
pub(super) fn request_text(conversation: &[ChatMessage]) -> String {
    let last = conversation
        .iter()
        .rposition(|m| m.role == "user")
        .unwrap_or(0);
    let current = conversation
        .get(last)
        .map(|m| normalize_request(&m.content))
        .unwrap_or_default();
    let update = super::ratings::BuildUpdate::from_prompt(&current);
    let standalone = || {
        update
            .as_ref()
            .filter(|change| change.changes_guild_or_gcd())
            .and_then(|change| {
                let order = if super::language::russian(conversation) {
                    "собери билд"
                } else {
                    "build"
                };
                change.apply_to(order)
            })
            .unwrap_or_else(|| current.clone())
    };
    let Some(answer) = last
        .checked_sub(1)
        .and_then(|i| conversation.get(i))
        .filter(|m| m.role == "assistant")
    else {
        return standalone();
    };
    let Some(previous) = conversation[..last].iter().rposition(|m| m.role == "user") else {
        return standalone();
    };
    let offered_original = super::clarification::offered_reply(&answer.content, &current)
        .then(|| request_text(&conversation[..=previous]));
    let offered_reply = offered_original.as_ref().is_some_and(|original| option_fits_request(&current, original));
    if build_continuation(&current) && !offered_reply {
        return pending_build_text(&conversation[..last]).unwrap_or(current);
    }
    if build_nudge(&current) {
        return current;
    }
    let build_question = answer
        .content
        .starts_with("Какие предметы или бонусы нужно учесть в билде ")
        || answer
            .content
            .starts_with("Which items or bonuses should I use for the ");
    if build_question
        && is_clarification(&answer.content)
        && matches!(
            current.trim_end_matches(['.', '!', '?']).trim(),
            "я же написал какие"
                | "я же написал"
                | "я уже написал"
                | "я уже указал"
                | "я уже указала"
                | "я же написала какие"
                | "я же написала"
                | "я уже написала"
                | "i already said"
                | "i already specified"
                | "i already told you"
        )
    {
        return request_text(&conversation[..=previous]);
    }
    if is_clarification(&answer.content)
        && (current.split_whitespace().count() <= 10 || offered_reply)
        && !declines_request(&current)
        && (offered_reply || !is_advice(&current))
        && (offered_reply || !has_command(&current))
    {
        let original = offered_original.unwrap_or_else(|| request_text(&conversation[..=previous]));
        if [split_question(true), split_question(false)].contains(&answer.content.as_str()) {
            if let Some(completed) = super::ratings::complete_split(&original, &current) {
                let mut history = conversation[..previous].to_vec();
                history.push(ChatMessage { role: "user".into(), content: completed });
                return request_text(&history);
            }
        }
        if offered_reply && open_request(&original) && has_command(&current) {
            // An explicit visible action can refine an open request. Keep the
            // original restrictions, while leaving its action at the front.
            return format!("{current} {original}");
        }
        let question = answer.content.to_lowercase();
        if question.contains("гкд") || question.contains("gcd") {
            if let Some(updated) = constraints::gcd_reply(&original, &current) {
                return updated;
            }
        }
        if let Some(selected) = select_discipline(&original, &answer.content, &current) {
            return selected;
        }
        return format!("{original} {current}");
    }
    update
        .as_ref()
        .and_then(|change| {
            let explicit = change.changes_guild_or_gcd() || has_command(&current);
            revise_applied_build(&conversation[..last], change, explicit)
        })
        .unwrap_or_else(standalone)
}

fn revise_applied_build(
    mut history: &[ChatMessage],
    update: &super::ratings::BuildUpdate,
    explicit: bool,
) -> Option<String> {
    let mut intervening_discipline: Option<String> = None;
    while let [earlier @ .., order, receipt] = history {
        if order.role != "user" || receipt.role != "assistant" {
            return None;
        }
        let facts: Vec<Value> = match receipt.content.rsplit_once("\n[Calculator results] ") {
            Some((_, data)) => serde_json::from_str(data).ok()?,
            None => Vec::new(),
        };
        let applied = facts.iter().any(|entry| match entry["tool"].as_str() {
            Some("prepare_requested_build") => entry["result"].get("error").is_none(),
            Some("prepare_actions") => entry["result"].as_array().is_some_and(
                |actions| matches!(actions.as_slice(), [fact] if fact["action"] == "assemble"),
            ),
            _ => false,
        });
        if applied {
            let original = original_build_text(history, earlier.len(), &receipt.content);
            if let Some(name) = intervening_discipline {
                if alfe::resolve_discipline(&original).ok()?.name != name {
                    return None;
                }
            }
            let scope = scope_for_text(&original);
            if scope.save || scope.allowed.len() != 1 || !scope.allowed.contains("assemble") {
                return None;
            }
            let merged = update.apply_to(&original)?;
            let revised_scope = scope_for_text(&merged);
            return (!revised_scope.save && revised_scope.allowed == scope.allowed)
                .then_some(merged);
        }
        // Only an explicit rebuild may look past read-only results or a clarification
        // of a previous revision. A different pending order must keep its own context.
        if !explicit
            || !facts.iter().all(|fact| {
                matches!(
                    fact["tool"].as_str(),
                    Some(
                        "simulate"
                            | "simulate_requested_build"
                            | "read_character"
                            | "search_catalog"
                            | "clarify"
                    )
                )
            })
        {
            return None;
        }
        if is_clarification(&receipt.content) {
            super::ratings::BuildUpdate::from_prompt(&normalize_request(&order.content))?;
        } else if facts.is_empty() || facts.iter().any(|fact| fact["tool"] == "clarify") {
            return None;
        }
        match alfe::search_disciplines(&order.content).as_slice() {
            [] => {}
            [profile]
                if intervening_discipline
                    .as_ref()
                    .is_none_or(|name| name == &profile.name) =>
            {
                intervening_discipline = Some(profile.name.clone());
            }
            _ => return None,
        }
        history = earlier;
    }
    None
}

fn scope_for_text(text: &str) -> Scope {
    Scope::from_conversation(&[ChatMessage { role:"user".into(), content:text.into() }])
}

fn open_request(text: &str) -> bool {
    let scope = scope_for_text(text);
    scope.allowed.is_empty() && !scope.save && !is_advice(text)
}

/// Offered answers refine a specific order. A visible imperative may also
/// establish the action for an open request, retaining explicit restrictions.
pub(super) fn option_fits_request(option: &str, original: &str) -> bool {
    let requested = scope_for_text(original);
    let proposed = scope_for_text(option);
    if open_request(original) {
        let combined = scope_for_text(&format!("{option} {original}"));
        proposed.allowed.is_subset(&combined.allowed) && (!proposed.save || combined.save)
    } else {
        proposed.allowed.is_subset(&requested.allowed) && (!proposed.save || requested.save)
    }
}

fn build_continuation(text: &str) -> bool {
    if text.contains('?') {
        return false;
    }
    matches!(
        words(text).as_slice(),
        ["да" | "ок" | "хорошо" | "собирай" | "собери" | "yes" | "ok" | "okay" | "proceed"]
            | ["да", "собирай" | "собери"]
            | ["собирай" | "собери", "пожалуйста"]
            | ["по", "умолчанию"]
            | ["без", "пожеланий"]
            | ["go", "ahead"]
            | ["use", "defaults"]
            | ["no", "preferences"]
    )
}

fn build_nudge(text: &str) -> bool {
    matches!(text.trim(), "а?" | "ну?" | "well?")
}

fn build_nudge_question(profile: &str, russian: bool) -> String {
    if russian {
        format!("Собрать билд {profile} по твоему запросу?")
    } else {
        format!("Should I assemble the {profile} build you requested?")
    }
}

/// A nudge can ask for confirmation, but cannot authorize a build itself.
pub(super) fn pending_build_nudge(conversation: &[ChatMessage], russian: bool) -> Option<String> {
    let (latest, history) = conversation.split_last()?;
    if latest.role != "user" || !build_nudge(&normalize_request(&latest.content)) {
        return None;
    }
    let original = pending_build_text(history)?;
    let profile = alfe::resolve_discipline(&original).ok()?;
    Some(build_nudge_question(&profile.name, russian))
}

/// Recover only the short legacy promise loop, bounded to four pending replies.
/// The assistant can establish that work is pending, but never supply a missing
/// profile or replace constraints from the user's own order.
pub(super) fn pending_build_text(history: &[ChatMessage]) -> Option<String> {
    let mut history = &history[history.len().saturating_sub(12)..];
    let mut nudge_questions = Vec::new();
    for _ in 0..4 {
        let answer = history.last().filter(|m| m.role == "assistant")?;
        let text = answer.content.trim().to_lowercase();
        if text.len() > 2000
            || text.contains("[calculator results]")
            || contains_any(
                &text,
                &[
                    "билд собран",
                    "билд готов",
                    "build assembled",
                    "build complete",
                    "build is ready",
                    "purchased",
                    "bought ",
                    "changes applied",
                ],
            )
        {
            return None;
        }
        let bonus_question = is_clarification(&answer.content)
            && (text.starts_with("какие предметы или бонусы нужно учесть в билде ")
                || text.starts_with("which items or bonuses should i use for the "));
        let promise = contains_any(
            &text,
            &[
                "let me prepare the actions for your build",
                "let me prepare actions for your build",
                "подготовлю действия для вашего билда",
                "подготовлю действия для билда",
                "сейчас соберу билд",
            ],
        );
        let nudge_question = (text.starts_with("собрать билд ")
            && text.ends_with(" по твоему запросу?"))
            || (text.starts_with("should i assemble the ")
                && text.ends_with(" build you requested?"));
        if !bonus_question && !promise && !nudge_question {
            return None;
        }
        let previous = history.len().checked_sub(2)?;
        let user = history.get(previous).filter(|m| m.role == "user")?;
        let current = normalize_request(&user.content);
        if nudge_question {
            if !build_nudge(&current) {
                return None;
            }
            nudge_questions.push(text);
            history = &history[..previous];
            continue;
        }
        // The old model could repeat the same promise in response to "а?".
        // That exchange can be skipped while locating the original order.
        if build_continuation(&current) || (promise && build_nudge(&current)) {
            history = &history[..previous];
            continue;
        }
        let original = request_text(&history[..=previous]);
        let order = [ChatMessage {
            role: "user".into(),
            content: original.clone(),
        }];
        let scope = Scope::from_conversation(&order);
        if scope.save || scope.allowed != BTreeSet::from(["assemble".to_owned()]) {
            return None;
        }
        let profile = alfe::resolve_discipline(&original).ok()?;
        if nudge_questions.iter().any(|question| {
            *question != build_nudge_question(&profile.name, true).to_lowercase()
                && *question != build_nudge_question(&profile.name, false).to_lowercase()
        }) {
            return None;
        }
        // Verify every inherited reply back to the explicit order. A direct
        // order may have catalog constraints, but unrelated replies and facts
        // inside a clarification chain must not carry its authority forward.
        let mut origin = previous;
        loop {
            let user = history.get(origin).filter(|m| m.role == "user")?;
            let direct = Scope::from_conversation(std::slice::from_ref(user));
            if direct.allowed == BTreeSet::from(["assemble".to_owned()]) && !direct.save {
                return Some(original);
            }
            let question = history.get(origin.checked_sub(1)?)?;
            if question.role != "assistant"
                || question.content.contains("[Calculator results]")
                || !is_clarification(&question.content)
                || grounded_build(&[ChatMessage {
                    role: "user".into(),
                    content: format!("assemble {}", normalize_request(&user.content)),
                }])
                .is_none()
            {
                return None;
            }
            origin = origin.checked_sub(2)?;
        }
    }
    None
}

fn original_build_text(conversation: &[ChatMessage], previous: usize, answer: &str) -> String {
    let confirmed = answer
        .split_once("\n[Calculator results] ")
        .and_then(|(_, data)| serde_json::from_str::<Vec<Value>>(data).ok())
        .is_some_and(|reports| {
            reports.iter().any(|r| {
                r["tool"] == "prepare_requested_build"
                    && r["source"] == "confirmed_catalog_alternative"
            })
        });
    // The prompt for a confirmed build is just "yes". Its actual order is the
    // user turn before our offer, possibly itself a refinement or a reminder.
    if confirmed
        && previous >= 2
        && conversation[previous - 1].role == "assistant"
        && conversation[previous - 2].role == "user"
    {
        return request_text(&conversation[..previous - 1]);
    }
    request_text(&conversation[..=previous])
}

pub(super) fn discipline_question(profiles: &[alfe::Discipline], query: &str, russian: bool) -> String {
    let distinct_classes = profiles.windows(2).any(|p| p[0].bound_to_class != p[1].bound_to_class);
    let choices: Vec<_> = profiles.iter().map(|profile| {
        if distinct_classes {
            if let Some((class, spec)) = profile.mentioned_side(query) {
                return format!("{class} ({spec})");
            }
        }
        profile.name.clone()
    }).collect();
    if russian {
        format!(
            "Какую дисциплину использовать для билда — {}?",
            choices.join(" или ")
        )
    } else {
        format!(
            "Which discipline should I use for the build, {}?",
            choices.join(" or ")
        )
    }
}

fn select_discipline(original: &str, question: &str, answer: &str) -> Option<String> {
    let (question, _) = question
        .split_once("\n[Calculator results]")
        .unwrap_or((question, ""));
    if !question.starts_with("Какую дисциплину использовать")
        && !question.starts_with("Which discipline should I use")
    {
        return None;
    }
    let options = alfe::search_disciplines(original);
    let reply_options = alfe::search_disciplines(answer);
    if options.len() < 2
        || words(answer)
            .iter()
            .any(|w| matches!(*w, "или" | "либо" | "or"))
    {
        return None;
    }
    let mut matching = options.iter().filter(|p| reply_options.contains(p));
    let profile = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    // A class or role can disambiguate a choice, e.g. "Gunslinger" after
    // Vengeance or Virulence. Also carry everything the player just specified.
    let combined = format!("{original} {answer}");
    let reply_side = profile.mentioned_side(answer);
    if !words(original)
        .iter()
        .any(|w| matches!(*w, "или" | "либо" | "or"))
        && alfe::resolve_discipline(&combined).is_ok_and(|p| p == *profile)
        && reply_side.is_none_or(|side| profile.mentioned_side(&combined) == Some(side))
    {
        return Some(combined);
    }
    // Replace the choices we offered. Carry the original action and all gear
    // constraints, including numbers and negation, into the clarified order.
    let retained = original
        .split_whitespace()
        .filter(|part| {
            let terms = words(part);
            terms.is_empty()
                || !terms.iter().all(|w| {
                    matches!(*w, "или" | "либо" | "or")
                        || options.iter().any(|p| p.recognizes_word(w))
                })
        })
        .collect::<Vec<_>>()
        .join(" ");
    let mut resolved = format!("{retained} {answer}");
    if reply_options.len() > 1 {
        resolved.push(' ');
        resolved.push_str(&profile.name);
    }
    if reply_side.is_none() {
        if let Some((class, _)) = profile.mentioned_side(original) {
            resolved.push(' ');
            resolved.push_str(class);
        }
    }
    Some(resolved)
}

/// A question mark in a quoted title or a completed result is not a pending
/// order. Only a clear, standalone request for missing input can continue it.
pub(super) fn is_clarification(content: &str) -> bool {
    let (visible, facts) = content
        .split_once("\n[Calculator results]")
        .unwrap_or((content, ""));
    if [
        "\"tool\":\"buy_items\"",
        "\"tool\":\"buy_requested_item\"",
        "\"tool\":\"prepare_actions\"",
        "\"tool\":\"prepare_requested_build\"",
    ]
    .iter()
    .any(|tool| facts.contains(tool))
    {
        return false;
    }
    let text = visible.trim().to_lowercase();
    let structured = super::clarification::structured_question(visible, facts);
    if (!text.ends_with('?') && !structured) || text.len() > 1000 {
        return false;
    }
    if [
        "calculator result:",
        "фактический результат",
        "билд собран",
        "build assembled",
        "куплены",
        "куплено",
        "purchased",
        "bought ",
    ]
    .iter()
    .any(|marker| text.contains(marker))
    {
        return false;
    }
    if structured {
        return true;
    }
    [
        "какой ",
        "какую ",
        "какие ",
        "какого ",
        "который ",
        "сколько ",
        "куда ",
        "для какой ",
        "для какого ",
        "уточните",
        "what ",
        "which ",
        "how many ",
        "where ",
        "could you specify ",
        "can you specify ",
        "please specify ",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}
fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect()
}
pub(super) fn declines_request(text: &str) -> bool {
    let terms = words(text);
    let terms = match terms.as_slice() {
        [start @ .., "спасибо" | "пожалуйста" | "thanks" | "please"] => start,
        [start @ .., "thank", "you"] => start,
        other => other,
    };
    let terms = match terms {
        ["пожалуйста" | "please", rest @ ..] => rest,
        ["нет" | "no", rest @ ..] if !rest.is_empty() => rest,
        other => other,
    };
    matches!(
        terms,
        ["нет"
            | "отмена"
            | "отмени"
            | "отбой"
            | "передумал"
            | "передумала"
            | "no"
            | "cancel"
            | "stop"
            | "nevermind"]
            | ["не", "надо" | "нужно" | "собирай" | "покупай"]
            | ["never", "mind"]
            | ["cancel", "it" | "this" | "that"]
            | [
                "cancel",
                "the" | "this" | "that",
                "order" | "request" | "build"
            ]
            | [
                "отмени" | "отмените",
                "это" | "запрос" | "заказ" | "сборку" | "билд"
            ]
            | ["отмени" | "отмените", "этот", "запрос" | "заказ" | "билд"]
            | ["ничего", "не", "делай"]
    )
}
/// Normalize the small command vocabulary separately from catalog names. Keep
/// punctuation, numbers and the player's original chat message intact.
pub(super) fn normalize_request(input: &str) -> String {
    const COMMANDS: &[&str] = &[
        "собери",
        "соберите",
        "собрать",
        "создай",
        "купи",
        "купите",
        "купить",
        "посоветуй",
        "покажи",
        "посчитай",
        "build",
        "assemble",
        "purchase",
        "recommend",
        "simulate",
    ];
    const TERMS: &[&str] = &[
        "билд",
        "дисциплина",
        "дисциплине",
        "аугмент",
        "аугменты",
        "аугментов",
        "оружие",
        "только",
        "discipline",
        "augment",
        "augments",
        "weapon",
        "weapons",
        "without",
    ];
    let text = input.trim().to_lowercase().replace('ё', "е").replace(['’', '‘'], "'");
    let mut result = String::with_capacity(text.len());
    let mut pieces = text.split_inclusive(|c: char| !c.is_alphanumeric());
    while let Some(piece) = pieces.next() {
        let word = piece.trim_end_matches(|c: char| !c.is_alphanumeric());
        let command_position = matches!(
            result.trim(),
            "" | "хочу"
                | "я хочу"
                | "пожалуйста"
                | "пожалуйста,"
                | "please"
                | "can you"
                | "could you"
                | "i want to"
                | "i would like to"
                | "i'd like to"
        );
        let vocabulary = if command_position { COMMANDS } else { TERMS };
        let replacement = if let Some(term) = alfe::equipment_alias(word) {
            Some(term)
        } else if command_position && matches!(word, "пересобери" | "пересоберите" | "пересобрать") {
            Some("собери")
        } else if command_position && word == "rebuild" {
            Some("build")
        } else if command_position && matches!(word, "сделай" | "сделайте") {
            let object = pieces
                .clone()
                .map(|piece| piece.trim_end_matches(|c: char| !c.is_alphanumeric()))
                .find(|word| !matches!(*word, "" | "мне" | "пожалуйста" | "полный" | "готовый"));
            matches!(object, Some("билд" | "комплект" | "шмот" | "снаряжение")).then_some("собери")
        } else if matches!(word, "guild" | "built" | "builds")
            || word.chars().count() < 4
            || COMMANDS.contains(&word)
            || TERMS.contains(&word)
        {
            None
        } else {
            let mut candidates = vocabulary
                .iter()
                .filter_map(|&candidate| {
                    alfe::typo_distance(word, candidate).map(|d| (d, candidate))
                })
                .collect::<Vec<_>>();
            candidates.sort_unstable();
            candidates
                .first()
                .filter(|first| candidates.get(1).is_none_or(|next| first.0 < next.0))
                .map(|(_, candidate)| *candidate)
        };
        result.push_str(replacement.unwrap_or(word));
        result.push_str(&piece[word.len()..]);
    }
    result
}
fn contains_any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| text.contains(p))
}
pub(super) fn is_advice(text: &str) -> bool {
    preview_only(text)
        || text.starts_with("preview ")
        || text.starts_with("does ")
        || text.starts_with("is ")
        || text.starts_with("try on ")
        || text.starts_with("примерь ")
        || text.starts_with("примерить ")
        || contains_any(
            text,
            &[
                "посоветуй",
                "посчитай",
                "рассчитай",
                "сколько ",
                "что будет",
                "что значит",
                "что означает",
                "что такое",
                "покажи",
                "объясни",
                "только совет",
                "ничего не меняй",
                "ничего не покупай",
                "без изменений",
                "calculate",
                "simulate",
                "what if",
                "how much",
                "advise",
                "recommend",
                "explain",
                "show me",
                "read only",
                "read-only",
                "do not change",
                "don't change",
            ],
        )
        || words(text).iter().any(|w| {
            [
                "what",
                "which",
                "why",
                "how",
                "if",
                "если",
                "какой",
                "какая",
                "какие",
                "почему",
                "как",
            ]
            .contains(w)
        })
}

// These clauses explicitly request a calculation without applying the build.
// Saving restrictions alone do not turn an equip request into a preview.
const PREVIEW_CLAUSES: &[&str] = &[
    "хочу только посмотреть результат",
    "только посмотреть результат",
    "хочу только посмотреть",
    "только посмотреть",
    "ничего не надевай",
    "не надевай",
    "не экипируй",
    "ничего не меняй",
    "без изменений",
    "just show the result",
    "only show the result",
    "just preview",
    "only preview",
    "preview only",
    "do not equip",
    "don't equip",
    "don’t equip",
    "read-only",
    "read only",
    "do not change",
    "don't change",
];

pub(super) fn preview_only(text: &str) -> bool {
    contains_any(text, PREVIEW_CLAUSES) && purchase_without_equipping(text).is_none()
}

/// A separate final prohibition on equipping does not cancel an explicit
/// purchase. Identity, quantity and the complete remaining order still need
/// the closed purchase parser and ordinary action validation.
pub(super) fn purchase_without_equipping(text: &str) -> Option<&str> {
    let text = text.trim().trim_end_matches(['.', '!']).trim_end();
    let prefix = [
        "do not equip them", "do not equip it", "do not equip anything", "do not equip",
        "don't equip them", "don't equip it", "don't equip anything", "don't equip",
        "don’t equip them", "don’t equip it", "don’t equip",
        "не надевай их", "не надевай его", "ничего не надевай", "не надевай",
        "не экипируй их", "не экипируй его", "не экипируй",
    ].into_iter().find_map(|suffix| text.strip_suffix(suffix))?;
    // Require a clause boundary; a matching fragment in a title is not a
    // player instruction. Normalize only this independent terminal clause.
    if !prefix.ends_with(|c: char| c.is_whitespace() || matches!(c, ',' | ';')) {
        return None;
    }
    let prefix = prefix.trim_end().trim_end_matches([',', ';']).trim_end();
    let prefix = [" but", " and", " но", " и"].into_iter()
        .find_map(|separator| prefix.strip_suffix(separator)).unwrap_or(prefix)
        .trim_end().trim_end_matches([',', ';']).trim_end();
    if !(prefix.starts_with("buy ") || prefix.starts_with("купи "))
        || prefix.contains(['?', '\n']) || contains_any(prefix, PREVIEW_CLAUSES) || is_advice(prefix)
    {
        return None;
    }
    Some(prefix)
}

/// Remove complete preview clauses, preserving independent slot restrictions,
/// numbers and unknown modifiers for the regular grounding/validation gates.
pub(super) fn without_preview_modifiers(text: &str) -> String {
    let mut residual = text.to_owned();
    for phrase in [
        "ничего не надевай и не сохраняй",
        "не надевай и не сохраняй",
        "do not equip or save",
        "don't equip or save",
        "don’t equip or save",
        "do not equip and do not save",
        "don't equip and don't save",
        "don’t equip and don’t save",
        "do not save",
        "don't save",
        "don’t save",
        "не сохраняй",
    ]
    .into_iter()
    .chain(PREVIEW_CLAUSES.iter().copied())
    {
        residual = residual.replace(phrase, " ");
    }
    residual
}
fn has_command(text: &str) -> bool {
    let words = words(text);
    words.windows(2).any(|pair| pair == ["дай", "билд"])
        || words.iter().any(|w| {
            [
                "отмени",
                "отмените",
                "отмена",
                "передумал",
                "передумала",
                "cancel",
                "stop",
                "купи",
                "купить",
                "собери",
                "собрать",
                "надень",
                "поставь",
                "сохрани",
                "save",
                "buy",
                "build",
                "install",
                "equip",
                "extract",
            ]
            .contains(w)
        })
}

pub(super) fn snapshot(catalog: &Catalog, character: &Character) -> Value {
    let describe = |owned: swtor_core::OwnedItem| {
        let mut entry = item(catalog, owned.item);
        entry["id"] = json!(owned.id);
        entry["installed"] = json!(character.modifications.get(&owned.id).map(|sockets| {
            sockets.iter().enumerate().map(|(socket,owned)|{
            owned.map(|owned|json!({"socket":socket,"id":owned.id,"item":item(catalog,owned.item)}))
        }).collect::<Vec<_>>()
        }));
        entry
    };
    json!({"balance":character.balance,"stats":character.stats(catalog),"buffs":character.buffs,
        "buff_details":super::bonuses::facts(&character.buffs, false),
        "equipment":character.equipment.iter().enumerate().map(|(slot,owned)|json!({"slot":slot,"category":swtor_core::EQUIPMENT_SLOTS[slot],"item":owned.map(describe)})).collect::<Vec<_>>(),
        "inventory":character.inventory.iter().enumerate().filter_map(|(slot,owned)|owned.map(|owned|json!({"bag_slot":slot,"item":describe(owned)}))).collect::<Vec<_>>()})
}

/// Keep full simulation evidence locally. The model needs the loadout and computed stats
/// to compare previews, without receiving every catalog item and buff definition on every step.
pub(super) fn model_tool_content(name: &str, result: &Value) -> String {
    if matches!(name, "analyze_gear" | "plan_augments") && result.get("error").is_none() {
        return json!({"source":"calculator","simulation":true,"facts":result["facts"]}).to_string();
    }
    let full_build = result["facts"]
        .as_array()
        .is_some_and(|facts| matches!(facts.as_slice(), [fact] if fact["action"] == "assemble"));
    if name != "simulate" || result["simulation"] != true || !full_build {
        return result.to_string();
    }
    let character = &result["character"];
    let equipment: Vec<_> = character["equipment"].as_array().into_iter().flatten()
        .filter(|slot| !slot["item"].is_null())
        .map(|slot| {
            let item = &slot["item"];
            let installed: Vec<_> = item["installed"].as_array().into_iter().flatten()
                .filter(|socket| !socket.is_null())
                .map(|socket| json!({"socket":socket["socket"],"item":socket["item"]["item"],"name":socket["item"]["name"]}))
                .collect();
            json!({"slot":slot["slot"],"item":item["item"],"name":item["name"],"rating":item["rating"],"installed":installed})
        }).collect();
    json!({"simulation":true,"facts":result["facts"],"cost":result["cost"],
           "character":{"stats":character["stats"],"buffs":character["buffs"],"balance":character["balance"],"equipment":equipment}}).to_string()
}

fn item(catalog: &Catalog, index: usize) -> Value {
    let Some(i) = catalog.items.get(index) else { return Value::Null };
    let mut entry = json!({"item":index,"name":i.name,"category":i.category,"rating":i.rating,"quality":i.quality,"archived":i.is_archived(),"price":i.price,"stats":i.stats,"components":i.components});
    if let Some(family) = i.kalikoran_family() {
        entry["kalikoran_family"] = json!(family);
        entry["stat_change"] = json!(i.kalikoran_stat_change());
    }
    entry
}
pub(super) fn search(catalog: &Catalog, args: &Value) -> Result<Value, String> {
    let query = args["query"].as_str().unwrap_or_default().to_lowercase();
    let category = args["category"].as_str().unwrap_or_default();
    let rating = args["rating"].as_u64();
    let offset = args["offset"]
        .as_u64()
        .unwrap_or(0)
        .min(catalog.items.len() as u64) as usize;
    let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 40) as usize;
    let found = super::catalog_names::search(catalog, &query, category, rating);
    Ok(
        json!({"total":found.len(),"offset":offset,"items":found.into_iter().skip(offset).take(limit).map(|i|item(catalog,i)).collect::<Vec<_>>()}),
    )
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
fn tool(name: &str, description: &str, parameters: Value) -> Value {
    json!({"type":"function","function":{"name":name,"description":description,"parameters":parameters}})
}
pub(super) fn schemas(scope: &Scope) -> Vec<Value> {
    let int = json!({"type":"integer","minimum":0});
    let string = json!({"type":"string"});
    let goal = json!({"anyOf":[object(json!({"rating":int}),&["rating"]),object(json!({"percent":{"type":"number"}}),&["percent"])]});
    let build = object(
        json!({"discipline":string,"slots":{"type":"array","items":{"type":"integer","minimum":0,"maximum":13}},
        "augments":{"anyOf":[{"type":"string","enum":["lowest","none"]},object(json!({"rating":int}),&["rating"]),
            object(json!({"split":{"type":"array","items":{"type":"integer","minimum":1},"minItems":2,"maxItems":2,"uniqueItems":true,
                "description":"Two augment ratings requested in equal numbers. With an odd number of sockets the higher rating gets the extra socket."}}), &["split"])]},
        "rating":int,"guild":{"type":"string","enum":["fortune","alacrity","none"]},
        "armor_family":{"type":"string","enum":["Decimator","Quickstrike","Lifebinder","Everguard","Guardkeeper"],"description":"Only for an explicitly ordered armor set. Otherwise omit to mix stock pieces."},
        "entity_helmet":{"type":"boolean","description":"DPS helmet choice. True keeps all Accuracy outside the helmet and its sockets for an Entity mask swap. False allows Accuracy in the helmet."},
        "gcd":{"type":"string","enum":["1.4","1.3"],"description":"Player's sustained GCD choice. Ask for this on full damage builds. Both targets work with or without Zeal."},
        "lightning_alacrity":{"type":"string","enum":["unbuffed","full_stacks","polarity_shift"],"description":"Required player choice for full Lightning/Telekinetics builds only. polarity_shift checks five stacks both outside and during the cooldown."},
        "stim":{"type":"string","enum":["versatile","proficient","fortitude","none"]},"accuracy_goal":goal,"alacrity_goal":int,"shield_goal":int,
        "dps_priority":{"type":"string","enum":["accuracy","balanced"]},
        "alacrity_reserve":{"type":"string","enum":["none","range150_to200"]},
        "modular":{"type":"object","additionalProperties":{"type":"integer","minimum":0}}}),
        &["discipline"],
    );
    let mut actions = json!({"type":"array","minItems":1,"maxItems":128,"items":{"anyOf":[
        object(json!({"type":{"const":"buy"},"item":int,"quantity":{"type":"integer","minimum":1,"maximum":108}}),&["type","item","quantity"]),
        object(json!({"type":{"enum":["equip","unequip"]},"id":int}),&["type","id"]),
        object(json!({"type":{"const":"install"},"parent_id":int,"modification_id":int}),&["type","parent_id","modification_id"]),
        object(json!({"type":{"const":"extract"},"parent_id":int,"socket":int}),&["type","parent_id","socket"]),
        object(json!({"type":{"const":"set_buff"},"index":{"type":"integer","minimum":0,"maximum":17},"enabled":{"type":"boolean"}}),&["type","index","enabled"]),
        object(json!({"type":{"const":"apply_profile"},"discipline":string,"guild":{"type":"string","enum":["fortune","alacrity","none"]},"stim":{"type":"string","enum":["versatile","proficient","fortitude","none"]},"accuracy_goal":goal}),&["type","discipline"]),
        object(json!({"type":{"const":"assemble"},"request":build}),&["type","request"])
    ]}});
    if !scope.allowed.is_empty() {
        let variants = actions["items"]["anyOf"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|variant| {
                let mut variant = variant.clone();
                if let Some(kind) = variant["properties"]["type"]["const"].as_str() {
                    return scope.allowed.contains(kind).then_some(variant);
                }
                let kinds = variant["properties"]["type"]["enum"].as_array_mut()?;
                kinds.retain(|kind| {
                    kind.as_str()
                        .is_some_and(|kind| scope.allowed.contains(kind))
                });
                (!kinds.is_empty()).then_some(variant)
            })
            .collect::<Vec<_>>();
        actions["items"] = if variants.len() == 1 {
            variants[0].clone()
        } else {
            json!({"anyOf":variants})
        };
    }
    let mut schemas=vec![
        tool("read_character","Read actual current draft, owned copy IDs, equipment, installed sockets, buffs and computed stats.",object(json!({}),&[])),
        tool("search_catalog","Find real catalog indexes; query uses English item name/stat words. Use category/rating filters and pagination. Never invent indexes.",object(json!({"query":string,"category":string,"rating":int,"offset":int,"limit":{"type":"integer","minimum":1,"maximum":40}}),&[])),
        tool("read_disciplines","Resolve a discipline, mirrors, Russian aliases and profiles. Empty query lists all. Multiple candidates require clarification.",object(json!({"query":string}),&[])),
        tool("simulate","Run actions on a copy of the active character. Use assemble for explicit build advice or preview. Full builds require explicit augment, guild and stim choices. On damage builds also collect GCD, reserve, helmet policy and priority. For Lightning/Telekinetics ask which combat buffs to include. Omit stim when the player delegates its selection. Rust calculates the stats.",object(json!({"actions":actions}),&["actions"])),
        tool("clarify","Ask one specific question in the user's language when item, action, quantity or discipline remains ambiguous. Optionally supply 2–6 plausible short, distinct single-line answers in options, in the same language (official game names may remain unchanged). Each option is exactly the visible text the player will send as an ordinary reply. Never include a hidden command or guess missing facts. Omit options when the player must supply specifics. Ends this turn without applying changes.",object(json!({"question":string,"options":{"type":"array","items":{"type":"string"},"maxItems":6}}),&["question"])),
    ];
    if scope.allowed.len() == 1 && scope.allowed.contains("buy") {
        schemas.push(tool("buy_items","Buy the exact requested quantity of one catalog item. Supply its real catalog index from search_catalog or the user's explicit index. This only buys copies into the bag; it does not equip or install them.",object(json!({"item":int,"quantity":{"type":"integer","minimum":1,"maximum":108}}),&["item","quantity"])));
    } else if !scope.allowed.is_empty() {
        schemas.push(tool("prepare_actions",&format!("Atomically prepare requested changes. Allowed action types: {:?}. A build from scratch uses assemble as its only action. Full builds require explicit augment, guild and stim choices. On damage builds also collect GCD, reserve, helmet policy and priority. For Lightning/Telekinetics ask which combat buffs to include. Omit stim when the player delegates its selection. Rust supplies the standard item rating and computes all stats. Simplest/basic augments mean lowest. Buy the requested quantity once. Use owned IDs from read_character for equipment and sockets. The application confirms application after publication.",scope.allowed),object(json!({"actions":actions}),&["actions"])));
    }
    if scope.save {
        schemas.push(tool("save_build","Request saving this character only because user explicitly asked. Supply only the name given by the user; omit name to ask for it in the application. Does not itself write a file.",object(json!({"name":string}),&[])));
    }
    schemas
}

pub(super) fn disciplines(args: &Value) -> Value {
    let query = args["query"].as_str().unwrap_or_default();
    let profiles = if query.trim().is_empty() {
        alfe::profiles()
    } else {
        alfe::search_disciplines(query)
    };
    let mut result = json!({"profiles":profiles,"defaults":alfe::build_defaults(),
        "buff_indices":["class_mastery","class_power","class_critical","class_endurance","companion_health","companion_multiplier","companion_healing","companion_critical","companion_accuracy","stim_accuracy","stim_mastery","stim_endurance","datacron_mastery","datacron_endurance","discipline_alacrity","discipline_accuracy","guild_alacrity","guild_critical"]});
    result["stat_level"] = json!(swtor_core::Stats::LEVEL);
    for (index, profile) in profiles.iter().enumerate() {
        result["profiles"][index]["base_set"] = json!(profile.kalikoran_family());
        result["profiles"][index]["compatible_armor_sets"] = json!(profile.kalikoran_armor_families());
        if profile.supports_lightning_alacrity() && !query.trim().is_empty() {
            use alfe::LightningAlacrity::{FullStacks, PolarityShift, Unbuffed};
            let mut rows = Vec::new();
            for mode in [Unbuffed, FullStacks, PolarityShift] {
                for zeal in [false, true] {
                    let buffs = swtor_core::Buffs { guild_alacrity: zeal, ..Default::default() };
                    let mut request = alfe::BuildRequest::for_discipline(&profile.name);
                    request.lightning_alacrity = Some(mode);
                    request.gcd = Some(alfe::GcdTarget::Standard);
                    let standard = request.gcd_windows(&buffs);
                    request.gcd = Some(alfe::GcdTarget::Fast);
                    rows.push(json!({"mode":mode,"zeal":zeal,"1.4":standard,"1.3":request.gcd_windows(&buffs)}));
                }
            }
            result["profiles"][index]["lightning_gcd_windows"] = json!(rows);
        }
    }
    let mut buffs = swtor_core::Buffs::default();
    buffs.companion_accuracy = true;
    let with_companion = swtor_core::Stats::accuracy_rating_floor(110.0, &buffs);
    buffs.companion_accuracy = false;
    result["accuracy_110"] = json!({"with_companion":with_companion,
        "without_companion":swtor_core::Stats::accuracy_rating_floor(110.0, &buffs)});
    result["gcd_floors"] = json!([(false,false),(true,false),(false,true),(true,true)]
        .into_iter().map(|(discipline,guild)| {
            let mut buffs = swtor_core::Buffs::default();
            buffs.discipline_alacrity = discipline;
            buffs.guild_alacrity = guild;
            json!({"bonus_percent":u32::from(discipline)*3+u32::from(guild)*5,
                "1.4":swtor_core::Stats::alacrity_rating_floor(1.4,&buffs),
                "1.3":swtor_core::Stats::alacrity_rating_floor(1.3,&buffs)})
        }).collect::<Vec<_>>());
    if !query.trim().is_empty() {
        for (index, profile) in profiles.iter().enumerate() {
            if let Some((class, discipline)) = profile.mentioned_side(query) {
                result["profiles"][index]["requestedSide"] =
                    json!({"class":class, "discipline":discipline});
            }
        }
    }
    result
}

#[cfg(test)]
mod request_language_tests {
    use super::*;

    #[test]
    fn lightning_contract_offers_typed_modes_and_verified_windows_only_for_the_two_mirrors() {
        let scope = Scope::from_conversation(&[message("user", "Build Lightning")]);
        let tools = schemas(&scope);
        let prepare = tools.iter().find(|t| t["function"]["name"] == "prepare_actions").unwrap();
        let props = &prepare["function"]["parameters"]["properties"]["actions"]["items"]["properties"]["request"]["properties"];
        assert_eq!(props["lightning_alacrity"]["enum"], json!(["unbuffed", "full_stacks", "polarity_shift"]));
        for side in ["Lightning", "Telekinetics"] {
            let result = disciplines(&json!({"query": side}));
            let windows = result["profiles"][0]["lightning_gcd_windows"].as_array().unwrap();
            let row = windows.iter().find(|r| r["mode"] == "polarity_shift" && r["zeal"] == false).unwrap();
            assert_eq!(row["1.3"]["sustained"], json!({"seconds":1.3,"floor":3409}));
            assert_eq!(row["1.3"]["burst"], json!({"seconds":1.1,"floor":3820}));
            assert_eq!(row["1.4"]["sustained"]["floor"], 595);
            assert_eq!(row["1.4"]["burst"], json!({"seconds":1.2,"floor":0}));
        }
        assert!(disciplines(&json!({"query":"Arsenal"}))["profiles"][0].get("lightning_gcd_windows").is_none());
    }

    #[test]
    fn lightning_contract_summary_names_both_combat_windows_in_the_chat_language() {
        let catalog = Catalog::load();
        let mut request = alfe::BuildRequest::for_discipline("Telekinetics");
        request.gcd = Some(alfe::GcdTarget::Fast);
        request.lightning_alacrity = Some(alfe::LightningAlacrity::PolarityShift);
        let character = Character::default();
        for (russian, expected) in [(true, ["1,3 с", "1,1 с"]), (false, ["1.3s", "1.1s"])] {
            let summary = super::super::build_summary(&catalog, &character, &request, true, russian, "Telekinetics");
            let line = |name: &str| summary.lines().find(|line| line.contains(name)).unwrap_or("");
            assert!(line(expected[0]).contains("3409"), "{summary}");
            assert!(line(expected[1]).contains("3820") && line(expected[1]).contains("Mental Alacrity"), "{summary}");
        }
    }

    #[test]
    fn lightning_contract_preview_prefix_keeps_both_windows_and_has_no_equip_permission() {
        let query = "Preview a Telekinetics build with GCD 1.3, five stacks with Mental Alacrity, 318 augments, no guild bonus, yellow stim, no reserve, balance, regular helmet";
        assert!(Scope::from_conversation(&[message("user", query)]).allowed.is_empty());
        let draft = super::super::build_choices::BuildDraft::start(query, &Catalog::load(), false).unwrap();
        assert_eq!(draft.mode, super::super::build_choices::BuildMode::Preview);
        assert_eq!(draft.to_request().unwrap().lightning_alacrity, Some(alfe::LightningAlacrity::PolarityShift));
    }

    #[test]
    fn fresh_tank_build_with_simple_augments_uses_solver_defaults() {
        for text in [
            "Собери с нуля билд на ПТ танка с самыми простыми аугментами.",
            "Build Shield Tech from scratch with the simplest augments",
            "Assemble Shield Tech with basic augments",
        ] {
            let chat = [message("user", text)];
            let request = grounded_build(&chat).expect(text);
            assert_eq!(
                request.discipline, "Shield Tech/Shield Specialist",
                "{text}"
            );
            assert_eq!(request.augments, alfe::Augments::Lowest, "{text}");
            assert_eq!(request.rating, None, "{text}");
            assert_eq!(request.slots, None, "{text}");
            let actions = [GameAction::Assemble { request }];
            let catalog = Catalog::load();
            super::super::validation::OrderValidation::new(&chat)
                .check(&actions, &[], &Character::default(), &catalog)
                .unwrap();
            let built = alfe::prepare(&catalog, &Character::default(), &actions).unwrap();
            assert_eq!(
                built.character.equipment.iter().flatten().count(),
                14,
                "{text}"
            );
        }
    }

    #[test]
    fn explicit_preview_builds_ground_without_mutation_permissions() {
        for text in [
            "Посоветуй билд на джагу в венге с Zeal и ГКД 1,3. Хочу только посмотреть результат, ничего не надевай и не сохраняй.",
            "Собери билд на джагу в венге с Zeal и ГКД 1,3, только посмотреть.",
            "Build Vengeance with Zeal and GCD 1.3, just preview, don't equip or save.",
            "Собери Vengeance с Zeal и GCD 1.3, just preview, don't equip.",
            "Build Vengeance with Zeal and GCD 1.3, don’t equip.",
        ] {
            let chat = [message("user", text)];
            let scope = Scope::from_conversation(&chat);
            assert!(scope.allowed.is_empty(), "{text}: {:?}", scope.allowed);
            assert!(!scope.save, "{text}");
            assert!(grounded_build(&chat).is_none(), "{text}");
            let request = super::super::grounded_build_advice(&chat).expect(text);
            assert_eq!(request.discipline, "Vengeance/Vigilance", "{text}");
            assert_eq!(request.slots, None, "{text}");
            let actions = [GameAction::Assemble { request }];
            super::super::validation::OrderValidation::new(&chat)
                .check(&actions, &[], &Character::default(), &Catalog::load())
                .unwrap_or_else(|error| panic!("{text}: {error}"));
        }
        for text in [
            "Build Guardian, just preview", // unresolved discipline
            "Build Vengeance, just preview, keep my implants",
            "Build Vengeance, just preview, only helmets",
        ] {
            assert!(
                super::super::grounded_build_advice(&[message("user", text)]).is_none(),
                "{text}"
            );
        }
    }

    #[test]
    fn discipline_tool_reports_the_requested_mirror() {
        let found = disciplines(&json!({"query":"сейдж хил"}));
        assert_eq!(
            found["profiles"][0]["requestedSide"],
            json!({"class":"Sage","discipline":"Seer"})
        );
        assert_eq!(found["profiles"][0]["name"], "Corruption/Seer");
        assert!(disciplines(&json!({"query":"Corruption"}))["profiles"][0]
            .get("requestedSide")
            .is_none());
    }

    fn message(role: &str, content: &str) -> ChatMessage {
        serde_json::from_value(json!({"role": role, "content": content})).unwrap()
    }

    const LEGACY_PROMISE: &str = "The correct discipline for your build is **Darkness/Kinetic Combat**. Let me prepare the actions for your build.";

    #[test]
    fn exact_legacy_assassin_requests_resolve_from_user_words() {
        for text in [
            "собери билд на сина танка",
            "собери билд на ассассина танка",
            "собери билд на сина в даркнесс",
        ] {
            let chat = [message("user", text)];
            let normalized = request_text(&chat);
            let choices = alfe::search_disciplines(&normalized);
            assert_eq!(choices.len(), 1, "{text}: {normalized}: {choices:?}");
            let request = grounded_build(&chat).expect(text);
            assert_eq!(request.discipline, "Darkness/Kinetic Combat", "{text}");
        }
    }

    #[test]
    fn legacy_unfulfilled_build_reuses_the_user_order_after_explicit_confirmation() {
        let mut chat = vec![
            message("user", "собери билд на сина танка"),
            message("assistant", "Какую дисциплину использовать для билда?"),
            message("user", "даркнесс"),
            message("assistant", LEGACY_PROMISE),
        ];
        for reply in ["да", "собирай"] {
            chat.push(message("user", reply));
            let request = grounded_build(&chat).expect(reply);
            assert_eq!(request.discipline, "Darkness/Kinetic Combat");
            assert!(!request_text(&chat).contains("correct discipline"));
            chat.push(message("assistant", LEGACY_PROMISE));
        }
        // The failed empty turn in the old binary was not stored in history.
        chat.push(message("user", "а?"));
        assert!(Scope::from_conversation(&chat).allowed.is_empty());
        assert!(grounded_build(&chat).is_none());
    }

    #[test]
    fn a_repeated_old_promise_after_a_nudge_keeps_an_unfilled_order_available() {
        // Failed turns are visible in the UI but omitted from conversation().
        let mut history = vec![
            message("user", "собери билд на сина танка"),
            message("assistant", "Какую дисциплину использовать для билда?"),
            message("user", "даркнесс"),
            message("assistant", LEGACY_PROMISE),
            message("user", "да"),
            message("assistant", LEGACY_PROMISE),
            message("user", "а?"),
            message("assistant", LEGACY_PROMISE),
        ];
        let mut direct = history.clone();
        direct.push(message("user", "собирай"));
        assert_eq!(
            grounded_build(&direct).expect("old chat").discipline,
            "Darkness/Kinetic Combat"
        );

        history.push(message("user", "а?"));
        assert!(grounded_build(&history).is_none());
        let question = pending_build_nudge(&history, true).expect("ask before acting");
        history.push(message("assistant", &question));
        history.push(message("user", "да"));
        assert_eq!(
            grounded_build(&history)
                .expect("confirmed nudge")
                .discipline,
            "Darkness/Kinetic Combat"
        );
    }

    #[test]
    fn legacy_nudge_confirmation_preserves_the_pending_order_and_its_constraints() {
        for (nudge, question) in [
            (
                "а?",
                "Собрать билд Darkness/Kinetic Combat по твоему запросу?",
            ),
            (
                "ну?",
                "Собрать билд Darkness/Kinetic Combat по твоему запросу?",
            ),
            (
                "well?",
                "Should I assemble the Darkness/Kinetic Combat build you requested?",
            ),
        ] {
            let mut chat = vec![
                message(
                    "user",
                    "собери билд на сина в даркнесс только оружие без аугментов",
                ),
                message("assistant", LEGACY_PROMISE),
                message("user", nudge),
            ];
            assert!(
                Scope::from_conversation(&chat).allowed.is_empty(),
                "{nudge}"
            );
            assert_eq!(
                pending_build_nudge(&chat, nudge != "well?"),
                Some(question.into())
            );
            chat.push(message("assistant", question));
            chat.push(message("user", "да"));
            let request = grounded_build(&chat).expect(nudge);
            assert_eq!(request.discipline, "Darkness/Kinetic Combat");
            assert_eq!(request.augments, alfe::Augments::None);
            assert_eq!(request.slots, Some(vec![7, 8]));
        }
        let chat = [
            message("user", "собери билд на сина танка"),
            message(
                "assistant",
                "Какие предметы или бонусы нужно учесть в билде Darkness/Kinetic Combat?",
            ),
            message("user", "а?"),
        ];
        assert!(Scope::from_conversation(&chat).allowed.is_empty());
        assert_eq!(
            pending_build_nudge(&chat, true),
            Some("Собрать билд Darkness/Kinetic Combat по твоему запросу?".into())
        );
        for answer in [
            "Билд собран.",
            "Let me prepare the actions for your build.\n[Calculator results] [{\"tool\":\"prepare_requested_build\"}]",
            "Here is some information about Darkness.",
        ] {
            let chat = [message("user", "собери билд на сина танка"), message("assistant", answer), message("user", "а?")];
            assert_eq!(pending_build_nudge(&chat, true), None, "{answer}");
        }
        let chat = [
            message("user", "собери билд на сина танка"),
            message("assistant", LEGACY_PROMISE),
            message("user", "а?"),
            message(
                "assistant",
                "Собрать билд Deception/Infiltration по твоему запросу?",
            ),
            message("user", "да"),
        ];
        assert!(
            Scope::from_conversation(&chat).allowed.is_empty(),
            "an assistant question cannot change the user-selected profile"
        );
    }

    #[test]
    fn legacy_offered_list_selection_and_bounded_confirmation_stay_user_grounded() {
        let mut chat = vec![
            message("user", "собери билд на ассассина танка только оружие без аугментов"),
            message("assistant", "Какую дисциплину использовать для билда — Darkness/Kinetic Combat или Deception/Infiltration или Hatred/Serenity?"),
            message("user", "Darkness"),
            message("assistant", "Какие предметы или бонусы нужно учесть в билде Darkness/Kinetic Combat?"),
            message("user", "собирай"),
        ];
        let request = grounded_build(&chat).expect("old offered list with a real selection");
        assert_eq!(request.discipline, "Darkness/Kinetic Combat");
        assert_eq!(request.augments, alfe::Augments::None);
        assert_eq!(request.slots, Some(vec![7, 8]));
        for _ in 0..5 {
            chat.push(message("assistant", LEGACY_PROMISE));
            chat.push(message("user", "да"));
        }
        assert!(
            Scope::from_conversation(&chat).allowed.is_empty(),
            "old orders expire after the bounded promise loop"
        );
    }

    #[test]
    fn legacy_bonus_defaults_keep_the_original_user_constraints() {
        for first in [
            "собери билд на ассассина танка только оружие без аугментов",
            "собери билд на сина в даркнесс только оружие без аугментов",
        ] {
            for reply in ["по умолчанию", "без пожеланий", "собирай", "да"]
            {
                let chat = [
                    message("user", first),
                    message(
                        "assistant",
                        "Какие предметы или бонусы нужно учесть в билде Darkness/Kinetic Combat?",
                    ),
                    message("user", reply),
                ];
                let request = grounded_build(&chat).expect(reply);
                assert_eq!(request.discipline, "Darkness/Kinetic Combat");
                assert_eq!(request.augments, alfe::Augments::None);
                assert_eq!(request.slots, Some(vec![7, 8]));
            }
        }
        let first = "собери билд на сина в даркнесс 14 синих Fortitude и 14 на accuracy";
        let chat = [
            message("user", first),
            message(
                "assistant",
                "Какие предметы или бонусы нужно учесть в билде Darkness/Kinetic Combat?",
            ),
            message("user", "без пожеланий"),
        ];
        assert_eq!(
            request_text(&chat),
            "собери билд на сина в даркнесс 14 синих fortitude и 14 на accuracy"
        );
    }

    #[test]
    fn legacy_confirmation_cannot_replay_completed_cancelled_or_unrelated_requests() {
        for first in [
            "посоветуй билд на сина в даркнесс",
            "покажи билд на сина в даркнесс",
            "собери билд на ассассина",
            "какой билд на сина в даркнесс?",
        ] {
            let chat = [
                message("user", first),
                message("assistant", LEGACY_PROMISE),
                message("user", "да"),
            ];
            assert!(
                Scope::from_conversation(&chat).allowed.is_empty(),
                "{first}"
            );
        }
        for answer in [
            "Билд собран. Let me prepare the actions for your build.",
            "Let me prepare the actions for your build.\n[Calculator results] [{\"tool\":\"prepare_requested_build\"}]",
            "Let me prepare the actions for your build.\n[Calculator results] [{\"tool\":\"prepare_actions\"}]",
            "Let me prepare the actions for your build.\n[Calculator results] [{\"tool\":\"read_character\"}]",
            "Какие предметы или бонусы нужно учесть в билде Darkness/Kinetic Combat?\n[Calculator results] [{\"tool\":\"prepare_requested_build\"}]",
            "Here is some information about Darkness/Kinetic Combat.",
        ] {
            let chat = [message("user", "собери билд на сина танка"), message("assistant", answer), message("user", "собирай")];
            assert!(Scope::from_conversation(&chat).allowed.is_empty(), "{answer}");
        }
        for interruption in [
            "отмена",
            "не надо",
            "покажи характеристики",
            "купи стим",
            "что такое даркнесс?",
            "расскажи про погоду",
        ] {
            let chat = [
                message("user", "собери билд на сина танка"),
                message("assistant", LEGACY_PROMISE),
                message("user", interruption),
                message("assistant", LEGACY_PROMISE),
                message("user", "собирай"),
            ];
            assert!(
                Scope::from_conversation(&chat).allowed.is_empty(),
                "{interruption}"
            );
        }
        for interruption in ["погода", "рейтинги"] {
            let chat = [
                message("user", "собери билд на сина танка"),
                message("assistant", "Какую дисциплину использовать для билда?"),
                message("user", interruption),
                message("assistant", "Какую дисциплину использовать для билда?"),
                message("user", "Darkness"),
                message("assistant", LEGACY_PROMISE),
                message("user", "да"),
            ];
            assert!(
                Scope::from_conversation(&chat).allowed.is_empty(),
                "an unrelated clarification reply breaks the old order: {interruption}"
            );
        }
        let chat = [
            message("user", "собери билд на сина танка"),
            message("assistant", "Какую дисциплину использовать для билда?\n[Calculator results] [{\"tool\":\"read_character\"}]"),
            message("user", "Darkness"),
            message("assistant", LEGACY_PROMISE),
            message("user", "да"),
        ];
        assert!(
            Scope::from_conversation(&chat).allowed.is_empty(),
            "facts inside the inherited clarification chain also stop replay"
        );
        for reply in ["да", "ок", "собирай", "по умолчанию", "без пожеланий", "а?"]
        {
            assert!(
                Scope::from_conversation(&[message("user", reply)])
                    .allowed
                    .is_empty(),
                "{reply}"
            );
        }
    }

    #[test]
    fn make_build_command_orders_the_medic_build_only_when_equipment_is_requested() {
        for text in [
            "сделай билд на сорка в хиловском спеке",
            "сделайте мне, пожалуйста, билд на сорка в хиловском спеке",
        ] {
            let chat = [
                message("user", "купи два аугмента"),
                message("assistant", "Какой именно аугмент купить?"),
                message("user", text),
            ];
            let scope = Scope::from_conversation(&chat);
            assert_eq!(scope.allowed, BTreeSet::from(["assemble".into()]), "{text}");
            assert_eq!(grounded_build(&chat).expect(text).discipline, "Corruption/Seer");
        }
        for text in [
            "не сделай билд на сорка медика",
            "не делай билд на сорка медика",
            "сделай разбор билда на сорка медика",
            "я сделал билд на сорка медика",
            "сделай билд на сорка медика, только посмотреть",
        ] {
            let chat = [message("user", text)];
            assert!(Scope::from_conversation(&chat).allowed.is_empty(), "{text}");
            assert!(grounded_build(&chat).is_none(), "{text}");
        }
        let preview = [message("user", "сделай билд на сорка медика, только посмотреть")];
        let request = super::super::grounded_build_advice(&preview).expect("explicit preview");
        assert_eq!(request.discipline, "Corruption/Seer");
    }

    #[test]
    fn give_build_is_an_explicit_fresh_command() {
        let conversation = vec![
            message("user", "собери билд на сорка"),
            message("assistant", "Какую дисциплину использовать для билда?"),
            message("user", "дай билд на джаге в танковом спеке"),
        ];
        assert_eq!(
            request_text(&conversation),
            "дай билд на джаге в танковом спеке"
        );
        let scope = Scope::from_conversation(&conversation);
        assert_eq!(scope.allowed, BTreeSet::from(["assemble".to_owned()]));
        for text in [
            "не дай билд на сорка",
            "не давай билд на сорка",
            "посоветуй, дай билд на сорка",
            "какой дай билд на сорка?",
            "дай совет на сорка",
        ] {
            assert!(
                Scope::from_conversation(&[message("user", text)])
                    .allowed
                    .is_empty(),
                "{text}"
            );
        }
    }

    #[test]
    fn class_clarification_inherits_only_the_pending_request() {
        for question in [
            "Для какого класса собрать билд?",
            "Which class should I use?",
        ] {
            assert!(is_clarification(question));
            let conversation = vec![
                message("user", "собери билд в танковом спеке без аугментов"),
                message("assistant", question),
                message("user", "джаг"),
            ];
            assert_eq!(
                request_text(&conversation),
                "собери билд в танковом спеке без аугментов джаг"
            );
            assert!(Scope::from_conversation(&conversation).no_augments);
        }
        assert!(!is_clarification(
            "Билд собран. Для какого класса собрать билд?"
        ));
    }

    #[test]
    fn grounded_role_builds_keep_unknown_restrictions() {
        for text in [
            "собери билд на сорка в хиловском спеке",
            "собери билд на джаге в танковом спеке",
            "build Mercenary DoT spec",
            "дай билд на сорка в хиловском спеке",
        ] {
            assert!(grounded_build(&[message("user", text)]).is_some(), "{text}");
            assert!(
                grounded_build(&[message(
                    "user",
                    &format!("{text} с неизвестным ограничением")
                )])
                .is_none(),
                "{text}"
            );
        }
    }

    #[test]
    fn selection_in_a_reply_preserves_old_and_new_build_constraints() {
        let first = "собери билд венженс или вируленс только оружие";
        let question = discipline_question(&alfe::search_disciplines(first), first, true);
        for choice in [
            "вируленс без аугментов",
            "на ганса без аугментов",
            "вируленс и без аугментов",
        ] {
            let chat = [
                message("user", first),
                message("assistant", &question),
                message("user", choice),
            ];
            let request = grounded_build(&chat).expect(choice);
            assert_eq!(request.discipline, "Virulence/Dirty Fighting");
            assert_eq!(request.augments, alfe::Augments::None);
            assert_eq!(request.slots, Some(vec![7, 8]));
        }
        let chat = [
            message("user", "Build Rage or Arsenal without augments"),
            message(
                "assistant",
                "Which discipline should I use for the build, Rage/Focus or Arsenal/Gunnery?",
            ),
            message("user", "Gunnery, item rating 344, only weapons"),
        ];
        let request = grounded_build(&chat).expect("selection with two new modifiers");
        assert_eq!(request.rating, Some(344));
        assert_eq!(request.augments, alfe::Augments::None);
        assert_eq!(request.slots, Some(vec![7, 8]));
    }

    #[test]
    fn ambiguous_excluded_or_unoffered_choices_do_not_complete_the_build() {
        let first = "собери билд венженс или вируленс без аугментов";
        let question = discipline_question(&alfe::search_disciplines(first), first, true);
        for choice in [
            "венженс или вируленс",
            "карнаж только оружие",
            "вируленс без шлема",
            "300 аугменты",
        ] {
            let chat = [
                message("user", first),
                message("assistant", &question),
                message("user", choice),
            ];
            assert!(grounded_build(&chat).is_none(), "{choice}");
        }
    }

    #[test]
    fn a_named_exclusion_allows_the_selected_discipline_and_keeps_gear_limits() {
        let first = "собери билд на джагу только не рейдж, без аугментов";
        let question = discipline_question(&alfe::search_disciplines(first), first, true);
        let chat = [
            message("user", first),
            message("assistant", &question),
            message("user", "венженс"),
        ];
        let request = grounded_build(&chat).expect("player selected one of the two allowed specs");
        assert_eq!(request.discipline, "Vengeance/Vigilance");
        assert_eq!(request.augments, alfe::Augments::None);
        for prompt in [
            "Build Guardian, not Focus but Vigilance, only weapons",
            "собери билд на джагу не рейдж, а венженс только оружие",
        ] {
            let request = grounded_build(&[message("user", prompt)]).expect(prompt);
            assert_eq!(request.discipline, "Vengeance/Vigilance");
            assert_eq!(request.slots, Some(vec![7, 8]));
        }
        for prompt in [
            "Build Guardian, not Focus but Vigilance, no helmet",
            "собери билд на джагу венженс без щита",
            "собери билд не рейдж",
            "Build not Focus or Vigilance",
        ] {
            assert!(
                grounded_build(&[message("user", prompt)]).is_none(),
                "{prompt}"
            );
        }
    }

    #[test]
    fn declining_or_asking_about_a_term_does_not_inherit_the_pending_order() {
        let first = "собери билд на джагу";
        let question = discipline_question(&alfe::search_disciplines(first), first, true);
        for reply in [
            "отмена",
            "отмени это",
            "нет, не надо",
            "не надо, спасибо",
            "нет",
            "cancel",
            "cancel it",
            "never mind",
            "что такое рейдж?",
            "что значит венженс?",
        ] {
            let chat = [
                message("user", first),
                message("assistant", &question),
                message("user", reply),
            ];
            assert!(
                Scope::from_conversation(&chat).allowed.is_empty(),
                "{reply}"
            );
        }
    }

    #[test]
    fn explicitly_choosing_the_mirror_in_a_reply_selects_that_side() {
        let first = "Build Juggernaut without augments";
        let question = discipline_question(&alfe::search_disciplines(first), first, false);
        let chat = [
            message("user", first),
            message("assistant", &question),
            message("user", "Guardian Vigilance"),
        ];
        let request =
            grounded_build(&chat).expect("the selected mirror belongs to the offered pair");
        let discipline = alfe::resolve_discipline(&request.discipline).unwrap();
        assert_eq!(
            discipline.mentioned_side(&request_text(&chat)),
            Some(("Guardian", "Vigilance"))
        );
        assert_eq!(request.augments, alfe::Augments::None);
    }

    #[test]
    fn excluding_a_class_in_a_reply_cannot_select_its_tank() {
        let first = "собери билд на танка";
        let question = discipline_question(&alfe::search_disciplines(first), first, true);
        let chat = [
            message("user", first),
            message("assistant", &question),
            message("user", "не гард"),
        ];
        let choices = alfe::search_disciplines(&request_text(&chat));
        assert_eq!(choices.len(), 2);
        assert!(choices
            .iter()
            .all(|p| p.bound_to_class != "Juggernaut/Guardian"));
        assert!(grounded_build(&chat).is_none());
        let mut next = chat.to_vec();
        next.push(message("assistant", &discipline_question(&choices, &request_text(&chat), true)));
        next.push(message("user", "шадоу"));
        let request = grounded_build(&next).expect("a remaining tank was selected");
        assert_eq!(request.discipline, "Darkness/Kinetic Combat");
    }

    #[test]
    fn selecting_a_discipline_cannot_turn_an_invalid_rating_into_a_positive_one() {
        let first = "Build Rage or Arsenal, item rating - 344";
        let question = discipline_question(&alfe::search_disciplines(first), first, false);
        let chat = [
            message("user", first),
            message("assistant", &question),
            message("user", "Arsenal"),
        ];
        assert!(super::super::ratings::parse(&request_text(&chat)).is_err());
        assert!(grounded_build(&chat).is_none());
    }

    #[test]
    fn weapons_only_at_the_end_of_a_choice_is_checked_as_a_slot_constraint() {
        let first = "Build Rage or Arsenal";
        let question = discipline_question(&alfe::search_disciplines(first), first, false);
        let chat = [
            message("user", first),
            message("assistant", &question),
            message("user", "Arsenal, weapons only."),
        ];
        let request = grounded_build(&chat).unwrap();
        let order = super::super::validation::OrderValidation::new(&chat);
        order
            .check(
                &[GameAction::Assemble { request }],
                &[],
                &Character::default(),
                &Catalog::load(),
            )
            .unwrap();
    }
}
