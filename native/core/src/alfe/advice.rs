//! Verified, bounded alternatives for the actual equipped character.
use super::*;
mod augments;
use crate::{Buffs, Catalog, Character, OwnedItem, RawStats, Stats};
pub use augments::*;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::BTreeSet,
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdviceRequest {
    pub request: BuildRequest,
    #[serde(default)]
    pub locked_slots: Vec<usize>,
    #[serde(default)]
    pub limits: AdviceLimits,
}
impl AdviceRequest {
    pub fn new(request: BuildRequest) -> Self {
        Self {
            request,
            locked_slots: Vec::new(),
            limits: AdviceLimits::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdviceLimits {
    pub max_purchases: usize,
    pub max_stat_changes: usize,
    pub max_edits: usize,
    pub max_states: usize,
    pub beam_width: usize,
}
impl Default for AdviceLimits {
    fn default() -> Self {
        Self {
            max_purchases: 14,
            max_stat_changes: 0,
            max_edits: 4,
            max_states: 8_000,
            beam_width: 48,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdviceKind {
    Current,
    OwnedOnly,
    StockPurchases,
    Conversions,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AdviceAction {
    SetBuffs {
        buffs: Buffs,
    },
    ReplaceGear {
        slot: usize,
        source: AdviceSource,
    },
    ReplaceModule {
        parent: OwnedItem,
        socket: usize,
        source: AdviceSource,
    },
    ExtractModule {
        parent: OwnedItem,
        socket: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SocketContribution {
    pub socket: usize,
    pub category: String,
    pub owned: Option<OwnedItem>,
    pub stats: RawStats,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlotContribution {
    pub slot: usize,
    pub owned: OwnedItem,
    pub item_stats: RawStats,
    pub sockets: Vec<SocketContribution>,
    pub total: RawStats,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdviceGoals {
    pub accuracy: AccuracyGoal,
    pub accuracy_floor: i64,
    pub gcd_windows: GcdWindows,
    pub base_alacrity: i64,
    pub alacrity_floor: i64,
    pub reserve: AlacrityReserve,
    pub shield_floor: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdviceStage {
    pub actions: Vec<AdviceAction>,
    pub changed_slots: Vec<usize>,
    pub stats: Stats,
    /// Costs and purchases accumulated from the original character.
    pub cost: u64,
    pub purchases: usize,
    pub stat_changes: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdviceOption {
    pub kind: AdviceKind,
    pub order: AdviceRequest,
    pub baseline: Character,
    pub character: Character,
    pub stats: Stats,
    pub changed_slots: Vec<usize>,
    pub cost: u64,
    pub purchases: usize,
    pub stat_changes: usize,
    pub reached: bool,
    pub accuracy_shortfall: f64,
    pub alacrity_shortfall: i64,
    pub shield_shortfall: i64,
    pub constraint_violations: usize,
    pub stages: Vec<AdviceStage>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GearAdvice {
    pub request: AdviceRequest,
    pub baseline: Character,
    pub baseline_stats: Stats,
    pub contributions: Vec<SlotContribution>,
    pub goals: AdviceGoals,
    pub options: Vec<AdviceOption>,
    pub search_complete: bool,
    pub inspected_states: usize,
    pub search_scope: String,
    pub funds_rejections: usize,
    pub capacity_rejections: usize,
    pub diagnostics: Vec<String>,
}

fn purchases(original: &Character, c: &Character) -> usize {
    (c.next_id - original.next_id) as usize
}
fn goals(search: &refit::Search<'_>, c: &Character) -> AdviceGoals {
    AdviceGoals {
        accuracy: search.accuracy,
        accuracy_floor: match search.accuracy {
            AccuracyGoal::Rating(r) => r,
            AccuracyGoal::Percent(p) => Stats::accuracy_rating_floor(p, &c.buffs),
        },
        gcd_windows: search.request.gcd_windows(&c.buffs),
        base_alacrity: search.request.base_gcd_floor(&c.buffs),
        alacrity_floor: search.alacrity,
        reserve: search
            .request
            .alacrity_reserve
            .unwrap_or(AlacrityReserve::None),
        shield_floor: search.shield,
    }
}

fn evaluate(search: &refit::Search<'_>, c: Character) -> refit::Candidate {
    let mut candidate = search.candidate(c);
    for (slot, owned) in candidate.character.equipment.iter().enumerate() {
        if let Some(owned) = owned {
            let item = &search.catalog.items[owned.item];
            if !refit::gear_compatible(item, slot, &search.profile, search.request)
                && !(search.request.modular.get(&slot) == Some(&owned.item)
                    && build::role_item(item, search.profile.role)
                    && build::slot_item(item, slot, search.profile.role, search.request)
                    && build::kalikoran_compatible(item, slot, &search.profile, search.request))
            {
                candidate.violations += 1;
            }
        }
    }
    // Advice applies the same whole-character floor and reserve policy even if
    // the set of editable slots is smaller than the complete equipment set.
    let stats = candidate.character.stats(search.catalog);
    if search.profile.role == Role::Damage
        && search.request.alacrity_reserve == Some(AlacrityReserve::Range150To200)
        && stats.alacrity - search.request.base_gcd_floor(&candidate.character.buffs) > 220
    {
        candidate.violations += 1;
    }
    // Percentage displays are rounded; use the mathematical integer floor.
    if search.profile.role == Role::Damage || search.request.accuracy_goal.is_some() {
        let floor = goals(search, &candidate.character).accuracy_floor;
        if stats.buffed_accuracy < floor && candidate.shortfall[0] == 0.0 {
            candidate.shortfall[0] = (floor - stats.buffed_accuracy) as f64;
        }
    }
    candidate
}

fn score(search: &refit::Search<'_>, c: &refit::Candidate) -> build::Score {
    let stats = c.character.stats(search.catalog);
    let mut full = search.request.clone();
    full.slots = None;
    // Advice always compares redistribution, including when ordinary refit
    // would correctly choose zero edits.
    if search.profile.role == Role::Damage && full.dps_priority.is_none() {
        full.dps_priority = Some(DpsPriority::Accuracy);
    }
    let goal = build::scoring_goal(
        search.accuracy,
        &full,
        search.profile.role,
        &c.character.buffs,
    );
    let accuracy = goal.signed_difference(&stats);
    build::score_interval(
        (accuracy, accuracy),
        (stats.alacrity.into(), stats.alacrity.into()),
        (stats.shield.into(), stats.shield.into()),
        search.profile.role,
        &Requirements {
            accuracy: 0,
            alacrity: search.alacrity,
            shield: search.shield,
        },
        build::dps_choices(&full, search.profile.role, &c.character.buffs),
    )
}

fn compare_stats(
    search: &refit::Search<'_>,
    a: &refit::Candidate,
    b: &refit::Candidate,
) -> Ordering {
    b.reached()
        .cmp(&a.reached())
        .then_with(|| a.violations.cmp(&b.violations))
        .then_with(|| {
            // Once both qualify, new paid conversions are a separate alternative.
            if a.reached() && b.reached() {
                a.stat_changes.cmp(&b.stat_changes)
            } else {
                Ordering::Equal
            }
        })
        .then_with(|| score(search, a).cmp(&score(search, b)))
        .then_with(|| {
            let a = a.character.stats(search.catalog);
            let b = b.character.stats(search.catalog);
            if search.profile.role == Role::Tank {
                b.raw.absorb.cmp(&a.raw.absorb)
            } else {
                b.buffed_critical.cmp(&a.buffed_critical)
            }
        })
}

fn compare(search: &refit::Search<'_>, a: &refit::Candidate, b: &refit::Candidate) -> Ordering {
    compare_stats(search, a, b)
        .then_with(|| a.cost.cmp(&b.cost))
        .then_with(|| a.touched.len().cmp(&b.touched.len()))
        .then_with(|| a.key.cmp(&b.key))
}

fn kind(original: &Character, c: &refit::Candidate) -> AdviceKind {
    if c.stat_changes > 0 {
        AdviceKind::Conversions
    } else if purchases(original, &c.character) > 0 {
        AdviceKind::StockPurchases
    } else if c.touched.is_empty() && c.character.buffs == original.buffs {
        AdviceKind::Current
    } else {
        AdviceKind::OwnedOnly
    }
}
fn within(order: &AdviceRequest, original: &Character, c: &refit::Candidate) -> bool {
    purchases(original, &c.character) <= order.limits.max_purchases
        && c.stat_changes <= order.limits.max_stat_changes
        && c.touched.iter().all(|slot| {
            !order.locked_slots.contains(slot)
                && order
                    .request
                    .slots
                    .as_ref()
                    .is_none_or(|slots| slots.contains(slot))
        })
}

/// Execute one recorded transaction on a private candidate. Callers must replay
/// complete validated stages, not arbitrary prefixes of a coupled stage.
fn apply_action(catalog: &Catalog, c: &mut Character, action: &AdviceAction) -> Result<(), String> {
    let source_valid = |source: &AdviceSource| match source {
        AdviceSource::Buy(index) => *index < catalog.items.len(),
        AdviceSource::Bound(parent, socket) => {
            parent.item < catalog.items.len()
                && *socket < catalog.items[parent.item].components.len()
        }
        AdviceSource::Bag(_) => true,
    };
    let result = match action {
        AdviceAction::SetBuffs { buffs } => {
            c.buffs = buffs.clone();
            Ok(())
        }
        AdviceAction::ReplaceGear { slot, source } if *slot < 14 && source_valid(source) => {
            refit::replace_gear(c, catalog, *slot, *source)
        }
        AdviceAction::ReplaceModule {
            parent,
            socket,
            source,
        } if parent.item < catalog.items.len()
            && *socket < catalog.items[parent.item].components.len()
            && source_valid(source) =>
        {
            refit::replace_module(c, catalog, *parent, *socket, *source)
        }
        AdviceAction::ExtractModule { parent, socket }
            if parent.item < catalog.items.len()
                && *socket < catalog.items[parent.item].components.len() =>
        {
            c.extract_modification(catalog, *parent, *socket)
                .map(|_| ())
        }
        _ => return Err("Invalid advice action".into()),
    };
    result.map_err(|error| format!("Advice transaction failed: {error:?}"))
}

/// Build stages from actual operations, joining unsafe prefixes to the next
/// boundary satisfying every mandatory target. Also used by augment planning.
pub fn build_advice_option(
    catalog: &Catalog,
    current: &Character,
    order: &AdviceRequest,
    actions: &[AdviceAction],
) -> Result<AdviceOption, String> {
    let (search, prepared) = refit::prepare(
        catalog,
        current,
        &order.request,
        &order.locked_slots,
        &AtomicBool::new(false),
    )?;
    let mut c = current.clone();
    let mut pending = Vec::new();
    let mut stages = Vec::new();
    let mut last = c.clone();
    let mut all = Vec::new();
    if prepared.buffs != current.buffs {
        all.push(AdviceAction::SetBuffs {
            buffs: prepared.buffs.clone(),
        });
    }
    all.extend_from_slice(actions);
    let edits = actions
        .iter()
        .filter(|a| !matches!(a, AdviceAction::SetBuffs { .. }))
        .count();
    if edits > order.limits.max_edits {
        return Err("Advice edit limit exceeded".into());
    }
    for action in all {
        apply_action(catalog, &mut c, &action)?;
        if c.buffs != prepared.buffs {
            return Err("Advice buffs differ from the confirmed request".into());
        }
        let candidate = evaluate(&search, c.clone());
        if !within(order, current, &candidate) {
            return Err("Advice limits or locked slots violated".into());
        }
        pending.push(action);
        if candidate.reached() {
            stages.push(AdviceStage {
                actions: std::mem::take(&mut pending),
                changed_slots: changed_slots(&last, &c),
                stats: c.stats(catalog),
                cost: current.balance - c.balance,
                purchases: purchases(current, &c),
                stat_changes: candidate.stat_changes,
            });
            last = c.clone();
        }
    }
    let candidate = evaluate(&search, c.clone());
    if !within(order, current, &candidate) {
        return Err("Advice limits or locked slots violated".into());
    }
    if !candidate.reached() {
        stages.clear();
    }
    Ok(AdviceOption {
        kind: kind(current, &candidate),
        order: order.clone(),
        baseline: current.clone(),
        character: c.clone(),
        stats: c.stats(catalog),
        changed_slots: candidate.touched.clone(),
        cost: candidate.cost,
        purchases: purchases(current, &c),
        stat_changes: candidate.stat_changes,
        reached: candidate.reached(),
        accuracy_shortfall: candidate.shortfall[0],
        alacrity_shortfall: candidate.shortfall[1] as i64,
        shield_shortfall: candidate.shortfall[2] as i64,
        constraint_violations: candidate.violations,
        stages,
    })
}

fn changed_slots(a: &Character, b: &Character) -> Vec<usize> {
    (0..14)
        .filter(|s| {
            a.equipment[*s] != b.equipment[*s]
                || a.equipment[*s]
                    .is_some_and(|o| a.modifications.get(&o.id) != b.modifications.get(&o.id))
        })
        .collect()
}

/// Replay only complete safe stages and reject stale identities, prices or
/// facts. The caller owns persistence and the final transaction boundary.
pub fn replay_stages(
    catalog: &Catalog,
    current: &Character,
    option: &AdviceOption,
    stages: usize,
) -> Result<Character, String> {
    if current != &option.baseline {
        return Err("Advice baseline changed; recalculate before applying".into());
    }
    if !option.reached || stages > option.stages.len() {
        return Err("Select complete applicable advice stages".into());
    }
    if option
        .stages
        .iter()
        .flat_map(|stage| &stage.actions)
        .filter(|action| !matches!(action, AdviceAction::SetBuffs { .. }))
        .count()
        > option.order.limits.max_edits
    {
        return Err("Advice edit limit exceeded".into());
    }
    let mut c = current.clone();
    let (search, prepared) = refit::prepare(
        catalog,
        current,
        &option.order.request,
        &option.order.locked_slots,
        &AtomicBool::new(false),
    )?;
    for stage in option.stages.iter().take(stages) {
        let previous = c.clone();
        for action in &stage.actions {
            apply_action(catalog, &mut c, action)?;
        }
        let candidate = evaluate(&search, c.clone());
        if !candidate.reached()
            || !within(&option.order, current, &candidate)
            || c.buffs != prepared.buffs
            || c.stats(catalog) != stage.stats
            || current.balance - c.balance != stage.cost
            || purchases(current, &c) != stage.purchases
            || candidate.stat_changes != stage.stat_changes
            || changed_slots(&previous, &c) != stage.changed_slots
        {
            return Err("Advice stage changed; recalculate before applying".into());
        }
    }
    if stages == option.stages.len() && c != option.character {
        return Err("Advice result changed; recalculate before applying".into());
    }
    Ok(c)
}

#[derive(Clone)]
struct Node {
    candidate: refit::Candidate,
    actions: Vec<AdviceAction>,
}

pub fn analyze_gear(
    catalog: &Catalog,
    current: &Character,
    order: &AdviceRequest,
    cancel: &AtomicBool,
) -> Result<GearAdvice, String> {
    if order.limits.max_edits > 28
        || order.limits.max_states > 80_000
        || order.limits.beam_width == 0
        || order.limits.beam_width > 256
    {
        return Err("Invalid advice search limits".into());
    }
    let (search, prepared) = refit::prepare(
        catalog,
        current,
        &order.request,
        &order.locked_slots,
        cancel,
    )?;
    let target = goals(&search, &prepared);
    let initial = Node {
        candidate: evaluate(&search, prepared),
        actions: Vec::new(),
    };
    let mut best = vec![initial.clone()];
    let mut frontier = vec![initial.clone()];
    let mut seen = BTreeSet::from([initial.candidate.key]);
    let mut inspected = 0;
    let mut complete = true;
    'depth: for _ in 0..order.limits.max_edits {
        let mut next = Vec::new();
        for node in &frontier {
            if inspected >= order.limits.max_states {
                complete = false;
                break 'depth;
            }
            let exhausted = search.neighbors(&node.candidate, cancel, |c, action| {
                inspected += 1;
                let candidate = evaluate(&search, c);
                if within(order, current, &candidate) && seen.insert(candidate.key.clone()) {
                    let mut actions = node.actions.clone();
                    actions.push(action);
                    let new = Node { candidate, actions };
                    let k = kind(current, &new.candidate);
                    if let Some(old) = best
                        .iter_mut()
                        .find(|old| kind(current, &old.candidate) == k)
                    {
                        if compare(&search, &new.candidate, &old.candidate).is_lt() {
                            *old = new.clone();
                        }
                    } else {
                        best.push(new.clone());
                    }
                    next.push(new);
                    if next.len() > order.limits.beam_width * 2 {
                        next.sort_by(|a, b| compare(&search, &a.candidate, &b.candidate));
                        next.truncate(order.limits.beam_width);
                        complete = false;
                    }
                }
                inspected < order.limits.max_states
            })?;
            if !exhausted {
                complete = false;
                break;
            }
        }
        next.sort_by(|a, b| compare(&search, &a.candidate, &b.candidate));
        if next.len() > order.limits.beam_width {
            next.truncate(order.limits.beam_width);
            complete = false;
        }
        frontier = next;
        if frontier.is_empty() {
            break;
        }
        if inspected >= order.limits.max_states {
            complete = false;
            break;
        }
    }
    // At a depth boundary unexplored neighbors may exist. Never assert a
    // global optimum or infer an impossibility from that bounded frontier.
    if !frontier.is_empty() {
        complete = false;
    }
    if cancel.load(AtomicOrdering::Relaxed) {
        return Err("Advice cancelled".into());
    }
    best.sort_by(|a, b| compare(&search, &a.candidate, &b.candidate));
    let options = best
        .iter()
        .map(|n| build_advice_option(catalog, current, order, &n.actions))
        .collect::<Result<Vec<_>, _>>()?;
    let contributions = current
        .equipment
        .iter()
        .enumerate()
        .filter_map(|(slot, owned)| {
            owned.map(|owned| {
                let item = &catalog.items[owned.item];
                let sockets = item
                    .components
                    .iter()
                    .enumerate()
                    .map(|(socket, category)| {
                        let module = current.modifications.get(&owned.id).and_then(|s| s[socket]);
                        SocketContribution {
                            socket,
                            category: category.clone(),
                            owned: module,
                            stats: module
                                .map_or(RawStats::default(), |o| catalog.items[o.item].stats),
                        }
                    })
                    .collect();
                SlotContribution {
                    slot,
                    owned,
                    item_stats: item.stats,
                    sockets,
                    total: current.item_stats(catalog, owned),
                }
            })
        })
        .collect();
    let diagnostics = if complete {
        Vec::new()
    } else {
        vec!["Among checked variants only: search limits prevent a global optimum or impossibility claim".into()]
    };
    Ok(GearAdvice { request: order.clone(), baseline: current.clone(), baseline_stats: current.stats(catalog),
        contributions, goals: target, options, search_complete: complete, inspected_states: inspected,
        search_scope: format!("Actual owned copies and refit catalog tiers; at most {} gear/socket edits, {} evaluated transactions, {} retained states per depth", order.limits.max_edits, order.limits.max_states, order.limits.beam_width),
        funds_rejections: search.funds_rejections.get(), capacity_rejections: search.capacity_rejections.get(), diagnostics })
}
