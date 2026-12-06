use crate::alfe::game_tools::constraints;
use std::collections::BTreeMap;
use swtor_core::{alfe::AccuracyGoal, Catalog, EQUIPMENT_SLOTS};

/// Keep named shells and stat targets attached to the request while the player
/// answers the remaining questions. Unrecognized phrases stay in the text.
#[derive(Default)]
pub(super) struct GearConstraints {
    pub accuracy: Option<AccuracyGoal>,
    pub alacrity: Option<i64>,
    pub shield: Option<i64>,
    pub shells: BTreeMap<usize, usize>,
}

impl GearConstraints {
    pub fn parse(text: &str, catalog: &Catalog) -> Result<(Self, String), String> {
        let tokens = constraints::tokenize(text);
        let mut used = vec![false; tokens.len()];
        let mut result = Self::default();
        for (start, word) in tokens.iter().copied().enumerate() {
            if used[start] {
                continue;
            }
            let accuracy = matches!(word, "accuracy" | "точность" | "точности" | "аккураси");
            let alacrity = matches!(word, "alacrity" | "алакрити" | "скорость" | "скорости");
            if !(accuracy || alacrity || matches!(word, "shield" | "щит" | "щита")) {
                continue;
            }
            let mut end = start + 1;
            while tokens.get(end).is_some_and(|w| {
                matches!(*w, "rating" | "target" | "рейтинг" | "рейтинга" | ":" | "=")
            }) {
                end += 1;
            }
            let Some(number) = tokens
                .get(end)
                .filter(|word| word.starts_with(|c: char| c.is_ascii_digit()))
            else {
                continue;
            };
            end += 1;
            let percent = tokens
                .get(end)
                .is_some_and(|w| matches!(*w, "%" | "percent" | "процента" | "процентов"));
            if percent {
                if !accuracy {
                    continue;
                }
                let Ok(value) = number.replace(',', ".").parse::<f64>() else {
                    continue;
                };
                let goal = AccuracyGoal::Percent(value);
                goal.validate()?;
                super::set(&mut result.accuracy, goal)?;
                end += 1;
            } else {
                let Ok(value) = number.parse::<i64>() else {
                    continue;
                };
                if !(0..=1_000_000).contains(&value) {
                    continue;
                }
                if accuracy {
                    super::set(&mut result.accuracy, AccuracyGoal::Rating(value))?;
                } else {
                    super::set(
                        if alacrity {
                            &mut result.alacrity
                        } else {
                            &mut result.shield
                        },
                        value,
                    )?;
                }
            }
            used[start..end].fill(true);
        }

        for (index, item) in catalog.items.iter().enumerate().filter(|(_, item)| {
            !item.is_archived() && item.components.iter().any(|c| c != "augment")
        }) {
            let mut slots = EQUIPMENT_SLOTS
                .iter()
                .enumerate()
                .filter(|(_, slot)| **slot == item.category);
            let Some((slot, _)) = slots.next() else {
                continue;
            };
            if slots.next().is_some() {
                continue;
            }
            for name in item.names() {
                let name = name.to_lowercase().replace('ё', "е");
                let words = constraints::tokenize(&name);
                if words.is_empty() {
                    continue;
                }
                for (start, matched) in tokens.windows(words.len()).enumerate() {
                    if matched != words || used[start..start + words.len()].contains(&true) {
                        continue;
                    }
                    // A comparison, exclusion or a request to keep an existing piece
                    // must not silently equip a newly purchased shell.
                    let prefix = &tokens[..start];
                    let bare = start == 0 && words.len() == tokens.len();
                    if !bare
                        && !matches!(
                            prefix.last(),
                            Some(
                                &("with"
                                    | "using"
                                    | "use"
                                    | "equip"
                                    | "с"
                                    | "со"
                                    | "используй"
                                    | "надень")
                            )
                        )
                    {
                        continue;
                    }
                    if prefix
                        .iter()
                        .rev()
                        .take_while(|w| !matches!(**w, "," | "." | ";"))
                        .any(|w| {
                            matches!(
                                *w,
                                "not"
                                    | "don't"
                                    | "without"
                                    | "except"
                                    | "avoid"
                                    | "без"
                                    | "не"
                                    | "кроме"
                            )
                        })
                    {
                        continue;
                    }
                    if result
                        .shells
                        .insert(slot, index)
                        .is_some_and(|previous| previous != index)
                    {
                        return Err("Clarify which modular shell to use for this slot".into());
                    }
                    used[start.saturating_sub(1)..start + words.len()].fill(true);
                }
            }
        }
        let remaining = tokens
            .into_iter()
            .zip(used)
            .filter_map(|(word, used)| (!used).then_some(word))
            .collect::<Vec<_>>()
            .join(" ");
        Ok((result, remaining))
    }
}
