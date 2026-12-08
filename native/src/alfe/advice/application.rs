use super::super::{cancelled, clarification, game_tools, language, ToolReport, TurnResult};
use super::*;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Pending {
    count: Option<usize>,
    stages: bool,
    choices: Vec<Choice>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Choice {
    label: String,
    analysis_id: String,
    option_id: String,
}
impl Pending {
    pub(super) fn matches(&self, options: &[String], context: &AdviceContext) -> bool {
        self.choices.iter().map(|c| &c.label).eq(options.iter())
            && self.choices.iter().all(|c| {
                context
                    .find(Some(&c.analysis_id))
                    .is_ok_and(|r| r.option(&c.option_id).is_ok())
            })
    }
}

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '/')
        .filter(|w| !w.is_empty())
        .collect()
}
fn number(word: &str) -> Option<usize> {
    match word {
        "one" | "first" | "одну" | "один" | "одной" | "первый" | "первую" | "первого"
        | "первом" => Some(1),
        "two" | "second" | "две" | "два" | "второй" | "вторую" | "второго" | "втором" => {
            Some(2)
        }
        "three" | "third" | "три" | "третий" | "третьего" => Some(3),
        "four" | "fourth" | "четыре" | "четвертый" | "четвёртый" | "четвертого" | "четвёртого" => {
            Some(4)
        }
        "five" | "пять" => Some(5),
        "six" | "шесть" => Some(6),
        "seven" | "семь" => Some(7),
        "eight" | "восемь" => Some(8),
        "nine" | "девять" => Some(9),
        "ten" | "десять" => Some(10),
        _ => word.parse().ok(),
    }
}
fn command(text: &str) -> bool {
    let tokens = words(text);
    let start = tokens
        .iter()
        .copied()
        .find(|w| !matches!(*w, "please" | "пожалуйста" | "пока" | "теперь" | "now"));
    matches!(start, Some("apply" | "примени" | "применить" | "установи"))
        && !text.contains('?')
        && ![
            "don't",
            "do not",
            "не примен",
            "не устан",
            "если",
            "if ",
            "would",
            "could",
            "можно",
            "потом",
            "later",
            "tomorrow",
        ]
        .iter()
        .any(|s| text.contains(s))
}
fn count(text: &str) -> (Option<usize>, bool) {
    let tokens = words(text);
    let stages = tokens
        .iter()
        .any(|w| w.starts_with("этап") || w.starts_with("stage"));
    let noun = tokens.iter().enumerate().find_map(|(i, w)| {
        (i > 0
            && (w.starts_with("замен")
                || w.starts_with("replacement")
                || w.starts_with("установ")
                || w.starts_with("этап")
                || w.starts_with("stage")
                || w.starts_with("ауг")
                || w.starts_with("augment")))
        .then_some(i)
    });
    (
        noun.and_then(|i| {
            tokens.get(i + 1).and_then(|w| number(w)).or_else(|| {
                if i >= 2
                    && tokens[i - 1].parse::<usize>().is_ok()
                    && matches!(tokens[i - 2], "option" | "вариант" | "alternative")
                {
                    None
                } else {
                    tokens[..i].iter().rev().take(2).find_map(|w| number(w))
                }
            })
        }),
        stages,
    )
}
fn ambiguous_quantity(text: &str) -> bool {
    let tokens = words(text);
    let subject = |w: &str| {
        w.starts_with("replacement")
            || w.starts_with("замен")
            || w.starts_with("stage")
            || w.starts_with("этап")
    };
    tokens
        .windows(2)
        .any(|w| subject(w[0]) && number(w[1]).is_some_and(|n| n != 1))
        || (!tokens.iter().any(|w| subject(w))
            && tokens
                .windows(2)
                .any(|w| matches!(w[0], "first" | "первые" | "первых") && number(w[1]).is_some()))
}
fn ordinal(text: &str) -> Option<usize> {
    let tokens = words(text);
    if let Some(id) = tokens.iter().find_map(|w| w.strip_prefix("option-")) {
        return id.parse().ok();
    }
    let index = tokens
        .iter()
        .position(|w| w.starts_with("вариант") || matches!(*w, "option" | "alternative"))?;
    tokens
        .get(index + 1)
        .and_then(|w| number(w))
        .or_else(|| tokens[..index].iter().rev().take(2).find_map(|w| number(w)))
}
fn analysis_ordinal(text: &str) -> Option<usize> {
    let tokens = words(text);
    let i = tokens
        .iter()
        .position(|w| matches!(*w, "analysis" | "расчёт" | "расчет" | "расчёта" | "расчета"))?;
    tokens
        .get(i + 1)
        .and_then(|w| number(w))
        .or_else(|| tokens[..i].iter().rev().take(2).find_map(|w| number(w)))
}

