//! Read-only stim follow-ups. History supplies subjects, never computed values.
use super::{
    build_choices::{BuildDraft, BuildMode},
    BuildContext, ChatMessage, ToolReport, TurnResult,
};
use serde_json::json;
use swtor_core::{
    alfe::{self, AccuracyGoal, BuildRequest, GcdTarget, GuildBonus, LightningAlacrity, Stim},
    Catalog, Character, Stats,
};

fn norm(text: &str) -> String {
    super::game_tools::normalize_request(text)
}
fn has(text: &str, values: &[&str]) -> bool {
    values.iter().any(|value| text.contains(value))
}
fn accuracy(text: &str) -> bool {
    has(text, &["accuracy", "точност", "аккураси"])
}
fn gcd(text: &str) -> bool {
    has(text, &["gcd", "гкд", "alacrity", "алакрит", "скорост"])
}
fn target_question(is_accuracy: bool, ru: bool) -> &'static str {
    match (is_accuracy, ru) {
        (true, true) => "Какую цель точности проверить?",
        (true, false) => "Which accuracy target should I check?",
        (false, true) => "Проверить ГКД 1,3 или 1,4 с?",
        (false, false) => "Should I check a 1.3 or 1.4 second GCD?",
    }
}
fn missing_target(text: &str) -> Option<bool> {
    let visible = text.split("\n[Calculator results] ").next()?;
    [true, false].into_iter().find(|&a| {
        [true, false]
            .into_iter()
            .any(|ru| visible.ends_with(target_question(a, ru)))
    })
}
fn target_reply(text: &str, is_accuracy: bool) -> Option<String> {
    let tokens = super::game_tools::constraints::tokenize(text);
    let mut numbers = 0;
    for token in &tokens {
        if token.replace(',', ".").parse::<f64>().is_ok() {
            numbers += 1;
        } else if ![
            "%",
            "accuracy",
            "точность",
            "gcd",
            "гкд",
            "rating",
            "рейтинга",
        ]
        .contains(token)
        {
            return None;
        }
    }
    (numbers == 1).then(|| {
        if accuracy(text) || gcd(text) {
            text.into()
        } else {
            format!("{} {text}", if is_accuracy { "accuracy" } else { "GCD" })
        }
    })
}
fn stim_selection(stim: Stim, ru: bool) -> &'static str {
    match (stim, ru) {
        (Stim::Proficient, true) => "с жёлтым стимом",
        (Stim::Versatile, true) => "с красным стимом",
        (Stim::Fortitude, true) => "с синим стимом",
        (Stim::None, true) => "без стима",
        (Stim::Proficient, false) => "with the yellow stim",
        (Stim::Versatile, false) => "with the red stim",
        (Stim::Fortitude, false) => "with the blue stim",
        (Stim::None, false) => "without a stim",
    }
}
fn question(stim: Stim, ru: bool) -> String {
    let selection = stim_selection(stim, ru);
    if ru {
        format!("Какой порог проверить {selection}?")
    } else {
        format!("Which threshold should I check {selection}?")
    }
}
fn own_question(text: &str) -> Option<Stim> {
    let visible = text.split("\n[Calculator results] ").next()?;
    [
        Stim::Proficient,
        Stim::Versatile,
        Stim::Fortitude,
        Stim::None,
    ]
    .into_iter()
    .find(|&stim| {
        [true, false]
            .into_iter()
            .any(|ru| visible == question(stim, ru))
    })
}
fn selected_stim(text: &str) -> Option<Stim> {
    let words: Vec<_> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let variants = [
        (
            Stim::Proficient,
            &[
                "yellow",
                "proficient",
                "желтый",
                "желтым",
                "желтого",
                "желтом",
            ][..],
        ),
        (
            Stim::Versatile,
            &[
                "red",
                "versatile",
                "красный",
                "красным",
                "красного",
                "красном",
            ][..],
        ),
        (
            Stim::Fortitude,
            &["blue", "fortitude", "синий", "синим", "синего", "синем"][..],
        ),
    ];
    let mut found = variants
        .into_iter()
        .filter(|(_, forms)| words.iter().any(|w| forms.contains(w)))
        .map(|(stim, _)| stim);
    let negated = words.iter().enumerate().any(|(index, word)| {
        if !matches!(*word, "without" | "без" | "no") {
            return false;
        }
        let next = index
            + 1
            + usize::from(
                words
                    .get(index + 1)
                    .is_some_and(|word| matches!(*word, "a" | "an" | "the")),
            );
        words.get(next).is_some_and(|word| {
            matches!(*word, "stim" | "стима" | "стим")
                || variants.iter().any(|(_, forms)| forms.contains(word))
        })
    });
    let result = found.next().or_else(|| negated.then_some(Stim::None))?;
    if found.next().is_some() {
        None
    } else {
        Some(if negated { Stim::None } else { result })
    }
}

