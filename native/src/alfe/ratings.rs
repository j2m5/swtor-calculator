//! Explicit build ratings and the remaining text for conservative grounding.
use super::game_tools::constraints::{self, Constraints};
use std::sync::LazyLock;
use swtor_core::Catalog;

pub(super) struct Ratings {
    pub gear: Option<u32>,
    pub augment: Option<u32>,
    pub residual: String,
}

pub(super) struct BuildUpdate {
    ratings: Ratings,
    guild_or_gcd: Option<Constraints>,
}

impl BuildUpdate {
    pub fn from_prompt(followup: &str) -> Option<Self> {
        let modifiers = constraints::parse_partial(followup).ok()?;
        let ratings = parse(&modifiers.residual).ok()?;
        let guild_or_gcd = if modifiers.gcd.is_some() || modifiers.guild.is_some() {
            if !rebuild_command(&ratings.residual) {
                return None;
            }
            Some(modifiers)
        } else {
            if (ratings.gear.is_none() && ratings.augment.is_none())
                || !rating_update(&ratings.residual)
            {
                return None;
            }
            None
        };
        Some(Self {
            ratings,
            guild_or_gcd,
        })
    }

    pub fn changes_guild_or_gcd(&self) -> bool {
        self.guild_or_gcd.is_some()
    }

    pub fn apply_to(&self, original: &str) -> Option<String> {
        let order;
        let original = if let Some(modifiers) = &self.guild_or_gcd {
            order = modifiers.replace_on(original)?;
            order.as_str()
        } else {
            original
        };
        merge_ratings(original, &self.ratings)
    }
}

/// Modifiers have already been consumed. Only an explicit rebuild and its connecting words may remain.
fn rebuild_command(residual: &str) -> bool {
    let tokens: Vec<_> = residual
        .split_whitespace()
        .filter(|w| !matches!(*w, "," | "." | "!"))
        .collect();
    let rest = match tokens.as_slice() {
        ["давай" | "давайте" | "please" | "пожалуйста", rest @ ..] => rest,
        ["let's" | "let’s", rest @ ..] | ["let", "us", rest @ ..] => rest,
        rest => rest,
    };
    let rest = match rest {
        ["еще", "раз", rest @ ..] | ["еще" | "снова" | "теперь", rest @ ..] => {
            rest
        }
        rest => rest,
    };
    let [verb, tail @ ..] = rest else {
        return false;
    };
    matches!(
        *verb,
        "пересобери"
            | "пересоберите"
            | "пересобрать"
            | "пересоберем"
            | "собери"
            | "rebuild"
            | "build"
            | "assemble"
    ) && tail.iter().all(|w| {
        matches!(
            *w,
            "билд"
                | "шмот"
                | "комплект"
                | "его"
                | "текущий"
                | "этот"
                | "под"
                | "на"
                | "с"
                | "со"
                | "и"
                | "чтобы"
                | "был"
                | "было"
                | "получить"
                | "it"
                | "my"
                | "this"
                | "the"
                | "build"
                | "gear"
                | "with"
                | "for"
                | "to"
                | "a"
                | "an"
                | "using"
                | "and"
                | "at"
                | "target"
                | "targeting"
                | "get"
                | "please"
        )
    })
}

#[cfg(test)]
fn merge_followup(original: &str, followup: &str) -> Option<String> {
    BuildUpdate::from_prompt(followup)?.apply_to(original)
}

fn merge_ratings(original: &str, update: &Ratings) -> Option<String> {
    let previous = parse(original).ok()?;
    let mut residual = previous.residual;
    if update.augment.is_some() {
        let tokens: Vec<_> = residual.split_whitespace().collect();
        let mut keep = vec![true; tokens.len()];
        for i in 0..tokens.len().saturating_sub(1) {
            if matches!(tokens[i], "no" | "without" | "без") && augment(tokens[i + 1]) {
                keep[i..=i + 1].fill(false);
                if i > 0 && matches!(tokens[i - 1], "with" | "and" | "с" | "и") {
                    keep[i - 1] = false;
                }
            }
        }
        residual = tokens
            .iter()
            .zip(keep)
            .filter_map(|(token, keep)| keep.then_some(*token))
            .collect::<Vec<_>>()
            .join(" ");
    }
    if let Some(gear) = update.gear.or(previous.gear) {
        residual.push_str(&format!(", item rating {gear}"));
    }
    if let Some(augment) = update.augment.or(previous.augment) {
        residual.push_str(&format!(", augment rating {augment}"));
    }
    Some(residual)
}