fn short_choice(text: &str) -> Option<usize> {
    if text.contains('?') {
        return None;
    }
    let tokens = words(text);
    let tokens = tokens.strip_prefix(&["the"]).unwrap_or(&tokens);
    match tokens {
        [n] => number(n),
        ["option" | "alternative" | "вариант", n] => number(n),
        [n, "option" | "alternative" | "вариант"] => number(n),
        _ => None,
    }
}
fn understood(text: &str, context: &AdviceContext) -> bool {
    let tokens = words(text);
    !text.contains('%')
        && !tokens.windows(3).any(|w| {
            number(w[0]).is_some() && matches!(w[1], "of" | "из") && number(w[2]).is_some()
        })
        && words(text).iter().all(|w| {
            number(w).is_some()
                || w.starts_with("option-")
                    && w.strip_prefix("option-")
                        .is_some_and(|n| n.parse::<usize>().is_ok())
                || context
                    .receipts
                    .iter()
                    .any(|r| r.analysis_id.to_lowercase() == *w)
                || matches!(
                    *w,
                    "apply"
                        | "примени"
                        | "применить"
                        | "установи"
                        | "please"
                        | "пожалуйста"
                        | "пока"
                        | "теперь"
                        | "now"
                        | "the"
                        | "a"
                        | "an"
                        | "this"
                        | "that"
                        | "these"
                        | "those"
                        | "my"
                        | "current"
                        | "selected"
                        | "calculated"
                        | "proposed"
                        | "from"
                        | "of"
                        | "in"
                        | "only"
                        | "just"
                        | "all"
                        | "whole"
                        | "full"
                        | "entire"
                        | "option"
                        | "alternative"
                        | "plan"
                        | "changes"
                        | "replacements"
                        | "replacement"
                        | "stage"
                        | "stages"
                        | "analysis"
                        | "with"
                        | "without"
                        | "no"
                        | "purchases"
                        | "purchase"
                        | "buying"
                        | "paid"
                        | "conversion"
                        | "conversions"
                        | "вариант"
                        | "варианта"
                        | "варианте"
                        | "замена"
                        | "замены"
                        | "замену"
                        | "замен"
                        | "этап"
                        | "этапа"
                        | "этапов"
                        | "этапы"
                        | "план"
                        | "плана"
                        | "расчёт"
                        | "расчет"
                        | "расчёта"
                        | "расчета"
                        | "из"
                        | "этот"
                        | "эти"
                        | "этого"
                        | "этой"
                        | "эту"
                        | "того"
                        | "выбранный"
                        | "предложенный"
                        | "только"
                        | "все"
                        | "всё"
                        | "целиком"
                        | "полностью"
                        | "первые"
                        | "первых"
                        | "первое"
                        | "без"
                        | "с"
                        | "со"
                        | "покупок"
                        | "покупки"
                        | "платной"
                        | "одной"
                        | "конверсией"
                        | "конверсии"
                        | "конверсию"
                        | "конверсий"
                        | "сменой"
                        | "смена"
                        | "стата"
                )
        })
}

fn clarify_count(ru: bool) -> TurnResult {
    TurnResult::answer(if ru {"Уточни целые этапы: применить все замены выбранного варианта или первые N замен? Дополнительные условия требуют новой примерки. Пока персонаж не изменён."}else{"Choose complete stages: apply the whole selected option or its first N replacements? Additional conditions need a new preview. The character is unchanged."}.into())
}

