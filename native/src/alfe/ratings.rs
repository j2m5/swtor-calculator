//! Explicit build ratings and the remaining text for conservative grounding.
pub(super) struct Ratings {
    pub gear: Option<u32>,
    pub augment: Option<u32>,
    pub residual: String,
}

/// A completed build supplies context only when this entire turn changes ratings.
/// Reconstruct both explicit fields so an older value cannot compete with its
/// replacement; every other constraint remains in the parser's residual text.
pub(super) fn merge_followup(original: &str, followup: &str) -> Option<String> {
    let update = parse(followup).ok()?;
    if (update.gear.is_none() && update.augment.is_none()) || !update.residual.trim().is_empty() {
        return None;
    }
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

pub(super) fn parse(text: &str) -> Result<Ratings, String> {
    let normalized = text.to_lowercase().replace('ё', "е");
    // Punctuation is a token: a rating cannot borrow a number across a comma,
    // a minus sign, or a sentence boundary.
    let mut tokens = Vec::new();
    let mut start = None;
    for (offset, ch) in normalized.char_indices() {
        let decimal_point = matches!(ch, '.' | ',')
            && normalized[..offset]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_digit())
            && normalized[offset + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit());
        if ch.is_alphanumeric() || decimal_point {
            start.get_or_insert(offset);
        } else {
            if let Some(begin) = start.take() {
                tokens.push(&normalized[begin..offset]);
            }
            if !ch.is_whitespace() {
                tokens.push(&normalized[offset..offset + ch.len_utf8()]);
            }
        }
    }
    if let Some(begin) = start {
        tokens.push(&normalized[begin..]);
    }
    let mut result = Ratings {
        gear: None,
        augment: None,
        residual: String::new(),
    };
    let mut removed = vec![false; tokens.len()];
    let no_augments = tokens.windows(2).any(|p| negation(p[0]) && augment(p[1]));
    let mut i = 0;
    while i < tokens.len() {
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
                if i > 0 && negation(tokens[i - 1]) {
                    return Err("Clarify the negated rating constraint".into());
                }
                let destination = if is_augment {
                    &mut result.augment
                } else {
                    &mut result.gear
                };
                if destination.is_some_and(|previous| previous != rating) {
                    return Err("Conflicting explicit ratings; clarify the order".into());
                }
                *destination = Some(rating);
                let finish = end + usize::from(before.is_none());
                if tokens
                    .get(finish)
                    .is_some_and(|v| matches!(*v, "%" | "-" | "/" | "or" | "или"))
                {
                    return Err("Clarify the exact integer rating".into());
                }
                removed[i..finish].fill(true);
                if i > 0 && matches!(tokens[i - 1], "with" | "and" | "с" | "и") {
                    removed[i - 1] = true;
                }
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
        "augment" | "augments" | "аугмент" | "аугменты" | "аугментов" | "аугментами" | "аугм"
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
        Some((
            true,
            1 + usize::from(tokens.get(1).is_some_and(|v| rating(v))),
        ))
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
