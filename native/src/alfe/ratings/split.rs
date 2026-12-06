//! Deliberately bounded grammar: consume only a complete equal-half phrase.
use super::{augment, augment_number, rating, series_rating};

pub(super) fn half_marker(token: &str) -> bool {
    matches!(
        token,
        "half" | "halves" | "половина" | "половину" | "половиной" | "пополам" | "поровну"
    )
}

pub(super) fn intent(tokens: &[&str]) -> bool {
    tokens.iter().any(|token| augment(token))
        && (tokens.iter().any(|token| half_marker(token))
            || tokens
                .windows(2)
                .any(|pair| matches!(pair, ["split", "evenly" | "equally"])))
}

pub(super) fn phrase(tokens: &[&str]) -> Result<Option<([u32; 2], usize)>, String> {
    phrase_with(tokens, |value| {
        if value < 100 {
            series_rating(value, None)
        } else {
            Ok(value)
        }
    })
}

pub(super) fn phrase_with(
    tokens: &[&str],
    resolve: impl Fn(u32) -> Result<u32, String>,
) -> Result<Option<([u32; 2], usize)>, String> {
    let parsed = halves(tokens).or_else(|| pair(tokens));
    let Some((first, second, used)) = parsed else {
        return Ok(None);
    };
    let mut grades = [resolve(first)?, resolve(second)?];
    grades.sort_unstable();
    if grades[0] == grades[1] {
        return Err("Equal-half augments require two distinct ratings".into());
    }
    Ok(Some((grades, used)))
}

fn take(tokens: &[&str], cursor: &mut usize, choices: &[&str]) -> bool {
    if tokens
        .get(*cursor)
        .is_some_and(|word| choices.contains(word))
    {
        *cursor += 1;
        true
    } else {
        false
    }
}

fn noun(tokens: &[&str], cursor: &mut usize) -> bool {
    if tokens.get(*cursor).is_some_and(|word| augment(word)) {
        *cursor += 1;
        true
    } else {
        false
    }
}

fn grade(tokens: &[&str], cursor: &mut usize) -> Option<u32> {
    let (value, used) = augment_number(&tokens[*cursor..])?;
    *cursor += used;
    Some(value)
}

fn equal_suffix(tokens: &[&str], cursor: &mut usize) -> bool {
    if take(tokens, cursor, &["пополам", "поровну", "equally"]) {
        return true;
    }
    if tokens[*cursor..].starts_with(&["in", "equal", "halves"]) {
        *cursor += 3;
        return true;
    }
    false
}

fn pair(tokens: &[&str]) -> Option<(u32, u32, usize)> {
    let mut cursor = 0;
    let has_noun = noun(tokens, &mut cursor);
    let evenly = has_noun
        && matches!(
            &tokens[cursor..],
            ["split", "evenly" | "equally", "between", ..]
        );
    if evenly {
        cursor += 3;
    }
    let prefix_equal = evenly || (has_noun && equal_suffix(tokens, &mut cursor));
    if tokens.get(cursor).is_some_and(|word| rating(word)) {
        cursor += 1;
    }
    let first = grade(tokens, &mut cursor)?;
    if !take(tokens, &mut cursor, &["and", "и", "/"]) {
        return None;
    }
    let second = grade(tokens, &mut cursor)?;
    if !has_noun && !noun(tokens, &mut cursor) {
        return None;
    }
    if !prefix_equal && !equal_suffix(tokens, &mut cursor) {
        return None;
    }
    Some((first, second, cursor))
}

fn half_clause(tokens: &[&str], cursor: &mut usize) -> Option<(u32, bool)> {
    if !take(
        tokens,
        cursor,
        &["half", "половина", "половину", "половиной"],
    ) {
        return None;
    }
    take(tokens, cursor, &["of"]);
    take(tokens, cursor, &["the"]);
    let mut has_noun = noun(tokens, cursor);
    take(
        tokens,
        cursor,
        &["была", "были", "будет", "было", "at", "is", "are", "be"],
    );
    if tokens.get(*cursor).is_some_and(|word| rating(word)) {
        *cursor += 1;
    }
    let value = grade(tokens, cursor)?;
    has_noun |= noun(tokens, cursor);
    Some((value, has_noun))
}

fn halves(tokens: &[&str]) -> Option<(u32, u32, usize)> {
    let mut cursor = 0;
    let (first, noun_first) = half_clause(tokens, &mut cursor)?;
    take(tokens, &mut cursor, &[","]);
    take(tokens, &mut cursor, &["and", "и", "а"]);
    take(tokens, &mut cursor, &["the"]);
    if take(tokens, &mut cursor, &["rest", "остальные", "остальных"]) {
        let noun_second = noun(tokens, &mut cursor);
        take(
            tokens,
            &mut cursor,
            &["at", "была", "были", "будет", "было"],
        );
        let second = grade(tokens, &mut cursor)?;
        return (noun_first || noun_second).then_some((first, second, cursor));
    }
    take(
        tokens,
        &mut cursor,
        &["other", "другая", "другую", "другой"],
    );
    let (second, noun_second) = half_clause(tokens, &mut cursor)?;
    (noun_first || noun_second).then_some((first, second, cursor))
}

/// Recognize an unfinished clause only by completing the same bounded grammar.
/// No unknown words are discarded to make a phrase match.
pub(super) fn completion(tokens: &[&str], reply: &[u32]) -> Option<[u32; 2]> {
    if !intent(tokens)
        || phrase(tokens)
            .ok()
            .flatten()
            .is_some_and(|(_, used)| used == tokens.len())
    {
        return None;
    }
    let resolve = |value| {
        if value < 100 {
            series_rating(value, None).ok()
        } else {
            Some(value)
        }
    };
    let values: Vec<_> = reply
        .iter()
        .map(|value| resolve(*value))
        .collect::<Option<_>>()?;
    if values.len() == 2 && values[0] == values[1] {
        return None;
    }
    let mut suffixes = Vec::new();
    for value in &values {
        let value = value.to_string();
        for ending in [vec![], vec!["in", "equal", "halves"], vec!["пополам"]] {
            let mut suffix = vec![value.clone()];
            suffix.extend(ending.into_iter().map(str::to_string));
            suffixes.push(suffix);
        }
        for prefix in [
            vec!["and", "the", "other", "half", "at"],
            vec!["другая", "половина"],
        ] {
            let mut suffix: Vec<_> = prefix.into_iter().map(str::to_string).collect();
            suffix.push(value.clone());
            suffixes.push(suffix);
        }
    }
    if let [first, second] = values.as_slice() {
        for middle in [
            vec!["and"],
            vec!["and", "the", "other", "half", "at"],
            vec!["другая", "половина"],
        ] {
            let mut suffix = vec![first.to_string()];
            suffix.extend(middle.into_iter().map(str::to_string));
            suffix.push(second.to_string());
            suffixes.push(suffix);
        }
    }
    for suffix in suffixes {
        let candidate: Vec<_> = tokens
            .iter()
            .copied()
            .chain(suffix.iter().map(String::as_str))
            .collect();
        if let Some((mut pair, used)) = phrase(&candidate).ok().flatten() {
            if used != candidate.len() {
                continue;
            }
            if let [first, second] = values.as_slice() {
                pair = [*first, *second];
                pair.sort_unstable();
            }
            return Some(pair);
        }
    }
    None
}