pub(crate) fn route(
    context: &AdviceContext,
    catalog: &Catalog,
    current: &Character,
    messages: &[ChatMessage],
    cancel: &AtomicBool,
) -> Option<Result<TurnResult, String>> {
    let latest = messages.last()?;
    let text = latest.content.trim().to_lowercase();
    let clicked = context.pending.as_ref().and_then(|p| {
        p.choices
            .iter()
            .find(|c| c.label.to_lowercase() == text)
            .or_else(|| p.choices.get(short_choice(&text)?.checked_sub(1)?))
            .map(|c| (p, c))
    });
    if !command(&text) && clicked.is_none() {
        return None;
    }
    let reference = [
        "option",
        "alternative",
        "вариант",
        "replacement",
        "замен",
        "этап",
        "stage",
        "plan",
        "план",
        "changes",
    ]
    .iter()
    .any(|w| text.contains(w));
    let bare = matches!(
        words(&text).as_slice(),
        ["apply" | "примени" | "применить"] | ["please", "apply"] | ["пожалуйста", "примени"]
    );
    let unsupported_quantity = ["half", "половин", "last ", "последн"]
        .iter()
        .any(|w| text.contains(w))
        || words(&text)
            .iter()
            .any(|w| number(w).is_some() || w.starts_with("перв"));
    if clicked.is_none() && !reference && !bare && !unsupported_quantity {
        return None;
    }
    if clicked.is_none()
        && !reference
        && [
            "stim",
            "стим",
            " id ",
            "аугмент",
            "augment",
            "шлем",
            "helmet",
        ]
        .iter()
        .any(|w| text.contains(w))
    {
        return None;
    }
    // Keep unrelated explicit item/build commands on their established routes.
    if context.receipts.is_empty()
        && ![
            "option",
            "alternative",
            "вариант",
            "replacement",
            "замен",
            "этап",
            "stage",
        ]
        .iter()
        .any(|w| text.contains(w))
    {
        return None;
    }
    Some((|| {
        cancelled(cancel)?;
        let ru = language::russian(messages);
        if context.receipts.is_empty() {
            return Ok(TurnResult::answer(if ru {"В этом чате нет рассчитанного варианта. Попроси примерку текущей экипировки."}else{"There is no calculated option in this chat. Ask for a preview of the current gear."}.into()));
        }
        if clicked.is_none() && (!understood(&text, context) || ambiguous_quantity(&text)) {
            return Ok(clarify_count(ru));
        }
        if clicked.is_none()
            && ([
                "half",
                "половин",
                "last ",
                "последн",
                "second replacement",
                "вторую замен",
                "второй этап",
                "except",
                "кроме",
                " but ",
                " но ",
                "instead",
            ]
            .iter()
            .any(|w| text.contains(w))
                || (!reference
                    && words(&text)
                        .iter()
                        .any(|w| number(w).is_some() || w.starts_with("перв"))))
        {
            return Ok(clarify_count(ru));
        }
        let (requested, by_stages) = clicked
            .map(|(p, _)| (p.count, p.stages))
            .unwrap_or_else(|| count(&text));
        let requested_analysis = analysis_ordinal(&text);
        if requested_analysis.is_some_and(|n| n == 0 || n > context.receipts.len()) {
            return Ok(TurnResult::answer(
                if ru {
                    "В этом чате нет расчёта с таким номером. Укажи показанный вариант."
                } else {
                    "There is no analysis with that number in this chat. Select a shown option."
                }
                .into(),
            ));
        }
        let explicit = context
            .receipts
            .iter()
            .find(|r| words(&text).contains(&r.analysis_id.to_lowercase().as_str()))
            .or_else(|| {
                analysis_ordinal(&text)
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|i| context.receipts.get(i))
            });
        let named_free = clicked.is_none()
            && [
                "without purchases",
                "no purchases",
                "без покупок",
                "without buying",
            ]
            .iter()
            .any(|w| text.contains(w));
        let named_conversion = clicked.is_none()
            && ["conversion", "конверс", "сменой стата", "смена стата"]
                .iter()
                .any(|w| text.contains(w));
        if clicked.is_none()
            && !named_free
            && words(&text)
                .iter()
                .any(|w| w.starts_with("purchase") || w.starts_with("покуп"))
        {
            return Ok(clarify_count(ru));
        }
        let conversion_count = if named_conversion
            && words(&text)
                .iter()
                .any(|w| matches!(*w, "without" | "no" | "без"))
        {
            Some(0)
        } else {
            let tokens = words(&text);
            tokens
                .iter()
                .position(|w| w.starts_with("conversion") || w.starts_with("конверс"))
                .and_then(|i| tokens[..i].iter().rev().take(2).find_map(|w| number(w)))
        };
        let mut choices = Vec::new();
        let receipts: Vec<_> = if let Some((_, choice)) = clicked {
            vec![context.find(Some(&choice.analysis_id))?]
        } else if let Some(r) = explicit {
            vec![r]
        } else if named_free || named_conversion {
            context.receipts.iter().collect()
        } else if let Some((id, _)) = &context.focus {
            vec![context.find(Some(id))?]
        } else {
            vec![context.find(None)?]
        };
        for receipt in receipts {
            for (i, option) in receipt.options().iter().enumerate() {
                let option_id = format!("option-{}", i + 1);
                if !option.reached || option.stages.is_empty() {
                    continue;
                }
                if clicked.is_some_and(|(_, c)| c.option_id != option_id) {
                    continue;
                }
                if clicked.is_none() {
                    if let Some(n) = ordinal(&text) {
                        if n != i + 1 {
                            continue;
                        }
                    } else if !named_free && !named_conversion && explicit.is_none() {
                        if let Some((id, selected)) = &context.focus {
                            if *id == receipt.analysis_id && *selected != option_id {
                                continue;
                            }
                        }
                    }
                }
                if named_free && option.purchases != 0 {
                    continue;
                }
                if named_conversion
                    && conversion_count
                        .map_or(option.stat_changes == 0, |n| option.stat_changes != n)
                {
                    continue;
                }
                let n = context
                    .receipts
                    .iter()
                    .position(|r| r.analysis_id == receipt.analysis_id)
                    .unwrap()
                    + 1;
                let label = if ru {
                    format!(
                        "Расчёт {n}, вариант {}: покупок {}, конверсий {}",
                        i + 1,
                        option.purchases,
                        option.stat_changes
                    )
                } else {
                    format!(
                        "Analysis {n}, option {}: {} purchases, {} conversions",
                        i + 1,
                        option.purchases,
                        option.stat_changes
                    )
                };
                choices.push(Choice {
                    label,
                    analysis_id: receipt.analysis_id.clone(),
                    option_id,
                });
            }
        }
        if choices.len() != 1 {
            if choices.is_empty() {
                return Ok(TurnResult::answer(if ru {"Не найден подходящий рассчитанный вариант. Укажи расчёт и вариант или попроси новую примерку."}else{"No matching calculated option was found. Name the analysis and option, or ask for a new preview."}.into()));
            }
            return Ok(choose(choices, requested, by_stages, ru));
        }
        let selected = &choices[0];
        let receipt = context.find(Some(&selected.analysis_id))?;
        let (index, option) = receipt.option(&selected.option_id)?;
        let boundaries: Vec<usize> = match &receipt.analysis {
            AdviceAnalysis::Augments(a) => a.options[index].safe_prefix_replacements.clone(),
            AdviceAnalysis::Gear(_) => {
                let mut n = 0;
                option
                    .stages
                    .iter()
                    .map(|s| {
                        n += s
                            .actions
                            .iter()
                            .filter(|a| {
                                !matches!(
                                    a,
                                    AdviceAction::SetBuffs { .. }
                                        | AdviceAction::ExtractModule { .. }
                                )
                            })
                            .count();
                        n
                    })
                    .collect()
            }
        };
        let stages = match requested {
            None => option.stages.len(),
            Some(n) if by_stages && n > 0 && n <= option.stages.len() => n,
            Some(n) if !by_stages && n > 0 => match boundaries.iter().position(|v| *v == n) {
                Some(i) => i + 1,
                None => return Ok(unsafe_prefix(catalog, receipt, option, n, &boundaries, ru)),
            },
            _ => {
                return Ok(TurnResult::answer(
                    if ru {
                        "Укажи положительное число целых этапов из показанного плана."
                    } else {
                        "Choose a positive number of complete stages from the shown plan."
                    }
                    .into(),
                ))
            }
        };
        let after = match replay_stages(catalog, current, option, stages) {
            Ok(after) => after,
            Err(_) => return refresh(context, catalog, current, receipt, cancel, ru),
        };
        cancelled(cancel)?;
        let stage = &option.stages[stages - 1];
        let replacements = boundaries[stages - 1];
        let slots: Vec<_> = option.stages[..stages]
            .iter()
            .flat_map(|s| s.changed_slots.iter().copied())
            .collect();
        let labels = super::super::summary_slot_labels(ru);
        let mut unique = std::collections::BTreeSet::new();
        let names = slots
            .iter()
            .filter(|s| unique.insert(**s))
            .map(|&s| {
                let gear = after.equipment[s]
                    .and_then(|o| catalog.items.get(o.item))
                    .map(|i| i.name.as_str())
                    .unwrap_or("?");
                let modules = after.equipment[s]
                    .and_then(|o| after.modifications.get(&o.id))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|m| catalog.items.get(m.item))
                    .filter(|i| i.category == "augment")
                    .map(|i| i.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "{}: {gear}{}",
                    labels[s],
                    if modules.is_empty() {
                        String::new()
                    } else {
                        format!(" / {modules}")
                    }
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let text = if ru {
            format!("Применяю вариант {}: {names}. Замен {}, покупок {}, стоимость {} кредитов. Точность {}, алакрити {}, крит {}.",index+1,replacements,stage.purchases,stage.cost,stage.stats.buffed_accuracy,stage.stats.alacrity,stage.stats.buffed_critical)
        } else {
            format!("Applying option {}: {names}. {} replacements, {} purchases, {} credits. Accuracy {}, alacrity {}, critical {}.",index+1,replacements,stage.purchases,stage.cost,stage.stats.buffed_accuracy,stage.stats.alacrity,stage.stats.buffed_critical)
        };
        let facts = json!([{"action":"gear_advice","analysis_id":receipt.analysis_id,"option_id":selected.option_id,"stages":stages,"replacements":replacements,"purchases":stage.purchases,"cost":stage.cost,"slots":slots}]);
        Ok(TurnResult {
            character: Some(after.clone()),
            reports: vec![ToolReport {
                tool: "apply_gear_advice".into(),
                arguments: json!({"request":receipt.order().request,"order":receipt.order()}),
                result: json!({"source":"calculator","simulation":false,"analysis_id":receipt.analysis_id,"option_id":selected.option_id,"stages":stages,"replacements":replacements,"purchases":stage.purchases,"cost":stage.cost,"character":game_tools::snapshot(catalog,&after),"after":after,"facts":facts}),
            }],
            ..TurnResult::answer(text)
        })
    })())
}

fn choose(choices: Vec<Choice>, count: Option<usize>, stages: bool, ru: bool) -> TurnResult {
    let choices: Vec<_> = choices.into_iter().take(6).collect();
    let question = if ru {
        "Какой рассчитанный вариант применить?"
    } else {
        "Which calculated option should I apply?"
    }
    .to_owned();
    let pending = Pending {
        count,
        stages,
        choices,
    };
    let mut reply = clarification::builtin(
        question.clone(),
        pending.choices.iter().map(|c| c.label.clone()).collect(),
    );
    reply.reports.push(ToolReport {
        tool: "gear_advice_selection".into(),
        arguments: json!({}),
        result: json!({"question":question,"pending":pending}),
    });
    reply
}
fn unsafe_prefix(
    catalog: &Catalog,
    r: &AdviceReceipt,
    o: &AdviceOption,
    n: usize,
    boundaries: &[usize],
    ru: bool,
) -> TurnResult {
    let actions: Vec<_> = o
        .stages
        .iter()
        .flat_map(|s| s.actions.iter().cloned())
        .filter(|a| !matches!(a, AdviceAction::SetBuffs { .. }))
        .take(n)
        .collect();
    let deficit = build_advice_option(catalog, &r.baseline, &o.order, &actions).ok();
    let next = boundaries.iter().copied().find(|v| *v > n);
    let details = deficit
        .map(|o| {
            if ru {
                format!(
                    "точность {}, алакрити {}, щит {}",
                    o.accuracy_shortfall, o.alacrity_shortfall, o.shield_shortfall
                )
            } else {
                format!(
                    "accuracy {}, alacrity {}, shield {}",
                    o.accuracy_shortfall, o.alacrity_shortfall, o.shield_shortfall
                )
            }
        })
        .unwrap_or_else(|| {
            if ru {
                "префикс не подтверждён расчётом"
            } else {
                "this prefix has not been verified"
            }
            .into()
        });
    let next = next
        .map(|n| n.to_string())
        .unwrap_or_else(|| if ru { "нет" } else { "none" }.into());
    TurnResult::answer(if ru {
        format!("После {n} замен нет безопасной границы этапа. Дефицит: {details}. Следующая целая группа: {next} замен. Персонаж не изменён; подтверди целую группу отдельно.")
    } else {
        format!("There is no safe stage boundary after {n} replacements. Shortfalls: {details}. Next complete group: {next} replacements. The character is unchanged; confirm the whole group separately.")
    })
}
fn refresh(
    context: &AdviceContext,
    catalog: &Catalog,
    current: &Character,
    r: &AdviceReceipt,
    cancel: &AtomicBool,
    ru: bool,
) -> Result<TurnResult, String> {
    if current.equipment.iter().all(Option::is_none) {
        return Ok(TurnResult::answer(if ru {"Текущий персонаж отличается от сохранённой примерки и не одет. Загрузи нужный билд или надень вещи, затем попроси новый расчёт."}else{"The active character differs from the saved preview and has no equipped gear. Load the intended build or equip gear, then request a new calculation."}.into()));
    }
    let mut request = r.request.clone();
    if current.buffs != r.baseline.buffs {
        let order = match &mut request {
            AdviceOrder::Gear(o) => o,
            AdviceOrder::Augments(o) => &mut o.advice,
        };
        order.request.guild = Some(if current.buffs.guild_alacrity {
            GuildBonus::Alacrity
        } else if current.buffs.guild_critical {
            GuildBonus::Fortune
        } else {
            GuildBonus::None
        });
        order.request.stim = Some(if current.buffs.stim_accuracy {
            Stim::Proficient
        } else if current.buffs.stim_mastery {
            Stim::Versatile
        } else if current.buffs.stim_endurance {
            Stim::Fortitude
        } else {
            Stim::None
        });
    }
    let (tool, analysis) = match &request {
        AdviceOrder::Gear(order) => (
            "analyze_gear",
            AdviceAnalysis::Gear(analyze_gear(catalog, current, order, cancel)?),
        ),
        AdviceOrder::Augments(order) => (
            "plan_augments",
            AdviceAnalysis::Augments(plan_augments(catalog, current, order, cancel)?),
        ),
    };
    let fresh = AdviceReceipt {
        version: 1,
        analysis_id: format!(
            "{}/refresh-{}",
            context.turn_id.as_deref().unwrap_or("standalone"),
            context.receipts.len() + 1
        ),
        origin: AdviceOrigin::Equipped,
        baseline: current.clone(),
        request,
        analysis,
    };
    let facts = fresh.facts(catalog);
    let summary = evidence::explain(
        &fresh,
        &Default::default(),
        &Default::default(),
        catalog,
        current,
        ru,
    )?;
    Ok(TurnResult {
        reports: vec![ToolReport {
            tool: tool.into(),
            arguments: json!({}),
            result: json!({"source":"calculator","simulation":true,"facts":facts,"offer":fresh}),
        }],
        ..TurnResult::answer(format!(
            "{}\n{summary}",
            if ru {
                "Персонаж или расчёт изменились. Вот новая примерка; для применения нужна новая команда."
            } else {
                "The character or calculation changed. Here is a fresh preview; applying it requires a new command."
            }
        ))
    })
}