fn rating_update(residual: &str) -> bool {
    let tokens: Vec<_> = residual.trim_end_matches('!').split_whitespace().collect();
    let rest = match tokens.as_slice() {
        [] | ["на"] => return true,
        ["собери" | "пересобери" | "пересоберите" | "пересобрать" | "build" | "rebuild", rest @ ..] => {
            rest
        }
        _ => return false,
    };
    let rest = match rest {
        ["билд" | "шмот" | "его" | "комплект" | "it", rest @ ..] => rest,
        _ => rest,
    };
    matches!(rest, [] | ["на" | "под" | "to" | "using"])
}

pub(super) fn parse(text: &str) -> Result<Ratings, String> {
    let normalized = text.to_lowercase().replace('ё', "е");
    let mut tokens = super::game_tools::constraints::tokenize(&normalized);
    for token in &mut tokens {
        if let Some(term) = swtor_core::alfe::equipment_alias(token) {
            *token = term;
        }
    }
    let mut result = Ratings {
        gear: None,
        augment: None,
        residual: String::new(),
    };
    let mut removed = vec![false; tokens.len()];
    let no_augments = tokens.windows(2).any(|p| negation(p[0]) && augment(p[1]));
    let mut series = None;
    let mut i = 0;
    while i < tokens.len() {
        if let Some((value, length)) = numbered_augment(&tokens[i..]) {
            let mut end = i + length;
            if value < 100 {
                set_rating(&mut series, value)?;
                if let Some((explicit, used)) = series_qualifier(&tokens[end..]) {
                    set_rating(&mut result.augment, explicit)?;
                    end += used;
                }
            } else {
                set_rating(&mut result.augment, value)?;
                if matches!(&tokens[end..], [label, rest @ ..] if rating(label) && !rest.first().is_some_and(|v| gear(v) || augment(v) || number(v).is_some()))
                {
                    end += 1;
                }
            }
            consume(&tokens, &mut removed, i, end)?;
            i = end;
            continue;
        }
        let before = number(tokens[i]);
        let label_start = i + usize::from(before.is_some());
        let label = labels(&tokens[label_start..]);
        if let Some((is_augment, length)) = label {
            let end = label_start + length;
            if !is_augment && i > 0 && stat(tokens[i - 1]) {
                i = end
                    + usize::from(
                        before.is_none() && tokens.get(end).is_some_and(|v| number(v).is_some()),
                    );
                continue;
            }
            let rating = before.or_else(|| tokens.get(end).and_then(|v| number(v)));
            if let Some(rating) = rating {
                let destination = if is_augment {
                    &mut result.augment
                } else {
                    &mut result.gear
                };
                set_rating(destination, rating)?;
                let finish = end + usize::from(before.is_none());
                consume(&tokens, &mut removed, i, finish)?;
                i = finish;
                continue;
            }
            let excluded = is_augment && i > 0 && negation(tokens[i - 1]);
            let bare_gear = length == 1 && gear(tokens[label_start]);
            let lowest = is_augment
                && length == 1
                && (0..i)
                    .any(|start| lowest_augment_phrase(&tokens[start..]) == Some(i + 1 - start))
                && !tokens
                    .get(end)
                    .is_some_and(|v| v.chars().any(|c| c.is_ascii_digit()));
            if !excluded && !bare_gear && !lowest {
                return Err("Clarify the explicit item or augment rating".into());
            }
        }
        i += 1;
    }
    if let Some(series) = series {
        result.augment = Some(series_rating(series, result.augment)?);
    }
    if no_augments && result.augment.is_some() {
        return Err("The player both excluded augments and specified an augment rating".into());
    }
    result.residual = tokens
        .iter()
        .zip(removed)
        .filter_map(|(token, removed)| (!removed).then_some(*token))
        .collect::<Vec<_>>()
        .join(" ");
    result.residual = result
        .residual
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '.'))
        .to_string();
    Ok(result)
}

