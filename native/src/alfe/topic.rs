//! Offline scope gate. It classifies requests, never grants mutation permission.
use super::ChatMessage;
use swtor_core::Catalog;

#[derive(Debug)]
pub(super) enum Decision {
    Continue,
    Answer(String),
    Clarify { question: String, options: Vec<String> },
    Partial { prompt: String, note: String },
}

pub(super) fn recovered_augment_question(russian: bool) -> &'static str {
    if russian {
        "Уточни аугмент: каким новым аугментом заменить текущий для сравнения? Укажи полное название и слот."
    } else {
        "Specify the augment: which new augment should replace the current one for comparison? Give its full name and equipment slot."
    }
}

#[cfg(test)]
pub(super) fn assess(catalog: &Catalog, conversation: &[ChatMessage]) -> Decision {
    assess_with_advice(catalog, conversation, false)
}

pub(super) fn assess_with_advice(catalog: &Catalog, conversation: &[ChatMessage], advice: bool) -> Decision {
    let Some(latest) = conversation.iter().rev().find(|m| m.role == "user") else {
        return Decision::Answer(scope_note(false).into());
    };
    let text = super::game_tools::normalize_request(&latest.content);
    let simple = text.trim_end_matches(['.', '!', '?']).trim();
    // These are a real transport diagnostic and must still reach the provider.
    if matches!(
        simple,
        "тест связи" | "проверка связи" | "тест" | "connection test" | "ping" | "test"
    ) {
        return Decision::Continue;
    }
    // The title of an explicit save is data, not a second request or a topic.
    // Preserve the save parser's own errors and pending-name behavior as well.
    match super::save::current_build(&latest.content) {
        Ok(Some(_)) | Err(_) => return Decision::Continue,
        Ok(None) => {}
    }
    let russian = super::language::russian(conversation);
    // Shared RPG vocabulary does not make another game's build calculable.
    // Apply this before splitting: "In WoW, build a crit set" must retain its
    // foreign-game constraint rather than become a standalone equip request.
    if foreign_game(&text) {
        return Decision::Answer(scope_note(russian).into());
    }
    if help_request(&text) {
        return Decision::Answer(if russian {
            "Укажи класс или дисциплину и задачу: подобрать экипировку, посмотреть билд или сравнить характеристики. Например: «Покажи билд Arsenal без аугментов» или «Какая точность будет после замены шлема?». Расчёты выполняются по данным калькулятора."
        } else {
            "Name a class or discipline and a task: choose gear, preview a build, or compare stats. For example: “Preview an Arsenal build without augments” or “What accuracy will I have after changing my helmet?” Calculations use the calculator's data."
        }.into());
    }
    if capability_request(&latest.content) {
        return Decision::Answer(if russian {
            "Могу собрать билд под твою дисциплину в SWTOR, подобрать аугменты и стим. Могу также сравнить предметы и предложить замены для уже надетой экипировки. Скажи, какие слоты оставить, и я покажу стоимость и изменение характеристик. По твоей просьбе куплю и надену предметы, вставлю модули или сохраню текущий билд в библиотеку.\n\nДля прогноза боевого DPS нужна симуляция боя. Здесь я рассчитываю характеристики персонажа. Попробуй написать «Собери билд на сорка хила без аугментов»."
        } else {
            "I can put together a SWTOR build for your discipline and choose augments and a stim. I can also compare items and suggest upgrades for your current gear. Tell me which slots to keep and I’ll show the cost and stat changes. In the calculator I can buy and equip items, install mods, or save your current build to the library when you ask.\n\nPredicting combat DPS requires a combat simulation. Here I calculate your character’s stats. Try “Build a Sorcerer healer without augments.”"
        }.into());
    }
    if matches!(simple, "hello" | "hi" | "привет" | "здравствуйте") {
        return Decision::Answer(if russian {
            "Помогу подобрать и сравнить экипировку, собрать или посмотреть билд и рассчитать характеристики по данным калькулятора SWTOR."
        } else {
            "I can help choose and compare gear, build or preview a loadout, and calculate stats from the SWTOR calculator's data."
        }.into());
    }
    let outside = outside(&text);
    let unmodeled = unmodeled(&text);
    if outside || unmodeled {
        let note = if unmodeled {
            limit_note(&text, russian)
        } else {
            scope_note(russian).into()
        };
        match supported_part(catalog, &latest.content) {
            Ok(Some(prompt)) => return Decision::Partial { prompt, note },
            Err(()) => {
                return Decision::Answer(format!(
                    "{} {note}",
                    if russian {
                        "Укажи запрос по экипировке отдельно, сохранив все ограничения: безопасно отделить его от этого вопроса не удалось."
                    } else {
                        "Please state the gear request separately with all its restrictions: I could not safely separate it from this question."
                    }
                ))
            }
            Ok(None) => {}
        }
        return Decision::Answer(note);
    }
    if advice || supported(catalog, &text) || context_reply(catalog, conversation, &text) {
        return Decision::Continue;
    }
    if super::stim_preview::recognizes(conversation) {
        return Decision::Continue;
    }
    if let Some(question) = recover_gear_followup(catalog, conversation, &text, russian) {
        return Decision::Clarify { question, options: Vec::new() };
    }
    // Unknown subjects fail closed: mentioning SWTOR or a class alone never
    // authorizes a general question about that game or character.
    Decision::Answer(scope_note(russian).into())
}

