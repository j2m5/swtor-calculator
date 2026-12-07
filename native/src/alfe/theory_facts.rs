use super::{ChatMessage, ToolReport};
use swtor_core::alfe::{
    self, AccuracyGoal, BuildRequest, Discipline, GcdTarget, GuildBonus, Passive, Role, Stim,
};
use swtor_core::{Catalog, Character};

/// Render only facts whose subject is present in the user's question. A tool
/// report is not evidence for game mechanics absent from the bundled rules.
pub(super) fn answer(
    catalog: &Catalog,
    character: &Character,
    conversation: &[ChatMessage],
    _reports: &[ToolReport],
) -> Option<String> {
    let question = &conversation
        .iter()
        .rev()
        .find(|m| m.role == "user")?
        .content;
    let query = question.to_lowercase().replace('ё', "е");
    // A named stim, discipline or stat inside a different subject is not a
    // request for a catalog entry. Mixed questions are split by the caller.
    if contains(
        &query,
        &[
            "rotation",
            "ротаци",
            "tactic",
            "тактик",
            "boss",
            "босс",
            "parse",
            "парс",
            "lore",
            "history",
            "истори",
            "сюжет",
            "raid strategy",
            "операци",
            "damage per second",
            "сколько дпс",
        ],
    ) {
        return None;
    }
    let russian = super::language::russian(conversation);
    if let Some(items) = item_fact(catalog, character, &query, russian) {
        return Some(items);
    }
    if contains(
        &query,
        &[
            "where",
            "где",
            "vendor",
            "торгов",
            "craft",
            "крафт",
            "keybind",
            "hotkey",
            "бинд",
            "quest",
            "квест",
            "купить",
            "buy",
            "стоим",
            "цен",
            "price",
        ],
    ) {
        return None;
    }
    if contains(
        &query,
        &[
            "my stats",
            "current stats",
            "actual stats",
            "мои стат",
            "мои характерист",
            "текущие стат",
            "текущие характерист",
            "покажи стат",
        ],
    ) {
        return Some(
            super::factual_summary(catalog, character, russian)
                .trim()
                .to_owned(),
        );
    }
    let profile = alfe::resolve_discipline(question).ok();
    let mut sections = Vec::new();
    if contains(&query, &["alacrity", "алакрит", "скорост", "gcd", "гкд"]) {
        sections.push(alacrity_fact(
            question,
            &query,
            character,
            profile.as_ref(),
            russian,
        )?);
    }
    if contains(&query, &["accuracy", "точност"]) {
        sections.push(accuracy_fact(
            catalog,
            question,
            character,
            profile.as_ref(),
            russian,
        ));
    }
    if contains(&query, &["stim", "стим"]) {
        sections.push(stim_fact(
            catalog,
            character,
            &query,
            profile.as_ref(),
            russian,
        ));
    }
    if contains(
        &query,
        &["guild", "гильд", "zeal", "fortune", "пассив", "passive"],
    ) && sections.is_empty()
    {
        sections.push(bonus_fact(profile.as_ref(), russian));
    }
    if sections.is_empty()
        && contains(
            &query,
            &[
                "discipline",
                "дисциплин",
                "спек",
                "what is",
                "что за",
                "расскажи",
                "explain",
            ],
        )
    {
        if profile.is_none() && contains(&query, &["choose", "pick", "выбрать", "выбира", "выбор"])
        {
            let mut roles = alfe::profiles()
                .into_iter()
                .map(|p| role_label(p.role, russian))
                .collect::<Vec<_>>();
            roles.sort_unstable();
            roles.dedup();
            let roles = roles.join(", ");
            return Some(if russian {
                format!("В локальных профилях есть роли: {roles}. Какой класс вы хотите играть и какая роль вам ближе? После этого можно показать подходящие дисциплины и их требования к статам.")
            } else {
                format!("Local profiles cover these roles: {roles}. Which class would you like to play, and which role do you prefer? Then I can show matching disciplines and their stat requirements.")
            });
        }
        let profile = profile.as_ref()?;
        let label = side_label(profile, question);
        let role = role_label(profile.role, russian);
        sections.push(if russian {
            format!(
                "Локальный профиль {label}: роль — {role}. Импланты в профиле: {}. {}",
                profile.implants.join(", "),
                passive_fact(profile, russian)
            )
        } else {
            format!(
                "Local profile for {label}: role — {role}. Profile implants: {}. {}",
                profile.implants.join(", "),
                passive_fact(profile, russian)
            )
        });
    }
    (!sections.is_empty()).then(|| sections.join("\n\n"))
}