fn set_rating(current: &mut Option<u32>, value: u32) -> Result<(), String> {
    if current.is_some_and(|old| old != value) {
        return Err("Conflicting explicit ratings; clarify the order".into());
    }
    *current = Some(value);
    Ok(())
}

fn consume(tokens: &[&str], removed: &mut [bool], start: usize, end: usize) -> Result<(), String> {
    if start > 0 {
        let previous = tokens[start - 1];
        if negation(previous) || matches!(previous, "-" | "‑" | "–" | "/" | "or" | "или") {
            return Err("Clarify the exact rating constraint".into());
        }
        if matches!(previous, "with" | "and" | "с" | "и" | "под") {
            removed[start - 1] = true;
        }
    }
    if tokens
        .get(end)
        .is_some_and(|v| matches!(*v, "%" | "-" | "‑" | "–" | "/" | "or" | "или"))
    {
        return Err("Clarify the exact integer rating".into());
    }
    removed[start..end].fill(true);
    Ok(())
}

/// Covers both spellings of Russian ordinals, e.g. "86-ми" and "86ми".
fn augment_number(tokens: &[&str]) -> Option<(u32, usize)> {
    let token = *tokens.first()?;
    let suffix = token.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = token.strip_suffix(suffix)?;
    let value = digits.parse().ok()?;
    if !matches!((digits.len(), value), (2, 10..=99) | (3, 200..=999)) {
        return None;
    }
    let ordinal = |s: &str| {
        matches!(
            s,
            "е" | "ые" | "ми" | "ыми" | "х" | "ых" | "й" | "м" | "ым" | "го" | "ого"
        )
    };
    if suffix.is_empty() {
        if matches!(&tokens[1..], ["-" | "‑" | "–", ending, ..] if ordinal(ending)) {
            return Some((value, 3));
        }
    } else if !ordinal(suffix) {
        return None;
    }
    Some((value, 1))
}

fn numbered_augment(tokens: &[&str]) -> Option<(u32, usize)> {
    if augment(tokens.first()?) {
        let (value, used) = augment_number(&tokens[1..])?;
        Some((value, used + 1))
    } else {
        let (value, used) = augment_number(tokens)?;
        augment(tokens.get(used)?).then_some((value, used + 1))
    }
}

/// A rating immediately qualifying the series belongs to the augment.
/// A separate gear label, as in "86 augments 344 gear rating", stays intact.
fn series_qualifier(tokens: &[&str]) -> Option<(u32, usize)> {
    let parenthesized = tokens.starts_with(&["("]);
    let preposition = matches!(tokens, ["с" | "with", label, ..] if rating(label));
    let tail = &tokens[usize::from(parenthesized || preposition)..];
    let label_first = rating(tail.first()?);
    let (value, used) = augment_number(&tail[usize::from(label_first)..])?;
    if value < 200 {
        return None;
    }
    let length = if label_first {
        used + 1
    } else if matches!(&tail[used..], [label, rest @ ..] if rating(label) && !rest.first().is_some_and(|v| gear(v) || augment(v)))
    {
        used + 1
    } else if parenthesized {
        used
    } else {
        return None;
    };
    if parenthesized {
        (tail.get(length) == Some(&")")).then_some((value, length + 2))
    } else {
        Some((value, length + usize::from(preposition)))
    }
}

fn series_rating(series: u32, explicit: Option<u32>) -> Result<u32, String> {
    static TIERS: LazyLock<Vec<(u32, u32)>> = LazyLock::new(|| {
        Catalog::load()
            .items
            .into_iter()
            .filter(|item| item.category == "augment")
            .filter_map(|item| {
                let (_, suffix) = item.name.rsplit_once("Augment ")?;
                Some((suffix.parse().ok()?, item.rating))
            })
            .collect()
    });
    TIERS
        .iter()
        .filter(|(tier, _)| *tier == series)
        .map(|(_, rating)| *rating)
        .filter(|rating| explicit.is_none_or(|value| value == *rating))
        .max()
        .ok_or_else(|| "No catalog augment matches the requested series and rating".into())
}

