use super::{
    cancelled, clarification, compact_build_inputs, exact_value_schema, grounded_source, language,
    ChatMessage, ModelBackend, ProgressEvent, ToolReport, TurnResult,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::AtomicBool,
};
use swtor_core::{
    alfe::{self, AccuracyGoal, BuildRequest, GcdTarget, GuildBonus, RefitResult},
    saves::{StoredTurn, TurnStatus},
    Catalog, Character, OwnedItem,
};

const PREVIEW: &str = "preview_current_refit";
const APPLY: &str = "apply_current_refit";
const ACCEPT: [&str; 2] = ["Apply changes", "Применить замены"];
const DECLINE: [&str; 2] = ["Keep current gear", "Оставить как есть"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Order {
    pub request: BuildRequest,
    pub locked: Vec<usize>,
    pub cheapest: bool,
}

// Only the app's completed preview report can carry an offer. The two
// snapshots are private SQLite data and are never added to model messages.
#[derive(Serialize, Deserialize)]
pub(crate) struct RefitOffer {
    order: Order,
    before: Character,
    after: Character,
    cost: u64,
    forecast: String,
    russian: bool,
}

fn decision(text: &str) -> Option<bool> {
    let text = text
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_lowercase();
    match text.as_str() {
        "применить замены"
        | "примени замены"
        | "примени предложенные замены"
        | "примени"
        | "да"
        | "apply changes"
        | "apply the changes"
        | "apply the proposed changes"
        | "apply"
        | "yes" => Some(true),
        "оставить как есть"
        | "оставь как есть"
        | "нет"
        | "отмена"
        | "keep current gear"
        | "keep my current gear"
        | "no"
        | "cancel" => Some(false),
        _ => None,
    }
}

pub(crate) fn pending_refit(turns: &[StoredTurn], latest: &str) -> Option<RefitOffer> {
    let index = turns.iter().position(|t| t.id == latest)?;
    decision(&turns[index].prompt)?;
    let previous = turns.get(index.checked_sub(1)?)?;
    if previous.status != TurnStatus::Done {
        return None;
    }
    let options = previous.reply_options();
    let reports: Vec<ToolReport> = serde_json::from_str(&previous.reports).ok()?;
    let report = reports.into_iter().find(|r| {
        r.tool == PREVIEW && r.result["reached"] == true && r.result["simulation"] == true
    })?;
    let offer: RefitOffer = serde_json::from_value(report.result.get("offer")?.clone()).ok()?;
    let locale = usize::from(offer.russian);
    (options == [ACCEPT[locale], DECLINE[locale]] && previous.answer.contains(&offer.forecast))
        .then_some(offer)
}

pub(crate) fn refit_choice(
    offer: Option<&RefitOffer>,
    catalog: &Catalog,
    current: &Character,
    messages: &[ChatMessage],
    cancel: &AtomicBool,
) -> Option<Result<TurnResult, String>> {
    let latest = messages.last().filter(|m| m.role == "user")?;
    let accept = decision(&latest.content)?;
    let Some(offer) = offer else {
        let label = latest
            .content
            .trim()
            .trim_end_matches(['.', '!'])
            .trim()
            .to_lowercase();
        return matches!(label.as_str(), "применить замены" | "примени замены" | "примени предложенные замены"
            | "apply changes" | "apply the changes" | "apply the proposed changes").then(|| {
            cancelled(cancel)?;
            Ok(TurnResult::answer(if language::russian(messages) {
                "Сначала попроси новый расчёт замен для текущей экипировки. Его можно будет применить прямо под ответом."
            } else {
                "Ask for a fresh upgrade preview for your current gear. You can apply it from that reply."
            }.into()))
        });
    };
    Some((|| {
        cancelled(cancel)?;
        let russian = language::russian(messages);
        if !accept {
            return Ok(TurnResult::answer(
                if russian {
                    "Оставляю текущую экипировку."
                } else {
                    "Keeping your current gear."
                }
                .into(),
            ));
        }
        let stale = || {
            TurnResult::answer(if russian {
            "Персонаж или данные расчёта изменились. Попроси меня заново подобрать замены для текущей экипировки."
        } else {
            "The character or calculation data changed. Ask me to check the current gear again."
        }.into())
        };
        if current != &offer.before {
            return Ok(stale());
        }
        // Re-run the calculator with its current catalog. Edited, obsolete or
        // incompatible saved results can never replace a live character.
        let result = alfe::refit(
            catalog,
            current,
            &offer.order.request,
            &offer.order.locked,
            offer.order.cheapest,
            cancel,
        )?;
        if !result.reached
            || result.character != offer.after
            || result.cost != offer.cost
            || describe(catalog, current, &offer.order, &result, offer.russian) != offer.forecast
        {
            return Ok(stale());
        }
        cancelled(cancel)?;
        let text = describe(catalog, current, &offer.order, &result, russian);
        let report = report(catalog, &offer.order, &result, false, json!("confirmed_preview"));
        Ok(TurnResult {
            character: Some(result.character),
            reports: vec![report],
            ..TurnResult::answer(text)
        })
    })())
}

pub(super) fn run(
    backend: &mut impl ModelBackend,
    catalog: &Catalog,
    current: &Character,
    conversation: &[ChatMessage],
    order: Order,
    apply: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(ProgressEvent),
) -> Result<TurnResult, String> {
    let ru = language::russian(conversation);
    let tool = if apply { APPLY } else { PREVIEW };
    progress(ProgressEvent(format!("Alfe: {tool}")));
    let mut args = compact_build_inputs(&order.request);
    if !order.locked.is_empty() {
        args["locked_slots"] = json!(order.locked);
    }
    args["priority"] = json!(if order.cheapest {
        "lowest_cost"
    } else {
        "fewest_changes"
    });
    let schema = json!({"type":"function","function":{"name":tool,
        "description":"Pass the resolved inputs to the SWTOR calculator to improve the current character. Locked slots keep their exact equipment and sockets.",
        "parameters":exact_value_schema(&args)}});
    let messages = [
        super::system_message(format!("Call {tool} with the exact typed inputs in its schema: {args}.")),
        json!({"role":"user","content":conversation.last().map(|m|m.content.as_str()).unwrap_or_default()}),
    ];
    let source = grounded_source(backend, &messages, &schema, &args, cancel)?;
    let result = alfe::refit(
        catalog,
        current,
        &order.request,
        &order.locked,
        order.cheapest,
        cancel,
    )?;
    cancelled(cancel)?;
    let forecast = describe(catalog, current, &order, &result, ru);
    let change = result.reached && result.character != *current;
    let mut report = report(catalog, &order, &result, !apply || !result.reached, json!(source));
    if matches!(source, super::GroundedSource::ModelToolCall) {
        report.arguments["tool_arguments"] = args;
    }
    let mut reply = TurnResult::answer(source.reply(forecast.clone(), ru));
    if change && !apply {
        let locale = usize::from(ru);
        report.result["offer"] = json!(RefitOffer {
            order,
            before: current.clone(),
            after: result.character,
            cost: result.cost,
            forecast,
            russian: ru
        });
        reply.text.push_str(if ru {
            "\n\nПрименить предложенные замены в калькуляторе?"
        } else {
            "\n\nApply the proposed changes in the calculator?"
        });
        reply = clarification::builtin(
            reply.text,
            vec![ACCEPT[locale].into(), DECLINE[locale].into()],
        );
    } else if change {
        reply.character = Some(result.character);
    }
    reply.reports.insert(0, report);
    Ok(reply)
}

fn report(catalog: &Catalog, order: &Order, result: &RefitResult, simulation: bool, source: Value) -> ToolReport {
    let mut report = ToolReport {
        tool: if simulation { PREVIEW } else { APPLY }.into(),
        arguments: json!({"request":order.request,"locked_slots":order.locked,"cheapest":order.cheapest}),
        result: json!({"source":source,"simulation":simulation,"reached":result.reached,"cost":result.cost,
            "search_complete":result.search_complete,"search_scope":result.search_scope,"inspected_states":result.inspected_states,
            "diagnostics":result.diagnostics, "facts":[{"action":"refit","detail":order.request.discipline}]}),
    };
    if !simulation && result.reached {
        report.result["character"] = super::game_tools::snapshot(catalog, &result.character);
    }
    report
}

fn describe(
    catalog: &Catalog,
    current: &Character,
    order: &Order,
    result: &RefitResult,
    ru: bool,
) -> String {
    let choose = |russian, english| if ru { russian } else { english };
    let profile = alfe::resolve_discipline(&order.request.discipline)
        .expect("refit validated the discipline");
    let after = &result.character;
    let slots = super::summary_slot_labels(ru);
    let mut lines = vec![format!(
        "{} · {}",
        profile.name,
        choose("Досборка текущего персонажа", "Current gear refit")
    )];
    if result.reached && after == current {
        lines.push(
            choose(
                "Текущая экипировка уже достигает целей.",
                "Your current gear already meets the targets.",
            )
            .into(),
        );
    } else if !result.reached {
        lines.push(choose("Среди проверенных вариантов цели не достигнуты. Ближайший результат показан для сравнения.",
            "None of the checked options met every target. The closest result is shown for comparison.").into());
    }
    if !order.locked.is_empty() {
        let names = order
            .locked
            .iter()
            .map(|&s| {
                current.equipment[s].map_or_else(
                    || slots[s].to_owned(),
                    |o| format!("{} ({})", slots[s], catalog.items[o.item].name),
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "{} — {names}",
            choose("Закреплённые слоты", "Locked slots")
        ));
    }
    lines.push(format!(
        "{} — {} {}. {} — {}.",
        choose("Покупки", "Purchases"),
        result.cost,
        choose("кр", "credits"),
        choose("Изменено слотов", "Changed slots"),
        result.changed_slots.len()
    ));
    if !result.search_complete {
        lines.push(
            choose(
                "Поиск ограничен. Показан лучший найденный вариант по заданным условиям.",
                "The search was bounded. This is the best option found for your constraints.",
            )
            .into(),
        );
    }
    if order.cheapest || !result.reached {
        let tier = order
            .request
            .rating
            .unwrap_or_else(|| alfe::build_defaults().target_rating);
        let scope = if order.request.rating.is_some() {
            choose(
                "Новую экипировку подбираю по указанному рейтингу",
                "New gear uses the requested rating",
            )
        } else {
            choose(
                "Для покупок беру старший доступный рейтинг в каждой категории до",
                "Purchases use the highest available tier in each category up to",
            )
        };
        let augs = match order.request.augments {
            alfe::Augments::Lowest => choose(
                "новые аугменты — младшего рейтинга",
                "new augments use the lowest tier",
            )
            .into(),
            alfe::Augments::Rating(n) => {
                format!("{} {n}", choose("рейтинг аугментов", "augment rating"))
            }
            alfe::Augments::Split([first, second]) => {
                if ru {
                    format!("аугменты рейтингов {first} и {second} поровну")
                } else {
                    format!("augments split evenly between ratings {first} and {second}")
                }
            }
            alfe::Augments::None => choose("без аугментов", "without augments").into(),
        };
        lines.push(format!("{scope} {tier}, {augs}."));
    }
    equipment_changes(&mut lines, catalog, current, result, ru);
    append_stats(&mut lines, catalog, current, order, result, ru);
    if !result.reached {
        if current.balance == 0 {
            lines.push(
                choose(
                    "Баланс равен нулю. Доступны только уже купленные предметы.",
                    "Your balance is zero. Only owned items are available.",
                )
                .into(),
            );
        } else if result.funds_rejections > 0 {
            lines.push(
                choose(
                    "На часть проверенных покупок не хватило кредитов.",
                    "Some purchases exceeded your available credits.",
                )
                .into(),
            );
        }
        if result.capacity_rejections > 0 {
            lines.push(
                choose(
                    "Для части замен требовалось свободное место в сумке.",
                    "Some changes needed more free space in your bag.",
                )
                .into(),
            );
        }
    }
    lines.join("\n")
}

fn equipment_changes(
    lines: &mut Vec<String>,
    catalog: &Catalog,
    current: &Character,
    result: &RefitResult,
    ru: bool,
) {
    let choose = |russian, english| if ru { russian } else { english };
    let after = &result.character;
    let slots = super::summary_slot_labels(ru);
    let name = |owned: Option<OwnedItem>| {
        owned.map_or(choose("пусто", "empty"), |o| {
            catalog.items[o.item].name.as_str()
        })
    };
    for &slot in &result.changed_slots {
        let (old, new) = (current.equipment[slot], after.equipment[slot]);
        if old != new {
            lines.push(format!("{} · {} → {}", slots[slot], name(old), name(new)));
        }
        let sockets = |who: &Character, item: Option<OwnedItem>| {
            item.and_then(|o| who.modifications.get(&o.id))
                .cloned()
                .unwrap_or_default()
        };
        let old_mods = sockets(current, old);
        let new_mods = sockets(after, new);
        // Shells may use different socket layouts. Compare components by
        // category rather than e.g. treating armoring as a replacement augment.
        let components = |item: Option<OwnedItem>| {
            item.map_or(&[][..], |o| catalog.items[o.item].components.as_slice())
        };
        let categories: BTreeSet<_> = components(old).iter().chain(components(new)).collect();
        for category in categories {
            let installed = |item, mods: &[Option<OwnedItem>]| {
                components(item)
                    .iter()
                    .position(|c| c == category)
                    .and_then(|index| mods.get(index).copied().flatten())
            };
            let old_mod = installed(old, &old_mods);
            let new_mod = installed(new, &new_mods);
            if old_mod != new_mod {
                lines.push(format!(
                    "{} · {} → {}",
                    slots[slot],
                    name(old_mod),
                    name(new_mod)
                ));
            }
        }
    }
    let owned_ids: BTreeSet<_> = all_items(current).map(|o| o.id).collect();
    let mut bought = BTreeMap::<usize, usize>::new();
    for item in all_items(after).filter(|o| !owned_ids.contains(&o.id)) {
        *bought.entry(item.item).or_default() += 1;
    }
    for (index, count) in bought {
        let item = &catalog.items[index];
        let conversion = if item.kalikoran_stat_change().is_some() {
            choose(" · нужна платная смена стата", " · requires a paid stat change")
        } else { "" };
        lines.push(format!(
            "{} {} × {count} · {} {}{conversion}",
            choose("К покупке", "To buy"),
            item.name,
            item.price * count as u64,
            choose("кр.", "credits")
        ));
    }
    for (i, key) in [
        (9, "stim_accuracy"),
        (10, "stim_mastery"),
        (11, "stim_endurance"),
        (14, "discipline_alacrity"),
        (15, "discipline_accuracy"),
        (16, "guild_alacrity"),
        (17, "guild_critical"),
    ] {
        let old = current.buffs.active(i);
        let new = after.buffs.active(i);
        if old != new {
            let state = if new {
                choose("Включить", "Enable")
            } else {
                choose("Отключить", "Disable")
            };
            lines.push(format!("{state} · {}", super::summary_buff_label(key, ru)));
        }
    }
}

fn append_stats(
    lines: &mut Vec<String>,
    catalog: &Catalog,
    current: &Character,
    order: &Order,
    result: &RefitResult,
    ru: bool,
) {
    let choose = |russian, english| if ru { russian } else { english };
    let profile = alfe::resolve_discipline(&order.request.discipline)
        .expect("refit validated the discipline");
    let before_stats = current.stats(catalog);
    let after = &result.character;
    let stats = &result.stats;
    let mut full = order.request.clone();
    full.slots = None;
    lines.push(String::new());
    for (label, old, new) in [
        (
            choose("Точность", "Accuracy"),
            before_stats.buffed_accuracy,
            stats.buffed_accuracy,
        ),
        (
            choose("Алакрити", "Alacrity"),
            before_stats.alacrity,
            stats.alacrity,
        ),
        (
            choose("Крит", "Critical rating"),
            before_stats.buffed_critical,
            stats.buffed_critical,
        ),
    ] {
        lines.push(format!("{label} · {old} → {new}"));
    }
    if profile.role == alfe::Role::Tank || full.shield_goal.is_some() {
        lines.push(format!(
            "{} · {} → {}. {} · {} → {}.",
            choose("Щит", "Shield"),
            before_stats.shield,
            stats.shield,
            choose("Поглощение", "Absorb"),
            before_stats.absorb,
            stats.absorb
        ));
    }
    if let Some(target) = full.shield_goal {
        lines.push(format!(
            "{} · {target}",
            choose("Цель щита", "Shield target")
        ));
    }
    let guild = if after.buffs.guild_alacrity {
        GuildBonus::Alacrity
    } else if after.buffs.guild_critical {
        GuildBonus::Fortune
    } else {
        GuildBonus::None
    };
    if profile.role == alfe::Role::Damage || full.accuracy_goal.is_some() {
        let goal = match full.accuracy_target_with_buffs(&profile, &after.buffs) {
            AccuracyGoal::Rating(n) => format!("{n}"),
            AccuracyGoal::Percent(n) => format!("{n:.2}%"),
        };
        lines.push(format!(
            "{} · {goal}. {} · {:.2}% → {:.2}%.",
            choose("Цель точности", "Accuracy target"),
            choose("Общая точность", "Total accuracy"),
            before_stats.accuracy_white_percent,
            stats.accuracy_white_percent
        ));
    }
    let target = full
        .alacrity_target(&profile, guild)
        .expect("refit validated the target");
    if let Some(windows) = super::reply_text::lightning_windows(&full, &after.buffs, ru) {
        lines.push(windows);
        if target > full.base_gcd_floor(&after.buffs) {
            lines.push(format!("{} · {target}", choose("Цель алакрити", "Alacrity target")));
        }
    } else if let Some(gcd) = full.gcd_target(&profile) {
        let seconds = match gcd {
            GcdTarget::Standard => choose("1,4 с", "1.4s"),
            GcdTarget::Fast => choose("1,3 с", "1.3s"),
        };
        lines.push(format!(
            "{} {seconds} · {} {target}",
            choose("ГКД", "GCD"),
            choose("порог алакрити", "alacrity target")
        ));
    } else if target > 0 {
        lines.push(format!(
            "{} · {target}",
            choose("Цель алакрити", "Alacrity target")
        ));
    }
    if result.accuracy_shortfall > 0.0 {
        let amount = match full.accuracy_target_with_buffs(&profile, &after.buffs) {
            AccuracyGoal::Rating(_) => format!("{:.0}", result.accuracy_shortfall),
            AccuracyGoal::Percent(_) => format!(
                "{:.3} {}",
                result.accuracy_shortfall,
                choose("п. п.", "percentage points")
            ),
        };
        lines.push(format!(
            "{} · {amount}",
            choose("Не хватает точности", "Missing accuracy")
        ));
    }
    for (missing, label) in [
        (
            result.alacrity_shortfall,
            choose("Не хватает алакрити", "Missing alacrity"),
        ),
        (
            result.shield_shortfall,
            choose("Не хватает щита", "Missing shield rating"),
        ),
    ] {
        if missing > 0 {
            lines.push(format!("{label} · {missing}"));
        }
    }
    if !result.reached && result.constraint_violations > 0 {
        lines.push(format!(
            "{} · {}",
            choose(
                "Невыполненные условия по экипировке",
                "Unmet gear constraints"
            ),
            result.constraint_violations
        ));
    }
}

fn all_items(c: &Character) -> impl Iterator<Item = &OwnedItem> {
    c.inventory
        .iter()
        .chain(&c.equipment)
        .flatten()
        .chain(c.modifications.values().flatten().flatten())
}