fn contains(text: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| text.contains(term))
}

fn bonus_question(russian: bool) -> &'static str {
    if russian { "Как называется бонус или эффект, который нужно проверить?" }
    else { "What is the name of the bonus or effect you want to check?" }
}

/// Item records carry ratings and stats. They do not model proc stacking in combat.
pub(super) fn stacking_limit(
    catalog: &Catalog, character: &Character, conversation: &[ChatMessage],
) -> Option<String> {
    let (latest, history) = conversation.split_last()?;
    let query = latest.content.trim().to_lowercase();
    let asks_about_stacking = |text: &str| {
        contains(text, &["stack", "суммир", "стака"]) &&
            contains(text, &["bonus", "effect", "proc", "бонус", "эффект", "прок"])
    };
    let naming_item = matches!(history, [.., request, question]
        if request.role == "user" && asks_about_stacking(&request.content.to_lowercase())
            && question.role == "assistant" && [true, false].into_iter().any(|ru| question.content == bonus_question(ru)));
    if !naming_item && !asks_about_stacking(&query) { return None; }
    let scope = super::game_tools::Scope::from_conversation(std::slice::from_ref(latest));
    if !scope.allowed.is_empty() || scope.save { return None; }
    let matches = super::catalog_names::full_names_for_character(&query, catalog, character);
    let [matched] = matches.as_slice() else { return None; };
    if naming_item && (!query[..matched.start].trim().is_empty()
        || !query[matched.end..].trim_matches(['.', '!', '?', ' ']).is_empty()) {
        return None;
    }
    let [index] = matched.items.as_slice() else { return None; };
    let item = &catalog.items[*index];
    Some(if super::language::russian(conversation) {
        format!("{} — рейтинг {}. Калькулятор учитывает характеристики предмета. Данных о суммировании этого эффекта в бою нет.", item.name, item.rating)
    } else {
        format!("{} has item rating {}. The calculator includes its stats. Its data does not specify whether this effect stacks in combat.", item.name, item.rating)
    })
}

pub(super) fn missing_detail(question: &str, russian: bool) -> &'static str {
    let text = question.to_lowercase();
    if contains(&text, &["бонус", "баф", "эффект", "bonus", "buff", "effect", "proc"]) {
        bonus_question(russian)
    } else if contains(&text, &["предмет", "замен", "вещ", "item", "piece", "swap", "replace"]) {
        if russian { "Как называется предмет или слот, для которого нужен расчёт?" }
        else { "Which item or equipment slot should I use for the calculation?" }
    } else if russian {
        "Какую характеристику или эффект экипировки нужно проверить в калькуляторе?"
    } else {
        "Which stat or equipment effect would you like me to check in the calculator?"
    }
}

fn side_label(profile: &Discipline, question: &str) -> String {
    let tokens = format!(
        " {} ",
        question
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let names = profile
        .name
        .split('/')
        .filter(|name| tokens.contains(&format!(" {} ", name.to_lowercase())))
        .collect::<Vec<_>>();
    if let [name] = names.as_slice() {
        return (*name).into();
    }
    profile
        .mentioned_side(question)
        .map(|(class, spec)| format!("{class} / {spec}"))
        .unwrap_or_else(|| profile.name.clone())
}

fn role_label(role: Role, russian: bool) -> &'static str {
    match (role, russian) {
        (Role::Damage, _) => "DPS",
        (Role::Tank, true) => "танк",
        (Role::Healer, true) => "хилер",
        (Role::Tank, false) => "tank",
        (Role::Healer, false) => "healer",
    }
}