/// Qualitative default requests are not incomplete numeric rating labels.
/// Keep the phrase in the residual so conservative grounding must consume it.
pub(super) fn lowest_augment_phrase(tokens: &[&str]) -> Option<usize> {
    let length = match tokens {
        ["самыми", "простыми", noun, ..] if augment(noun) => 3,
        ["самые", "простые", noun, ..] if augment(noun) => 3,
        ["the", "simplest" | "lowest" | "cheapest", noun, ..] if augment(noun) => 3,
        ["простыми" | "простые" | "базовыми" | "базовые" | "simplest" | "lowest" | "basic"
        | "cheapest", noun, ..]
            if augment(noun) =>
        {
            2
        }
        _ => return None,
    };
    Some(length)
}

fn number(token: &str) -> Option<u32> {
    token.parse().ok().filter(|n| (200..=999).contains(n))
}
fn augment(token: &str) -> bool {
    matches!(
        token,
        "augment"
            | "augments"
            | "аугмент"
            | "аугменты"
            | "аугмента"
            | "аугменту"
            | "аугменте"
            | "аугментом"
            | "аугментов"
            | "аугментам"
            | "аугментами"
            | "аугментах"
            | "аугм"
    )
}
fn rating(token: &str) -> bool {
    matches!(token, "rating" | "рейтинг" | "рейтингом" | "рейтинга")
}
fn gear(token: &str) -> bool {
    matches!(token, "gear" | "экипировка" | "экипировки" | "экипировкой")
}
fn negation(token: &str) -> bool {
    matches!(token, "no" | "without" | "без" | "not" | "не")
}
fn stat(token: &str) -> bool {
    [
        "accuracy",
        "alacrity",
        "алакрити",
        "critical",
        "shield",
        "absorb",
        "точност",
        "скорост",
        "крит",
        "щит",
        "поглощ",
    ]
    .iter()
    .any(|label| token.starts_with(label))
}
fn labels(tokens: &[&str]) -> Option<(bool, usize)> {
    let first = *tokens.first()?;
    if augment(first) {
        let length = match &tokens[1..] {
            ["с" | "with", label, ..] if rating(label) => 3,
            [label, ..] if rating(label) => 2,
            _ => 1,
        };
        Some((true, length))
    } else if gear(first) || first == "item" {
        if tokens.get(1).is_some_and(|v| rating(v)) {
            Some((false, 2))
        } else if gear(first) {
            Some((false, 1))
        } else {
            None
        }
    } else if rating(first) {
        if tokens.get(1).is_some_and(|v| augment(v)) {
            Some((true, 2))
        } else if tokens.get(1).is_some_and(|v| gear(v)) {
            Some((false, 2))
        } else {
            Some((false, 1))
        }
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn augment_series_and_item_ratings_bind_to_the_augment() {
        for (text, expected) in [
            ("с аугментами 318 рейтинга", 318),
            ("с 86-ми аугментами", 318),
            ("на 86-е аугменты", 318),
            ("с аугментами 86", 318),
            ("with 86 augments", 318),
            ("с 74-ми аугментами", 286),
            ("with Augment 77", 300),
            ("с 86-ми аугментами 318 рейтинга", 318),
            ("с 86-ми аугментами 310 рейтинга", 310),
            ("with augment 86, augment rating 302", 302),
        ] {
            let result = parse(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!(result.augment, Some(expected), "{text}");
            assert_eq!(result.gear, None, "{text}");
            assert!(
                result.residual.trim_matches([' ', ',', '.']).is_empty() || result.residual == "на",
                "{text}: {}",
                result.residual
            );
        }
        let both = parse("с аугментами 318 рейтинга и экипировкой 344").unwrap();
        assert_eq!((both.gear, both.augment), (Some(344), Some(318)));
        for text in [
            "augment rating 86",
            "item rating 86",
            "88-е аугменты",
            "без 86-х аугментов",
            "86-е аугменты 286 рейтинга",
            "augment 74 or 86",
            "86-90 аугменты",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn adjacent_augment_ratings_preserve_a_separate_gear_rating() {
        for text in [
            "с 86-ми аугментами рейтинг 310",
            "с 86-ми аугментами с рейтингом 310",
            "with Augment 86 rating 310",
            "с 86-ми аугментами (310 рейтинга)",
            "с аугментами с рейтингом 310",
            "с аугментами 310-го рейтинга",
            "с 310-ми аугментами",
            "310 augment rating",
        ] {
            let result = parse(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!((result.augment, result.gear), (Some(310), None), "{text}");
            assert!(result.residual.is_empty(), "{text}: {}", result.residual);
        }
        for text in [
            "86-е аугменты 344 рейтинга экипировки",
            "86 augments 344 gear rating",
            "Augment 86 item rating 344",
        ] {
            let result = parse(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!(
                (result.augment, result.gear),
                (Some(318), Some(344)),
                "{text}"
            );
        }
    }

    #[test]
    fn augment_rebuild_keeps_the_last_applied_order_and_its_other_constraints() {
        use crate::alfe::{game_tools, ChatMessage};
        use swtor_core::alfe::{Augments, GuildBonus};
        let original = "собери шмот на снайпера инженера только оружие без аугментов с Zeal";
        let mut history = vec![ChatMessage {
            role: "user".into(),
            content: original.into(),
        }];
        assert!(game_tools::grounded_build(&history).is_some(), "{original}");
        for (tool, facts, allowed) in [
            ("prepare_requested_build", "[]", true),
            ("prepare_actions", r#"[{"action":"assemble"}]"#, true),
            (
                "prepare_actions",
                r#"[{"action":"assemble"},{"action":"buy"}]"#,
                false,
            ),
            ("prepare_actions", r#"[{"action":"install"}]"#, false),
            (
                "simulate_requested_build",
                r#"[{"action":"assemble"}]"#,
                false,
            ),
        ] {
            history.truncate(1);
            history.push(ChatMessage {
                role: "assistant".into(),
                content: format!(
                    "Готово.\n[Calculator results] [{{\"tool\":\"{tool}\",\"result\":{facts}}}]"
                ),
            });
            history.push(ChatMessage {
                role: "user".into(),
                content: "пересобери билд с 86-ми аугментами".into(),
            });
            let request = game_tools::grounded_build(&history);
            assert_eq!(request.is_some(), allowed, "{tool}: {facts}");
            if let Some(request) = request {
                assert_eq!(request.discipline, "Engineering/Saboteur");
                assert_eq!(request.augments, Augments::Rating(318));
                assert_eq!(request.guild, Some(GuildBonus::Alacrity));
                assert_eq!(request.slots, Some(vec![7, 8]));
            }
        }
        for reply in [
            "не пересобирай с 86-ми аугментами",
            "пересобери с 86-ми аугментами?",
            "сколько стоят 86-е аугменты",
            "пересобери с 86-ми аугментами только шлем",
        ] {
            assert!(merge_followup(original, reply).is_none(), "{reply}");
        }
    }

    #[test]
    fn guild_revisions_replace_only_the_requested_fields_in_either_language() {
        use crate::alfe::{game_tools, ChatMessage};
        use swtor_core::alfe::{Augments, GcdTarget, GuildBonus};
        let original = "Build Arsenal only weapons with Zeal, GCD 1.4 and 318 augments";
        for (text, guild, gcd, augment) in [
            ("Rebuild it for the alacrity guild buff and a 1.4s GCD", GuildBonus::Alacrity, GcdTarget::Standard, 318),
            ("Rebuild it for a 1.3s GCD", GuildBonus::Alacrity, GcdTarget::Fast, 318),
            ("Пересобери под гильдбаф на крит", GuildBonus::Fortune, GcdTarget::Standard, 318),
            ("Пересобери без гильдбафа с 300 аугментами", GuildBonus::None, GcdTarget::Standard, 300),
        ] {
            let merged = merge_followup(original, text).expect(text);
            let history = [ChatMessage { role: "user".into(), content: merged }];
            let request = game_tools::grounded_build(&history).expect(text);
            assert_eq!(request.guild, Some(guild), "{text}");
            assert_eq!(request.gcd, Some(gcd), "{text}");
            assert_eq!(request.augments, Augments::Rating(augment), "{text}");
            assert_eq!(request.slots, Some(vec![7, 8]), "{text}");
        }
        for text in [
            "Сколько алакрити нужно для ГКД 1,4 с Zeal?",
            "Что будет, если пересоберем под гильдбаф на алакрити?",
            "Не пересобирай с Zeal", "Rebuild with Zeal, preview only",
            "Rebuild with Zeal if it improves my damage", "Rebuild with Zeal but keep my helmet",
        ] {
            assert!(merge_followup(original, text).is_none(), "{text}");
        }
    }

    #[test]
    fn rebuild_preserves_english_negations_and_their_permissions() {
        use crate::alfe::{game_tools, ChatMessage};
        for (restriction, denied) in [("don't buy anything", "buy"), ("don't save it", "save"), ("don’t buy anything", "buy")] {
            let original = format!("Build Arsenal, {restriction}");
            let history = vec![
                ChatMessage { role: "user".into(), content: original },
                ChatMessage { role: "assistant".into(), content: "Built.\n[Calculator results] [{\"tool\":\"prepare_requested_build\",\"result\":[{\"action\":\"assemble\"}]}]".into() },
                ChatMessage { role: "user".into(), content: "Rebuild with Zeal".into() },
            ];
            let text = game_tools::request_text(&history);
            assert!(text.contains(&restriction.replace('’', "'")), "{text}");
            let scope = game_tools::Scope::from_conversation(&history);
            assert!(!scope.save && !scope.allowed.contains(denied), "{text}");
        }
    }

    #[test]
    fn qualitative_lowest_augments_do_not_invent_a_numeric_rating() {
        for text in [
            "Собери с нуля билд на ПТ танка с самыми простыми аугментами.",
            "Build Shield Tech from scratch with the simplest augments",
            "Build Shield Tech with lowest augments",
            "Build Shield Tech with basic augments",
        ] {
            let result = parse(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!(result.augment, None, "{text}");
            assert!(result.residual.contains("аугмент") || result.residual.contains("augments"));
        }
        for text in [
            "augment rating",
            "basic augments rating",
            "simplest augments 100",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn rating_only_followup_replaces_fields_and_retains_other_constraints() {
        use crate::alfe::{game_tools, ChatMessage};
        for (original, followup, gear, augment) in [
            (
                "Build Arsenal only weapons with item rating 344 and augment rating 300",
                "310 аугменты",
                Some(344),
                Some(310),
            ),
            (
                "Build Arsenal only weapons with item rating 344 and augment rating 300",
                "340 рейтинг",
                Some(340),
                Some(300),
            ),
            (
                "Build Arsenal only weapons with item rating 344 and augment rating 300",
                "310 аугменты, 340 рейтинг",
                Some(340),
                Some(310),
            ),
            (
                "Build Arsenal only weapons без аугментов",
                "300 аугменты",
                None,
                Some(300),
            ),
            (
                "Build Arsenal only weapons 300 аугменты",
                "310 аугменты",
                None,
                Some(310),
            ),
        ] {
            let conversation = vec![ChatMessage { role: "user".into(), content: original.into() }, ChatMessage { role: "assistant".into(), content: "Build assembled.\n[Calculator results] [{\"tool\":\"prepare_requested_build\"}]".into() }, ChatMessage { role: "user".into(), content: followup.into() }];
            let merged = game_tools::request_text(&conversation);
            let ratings =
                parse(&merged).unwrap_or_else(|e| panic!("{original} / {followup}: {e}: {merged}"));
            assert_eq!(ratings.gear, gear);
            assert_eq!(ratings.augment, augment);
            let request = game_tools::grounded_build(&conversation).expect(&merged);
            assert_eq!(request.slots, Some(vec![7, 8]));
        }
    }

    #[test]
    fn sentence_final_period_is_not_a_decimal_rating() {
        let ratings = parse("Build Arsenal with item rating 344 and augment rating 300.").unwrap();
        assert_eq!(ratings.gear, Some(344));
        assert_eq!(ratings.augment, Some(300));
        assert!(parse("item rating 344.5").is_err());
        for (text, gear, augment) in [
            ("310 аугменты.", None, Some(310)),
            ("344 рейтинг.", Some(344), None),
            ("344 item rating. 300 augments.", Some(344), Some(300)),
        ] {
            let ratings = parse(text).unwrap();
            assert_eq!(ratings.gear, gear);
            assert_eq!(ratings.augment, augment);
            assert!(ratings.residual.is_empty(), "{text}: {}", ratings.residual);
        }
        assert!(parse("item rating. 344").is_err());
    }

    #[test]
    fn merging_preserves_unknowns_stat_numbers_and_unmodified_augment_exclusion() {
        let merged = merge_followup("Build Arsenal only weapons without augments, accuracy 110 %, alacrity 2000, red stim, without guild bonus, unknown restriction 123", "300 augments").unwrap();
        let parsed = parse(&merged).unwrap();
        assert_eq!(parsed.augment, Some(300));
        for constraint in [
            "only weapons",
            "accuracy 110 %",
            "alacrity 2000",
            "red stim",
            "without guild bonus",
            "unknown restriction 123",
        ] {
            assert!(parsed.residual.contains(constraint), "{merged}");
        }
        assert!(!parsed.residual.contains("without augments"));
        let merged =
            merge_followup("Build Arsenal only weapons without augments", "344 rating").unwrap();
        assert!(parse(&merged)
            .unwrap()
            .residual
            .contains("without augments"));
        assert!(merge_followup(
            "Build Arsenal item rating 344",
            "300 augments and unknown restriction"
        )
        .is_none());
        assert!(merge_followup(
            "Build Arsenal item rating 344 and item rating 340",
            "300 augments"
        )
        .is_none());
    }

    #[test]
    fn binds_each_number_to_its_own_rating_label() {
        for text in [
            "300 аугменты, 344 рейтинг",
            "аугменты 300, рейтинг 344",
            "300 augments, 344 item rating",
            "augment rating 300, item rating 344",
            "item rating 344 and augment rating 300",
            "с рейтингом 344 и аугментами 300",
            "рейтинг аугментов 300, рейтинг экипировки 344",
        ] {
            let result = parse(text).unwrap();
            assert_eq!(result.gear, Some(344), "{text}");
            assert_eq!(result.augment, Some(300), "{text}");
            assert!(
                result.residual.trim().is_empty(),
                "{text}: {}",
                result.residual
            );
        }
    }

    #[test]
    fn preserves_unrelated_numbers_restrictions_and_negation() {
        let result = parse("Build Vengeance with item rating 344 and augment rating 300, accuracy 110 %, alacrity 2000, red stim, without guild bonus").unwrap();
        assert_eq!(result.gear, Some(344));
        assert_eq!(result.augment, Some(300));
        assert!(result.residual.contains("accuracy 110 %"));
        assert!(result.residual.contains("alacrity 2000"));
        assert!(result.residual.contains("without guild bonus"));
        assert_eq!(parse("Build Vengeance 380").unwrap().gear, None);
        assert!(parse("Build Vengeance 380")
            .unwrap()
            .residual
            .contains("380"));
        assert!(parse("без аугментов")
            .unwrap()
            .residual
            .contains("без аугментов"));
    }

    #[test]
    fn rejects_conflicts_malformed_and_cross_clause_ratings() {
        for text in [
            "300 аугменты, 344 рейтинг, рейтинг 340",
            "без аугментов, аугменты 300",
            "without augments and augment rating 300",
            "item rating 344.5",
            "rating -344",
            "rating 100",
            "augment rating, 300",
            "augments, accuracy 300",
            "rating accuracy 344",
            "item rating 344%",
            "rating 344-348",
            "rating 344 or 348",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn grounds_and_validates_number_before_rating_builds() {
        use crate::alfe::{game_tools, validation::OrderValidation, ChatMessage};
        use swtor_core::{
            alfe::{Augments, GameAction},
            Catalog, Character,
        };
        for text in [
            "Build Vengeance 300 аугменты, 344 рейтинг",
            "Build Vengeance with item rating 344 and augment rating 300",
        ] {
            let conversation = vec![ChatMessage {
                role: "user".into(),
                content: text.into(),
            }];
            let request = game_tools::grounded_build(&conversation).expect(text);
            assert_eq!(request.rating, Some(344));
            assert_eq!(request.augments, Augments::Rating(300));
            let validation = OrderValidation::new(&conversation);
            validation
                .check(
                    &[GameAction::Assemble { request }],
                    &[],
                    &Character::default(),
                    &Catalog::load(),
                )
                .unwrap();
        }
    }

    #[test]
    fn stat_ratings_are_not_item_ratings() {
        for text in [
            "accuracy rating 344",
            "alacrity rating 300",
            "точность рейтинг 344",
        ] {
            assert_eq!(parse(text).unwrap().gear, None, "{text}");
        }
        let result = parse("accuracy rating 344 augments 300").unwrap();
        assert_eq!(result.gear, None);
        assert_eq!(result.augment, Some(300));
    }
}
