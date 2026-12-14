//! Catalog-grounded augment facts; this path never changes the real character.
use swtor_core::{Catalog, Character, RawStats, Stats};

fn has(text: &str, forms: &[&str]) -> bool {
    forms.iter().any(|form| text.contains(form))
}

fn clarification(russian: bool, detail: &str) -> super::TurnResult {
    super::TurnResult::answer(format!(
        "{} {detail}",
        if russian {
            "Уточни аугмент:"
        } else {
            "Specify the augment:"
        }
    ))
}

fn is_clarification(text: &str) -> bool {
    text.starts_with("Уточни аугмент:") || text.starts_with("Specify the augment:")
}

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect()
}

fn quantity(text: &str) -> Result<Option<usize>, ()> {
    if text.char_indices().any(|(index, ch)| {
        matches!(ch, '-' | '−')
            && text[index + ch.len_utf8()..]
                .trim_start()
                .starts_with(|c: char| c.is_ascii_digit())
    }) {
        return Err(());
    }
    let tokens = words(text);
    let mut found = None;
    for (index, word) in tokens.iter().enumerate() {
        // A numbered implant/relic identifies its slot rather than quantity.
        if index > 0
            && has(
                tokens[index - 1],
                &["implant", "relic", "имплант", "реликв"],
            )
        {
            continue;
        }
        let value = match *word {
            "one" | "один" | "одного" | "одну" => Some(1),
            "two" | "два" | "две" | "двух" => Some(2),
            "three" | "три" | "трех" => Some(3),
            "four" | "четыре" => Some(4),
            "five" | "пять" => Some(5),
            "six" | "шесть" => Some(6),
            "seven" | "семь" => Some(7),
            "eight" | "восемь" => Some(8),
            "nine" | "девять" => Some(9),
            "ten" | "десять" => Some(10),
            "eleven" | "одиннадцать" => Some(11),
            "twelve" | "двенадцать" => Some(12),
            "thirteen" | "тринадцать" => Some(13),
            "fourteen" | "четырнадцать" => Some(14),
            value if value.chars().all(|c| c.is_ascii_digit()) => {
                Some(value.parse::<usize>().map_err(|_| ())?)
            }
            _ => None,
        };
        if let Some(value) = value {
            if !(1..=14).contains(&value) || found.is_some() {
                return Err(());
            }
            found = Some(value);
        }
    }
    Ok(found)
}

// Socket names are deliberately narrower than free-form equipment advice.
fn slots(text: &str) -> Vec<usize> {
    let tokens = words(text);
    let mut result = Vec::new();
    for (aliases, indexes) in [
        (&["helmet", "head", "шлем"][..], &[0][..]),
        (&["wrist", "bracer", "наруч", "запяст"][..], &[1][..]),
        (&["chest", "нагруд"][..], &[2][..]),
        (&["glove", "перчат"][..], &[3][..]),
        (&["boot", "сапог", "ботин"][..], &[4][..]),
        (&["waist", "belt", "пояс"][..], &[5][..]),
        (&["legs", "pants", "понож", "штан"][..], &[6][..]),
        (&["mainhand", "основн"][..], &[7][..]),
        (&["offhand", "вспомог", "левой"][..], &[8][..]),
        (&["ear", "earpiece", "ухо", "ушн"][..], &[9][..]),
        (&["implant", "имплант"][..], &[10, 11][..]),
        (&["relic", "реликв"][..], &[12, 13][..]),
    ] {
        if tokens
            .iter()
            .any(|token| aliases.iter().any(|a| token.starts_with(a)))
        {
            if indexes.len() == 2 {
                if tokens
                    .iter()
                    .any(|w| matches!(*w, "first" | "первый" | "первая" | "первом" | "первого" | "первой" | "1"))
                {
                    result.push(indexes[0]);
                } else if tokens
                    .iter()
                    .any(|w| matches!(*w, "second" | "второй" | "вторая" | "втором" | "второго" | "2"))
                {
                    result.push(indexes[1]);
                } else {
                    result.extend_from_slice(indexes);
                }
            } else {
                result.extend_from_slice(indexes);
            }
        }
    }
    result.sort_unstable();
    result.dedup();
    result
}