/// Catalog questions are read-only. A PvP order must not fall through to the PvE builder.
pub(super) fn augment_catalog_topic(catalog: &Catalog, messages: &[ChatMessage], pending_build: bool) -> Option<String> {
    let prompt = &messages.last()?.content;
    let text = prompt.to_lowercase().replace('ё', "е");
    let tokens = words(&text);
    let pvp = tokens.iter().enumerate().any(|(i, word)| {
        (matches!(*word, "pvp" | "пвп" | "expertise" | "combative") || word.starts_with("экспертиз"))
            && !tokens[..i].last().is_some_and(|w| matches!(*w, "без" | "не" | "without" | "not" | "no"))
    });
    let order = any(&tokens, &["build", "rebuild", "assemble", "собери", "соберите", "собрать", "пересобери", "пересобрать"], &[]);
    let inspection = any(&tokens, &["stats", "equipped", "характеристики", "compare"], &["сравн"])
        || (any(&tokens, &["show", "покажи"], &[]) && any(&tokens, &["my", "мой", "моего", "current"], &["текущ"]));
    let asks_for_list = any(&tokens, &["what", "which", "list", "show", "какие", "каковы", "покажи", "список", "перечисли"], &[]);
    let mentions_augments = any(&tokens, &["aug", "augs"], &["augment", "ауг"]);
    let asks_for_tiers = any(&tokens, &["tiers", "grades", "ratings", "available", "доступны", "есть"], &["рейтинг", "грейд"]);
    let personal = any(&tokens, &["my", "equipped", "installed", "bag", "inventory", "меня", "мои", "надеты"], &["сумк", "инвентар", "установлен"]);
    let specific = tokens.iter().any(|w| w.chars().any(|c| c.is_ascii_digit()))
        || any(&tokens, &["better", "best", "why", "лучше", "лучший", "какой", "выбрать", "подойдут"], &["сравн", "замен", "посовет"]);
    let list = asks_for_list && mentions_augments && (asks_for_tiers || pvp) && !personal && !specific && !order;
    let pvp_request = pvp && !inspection && (order || (pending_build && !asks_for_list && mentions_augments));
    if !(list || pvp_request) || foreign_game(&text) || outside(&text) || unmodeled(&text)
        || !matches!(super::save::current_build(prompt), Ok(None)) {
        return None;
    }
    let russian = super::language::russian(messages);
    if list {
        return Some(super::ratings::catalog_overview(catalog, russian, pvp));
    }
    Some(if russian {
        "Альфе собирает PvE-билды. Для PvP выбери у торговца аугменты Combative с Expertise и установи их вручную."
    } else {
        "Alfe assembles PvE builds. For PvP, choose Combative augments with Expertise at the vendor and install them manually."
    }.into())
}

/// Recover a bounded reference to the immediately preceding gear exchange.
/// This asks for missing input; it never replays an earlier action request.
fn recover_gear_followup(
    catalog: &Catalog,
    conversation: &[ChatMessage],
    text: &str,
    russian: bool,
) -> Option<String> {
    let tokens = words(text);
    if tokens.len() > 16 || text.len() > 250 {
        return None;
    }
    let (_, history) = conversation.split_last()?;
    let previous = history.last().filter(|m| m.role == "assistant")?;
    let request = history[..history.len() - 1].iter().rev().find(|m| m.role == "user")?;
    let request = super::game_tools::normalize_request(&request.content);
    let answer = super::game_tools::normalize_request(&previous.content);
    // Both sides must still be about gear. A refusal after an unrelated turn
    // must not revive the older build, even if it mentions the calculator.
    if foreign_game(&request) || outside(&request) || unmodeled(&request)
        || !supported(catalog, &request) || !gear(&words(&answer))
        || answer.contains("помочь не смогу") || answer.contains("can't help")
    {
        return None;
    }
    let reference = any(&tokens, &["it", "them", "those", "that", "these", "их", "его", "ее", "ними", "ним", "это", "эти", "этим"], &[]);
    let replacement = any(&tokens, &["replace", "swap", "change", "заменить", "поменять", "замени", "поменяй"], &[]);
    let bounded_question = ["а что с ними", "а что с ним", "what about them", "what about those", "could it be better", "can it be better", "а можно лучше", "можно лучше", "what would change", "а что изменится"]
        .iter().any(|value| words(value) == tokens);
    if !(reference && replacement || bounded_question) {
        return None;
    }
    let augments = any(&words(&request), &["augment", "augments"], &["ауг"])
        || any(&words(&answer), &["augment", "augments"], &["ауг"]);
    Some(if replacement && augments {
        recovered_augment_question(russian)
    } else if replacement {
        if russian {
            "Какую замену нужно сравнить? Укажи новый предмет и слот текущего предмета."
        } else {
            "Which replacement should I compare? Name the new item and the current equipment slot."
        }
    } else if russian {
        "Какую характеристику текущей экипировки нужно проверить?"
    } else {
        "Which stat of your current gear should I check?"
    }.into())
}

fn scope_note(russian: bool) -> &'static str {
    if russian {
        "Я помогаю с экипировкой, билдами и характеристиками в SWTOR по данным калькулятора. С этим вопросом помочь не смогу."
    } else {
        "I can help with SWTOR gear, builds and stats using the calculator's data. I can't help with that question."
    }
}

fn limit_note(text: &str, russian: bool) -> String {
    let tokens = words(text);
    let mut notes = Vec::new();
    if any(&tokens, &["patch", "patches"], &["патч"]) {
        notes.push(if russian {
            "В калькуляторе нет проверенных данных об изменениях этого патча. Могу помочь с экипировкой и характеристиками из его каталога."
        } else {
            "The calculator has no verified data about those patch changes. I can help with gear and stats from its catalog."
        });
    }
    if any(&tokens, &["rotation", "rotations", "opener"], &["ротац"])
        || ["ability priority", "приоритет способностей"]
            .iter()
            .any(|p| phrase(text, p))
    {
        notes.push(if russian {
            "Калькулятор не моделирует ротации и порядок применения способностей. Могу помочь с экипировкой и характеристиками для дисциплины."
        } else {
            "The calculator does not model rotations or ability priorities. I can help with gear and stats for the discipline."
        });
    }
    if boss_request(text) {
        notes.push(if russian {
            "В калькуляторе нет тактик и прохождения боссов. Могу рассчитать характеристики при конкретной замене экипировки."
        } else {
            "The calculator has no boss tactics or walkthroughs. I can calculate stats for a specific gear change."
        });
    }
    if notes.is_empty()
        || any(
            &tokens,
            &["dps", "hps", "damage", "healing", "parse", "parsing"],
            &["дпс", "хпс", "дамаг", "урон", "исцелен"],
        )
    {
        notes.push(if russian {
            "По одним характеристикам экипировки нельзя точно определить боевой DPS/HPS: калькулятор не моделирует бой и ротации. Могу рассчитать изменения характеристик."
        } else {
            "Gear stats alone cannot determine exact combat DPS/HPS: the calculator does not simulate combat or rotations. I can calculate stat changes."
        });
    }
    notes.join(" ")
}

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect()
}

fn any(tokens: &[&str], exact: &[&str], stems: &[&str]) -> bool {
    tokens
        .iter()
        .any(|word| exact.contains(word) || stems.iter().any(|stem| word.starts_with(stem)))
}

fn phrase(text: &str, value: &str) -> bool {
    let tokens = words(text);
    let expected = words(value);
    !expected.is_empty() && tokens.windows(expected.len()).any(|part| part == expected)
}

