use super::{ToolReport, TurnResult};
use serde_json::{json, Value};

/// Read command words without normalizing the player's library name.
fn take<'a>(input: &'a str, phrases: &[&str]) -> Option<&'a str> {
    phrases.iter().find_map(|phrase| {
        let mut tail = input.trim_start();
        for expected in phrase.split_whitespace() {
            let end = tail
                .find(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | '!' | '?' | ':'))
                .unwrap_or(tail.len());
            if tail[..end].to_lowercase() != expected {
                return None;
            }
            tail = tail[end..].trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        }
        Some(tail)
    })
}

fn end_of_command(text: &str) -> bool {
    text.trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '!'))
        .is_empty()
}

fn title(text: &str) -> Option<&str> {
    let text = text.trim();
    let separator = |c: char| c.is_whitespace() || c == ',';
    let text = text
        .trim_end_matches(['.', '!', '?'])
        .trim_end()
        .rsplit_once(separator)
        .filter(|(_, word)| matches!(word.to_lowercase().as_str(), "please" | "пожалуйста"))
        .map_or(text, |(name, _)| name.trim_end_matches(separator));
    if let Some(open) = text.chars().next() {
        let close = match open {
            '«' => Some('»'),
            '“' => Some('”'),
            '"' | '\'' => Some(open),
            _ => None,
        };
        if let Some(close) = close {
            let (name, after) = text[open.len_utf8()..].split_once(close)?;
            return end_of_command(after).then_some(name.trim());
        }
    }
    // Let the agent handle additional instructions. Quotes allow any printable
    // punctuation or conjunctions to be used literally in the title.
    if !text.chars().all(|c| {
        c.is_alphanumeric()
            || matches!(
                c,
                ' ' | '-' | '_' | '.' | '/' | '+' | '\'' | '’' | '(' | ')'
            )
    }) || text.split_whitespace().any(|w| {
        matches!(
            w.to_lowercase().as_str(),
            "и" | "или"
                | "затем"
                | "потом"
                | "если"
                | "но"
                | "после"
                | "перед"
                | "когда"
                | "без"
                | "and"
                | "or"
                | "then"
                | "if"
                | "but"
                | "after"
                | "before"
                | "when"
                | "unless"
                | "with"
                | "without"
        )
    }) {
        return None;
    }
    Some(text)
}

fn request_opening(mut input: &str) -> &str {
    while let Some(rest) = take(
        input,
        &[
            "а",
            "ну",
            "теперь",
            "тогда",
            "давай",
            "давайте",
            "пожалуйста",
            "now",
            "then",
            "please",
        ],
    ) {
        input = rest;
    }
    input
}

fn after_current_build(input: &str, russian: bool) -> &str {
    let (modifiers, nouns, pronouns): (&[&str], &[&str], &[&str]) = if russian {
        (
            &[
                "мой текущий",
                "мою текущую",
                "этот",
                "текущий",
                "мой",
                "эту",
                "текущую",
                "мою",
            ],
            &["билд", "сборку"],
            &["его", "её", "ее"],
        )
    } else {
        (
            &["my current", "the current", "this", "my", "current", "the"],
            &["build", "loadout", "setup"],
            &["it"],
        )
    };
    let modified = take(input, modifiers).unwrap_or(input);
    take(modified, nouns)
        .or_else(|| take(input, pronouns))
        .unwrap_or(input)
}

fn command(prompt: &str) -> Option<(bool, Option<&str>)> {
    let mut input = request_opening(prompt.trim());
    if let Some(request) = take(
        input,
        &["можешь", "можете", "can you", "could you", "would you"],
    ) {
        input = request_opening(request.trim_end_matches('?'));
    }
    let (russian, rest) = if let Some(rest) =
        take(input, &["сохрани", "сохраните", "сохранить", "сохраним"])
    {
        (true, rest)
    } else {
        (false, take(input, &["save"])?)
    };
    let rest = take(rest, &["пожалуйста", "please"]).unwrap_or(rest);
    let rest = after_current_build(rest, russian);
    let rest = take(
        rest,
        &[
            "в библиотеку",
            "to the library",
            "to my library",
            "in the library",
            "in my library",
        ],
    )
    .unwrap_or(rest);
    let unchanged = take(rest, &["как есть", "as is", "as-is"]);
    let tail = unchanged.unwrap_or(rest);
    if end_of_command(take(tail, &["пожалуйста", "please"]).unwrap_or(tail)) {
        return Some((russian, None));
    }
    if unchanged.is_some() {
        return None;
    }
    let markers: &[&str] = if russian {
        &["под именем", "под названием", "с названием", "как"]
    } else {
        &["as", "named", "called"]
    };
    let raw_name = take(rest, markers)?.trim_start_matches(':').trim();
    let name = title(raw_name)?;
    Some((russian, (!name.is_empty()).then_some(name)))
}

pub(super) fn validate_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err("Save name must contain 1–120 printable characters".into());
    }
    Ok(name)
}

pub(super) fn tool_result(name: Option<&str>, source: &str) -> Value {
    json!({"save_requested":true,"name":name,"ask_name":name.is_none(),"persisted":false,"source":source})
}

pub(super) fn ask_for_name(russian: bool) -> &'static str {
    if russian {
        "Укажи имя для текущего билда."
    } else {
        "Choose a name for your current build."
    }
}