/// Only conversational wording remains after the shared GCD/guild parser.
/// Unknown changes stay in this route and produce a question, never a partial calculation.
fn closed_preview(residual: &str) -> bool {
    let mut residual = residual.to_owned();
    for phrase in [
        "on current gear",
        "same gear",
        "current gear unchanged",
        "без изменения экипировки",
        "на текущей экипировке",
        "в той же экипировке",
    ] {
        residual = residual.replace(phrase, " ");
    }
    if let Some((_, rest)) = alfe::resolve_build_terms(&residual) {
        residual = rest;
    }
    super::game_tools::constraints::tokenize(&residual)
        .into_iter()
        .all(|word| {
            word.chars().all(|c| !c.is_alphanumeric())
                || word.replace(',', ".").parse::<f64>().is_ok()
                || selected_stim(word).is_some()
                || accuracy(word)
                || gcd(word)
                || matches!(
                    word,
                    "a" | "an"
                        | "the"
                        | "i"
                        | "my"
                        | "me"
                        | "with"
                        | "without"
                        | "no"
                        | "if"
                        | "and"
                        | "will"
                        | "would"
                        | "still"
                        | "hit"
                        | "reach"
                        | "meet"
                        | "get"
                        | "have"
                        | "be"
                        | "remain"
                        | "stay"
                        | "keep"
                        | "enough"
                        | "cap"
                        | "threshold"
                        | "rating"
                        | "to"
                        | "at"
                        | "for"
                        | "use"
                        | "using"
                        | "switch"
                        | "switching"
                        | "advanced"
                        | "kyrprax"
                        | "stim"
                        | "я"
                        | "мне"
                        | "мой"
                        | "с"
                        | "со"
                        | "без"
                        | "а"
                        | "и"
                        | "если"
                        | "все"
                        | "еще"
                        | "в"
                        | "на"
                        | "при"
                        | "ли"
                        | "же"
                        | "этом"
                        | "попаду"
                        | "попасть"
                        | "буду"
                        | "будет"
                        | "хватит"
                        | "останусь"
                        | "останется"
                        | "кап"
                        | "капе"
                        | "порог"
                        | "порога"
                        | "рейтинга"
                        | "рейтинг"
                        | "использовать"
                        | "использую"
                        | "пью"
                        | "пить"
                        | "стим"
                        | "стима"
                        | "стимом"
                )
        })
}