/// Topic families, matched at token boundaries rather than arbitrary fragments.
/// The positive gear evidence below also keeps unknown non-gear topics closed.
fn outside(text: &str) -> bool {
    let tokens = words(text);
    let companion_lore = any(&tokens, &["companion", "companions"], &["спутник"])
        && !any(
            &tokens,
            &["buff", "buffs", "bonus", "bonuses"],
            &["баф", "бонус"],
        )
        && !concrete_stats(&tokens);
    any(
        &tokens,
        &[
            "lore",
            "story",
            "stories",
            "quest",
            "quests",
            "questline",
            "romance",
            "capital",
            "weather",
            "recipe",
            "recipes",
            "poem",
            "poetry",
            "joke",
            "jokes",
            "cook",
            "cooks",
            "cooking",
            "cooked",
            "car",
            "cars",
            "vehicle",
            "vehicles",
            "truck",
            "trucks",
            "motorcycle",
            "automobile",
            "pc",
            "computer",
            "computers",
            "laptop",
            "desktop",
            "hardware",
            "лор",
            "лора",
            "лоре",
            "python",
            "javascript",
            "website",
            "politics",
            "election",
            "president",
            "quantum",
            "cats",
            "dogs",
            "movie",
            "movies",
            "lyrics",
            "homework",
        ],
        &[
            "сюжет",
            "квест",
            "лором",
            "истори",
            "романс",
            "столиц",
            "погод",
            "приготов",
            "свар",
            "автомобил",
            "машин",
            "компьют",
            "ноутбук",
            "процессор",
            "рецепт",
            "борщ",
            "стих",
            "шутк",
            "анекдот",
            "программ",
            "политик",
            "квантов",
        ],
    ) || companion_lore
        || [
            "who is",
            "who was",
            "кто такой",
            "кто такая",
            "что нибудь интересное",
            "how do i play",
            "how to play",
            "как играть",
            "напиши гайд",
            "write a guide",
        ]
        .iter()
        .any(|p| phrase(text, p))
            && !concrete_stats(&tokens)
}

/// A model clarification may contain a short contextual label such as "Raid".
/// Reject explicit topic changes without requiring the option itself to repeat
/// the player's gear vocabulary.
pub(super) fn unrelated_suggestion(text: &str) -> bool {
    let normalized = super::game_tools::normalize_request(text);
    foreign_game(&normalized) || outside(&normalized) || unmodeled(&normalized)
}

fn foreign_game(text: &str) -> bool {
    // Representative explicit domain markers, plus generic cross-game wording.
    // Unknown non-gear prompts still fail the positive gear gate independently.
    any(
        &words(text),
        &[
            "wow",
            "warcraft",
            "diablo",
            "ffxiv",
            "genshin",
            "minecraft",
            "fortnite",
            "dota",
            "overwatch",
            "gw2",
            "eso",
            "вов",
            "варкрафт",
            "диабло",
            "геншин",
            "майнкрафт",
            "дота",
        ],
        &[],
    ) || [
        "world of warcraft",
        "final fantasy",
        "elden ring",
        "path of exile",
        "lost ark",
        "guild wars",
        "elder scrolls online",
        "destiny 2",
        "another game",
        "other game",
        "другой игре",
        "другой игры",
        "другую игру",
        "в другой ммо",
    ]
    .iter()
    .any(|value| phrase(text, value))
}

fn unmodeled(text: &str) -> bool {
    let tokens = words(text);
    if any(
        &tokens,
        &[
            "rotation",
            "rotations",
            "opener",
            "parse",
            "parsing",
            "tactics",
            "tactic",
            "patch",
            "patches",
        ],
        &["ротац", "тактик", "патч"],
    ) {
        return true;
    }
    if boss_request(text)
        || ["ability priority", "приоритет способностей"]
            .iter()
            .any(|p| phrase(text, p))
    {
        return true;
    }
    let output = any(
        &tokens,
        &["dps", "hps", "damage", "healing"],
        &["дпс", "хпс", "дамаг", "урон", "исцелен"],
    );
    let combat_units = any(&tokens, &["dps", "hps"], &["дпс", "хпс"]);
    let requested_output = tokens.iter().enumerate().any(|(index, unit)| {
        if !matches!(*unit, "dps" | "hps" | "дпс" | "хпс") {
            return false;
        }
        let role_label = tokens.get(index + 1).is_some_and(|next| {
            [
                "build",
                "gear",
                "character",
                "augments",
                "implants",
                "билд",
                "билда",
                "экипировка",
            ]
            .contains(next)
        }) || index
            .checked_sub(1)
            .is_some_and(|previous| matches!(tokens[previous], "for" | "для"));
        !role_label
            && tokens[..index].iter().rev().take(6).any(|word| {
                [
                    "tell",
                    "say",
                    "calculate",
                    "estimate",
                    "show",
                    "скажи",
                    "рассчитай",
                    "посчитай",
                    "оцени",
                ]
                .contains(word)
            })
    });
    let modeled_component = [
        "bonus damage",
        "bonus healing",
        "healing buff",
        "damage buff",
        "бонусный урон",
        "бонусного урона",
        "бонус к урону",
        "бонус к исцелению",
    ]
    .iter()
    .any(|p| phrase(text, p));
    if !combat_units && modeled_component {
        return false;
    }
    // A role label in a gear order is not a request for combat simulation.
    let numerical_output = requested_output
        || output
            && (any(
                &tokens,
                &[
                    "exact",
                    "gain",
                    "increase",
                    "improve",
                    "deal",
                    "produce",
                    "output",
                    "точный",
                    "точного",
                    "точное",
                    "точные",
                ],
                &["выраст", "увелич", "подним", "прирост", "нанос"],
            ) || [
                "how much dps",
                "how much hps",
                "what dps",
                "what hps",
                "what is my dps",
                "what is my hps",
                "сколько dps",
                "сколько hps",
                "сколько дпс",
                "сколько хпс",
                "какой дпс",
                "какой hps",
                "какой урон",
            ]
            .iter()
            .any(|p| phrase(text, p)));
    let role = [
        "dps build",
        "dps gear",
        "dps character",
        "for dps",
        "hps build",
        "дпс билд",
        "для дпс",
        "dps билда",
        "dps билд",
    ]
    .iter()
    .any(|p| phrase(text, p))
        || (any(
            &tokens,
            &[
                "build",
                "assemble",
                "собери",
                "собрать",
                "собирай",
                "создай",
            ],
            &[],
        ) && !text.contains('?')
            && !any(
                &tokens,
                &["what", "how", "will", "would", "сколько", "какой", "какая"],
                &[],
            ));
    numerical_output || (output && !role && tokens.len() > 2)
}