pub(super) fn confirmation(name: &str, russian: bool) -> String {
    if russian {
        format!("Билд «{name}» сохранён в библиотеке.")
    } else {
        format!("Saved “{name}” to your build library.")
    }
}

/// Both routes leave persistence to the desktop's revision check and SQLite transaction.
pub(super) fn current_build(prompt: &str) -> Result<Option<TurnResult>, String> {
    let Some((russian, name)) = command(prompt) else {
        return Ok(None);
    };
    let name = name.map(validate_name).transpose()?;
    let text = name.map_or_else(
        || ask_for_name(russian).into(),
        |name| confirmation(name, russian),
    );
    let mut reply = TurnResult::answer(text);
    reply.save_name = name.map(str::to_owned);
    reply.ask_save_name = name.is_none();
    reply.reports.push(ToolReport {
        tool: "save_build".into(),
        arguments: name.map_or_else(|| json!({}), |name| json!({"name":name})),
        result: tool_result(name, "validated_explicit_command"),
    });
    Ok(Some(reply))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversational_save_requests_preserve_the_plasmatech_title() {
        let name = "Vanguard Plasmatech";
        for (prompt, expected) in [
            ("сохрани билд под названием Vanguard Plasmatech", Some(name)),
            ("сохрани этот билд", None),
            ("теперь сохрани этот билд", None),
            ("сохрани эту сборку", None),
            (
                "сохрани эту сборку под именем Vanguard Plasmatech",
                Some(name),
            ),
            (
                "А теперь, пожалуйста, сохрани мою сборку в библиотеку!",
                None,
            ),
            ("Можешь, пожалуйста, сохранить текущую сборку?", None),
            ("давай сохраним её как «Vanguard Plasmatech»", Some(name)),
            ("Now save this loadout as Vanguard Plasmatech", Some(name)),
            ("Could you please save my current build?", None),
            ("Can you save this build as “Vanguard?”?", Some("Vanguard?")),
        ] {
            let reply = current_build(prompt).unwrap().expect(prompt);
            assert_eq!(reply.save_name.as_deref(), expected, "{prompt}");
            assert_eq!(reply.ask_save_name, expected.is_none(), "{prompt}");
        }
    }

    #[test]
    fn save_titles_exclude_courtesy_words_outside_the_name() {
        for (request, title) in [
            (
                "Можешь сохранить эту сборку под названием Vanguard Plasmatech пожалуйста?",
                "Vanguard Plasmatech",
            ),
            (
                "сохрани эту сборку как Vanguard Plasmatech, пожалуйста!",
                "Vanguard Plasmatech",
            ),
            (
                "Could you save my loadout as “Vanguard please”, please?",
                "Vanguard please",
            ),
            ("save my build as Please", "Please"),
        ] {
            let reply = current_build(request).unwrap().expect(request);
            assert_eq!(reply.save_name.as_deref(), Some(title), "{request}");
        }
    }

    #[test]
    fn saving_as_is_requests_a_name_and_keeps_real_titles_literal() {
        for prompt in [
            "сохрани этот билд как есть",
            "save this build as is",
            "save this build as-is",
        ] {
            let reply = current_build(prompt).unwrap().expect(prompt);
            assert!(reply.ask_save_name && reply.save_name.is_none(), "{prompt}");
        }
        assert_eq!(
            current_build("Save this build as \"As Is\"")
                .unwrap()
                .unwrap()
                .save_name
                .as_deref(),
            Some("As Is")
        );
        assert!(current_build("сохрани этот билд как-нибудь позже")
            .unwrap()
            .is_none());
    }

    #[test]
    fn only_a_standalone_save_of_the_current_build_is_handled_locally() {
        for other in [
            "как сохранить этот билд?",
            "не сохрани этот билд",
            "не сохраняй",
            "сохрани этот билд и купи два аугмента",
            "сохрани чат",
            "сохрани предыдущий билд",
            "а теперь сохрани предыдущую сборку",
            "можешь объяснить как сохранить эту сборку?",
            "давай пока не будем сохранять эту сборку",
            "теперь сохрани эту сборку и сними шлем",
            "можно ли сохранить эту сборку?",
            "потом сохрани эту сборку",
            "can you tell me how to save this loadout?",
            "now save this chat",
            "сохрани билд под именем «Рейд» и сними шлем",
            "сохрани билд под именем Рейд после замены импланта",
            "сохрани этот билд как Рейд без аугментов",
            "save it as PvE and equip a relic",
            "Save this build as Raid after equipping a relic",
            "Save this build as Raid without augments",
            "should I save this build?",
            "save inventory",
            "save only if I have sufficient accuracy",
            "Save build SMOKE_SAVE",
            "Sawbones",
        ] {
            assert!(current_build(other).unwrap().is_none(), "{other}");
        }
        let quoted = current_build("Save it as “Heals and Shields!”")
            .unwrap()
            .unwrap();
        assert_eq!(quoted.save_name.as_deref(), Some("Heals and Shields!"));
        let quoted = current_build("Сохрани этот билд под именем «Рейд без аугментов»")
            .unwrap()
            .unwrap();
        assert_eq!(quoted.save_name.as_deref(), Some("Рейд без аугментов"));
        let too_long = format!("сохрани билд под именем {}", "а".repeat(121));
        assert!(current_build(&too_long).is_err());
    }
}