struct Intent<'a> {
    stim: Stim,
    check_accuracy: bool,
    check_gcd: bool,
    history: &'a [ChatMessage],
    guild: Option<GuildBonus>,
    gcd: Option<GcdTarget>,
    lightning: Option<LightningAlacrity>,
    clarify_changes: bool,
}
fn intent(conversation: &[ChatMessage]) -> Option<Intent<'_>> {
    let end = conversation.iter().rposition(|m| m.role == "user")?;
    let latest = norm(&conversation[end].content);
    let scope =
        super::game_tools::Scope::from_conversation(std::slice::from_ref(&conversation[end]));
    let hypothetical = [
        "if ",
        "what if ",
        "will i ",
        "would i ",
        "если ",
        "а если ",
        "а с ",
        "а без ",
    ]
    .into_iter()
    .any(|prefix| latest.starts_with(prefix));
    if super::topic::unrelated_suggestion(&latest)
        || (!scope.allowed.is_empty() && !hypothetical)
        || scope.save
        || [
            "switch ",
            "смени ",
            "поменяй ",
            "change to ",
            "use ",
            "replace ",
            "замени ",
        ]
        .into_iter()
        .any(|prefix| latest.trim_start_matches("please ").starts_with(prefix))
    {
        return None;
    }
    let preceding = &conversation[..end];
    let previous = preceding.iter().rev().find(|m| m.role == "assistant");
    if previous.is_some_and(|m| {
        m.content.contains("\"build_choices_state\"")
            && !m.content.contains("\"build_choices_completed\"")
    }) {
        return None;
    }
    if let Some(stim) = previous.and_then(|m| own_question(&m.content)) {
        let label = latest.trim_end_matches(['.', '?', '!']);
        if matches!(label, "accuracy" | "точность" | "gcd" | "гкд") {
            // Revalidate the original prompt instead of accepting arbitrary history labels.
            let previous_index = preceding.iter().rposition(|m| m.role == "assistant")?;
            let original = intent(&preceding[..previous_index])?;
            if original.stim != stim {
                return None;
            }
            return Some(Intent {
                stim,
                check_accuracy: accuracy(label),
                check_gcd: gcd(label),
                history: original.history,
                guild: original.guild,
                gcd: original.gcd,
                lightning: original.lightning,
                clarify_changes: original.clarify_changes,
            });
        }
    }
    if let Some(is_accuracy) = previous.and_then(|m| missing_target(&m.content)) {
        target_reply(&latest, is_accuracy)?;
        let previous_index = preceding.iter().rposition(|m| m.role == "assistant")?;
        let original = intent(&preceding[..previous_index])?;
        let start = previous_index.checked_sub(original.history.len())?;
        return Some(Intent {
            stim: original.stim,
            check_accuracy: is_accuracy,
            check_gcd: !is_accuracy,
            history: &conversation[start..=end],
            guild: original.guild,
            gcd: original.gcd,
            lightning: original.lightning,
            clarify_changes: original.clarify_changes,
        });
    }
    let selected = selected_stim(&latest);
    let stim = selected.or_else(|| {
        (has(&latest, &["stim", "стим"])
            || super::game_tools::constraints::tokenize(&latest)
                .into_iter()
                .any(|word| selected_stim(word).is_some()))
        .then_some(Stim::None)
    })?;
    // A generic future-tense question about a colored object is insufficient.
    if !(accuracy(&latest) || gcd(&latest) || has(&latest, &["cap", "кап"])) {
        return None;
    }
    if !has(
        &latest,
        &[
            "кап",
            "cap",
            "still",
            "все еще",
            "will",
            "would",
            "будет",
            "попаду",
            "хватит",
            "остан",
            "what if",
            "если",
        ],
    ) {
        return None;
    }
    let mut a = accuracy(&latest);
    let mut g = gcd(&latest);
    let explicit = a || g;
    let mut stim_context = has(&latest, &["stim", "стим"]);
    let mut start = end;
    for (index, message) in preceding.iter().enumerate().rev() {
        if message.role != "user" {
            continue;
        }
        let text = norm(&message.content);
        // Context is a contiguous recent gear discussion, never a global history search.
        if super::topic::unrelated_suggestion(&text)
            || !(accuracy(&text) || gcd(&text) || has(&text, &["stim", "стим"]))
        {
            break;
        }
        start = index;
        stim_context |= has(&text, &["stim", "стим"]);
        if !explicit {
            a |= accuracy(&text);
            g |= gcd(&text);
            // A focused explanation can establish the subject, never a numeric goal.
            // Generic lists of assistant capabilities do not establish a discussion.
            if has(&text, &["stim", "стим"]) {
                if let Some(reply) = preceding.get(index + 1).filter(|m| m.role == "assistant") {
                    let visible = norm(
                        reply
                            .content
                            .split("\n[Calculator results] ")
                            .next()
                            .unwrap_or(""),
                    );
                    let thresholds = ["threshold", "cap", "порог", "кап"]
                        .into_iter()
                        .map(|word| visible.matches(word).count())
                        .sum::<usize>();
                    let only_one = accuracy(&visible) != gcd(&visible);
                    if thresholds > 0
                        && (only_one || thresholds > 1)
                        && !super::topic::unrelated_suggestion(&visible)
                    {
                        a |= accuracy(&visible);
                        g |= gcd(&visible);
                    }
                }
            }
        }
        if preceding[index..]
            .iter()
            .filter(|m| m.role == "user")
            .count()
            >= 4
        {
            break;
        }
    }
    if !stim_context || !(a || g) {
        return None;
    }
    let modifiers = super::game_tools::constraints::parse(&latest);
    let (guild, target_gcd, lightning, clarify_changes) = match modifiers {
        Ok(modifiers) => (
            modifiers.guild,
            modifiers.gcd,
            modifiers.lightning_alacrity,
            selected.is_none() || !closed_preview(&modifiers.residual),
        ),
        Err(_) => (None, None, None, true),
    };
    Some(Intent {
        stim,
        check_accuracy: a,
        check_gcd: g,
        history: &conversation[start..=end],
        guild,
        gcd: target_gcd,
        lightning,
        clarify_changes,
    })
}

pub(super) fn recognizes(conversation: &[ChatMessage]) -> bool {
    intent(conversation).is_some()
}

/// Extract explicit choices through the same parser as the build dialogue.
/// Assistant prose is never a source of numeric targets or discipline identity.
fn proven_request(
    catalog: &Catalog,
    history: &[ChatMessage],
    known: Option<&BuildRequest>,
) -> BuildRequest {
    let mut request = known
        .cloned()
        .unwrap_or_else(|| BuildRequest::for_discipline(""));
    for (index, message) in history.iter().enumerate() {
        if message.role == "user" {
            let draft = BuildDraft::from_request(request.clone(), BuildMode::Preview, false);
            let reply = index
                .checked_sub(1)
                .and_then(|i| missing_target(&history[i].content))
                .and_then(|a| target_reply(&norm(&message.content), a))
                .unwrap_or_else(|| message.content.clone());
            if let Ok(parsed) = draft.answer(&reply, catalog) {
                request = parsed.request;
            }
        }
    }
    request
}