fn boss_request(text: &str) -> bool {
    let tokens = words(text);
    any(&tokens, &["tactic", "tactics"], &["тактик"])
        || [
            "how to defeat",
            "how do i defeat",
            "how to kill",
            "как убить",
            "как победить",
            "как пройти босса",
        ]
        .iter()
        .any(|p| phrase(text, p))
        || (any(&tokens, &["boss", "bosses", "encounter"], &["босс"])
            && any(
                &tokens,
                &["mechanics", "guide", "walkthrough"],
                &["механик", "гайд", "прохожд"],
            )
            && !concrete_stats(&tokens))
}

fn concrete_stats(tokens: &[&str]) -> bool {
    any(
        tokens,
        &[
            "accuracy",
            "alacrity",
            "critical",
            "crit",
            "mastery",
            "endurance",
            "power",
            "shield",
            "absorb",
            "absorption",
            "defense",
            "defence",
            "gcd",
            "hp",
            "stat",
            "stats",
            "statistics",
            "стат",
            "статы",
            "статов",
            "статам",
            "статами",
            "статах",
        ],
        &[
            "точност",
            "меткост",
            "алакр",
            "скорост",
            "крит",
            "мастерств",
            "вынослив",
            "мощност",
            "щит",
            "поглощ",
            "защит",
            "характерист",
            "гкд",
        ],
    )
}

fn gear(tokens: &[&str]) -> bool {
    any(
        tokens,
        &[
            "gear",
            "equipment",
            "loadout",
            "augment",
            "augments",
            "implant",
            "implants",
            "weapon",
            "weapons",
            "helmet",
            "head",
            "mask",
            "chest",
            "belt",
            "boots",
            "gloves",
            "legs",
            "bracers",
            "wrist",
            "earpiece",
            "relic",
            "relics",
            "crystal",
            "crystals",
            "armor",
            "armour",
            "armoring",
            "hilt",
            "barrel",
            "enhancement",
            "mod",
            "mods",
            "stim",
            "stims",
            "buff",
            "buffs",
            "inventory",
            "bag",
            "item",
            "items",
            "rating",
            "ratings",
            "guild",
            "zeal",
            "fortune",
        ],
        &[
            "билд",
            "сборк",
            "экип",
            "снаряж",
            "шмот",
            "ауг",
            "имплант",
            "оруж",
            "шлем",
            "маск",
            "нагруд",
            "пояс",
            "ботин",
            "сапог",
            "перчат",
            "понож",
            "наруч",
            "релик",
            "серьг",
            "кристалл",
            "брон",
            "модиф",
            "рукоят",
            "ствол",
            "улучшен",
            "стим",
            "баф",
            "инвентар",
            "сумк",
            "предмет",
            "рейтинг",
            "гильд",
        ],
    )
}