fn active_guild(character: &Character) -> GuildBonus {
    if character.buffs.guild_alacrity {
        GuildBonus::Alacrity
    } else if character.buffs.guild_critical {
        GuildBonus::Fortune
    } else {
        GuildBonus::None
    }
}

fn guild_label(guild: GuildBonus, russian: bool) -> &'static str {
    match guild {
        GuildBonus::Alacrity => "Zeal",
        GuildBonus::Fortune => "Fortune",
        GuildBonus::None if russian => "без гильдейского бонуса",
        GuildBonus::None => "no guild bonus",
    }
}

fn alacrity_fact(
    question: &str,
    query: &str,
    character: &Character,
    profile: Option<&Discipline>,
    russian: bool,
) -> Option<String> {
    // Reuse the shared modifier parser, including negation and conflicting
    // modifiers. Its errors are useful evidence too, without guessing a target.
    let constraints = match super::game_tools::constraints::parse(query) {
        Ok(value) => value,
        Err(_) => {
            return Some(if russian {
                "Правила калькулятора поддерживают ГКД 1,4 и 1,3 секунды. Уточните один ГКД и гильдейский бонус.".into()
            } else {
                "Calculator rules support 1.4s and 1.3s GCD. Specify one GCD and guild bonus.".into()
            })
        }
    };
    let guild = constraints.guild.unwrap_or_else(|| active_guild(character));
    let gcd = constraints.gcd.unwrap_or(GcdTarget::Standard);
    if constraints.lightning_alacrity.is_some() && !profile.is_some_and(Discipline::supports_lightning_alacrity) {
        return Some(if russian {
            "Эти боевые бонусы алакрити учитываются для Lightning и Telekinetics. Для какой дисциплины посчитать порог?".into()
        } else {
            "These combat alacrity bonuses apply to Lightning and Telekinetics. Which discipline should I calculate the threshold for?".into()
        });
    }
    let seconds = match (gcd, russian) {
        (GcdTarget::Standard, true) => "1,4",
        (GcdTarget::Fast, true) => "1,3",
        (GcdTarget::Standard, false) => "1.4",
        (GcdTarget::Fast, false) => "1.3",
    };
    let profiles;
    let candidates: Vec<(&Discipline, String)> = if let Some(profile) = profile {
        vec![(profile, side_label(profile, question))]
    } else {
        // These are the two supported rule conditions, not a guessed spec for
        // the character. Read each representative's passive from local data.
        profiles = alfe::profiles();
        [Passive::None, Passive::Alacrity]
            .into_iter()
            .filter_map(|passive| {
                let p = profiles
                    .iter()
                    .find(|p| p.role == Role::Damage && p.passive == passive)?;
                let label = match (passive, russian) {
                    (Passive::Alacrity, true) => "с бонусом дисциплины к скорости",
                    (Passive::Alacrity, false) => "with a discipline alacrity bonus",
                    (_, true) => "без бонуса дисциплины к скорости",
                    (_, false) => "without a discipline alacrity bonus",
                };
                Some((p, label.into()))
            })
            .collect()
    };
    let mut lines = Vec::new();
    for (profile, label) in candidates {
        let mut request = BuildRequest::for_discipline(&profile.name);
        request.gcd = Some(gcd);
        if profile.supports_lightning_alacrity() {
            request.lightning_alacrity = Some(constraints.lightning_alacrity.unwrap_or(alfe::LightningAlacrity::Unbuffed));
            let buffs = swtor_core::Buffs { guild_alacrity: guild == GuildBonus::Alacrity, ..Default::default() };
            if let Some(windows) = super::reply_text::lightning_windows(&request, &buffs, russian) {
                lines.push(format!("{label} — {}", windows.trim_end_matches('.')));
                continue;
            }
        }
        let rating = request.alacrity_target(profile, guild).ok()?;
        lines.push(if russian {
            format!("{label}: {rating} рейтинга скорости")
        } else {
            format!("{label}: {rating} alacrity rating")
        });
    }
    let guild = guild_label(guild, russian);
    let state = if constraints.guild.is_none() {
        if russian {
            " (текущий гильдейский бонус персонажа)"
        } else {
            " (character's current guild setting)"
        }
    } else {
        ""
    };
    Some(if russian {
        format!(
            "По правилам калькулятора для ГКД {seconds} с, {guild}{state}: {}.",
            lines.join(". ")
        )
    } else {
        format!(
            "Calculator rules for a {seconds}s GCD, {guild}{state}: {}.",
            lines.join(". ")
        )
    })
}

