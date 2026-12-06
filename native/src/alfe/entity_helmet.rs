use super::game_tools::constraints::tokenize;

pub(super) fn short_answer(text: &str) -> Option<bool> {
    let tokens: Vec<_> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    match tokens.as_slice() {
        ["да" | "yes"] | ["да", "хожу"] | ["yes", "please"] => Some(true),
        ["нет" | "no"] | ["нет", "спасибо"] | ["no", "thanks"] | ["не", "хожу"] => {
            Some(false)
        }
        _ => None,
    }
}

fn boss(tokens: &[&str]) -> bool {
    matches!(tokens, ["dreadful" | "hateful", "entity", ..])
}

/// Remove only a recognized mask-swap condition. A named wearable mask
/// remains in the order for the catalog shell resolver.
pub(super) fn parse(text: &str) -> Result<(Option<bool>, String), String> {
    let normalized = text.to_lowercase().replace('ё', "е");
    let tokens = tokenize(&normalized);
    let mut used = vec![false; tokens.len()];
    let mut result = None;
    let mut i = 0;
    while i < tokens.len() {
        let mut start = i;
        let (end, protect) = match &tokens[i..] {
            ["обычный", "шлем", ..] | ["standard" | "regular", "helmet", ..] => {
                (i + 2, false)
            }
            ["без", "рейдовой", "маски", ..] | ["no", "mask", "swap", ..] => {
                (i + 3, false)
            }
            ["под", "рейдовую", "маску", ..] | ["raid", "mask", "swap", ..] => {
                (i + 3, true)
            }
            ["без", "точности" | "аккураси", "в", "шлеме", ..] => {
                (i + 4, true)
            }
            ["no", "accuracy", "in", "the", "helmet", ..] => (i + 5, true),
            terms if boss(terms) => {
                let mut end = i + 2;
                if matches!(tokens.get(end), Some(&("/" | "and" | "or" | "и" | "или")))
                    && boss(&tokens[end + 1..])
                {
                    end += 3;
                }
                if matches!(&tokens[..start], [.., "boss" | "bosses" | "босса" | "боссов"]) {
                    start -= 1;
                    if matches!(&tokens[..start], [.., "the" | "both" | "обоих" | "двух"]) {
                        start -= 1;
                    }
                }
                let (prefix, protect) = match &tokens[..start] {
                    [.., "без", "учета"] | [.., "не", "для" | "под" | "на"] | [.., "not", "for"] => {
                        (2, false)
                    }
                    [.., "без" | "without" | "excluding"] => (1, false),
                    [.., "с", "учетом"] => (2, true),
                    [.., "для" | "под" | "на" | "for"] => (1, true),
                    _ => (0, true),
                };
                start -= prefix;
                (end, protect)
            }
            _ => {
                i += 1;
                continue;
            }
        };
        if result.is_some_and(|previous| previous != protect)
            || matches!(&tokens[..start], [.., "not" | "не" | "without" | "без"])
        {
            return Err("Conflicting helmet choices".into());
        }
        used[start..end].fill(true);
        result = Some(protect);
        i = end;
    }
    let rest = if result.is_some() {
        tokens
            .into_iter()
            .zip(used)
            .filter_map(|(word, used)| (!used).then_some(word))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        text.to_owned()
    };
    Ok((result, rest))
}