fn fields(s: RawStats) -> [(&'static str, i64); 11] {
    [
        ("Mastery", s.mastery),
        ("Endurance", s.endurance),
        ("Power", s.power),
        ("ForceTech Power", s.ft_power),
        ("Accuracy Rating", s.accuracy),
        ("Alacrity Rating", s.alacrity),
        ("Critical Rating", s.critical),
        ("Shield Rating", s.shield),
        ("Absorption Rating", s.absorb),
        ("Defense Rating", s.defense),
        ("Expertise", s.expertise),
    ]
}

fn difference(new: RawStats, old: RawStats) -> RawStats {
    RawStats {
        mastery: new.mastery - old.mastery,
        endurance: new.endurance - old.endurance,
        power: new.power - old.power,
        ft_power: new.ft_power - old.ft_power,
        accuracy: new.accuracy - old.accuracy,
        alacrity: new.alacrity - old.alacrity,
        critical: new.critical - old.critical,
        shield: new.shield - old.shield,
        absorb: new.absorb - old.absorb,
        defense: new.defense - old.defense,
        expertise: new.expertise - old.expertise,
    }
}

fn stat_label(label: &'static str, russian: bool) -> &'static str {
    if !russian {
        return label;
    }
    match label {
        "Mastery" => "Мастерство",
        "Endurance" => "Выносливость",
        "Power" => "Мощность",
        "ForceTech Power" => "Мощность Силы/Техники",
        "Accuracy Rating" => "Рейтинг точности",
        "Alacrity Rating" => "Рейтинг скорости",
        "Critical Rating" => "Рейтинг критического удара",
        "Shield Rating" => "Рейтинг щита",
        "Absorption Rating" => "Рейтинг поглощения",
        "Defense Rating" => "Рейтинг защиты",
        "Accuracy" => "Точность",
        "Alacrity" => "Скорость",
        "Critical chance" => "Шанс критического удара",
        "Critical multiplier" => "Множитель критического удара",
        "Defense" => "Защита",
        "Shield" => "Щит",
        "Absorption" => "Поглощение",
        _ => label,
    }
}

fn raw_text(raw: RawStats, russian: bool) -> String {
    let rows = fields(raw)
        .into_iter()
        .filter(|(_, value)| *value != 0)
        .map(|(label, value)| format!("{}: {value:+}", stat_label(label, russian)))
        .collect::<Vec<_>>();
    if rows.is_empty() {
        "Δ 0".into()
    } else {
        rows.join(", ")
    }
}

// Answer a simple inspection from the currently equipped copies. Qualifiers such
// as "after swapping" or another item name need their own calculation.
fn equipped_stats(
    catalog: &Catalog, character: &Character, query: &str, russian: bool,
) -> Option<String> {
    let mut asks_for_stats = false;
    let mut asks_about_equipped = false;
    for word in words(query) {
        match word {
            "stats" | "attributes" | "статы" | "характеристики" => asks_for_stats = true,
            "my" | "equipped" | "моего" | "моей" | "моих" | "моем" | "надетого"
            | "надетом" | "надетых" => asks_about_equipped = true,
            "what" | "show" | "me" | "the" | "are" | "does" | "do" | "have" | "on" | "of" | "in"
            | "какие" | "покажи" | "у" | "на" | "в" | "first" | "second" | "1" | "2"
            | "первый" | "первая" | "первого" | "первом" | "первой"
            | "второй" | "вторая" | "второго" | "втором" => {}
            _ if !slots(word).is_empty() => {}
            _ => return None,
        }
    }
    if !asks_for_stats || !asks_about_equipped {
        return None;
    }
    let selected = slots(query);
    if selected.is_empty() { return None; }
    let labels = super::summary_slot_labels(russian);
    let mut lines = Vec::new();
    for slot in selected {
        let label = labels[slot];
        let row = match character.equipment[slot] {
            Some(owned) => {
                let name = &catalog.items[owned.item].name;
                let raw = character.item_stats(catalog, owned);
                let stats = if raw == RawStats::default() {
                    if russian { "Характеристик нет." } else { "No item stats." }.to_owned()
                } else {
                    raw_text(raw, russian)
                };
                format!("{label} — {name}. {stats}")
            }
            None if russian => format!("{label} — слот пуст."),
            None => format!("{label} — empty slot."),
        };
        lines.push(row);
    }
    Some(lines.join("\n"))
}

fn buffed(s: Stats) -> RawStats {
    RawStats {
        mastery: s.buffed_mastery,
        endurance: s.buffed_endurance,
        power: s.buffed_power,
        accuracy: s.buffed_accuracy,
        critical: s.buffed_critical,
        defense: s.buffed_defense,
        ..s.raw
    }
}

fn calculated(before: Stats, after: Stats, russian: bool) -> String {
    let mut text = format!(
        "\n{} {}.",
        if russian {
            "Изменение с текущими бафами:"
        } else {
            "Change with current buffs:"
        },
        raw_text(difference(buffed(after), buffed(before)), russian)
    );
    let points = [
        (
            "Accuracy",
            before.accuracy_white_percent,
            after.accuracy_white_percent,
        ),
        ("Alacrity", before.alacrity_percent, after.alacrity_percent),
        (
            "Critical chance",
            before.critical_chance_percent,
            after.critical_chance_percent,
        ),
        (
            "Critical multiplier",
            before.critical_multiplier_percent,
            after.critical_multiplier_percent,
        ),
        ("Defense", before.defense_percent, after.defense_percent),
        ("Shield", before.shield_percent, after.shield_percent),
        ("Absorption", before.absorb_percent, after.absorb_percent),
    ]
    .into_iter()
    .filter(|(_, a, b)| (b - a).abs() > 0.000_000_1)
    .map(|(label, a, b)| {
        let label = stat_label(label, russian);
        format!(
            "{label}: {a:.4}% → {b:.4}% ({}: {:+.4})",
            if russian {
                "изменение в процентных пунктах"
            } else {
                "change in percentage points"
            },
            b - a
        )
    })
    .collect::<Vec<_>>();
    if !points.is_empty() {
        text.push_str(&format!("\n{}.", points.join(", ")));
    }
    let derived = [
        (
            if russian {
                "Здоровье"
            } else {
                "Health"
            },
            after.health - before.health,
        ),
        (
            if russian {
                "Бонус урона (оружие)"
            } else {
                "Bonus damage (weapon)"
            },
            after.bonus_damage_white - before.bonus_damage_white,
        ),
        (
            if russian {
                "Бонус урона (Force/Tech)"
            } else {
                "Bonus damage (Force/Tech)"
            },
            after.bonus_damage_yellow - before.bonus_damage_yellow,
        ),
        (
            if russian {
                "Бонус лечения"
            } else {
                "Bonus healing"
            },
            after.bonus_healing - before.bonus_healing,
        ),
    ]
    .into_iter()
    .filter(|(_, delta)| *delta != 0)
    .map(|(label, delta)| format!("{label}: {delta:+}"))
    .collect::<Vec<_>>();
    if !derived.is_empty() {
        text.push_str(&format!("\n{}.", derived.join(", ")));
    }
    text
}

pub(super) fn answer(
    catalog: &Catalog,
    character: &Character,
    conversation: &[super::ChatMessage],
) -> Option<super::TurnResult> {
    let latest = conversation.last().filter(|m| m.role == "user")?;
    let russian = super::language::russian(conversation);
    if let Some(text) = equipped_stats(catalog, character, &latest.content.to_lowercase().replace('ё', "е"), russian)
        .or_else(|| super::theory_facts::stacking_limit(catalog, character, conversation)) {
        return Some(super::TurnResult::answer(text));
    }
    let followup = conversation.len() >= 3
        && conversation[conversation.len() - 2].role == "assistant"
        && is_clarification(&conversation[conversation.len() - 2].content);
    let mut parts = vec![latest.content.as_str()];
    let mut recovered_replacement = false;
    if followup {
        let mut cursor = conversation.len() - 1;
        while cursor >= 2
            && conversation[cursor - 1].role == "assistant"
            && is_clarification(&conversation[cursor - 1].content)
            && conversation[cursor - 2].role == "user"
        {
            recovered_replacement |= [false, true].into_iter().any(|russian| {
                conversation[cursor - 1].content == super::topic::recovered_augment_question(russian)
            });
            cursor -= 2;
            parts.push(&conversation[cursor].content);
        }
    }
    parts.reverse();
    let mut text = parts.join(" ").to_lowercase().replace('ё', "е");
    // The scope gate asked for a destination and slot for a read-only
    // replacement comparison. Preserve that intent when the answer supplies
    // only those details. Normal action filtering below still applies.
    if recovered_replacement {
        text = format!("compare stats replacing current augment {text}");
    }
    let mut old_name_reply = false;
    if followup && parts.len() > 1 {
        let reply = latest.content.to_lowercase().replace('ё', "е");
        let reply_names = super::catalog_names::full_names(&reply, catalog);
        let mut prior = parts[..parts.len() - 1]
            .join(" ")
            .to_lowercase()
            .replace('ё', "е");
        let mut prior_names = super::catalog_names::full_names(&prior, catalog);
        if reply_names.len() == 1 && reply_names[0].items.len() == 1 {
            if has(&prior, &[" or ", " или "]) || prior_names.iter().any(|m| m.items.len() > 1) {
                prior_names.sort_by_key(|m| m.start);
                for m in prior_names.iter().rev() {
                    prior.replace_range(m.start..m.end, " ");
                }
                let context = words(&prior)
                    .into_iter()
                    .filter(|w| !matches!(*w, "or" | "или"))
                    .collect::<Vec<_>>()
                    .join(" ");
                text = format!("{context} {reply}");
            } else if prior_names.len() == 1
                && has(&prior, &["replac", "замен", "поменя"])
                && !has(&prior, &["instead", "вместо"])
            {
                // Our preceding question requested the missing old item, so
                // the newly supplied name is the source of the replacement.
                old_name_reply = true;
            }
        }
    }
    let tokens = words(&text);
    if tokens.iter().any(|w| {
        matches!(
            *w,
            "buy"
                | "purchase"
                | "купи"
                | "купите"
                | "закупи"
                | "установи"
                | "установите"
                | "экипируй"
                | "надень"
                | "поставь"
                | "вставь"
                | "собери"
                | "создай"
                | "assemble"
                | "build"
                | "simulate"
                | "симулируй"
        )
    }) || (tokens
        .iter()
        .any(|w| matches!(*w, "install" | "insert" | "equip"))
        && !tokens.iter().any(|w| matches!(*w, "if" | "если")))
        || text.trim_start().starts_with("build ")
        || text.trim_start().starts_with("install ")
        || text.trim_start().starts_with("equip ")
    {
        return None;
    }
    let mut matches = super::catalog_names::full_names(&text, catalog);
    matches.sort_by_key(|m| m.start);
    let augment_cue = has(&text, &["augment", "аугмент", "ауг ", "ауг?"]);
    let mut residual = text.clone();
    for m in matches.iter().rev() {
        residual.replace_range(m.start..m.end, " ");
    }
    let stat_cue = has(
        &residual,
        &[
            "stat",
            "стат",
            "характерист",
            "разниц",
            "сравн",
            "compare",
            "difference",
            "delta",
            "точност",
            "accuracy",
            "alacrity",
            "critical",
            "mastery",
            "endurance",
            "power",
            "крит",
            "мастерств",
            "вынослив",
            "мощност",
            "скорост",
            "защит",
            "щита",
            "поглощ",
        ],
    ) || (!has(&residual, &["dps", "hps", "дпс", "хпс"])
        && has(&residual, &["даст", "дадут", "измен", "give", "gain"]));
    if !stat_cue || (!augment_cue && matches.is_empty()) {
        return None;
    }
    if matches.iter().any(|m| {
        m.items
            .iter()
            .any(|i| catalog.items[*i].category != "augment")
    }) {
        return None;
    }
    if matches.is_empty()
        && has(&text, &["this", "that", "этот", "этого", "него", "этим"])
        && !followup
    {
        if let Some(previous) = conversation[..conversation.len() - 1].last().filter(|m| {
            matches!(m.role.as_str(), "user" | "assistant") && !is_clarification(&m.content)
        }) {
            let previous = previous.content.to_lowercase();
            let evidence = super::catalog_names::full_names(&previous, catalog);
            if evidence.len() == 1
                && evidence[0].items.len() == 1
                && catalog.items[evidence[0].items[0]].category == "augment"
                && super::catalog_names::numeric_conflicts(&text, catalog).is_empty()
            {
                // A history match provides identity only; its offsets belong to
                // the previous message, so do not treat them as current spans.
                let i = evidence[0].items[0];
                return answer(
                    catalog,
                    character,
                    &[super::ChatMessage {
                        role: "user".into(),
                        content: format!("{} {}", latest.content, catalog.items[i].name),
                    }],
                );
            }
        }
    }
    if matches.is_empty()
        || matches.len() > 2
        || matches.iter().any(|m| m.items.len() != 1)
        || has(&text, &[" or ", " или "])
    {
        return Some(clarification(
            russian,
            if russian {
                "напиши точное название из каталога. Для замены укажи старый и новый аугмент или слот экипировки."
            } else {
                "give its exact catalog name. For a replacement, name the old and new augments or the equipment slot."
            },
        ));
    }
    let count = match quantity(&residual) {
        Ok(Some(count)) => count,
        Ok(None) if !has(&residual, &["all ", "все ", "всех ", "всеми "]) => 1,
        _ => {
            return Some(clarification(
                russian,
                if russian {
                    "сколько аугментов учитывать? Укажи точное количество от 1 до 14. При замене также нужны старые аугменты или слоты."
                } else {
                    "how many augments should I count? Give a number from 1 to 14. Replacements also need old augment names or slots."
                },
            ))
        }
    };
    let selected_slots = slots(&residual);
    let replacing = has(
        &residual,
        &["replac", "instead", "замен", "вместо", "поменя"],
    );
    let comparing = old_name_reply
        || replacing
        || has(
            &residual,
            &["compar", "difference", "delta", "сравн", "разниц"],
        )
        || words(&residual)
            .iter()
            .any(|word| matches!(*word, "vs" | "versus"));
    if matches.len() == 2 && !comparing {
        // Naming two items does not establish a source and destination. Keep
        // their catalog facts independent rather than inventing a replacement.
        let rows = matches
            .iter()
            .map(|matched| {
                let item = &catalog.items[matched.items[0]];
                format!(
                    "{} ({} {}): {}.",
                    item.name,
                    if russian {
                        "рейтинг предмета"
                    } else {
                        "item rating"
                    },
                    item.rating,
                    raw_text(item.stats, russian)
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Some(super::TurnResult::answer(format!(
            "{}\n{rows}",
            if russian {
                "Характеристики каждого аугмента из каталога. Без бафов, по одному предмету:"
            } else {
                "Catalog raw stats per augment. One of each, before buffs:"
            }
        )));
    }
    let mut new = matches[0].items[0];
    let mut old = None;
    if matches.len() == 2 {
        // Comparison order is explicitly printed. "A instead of B" reverses
        // the normal "replace A with B" / "compare A to B" source order.
        if old_name_reply || has(&residual, &["instead", "вместо"]) {
            old = Some(matches[1].items[0]);
        } else {
            old = Some(new);
            new = matches[1].items[0];
        }
    }
    let mut actual_change = false;
    let mut empty_socket = false;
    if !selected_slots.is_empty() {
        if selected_slots.len() != 1 || count != 1 {
            return Some(clarification(
                russian,
                if russian {
                    "укажи один точный слот (для импланта/реликвии — первый или второй)."
                } else {
                    "give one exact equipment slot (first or second for implants/relics)."
                },
            ));
        }
        let slot = selected_slots[0];
        let Some(parent) = character.equipment[slot] else {
            return Some(clarification(
                russian,
                if russian {
                    "в этом слоте нет экипировки. Укажи занятый слот или сравни два названных аугмента."
                } else {
                    "that equipment slot is empty. Choose equipped gear or name two augments to compare."
                },
            ));
        };
        let parent_item = catalog.items.get(parent.item)?;
        let socket = parent_item.components.iter().position(|c| c == "augment");
        let Some(socket) = socket else {
            return Some(clarification(
                russian,
                if russian {
                    "у предмета в этом слоте нет гнезда аугмента. Выбери другой слот."
                } else {
                    "the item in that slot has no augment socket. Choose another slot."
                },
            ));
        };
        let equipped_old = character
            .modifications
            .get(&parent.id)
            .and_then(|sockets| sockets.get(socket))
            .and_then(|o| o.as_ref())
            .map(|o| o.item);
        if old.is_some() && old != equipped_old {
            return Some(clarification(
                russian,
                if russian {
                    "названный старый аугмент не установлен в этом слоте. Уточни слот или старый аугмент."
                } else {
                    "the named old augment is not installed in that slot. Clarify the slot or old augment."
                },
            ));
        }
        old = equipped_old;
        empty_socket = old.is_none();
        actual_change = true;
    } else if replacing && old.is_none() {
        return Some(clarification(
            russian,
            if russian {
                "укажи слот экипировки или точное название старого аугмента, чтобы посчитать чистую разницу."
            } else {
                "give the equipment slot or exact old augment name to calculate the net stat difference."
            },
        ));
    }
    let entry = &catalog.items[new];
    let per_item = difference(
        entry.stats,
        old.and_then(|i| catalog.items.get(i))
            .map(|i| i.stats)
            .unwrap_or_default(),
    );
    let mut raw = RawStats::default();
    for _ in 0..count {
        raw += per_item;
    }
    let mut text = if let Some(old) = old {
        format!(
            "{} → {}. {} {count}. {} {}.",
            catalog.items[old].name,
            entry.name,
            if russian {
                "Замен:"
            } else {
                "Replacements:"
            },
            if russian {
                "Чистая разница без бафов:"
            } else {
                "Net raw difference:"
            },
            raw_text(raw, russian)
        )
    } else {
        format!(
            "{} ({} {}). {} {count}. {} {}.",
            entry.name,
            if russian {
                "рейтинг предмета"
            } else {
                "item rating"
            },
            entry.rating,
            if russian {
                "Аугментов:"
            } else {
                "Augments:"
            },
            if russian {
                "Без бафов:"
            } else {
                "Catalog raw stats:"
            },
            raw_text(raw, russian)
        )
    };
    if actual_change || old.is_none() {
        if !actual_change {
            text.push_str(&format!(
                "\n{} {count}. {}",
                if russian {
                    "Условный расчет, дополнительных аугментов в пустые гнезда экипировки:"
                } else {
                    "Conditional calculation, additional augments in empty equipment sockets:"
                },
                if russian {
                    "При замене это не чистый прирост. Для нее укажи слот или старый аугмент."
                } else {
                    "For a replacement, give the slot or old augment to calculate the net gain."
                }
            ));
        } else if empty_socket {
            text.push_str(if russian {
                "\nВ указанном слоте пустое гнездо аугмента. Расчет показывает добавление."
            } else {
                "\nThe selected augment socket is empty. This calculates an addition."
            });
        }
        let before = character.stats(catalog);
        let mut preview = character.clone();
        preview.base += raw;
        text.push_str(&calculated(before, preview.stats(catalog), russian));
    }
    Some(super::TurnResult::answer(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use swtor_core::{Item, OwnedItem, RawStats};

    #[test]
    fn item_facts_expertise_is_raw_and_included_in_deltas() {
        let raw: RawStats = serde_json::from_value(json!({
            "mastery":0,"endurance":0,"power":0,"ft_power":0,"accuracy":0,
            "alacrity":0,"critical":0,"shield":0,"absorb":0,"defense":0,"expertise":260
        })).unwrap();
        assert_eq!(raw_text(raw, false), "Expertise: +260");
        assert_eq!(raw_text(difference(raw, RawStats::default()), false), "Expertise: +260");
    }
    fn catalog() -> Catalog {
        let item = |name: &str, category: &str, stats: RawStats| {
            let mut item: Item = serde_json::from_value(json!({
                "name": name, "category": category, "rating": 300,
                "quality": "gold", "icon": "", "price": 1,
                "components": if category == "helmet" { vec!["augment"] } else { vec![] }
            }))
            .unwrap();
            item.stats = stats;
            item
        };
        Catalog {
            items: vec![
                item(
                    "Advanced Accuracy Augment 74",
                    "augment",
                    RawStats {
                        accuracy: 108,
                        endurance: 64,
                        power: 80,
                        ..RawStats::default()
                    },
                ),
                item(
                    "Advanced Critical Augment 74",
                    "augment",
                    RawStats {
                        critical: 108,
                        endurance: 64,
                        power: 80,
                        ..RawStats::default()
                    },
                ),
                item(
                    "Advanced Accuracy Augment 73",
                    "augment",
                    RawStats {
                        accuracy: 96,
                        endurance: 57,
                        power: 72,
                        ..RawStats::default()
                    },
                ),
                item("Test Helmet", "helmet", RawStats::default()),
            ],
        }
    }
    fn msg(role: &str, content: &str) -> super::super::ChatMessage {
        super::super::ChatMessage {
            role: role.into(),
            content: content.into(),
        }
    }
    fn ask(text: &str) -> super::super::TurnResult {
        answer(&catalog(), &Character::default(), &[msg("user", text)])
            .expect("grounded augment answer")
    }

    #[test]
    fn item_facts_catalog_ratings_are_not_percentages_or_net_character_gains() {
        let reply = ask("What stats does Advanced Accuracy Augment 74 give?");
        assert!(
            reply.text.contains("Accuracy Rating: +108"),
            "{}",
            reply.text
        );
        assert!(reply.text.contains("Endurance: +64"));
        assert!(reply.text.contains("Power: +80"));
        assert!(reply.text.contains("raw") && reply.text.contains("empty"));
        assert!(!reply.text.contains("108%"));
        assert!(reply.character.is_none() && reply.reports.is_empty());
    }

    #[test]
    fn item_facts_unknown_deictic_augment_requests_an_exact_name() {
        let reply = ask("Что даст этот аугмент по статам?");
        assert!(reply.text.contains("название"), "{}", reply.text);
        assert!(!reply.text.contains("+108"));
    }

    #[test]
    fn item_facts_follows_up_after_name_clarification() {
        let catalog = catalog();
        let character = Character::default();
        let question = msg("user", "Что даст этот аугмент по статам?");
        let clarification = answer(&catalog, &character, &[question.clone()]).unwrap();
        let reply = answer(
            &catalog,
            &character,
            &[
                question,
                msg("assistant", &clarification.text),
                msg("user", "Advanced Accuracy Augment 74"),
            ],
        )
        .unwrap();
        assert!(
            reply.text.contains("Рейтинг точности: +108"),
            "{}",
            reply.text
        );
    }

    #[test]
    fn item_facts_reuses_only_unambiguous_recent_item_evidence() {
        let catalog = catalog();
        let reply = answer(
            &catalog,
            &Character::default(),
            &[
                msg("assistant", "Advanced Accuracy Augment 74"),
                msg("user", "Что даст этот аугмент по статам?"),
            ],
        )
        .unwrap();
        assert!(reply.text.contains("Рейтинг точности: +108"));
        let ambiguous = answer(
            &catalog,
            &Character::default(),
            &[
                msg(
                    "assistant",
                    "Advanced Accuracy Augment 74 or Advanced Critical Augment 74",
                ),
                msg("user", "Что даст этот аугмент по статам?"),
            ],
        )
        .unwrap();
        assert!(ambiguous.text.contains("название"));
    }

    #[test]
    fn item_facts_named_replacement_reports_net_not_new_item_gross() {
        let reply = ask("What is the stat difference replacing Advanced Accuracy Augment 73 with Advanced Accuracy Augment 74?");
        assert!(
            reply.text.contains("Accuracy Rating: +12"),
            "{}",
            reply.text
        );
        assert!(reply.text.contains("Endurance: +7"));
        assert!(reply.text.contains("Power: +8"));
        assert!(!reply.text.contains("Accuracy Rating: +108"));
        let inverse = ask(
            "Что даст по статам Advanced Critical Augment 74 вместо Advanced Accuracy Augment 74?",
        );
        assert!(inverse.text.contains("Рейтинг точности: -108"));
        assert!(inverse.text.contains("Рейтинг критического удара: +108"));
    }

    #[test]
    fn item_facts_equipped_slot_replacement_uses_real_old_augment_and_preserves_state() {
        let catalog = catalog();
        let mut character = Character::default();
        let parent = OwnedItem { id: 1, item: 3 };
        character.equipment[0] = Some(parent);
        character
            .modifications
            .insert(1, vec![Some(OwnedItem { id: 2, item: 2 })]);
        let snapshot = character.clone();
        let reply = answer(&catalog, &character, &[
            msg("user", "What stats would replacing the augment in my helmet with Advanced Accuracy Augment 74 give?"),
        ]).unwrap();
        assert!(
            reply.text.contains("Accuracy Rating: +12"),
            "{}",
            reply.text
        );
        assert!(reply.text.contains("percentage points"));
        assert!(reply.text.contains("buff") && reply.text.contains("+8"));
        assert_eq!(character, snapshot);
        assert!(reply.character.is_none());
    }

    #[test]
    fn item_facts_ambiguous_replacement_asks_for_slot_and_handles_followup() {
        let catalog = catalog();
        let character = Character::default();
        let original = msg(
            "user",
            "What will replacing my augment with Advanced Accuracy Augment 74 give in stats?",
        );
        let clarification = answer(&catalog, &character, &[original.clone()]).unwrap();
        assert!(
            clarification.text.contains("slot"),
            "{}",
            clarification.text
        );
        let mut equipped = character.clone();
        equipped.equipment[0] = Some(OwnedItem { id: 1, item: 3 });
        equipped
            .modifications
            .insert(1, vec![Some(OwnedItem { id: 2, item: 2 })]);
        let reply = answer(
            &catalog,
            &equipped,
            &[
                original,
                msg("assistant", &clarification.text),
                msg("user", "helmet"),
            ],
        )
        .unwrap();
        assert!(
            reply.text.contains("Accuracy Rating: +12"),
            "{}",
            reply.text
        );
    }

    #[test]
    fn item_facts_does_not_intercept_actions_builds_current_stats_or_other_items() {
        for text in [
            "Buy Advanced Accuracy Augment 74",
            "Install Advanced Accuracy Augment 74 in helmet",
            "Купи Advanced Accuracy Augment 74",
            "Установи Advanced Accuracy Augment 74",
            "Build a DPS character with Advanced Accuracy Augment 74",
            "Show my current stats",
            "What stats does Test Helmet give?",
            "Simulate Advanced Accuracy Augment 74",
            "How much DPS does Advanced Accuracy Augment 74 give?",
        ] {
            assert!(
                answer(&catalog(), &Character::default(), &[msg("user", text)]).is_none(),
                "{text}"
            );
        }
    }

    #[test]
    fn item_facts_uses_canonical_spelling_matcher_and_never_guesses_numeric_suffixes() {
        let reply = ask("What stats does Advnaced Accurcy Augment 74 give?");
        assert!(reply.text.contains("Advanced Accuracy Augment 74"));
        let reply = ask("Что даст Advanced Accuracy Augment 75 по статам?");
        assert!(reply.text.contains("название"));
        assert!(!reply.text.contains("+108"));
    }

    #[test]
    fn item_facts_real_catalog_exposes_checked_in_values() {
        let catalog = Catalog::load();
        let reply = answer(
            &catalog,
            &Character::default(),
            &[msg(
                "user",
                "Что даст Advanced Accuracy Augment 74 по статам?",
            )],
        )
        .unwrap();
        assert!(
            reply.text.contains("Рейтинг точности: +108"),
            "{}",
            reply.text
        );
    }

    #[test]
    fn item_facts_explicit_quantity_multiplies_raw_stats_without_using_name_suffix() {
        let reply = ask("What stats do two Advanced Accuracy Augment 74 give?");
        assert!(
            reply.text.contains("Accuracy Rating: +216"),
            "{}",
            reply.text
        );
        assert!(reply.text.contains("Endurance: +128"));
        let reply = ask("Что дадут 14 Advanced Accuracy Augment 74 по статам?");
        assert!(
            reply.text.contains("Рейтинг точности: +1512"),
            "{}",
            reply.text
        );
    }

    #[test]
    fn item_facts_plural_unknown_count_clarifies_and_accepts_count_followup() {
        let catalog = catalog();
        let character = Character::default();
        let request = msg(
            "user",
            "What stats would all my Advanced Accuracy Augment 74 give?",
        );
        let question = answer(&catalog, &character, &[request.clone()]).unwrap();
        assert!(question.text.contains("how many"), "{}", question.text);
        let reply = answer(
            &catalog,
            &character,
            &[request, msg("assistant", &question.text), msg("user", "14")],
        )
        .unwrap();
        assert!(
            reply.text.contains("Accuracy Rating: +1512"),
            "{}",
            reply.text
        );
    }

    #[test]
    fn item_facts_does_not_invent_zero_change_for_augment_replacement_on_empty_socket() {
        let catalog = catalog();
        let mut character = Character::default();
        character.equipment[0] = Some(OwnedItem { id: 1, item: 3 });
        let reply = answer(&catalog, &character, &[
            msg("user", "What stats if I replace the augment in my helmet with Advanced Accuracy Augment 74?"),
        ]).unwrap();
        assert!(
            reply.text.contains("empty") && reply.text.contains("+108"),
            "{}",
            reply.text
        );
    }

    #[test]
    fn item_facts_stat_names_in_question_work_without_literal_stats_word() {
        let reply = ask("Насколько поднимет точность Advanced Accuracy Augment 74?");
        assert!(
            reply.text.contains("Рейтинг точности: +108"),
            "{}",
            reply.text
        );
    }

    #[test]
    fn item_facts_multiturn_clarification_keeps_augment_identity() {
        let catalog = catalog();
        let mut character = Character::default();
        character.equipment[0] = Some(OwnedItem { id: 1, item: 3 });
        character
            .modifications
            .insert(1, vec![Some(OwnedItem { id: 2, item: 2 })]);
        let mut conversation = vec![msg("user", "What stats will replacing this augment give?")];
        let question = answer(&catalog, &character, &conversation).unwrap();
        conversation.push(msg("assistant", &question.text));
        conversation.push(msg("user", "Advanced Accuracy Augment 74"));
        let question = answer(&catalog, &character, &conversation).unwrap();
        assert!(question.text.contains("slot"));
        conversation.push(msg("assistant", &question.text));
        conversation.push(msg("user", "helmet"));
        let reply = answer(&catalog, &character, &conversation).unwrap();
        assert!(
            reply.text.contains("Accuracy Rating: +12"),
            "{}",
            reply.text
        );
    }

    #[test]
    fn recovered_replacement_reads_new_augment_and_current_slot_without_applying() {
        let catalog = catalog();
        let mut character = Character::default();
        character.equipment[0] = Some(OwnedItem { id: 1, item: 3 });
        character.modifications.insert(1, vec![Some(OwnedItem { id: 2, item: 2 })]);
        for (request, clarification, response, delta) in [
            ("а если их заменить?", "Уточни аугмент: каким новым аугментом заменить текущий для сравнения? Укажи полное название и слот.", "Advanced Accuracy Augment 74 в шлем", "Рейтинг точности: +12"),
            ("what if I replace them?", "Specify the augment: which new augment should replace the current one for comparison? Give its full name and equipment slot.", "Advanced Accuracy Augment 74 in my helmet", "Accuracy Rating: +12"),
        ] {
            let history = [msg("user", request), msg("assistant", clarification), msg("user", response)];
            let reply = answer(&catalog, &character, &history).expect("recovered replacement comparison");
            assert!(reply.text.contains("Advanced Accuracy Augment 73 → Advanced Accuracy Augment 74") && reply.text.contains(delta), "{}", reply.text);
            assert!(reply.character.is_none() && reply.save_name.is_none() && !reply.ask_save_name);

            let mut split_answer = vec![msg("user", request), msg("assistant", clarification), msg("user", "Advanced Accuracy Augment 74")];
            let slot_question = answer(&catalog, &character, &split_answer).unwrap();
            assert!(slot_question.text.contains("слот") || slot_question.text.contains("slot"), "{}", slot_question.text);
            split_answer.push(msg("assistant", &slot_question.text));
            split_answer.push(msg("user", if delta.starts_with("Рейтинг") { "в шлеме" } else { "helmet" }));
            let reply = answer(&catalog, &character, &split_answer).unwrap();
            assert!(reply.text.contains("Advanced Accuracy Augment 73 → Advanced Accuracy Augment 74") && reply.text.contains(delta), "{}", reply.text);
            assert!(reply.character.is_none());
        }
    }

    #[test]
    fn item_facts_embedded_install_commands_keep_the_existing_action_flow() {
        for text in [
            "Can you install Advanced Accuracy Augment 74 in my helmet and show the stats?",
            "Please equip Advanced Accuracy Augment 74 and show stats",
            "Поставь Advanced Accuracy Augment 74 в шлем и покажи статы",
        ] {
            assert!(
                answer(&catalog(), &Character::default(), &[msg("user", text)]).is_none(),
                "{text}"
            );
        }
    }

    #[test]
    fn item_facts_ambiguous_names_can_be_resolved_by_a_followup_choice() {
        let catalog = catalog();
        let character = Character::default();
        let request = msg(
            "user",
            "What stats does Advanced Accuracy Augment 74 or Advanced Critical Augment 74 give?",
        );
        let question = answer(&catalog, &character, &[request.clone()]).unwrap();
        let reply = answer(
            &catalog,
            &character,
            &[
                request,
                msg("assistant", &question.text),
                msg("user", "Advanced Critical Augment 74"),
            ],
        )
        .unwrap();
        assert!(
            reply.text.contains("Critical Rating: +108"),
            "{}",
            reply.text
        );
        assert!(!reply.text.contains("Accuracy Rating: +108"));
    }

    #[test]
    fn item_facts_old_augment_followup_preserves_replacement_direction() {
        let catalog = catalog();
        let character = Character::default();
        let request = msg(
            "user",
            "What stats would replacing my augment with Advanced Accuracy Augment 74 give?",
        );
        let question = answer(&catalog, &character, &[request.clone()]).unwrap();
        let reply = answer(
            &catalog,
            &character,
            &[
                request,
                msg("assistant", &question.text),
                msg("user", "Advanced Accuracy Augment 73"),
            ],
        )
        .unwrap();
        assert!(
            reply.text.contains("Accuracy Rating: +12"),
            "{}",
            reply.text
        );
    }

    #[test]
    fn item_facts_negative_quantity_is_not_treated_as_positive() {
        let reply = ask("What stats do -2 Advanced Accuracy Augment 74 give?");
        assert!(reply.text.contains("how many"), "{}", reply.text);
        assert!(!reply.text.contains("+216"));
    }

    #[test]
    fn item_facts_russian_localizes_stat_units_but_keeps_official_item_title() {
        let reply = ask("Что даст Advanced Accuracy Augment 74 по статам?");
        assert!(reply.text.contains("Advanced Accuracy Augment 74"));
        assert!(
            reply.text.contains("Рейтинг точности: +108"),
            "{}",
            reply.text
        );
        assert!(reply.text.contains("Выносливость: +64"));
        assert!(reply.text.contains("Мощность: +80"));
        assert!(reply.text.contains("Точность: 101.0000%"));
        assert!(reply.text.contains("процентных пункт"));
        assert!(!reply.text.contains("Accuracy Rating"));
        assert!(!reply.text.contains(';'));
    }

    #[test]
    fn item_facts_joint_questions_show_each_augment_without_inventing_a_replacement() {
        for (request, accuracy, critical, endurance) in [
            (
                "What stats do Advanced Accuracy Augment 74 and Advanced Critical Augment 74 give?",
                "Accuracy Rating: +108",
                "Critical Rating: +108",
                "Endurance: +64",
            ),
            (
                "Что дадут по статам Advanced Accuracy Augment 74 и Advanced Critical Augment 74?",
                "Рейтинг точности: +108",
                "Рейтинг критического удара: +108",
                "Выносливость: +64",
            ),
        ] {
            let reply = ask(request);
            let lines = reply.text.lines().collect::<Vec<_>>();
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("Advanced Accuracy Augment 74")
                        && line.contains(accuracy)
                        && line.contains(endurance)),
                "{}",
                reply.text
            );
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("Advanced Critical Augment 74")
                        && line.contains(critical)
                        && line.contains(endurance)),
                "{}",
                reply.text
            );
            assert!(
                !reply.text.contains("-108") && !reply.text.contains('→'),
                "{}",
                reply.text
            );
            assert!(reply.character.is_none() && reply.reports.is_empty());
        }
    }

    #[test]
    fn item_facts_explicit_compare_still_reports_the_difference() {
        let reply =
            ask("Compare stats of Advanced Accuracy Augment 74 and Advanced Critical Augment 74");
        assert!(
            reply.text.contains("Accuracy Rating: -108"),
            "{}",
            reply.text
        );
        assert!(reply.text.contains("Critical Rating: +108"));
    }
}