fn accuracy_fact(
    catalog: &Catalog,
    question: &str,
    character: &Character,
    profile: Option<&Discipline>,
    russian: bool,
) -> String {
    let stats = character.stats(catalog);
    let profiles = alfe::profiles();
    let profile = profile
        .or_else(|| profiles.iter().find(|p| p.role == Role::Damage))
        .expect("bundled damage profiles");
    let label = side_label(profile, question);
    if profile.role != Role::Damage {
        return if russian {
            format!("Профиль {label} ({}) задает {} рейтинга точности. Текущая точность персонажа: {} ({:.2}%).", role_label(profile.role, true), profile.stats_requirement.accuracy, stats.buffed_accuracy, stats.accuracy_white_percent)
        } else {
            format!("The {label} {} profile sets an accuracy rating requirement of {}. Current character accuracy: {} ({:.2}%).", role_label(profile.role, false), profile.stats_requirement.accuracy, stats.buffed_accuracy, stats.accuracy_white_percent)
        };
    }
    let request = BuildRequest::for_discipline(&profile.name);
    let AccuracyGoal::Rating(rating) = request.accuracy_target_with_buffs(profile, &character.buffs) else {
        unreachable!()
    };
    let mut percent_request = request.clone();
    percent_request.accuracy_goal = Some(AccuracyGoal::Percent(0.0));
    let AccuracyGoal::Percent(percent) = percent_request.accuracy_target(profile) else {
        unreachable!()
    };
    let mut buffs = character.buffs.clone();
    buffs.discipline_accuracy = false;
    buffs.companion_accuracy = true;
    let with_companion = swtor_core::Stats::accuracy_rating_floor(percent, &buffs);
    buffs.companion_accuracy = false;
    let without_companion = swtor_core::Stats::accuracy_rating_floor(percent, &buffs);
    if russian {
        format!("Локальные правила полной DPS-сборки: цель {rating} рейтинга точности. Для {percent:.0}% общей точности нужно {with_companion} рейтинга с бонусом компаньона +1% или {without_companion} без него. Рейтинг включает экипировку, аугменты и стим; проценты зависят от включенных бонусов. Сейчас у персонажа {} ({:.2}%).", stats.buffed_accuracy, stats.accuracy_white_percent)
    } else {
        format!("Local full DPS build rules use {rating} accuracy rating. For {percent:.0}% total accuracy, use {with_companion} rating with the +1% companion bonus or {without_companion} without it. Rating includes gear, augments and stim; percentages depend on enabled buffs. Current character: {} ({:.2}%).", stats.buffed_accuracy, stats.accuracy_white_percent)
    }
}

