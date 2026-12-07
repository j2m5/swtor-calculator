//! Grounded, read-only by default requests to improve equipment already owned.
use super::ChatMessage;
use swtor_core::{alfe::BuildRequest, Catalog, Character};

#[derive(Debug)]
pub(super) enum Intent {
    Other,
    Cancelled,
    Clarify {
        question: String,
        options: Vec<String>,
    },
    Plan {
        request: BuildRequest,
        locked: Vec<usize>,
        cheapest: bool,
        apply: bool,
    },
}

fn has(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

/// Shared with the topic gate. An upgrade verb alone is insufficient.
pub(super) fn request_subject(text: &str) -> bool {
    let text = text.to_lowercase();
    let upgrade = has(
        &text,
        &[
            "дособери",
            "досборк",
            "доведи",
            "дооптимиз",
            "оптимизируй",
            "улучши",
            "improve",
            "optimize",
            "optimise",
            "upgrade",
            "refit",
        ],
    ) || (has(&text, &["что", "what", "which"])
        && has(&text, &["поменять", "заменить", "change", "replace"])
        && has(
            &text,
            &["дешев", "cheap", "точност", "accuracy", "гкд", "gcd"],
        ));
    if !upgrade {
        return false;
    }
    let subject = has(
        &text,
        &[
            "билд",
            "build",
            "снаряж",
            "экипиров",
            "loadout",
            "gear",
            "equipment",
            "уже одет",
            "current character",
            "текущего персонажа",
        ],
    ) || !swtor_core::alfe::search_disciplines(&text).is_empty();
    subject
}

pub(super) fn own_question(text: &str) -> bool {
    text.starts_with("Уточнение улучшения:") || text.starts_with("Upgrade clarification:")
}

fn apply_authorized(text: &str) -> bool {
    let normalized = text.replace(['’', '‘', '`'], "'");
    if normalized.contains('?')
        || super::game_tools::preview_only(&normalized)
        || has(
            &normalized,
            &[
                "how would",
                "how do",
                "how can",
                "what if",
                "would apply",
                "could apply",
                "should apply",
                "should i",
                "would i",
                "could i",
                "как примен",
                "как замен",
                "что замен",
                "если",
                "не применяй",
                "не заменяй",
                "не надевай",
                "не экипируй",
                "don't apply",
                "do not apply",
                "don't equip",
                "do not equip",
                "don't replace",
                "do not replace",
                "don't change",
                "do not change",
                "read only",
                "read-only",
                "без изменений",
                "только анализ",
            ],
        )
    {
        return false;
    }
    let words: Vec<_> = normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().enumerate().any(|(i, word)| {
        matches!(
            *word,
            "примени" | "замени" | "надень" | "экипируй" | "apply" | "equip"
        ) && !i.checked_sub(1).is_some_and(|j| {
            matches!(
                words[j],
                "не" | "not" | "never" | "to" | "would" | "should" | "could" | "can"
            )
        })
    })
}

fn question(russian: bool, ru: &str, en: &str, options: Vec<String>) -> Intent {
    Intent::Clarify {
        question: if russian {
            format!("Уточнение улучшения: {ru}")
        } else {
            format!("Upgrade clarification: {en}")
        },
        options,
    }
}

fn effective_text(conversation: &[ChatMessage]) -> Option<(String, usize)> {
    let end = conversation
        .iter()
        .rposition(|message| message.role == "user")?;
    let mut start = end;
    while start >= 2
        && conversation[start - 1].role == "assistant"
        && own_question(&conversation[start - 1].content)
        && conversation[start - 2].role == "user"
    {
        // A complete new order supersedes a pending question. Only short
        // answers inherit the original request's equipment restrictions.
        let reply = &conversation[start];
        let scope = super::game_tools::Scope::from_conversation(std::slice::from_ref(reply));
        let slot_restatement = matches!(
            reply.content.to_lowercase().trim(),
            "сохрани шлем" | "оставь шлем" | "keep helmet"
        );
        if request_subject(&reply.content)
            || ((!scope.allowed.is_empty() || scope.save) && !slot_restatement)
        {
            break;
        }
        start -= 2;
    }
    let mut text = conversation[start].content.to_lowercase().replace('ё', "е");
    for i in (start + 2..=end).step_by(2) {
        let reply = conversation[i].content.to_lowercase().replace('ё', "е");
        if super::game_tools::declines_request(&reply)
            || matches!(reply.trim(), "отменить улучшение" | "cancel upgrade")
        {
            return None;
        }
        // A saved clarification from before the raid masks existed can still
        // have a pending, explicitly offered substitution for the equipped helmet.
        if has(
            &conversation[i - 1].content,
            &["модульный шлем вместо", "modular helmet in place of"],
        ) && matches!(
            reply.trim(),
            "закрепить надетый модульный шлем" | "keep the equipped modular helmet"
        ) {
            for name in ["crest of the dread master", "dreadful mask"] {
                text = text.replace(name, "helmet");
            }
            continue;
        }
        if has(
            &conversation[i - 1].content,
            &["названия нет в каталоге", "name is absent from the catalog"],
        ) && matches!(
            reply.trim(),
            "шлем" | "голова" | "оставь шлем" | "сохрани шлем" | "helmet" | "keep helmet"
        ) {
            for name in ["crest of the dread master", "dreadful mask"] {
                text = text.replace(name, "helmet");
            }
            continue;
        }
        if let Some(replaced) = super::game_tools::constraints::gcd_reply(&text, &reply) {
            text = replaced;
        } else {
            text.push_str(". ");
            text.push_str(&reply);
        }
    }
    Some((text, start))
}

fn grounded_discipline(conversation: &[ChatMessage]) -> Option<String> {
    for message in conversation.iter().rev() {
        if message.role == "assistant" {
            let Some((_, facts)) = message.content.split_once("\n[Calculator results] ") else {
                continue;
            };
            let Ok(reports) = serde_json::from_str::<Vec<serde_json::Value>>(facts) else {
                continue;
            };
            for report in reports.iter().rev() {
                if report["result"].get("error").is_some() {
                    continue;
                }
                if !matches!(
                    report["tool"].as_str(),
                    Some("prepare_requested_build" | "prepare_actions" | "apply_current_refit")
                ) {
                    continue;
                }
                let Some(facts) = report["result"].as_array() else {
                    continue;
                };
                for fact in facts.iter().rev() {
                    if !matches!(fact["action"].as_str(), Some("assemble" | "refit")) {
                        continue;
                    }
                    if let Some(name) = fact["detail"].as_str() {
                        if let Ok(profile) = swtor_core::alfe::resolve_discipline(name) {
                            return Some(profile.name);
                        }
                    }
                }
            }
        }
    }
    None
}

pub(super) fn parse(
    catalog: &Catalog,
    current: &Character,
    conversation: &[ChatMessage],
) -> Intent {
    use swtor_core::alfe::{self, AccuracyGoal, Augments, Stim};
    if let Some(last) = conversation
        .iter()
        .rposition(|message| message.role == "user")
    {
        if last > 0
            && conversation[last - 1].role == "assistant"
            && own_question(&conversation[last - 1].content)
        {
            let reply = conversation[last].content.to_lowercase();
            if super::game_tools::declines_request(&reply)
                || matches!(reply.trim(), "отменить улучшение" | "cancel upgrade")
            {
                return Intent::Cancelled;
            }
        }
    }
    let Some((text, start)) = effective_text(conversation) else {
        return Intent::Other;
    };
    if !request_subject(&text) {
        return Intent::Other;
    }
    if super::advice::discussion(conversation) {
        return Intent::Other;
    }
    let russian = super::language::russian(conversation);
    if super::game_tools::declines_request(&text) {
        return Intent::Other;
    }
    let clarify = |ru: &str, en: &str| question(russian, ru, en, vec![]);
    let (helmet, text) = match super::entity_helmet::parse(&text) {
        Ok(value) => value,
        Err(_) => return clarify("Уточни, нужен ли шлем без точности для рейдовой маски.", "Should the helmet stay free of Accuracy for a raid mask swap?"),
    };
    if has(
        &text,
        &[
            "not cheapest",
            "not the cheapest",
            "не самый дешевый",
            "не самые дешевые",
        ],
    ) {
        return clarify(
            "Какой критерий улучшения использовать вместо минимальной стоимости?",
            "Which upgrade criterion should I use instead of minimum cost?",
        );
    }
    let words: Vec<_> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    for pair in words.windows(2) {
        if matches!(pair[0], "without" | "no" | "без")
            && has(
                pair[1],
                &[
                    "helmet",
                    "implant",
                    "relic",
                    "weapon",
                    "armor",
                    "equipment",
                    "glove",
                    "boots",
                    "шлем",
                    "имплант",
                    "релик",
                    "оруж",
                    "брон",
                ],
            )
        {
            return clarify("Какие слоты нужно исключить из замен? Уточни условие об отсутствии снаряжения.", "Which slots should be excluded from replacements? Clarify the equipment exclusion.");
        }
    }
    let constraints = match super::game_tools::constraints::parse(&text) {
        Ok(value) => value,
        Err(_) => {
            return question(
                russian,
                "Какой ГКД и гильдбонус использовать?",
                "Which GCD and guild bonus should I use?",
                if russian {
                    vec!["ГКД 1,4".into(), "ГКД 1,3".into()]
                } else {
                    vec!["GCD 1.4".into(), "GCD 1.3".into()]
                },
            )
        }
    };
    let ratings = match super::ratings::parse(&constraints.residual) {
        Ok(value) => value,
        Err(_) => {
            return clarify(
                "Уточни рейтинг предметов и аугментов.",
                "Specify the item and augment ratings.",
            )
        }
    };
    if matches!(ratings.augment_policy(), Some(Augments::Split(_))) {
        return clarify(
            "Распределение аугментов поровну доступно при полной пересборке. Можно задать оба рейтинга в команде «пересобери билд».",
            "An even split between augment ratings is available for a full rebuild. Ask me to rebuild your character and specify both ratings.",
        );
    }
    let mut residual = ratings.residual.clone();
    let mut locked = Vec::new();
    let mut named_items = std::collections::BTreeSet::new();
    // Only names in a keep clause impose a lock; a mentioned item is never purchased.
    for marker in [
        "оставь",
        "сохрани",
        "не меняй",
        "не трогай",
        "keep",
        "preserve",
        "do not change",
        "don't change",
    ] {
        let mut offset = 0;
        while let Some(found) = text[offset..].find(marker) {
            let begin = offset + found + marker.len();
            let tail = &text[begin..];
            let mut end = tail
                .find(|c| matches!(c, '.' | '?' | '!' | ';' | '\n'))
                .unwrap_or(tail.len());
            for boundary in [
                ", with ",
                ", without ",
                ", reach ",
                ", change ",
                ", replace ",
                " and apply ",
                " и примени ",
                ", с ауг",
                ", без ауг",
                ", чтобы ",
            ] {
                if let Some(position) = tail.find(boundary) {
                    end = end.min(position);
                }
            }
            let clause = &tail[..end];
            if has(
                clause,
                &[
                    "all augments",
                    "my augments",
                    "and augments",
                    "все аугменты",
                    "мои аугменты",
                    "и аугменты",
                ],
            ) || clause.trim_start().starts_with("augment")
                || clause.trim_start().starts_with("аугмент")
            {
                return clarify("Сохранение только аугментов требует уточнения. Какие целые слоты закрепить?", "Keeping only augments needs clarification. Which complete equipment slots should I lock?");
            }
            if has(clause, &["armor", "броню", "броня", "доспехи"]) {
                locked.extend(0..=6);
            }
            if has(clause, &["weapons", "оружие", "оружия"]) {
                locked.extend([7, 8]);
            }
            let mut slot_clause = clause.to_owned();
            let mut lock_names = super::catalog_names::full_names_for_character(clause, catalog, current);
            lock_names.sort_by_key(|name| std::cmp::Reverse(name.start));
            for name in lock_names {
                let slots: Vec<_> = current
                    .equipment
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, owned)| {
                        owned
                            .filter(|owned| name.items.contains(&owned.item))
                            .map(|_| slot)
                    })
                    .collect();
                if slots.is_empty() {
                    return clarify(
                        "Указанный предмет не надет. Какой надетый предмет сохранить?",
                        "That item is not equipped. Which equipped item should I keep?",
                    );
                }
                if slots.len() > 1 && !has(clause, &["both", "all", "оба", "обе", "все"]) {
                    return clarify(
                        "Предмет надет в нескольких слотах. Какой слот сохранить?",
                        "That item occupies multiple slots. Which slot should I keep?",
                    );
                }
                locked.extend(slots);
                named_items.extend(name.items.iter().copied());
                residual = residual.replace(&clause[name.start..name.end], " ");
                slot_clause.replace_range(name.start..name.end, " ");
            }
            let aliases: &[(&[&str], &[usize])] = &[
                (&["helmet", "head", "шлем", "голов"], &[0]),
                (&["wrist", "bracer", "наручи", "запясть"], &[1]),
                (&["chest", "нагруд", "торс"], &[2]),
                (&["glove", "перчат"], &[3]),
                (&["boots", "сапог", "ботин"], &[4]),
                (&["waist", "belt", "пояс"], &[5]),
                (&["legs", "понож", "штаны"], &[6]),
                (&["mainhand", "основное оружие"], &[7]),
                (&["offhand", "вспомогательное оружие"], &[8]),
                (&["earpiece", "ear", "ушн"], &[9]),
            ];
            for (names, slots) in aliases {
                if has(&slot_clause, names) {
                    locked.extend_from_slice(slots);
                }
            }
            for (en, ru, slots) in [
                ("implant", "имплант", [10, 11]),
                ("relic", "релик", [12, 13]),
            ] {
                if !has(&slot_clause, &[en, ru]) {
                    continue;
                }
                let choice = conversation[start..]
                    .windows(2)
                    .filter_map(|pair| {
                        let question = &pair[0];
                        let reply = &pair[1];
                        let reply_text = reply.content.to_lowercase();
                        (question.role == "assistant"
                            && own_question(&question.content)
                            && has(&question.content, &["двух слотов", "two slots"])
                            && reply.role == "user"
                            && has(&reply_text, &[en, ru]))
                        .then_some(reply_text)
                    })
                    .last()
                    .unwrap_or_default();
                let local = format!("{slot_clause} {choice}");
                let label = if slots[0] == 10 {
                    "имплант"
                } else {
                    "реликвия"
                };
                let first = has(
                    &local,
                    &[
                        &format!("first {en}"),
                        &format!("{en} 1"),
                        &format!("первый {ru}"),
                        &format!("{ru} 1"),
                        &format!("{label} 1"),
                        if slots[0] == 12 {
                            "первая реликвия"
                        } else {
                            "первый имплант"
                        },
                        if slots[0] == 12 {
                            "первую реликвию"
                        } else {
                            "первый имплант"
                        },
                    ],
                );
                let second = has(
                    &local,
                    &[
                        &format!("second {en}"),
                        &format!("{en} 2"),
                        &format!("второй {ru}"),
                        &format!("{ru} 2"),
                        &format!("{label} 2"),
                        if slots[0] == 12 {
                            "вторая реликвия"
                        } else {
                            "второй имплант"
                        },
                        if slots[0] == 12 {
                            "вторую реликвию"
                        } else {
                            "второй имплант"
                        },
                    ],
                );
                let both = has(&local, &["both", "all", "оба", "обе", "все"]);
                if both
                    && has(
                        &local,
                        &[
                            "only first",
                            "only second",
                            "только первый",
                            "только второй",
                            "только первую",
                            "только вторую",
                        ],
                    )
                {
                    return clarify(
                        "Сохранить оба слота или только один?",
                        "Keep both slots or only one?",
                    );
                }
                if both || (first && second) {
                    locked.extend(slots);
                } else if first {
                    locked.push(slots[0]);
                } else if second {
                    locked.push(slots[1]);
                } else {
                    return question(
                        russian,
                        "Какой из двух слотов сохранить?",
                        "Which of the two slots should I keep?",
                        if russian {
                            let label = if slots[0] == 10 {
                                "имплант"
                            } else {
                                "реликвия"
                            };
                            vec![
                                format!("{label} 1"),
                                format!("{label} 2"),
                                if slots[0] == 10 {
                                    "оба импланта".into()
                                } else {
                                    "обе реликвии".into()
                                },
                            ]
                        } else {
                            vec![
                                format!("first {en}"),
                                format!("second {en}"),
                                format!("both {en}s"),
                            ]
                        },
                    );
                }
            }
            offset = begin + end;
            if offset >= text.len() {
                break;
            }
        }
    }
    for (slot, phrases) in [
        (
            10,
            [
                "replace first implant",
                "replace the first implant",
                "change first implant",
                "замени первый имплант",
            ],
        ),
        (
            11,
            [
                "replace second implant",
                "replace the second implant",
                "change second implant",
                "замени второй имплант",
            ],
        ),
        (
            12,
            [
                "replace first relic",
                "replace the first relic",
                "change first relic",
                "замени первую реликвию",
            ],
        ),
        (
            13,
            [
                "replace second relic",
                "replace the second relic",
                "change second relic",
                "замени вторую реликвию",
            ],
        ),
    ] {
        if locked.contains(&slot) && has(&text, &phrases) {
            return clarify(
                "Один слот одновременно закреплен и выбран для замены. Как поступить?",
                "The same slot is both locked and selected for replacement. Which should I do?",
            );
        }
    }
    // The modifier helpers tokenize apostrophes and punctuation. Match the
    // resulting spans again so a real title such as Intelligence Agent's
    // Helmet is consumed exactly, without discarding adjacent restrictions.
    let mut names = super::catalog_names::full_names(&residual, catalog);
    names.sort_by_key(|name| std::cmp::Reverse(name.start));
    for name in names {
        if name.items.iter().any(|item| named_items.contains(item)) {
            residual.replace_range(name.start..name.end, " ");
        }
    }
    let resolved = alfe::resolve_build_terms(&residual);
    let (profile, mut residual) = if let Some(value) = resolved {
        value
    } else {
        let candidates = alfe::search_disciplines(&residual);
        if !candidates.is_empty() {
            return question(
                russian,
                "Какую дисциплину использовать?",
                "Which discipline should I use?",
                candidates.iter().take(6).map(|p| p.name.clone()).collect(),
            );
        }
        if let Some(name) = grounded_discipline(&conversation[..start]) {
            (
                alfe::resolve_discipline(&name).expect("previously resolved discipline"),
                residual,
            )
        } else {
            return question(
                russian,
                "Какую дисциплину использовать для текущего билда?",
                "Which discipline should I use for your current build?",
                if russian {
                    vec!["венга".into(), "уточню дисциплину".into()]
                } else {
                    vec!["Vengeance".into(), "I'll specify a discipline".into()]
                },
            );
        }
    };
    if let Some(note) = ratings.family_note(&profile, russian) {
        return Intent::Clarify {
            question: note,
            options: vec![],
        };
    }
    let mut request = BuildRequest::for_discipline(&profile.name);
    request.gcd = constraints.gcd;
    if constraints.lightning_alacrity.is_some() && !profile.supports_lightning_alacrity() {
        return clarify(
            "Эти боевые бонусы алакрити доступны для Lightning и Telekinetics. Какую дисциплину использовать?",
            "These combat alacrity bonuses are available for Lightning and Telekinetics. Which discipline should I use?",
        );
    }
    request.lightning_alacrity = constraints.lightning_alacrity;
    request.guild = constraints.guild;
    request.rating = ratings.gear;
    request.armor_family = ratings.kalikoran_family.map(str::to_owned);
    request.entity_helmet = helmet.filter(|_| profile.role == alfe::Role::Damage);
    if has(
        &text,
        &[
            "only weapon",
            "weapons only",
            "только оружие",
            "только оружия",
        ],
    ) {
        request.slots = Some(vec![7, 8]);
    } else if has(
        &text,
        &[
            "only helmet",
            "only implant",
            "only relic",
            "только шлем",
            "только имплант",
            "только релик",
        ],
    ) {
        return clarify(
            "Какие именно слоты разрешено менять?",
            "Which exact slots may I change?",
        );
    }
    if let Some(rating) = ratings.augment {
        request.augments = Augments::Rating(rating);
    }
    if has(&ratings.residual, &["без ауг", "without augment", "no augment"]) {
        request.augments = Augments::None;
    }
    for (name, value) in [
        ("versatile", Stim::Versatile),
        ("proficient", Stim::Proficient),
        ("fortitude", Stim::Fortitude),
    ] {
        if residual.contains(name) {
            if request.stim.is_some_and(|previous| previous != value) {
                return clarify("Какой стим использовать?", "Which stim should I use?");
            }
            request.stim = Some(value);
            residual = residual.replace(name, " ");
        }
    }
    if has(&text, &["without stim", "no stim", "без стим"]) {
        if request.stim.is_some_and(|previous| previous != Stim::None) {
            return clarify("Какой стим использовать?", "Which stim should I use?");
        }
        request.stim = Some(Stim::None);
        for phrase in ["without stim", "no stim", "без стима", "без стим"] {
            residual = residual.replace(phrase, " ");
        }
    }
    // Explicit thresholds bind to their stat, and never consume an unexplained number.
    let mut tokens: Vec<String> = residual.split_whitespace().map(str::to_owned).collect();
    let mut removed = vec![false; tokens.len()];
    for i in 0..tokens.len() {
        let stat = tokens[i].as_str();
        let kind = if matches!(stat, "accuracy" | "точность" | "точности") {
            1
        } else if matches!(stat, "alacrity" | "алакрити" | "скорость" | "скорости")
        {
            2
        } else if matches!(stat, "shield" | "щит" | "щита") {
            3
        } else {
            continue;
        };
        let number = [i.checked_sub(1), (i + 1 < tokens.len()).then_some(i + 1)]
            .into_iter()
            .flatten()
            .find_map(|j| {
                tokens[j]
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()
                    .map(|value| (j, value))
            });
        if let Some((j, value)) = number {
            let percent = tokens.get(j + 1).is_some_and(|s| s == "%");
            if value < 0.0
                || value > 1_000_000.0
                || j.checked_sub(1)
                    .is_some_and(|k| matches!(tokens[k].as_str(), "-" | "+"))
                || (kind != 1 && (percent || value.fract() != 0.0))
                || (kind == 1 && percent && value > 200.0)
            {
                return clarify(
                    "Уточни числовой порог характеристики.",
                    "Specify a valid stat threshold.",
                );
            }
            match kind {
                1 => {
                    let goal = if percent {
                        AccuracyGoal::Percent(value)
                    } else {
                        AccuracyGoal::Rating(value as i64)
                    };
                    if request.accuracy_goal.is_some_and(|old| old != goal) {
                        return clarify(
                            "Какой порог точности использовать?",
                            "Which accuracy threshold should I use?",
                        );
                    }
                    request.accuracy_goal = Some(goal);
                }
                2 => {
                    if request.alacrity_goal.is_some_and(|old| old != value as i64) {
                        return clarify(
                            "Какой порог скорости использовать?",
                            "Which alacrity threshold should I use?",
                        );
                    }
                    request.alacrity_goal = Some(value as i64);
                }
                _ => {
                    if request.shield_goal.is_some_and(|old| old != value as i64) {
                        return clarify(
                            "Какой порог щита использовать?",
                            "Which shield threshold should I use?",
                        );
                    }
                    request.shield_goal = Some(value as i64);
                }
            }
            removed[i] = true;
            removed[j] = true;
            if percent {
                removed[j + 1] = true;
            }
        }
    }
    let filler = "я уже одет в на мой мои моих моего мою текущий текущего текущую билд билда снаряжение экипировку дособери досборка доведи цели оптимизируй улучши дооптимизируй оставь сохрани не меняй трогай оба обе все импланта импланты имплант первый второй реликвии реликвия шлем голову наручи запястья нагрудник торс перчатки сапоги ботинки пояс поножи штаны ушной слот основное вспомогательное оружие что дешевле всего поменять заменить чтобы добрать точность точности сохранить гкд и а также для пожалуйста мне без аугментов аугментами минимальными дешевыми минимальные дешевые аугменты стим стимом порог до достигнуть применить примени замени надень экипируй изменения замены только анализ покажи проанализируй улучшение улучшения улучшить i am already wearing my current character build loadout gear improve optimize optimise upgrade refit keep preserve do not don t change both all implant implants first second relic relics helmet head wrist bracers bracer chest gloves boots waist belt legs mainhand offhand earpiece ear weapon weapons and or the a an for in to with without no augments augment lowest cheapest cheap minimal stim accuracy alacrity shield reach retain maintain target at least get what which is way change replace changes replacements apply equip please preview only analyze analyse show suggest recommend advice";
    let allowed: std::collections::BTreeSet<_> = filler.split_whitespace()
        .chain("equipment armor броню броня доспехи всю первая первую вторая вторую реликвию upgrades how would should could can if never read read-only как если изменений применить заменить нужно можно нужное предметы".split_whitespace()).collect();
    for (i, token) in tokens.iter_mut().enumerate() {
        if removed[i]
            || token.chars().all(|c| !c.is_alphanumeric())
            || allowed.contains(token.as_str())
            || profile.recognizes_word(token)
            || profile.recognizes_role(token)
        {
            continue;
        }
        if matches!(token.as_str(), "1" | "2")
            && has(&text, &["implant", "имплант", "relic", "релик"])
        {
            continue;
        }
        return clarify(&format!("Как учесть условие «{token}»? Уточни его, сохранив остальные ограничения."), &format!("How should I handle the constraint ‘{token}’? Specify it while retaining the other restrictions."));
    }
    locked.sort_unstable();
    locked.dedup();
    let apply = apply_authorized(&text);
    Intent::Plan {
        request,
        locked,
        cheapest: has(&text, &["дешев", "cheap", "minimum cost", "lowest cost"]),
        apply,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(text: &str) -> Vec<ChatMessage> {
        vec![ChatMessage {
            role: "user".into(),
            content: text.into(),
        }]
    }

    #[test]
    fn refit_intent_preview_locks_slots_and_preserves_gcd() {
        let intent = parse(
            &Catalog::load(),
            &Character::default(),
            &chat(
                "Improve my current Vengeance build, keep helmet and both implants, reach 1.4s GCD",
            ),
        );
        let Intent::Plan {
            request,
            locked,
            apply,
            ..
        } = intent
        else {
            panic!("{intent:?}")
        };
        assert_eq!(locked, vec![0, 10, 11]);
        assert_eq!(request.gcd, Some(swtor_core::alfe::GcdTarget::Standard));
        assert!(!apply);
    }

    #[test]
    fn refit_intent_classic_and_single_item_requests_are_other() {
        for text in [
            "собери билд на венгу",
            "buy Crest of the Dread Master",
            "сохрани текущий билд",
            "equip my helmet",
        ] {
            assert!(
                matches!(
                    parse(&Catalog::load(), &Character::default(), &chat(text)),
                    Intent::Other
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn refit_intent_missing_discipline_clarifies_and_resumes() {
        let catalog = Catalog::load();
        let current = Character::default();
        let mut history = chat("Дособери мой текущий билд, оставь оба импланта");
        let Intent::Clarify { question, options } = parse(&catalog, &current, &history) else {
            panic!("expected question")
        };
        assert!(question.starts_with("Уточнение улучшения:"));
        assert!(!options.is_empty());
        history.push(ChatMessage {
            role: "assistant".into(),
            content: question,
        });
        history.push(ChatMessage {
            role: "user".into(),
            content: "венга".into(),
        });
        let Intent::Plan { locked, apply, .. } = parse(&catalog, &current, &history) else {
            panic!("expected resumed plan")
        };
        assert_eq!(locked, vec![10, 11]);
        assert!(!apply);
    }

    #[test]
    fn refit_intent_ambiguous_implant_and_unknown_modifier_clarify() {
        for text in [
            "Improve my current Vengeance build, keep implant",
            "Improve my current Vengeance build with magical sockets",
            "Оптимизируй текущий билд на венгу, оставь Unknown Crown",
        ] {
            assert!(
                matches!(
                    parse(&Catalog::load(), &Character::default(), &chat(text)),
                    Intent::Clarify { .. }
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn refit_intent_actual_named_helmet_is_locked_and_cheapest_previewed() {
        let catalog = Catalog::load();
        let mut current = Character::default();
        let item = catalog.items.iter().position(|item| item.name == "Crest of the Dread Master").unwrap();
        current.equipment[0] = Some(swtor_core::OwnedItem { id: 1, item });
        let intent = parse(&catalog, &current, &chat("Я уже одет в венгу. Оставь Crest of the Dread Master и оба моих импланта. Что дешевле всего поменять, чтобы добрать точность и сохранить ГКД 1,4?"));
        let Intent::Plan {
            locked,
            cheapest,
            apply,
            ..
        } = intent
        else {
            panic!("{intent:?}")
        };
        assert_eq!(locked, vec![0, 10, 11]);
        assert!(cheapest);
        assert!(!apply);
    }

    #[test]
    fn refit_intent_integration_prompt_and_explicit_apply() {
        let text = "Improve my current Vengeance build, keep both implants. What is the cheapest way to reach a 1.4s GCD and the accuracy target?";
        let intent = parse(&Catalog::load(), &Character::default(), &chat(text));
        let Intent::Plan {
            locked,
            cheapest,
            apply,
            ..
        } = intent
        else {
            panic!("{intent:?}")
        };
        assert_eq!(locked, vec![10, 11]);
        assert!(cheapest);
        assert!(!apply);
        assert!(matches!(
            parse(
                &Catalog::load(),
                &Character::default(),
                &chat("Optimize my current Vengeance build and apply changes")
            ),
            Intent::Plan { apply: true, .. }
        ));
    }

    #[test]
    fn refit_intent_grounded_applied_profile_only() {
        let catalog = Catalog::load();
        let current = Character::default();
        for prior in ["I recommend Vengeance", "Vengeance\n[Calculator results] [{\"tool\":\"preview_current_refit\",\"result\":[{\"action\":\"refit\",\"detail\":\"Vengeance\"}]}]"] {
            let history = vec![ChatMessage { role: "assistant".into(), content: prior.into() }, ChatMessage { role: "user".into(), content: "Improve my current build".into() }];
            assert!(matches!(parse(&catalog, &current, &history), Intent::Clarify { .. }));
        }
        let history = vec![ChatMessage { role: "assistant".into(), content: "Applied\n[Calculator results] [{\"tool\":\"prepare_requested_build\",\"result\":[{\"action\":\"assemble\",\"detail\":\"Vengeance\"}]}]".into() }, ChatMessage { role: "user".into(), content: "Improve my current build".into() }];
        let intent = parse(&catalog, &current, &history);
        assert!(matches!(intent, Intent::Plan { .. }), "{intent:?}");
    }

    #[test]
    fn refit_intent_ambiguous_lock_answer_preserves_other_constraints() {
        let catalog = Catalog::load();
        let current = Character::default();
        let mut history =
            chat("Improve my current Vengeance build with GCD 1.4, keep helmet and implant");
        let Intent::Clarify { question, options } = parse(&catalog, &current, &history) else {
            panic!("expected question")
        };
        assert!(options.iter().any(|option| option == "first implant"));
        history.push(ChatMessage {
            role: "assistant".into(),
            content: question,
        });
        history.push(ChatMessage {
            role: "user".into(),
            content: "first implant".into(),
        });
        let intent = parse(&catalog, &current, &history);
        let Intent::Plan {
            request, locked, ..
        } = intent
        else {
            panic!("{intent:?}")
        };
        assert_eq!(locked, vec![0, 10]);
        assert_eq!(request.gcd, Some(swtor_core::alfe::GcdTarget::Standard));
    }

    #[test]
    fn augment_shorthand_in_an_upgrade_keeps_the_selected_grade_or_exclusion() {
        use swtor_core::alfe::Augments;
        for (text, expected) in [
            (
                "Улучши текущий билд Fury с 86-ми аугами",
                Augments::Rating(318),
            ),
            (
                "Optimize my current Fury build without augs",
                Augments::None,
            ),
        ] {
            let intent = parse(&Catalog::load(), &Character::default(), &chat(text));
            let Intent::Plan { request, .. } = intent else {
                panic!("{text}: {intent:?}")
            };
            assert_eq!(request.augments, expected, "{text}");
        }
    }

    #[test]
    fn refit_intent_ratings_and_stat_thresholds_bind_to_request() {
        let intent = parse(&Catalog::load(), &Character::default(), &chat("Optimize my current Vengeance build, item rating 344, augment rating 318, accuracy 110%, alacrity 2054, with proficient stim and without guild bonus"));
        let Intent::Plan { request, .. } = intent else {
            panic!("{intent:?}")
        };
        assert_eq!(request.rating, Some(344));
        assert_eq!(request.augments, swtor_core::alfe::Augments::Rating(318));
        assert_eq!(
            request.accuracy_goal,
            Some(swtor_core::alfe::AccuracyGoal::Percent(110.0))
        );
        assert_eq!(request.alacrity_goal, Some(2054));
        assert_eq!(request.stim, Some(swtor_core::alfe::Stim::Proficient));
        assert_eq!(request.guild, Some(swtor_core::alfe::GuildBonus::None));
    }

    #[test]
    fn explicit_no_stim_is_preserved_in_refit_requests() {
        for text in [
            "Optimize my current Vengeance build without stim",
            "Улучши текущий билд Fury без стима",
        ] {
            let intent = parse(&Catalog::load(), &Character::default(), &chat(text));
            let Intent::Plan { request, .. } = intent else {
                panic!("{text}: {intent:?}")
            };
            assert_eq!(request.stim, Some(swtor_core::alfe::Stim::None));
        }
    }

    #[test]
    fn existing_mask_substitution_reply_is_honored_in_an_old_chat() {
        let catalog = Catalog::load();
        let mut current = Character::default();
        let item = catalog
            .items
            .iter()
            .position(|item| {
                item.category == "helmet"
                    && ["armoring", "mod", "enhancement"]
                        .iter()
                        .all(|kind| item.components.iter().any(|component| component == kind))
            })
            .unwrap();
        current.equipment[0] = Some(swtor_core::OwnedItem { id: 1, item });
        let mut history = chat("Я уже одет в венгу. Оставь Crest of the Dread Master и оба моих импланта. Что дешевле всего поменять, чтобы добрать точность и сохранить ГКД 1,4?");
        let Intent::Clarify { question, .. } = parse(&catalog, &current, &history) else {
            panic!("the named mask is not equipped");
        };
        assert!(question.contains("не надет"), "{question}");
        history.push(ChatMessage {
            role: "assistant".into(),
            content: "Уточнение улучшения: Этого названия нет в каталоге. Закрепить надетый модульный шлем вместо указанного предмета вместе со всеми его модификациями?".into(),
        });
        history.push(ChatMessage {
            role: "user".into(),
            content: "Закрепить надетый модульный шлем".into(),
        });
        let intent = parse(&catalog, &current, &history);
        let Intent::Plan {
            request,
            locked,
            cheapest,
            apply,
        } = intent
        else {
            panic!("{intent:?}")
        };
        assert_eq!(locked, vec![0, 10, 11]);
        assert_eq!(request.gcd, Some(swtor_core::alfe::GcdTarget::Standard));
        assert!(cheapest);
        assert!(!apply);
    }

    #[test]
    fn refit_intent_mutation_requires_whole_imperative_and_no_hypothetical() {
        for text in [
            "Improve my current Vengeance equipment",
            "Improve my current Vengeance build. How would I apply upgrades?",
            "Improve my current Vengeance build, don't apply changes",
            "Improve my current Vengeance build, don’t equip changes",
            "Improve my current Vengeance build, do not equip changes",
            "Улучши текущий билд на венгу. Что заменить?",
            "Оптимизируй текущий билд на венгу, что заменить чтобы добрать точность?",
            "Оптимизируй текущий билд на венгу, не применяй изменения",
        ] {
            assert!(
                !matches!(
                    parse(&Catalog::load(), &Character::default(), &chat(text)),
                    Intent::Plan { apply: true, .. }
                ),
                "{text}"
            );
        }
        for text in [
            "Improve my current Vengeance equipment and apply changes",
            "Оптимизируй текущий билд на венгу и замени нужное",
            "Equip upgrades and improve my current Vengeance build",
        ] {
            let intent = parse(&Catalog::load(), &Character::default(), &chat(text));
            assert!(
                matches!(intent, Intent::Plan { apply: true, .. }),
                "{text}: {intent:?}"
            );
        }
    }

    #[test]
    fn refit_intent_real_apostrophe_title_is_consumed_as_a_lock() {
        let catalog = Catalog::load();
        let mut current = Character::default();
        let item = catalog
            .items
            .iter()
            .position(|item| item.name == "Intelligence Agent's Helmet")
            .unwrap();
        current.equipment[0] = Some(swtor_core::OwnedItem { id: 1, item });
        let intent = parse(&catalog, &current, &chat("Improve my current Vengeance build, keep Intelligence Agent's Helmet and both implants"));
        let Intent::Plan { locked, .. } = intent else {
            panic!("{intent:?}")
        };
        assert_eq!(locked, vec![0, 10, 11]);
    }

    #[test]
    fn refit_intent_new_request_does_not_inherit_pending_locks() {
        let catalog = Catalog::load();
        let current = Character::default();
        let mut history = chat("Improve my current build, keep helmet and both implants");
        let Intent::Clarify { question, .. } = parse(&catalog, &current, &history) else {
            panic!("expected clarification")
        };
        history.push(ChatMessage {
            role: "assistant".into(),
            content: question,
        });
        history.push(ChatMessage {
            role: "user".into(),
            content: "Improve my current Vengeance build".into(),
        });
        let intent = parse(&catalog, &current, &history);
        let Intent::Plan { locked, .. } = intent else {
            panic!("{intent:?}")
        };
        assert!(locked.is_empty());
        history.last_mut().unwrap().content = "Build Vengeance".into();
        assert!(matches!(parse(&catalog, &current, &history), Intent::Other));
        history.last_mut().unwrap().content = "Cancel upgrade".into();
        assert!(matches!(
            parse(&catalog, &current, &history),
            Intent::Cancelled
        ));
        assert_eq!(current, Character::default());
    }

    #[test]
    fn refit_intent_does_not_drop_negated_equipment_constraints() {
        for text in [
            "Improve my current Vengeance build without helmet",
            "Improve my current Vengeance build, not cheapest",
        ] {
            let intent = parse(&Catalog::load(), &Character::default(), &chat(text));
            assert!(
                matches!(intent, Intent::Clarify { .. }),
                "{text}: {intent:?}"
            );
        }
    }

    #[test]
    fn refit_intent_named_implant_does_not_trigger_generic_slot_ambiguity() {
        let mut catalog = Catalog::load();
        let mut current = Character::default();
        let mut implant = catalog
            .items
            .iter()
            .find(|item| item.category == "implant")
            .unwrap()
            .clone();
        implant.name = "Adept Implant".into();
        let item = catalog.items.len();
        catalog.items.push(implant);
        current.equipment[10] = Some(swtor_core::OwnedItem { id: 1, item });
        let text = format!(
            "Improve my current Vengeance build, keep {}",
            catalog.items[item].name
        );
        let intent = parse(&catalog, &current, &chat(&text));
        let Intent::Plan { locked, .. } = intent else {
            panic!("{intent:?}")
        };
        assert_eq!(locked, vec![10]);
    }

    #[test]
    fn refit_intent_numbered_locks_are_local_and_additive() {
        for (restriction, expected) in [
            ("keep first implant and second implant", vec![10, 11]),
            ("keep first relic and second relic", vec![12, 13]),
            ("keep both implants. Keep first relic", vec![10, 11, 12]),
            ("keep both relics. Keep second implant", vec![11, 12, 13]),
            ("оставь первый имплант и второй имплант", vec![10, 11]),
            ("оставь первую реликвию и вторую реликвию", vec![12, 13]),
        ] {
            let intent = parse(
                &Catalog::load(),
                &Character::default(),
                &chat(&format!(
                    "Improve my current Vengeance build, {restriction}"
                )),
            );
            let Intent::Plan { locked, .. } = intent else {
                panic!("{restriction}: {intent:?}")
            };
            assert_eq!(locked, expected, "{restriction}");
        }
        for restriction in [
            "keep both implants and only first implant",
            "keep both implants. Replace first implant",
            "keep both relics. Replace second relic",
        ] {
            let intent = parse(
                &Catalog::load(),
                &Character::default(),
                &chat(&format!(
                    "Improve my current Vengeance build, {restriction}"
                )),
            );
            assert!(
                matches!(intent, Intent::Clarify { .. }),
                "{restriction}: {intent:?}"
            );
        }
    }
}