fn supported(catalog: &Catalog, text: &str) -> bool {
    let tokens = words(text);
    if [
        "how to use the calculator",
        "how do i use the calculator",
        "как пользоваться калькулятором",
        "как использовать калькулятор",
    ]
    .iter()
    .any(|p| phrase(text, p))
    {
        return true;
    }
    if super::refit_intent::request_subject(text) || concrete_stats(&tokens)
        || gear(&tokens)
        || super::glossary::answer(text).is_some()
        || ["bonus damage", "bonus healing"]
            .iter()
            .any(|p| phrase(text, p))
    {
        return true;
    }
    if let Some(position) = tokens
        .iter()
        .position(|word| matches!(*word, "build" | "builds"))
    {
        let open_request = tokens[position + 1..].iter().all(|word| {
            [
                "a",
                "an",
                "the",
                "my",
                "current",
                "character",
                "from",
                "scratch",
                "for",
                "me",
                "please",
                "now",
                "it",
                "one",
                "should",
                "i",
                "use",
            ]
            .contains(word)
        });
        if open_request || !swtor_core::alfe::search_disciplines(text).is_empty() {
            return true;
        }
    }
    if let Some(subject) = ["расскажи о ", "расскажи об ", "tell me about ", "describe "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
    {
        let subject = words(subject);
        if !subject.is_empty()
            && swtor_core::alfe::search_disciplines(&subject.join(" "))
                .iter()
                .any(|profile| subject.iter().all(|word| profile.recognizes_word(word)))
        {
            return true;
        }
    }
    let action = any(
        &tokens,
        &[
            "build",
            "assemble",
            "buy",
            "purchase",
            "equip",
            "unequip",
            "install",
            "extract",
            "remove",
            "preview",
            "simulate",
            "recommend",
            "save",
            "set",
            "enable",
            "disable",
            "activate",
            "apply",
            "собери",
            "собрать",
            "собирай",
            "создай",
            "купи",
            "купить",
            "надень",
            "одень",
            "сними",
            "установи",
            "вставь",
            "извлеки",
            "покажи",
            "посоветуй",
            "сохрани",
            "включи",
            "выключи",
        ],
        &["сохран", "экипир"],
    );
    let domain = !swtor_core::alfe::search_disciplines(text).is_empty()
        || any(
            &tokens,
            &["empire", "imperial", "republic", "republican"],
            &["импер", "республик"],
        )
        || !super::catalog_names::full_names(text, catalog).is_empty();
    action && domain
}

fn context_reply(catalog: &Catalog, conversation: &[ChatMessage], text: &str) -> bool {
    let Some((latest, history)) = conversation.split_last() else {
        return false;
    };
    if latest.role != "user" || text.len() > 250 || words(text).len() > 16 {
        return false;
    }
    let Some(previous) = history.last().filter(|m| m.role == "assistant") else {
        return false;
    };
    let tokens = words(text);
    let suggestion = previous.content.to_lowercase();
    if any(
        &tokens,
        &[
            "buy",
            "purchase",
            "equip",
            "install",
            "купи",
            "надень",
            "установи",
        ],
        &[],
    ) && any(
        &tokens,
        &[
            "those", "that", "them", "it", "эти", "этих", "его", "их", "этот",
        ],
        &[],
    ) && (phrase(&suggestion, "catalog item") || any(&words(&suggestion), &[], &["каталог"]))
        && words(&suggestion)
            .iter()
            .any(|word| word.chars().all(|c| c.is_ascii_digit()))
    {
        // A deictic gear order is in scope. Item identity and authorization are
        // still independently checked by the existing order validator.
        return true;
    }
    // Require a real player gear request in bounded history, not an assistant's
    // unsolicited mention of a build. Classification never supplies permission.
    if !history.iter().rev().take(12).any(|m| {
        m.role == "user" && supported(catalog, &super::game_tools::normalize_request(&m.content))
    }) {
        return false;
    }
    if super::clarification::offered_reply(&previous.content, text) {
        return true;
    }
    if super::game_tools::pending_build_nudge(conversation, false).is_some() {
        return true;
    }
    if text.contains('?') {
        return false;
    }
    let question = previous.content.to_lowercase();
    let pending = super::refit_intent::own_question(&previous.content)
        || super::game_tools::is_clarification(&previous.content)
        || super::game_tools::pending_build_text(history).is_some()
        || question.ends_with("use this build?")
        || question.ends_with("собрать так?")
        || ((question.starts_with("уточни ")
            || question.starts_with("уточните ")
            || question.starts_with("specify "))
            && gear(&words(&question)));
    let tokens = words(text);
    if tokens.len() == 1 && tokens[0].chars().all(|c| c.is_ascii_digit()) {
        return pending || question.contains("[calculator results]") || gear(&words(&question));
    }
    if !pending {
        return false;
    }
    if super::game_tools::declines_request(text) {
        return true;
    }
    if [
        "yes",
        "yes please",
        "yep",
        "ok",
        "okay",
        "proceed",
        "go ahead",
        "use defaults",
        "no preferences",
        "да",
        "ага",
        "ок",
        "окей",
        "давай",
        "подходит",
        "согласен",
        "согласна",
        "хорошо",
        "да собирай",
        "да собери",
        "да давай",
        "по умолчанию",
        "без пожеланий",
        "собирай",
        "собери",
        "i already said",
        "i already specified",
        "i already told you",
        "я уже написал",
        "я же написал",
        "я уже указал",
    ]
    .iter()
    .any(|reply| phrase(text, reply) && words(reply).len() == tokens.len())
    {
        return true;
    }
    // Only an actual option or a recognized discipline can be a short selection.
    phrase(&question, text)
        || swtor_core::alfe::search_disciplines(text)
            .iter()
            .any(|p| tokens.iter().all(|word| p.recognizes_word(word)))
}

fn help_request(text: &str) -> bool {
    [
        "how to use the calculator",
        "how do i use the calculator",
        "how do i use this calculator",
        "как пользоваться калькулятором",
        "как пользоваться этим калькулятором",
        "как использовать калькулятор",
    ]
    .iter()
    .any(|p| phrase(text, p))
}

fn capability_request(input: &str) -> bool {
    // Match the whole question. A concrete subject in “can you help with X?”
    // belongs to the ordinary topic and action handlers.
    let text = input.to_lowercase().replace('ё', "е");
    let terms = words(&text)
        .into_iter()
        .filter_map(|word| match word {
            "а"
            | "ты"
            | "вы"
            | "мне"
            | "ли"
            | "вообще"
            | "еще"
            | "именно"
            | "пожалуйста"
            | "скажи"
            | "подскажи"
            | "расскажи"
            | "привет"
            | "здравствуйте"
            | "тут"
            | "здесь"
            | "alfe"
            | "alfeai"
            | "альфе"
            | "алфе"
            | "hey"
            | "hi"
            | "hello"
            | "please"
            | "else"
            | "exactly"
            | "here" => None,
            "сможешь" | "можете" | "сможете" | "может" | "умеешь" | "умеете" | "умеет" => {
                Some("можешь")
            }
            "помогаешь" | "помогаете" | "поможешь" | "поможете" | "помогать" => {
                Some("помочь")
            }
            "функции" | "функциях" | "инструменты" | "возможностях" => {
                Some("возможности")
            }
            "полезна" | "полезны" => Some("полезен"),
            "could" => Some("can"),
            "features" | "functions" | "abilities" => Some("capabilities"),
            _ => Some(word),
        })
        .collect::<Vec<_>>();
    let terms = [
        &["в", "этом", "калькуляторе"][..],
        &["в", "калькуляторе"],
        &["в", "swtor"],
        &["по", "swtor"],
        &["in", "this", "calculator"],
        &["in", "the", "calculator"],
        &["in", "swtor"],
        &["for", "swtor"],
    ]
    .into_iter()
    .find_map(|suffix| terms.strip_suffix(suffix))
    .unwrap_or(&terms);
    let terms = terms
        .strip_suffix(&["for", "me"])
        .or_else(|| terms.strip_suffix(&["для", "меня"]))
        .unwrap_or(terms);
    let terms = terms.strip_prefix(&["tell", "me"]).unwrap_or(terms);
    match terms {
        ["чем" | "как", rest @ ..]
        | ["с" | "в", "чем", rest @ ..]
        | ["с", "какими", "задачами" | "вопросами", rest @ ..] => {
            matches!(
                rest,
                ["помочь" | "полезен" | "занимаешься"]
                    | ["можешь", "помочь"]
                    | ["можешь", "быть", "полезен"]
            )
        }
        ["что", "можешь", rest @ ..] => {
            matches!(
                rest,
                [] | ["делать" | "сделать" | "предложить"]
                    | ["этот", "помощник" | "бот" | "агент"]
                    | ["эта", "модель"]
            )
        }
        ["какие", "у", "тебя" | "вас", "возможности"]
        | ["какие", "твои" | "ваши", "возможности"]
        | ["о", "своих" | "твоих" | "ваших", "возможности"]
        | ["на", "какие", "вопросы", "можешь", "ответить"]
        | ["на", "что", "способен" | "способна" | "способны"]
        | ["что", "я", "могу", "у", "тебя" | "вас", "спросить"]
        | ["что", "можно", "у", "тебя" | "вас", "спросить"]
        | ["можешь", "помочь"]
        | ["помоги"]
        | ["помощь"]
        | ["help"] => true,
        ["what", "can", "you", "do" | "offer"]
        | ["what", "can", "do"]
        | ["what", "you", "can", "do"]
        | ["what", "do", "you", "do"]
        | ["what", "tools" | "capabilities", "do", "you", "have"]
        | ["what", "are", "you", "capable", "of"]
        | ["what", "are", "your", "capabilities"]
        | ["about", "your", "capabilities"]
        | ["what", "can", "i", "ask", "you"]
        | ["what", "questions", "can", "you", "answer"]
        | ["what", "kind" | "kinds", "of", "questions", "can", "i", "ask", "you"] => true,
        ["how", "can", "you", "help", rest @ ..] | ["can", "you", "help", rest @ ..] => {
            matches!(rest, [] | ["me"])
        }
        ["what", "can", "you", "help", rest @ ..] => matches!(rest, ["with"] | ["me", "with"]),
        _ => false,
    }
}

/// Split only at a boundary whose other side contains an unsupported request.
/// Thus a comparison's two item names and a build's constraints stay together.
fn supported_part(catalog: &Catalog, original: &str) -> Result<Option<String>, ()> {
    let lower = original.to_lowercase();
    let mut candidates = Vec::new();
    // Coordinated quantities can share the object after the unsupported term:
    // "stats and DPS of X" -> "stats of X". Remove only this small syntactic
    // unit, never an arbitrary substring that might contain a gear constraint.
    for coordination in [
        " and dps",
        " and hps",
        " и dps",
        " и hps",
        " и дпс",
        " и хпс",
    ] {
        for (start, _) in lower.match_indices(coordination) {
            let end = start + coordination.len();
            if !original.is_char_boundary(start) || !original.is_char_boundary(end) {
                continue;
            }
            let suffix = &lower[end..];
            let next = words(suffix).first().copied().unwrap_or_default();
            if !matches!(
                next,
                "of" | "does" | "do" | "from" | "даст" | "дает" | "даёт" | "дают" | "у"
            ) {
                continue;
            }
            let candidate = format!("{}{}", &original[..start], &original[end..]);
            let text = super::game_tools::normalize_request(&candidate);
            if !outside(&text)
                && !unmodeled(&text)
                && supported(catalog, &text)
                && readable_part(&text)
            {
                candidates.push(candidate);
            }
        }
    }
    for separator in [
        " and ",
        " и ",
        ";",
        "?",
        "!",
        "\n",
        ". ",
        ", ",
        " in patch ",
        " for patch ",
        " в патче ",
        " на патче ",
    ] {
        for (start, _) in lower.match_indices(separator) {
            let end = start + separator.len();
            // Case conversion in unusual Unicode text can change byte offsets.
            if !original.is_char_boundary(start) || !original.is_char_boundary(end) {
                continue;
            }
            for candidate in [&original[..start], &original[end..]] {
                let candidate = candidate.trim_matches(|c: char| {
                    c.is_whitespace() || matches!(c, ',' | ';' | '.' | '!' | '?')
                });
                let text = super::game_tools::normalize_request(candidate);
                if !candidate.is_empty()
                    && !outside(&text)
                    && !unmodeled(&text)
                    && supported(catalog, &text)
                    && readable_part(&text)
                {
                    candidates.push(candidate.to_owned());
                }
            }
        }
    }
    // Choose the longest complete request: this preserves paired item names,
    // scope restrictions and a question's read-only wording without rewriting.
    let had_candidates = !candidates.is_empty();
    let narrowed = candidates
        .into_iter()
        .filter(|candidate| preserves_restrictions(original, candidate))
        .max_by_key(String::len);
    if had_candidates && narrowed.is_none() {
        Err(())
    } else {
        Ok(narrowed)
    }
}

fn preserves_restrictions(original: &str, candidate: &str) -> bool {
    let original = super::game_tools::normalize_request(original);
    let candidate = super::game_tools::normalize_request(candidate);
    let scope = |text: &str| {
        super::game_tools::Scope::from_conversation(&[ChatMessage {
            role: "user".into(),
            content: text.into(),
        }])
    };
    let original_scope = scope(&original);
    let candidate_scope = scope(&candidate);
    if (original_scope.no_augments && !candidate_scope.no_augments)
        || (original_scope.weapon_only && !candidate_scope.weapon_only)
        || (super::game_tools::preview_only(&original)
            && !super::game_tools::preview_only(&candidate))
    {
        return false;
    }
    let original_tokens = words(&original);
    let candidate_tokens = words(&candidate);
    // A combat question at the end of an explicit build order must not turn
    // that order into advice. Protect the leading question's read-only intent
    // separately rather than inheriting Scope's broad "how much" detection.
    let question_start = |tokens: &[&str]| {
        matches!(
            tokens.first(),
            Some(
                &"what"
                    | &"which"
                    | &"why"
                    | &"how"
                    | &"if"
                    | &"сколько"
                    | &"что"
                    | &"какой"
                    | &"какая"
                    | &"какие"
                    | &"почему"
                    | &"как"
                    | &"если"
            )
        )
    };
    if question_start(&original_tokens) && !question_start(&candidate_tokens) {
        return false;
    }
    // Narrowing may remove an unsupported question, never a recorded qualifier.
    // Count repeated markers as well: keeping an earlier "without" does not
    // justify dropping a second restriction later in the same message.
    original_tokens
        .iter()
        .filter(|word| {
            word.chars().any(|c| c.is_ascii_digit())
                || [
                    "not",
                    "no",
                    "without",
                    "nothing",
                    "only",
                    "with",
                    "using",
                    "below",
                    "above",
                    "under",
                    "over",
                    "minimum",
                    "maximum",
                    "preview",
                    "simulate",
                    "recommend",
                    "don",
                    "без",
                    "не",
                    "ничего",
                    "только",
                    "с",
                    "со",
                    "используй",
                    "используя",
                    "минимум",
                    "максимум",
                    "посоветуй",
                    "покажи",
                    "посчитай",
                    "рассчитай",
                ]
                .contains(word)
        })
        .all(|required| {
            candidate_tokens
                .iter()
                .filter(|word| *word == required)
                .count()
                >= original_tokens
                    .iter()
                    .filter(|word| *word == required)
                    .count()
        })
}

fn readable_part(text: &str) -> bool {
    let tokens = words(text);
    // A dangling "what stats" is not independently meaningful when its item
    // occurs only in the discarded clause.
    let short_build = tokens.len() == 2
        && matches!(
            tokens[0],
            "build"
                | "assemble"
                | "preview"
                | "simulate"
                | "recommend"
                | "собери"
                | "собирай"
                | "создай"
        )
        && !swtor_core::alfe::search_disciplines(tokens[1]).is_empty();
    if tokens.len() < 3 && !short_build {
        return false;
    }
    !matches!(
        tokens.last(),
        Some(
            &"of" | &"for" | &"with" | &"without" | &"the" | &"и" | &"на" | &"для" | &"без" | &"у"
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(turns: &[(&str, &str)]) -> Vec<ChatMessage> {
        turns
            .iter()
            .map(|(role, content)| ChatMessage {
                role: (*role).into(),
                content: (*content).into(),
            })
            .collect()
    }

    fn decision(text: &str) -> Decision {
        assess(&Catalog::load(), &chat(&[("user", text)]))
    }

    #[test]
    fn topic_recovers_short_unknown_gear_followups_without_replaying_orders() {
        for (request, answer, followup) in [
            ("Покажи мои аугменты", "На экипировке установлены аугменты.", "а если их заменить?"),
            ("Show my augments", "Your gear has augments installed.", "what if I replace them?"),
            ("Сравни мои предметы", "Можно сравнить предметы на экипировке.", "а что с ними?"),
            ("Compare my gear", "We can compare your equipment.", "could it be better?"),
        ] {
            let history = chat(&[("user", request), ("assistant", answer), ("user", followup)]);
            let result = assess(&Catalog::load(), &history);
            assert!(matches!(result, Decision::Clarify { ref question, ref options } if question.matches('?').count() == 1 && options.is_empty()), "{followup}: {result:?}");
        }
    }

    #[test]
    fn topic_recovery_stays_local_and_rejects_explicit_subject_changes() {
        for followup in [
            "а если их заменить в WoW?",
            "what if I replace them in another game?",
            "а если их заменить в рецепте?",
            "What if I replace my car?",
            "What is the capital of France?",
            "Сколько минут в двух часах?",
            "explain thermodynamics",
            "what DPS would they give?",
        ] {
            let history = chat(&[("user", "Show my augments"), ("assistant", "Your augments are installed on your equipment."), ("user", followup)]);
            assert!(matches!(assess(&Catalog::load(), &history), Decision::Answer(_)), "{followup}");
        }
        for history in [
            chat(&[("user", "а если их заменить?")]),
            chat(&[("assistant", "Your gear has augments."), ("user", "what if I replace them?")]),
            chat(&[("user", "Show my augments"), ("assistant", "Your augments are installed."), ("user", "How do I cook buckwheat?"), ("assistant", scope_note(false)), ("user", "what if I replace them?")]),
        ] {
            assert!(matches!(assess(&Catalog::load(), &history), Decision::Answer(ref text) if text.contains("can't help") || text.contains("помочь не смогу")), "{history:?}");
        }
    }

    #[test]
    fn topic_rejects_non_gear_topics_in_both_languages() {
        for text in [
            "What is the capital of France?",
            "Напиши рецепт борща",
            "Write Python code",
            "Объясни квантовую физику",
            "Who is Darth Malgus?",
            "Расскажи сюжет SWTOR",
            "Where do I start the Jedi Knight story quest?",
            "Как пройти квест на Коррибане?",
            "Tell me a joke about accuracy",
            "SWTOR: write a poem",
            "Explain Mercenary lore",
            "How do I play Arsenal?",
            "Напиши гайд на мерка",
            "Do you like cats?",
            "Расскажи что-нибудь интересное",
            "Build a birdhouse",
            "Напиши статью о литературе",
            "Собери билд на мага в WoW без аугментов",
            "What crit gear should I buy in Diablo IV?",
            "In World of Warcraft, build me a crit set",
            "Give me accuracy gear for another game",
            "Собери билд в другой игре",
            "Какая скорость у моей машины?",
            "What is the speed of my car?",
            "How do I build a PC?",
            "Как собрать компьютер?",
        ] {
            assert!(matches!(decision(text), Decision::Answer(_)), "{text}");
        }
    }

    #[test]
    fn topic_keeps_gear_stats_builds_aliases_and_connection_tests() {
        for text in [
            "Собери сина танка без аугментов",
            "Собри венженс только оружие",
            "Build a DPS Guardian",
            "Recommend a build for Republic",
            "What is dot merc?",
            "Что такое ганс?",
            "Build Shield Tech from scratch",
            "Buy two Advanced Accuracy Augment 74",
            "Сними шлем",
            "What is my accuracy if I install an augment?",
            "Save this build as Raid",
            "Preview Arsenal without equipping",
            "Для босса какая точность после замены маски?",
            "What accuracy will I have against a boss after swapping my helmet?",
            "What is the stat priority for Vengeance?",
            "тест связи",
            "ping",
            "Какая точность нужна для DPS билда?",
            "Расскажи о Darkness",
            "What is my bonus damage?",
            "Disable companion healing buff",
            "Какой бонус к точности дает спутник?",
            "Собери билд на мерка в SWTOR без аугментов",
        ] {
            assert!(matches!(decision(text), Decision::Continue), "{text}");
        }
    }

    #[test]
    fn topic_separates_combat_outputs_from_role_qualifiers() {
        for text in [
            "What exact DPS will Arsenal do?",
            "Сколько HPS даст этот билд?",
            "Explain the Arsenal rotation",
            "Какая ротация у венженса?",
            "How do I defeat the boss?",
            "Тактика на Бронтеса",
            "What changed in patch 7.8?",
            "Will I do more DPS with an augment?",
            "Какой дамаг даст этот билд?",
        ] {
            let Decision::Answer(answer) = decision(text) else {
                panic!("{text}")
            };
            let lower = answer.to_lowercase();
            assert!(
                lower.contains("calculator") || lower.contains("калькулятор"),
                "{answer}"
            );
        }
        for text in [
            "Build DPS Arsenal",
            "Собери танка",
            "DPS gear for Vengeance",
        ] {
            assert!(matches!(decision(text), Decision::Continue), "{text}");
        }
    }

    #[test]
    fn topic_mixed_requests_preserve_complete_supported_question_and_constraints() {
        for (text, required) in [
            ("Compare the mastery of Advanced Versatile Augment 74 and Advanced Versatile Augment 77, and tell me their DPS gain", "Advanced Versatile Augment 77"),
            ("Сколько мастерства даст Advanced Versatile Augment 74 и насколько вырастет DPS?", "Advanced Versatile Augment 74"),
            ("Preview Arsenal with item rating 344 without augments and explain the rotation", "without augments"),
            ("What accuracy will I have after equipping Advanced Accuracy Augment 74 and how much DPS will it add?", "Advanced Accuracy Augment 74"),
            ("Show the stats and DPS of Advanced Versatile Augment 74", "Advanced Versatile Augment 74"),
            ("Сколько мастерства и DPS даст Advanced Versatile Augment 74?", "Advanced Versatile Augment 74"),
        ] {
            let Decision::Partial { prompt, note } = decision(text) else { panic!("{text}") };
            assert!(prompt.contains(required), "{prompt}");
            assert!(!prompt.to_lowercase().contains("rotation"), "{prompt}");
            assert!(!note.is_empty());
            assert!(matches!(decision(&prompt), Decision::Continue), "{prompt}");
            if text.starts_with("What accuracy") { assert!(prompt.starts_with("What accuracy"), "{prompt}"); }
        }
    }

    #[test]
    fn topic_pending_context_accepts_bounded_replies_and_rejects_new_questions() {
        for (question, reply) in [
            ("Which discipline should I use for the build, Vengeance/Vigilance or Rage/Focus?", "Vigilance"),
            ("How many copies of Advanced Accuracy Augment 74 should I buy?", "2"),
            ("Which items or bonuses should I use for the Arsenal build?", "по умолчанию"),
            ("Уточни аугмент: в каком предмете он установлен?", "в шлеме"),
            ("Уточни аугмент: сколько экземпляров сравнить?", "2"),
            ("Build assembled. [Calculator results] []", "344"),
            ("Which item?\n[Calculator results] [{\"tool\":\"clarify\",\"result\":{\"question\":\"Which item?\",\"options\":[\"The second one\",\"The first one\"]}}]", "The second one"),
        ] {
            let history = chat(&[("user", "Build Arsenal"), ("assistant", question), ("user", reply)]);
            assert!(matches!(assess(&Catalog::load(), &history), Decision::Continue), "{reply}");
        }
        for reply in [
            "What is the capital of France?",
            "Кто такой Дарт Малгус?",
            "What is Arsenal lore?",
        ] {
            let history = chat(&[
                ("user", "Build Arsenal"),
                (
                    "assistant",
                    "Which items or bonuses should I use for the Arsenal build?",
                ),
                ("user", reply),
            ]);
            assert!(
                matches!(assess(&Catalog::load(), &history), Decision::Answer(_)),
                "{reply}"
            );
        }
        assert!(matches!(decision("2"), Decision::Answer(_)));
        let suggested = chat(&[
            ("assistant", "I suggest catalog item 0."),
            ("user", "Buy two of those"),
        ]);
        assert!(matches!(
            assess(&Catalog::load(), &suggested),
            Decision::Continue
        ));
    }

    #[test]
    fn requests_for_help_with_a_specific_task_keep_their_subject() {
        for (text, russian) in [
            ("Можешь помочь мне с квестом?", true),
            ("Чем ты можешь помочь с приготовлением ужина?", true),
            ("What can you do about the weather?", false),
            ("Can you help me with my homework?", false),
        ] {
            assert!(
                matches!(decision(text), Decision::Answer(reply) if reply == scope_note(russian)),
                "{text}"
            );
        }
        for text in [
            "Можешь помочь сравнить аугменты?",
            "Can you help me with my accuracy rating?",
            "Can you build Vengeance without augments?",
            "Сохрани текущий билд под именем «Что ты умеешь?»",
        ] {
            assert!(matches!(decision(text), Decision::Continue), "{text}");
        }
    }

    #[test]
    fn topic_titles_are_data_and_help_is_in_scope() {
        for text in [
            "Сохрани текущий билд под именем Гречка",
            "Save this build as \"DPS gain and Python poems\"",
        ] {
            assert!(matches!(decision(text), Decision::Continue), "{text}");
        }
        for text in [
            "Что умеешь?",
            "What can you do?",
            "Как пользоваться калькулятором?",
            "How do I use the calculator?",
        ] {
            let Decision::Answer(answer) = decision(text) else {
                panic!("{text}")
            };
            assert!(
                !answer.contains("can't help") && !answer.contains("помочь не смогу"),
                "{answer}"
            );
        }
        let Decision::Answer(help) = decision("Как пользоваться этим калькулятором?")
        else {
            panic!()
        };
        assert!(!help.contains("помочь не смогу"), "{help}");
        assert!(unrelated_suggestion("Tell me the SWTOR story"));
        assert!(unrelated_suggestion("Рецепт гречки"));
        assert!(unrelated_suggestion("Как сварить гречку?"));
        assert!(unrelated_suggestion("How do I cook buckwheat?"));
        assert!(unrelated_suggestion("What are you cooking?"));
        assert!(unrelated_suggestion("Как приготовить обед?"));
        assert!(!unrelated_suggestion("Raid"));
        assert!(!unrelated_suggestion("Build DPS Arsenal"));
        assert!(!unrelated_suggestion("Disable companion healing buff"));
        assert!(!unrelated_suggestion(
            "Какой бонус к точности дает спутник?"
        ));
    }

    #[test]
    fn topic_limitations_address_only_the_requested_missing_model() {
        let Decision::Answer(combat) = decision("What exact DPS will Arsenal do?") else {
            panic!()
        };
        assert!(combat.contains("stats alone") && combat.contains("does not simulate combat"));
        assert!(!combat.contains("patch") && !combat.contains("boss"));
        let Decision::Answer(patch) = decision("What changed in patch 7.8?") else {
            panic!()
        };
        assert!(patch.contains("patch") && !patch.contains("DPS") && !patch.contains("rotation"));
        let Decision::Answer(boss) = decision("How do I defeat the boss?") else {
            panic!()
        };
        assert!(boss.contains("boss") && !boss.contains("patch") && !boss.contains("DPS"));
    }

    #[test]
    fn topic_narrowing_cannot_discard_gear_or_mutation_restrictions() {
        for text in [
            "Build Vengeance and tell me its DPS, but do not equip anything",
            "Собери билд на венгу и скажи DPS, но ничего не меняй",
            "Build Vengeance and tell me its DPS without augments",
            "Собери билд на венгу и скажи DPS без аугментов",
        ] {
            let Decision::Answer(answer) = decision(text) else {
                panic!("discarded restriction: {text}")
            };
            let lower = answer.to_lowercase();
            assert!(lower.contains("dps"), "{answer}");
            assert!(
                lower.contains("restriction") || lower.contains("ограничен"),
                "{answer}"
            );
        }
        for (text, required) in [
            (
                "Build Vengeance without augments and tell me its DPS",
                "without augments",
            ),
            (
                "Preview Vengeance without augments and tell me its DPS",
                "Preview",
            ),
            (
                "Build Vengeance with Zeal and GCD 1.4 and how much DPS will it do?",
                "GCD 1.4",
            ),
            (
                "Собери билд на венгу без аугментов и скажи DPS",
                "без аугментов",
            ),
            (
                "Собери билд на венгу, но ничего не меняй; и скажи DPS",
                "ничего не меняй",
            ),
        ] {
            let Decision::Partial { prompt, .. } = decision(text) else {
                panic!("intact restriction: {text}")
            };
            assert!(prompt.contains(required), "{prompt}");
        }
    }
}