fn stim_fact(
    catalog: &Catalog,
    character: &Character,
    query: &str,
    profile: Option<&Discipline>,
    russian: bool,
) -> String {
    let words = query
        .split(|c: char| !c.is_alphanumeric())
        .collect::<Vec<_>>();
    let named = |forms: &[&str]| words.iter().any(|word| forms.contains(word));
    let selected = if named(&[
        "blue",
        "fortitude",
        "синий",
        "синяя",
        "синее",
        "синие",
        "синего",
        "синему",
        "синим",
        "синем",
        "синюю",
        "синей",
        "синих",
        "синими",
    ]) {
        Some(Stim::Fortitude)
    } else if named(&[
        "red",
        "versatile",
        "красный",
        "красная",
        "красное",
        "красные",
        "красного",
        "красному",
        "красным",
        "красном",
        "красную",
        "красной",
        "красных",
        "красными",
    ]) {
        Some(Stim::Versatile)
    } else if named(&[
        "yellow",
        "proficient",
        "желтый",
        "желтая",
        "желтое",
        "желтые",
        "желтого",
        "желтому",
        "желтым",
        "желтом",
        "желтую",
        "желтой",
        "желтых",
        "желтыми",
    ]) {
        Some(Stim::Proficient)
    } else {
        None
    };
    let stims = super::bonuses::facts(&character.buffs, true);
    let mut lines = Vec::new();
    for (index, stim) in [Stim::Proficient, Stim::Versatile, Stim::Fortitude]
        .into_iter()
        .enumerate()
    {
        if selected.is_some_and(|selected| selected != stim) {
            continue;
        }
        let fact = &stims[index];
        let mut effects = Vec::new();
        for (attribute, value) in fact["value"].as_object().into_iter().flatten() {
            let label = match (attribute.as_str(), russian) {
                ("accuracy", true) => "рейтинга точности",
                ("critical", true) => "рейтинга крита",
                ("mastery", true) => "мастерства",
                ("power", true) => "мощности",
                ("endurance", true) => "выносливости",
                ("defense", true) => "рейтинга защиты",
                _ => attribute.as_str(),
            };
            effects.push(format!("+{value} {label}"));
        }
        let name = fact["name"].as_str().unwrap_or_default();
        let color = match (fact["color"].as_str().unwrap_or_default(), russian) {
            ("blue", true) => "синий",
            ("red", true) => "красный",
            ("yellow", true) => "желтый",
            (color, _) => color,
        };
        lines.push(format!("{name} ({color}): {}.", effects.join(", ")));
        if selected.is_some() {
            let mut baseline = character.clone();
            baseline.buffs.stim_accuracy = false;
            baseline.buffs.stim_mastery = false;
            baseline.buffs.stim_endurance = false;
            let before = baseline.stats(catalog);
            alfe::set_stim(&mut baseline, stim);
            let after = baseline.stats(catalog);
            lines.push(match (stim, russian) {
                (Stim::None, true) => "Без стима характеристики не меняются.".into(),
                (Stim::None, false) => "Without a stim, stats are unchanged.".into(),
                (Stim::Fortitude, true) => format!("В текущем снаряжении относительно варианта без стима: здоровье +{}, защита +{:.2} процентного пункта. Так калькулятор отражает защитный эффект синего стима.", after.health - before.health, after.defense_percent - before.defense_percent),
                (Stim::Fortitude, false) => format!("With current gear versus no stim: health +{}, defense +{:.2} percentage points. This is the blue stim's defensive effect in the calculator.", after.health - before.health, after.defense_percent - before.defense_percent),
                (Stim::Versatile, true) => format!("Относительно варианта без стима: бонусный урон ближнего/дальнего боя +{}, бонусное лечение +{} по формулам текущего персонажа.", after.bonus_damage_white - before.bonus_damage_white, after.bonus_healing - before.bonus_healing),
                (Stim::Versatile, false) => format!("Versus no stim: melee/ranged bonus damage +{}, bonus healing +{} using the current character's formulas.", after.bonus_damage_white - before.bonus_damage_white, after.bonus_healing - before.bonus_healing),
                (Stim::Proficient, true) => format!("Относительно варианта без стима: точность +{:.2} процентного пункта, шанс крита +{:.2} процентного пункта.", after.accuracy_white_percent - before.accuracy_white_percent, after.critical_chance_percent - before.critical_chance_percent),
                (Stim::Proficient, false) => format!("Versus no stim: accuracy +{:.2} percentage points, critical chance +{:.2} percentage points.", after.accuracy_white_percent - before.accuracy_white_percent, after.critical_chance_percent - before.critical_chance_percent),
            });
        }
    }
    let candidates = alfe::search_disciplines(query);
    let role = profile.map(|p| p.role).or_else(|| {
        let role = candidates.first()?.role;
        candidates.iter().all(|p| p.role == role).then_some(role)
    });
    if let Some(role) = role {
        let goal = profile
            .map(|p| BuildRequest::for_discipline(&p.name).accuracy_target_with_buffs(p, &character.buffs))
            .unwrap_or(AccuracyGoal::Rating(
                candidates
                    .first()
                    .map_or(0, |p| match BuildRequest::for_discipline(&p.name).accuracy_target_with_buffs(p, &character.buffs) { AccuracyGoal::Rating(n) => n, _ => 0 }),
            ));
        if let Ok(stim) = alfe::choose_stim(role, character, catalog, goal, None) {
            let name = match stim {
                Stim::None => {
                    if russian { "нет" } else { "none" }
                }
                Stim::Fortitude => "Fortitude",
                Stim::Versatile => "Versatile",
                Stim::Proficient => "Proficient",
            };
            lines.push(if russian {
                format!(
                    "Для роли {} локальный выбор стима на текущем снаряжении — {name}.",
                    role_label(role, true)
                )
            } else {
                format!(
                    "For the {} role, the calculator selects {name} with current gear.",
                    role_label(role, false)
                )
            });
            if role == Role::Damage {
                lines.push(
                    if russian {
                        "Выбор учитывает цель точности."
                    } else {
                        "The choice accounts for the accuracy goal."
                    }
                    .into(),
                );
            }
        }
    }
    lines.push(
        if russian {
            "Источник: локальный каталог бонусов и формулы статов. Одновременно активен один стим."
        } else {
            "Source: local buff catalog and stat formulas. Only one stim is active at a time."
        }
        .into(),
    );
    lines.join("\n")
}

