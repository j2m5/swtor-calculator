//! Each numeric token belongs to exactly one named reference or quantity.
use super::{number, words};

#[derive(Default)]
pub(super) struct Selection {
    pub option: Option<usize>,
    pub analysis: Option<usize>,
    pub count: Option<usize>,
    pub stages: bool,
    pub conversions: Option<usize>,
}
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Option,
    Analysis,
    Quantity(bool),
    Conversion,
}
fn role(word: &str) -> Option<Role> {
    if word.starts_with("вариант") || matches!(word, "option" | "alternative") {
        Some(Role::Option)
    } else if matches!(
        word,
        "analysis" | "расчёт" | "расчет" | "расчёта" | "расчета"
    ) {
        Some(Role::Analysis)
    } else if word.starts_with("stage") || word.starts_with("этап") {
        Some(Role::Quantity(true))
    } else if matches!(word, "change" | "changes")
        || word.starts_with("replacement")
        || word.starts_with("замен")
        || word.starts_with("изменени")
    {
        Some(Role::Quantity(false))
    } else if word.starts_with("conversion") || word.starts_with("конверс") {
        Some(Role::Conversion)
    } else {
        None
    }
}
fn ordinal(word: &str) -> bool {
    matches!(word, "first" | "second" | "third" | "fourth")
        || ["перв", "втор", "трет", "треть", "четвер", "четвёр"]
            .iter()
            .any(|p| word.starts_with(p))
}
fn first(word: &str) -> bool {
    word == "first" || word.starts_with("перв")
}
fn set(value: &mut Option<usize>, n: usize) -> Result<(), ()> {
    if value.is_some_and(|old| old != n) {
        Err(())
    } else {
        *value = Some(n);
        Ok(())
    }
}

pub(super) fn parse(text: &str) -> Result<Selection, ()> {
    let tokens = words(text);
    let mut offset = 0;
    let positions: Vec<_> = tokens
        .iter()
        .map(|w| {
            let start = offset + text[offset..].find(w).unwrap();
            offset = start + w.len();
            (start, offset)
        })
        .collect();
    let adjacent = |a: usize, b: usize| {
        !text[positions[a].1..positions[b].0]
            .chars()
            .any(|c| matches!(c, ',' | ';' | '.' | '!' | '?'))
    };
    let mut assigned = vec![false; tokens.len()];
    let mut result = Selection::default();
    for (i, word) in tokens.iter().enumerate() {
        if let Some(id) = word.strip_prefix("option-") {
            set(&mut result.option, id.parse().map_err(|_| ())?)?;
            assigned[i] = true;
        }
    }
    for (i, word) in tokens.iter().enumerate() {
        let Some(kind) = role(word) else { continue };
        let before = i
            .checked_sub(1)
            .filter(|&p| adjacent(p, i) && !assigned[p])
            .and_then(|p| number(tokens[p]).map(|n| (p, n)));
        let after = (i + 1 < tokens.len()
            && adjacent(i, i + 1)
            && !assigned[i + 1]
            && !ordinal(tokens[i + 1]))
        .then(|| i + 1)
        .and_then(|p| {
            // In "first option two changes", two modifies changes.
            if p + 1 < tokens.len()
                && adjacent(p, p + 1)
                && matches!(
                    role(tokens[p + 1]),
                    Some(Role::Quantity(_) | Role::Conversion)
                )
            {
                None
            } else {
                number(tokens[p]).map(|n| (p, n))
            }
        });
        if before.zip(after).is_some_and(|((_, a), (_, b))| a != b) {
            return Err(());
        }
        let Some((at, n)) = before.or(after) else {
            continue;
        };
        match kind {
            Role::Option => set(&mut result.option, n)?,
            Role::Analysis => set(&mut result.analysis, n)?,
            Role::Conversion => set(&mut result.conversions, n)?,
            Role::Quantity(stages) => {
                // A request for "stage 2" or "second change" names a
                // non-prefix operation, which needs separate clarification.
                if n != 1 && (at > i || ordinal(tokens[at])) {
                    return Err(());
                }
                if result.count.is_some() && result.stages != stages {
                    return Err(());
                }
                set(&mut result.count, n)?;
                result.stages = stages;
                if at > 0 && adjacent(at - 1, at) && first(tokens[at - 1]) && !assigned[at - 1] {
                    assigned[at - 1] = true;
                }
            }
        }
        assigned[at] = true;
        if let Some((other, _)) = after.filter(|_| before.is_some()) {
            assigned[other] = true;
        }
    }
    if tokens.iter().enumerate().any(|(i, w)| {
        !assigned[i] && (number(w).is_some() || ordinal(w) || w.starts_with("option-"))
    }) {
        return Err(());
    }
    Ok(result)
}
