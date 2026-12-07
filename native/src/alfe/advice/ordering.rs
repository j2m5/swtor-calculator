//! Compare actual operations in a different order; never infer safety from totals.
use super::*;

fn slot(action: &AdviceAction, baseline: &Character) -> Option<usize> {
    match action {
        AdviceAction::ReplaceGear { slot, .. } => Some(*slot),
        AdviceAction::ReplaceModule { parent, .. } | AdviceAction::ExtractModule { parent, .. } => {
            baseline
                .equipment
                .iter()
                .position(|o| o.as_ref() == Some(parent))
        }
        AdviceAction::SetBuffs { .. } => None,
    }
}
pub(super) fn explain(
    catalog: &Catalog,
    r: &AdviceReceipt,
    o: &AdviceOption,
    requested: Option<&[usize]>,
    ru: bool,
) -> Result<String, String> {
    let actions: Vec<_> = o
        .stages
        .iter()
        .flat_map(|s| s.actions.iter().cloned())
        .collect();
    let positions: Vec<_> = actions
        .iter()
        .enumerate()
        .filter_map(|(i, a)| slot(a, &r.baseline).map(|s| (i, s)))
        .collect();
    if positions.len() < 2 {
        return Ok(if ru {
            "В этом варианте только одна замена: сравнивать порядок нечего."
        } else {
            "This option has only one replacement, so there is no ordering to compare."
        }
        .into());
    }
    let mut reordered = actions.clone();
    let named = if let Some(slots) = requested {
        if slots.len() < 2 || slots.iter().any(|s| !positions.iter().any(|(_, p)| p == s)) {
            return Err("Choose at least two changed slots for an order comparison".into());
        }
        let mut unique = slots.to_vec();
        unique.sort_unstable();
        unique.dedup();
        if unique.len() != slots.len() {
            return Err("Order comparison slots must be distinct".into());
        }
        reordered.sort_by_key(|a| {
            slot(a, &r.baseline).map_or(0, |s| {
                1 + slots.iter().position(|v| *v == s).unwrap_or(slots.len())
            })
        });
        slots.to_vec()
    } else {
        let (a, sa) = positions[0];
        let (b, sb) = positions.iter().copied().find(|(_, s)| *s != sa).ok_or(
            "The changes belong to one slot; choose a different option to compare slot order",
        )?;
        reordered.swap(a, b);
        vec![sb, sa]
    };
    let labels = super::super::summary_slot_labels(ru);
    let names = named
        .iter()
        .map(|&s| labels[s])
        .collect::<Vec<_>>()
        .join(" → ");
    let alternative = match build_advice_option(catalog, &r.baseline, &o.order, &reordered) {
        Ok(a) => a,
        Err(_) => {
            return Ok(if ru {
                format!("Порядок {names} проверен на копии, но операции не проходят проверку предметов, сумки или ограничений. Исходный порядок остаётся проверенным вариантом.")
            } else {
                format!("The order {names} was checked on a copy, but its operations do not pass item, inventory or constraint validation. The original order remains the checked alternative.")
            })
        }
    };
    let first = build_advice_option(
        catalog,
        &r.baseline,
        &o.order,
        &reordered[..=positions[0].0],
    )?;
    if !first.reached {
        return Ok(if ru {
            format!("Порядок {names} проверен на копии. Первая замена отдельно оставляет дефицит точности {}, алакрити {}, щита {}. Её нельзя применять отдельно; первый полный допустимый этап содержит {} операций.",first.accuracy_shortfall,first.alacrity_shortfall,first.shield_shortfall,alternative.stages.first().map_or(0,|s|s.actions.len()))
        } else {
            format!("The order {names} was checked on a copy. Its first replacement alone leaves accuracy shortfall {}, alacrity {}, shield {}. It cannot be applied alone; the first complete valid stage contains {} operations.",first.accuracy_shortfall,first.alacrity_shortfall,first.shield_shortfall,alternative.stages.first().map_or(0,|s|s.actions.len()))
        });
    }
    let equivalent = alternative.reached == o.reached
        && alternative.stats.raw == o.stats.raw
        && alternative.stages.len() == o.stages.len()
        && alternative.stages.iter().zip(&o.stages).all(|(a, b)| {
            a.stats.raw == b.stats.raw && a.cost == b.cost && a.purchases == b.purchases
        });
    if equivalent {
        Ok(if ru {
            format!("Оба порядка проверены на копии, включая {names}. Характеристики и расходы совпадают после каждого допустимого этапа; между этими заменами порядок свободный.")
        } else {
            format!("Both orders were checked on a copy, including {names}. Stats and costs match after each valid stage; either order works for these replacements.")
        })
    } else {
        Ok(if ru {
            format!("Порядок {names} проверен на копии. Первая замена достигает обязательных порогов: крит {}, точность {}, алакрити {}. Итоговый крит {} против {} у исходного порядка. Промежуточные этапы отличаются; превосходство других порядков не проверялось.",first.stats.buffed_critical,first.stats.buffed_accuracy,first.stats.alacrity,alternative.stats.buffed_critical,o.stats.buffed_critical)
        } else {
            format!("The order {names} was checked on a copy. Its first replacement reaches the required floors: critical {}, accuracy {}, alacrity {}. Final critical {} versus {} in the original order. Intermediate stages differ; superiority over other orders was not checked.",first.stats.buffed_critical,first.stats.buffed_accuracy,first.stats.alacrity,alternative.stats.buffed_critical,o.stats.buffed_critical)
        })
    }
}