fn passive_fact(profile: &Discipline, russian: bool) -> String {
    let label = match profile.passive {
        Passive::Alacrity => Some(super::summary_buff_label("discipline_alacrity", russian)),
        Passive::Accuracy => Some(super::summary_buff_label("discipline_accuracy", russian)),
        Passive::None => None,
    };
    label.map(|label| if profile.passive == Passive::Accuracy {
        format!("{label}. {}", if russian { "Пассивный бонус действует и без экипировки." } else { "The passive bonus applies even without equipment." })
    } else { label.to_owned() }).unwrap_or_else(|| {
        if russian {
            "В профиле нет бонуса дисциплины к точности или скорости.".into()
        } else {
            "The profile has no discipline accuracy or alacrity bonus.".into()
        }
    })
}

fn bonus_fact(profile: Option<&Discipline>, russian: bool) -> String {
    let mut text = if russian {
        format!(
            "Локальные бонусы: {}. {}. Калькулятор разрешает один гильдейский бонус одновременно.",
            super::summary_buff_label("guild_alacrity", true),
            super::summary_buff_label("guild_critical", true)
        )
    } else {
        format!(
            "Local buffs: {}. {}. The calculator allows one guild bonus at a time.",
            super::summary_buff_label("guild_alacrity", false),
            super::summary_buff_label("guild_critical", false)
        )
    };
    if let Some(profile) = profile {
        text.push(' ');
        text.push_str(&passive_fact(profile, russian));
    }
    text
}

