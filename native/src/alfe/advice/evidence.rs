use super::*;
use swtor_core::Stats;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Selection {
    pub analysis_id: Option<String>,
    pub option_id: Option<String>,
    pub other_analysis_id: Option<String>,
    pub other_option_id: Option<String>,
    pub view: String,
    pub stat: Option<String>,
    pub stage: Option<usize>,
    pub slots: Option<Vec<usize>>,
}
fn stats(s: &Stats) -> Value {
    json!({"accuracy":s.buffed_accuracy,"accuracy_percent":s.accuracy_yellow_percent,"alacrity":s.alacrity,"critical":s.buffed_critical})
}
fn base(r: &AdviceReceipt) -> (&Stats, &AdviceGoals, bool, &str, &[String]) {
    match &r.analysis {
        AdviceAnalysis::Gear(a) => (
            &a.baseline_stats,
            &a.goals,
            a.search_complete,
            &a.search_scope,
            &a.diagnostics,
        ),
        AdviceAnalysis::Augments(a) => (
            &a.baseline_stats,
            &a.goals,
            a.search_complete,
            &a.search_scope,
            &a.diagnostics,
        ),
    }
}
fn slots(slots: &[usize], ru: bool) -> String {
    let labels = super::super::summary_slot_labels(ru);
    slots
        .iter()
        .map(|&s| labels.get(s).copied().unwrap_or("?"))
        .collect::<Vec<_>>()
        .join(", ")
}
pub(super) fn facts(r: &AdviceReceipt, catalog: &Catalog) -> Value {
    let (baseline, goals, complete, scope, diagnostics) = base(r);
    let options: Vec<_> = r.options().iter().enumerate().map(|(i,o)| {
        let stages: Vec<_> = o.stages.iter().enumerate().map(|(n,s)| {
            let previous = n.checked_sub(1).map(|p| &o.stages[p].stats).unwrap_or(baseline);
            json!({"stage":n+1,"slots":s.changed_slots,"stats":stats(&s.stats),"marginal_critical":s.stats.buffed_critical-previous.buffed_critical,"cost":s.cost,"purchases":s.purchases})
        }).collect();
        let changes: Vec<_> = o.changed_slots.iter().map(|&slot| {
            let describe = |c: &Character| c.equipment[slot].map(|owned| {
                let modules: Vec<_> = c.modifications.get(&owned.id).into_iter().flatten().enumerate().filter_map(|(socket,m)| m.map(|m|json!({"socket":socket,"item":m.item,"name":catalog.items[m.item].name,"rating":catalog.items[m.item].rating}))).collect();
                json!({"item":owned.item,"name":catalog.items[owned.item].name,"modules":modules})
            });
            json!({"slot":slot,"before":describe(&r.baseline),"after":describe(&o.character)})
        }).collect();
        let mut f = json!({"option_id":format!("option-{}",i+1),"kind":o.kind,"stats":stats(&o.stats),"critical_gain":o.stats.buffed_critical-baseline.buffed_critical,
            "changed_slots":o.changed_slots,"changes":changes,"cost":o.cost,"purchases":o.purchases,"stat_changes":o.stat_changes,"reached":o.reached,
            "accuracy_shortfall":o.accuracy_shortfall,"alacrity_shortfall":o.alacrity_shortfall,"shield_shortfall":o.shield_shortfall,"stages":stages});
        if let AdviceAnalysis::Augments(a) = &r.analysis {
            let o = &a.options[i];
            f["replacements"] = json!(o.replacements); f["owned_installations"] = json!(o.owned_installations); f["safe_prefix_replacements"] = json!(o.safe_prefix_replacements);
        }
        f
    }).collect();
    let mut facts = json!({"analysis_id":r.analysis_id,"origin":r.origin,"discipline":r.order().request.discipline,"request":r.request,"baseline":stats(baseline),"goals":goals,
        "actual_alacrity_surplus":baseline.alacrity-goals.base_alacrity,"options":options,"search_complete":complete,"search_scope":scope,"diagnostics":diagnostics});
    let mut assumptions = serde_json::Map::new();
    if r.order().request.dps_priority.is_none() {
        assumptions.insert("dps_priority".into(), json!("accuracy"));
    }
    if r.order().request.alacrity_reserve.is_none() {
        assumptions.insert("alacrity_reserve".into(), json!("none"));
    }
    facts["assumptions"] = Value::Object(assumptions);
    if let AdviceAnalysis::Gear(a) = &r.analysis {
        facts["contributions"] = json!(a.contributions.iter().map(|c|json!({"slot":c.slot,"name":catalog.items[c.owned.item].name,"item":c.item_stats,"sockets":c.sockets.iter().map(|m|json!({"socket":m.socket,"category":m.category,"stats":m.stats})).collect::<Vec<_>>(),"total":c.total})).collect::<Vec<_>>());
    }
    if let AdviceOrder::Augments(a) = &r.request {
        facts["quantity"] = json!(a.quantity);
        facts["target_rating"] = json!(a.target_rating);
    }
    facts
}
fn totals(s: &Stats, g: &AdviceGoals, ru: bool) -> String {
    let mut text = if ru {
        format!("Точность {:.2}% ({} рейтинга), алакрити {}, крит {}. Базовый порог алакрити {}; выбранный порог с запасом {}; фактический запас над базовым порогом {:+}.",s.accuracy_yellow_percent,s.buffed_accuracy,s.alacrity,s.buffed_critical,g.base_alacrity,g.alacrity_floor,s.alacrity-g.base_alacrity)
    } else {
        format!("Accuracy {:.2}% ({} rating), alacrity {}, critical {}. Base alacrity floor {}; selected floor including reserve {}; actual surplus above the base floor {:+}.",s.accuracy_yellow_percent,s.buffed_accuracy,s.alacrity,s.buffed_critical,g.base_alacrity,g.alacrity_floor,s.alacrity-g.base_alacrity)
    };
    text.push_str(&if ru {
        format!(
            " Цель ГКД: {} с.",
            g.gcd_windows
                .sustained
                .seconds
                .to_string()
                .replace('.', ",")
        )
    } else {
        format!(" GCD target: {}s.", g.gcd_windows.sustained.seconds)
    });
    if let Some(burst) = g.gcd_windows.burst {
        text.push_str(&if ru {
            format!(
                " Под временным бафом: {} с, порог {}.",
                burst.seconds.to_string().replace('.', ","),
                burst.floor
            )
        } else {
            format!(
                " During the combat buff: {}s, floor {}.",
                burst.seconds, burst.floor
            )
        });
    }
    text
}
fn option<'a>(r: &'a AdviceReceipt, id: Option<&str>) -> Result<(usize, &'a AdviceOption), String> {
    match id {
        Some(id) => r.option(id),
        None => {
            let all = r.options();
            if all.len() == 1 {
                Ok((0, all[0]))
            } else {
                Err(
                    "Several alternatives exist; select an option_id from the calculated facts"
                        .into(),
                )
            }
        }
    }
}
pub(super) fn explain(
    r: &AdviceReceipt,
    s: &Selection,
    context: &AdviceContext,
    catalog: &Catalog,
    current: &Character,
    ru: bool,
) -> Result<String, String> {
    let (baseline, goals, _, scope, diagnostics) = base(r);
    let mut text = match s.view.as_str() {
        "" | "summary" => {
            let mut t = totals(baseline, goals, ru);
            if r.order().request.dps_priority.is_none() {
                t.push_str(if ru {" Для сравнения принят приоритет точности; это допущение, а не сохранённый выбор игрока."}else{" The comparison assumes accuracy priority; this is an assumption, not a saved player choice."});
            }
            let options = r.options();
            if let Some((i, best)) = options
                .iter()
                .enumerate()
                .find(|(_, o)| !o.changed_slots.is_empty())
                .or_else(|| options.first().map(|o| (0, o)))
            {
                t.push_str(&format!("\n{}", describe_option(r, i, best, ru)));
            } else {
                t.push_str(if ru {
                    "\nВ проверенном поиске подходящих замен нет."
                } else {
                    "\nNo matching replacement was found in the checked search."
                });
            }
            if !diagnostics.is_empty() {
                t.push_str(if ru {
                    "\nЕсть ограничения поиска; отсутствие варианта не доказывает невозможность."
                } else {
                    "\nSearch limitations apply; no result does not prove impossibility."
                });
            }
            t
        }
        "contributions" => {
            let AdviceAnalysis::Gear(a) = &r.analysis else {
                return Err("Use analyze_gear to measure slot contributions".into());
            };
            let stat = s.stat.as_deref().unwrap_or("alacrity");
            if !matches!(stat, "alacrity" | "accuracy" | "critical") {
                return Err("Unknown stat".into());
            }
            let amount = |raw: &swtor_core::RawStats| match stat {
                "accuracy" => raw.accuracy,
                "critical" => raw.critical,
                _ => raw.alacrity,
            };
            let mut t = totals(baseline, goals, ru);
            for c in &a.contributions {
                if s.slots.as_ref().is_some_and(|v| !v.contains(&c.slot)) {
                    continue;
                }
                if amount(&c.total) == 0 {
                    continue;
                }
                let modules: i64 = c.sockets.iter().map(|m| amount(&m.stats)).sum();
                let stat_name = match (ru, stat) {
                    (true, "alacrity") => "алакрити",
                    (true, "accuracy") => "точности",
                    (true, "critical") => "крита",
                    _ => stat,
                };
                t.push_str(&if ru {
                    format!(
                        "\n{}: {} {} — предмет {}, модули {}.",
                        slots(&[c.slot], ru),
                        amount(&c.total),
                        stat_name,
                        amount(&c.item_stats),
                        modules
                    )
                } else {
                    format!(
                        "\n{}: {} {} — item {}, modules {}.",
                        slots(&[c.slot], ru),
                        amount(&c.total),
                        stat_name,
                        amount(&c.item_stats),
                        modules
                    )
                });
            }
            t
        }
        "option" => {
            let (i, o) = option(r, s.option_id.as_deref())?;
            describe_option(r, i, o, ru)
        }
        "comparison" => {
            let (i, o) = option(r, s.option_id.as_deref())?;
            let other = if let Some(id) = &s.other_analysis_id {
                context.find(Some(id))?
            } else {
                r
            };
            let (j, p) = option(other, s.other_option_id.as_deref())?;
            if r.baseline != other.baseline {
                return Err("These alternatives have different starting characters; compare each with its own baseline".into());
            }
            let mut t = if ru {
                format!("Вариант {} против {}: разница крита {:+}, алакрити {:+}, точности {:+}; покупок {:+}, платных конверсий {:+}.",i+1,j+1,o.stats.buffed_critical-p.stats.buffed_critical,o.stats.alacrity-p.stats.alacrity,o.stats.buffed_accuracy-p.stats.buffed_accuracy,o.purchases as i64-p.purchases as i64,o.stat_changes as i64-p.stat_changes as i64)
            } else {
                format!("Option {} versus {}: critical {:+}, alacrity {:+}, accuracy {:+}; purchases {:+}, paid conversions {:+}.",i+1,j+1,o.stats.buffed_critical-p.stats.buffed_critical,o.stats.alacrity-p.stats.alacrity,o.stats.buffed_accuracy-p.stats.buffed_accuracy,o.purchases as i64-p.purchases as i64,o.stat_changes as i64-p.stat_changes as i64)
            };
            if r.order() != other.order() {
                t.push_str(if ru {" Это сравнение проверенных результатов. Чтобы назвать одно условие причиной, нужно сравнение с изменением только этого условия."} else {" This compares checked outcomes. Attributing the difference to one condition requires a comparison changing only that condition."});
            }
            t
        }
        "stage" | "order" => {
            let (i, o) = option(r, s.option_id.as_deref())?;
            if s.view == "order" {
                return super::ordering::explain(catalog,r,o,s.slots.as_deref(),ru).map(|text|if r.baseline!=*current {format!("{}\n{text}",if ru {"Это сохранённый расчёт: текущий персонаж изменился."}else{"This is a historical calculation: the current character has changed."})}else{text});
            }
            let n = s
                .stage
                .unwrap_or(1)
                .checked_sub(1)
                .ok_or("Stages start at one")?;
            let stage = o
                .stages
                .get(n)
                .ok_or("Unknown or unsafe stage; use calculated safe stage boundaries")?;
            let previous = n
                .checked_sub(1)
                .map(|p| &o.stages[p].stats)
                .unwrap_or(baseline);
            if ru {
                format!("Вариант {}, этап {} ({}): дополнительно {:+} крита, {:+} алакрити и {:+} точности относительно предыдущего этапа. {}",i+1,n+1,slots(&stage.changed_slots,ru),stage.stats.buffed_critical-previous.buffed_critical,stage.stats.alacrity-previous.alacrity,stage.stats.buffed_accuracy-previous.buffed_accuracy,totals(&stage.stats,goals,ru))
            } else {
                format!("Option {}, stage {} ({}): adds {:+} critical, {:+} alacrity and {:+} accuracy over the previous stage. {}",i+1,n+1,slots(&stage.changed_slots,ru),stage.stats.buffed_critical-previous.buffed_critical,stage.stats.alacrity-previous.alacrity,stage.stats.buffed_accuracy-previous.buffed_accuracy,totals(&stage.stats,goals,ru))
            }
        }
        _ => return Err("Unknown explanation view".into()),
    };
    if r.baseline != *current {
        text = format!(
            "{}\n{text}",
            if ru {
                "Это сохранённый расчёт: текущий персонаж изменился."
            } else {
                "This is a historical calculation: the current character has changed."
            }
        );
    }
    if matches!(s.view.as_str(), "" | "summary" | "option" | "comparison") {
        text.push_str(if ru {
            "\nРезультат среди проверенных вариантов; глобальный оптимум не доказан."
        } else {
            "\nResult among the checked alternatives; a global optimum is not established."
        });
    }
    let _ = scope;
    Ok(text)
}
fn describe_option(r: &AdviceReceipt, i: usize, o: &AdviceOption, ru: bool) -> String {
    let (baseline, goals, _, _, _) = base(r);
    let mut text = if ru {
        format!("Вариант {} ({}): крит {:+}, покупок {}, платных конверсий {}, стоимость {} кредитов. {}",i+1,slots(&o.changed_slots,ru),o.stats.buffed_critical-baseline.buffed_critical,o.purchases,o.stat_changes,o.cost,totals(&o.stats,goals,ru))
    } else {
        format!(
            "Option {} ({}): critical {:+}, {} purchases, {} paid conversions, {} credits. {}",
            i + 1,
            slots(&o.changed_slots, ru),
            o.stats.buffed_critical - baseline.buffed_critical,
            o.purchases,
            o.stat_changes,
            o.cost,
            totals(&o.stats, goals, ru)
        )
    };
    if let AdviceAnalysis::Augments(a) = &r.analysis {
        let v = &a.options[i];
        text.push_str(&if ru {format!(" Установок {}, из имеющихся экземпляров {}; можно остановиться после такого числа замен: {:?}.",v.replacements,v.owned_installations,v.safe_prefix_replacements)} else {format!(" {} installations, {} from owned copies; valid stopping points after this many replacements: {:?}.",v.replacements,v.owned_installations,v.safe_prefix_replacements)});
    }
    if !o.reached {
        text.push_str(&if ru {format!(" Цели не достигнуты: дефицит точности {}, алакрити {}, щита {}. Этот вариант не предлагается к применению.",o.accuracy_shortfall,o.alacrity_shortfall,o.shield_shortfall)} else {format!(" Targets unmet: accuracy shortfall {}, alacrity {}, shield {}. This option is not offered for application.",o.accuracy_shortfall,o.alacrity_shortfall,o.shield_shortfall)});
    }
    text
}