pub(super) fn answer(
    catalog: &Catalog,
    character: &Character,
    conversation: &[ChatMessage],
    context: &BuildContext,
) -> Option<TurnResult> {
    let intent = intent(conversation)?;
    let ru = super::language::russian(conversation);
    if intent.clarify_changes {
        return Some(super::clarification::builtin(if ru {
            "Что ещё нужно изменить в этой примерке помимо стима: укажи точный предмет или бонус?"
        } else {
            "Which additional change should I include alongside the stim: which exact item or bonus?"
        }.into(), vec![]));
    }
    if intent.check_accuracy && intent.check_gcd {
        return Some(super::clarification::builtin(
            question(intent.stim, ru),
            if ru {
                vec!["Точность".into(), "ГКД".into()]
            } else {
                vec!["Accuracy".into(), "GCD".into()]
            },
        ));
    }
    let before = character.stats(catalog);
    let mut preview = character.clone();
    alfe::set_stim(&mut preview, intent.stim);
    if let Some(guild) = intent.guild {
        preview.buffs.guild_alacrity = guild == GuildBonus::Alacrity;
        preview.buffs.guild_critical = guild == GuildBonus::Fortune;
    }
    let stats = preview.stats(catalog);
    let mut request = proven_request(
        catalog,
        intent.history,
        context.active_request(catalog, character),
    );
    request.gcd = intent.gcd.or(request.gcd);
    let profile = alfe::resolve_discipline(&request.discipline).ok();
    if intent.lightning.is_some() && !profile.as_ref().is_some_and(|p| p.supports_lightning_alacrity()) {
        return Some(super::clarification::builtin(if ru {
            "Для какого билда учитывать боевые бафы алакрити?"
        } else {
            "Which build should I use for the combat alacrity bonuses?"
        }.into(), vec!["Lightning".into(), "Telekinetics".into()]));
    }
    request.lightning_alacrity = intent.lightning.or(request.lightning_alacrity);
    let mut target: Option<i64> = None;
    let mut target_label = String::new();
    let mut value = stats.buffed_accuracy;
    let selection = stim_selection(intent.stim, ru);
    let mut lines = vec![if ru {
        format!("Примерка {selection} на текущей экипировке.")
    } else {
        format!("Preview {selection} on your current gear.")
    }];
    if let Some(guild) = intent.guild {
        let name = match (guild, ru) {
            (GuildBonus::Alacrity, _) => "Zeal",
            (GuildBonus::Fortune, _) => "Fortune",
            (GuildBonus::None, true) => "без гильдейского бонуса",
            (GuildBonus::None, false) => "no guild bonus",
        };
        lines.push(if ru {
            format!("Гильдейский бонус в примерке: {name}.")
        } else {
            format!("Guild bonus in this preview: {name}.")
        });
    }
    if intent.check_accuracy {
        lines.push(if ru {
            format!(
                "Рейтинг точности {} → {} ({:.2}% → {:.2}%).",
                before.buffed_accuracy,
                stats.buffed_accuracy,
                before.accuracy_white_percent,
                stats.accuracy_white_percent
            )
        } else {
            format!(
                "Accuracy rating {} → {} ({:.2}% → {:.2}%).",
                before.buffed_accuracy,
                stats.buffed_accuracy,
                before.accuracy_white_percent,
                stats.accuracy_white_percent
            )
        });
        let goal = profile
            .as_ref()
            .map(|p| request.accuracy_target_with_buffs(p, &preview.buffs))
            .or(request.accuracy_goal)
            .filter(|goal| goal.validate().is_ok());
        target = goal.map(|goal| match goal {
            AccuracyGoal::Rating(rating) => rating,
            AccuracyGoal::Percent(percent) => Stats::accuracy_rating_floor(percent, &preview.buffs),
        });
        if target.is_none() {
            lines.push(target_question(true, ru).into());
        }
    } else {
        value = stats.alacrity;
        lines.push(if ru {
            format!(
                "Рейтинг скорости {} → {} ({:.2}% → {:.2}%).",
                before.alacrity, stats.alacrity, before.alacrity_percent, stats.alacrity_percent
            )
        } else {
            format!(
                "Alacrity rating {} → {} ({:.2}% → {:.2}%).",
                before.alacrity, stats.alacrity, before.alacrity_percent, stats.alacrity_percent
            )
        });
        if let Some(gcd) = request
            .gcd
            .or_else(|| profile.as_ref().and_then(|p| request.gcd_target(p)))
        {
            request.gcd = Some(gcd);
            target = Some(request.base_gcd_floor(&preview.buffs).max(request.alacrity_goal.unwrap_or_default()));
            if let Some(windows) = super::reply_text::lightning_windows(&request, &preview.buffs, ru) {
                lines.push(windows);
            } else {
                let seconds = request.gcd_windows(&preview.buffs).sustained.seconds;
                target_label = if ru {
                    format!(" для ГКД {} с", seconds.to_string().replace('.', ","))
                } else {
                    format!(" for a {seconds}s GCD")
                };
            }
        } else if let Some(rating) = request.alacrity_goal {
            target = Some(rating);
        } else {
            lines.push(target_question(false, ru).into());
        }
    }
    if let Some(floor) = target {
        let missing = floor.saturating_sub(value).max(0);
        lines.push(match (ru, missing == 0) {
            (true, true) => format!(
                "Порог{target_label} в {floor} достигнут. Запас {} рейтинга.",
                value.saturating_sub(floor)
            ),
            (true, false) => {
                format!("До порога{target_label} в {floor} не хватает {missing} рейтинга.")
            }
            (false, true) => format!(
                "You meet the threshold of {floor}{target_label} with {} rating to spare.",
                value.saturating_sub(floor)
            ),
            (false, false) => {
                format!("You are short by {missing} rating of the {floor} threshold{target_label}.")
            }
        });
    }
    let mut result = TurnResult::answer(lines.join(" "));
    result.reports.push(ToolReport {
        tool: "preview_stim".into(),
        arguments: json!({"stim":intent.stim,"guild":intent.guild,"fixed_equipment":true}),
        result: json!({"source":"calculator","simulation":true,"before":before,"after":stats,"buffs_before":character.buffs,"buffs_after":preview.buffs,"target_rating":target,"stim":intent.stim,"equipment_unchanged":true}),
    });
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn answer(
        catalog: &Catalog,
        character: &Character,
        conversation: &[ChatMessage],
    ) -> Option<TurnResult> {
        super::answer(catalog, character, conversation, &BuildContext::default())
    }
    fn history(lines: &[(&str, &str)]) -> Vec<ChatMessage> {
        lines
            .iter()
            .map(|(role, content)| ChatMessage {
                role: (*role).into(),
                content: (*content).into(),
            })
            .collect()
    }
    #[test]
    fn contextual_yellow_preview_is_grounded_and_read_only() {
        let catalog = Catalog::load();
        let mut character = Character::default();
        character.base.accuracy = 3000;
        let before = character.clone();
        let conversation = history(&[
            ("user", "Как красный стим влияет на точность Watchman?"),
            ("assistant", "Посмотрим бонусы стима и точность."),
            ("user", "а с жёлтым я всё ещё попаду в кап?"),
        ]);
        assert!(recognizes(&conversation));
        let result = answer(&catalog, &character, &conversation).unwrap();
        assert!(result.text.contains("3264"), "{}", result.text);
        assert!(result.character.is_none());
        assert_eq!(character, before);
        assert_eq!(result.reports[0].result["simulation"], true);
    }
    #[test]
    fn ambiguous_cap_offers_one_question_and_restored_choices_work() {
        let catalog = Catalog::load();
        let character = Character::default();
        let mut conversation = history(&[
            ("user", "Compare red stim accuracy and GCD 1.3 for Watchman"),
            ("assistant", "We discussed accuracy and GCD."),
            ("user", "With yellow will I still hit the cap?"),
        ]);
        let turn = answer(&catalog, &character, &conversation).unwrap();
        assert_eq!(turn.text.matches('?').count(), 1);
        assert_eq!(
            turn.reports[0].result["options"],
            serde_json::json!(["Accuracy", "GCD"])
        );
        conversation.push(ChatMessage {
            role: "assistant".into(),
            content: format!(
                "{}\n[Calculator results] {}",
                turn.text,
                serde_json::to_string(&turn.reports).unwrap()
            ),
        });
        conversation.push(ChatMessage {
            role: "user".into(),
            content: "GCD".into(),
        });
        assert!(recognizes(&conversation));
        let selected = answer(&catalog, &character, &conversation).unwrap();
        assert!(selected.text.contains("1.3"), "{}", selected.text);
        assert_eq!(selected.reports[0].result["simulation"], true);
    }
    #[test]
    fn unrelated_mutation_and_pending_builds_are_not_stim_previews() {
        for latest in [
            "Buy yellow stim",
            "Switch to yellow stim",
            "What is the history of the yellow stim?",
            "Will yellow flowers grow in winter?",
            "а с жёлтым босс умрет быстрее?",
        ] {
            let conversation = history(&[
                ("user", "Red stim accuracy and GCD"),
                ("assistant", "Accuracy and GCD."),
                ("user", latest),
            ]);
            assert!(!recognizes(&conversation), "{latest}");
        }
        let unrelated = history(&[
            ("user", "Red stim accuracy"),
            ("assistant", "Accuracy."),
            ("user", "What is the weather?"),
            ("assistant", "I cannot help."),
            ("user", "With yellow will I still hit the cap?"),
        ]);
        assert!(!recognizes(&unrelated));
        let pending = history(&[("user", "Build Watchman accuracy with red stim"), ("assistant", "Choose stim\n[Calculator results] [{\"tool\":\"build_choices_state\",\"result\":{}}]"), ("user", "With yellow will I still hit the cap?")]);
        assert!(!recognizes(&pending));
    }
    #[test]
    fn missing_goal_shows_only_actual_value_and_asks_one_fact() {
        let conversation = history(&[
            ("user", "Compare red stim accuracy"),
            ("assistant", "Accuracy."),
            ("user", "With yellow will I still hit the cap?"),
        ]);
        let turn = answer(&Catalog::load(), &Character::default(), &conversation).unwrap();
        assert!(turn.text.contains("264"));
        assert_eq!(turn.text.matches('?').count(), 1);
        assert!(!turn.text.contains("110"));
    }
    #[test]
    fn missing_target_answer_is_consumed_after_restoration() {
        let catalog = Catalog::load();
        for (subject, reply, expected) in [("accuracy", "110%", "3264"), ("GCD", "1.3", "1.3")] {
            let mut conversation = history(&[
                ("user", &format!("Compare red stim {subject}")),
                ("assistant", "Local stat discussion."),
                ("user", "With yellow will I still hit the cap?"),
            ]);
            let turn = answer(&catalog, &Character::default(), &conversation).unwrap();
            conversation.push(ChatMessage {
                role: "assistant".into(),
                content: format!(
                    "{}\n[Calculator results] {}",
                    turn.text,
                    serde_json::to_string(&turn.reports).unwrap()
                ),
            });
            conversation.push(ChatMessage {
                role: "user".into(),
                content: reply.into(),
            });
            let mut character = Character::default();
            character.base.accuracy = 3000;
            assert!(recognizes(&conversation));
            let selected = answer(&catalog, &character, &conversation).unwrap();
            assert!(selected.text.contains(expected), "{}", selected.text);
            assert_eq!(selected.text.matches('?').count(), 0, "{}", selected.text);
        }
    }
    #[test]
    fn custom_target_and_current_gear_are_used_instead_of_assistant_numbers() {
        let catalog = Catalog::load();
        let mut character = Character::default();
        character.base.accuracy = 3100;
        let conversation = history(&[
            ("user", "Compare red stim accuracy 3400 for Watchman"),
            ("assistant", "You have accuracy 99999 and GCD 1.3."),
            ("user", "With yellow will I still hit the cap?"),
        ]);
        let turn = answer(&catalog, &character, &conversation).unwrap();
        assert!(turn.text.contains("3364"), "{}", turn.text);
        assert!(turn.text.contains("short by 36"), "{}", turn.text);
        assert!(!turn.text.contains("99999"));
        assert!(!turn.text.contains("GCD"));
    }
    #[test]
    fn explicit_dps_target_uses_effective_profile_floor() {
        let catalog = Catalog::load();
        let character = Character::default();
        let conversation = history(&[
            ("user", "Compare red stim accuracy 100% for Watchman"),
            ("assistant", "Local stat discussion."),
            ("user", "With yellow will I still hit the cap?"),
        ]);
        let turn = answer(&catalog, &character, &conversation).unwrap();
        let profile = alfe::resolve_discipline("Watchman").unwrap();
        let mut request = BuildRequest::for_discipline(&profile.name);
        request.accuracy_goal = Some(AccuracyGoal::Percent(100.0));
        let mut preview = character.clone();
        alfe::set_stim(&mut preview, Stim::Proficient);
        let expected = match request.accuracy_target_with_buffs(&profile, &preview.buffs) {
            AccuracyGoal::Rating(rating) => rating,
            AccuracyGoal::Percent(percent) => Stats::accuracy_rating_floor(percent, &preview.buffs),
        };
        assert_eq!(turn.reports[0].result["target_rating"], expected);
    }
    #[test]
    fn report_identifies_local_calculator_and_actual_before_after() {
        let character = Character::default();
        let catalog = Catalog::load();
        let conversation = history(&[
            ("user", "Compare red stim accuracy"),
            ("assistant", "Local stat discussion."),
            ("user", "With yellow will I still hit the cap?"),
        ]);
        let turn = answer(&catalog, &character, &conversation).unwrap();
        let report = &turn.reports[0];
        assert_eq!(report.tool, "preview_stim");
        assert_eq!(report.result["source"], "calculator");
        assert_eq!(report.result["before"], json!(character.stats(&catalog)));
        let mut preview = character.clone();
        alfe::set_stim(&mut preview, Stim::Proficient);
        assert_eq!(report.result["after"], json!(preview.stats(&catalog)));
    }
    #[test]
    fn restored_active_build_supplies_goal_but_preview_and_changed_character_do_not() {
        use swtor_core::{
            alfe::{Augments, GameAction, GuildBonus},
            saves::BuildStore,
        };
        let catalog = Catalog::load();
        let mut request = BuildRequest::for_discipline("Watchman");
        request.augments = Augments::None;
        request.guild = Some(GuildBonus::None);
        request.stim = Some(Stim::Versatile);
        request.gcd = Some(GcdTarget::Standard);
        let prepared = alfe::prepare(
            &catalog,
            &Character::default(),
            &[GameAction::Assemble {
                request: request.clone(),
            }],
        )
        .unwrap();
        for simulation in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let db = BuildStore::open(&directory.path().join("preview.sqlite3")).unwrap();
            let first = db.begin_turn(None, "Build Watchman").unwrap();
            let report = ToolReport {
                tool: if simulation {
                    "simulate_requested_build"
                } else {
                    "prepare_requested_build"
                }
                .into(),
                arguments: json!({"request":request}),
                result: json!({"simulation":simulation,"facts":prepared.facts,"cost":prepared.cost,"character":super::super::game_tools::snapshot(&catalog, &prepared.character)}),
            };
            db.finish_turn(
                &first,
                "Build calculated.",
                &serde_json::to_string(&vec![report]).unwrap(),
                None,
            )
            .unwrap();
            let latest = db
                .begin_turn(
                    Some(&first.chat_id),
                    "With yellow will I still hit the cap?",
                )
                .unwrap();
            let turns = db.turns(&first.chat_id).unwrap();
            let context = BuildContext::restore(&turns, &latest.id);
            // This is the compact form presentation supplies: no tool arguments.
            let messages = history(&[
                ("user", "Compare red stim GCD"),
                (
                    "assistant",
                    &format!(
                        "Build calculated.\n[Calculator results] {}",
                        json!([{"tool":if simulation { "simulate_requested_build" } else { "prepare_requested_build" },"result":prepared.facts}])
                    ),
                ),
                ("user", "With yellow will I still hit the cap?"),
            ]);
            let result = super::answer(&catalog, &prepared.character, &messages, &context).unwrap();
            if simulation {
                assert!(result.reports[0].result["target_rating"].is_null());
            } else {
                let expected = Stats::alacrity_rating_floor(1.4, &prepared.character.buffs);
                assert_eq!(result.reports[0].result["target_rating"], expected);
                let mut changed = prepared.character.clone();
                changed.base.alacrity += 1;
                let changed_result =
                    super::answer(&catalog, &changed, &messages, &context).unwrap();
                assert!(changed_result.reports[0].result["target_rating"].is_null());
                db.finish_turn(
                    &latest,
                    &result.text,
                    &serde_json::to_string(&result.reports).unwrap(),
                    None,
                )
                .unwrap();
                let preview_turn = db.begin_turn(Some(&first.chat_id), "Preview Fury").unwrap();
                let mut other_request = request.clone();
                other_request.discipline = "Fury".into();
                let other = alfe::prepare(
                    &catalog,
                    &prepared.character,
                    &[GameAction::Assemble {
                        request: other_request.clone(),
                    }],
                )
                .unwrap();
                let other_report = ToolReport {
                    tool: "simulate_requested_build".into(),
                    arguments: json!({"request":other_request}),
                    result: json!({"simulation":true,"facts":other.facts,"character":super::super::game_tools::snapshot(&catalog, &other.character)}),
                };
                db.finish_turn(
                    &preview_turn,
                    "Other build preview.",
                    &serde_json::to_string(&vec![other_report]).unwrap(),
                    None,
                )
                .unwrap();
                let next = db
                    .begin_turn(
                        Some(&first.chat_id),
                        "With yellow will I still hit the cap?",
                    )
                    .unwrap();
                let restored = BuildContext::restore(&db.turns(&first.chat_id).unwrap(), &next.id);
                assert_eq!(
                    restored.active_request(&catalog, &prepared.character),
                    Some(&request)
                );
            }
        }
    }
    #[test]
    fn focused_assistant_explanation_supplies_subject_but_never_target() {
        let messages = history(&[
            ("user", "Why red stim?"),
            (
                "assistant",
                "The accuracy threshold is 99999 in that example.",
            ),
            ("user", "With yellow will I still hit the cap?"),
        ]);
        let turn = answer(&Catalog::load(), &Character::default(), &messages).unwrap();
        assert!(turn.text.contains("264"));
        assert!(!turn.text.contains("99999"));
        assert!(turn.text.ends_with(target_question(true, false)));
        let irrelevant = history(&[
            ("user", "Why red stim?"),
            ("assistant", "I can help with accuracy and GCD."),
            ("user", "With yellow will I still hit the cap?"),
        ]);
        assert!(!recognizes(&irrelevant));
    }
    #[test]
    fn explicit_guild_preview_uses_actual_flags_without_changing_character() {
        let catalog = Catalog::load();
        let character = Character::default();
        let original = character.clone();
        for (prompt, guild) in [
            (
                "Will I hit GCD 1.3 with yellow stim and Zeal?",
                alfe::GuildBonus::Alacrity,
            ),
            (
                "Will I hit GCD 1.3 with yellow stim and Fortune?",
                alfe::GuildBonus::Fortune,
            ),
        ] {
            let messages = history(&[("user", prompt)]);
            assert!(recognizes(&messages));
            let turn = answer(&catalog, &character, &messages).unwrap();
            let mut expected = character.clone();
            alfe::set_stim(&mut expected, Stim::Proficient);
            expected.buffs.guild_alacrity = guild == alfe::GuildBonus::Alacrity;
            expected.buffs.guild_critical = guild == alfe::GuildBonus::Fortune;
            assert_eq!(turn.reports[0].result["buffs_after"], json!(expected.buffs));
            assert_eq!(
                turn.reports[0].result["after"],
                json!(expected.stats(&catalog)),
                "{prompt}"
            );
            assert_eq!(
                turn.reports[0].result["target_rating"],
                Stats::alacrity_rating_floor(1.3, &expected.buffs)
            );
            assert!(turn.character.is_none());
            assert_eq!(character, original);
        }
        let messages = history(&[
            ("user", "Compare red stim with Zeal for GCD 1.3"),
            ("assistant", "Local stat discussion."),
            ("user", "Will I hit GCD 1.3 with yellow stim?"),
        ]);
        let turn = answer(&catalog, &character, &messages).unwrap();
        assert_eq!(
            turn.reports[0].result["buffs_after"]["guild_alacrity"],
            character.buffs.guild_alacrity
        );
        assert_eq!(
            turn.reports[0].result["buffs_after"]["guild_critical"],
            character.buffs.guild_critical
        );
    }
    #[test]
    fn negated_colored_stim_is_removed_and_hypothetical_use_is_supported() {
        let catalog = Catalog::load();
        let mut character = Character::default();
        alfe::set_stim(&mut character, Stim::Proficient);
        let original = character.clone();
        for (prompt, stim) in [
            (
                "А без жёлтого стима я всё ещё попаду в кап точности?",
                Stim::None,
            ),
            ("Will accuracy still cap without a yellow stim?", Stim::None),
            (
                "If I use a yellow stim will accuracy still cap?",
                Stim::Proficient,
            ),
        ] {
            let messages = history(&[("user", prompt)]);
            assert!(recognizes(&messages), "{prompt}");
            let turn = answer(&catalog, &character, &messages).unwrap();
            let mut expected = character.clone();
            alfe::set_stim(&mut expected, stim);
            assert_eq!(
                turn.reports[0].result["after"],
                json!(expected.stats(&catalog)),
                "{prompt}"
            );
            assert!(turn.character.is_none());
            assert_eq!(character, original);
        }
    }
    #[test]
    fn compound_gear_or_unknown_change_is_clarified_without_a_numeric_preview() {
        for prompt in [
            "Will I hit GCD 1.3 with yellow stim and new augments?",
            "If I replace my helmet and use a yellow stim will accuracy cap?",
            "А с жёлтым стимом и новыми аугментами я попаду в кап точности?",
            "Will I hit GCD 1.3 with yellow stim and a mystery bonus?",
        ] {
            let messages = history(&[("user", prompt)]);
            assert!(recognizes(&messages), "{prompt}");
            let turn = answer(&Catalog::load(), &Character::default(), &messages).unwrap();
            assert_eq!(turn.text.matches('?').count(), 1, "{}", turn.text);
            assert!(
                !turn.reports.iter().any(|r| r.tool == "preview_stim"),
                "{prompt}"
            );
            assert!(turn.character.is_none());
        }
        for prompt in [
            "Use yellow stim",
            "Switch to yellow stim",
            "Replace my helmet and use yellow stim",
        ] {
            assert!(!recognizes(&history(&[("user", prompt)])), "{prompt}");
        }
    }
}