fn item_fact(catalog: &Catalog, character: &Character, query: &str, russian: bool) -> Option<String> {
    if !contains(
        query,
        &[
            "stats",
            "статы",
            "статами",
            "характерист",
            "price",
            "цен",
            "стоим",
            "compare",
            "сравни",
            "what is",
            "что такое",
            "расскажи о",
            "tell me about",
        ],
    ) {
        return None;
    }
    let matches = super::catalog_names::full_names_for_character(query, catalog, character);
    let mut indexes = matches
        .into_iter()
        .flat_map(|m| m.items)
        .collect::<Vec<_>>();
    indexes.sort_unstable();
    indexes.dedup();
    indexes.retain(|i| catalog.items[*i].category != "augment");
    if indexes.is_empty() {
        return None;
    }
    let rating = super::ratings::parse(query).ok().and_then(|r| r.gear);
    if let Some(rating) = rating {
        indexes.retain(|i| catalog.items[*i].rating == rating);
    }
    if indexes.is_empty() {
        return None;
    }
    let mut lines = vec![if russian {
        "Данные локального каталога (цена в калькуляторе):"
    } else {
        "Local catalog data (calculator price):"
    }
    .to_owned()];
    for index in indexes.iter().take(8) {
        let item = &catalog.items[*index];
        if item.is_archived() {
            lines.push(if russian { "Архивный предмет персонажа; покупка недоступна." } else { "Owned archived item; unavailable for purchase." }.into());
        }
        let stats = if item.statmodifiers.is_empty() {
            if russian {
                "базовые статы не указаны"
            } else {
                "no base stats listed"
            }
        } else {
            &item.statmodifiers
        };
        lines.push(if russian {
            format!(
                "{} — рейтинг {}, {}. Цена {}. {}. Сокеты: {}.",
                item.name,
                item.rating,
                item.category,
                item.price,
                stats,
                item.components.join(", ")
            )
        } else {
            format!(
                "{} — rating {}, {}. Price {}. {}. Sockets: {}.",
                item.name,
                item.rating,
                item.category,
                item.price,
                stats,
                item.components.join(", ")
            )
        });
    }
    if indexes.len() > 8 {
        lines.push(if russian {
            format!(
                "Найдено {} вариантов. Показаны первые 8. Уточните рейтинг.",
                indexes.len()
            )
        } else {
            format!(
                "{} variants found. Showing the first 8. Specify the item rating.",
                indexes.len()
            )
        });
    }
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ask(text: &str) -> Option<String> {
        answer(
            &Catalog::load(),
            &Character::default(),
            &[ChatMessage {
                role: "user".into(),
                content: text.into(),
            }],
            &[],
        )
    }

    #[test]
    fn alacrity_uses_requested_mirror_passive_and_guild() {
        let text = ask("How much alacrity for Gunnery with Zeal and GCD 1.3?").unwrap();
        assert!(text.contains("Gunnery"), "{text}");
        assert!(text.contains("2268"), "{text}");
        assert!(text.contains("Zeal"), "{text}");
        assert!(!text.contains("Arsenal"), "{text}");
        let text = ask("How much alacrity for Telekinetics with Zeal and GCD 1.3?").unwrap();
        assert!(
            text.contains("3409") && !text.contains("Lightning"),
            "{text}"
        );
    }

    #[test]
    fn lightning_theory_uses_both_windows_and_keeps_guild_separate() {
        let text = ask("How much alacrity for Telekinetics with Mental Alacrity, no guild bonus and GCD 1.3?").unwrap();
        for expected in ["3409", "3820", "1.1s", "Mental Alacrity"] {
            assert!(text.contains(expected), "{text}");
        }
        let text = ask("Сколько алакрити для Lightning с 5 стаками и Zeal на ГКД 1,3?").unwrap();
        assert!(text.contains("1588") && !text.contains("Polarity Shift"), "{text}");
    }

    #[test]
    fn explicit_no_guild_overrides_active_zeal() {
        let mut character = Character::default();
        character.buffs.guild_alacrity = true;
        let text = answer(
            &Catalog::load(),
            &character,
            &[ChatMessage {
                role: "user".into(),
                content: "Сколько скорости для Vigilance без гильдейского бонуса на ГКД 1,4?"
                    .into(),
            }],
            &[],
        )
        .unwrap();
        assert!(text.contains("2182"), "{text}");
        assert!(!text.contains("595"), "{text}");
    }

    #[test]
    fn accuracy_explains_the_calculator_target() {
        let text = ask("How much accuracy does Vengeance DPS need?").unwrap();
        assert!(text.contains("2862") && text.contains("3254"), "{text}");
        assert!(text.contains("110"), "{text}");
        assert!(text.contains("companion"), "{text}");
    }

    #[test]
    fn blue_stim_uses_real_effects_and_health_computation() {
        let text = ask("Почему синий стим полезен танку?").unwrap();
        assert!(text.contains("Fortitude"), "{text}");
        assert!(text.contains("264") && text.contains("109"), "{text}");
        assert!(text.contains("здоров"), "{text}");
    }

    #[test]
    fn class_slang_and_english_substrings_do_not_select_a_stim_color() {
        for question in [
            "какой стим подойдёт для сина в обмане?",
            "Which stim is required for a healer?",
        ] {
            let text = ask(question).unwrap();
            assert!(
                text.contains("Proficient")
                    && text.contains("Versatile")
                    && text.contains("Fortitude"),
                "{question}: {text}"
            );
        }
    }

    #[test]
    fn unrelated_reports_do_not_support_encounter_or_rotation_answers() {
        for question in [
            "How much boss DPS does Lightning do?",
            "Explain the Vengeance rotation with Zeal",
            "What is the best tank tactic for a boss with a blue stim?",
            "Explain the history of the Advanced Kyrprax Versatile Stim",
        ] {
            let result = answer(
                &Catalog::load(),
                &Character::default(),
                &[ChatMessage {
                    role: "user".into(),
                    content: question.into(),
                }],
                &[ToolReport {
                    tool: "read_character".into(),
                    arguments: json!({}),
                    result: json!({"ok":true}),
                }],
            );
            assert!(result.is_none(), "{question}: {result:?}");
        }
    }

    #[test]
    fn actual_stats_are_calculated_from_character() {
        let text = ask("Show my current stats").unwrap();
        let expected = Character::default().stats(&Catalog::load());
        assert!(
            text.contains(&format!("{:.2}%", expected.accuracy_white_percent)),
            "{text}"
        );
    }

    #[test]
    fn named_non_augment_item_uses_its_catalog_stats_and_price() {
        let catalog = Catalog::load();
        let item = catalog
            .items
            .iter()
            .find(|i| i.category == "implant" && !i.statmodifiers.is_empty())
            .unwrap();
        let text = answer(
            &catalog,
            &Character::default(),
            &[ChatMessage {
                role: "user".into(),
                content: format!("What stats and price does {} have?", item.name),
            }],
            &[],
        )
        .unwrap();
        assert!(text.contains(&item.statmodifiers), "{text}");
        assert!(text.contains(&item.price.to_string()), "{text}");
    }

    #[test]
    fn role_only_stim_advice_uses_role_rules() {
        let tank = ask("Посоветуй стим для танка").unwrap();
        assert!(
            tank.contains("выбор") && tank.contains("Fortitude"),
            "{tank}"
        );
        let heal = ask("Recommend a stim for a healer").unwrap();
        assert!(heal.contains("selects Versatile"), "{heal}");
    }

    #[test]
    fn choosing_a_discipline_asks_for_class_and_role_from_local_profiles() {
        for (question, required) in [
            ("Как мне выбрать дисциплину?", "класс"),
            ("How do I choose a discipline?", "class"),
        ] {
            let text = ask(question).unwrap();
            assert!(text.contains(required) && text.contains("DPS"), "{text}");
        }
    }
}
