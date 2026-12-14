use super::*;
use crate::{Catalog, Character, Item, RawStats, Stats, EQUIPMENT_SLOTS};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildRequest {
    pub discipline: String,
    #[serde(default)]
    pub slots: Option<Vec<usize>>,
    #[serde(default)]
    pub augments: Augments,
    /// Explicit item rating is strict; None uses category maxima up to the data default.
    #[serde(default)]
    pub rating: Option<u32>,
    /// A named set is an explicit armor order. Unspecified armor may mix role-compatible sets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armor_family: Option<String>,
    /// True keeps the entire DPS helmet swappable for an Entity mask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_helmet: Option<bool>,
    #[serde(default)]
    pub guild: Option<GuildBonus>,
    #[serde(default)]
    pub stim: Option<Stim>,
    #[serde(default)]
    pub dps_priority: Option<DpsPriority>,
    #[serde(default)]
    pub alacrity_reserve: Option<AlacrityReserve>,
    #[serde(default)]
    pub accuracy_goal: Option<AccuracyGoal>,
    #[serde(default)]
    pub alacrity_goal: Option<i64>,
    #[serde(default)]
    pub gcd: Option<GcdTarget>,
    /// Combat windows used to size Lightning/Telekinetics equipment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lightning_alacrity: Option<LightningAlacrity>,
    #[serde(default)]
    pub shield_goal: Option<i64>,
    /// Explicit shell catalog indexes, keyed by destination equipment slot.
    #[serde(default)]
    pub modular: BTreeMap<usize, usize>,
}
impl BuildRequest {
    pub(super) fn validate_armor_family(&self, profile: &Discipline) -> Result<(), String> {
        if let Some(named) = self.armor_family.as_deref() {
            if !profile.kalikoran_armor_families().contains(&named) {
                return Err(format!(
                    "Incompatible Kalikoran armor set {named} for {}",
                    profile.name
                ));
            }
        }
        Ok(())
    }

    /// (Needs a new stat conversion, comes from outside the base set).
    pub(super) fn purchase_rank(&self, item: &Item, profile: &Discipline) -> (bool, bool) {
        let Some(family) = item.kalikoran_family() else {
            return (false, false);
        };
        let base = if matches!(item.category.as_str(), "mainhand" | "offhand") {
            profile.kalikoran_family()
        } else {
            self.armor_family
                .as_deref()
                .unwrap_or_else(|| profile.kalikoran_family())
        };
        (item.kalikoran_stat_change().is_some(), family != base)
    }

    pub fn for_discipline(discipline: &str) -> Self {
        Self {
            discipline: discipline.into(),
            slots: None,
            augments: Augments::Lowest,
            rating: None,
            armor_family: None,
            entity_helmet: None,
            guild: None,
            stim: None,
            dps_priority: None,
            alacrity_reserve: None,
            accuracy_goal: None,
            alacrity_goal: None,
            gcd: None,
            lightning_alacrity: None,
            shield_goal: None,
            modular: BTreeMap::new(),
        }
    }
}
#[derive(Clone)]
struct Step {
    slot: usize,
    parent: bool,
    options: Vec<usize>,
}
#[derive(Clone)]
struct State {
    raw: RawStats,
    cost: u64,
    preference: usize,
    stat_changes: usize,
    borrowed: usize,
    choices: Vec<usize>,
    helmet_augment_available: bool,
}

pub(super) fn role_item(item: &Item, role: Role) -> bool {
    if item.is_pvp_augment() {
        return false;
    }
    let s = item.stats;
    match role {
        // Shield Tech's configured Mandalorian Armaments effect has a Critical
        // variant. Named implant eligibility is checked separately below.
        Role::Tank => {
            s.accuracy == 0
                && s.alacrity == 0
                && (s.critical == 0 || (item.category == "implant" && item.rating == 380))
        }
        Role::Healer => s.defense == 0 && s.shield == 0 && s.absorb == 0 && s.accuracy == 0,
        Role::Damage => s.defense == 0 && s.shield == 0 && s.absorb == 0,
    }
}
/// Kalikoran uses class/role families and named legendary effects. Older tiers
/// retain their original keyword and generic implant-stat selection rules.
pub(super) fn kalikoran_compatible(
    item: &Item,
    slot: usize,
    profile: &Discipline,
    request: &BuildRequest,
) -> bool {
    if item.rating != 380 {
        return true;
    }
    match slot {
        0..=6 => item.kalikoran_family().is_some_and(|family| {
            profile.kalikoran_armor_families().contains(&family)
                && request
                    .armor_family
                    .as_deref()
                    .is_none_or(|named| named == family)
        }),
        7 | 8 => item.kalikoran_family() == Some(profile.kalikoran_family()),
        10 | 11 => {
            fn effect(name: &str) -> &str {
                [" (Critical)", " (Alacrity)", " (Shield)", " (Absorb)"]
                    .iter()
                    .find_map(|suffix| name.strip_suffix(suffix))
                    .unwrap_or(name)
            }
            let expected = effect(&profile.implants[slot - 10]);
            let matches_effect = |base: &str| {
                base == expected || item.aliases.iter().any(|alias| effect(alias) == expected)
            };
            if let Some((base, qualifier)) = item
                .name
                .strip_suffix(')')
                .and_then(|name| name.rsplit_once(" ("))
            {
                if let Some((class, stat)) = qualifier.split_once(", ") {
                    // Force Resistance grants different source abilities for
                    // the two tank classes, despite sharing its effect alias.
                    return class == profile.bound_to_class
                        && matches_effect(base)
                        && ["Critical", "Alacrity", "Shield", "Absorb"].contains(&stat);
                }
            }
            matches_effect(effect(&item.name))
        }
        12 | 13 if profile.role == Role::Tank => item.name.ends_with(if slot == 12 {
            "Shield Matrix"
        } else {
            "Avoidance"
        }),
        _ => true,
    }
}
/// Collapse equivalent purchases per slot. Cheaper variants remain available
/// when the preferred piece would exceed the credit budget.
pub(super) fn distinct_purchases(
    catalog: &Catalog,
    mut options: Vec<usize>,
    request: &BuildRequest,
    profile: &Discipline,
) -> Vec<usize> {
    options.sort_by_key(|i| {
        let item = &catalog.items[*i];
        (request.purchase_rank(item, profile), item.price, *i)
    });
    let mut unique: Vec<usize> = Vec::new();
    for index in options {
        let item = &catalog.items[index];
        if !unique.iter().any(|i| {
            let previous = &catalog.items[*i];
            previous.stats == item.stats
                && previous.components == item.components
                && previous.price <= item.price
        }) {
            unique.push(index);
        }
    }
    unique
}
pub(super) fn slot_item(item: &Item, slot: usize, role: Role, request: &BuildRequest) -> bool {
    if role != Role::Damage || item.stats.accuracy == 0 {
        return true;
    }
    if slot == 0 {
        return request.entity_helmet != Some(true);
    }
    item.category == "augment" || [2, 3, 4, 6, 9].contains(&slot)
}
fn ranked(
    catalog: &Catalog,
    mut candidates: Vec<usize>,
    strict: Option<u32>,
    target: u32,
) -> Result<Vec<usize>, String> {
    let rating = if let Some(rating) = strict {
        rating
    } else {
        candidates
            .iter()
            .map(|i| catalog.items[*i].rating)
            .filter(|r| *r <= target)
            .max()
            .ok_or("No compatible item at or below target rating")?
    };
    candidates.retain(|i| catalog.items[*i].rating == rating);
    if candidates.is_empty() {
        Err(format!("No compatible item at requested rating {rating}"))
    } else {
        Ok(candidates)
    }
}
fn steps(
    catalog: &Catalog,
    request: &BuildRequest,
    profile: &Discipline,
    defaults: &BuildDefaults,
) -> Result<Vec<Step>, String> {
    request.validate_armor_family(profile)?;
    let split = if let Augments::Split(mut ratings) = request.augments {
        ratings.sort_unstable();
        if ratings[0] == 0 || ratings[0] == ratings[1] {
            return Err("Mixed augment ratings must be distinct and positive".into());
        }
        for rating in ratings {
            if !catalog.items.iter().any(|item| {
                !item.is_archived()
                    && item.category == "augment"
                    && item.rating == rating
                    && role_item(item, profile.role)
            }) {
                return Err(format!(
                    "augment: No compatible item at requested rating {rating}"
                ));
            }
        }
        Some(ratings)
    } else {
        None
    };
    let slots = request.slots.clone().unwrap_or_else(|| (0..14).collect());
    if slots.is_empty()
        || slots.iter().any(|s| *s >= 14)
        || slots.iter().copied().collect::<HashSet<_>>().len() != slots.len()
    {
        return Err("Slots must contain distinct equipment destinations (0–13)".into());
    }
    if request.modular.keys().any(|s| !slots.contains(s)) {
        return Err("A requested shell is outside the selected slots".into());
    }
    let implant_map = implants();
    let mut result = vec![];
    for slot in slots {
        let category = EQUIPMENT_SLOTS[slot];
        let mut candidates;
        if let Some(index) = request.modular.get(&slot) {
            let item = catalog.items.get(*index).ok_or("Unknown shell")?;
            if item.is_archived()
                || item.category != category
                || !item.components.iter().any(|c| c != "augment")
                || !slot_item(item, slot, profile.role, request)
                || !role_item(item, profile.role)
                || !kalikoran_compatible(item, slot, profile, request)
            {
                return Err("Requested shell is incompatible with slot".into());
            }
            candidates = vec![*index];
        } else {
            candidates = catalog
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    !item.is_archived() && item.category == category && item.rating > 0
                })
                .filter(|(_, item)| slot_item(item, slot, profile.role, request))
                .filter(|(_, item)| kalikoran_compatible(item, slot, profile, request))
                .filter(|(_, item)| request.purchase_rank(item, profile) != (true, true))
                .filter(|(_, item)| {
                    if category == "implant" {
                        if item.rating == 380 {
                            return role_item(item, profile.role);
                        }
                        let name = &profile.implants[slot - 10];
                        let stat = implant_map
                            .iter()
                            .find(|i| &i.name == name)
                            .map(|i| i.stat.as_str());
                        match stat {
                            Some("critical") => item.stats.critical > 0,
                            Some("alacrity") => item.stats.alacrity > 0,
                            Some("shield") => item.stats.shield > 0,
                            Some("absorb") => item.stats.absorb > 0,
                            _ => false,
                        }
                    } else if category == "relic" {
                        if profile.role == Role::Tank {
                            item.name.ends_with("Shield Matrix") || item.name.ends_with("Avoidance")
                        } else {
                            item.name.ends_with(if slot == 12 {
                                "Focused Retribution"
                            } else {
                                "Serendipitous Assault"
                            })
                        }
                    } else {
                        role_item(item, profile.role)
                            && (item.rating == 380
                                || category == "ear"
                                // DPS armor can come from any compatible line. Weapons are class-specific.
                                || (profile.role == Role::Damage && slot <= 6)
                                || profile.keywords.iter().any(|k| item.name.contains(k)))
                    }
                })
                .map(|(i, _)| i)
                .collect();
            candidates = ranked(catalog, candidates, request.rating, defaults.target_rating)
                .map_err(|e| format!("{category}: {e}"))?;
            if slot <= 8 && catalog.items[candidates[0]].rating == 380 {
                candidates = distinct_purchases(catalog, candidates, request, profile);
            }
        }
        let components = &catalog.items[candidates[0]].components;
        if candidates
            .iter()
            .any(|i| catalog.items[*i].components != *components)
        {
            return Err(
                "Select an explicit shell when candidates have different socket layouts".into(),
            );
        }
        result.push(Step {
            slot,
            parent: true,
            options: candidates.clone(),
        });
        for component in components {
            if component == "augment" && request.augments == Augments::None {
                continue;
            }
            let split_socket = component == "augment" && split.is_some();
            let options: Vec<_> = catalog
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    !item.is_archived()
                        && item.category == *component
                        && role_item(item, profile.role)
                        && (split_socket || slot_item(item, slot, profile.role, request))
                })
                .map(|(i, _)| i)
                .collect();
            let options = if split_socket {
                options
            } else {
                let strict = match (component.as_str(), request.augments) {
                    ("augment", Augments::Rating(r)) => Some(r),
                    ("augment", Augments::Lowest) => Some(
                        catalog
                            .items
                            .iter()
                            .filter(|item| !item.is_archived() && item.is_pve_augment())
                            .map(|item| item.rating)
                            .min()
                            .ok_or("No augments in catalog")?,
                    ),
                    ("crystal", _) if request.rating == Some(380) => None,
                    _ => request.rating,
                };
                ranked(catalog, options, strict, defaults.target_rating)
                    .map_err(|e| format!("{component}: {e}"))?
            };
            result.push(Step {
                slot,
                parent: false,
                options,
            });
        }
    }
    if let Some([low, high]) = split {
        let augment_steps = result
            .iter_mut()
            .filter(|step| !step.parent && catalog.items[step.options[0]].category == "augment")
            .collect::<Vec<_>>();
        let low_count = augment_steps.len() / 2;
        // These are virtual grade positions. The final assignment can put either
        // grade in the helmet, provided the aggregate contains a legal augment.
        for (n, step) in augment_steps.into_iter().enumerate() {
            let rating = if n < low_count { low } else { high };
            step.options
                .retain(|index| catalog.items[*index].rating == rating);
        }
    }
    Ok(result)
}
// For equivalent target contributions keep the fewest conversions, then the
// best residual stats, base-set preference and price.
fn secondary(
    state: &State,
    role: Role,
) -> (Reverse<usize>, [i64; 5], Reverse<(usize, usize, u64)>) {
    let s = state.raw;
    let (main, next) = if role == Role::Tank {
        (s.absorb, s.defense)
    } else {
        (s.critical, s.power)
    };
    (
        Reverse(state.stat_changes),
        [main, next, s.mastery, s.endurance, s.ft_power],
        Reverse((state.borrowed, state.preference, state.cost)),
    )
}
/// Every component is minimized lexicographically. Reachable intervals use the
/// same key, so pruning cannot trade a missed floor for a smaller rating excess.
#[derive(Clone, Copy, Debug)]
pub(super) struct Score([f64; 7]);
impl PartialEq for Score {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Score {}
impl Score {
    /// Once the requested floors and reserve band are satisfied, avoid a
    /// conversion even if it could trim a little overcap or add Critical.
    fn compare_purchases(
        self,
        changes: usize,
        other: Self,
        other_changes: usize,
        goal_fields: usize,
        prioritize_accuracy: bool,
    ) -> std::cmp::Ordering {
        let goals_met =
            |score: Score| goal_fields > 0 && score.0[..goal_fields].iter().all(|v| *v == 0.0);
        if goals_met(self) && goals_met(other) {
            let accuracy = if prioritize_accuracy {
                self.0[5].total_cmp(&other.0[5])
            } else {
                std::cmp::Ordering::Equal
            };
            accuracy
                .then_with(|| changes.cmp(&other_changes))
                .then_with(|| self.cmp(&other))
        } else {
            self.cmp(&other).then_with(|| changes.cmp(&other_changes))
        }
    }
}
impl PartialOrd for Score {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Score {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0
            .iter()
            .zip(other.0)
            .map(|(a, b)| a.total_cmp(&b))
            .find(|ordering| !ordering.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal)
    }
}
fn interval_distance(target: i64, low: i128, high: i128) -> f64 {
    (low - i128::from(target))
        .max(i128::from(target) - high)
        .max(0) as f64
}
pub(super) fn score_interval(
    accuracy: (f64, f64),
    alacrity: (i128, i128),
    shield: (i128, i128),
    role: Role,
    requirements: &Requirements,
    choices: Option<(DpsPriority, AlacrityReserve, i64)>,
) -> Score {
    let (a_low, a_high) = accuracy;
    let l_low = (alacrity.0 - i128::from(requirements.alacrity)) as f64;
    let l_high = (alacrity.1 - i128::from(requirements.alacrity)) as f64;
    let shield_distance = interval_distance(requirements.shield, shield.0, shield.1);
    if let Some((priority, reserve, base)) = choices {
        // Intersect the interval with the mandatory floor first. This remains
        // optimistic even if the accuracy and alacrity endpoints cannot coexist.
        let low = alacrity.0.max(i128::from(requirements.alacrity)) - i128::from(base);
        let high = alacrity.1 - i128::from(base);
        let (class, distance) = match reserve {
            AlacrityReserve::None => (0.0, low.max(0) as f64),
            AlacrityReserve::Range150To200 if low <= 200 && high >= 150 => (0.0, 0.0),
            AlacrityReserve::Range150To200 if low > 220 => (2.0, low as f64),
            AlacrityReserve::Range150To200 => (1.0, (150 - high).max(low - 200).max(0) as f64),
        };
        let excess = a_low.max(0.0);
        let (first, second) = if class == 2.0 {
            // An impossible reserve must report the smallest attainable surplus.
            (distance, excess)
        } else {
            match priority {
                DpsPriority::Accuracy => (excess, distance),
                DpsPriority::Balanced => (excess + distance, 0.0),
            }
        };
        return Score([
            u8::from(a_high < 0.0 || l_high < 0.0) as f64,
            u8::from(a_high < 0.0) as f64,
            (-a_high).max(0.0),
            (-l_high).max(0.0),
            class,
            first,
            second,
        ]);
    }
    if role == Role::Damage {
        Score([
            u8::from(a_high < 0.0 || l_high < 0.0) as f64,
            u8::from(a_high < 0.0) as f64,
            (-a_high).max(0.0),
            (-l_high).max(0.0),
            a_low.max(0.0),
            l_low.max(0.0),
            shield_distance,
        ])
    } else {
        // Healers and explicit tank alacrity targets are floors too; retain the
        // existing accuracy/shield distance objective and all secondary ties.
        Score([
            u8::from(l_high < 0.0) as f64,
            (-l_high).max(0.0),
            a_low.max(-a_high).max(0.0) + l_low.max(0.0) + shield_distance,
            0.0,
            0.0,
            0.0,
            0.0,
        ])
    }
}
fn stim_options(role: Role, requested: Option<Stim>) -> Vec<Stim> {
    match (role, requested) {
        (_, Some(s)) => vec![s],
        (Role::Healer, _) => vec![Stim::Versatile],
        (Role::Tank, _) => vec![Stim::Fortitude],
        _ => vec![Stim::Versatile, Stim::Proficient],
    }
}
fn stim_buffs(buffs: &crate::Buffs, stim: Stim) -> crate::Buffs {
    let mut b = buffs.clone();
    b.stim_mastery = stim == Stim::Versatile;
    b.stim_accuracy = stim == Stim::Proficient;
    b.stim_endurance = stim == Stim::Fortitude;
    b
}
pub(super) fn dps_choices(
    request: &BuildRequest,
    role: Role,
    buffs: &crate::Buffs,
) -> Option<(DpsPriority, AlacrityReserve, i64)> {
    request.uses_dps_choices(role).then(|| {
        (
            request.dps_priority.unwrap_or(DpsPriority::Accuracy),
            request.alacrity_reserve.unwrap_or(AlacrityReserve::None),
            request.base_gcd_floor(buffs),
        )
    })
}
pub(super) fn scoring_goal(
    goal: AccuracyGoal,
    request: &BuildRequest,
    role: Role,
    buffs: &crate::Buffs,
) -> AccuracyGoal {
    if !request.uses_dps_choices(role) {
        return goal;
    }
    let rating = match goal {
        AccuracyGoal::Rating(rating) => rating,
        AccuracyGoal::Percent(percent) => Stats::accuracy_rating_floor(percent, buffs),
    };
    AccuracyGoal::Rating(rating.max(Stats::accuracy_rating_floor(110.0, buffs)))
}
fn evaluate(
    raw: RawStats,
    buffs: &crate::Buffs,
    role: Role,
    goal: AccuracyGoal,
    request: &BuildRequest,
    requirements: &Requirements,
) -> (Score, Stim) {
    let mut best = None;
    let goal = scoring_goal(goal, request, role, buffs);
    for stim in stim_options(role, request.stim) {
        let stats = Stats::calculate(raw, &stim_buffs(buffs, stim));
        let accuracy = goal.signed_difference(&stats);
        let score = score_interval(
            (accuracy, accuracy),
            (raw.alacrity.into(), raw.alacrity.into()),
            (raw.shield.into(), raw.shield.into()),
            role,
            requirements,
            dps_choices(request, role, buffs),
        );
        if best.as_ref().is_none_or(|(old, _, critical)| {
            score < *old
                || (score == *old
                    && request.uses_dps_choices(role)
                    && stats.buffed_critical > *critical)
        }) {
            best = Some((score, stim, stats.buffed_critical));
        }
    }
    let (score, stim, _) = best.unwrap();
    (score, stim)
}
fn lower_bound(
    raw: RawStats,
    remaining: ([i128; 3], [i128; 3]),
    buffs: &crate::Buffs,
    role: Role,
    goal: AccuracyGoal,
    request: &BuildRequest,
    requirements: &Requirements,
) -> Score {
    let (lo, hi) = remaining;
    let goal = scoring_goal(goal, request, role, buffs);
    let accuracy_difference = |value: i128, stim| {
        // Rating targets need no percentage calculation, preserving exact units.
        if let AccuracyGoal::Rating(target) = goal {
            return (value + if stim == Stim::Proficient { 264 } else { 0 } - i128::from(target))
                as f64;
        }
        let raw = RawStats {
            accuracy: value.clamp(i128::from(i64::MIN) + 264, i128::from(i64::MAX) - 264) as i64,
            ..RawStats::default()
        };
        goal.signed_difference(&Stats::calculate(raw, &stim_buffs(buffs, stim)))
    };
    stim_options(role, request.stim)
        .into_iter()
        .map(|stim| {
            score_interval(
                (
                    accuracy_difference(i128::from(raw.accuracy) + lo[0], stim),
                    accuracy_difference(i128::from(raw.accuracy) + hi[0], stim),
                ),
                (
                    i128::from(raw.alacrity) + lo[1],
                    i128::from(raw.alacrity) + hi[1],
                ),
                (
                    i128::from(raw.shield) + lo[2],
                    i128::from(raw.shield) + hi[2],
                ),
                role,
                requirements,
                dps_choices(request, role, buffs),
            )
        })
        .min()
        .unwrap()
}
fn add_stats(raw: RawStats, item: RawStats) -> Result<RawStats, String> {
    macro_rules! sum { ($($field:ident),*) => { Ok(RawStats {
        $($field: raw.$field.checked_add(item.$field).ok_or("Stat overflow")?,)*
    }) }; }
    sum!(mastery, endurance, power, ft_power, accuracy, alacrity, critical, shield, absorb, defense, expertise)
}

/// Redistribute the selected augments without changing any aggregate stat or
/// price. An exact assignment maximizes matching tertiary stats, respecting the
/// helmet restriction even for modular shells.
fn arrange_augments(
    catalog: &Catalog,
    steps: &[Step],
    choices: &mut [usize],
    role: Role,
    request: &BuildRequest,
) -> Result<(), String> {
    let mut positions = steps
        .iter()
        .enumerate()
        .filter(|(n, step)| !step.parent && catalog.items[choices[*n]].category == "augment")
        .map(|(n, step)| (step.slot, n))
        .collect::<Vec<_>>();
    positions.sort_unstable();
    if positions.len() < 2 {
        return Ok(());
    }
    if positions.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err("An equipment item can have only one augment socket".into());
    }
    let mut parents = [RawStats::default(); 14];
    for (step, index) in steps.iter().zip(choices.iter()) {
        if catalog.items[*index].category != "augment" {
            parents[step.slot] = add_stats(parents[step.slot], catalog.items[*index].stats)?;
        }
    }
    let matches = |parent: RawStats, augment: RawStats| {
        [
            (parent.accuracy, augment.accuracy),
            (parent.alacrity, augment.alacrity),
            (parent.critical, augment.critical),
            (parent.shield, augment.shield),
            (parent.absorb, augment.absorb),
            (parent.defense, augment.defense),
        ]
        .into_iter()
        .any(|(a, b)| a > 0 && b > 0)
    };
    let mut augments = positions
        .iter()
        .map(|(_, n)| choices[*n])
        .collect::<Vec<_>>();
    augments.sort_unstable();
    // At most fourteen augment sockets in the equipment layout. Store the
    // best next choice for each subset, so no search path needs to be cloned.
    let full = (1usize << positions.len()) - 1;
    let mut assignments: Vec<Option<(usize, usize)>> = vec![None; full + 1];
    assignments[full] = Some((0, 0));
    for mask in (0..full).rev() {
        let (slot, _) = positions[mask.count_ones() as usize];
        for (n, index) in augments.iter().enumerate() {
            if mask & (1 << n) != 0 || !slot_item(&catalog.items[*index], slot, role, request) {
                continue;
            }
            let Some((rest, _)) = assignments[mask | (1 << n)] else {
                continue;
            };
            let score = rest + usize::from(matches(parents[slot], catalog.items[*index].stats));
            // Sorted item indexes make equal-scoring assignments reproducible.
            if assignments[mask].is_none_or(|(old_score, _)| score > old_score) {
                assignments[mask] = Some((score, n));
            }
        }
    }
    let mut mask = 0;
    for (_, step) in positions {
        let (_, n) = assignments[mask].ok_or("No compatible augment assignment")?;
        choices[step] = augments[n];
        mask |= 1 << n;
    }
    Ok(())
}

pub fn assemble(catalog: &Catalog, request: &BuildRequest) -> Result<Character, String> {
    assemble_with_defaults(catalog, request, &build_defaults())
}
/// Injectable defaults permit future catalog tiers without changing solver logic.
pub fn assemble_with_defaults(
    catalog: &Catalog,
    request: &BuildRequest,
    defaults: &BuildDefaults,
) -> Result<Character, String> {
    let mut profile = resolve_discipline(&request.discipline)?;
    profile.stats_requirement.alacrity =
        request.alacrity_target(&profile, request.guild.unwrap_or(defaults.guild))?;
    if let Some(value) = request.shield_goal {
        if !(0..=1_000_000).contains(&value) {
            return Err("Invalid stat target".into());
        }
        profile.stats_requirement.shield = value;
    }
    if let Some(goal) = request.accuracy_goal {
        goal.validate()?;
    }
    let goal = request.accuracy_target(&profile);
    goal.validate()?;
    // In a DPS score, the first five fields describe floors and the reserve
    // band. For a healer the first field records whether the GCD floor was met.
    let goal_fields = match profile.role {
        Role::Damage if request.uses_dps_choices(profile.role) => 5,
        Role::Healer
            if request.is_full_build()
                && request.accuracy_goal.is_none()
                && request.shield_goal.is_none() =>
        {
            1
        }
        _ => 0,
    };
    let prioritize_accuracy = profile.role == Role::Damage
        && request.dps_priority.unwrap_or(DpsPriority::Accuracy) == DpsPriority::Accuracy;
    let mut fresh = Character::default();
    apply_profile(
        &mut fresh,
        catalog,
        &profile,
        Some(request.guild.unwrap_or(defaults.guild)),
        request.stim,
        Some(goal),
    )?;
    let steps = steps(catalog, request, &profile, defaults)?;
    let needs_helmet_augment = matches!(request.augments, Augments::Split(_))
        && request.entity_helmet == Some(true)
        && profile.role == Role::Damage
        && steps.iter().any(|step| {
            step.slot == 0 && !step.parent && catalog.items[step.options[0]].category == "augment"
        });
    let initial = State {
        raw: fresh.base,
        cost: 0,
        preference: 0,
        stat_changes: 0,
        borrowed: 0,
        choices: vec![],
        helmet_augment_available: !needs_helmet_augment,
    };
    let mut seed = initial.clone();
    let mut seed_affordable = true;
    for step in &steps {
        let item = &catalog.items[step.options[0]];
        let Some(cost) = seed
            .cost
            .checked_add(item.price)
            .filter(|cost| *cost <= fresh.balance)
        else {
            seed_affordable = false;
            break;
        };
        seed.raw = add_stats(seed.raw, item.stats)?;
        seed.cost = cost;
        seed.stat_changes += usize::from(item.kalikoran_stat_change().is_some());
        seed.helmet_augment_available |= item.category == "augment" && item.stats.accuracy == 0;
    }
    let upper = if seed_affordable && seed.helmet_augment_available {
        Some((
            evaluate(
                seed.raw,
                &fresh.buffs,
                profile.role,
                goal,
                request,
                &profile.stats_requirement,
            )
            .0,
            seed.stat_changes,
        ))
    } else {
        None
    };
    // Reachable intervals give a safe lower bound; no beam width or search truncation.
    let mut remaining = vec![([0i128; 3], [0i128; 3]); steps.len() + 1];
    for n in (0..steps.len()).rev() {
        let mut lo = [i128::MAX; 3];
        let mut hi = [i128::MIN; 3];
        for index in &steps[n].options {
            let s = catalog.items[*index].stats;
            for (k, v) in [s.accuracy, s.alacrity, s.shield].into_iter().enumerate() {
                lo[k] = lo[k].min(i128::from(v));
                hi[k] = hi[k].max(i128::from(v));
            }
        }
        for k in 0..3 {
            lo[k] += remaining[n + 1].0[k];
            hi[k] += remaining[n + 1].1[k];
        }
        remaining[n] = (lo, hi);
    }
    let item_preferences: Vec<_> = catalog
        .items
        .iter()
        .map(|item| {
            let keyword = profile
                .keywords
                .iter()
                .position(|k| item.name.contains(k))
                .unwrap_or(profile.keywords.len());
            let (changed, borrowed) = request.purchase_rank(item, &profile);
            (keyword, usize::from(changed), usize::from(borrowed))
        })
        .collect();
    let mut states = vec![initial];
    for (n, step) in steps.iter().enumerate() {
        let mut next: HashMap<(i64, i64, i64, u64, bool), State> = HashMap::new();
        for previous in states {
            for index in &step.options {
                let item = &catalog.items[*index];
                let Some(cost) = previous
                    .cost
                    .checked_add(item.price)
                    .filter(|c| *c <= fresh.balance)
                else {
                    continue;
                };
                let raw = add_stats(previous.raw, item.stats)?;
                let (keyword, stat_change, borrowed) = item_preferences[*index];
                let stat_changes = previous.stat_changes + stat_change;
                if upper.is_some_and(|(upper, seed_changes)| {
                    lower_bound(
                        raw,
                        remaining[n + 1],
                        &fresh.buffs,
                        profile.role,
                        goal,
                        request,
                        &profile.stats_requirement,
                    )
                    .compare_purchases(
                        stat_changes,
                        upper,
                        seed_changes,
                        goal_fields,
                        prioritize_accuracy,
                    )
                    .is_gt()
                }) {
                    continue;
                }
                let mut candidate = State {
                    raw,
                    cost,
                    preference: previous.preference + keyword,
                    stat_changes,
                    borrowed: previous.borrowed + borrowed,
                    choices: vec![],
                    helmet_augment_available: previous.helmet_augment_available
                        || (item.category == "augment" && item.stats.accuracy == 0),
                };
                let key = (
                    raw.accuracy,
                    raw.alacrity,
                    raw.shield,
                    cost,
                    candidate.helmet_augment_available,
                );
                if next.get(&key).is_some_and(|old| {
                    secondary(old, profile.role) >= secondary(&candidate, profile.role)
                }) {
                    continue;
                }
                candidate.choices = previous.choices.clone();
                candidate.choices.push(*index);
                next.insert(key, candidate);
            }
        }
        states = next.into_values().collect();
        // Stable tie order also makes repeated requests reproducible.
        states.sort_by(|a, b| a.choices.cmp(&b.choices));
        if states.is_empty() {
            return Err("No affordable compatible build".into());
        }
    }
    let mut best = states
        .into_iter()
        .filter(|state| state.helmet_augment_available)
        .min_by(|a, b| {
            let sa = evaluate(
                a.raw,
                &fresh.buffs,
                profile.role,
                goal,
                request,
                &profile.stats_requirement,
            );
            let sb = evaluate(
                b.raw,
                &fresh.buffs,
                profile.role,
                goal,
                request,
                &profile.stats_requirement,
            );
            sa.0.compare_purchases(
                a.stat_changes,
                sb.0,
                b.stat_changes,
                goal_fields,
                prioritize_accuracy,
            )
            .then_with(|| {
                if request.uses_dps_choices(profile.role) {
                    let a = Stats::calculate(a.raw, &stim_buffs(&fresh.buffs, sa.1));
                    let b = Stats::calculate(b.raw, &stim_buffs(&fresh.buffs, sb.1));
                    b.buffed_critical.cmp(&a.buffed_critical)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| secondary(b, profile.role).cmp(&secondary(a, profile.role)))
            .then_with(|| a.choices.cmp(&b.choices))
        })
        .ok_or("No compatible build")?;
    let chosen_stim = evaluate(
        best.raw,
        &fresh.buffs,
        profile.role,
        goal,
        request,
        &profile.stats_requirement,
    )
    .1;
    if request.is_full_build()
        && !request.uses_dps_choices(profile.role)
        && !matches!(request.augments, Augments::Split(_))
    {
        let stats = Stats::calculate(best.raw, &stim_buffs(&fresh.buffs, chosen_stim));
        if profile.role == Role::Damage && goal.signed_difference(&stats) < 0.0 {
            let values = match goal {
                AccuracyGoal::Rating(target) => format!("{} / {target}", stats.buffed_accuracy),
                AccuracyGoal::Percent(target) => {
                    format!("{:.3}% / {target:.3}%", stats.accuracy_white_percent)
                }
            };
            return Err(format!("Requested accuracy floor is unreachable with a complete compatible build ({values})"));
        }
        if best.raw.alacrity < profile.stats_requirement.alacrity {
            return Err(format!(
                "Requested alacrity floor is unreachable with a complete compatible build ({} / {})",
                best.raw.alacrity, profile.stats_requirement.alacrity
            ));
        }
    }
    arrange_augments(catalog, &steps, &mut best.choices, profile.role, request)?;
    for (step, index) in steps.iter().zip(best.choices) {
        let bag = fresh.buy(catalog, index).map_err(|e| e.to_string())?;
        if step.parent {
            let equipped = fresh.equip(catalog, bag).map_err(|e| e.to_string())?;
            // Duplicate categories can target their second destination alone.
            if equipped != step.slot {
                fresh.equipment.swap(equipped, step.slot);
            }
        } else {
            let parent = fresh.equipment[step.slot].ok_or("Missing shell")?;
            let modification = fresh.inventory[bag].ok_or("Missing purchased module")?;
            fresh
                .install_modification(catalog, parent, bag, modification)
                .map_err(|e| e.to_string())?;
        }
    }
    apply_profile(
        &mut fresh,
        catalog,
        &profile,
        Some(request.guild.unwrap_or(defaults.guild)),
        Some(chosen_stim),
        Some(goal),
    )?;
    Ok(fresh)
}

#[cfg(test)]
mod choice_tests {
    use super::*;

    fn request() -> BuildRequest {
        let mut request = BuildRequest::for_discipline("Watchman");
        request.rating = Some(380);
        request.augments = Augments::None;
        request.stim = Some(Stim::None);
        request.guild = Some(GuildBonus::None);
        request.dps_priority = Some(DpsPriority::Accuracy);
        request.alacrity_reserve = Some(AlacrityReserve::Range150To200);
        request
    }

    // Keep real catalog names and slot eligibility, while making every fixed
    // item statless. Only the supplied glove/boot variants contribute ratings.
    fn catalog_with_options(
        request: &BuildRequest,
        gloves: &[RawStats],
        boots: &[RawStats],
    ) -> Catalog {
        let source = Catalog::load();
        let profile = resolve_discipline(&request.discipline).unwrap();
        let mut fixed = request.clone();
        fixed.augments = Augments::None;
        let steps = steps(&source, &fixed, &profile, &build_defaults()).unwrap();
        let mut items = Vec::new();
        for step in steps {
            let mut item = source.items[step.options[0]].clone();
            item.price = 0;
            item.components.clear();
            let variants = match step.slot {
                3 => gloves,
                4 => boots,
                _ => &[RawStats::default()],
            };
            for stats in variants {
                item.stats = *stats;
                items.push(item.clone());
            }
        }
        Catalog { items }
    }

    fn ratings(accuracy: i64, alacrity: i64, critical: i64) -> RawStats {
        RawStats {
            accuracy,
            alacrity,
            critical,
            ..RawStats::default()
        }
    }

    #[test]
    fn priority_modes_disagree_and_over_cap_diagnostic_uses_actual_minimum() {
        let mut request = request();
        for (candidates, accuracy_expected, balanced_expected) in [
            (
                vec![ratings(2862, 2322, 100), ratings(2867, 2383, 100)],
                2322,
                2383,
            ),
            (
                vec![
                    ratings(2862, 2462, 100),
                    ratings(2912, 2403, 100),
                    ratings(0, 2376, 1000),
                ],
                2403,
                2403,
            ),
        ] {
            let catalog = catalog_with_options(&request, &candidates, &[RawStats::default()]);
            for (priority, expected) in [
                (DpsPriority::Accuracy, accuracy_expected),
                (DpsPriority::Balanced, balanced_expected),
            ] {
                request.dps_priority = Some(priority);
                let result = assemble(&catalog, &request).unwrap();
                assert_eq!(result.stats(&catalog).alacrity, expected);
                assert_eq!(
                    dps_fit(&request, &result, &catalog).unwrap(),
                    if expected == 2403 {
                        DpsFit::AboveReserve { actual: 221 }
                    } else {
                        DpsFit::Ready
                    }
                );
            }
        }
    }

    #[test]
    fn reserve_distance_boundaries_and_crossing_interval_are_optimistic() {
        let requirements = Requirements {
            accuracy: 2862,
            alacrity: 2182,
            shield: 0,
        };
        for priority in [DpsPriority::Accuracy, DpsPriority::Balanced] {
            let choices = Some((priority, AlacrityReserve::Range150To200, 2182));
            for (surplus, class, distance) in [
                (0, 1, 150),
                (140, 1, 10),
                (149, 1, 1),
                (150, 0, 0),
                (194, 0, 0),
                (200, 0, 0),
                (201, 1, 1),
                (215, 1, 15),
                (220, 1, 20),
                (221, 2, 221),
            ] {
                let value = i128::from(2182 + surplus);
                let score = score_interval(
                    (0.0, 0.0),
                    (value, value),
                    (0, 0),
                    Role::Damage,
                    &requirements,
                    choices,
                );
                assert_eq!(score.0[4], f64::from(class));
                let actual = if priority == DpsPriority::Balanced || class == 2 {
                    score.0[5]
                } else {
                    score.0[6]
                };
                assert_eq!(actual, f64::from(distance), "{surplus}");
            }
            for (low, high) in [(0, 280), (149, 201), (150, 200), (201, 280), (221, 280)] {
                let bound = score_interval(
                    (0.0, 50.0),
                    (2182 + low, 2182 + high),
                    (0, 0),
                    Role::Damage,
                    &requirements,
                    choices,
                );
                for surplus in low..=high {
                    for accuracy in [0.0, 25.0, 50.0] {
                        let point = score_interval(
                            (accuracy, accuracy),
                            (2182 + surplus, 2182 + surplus),
                            (0, 0),
                            Role::Damage,
                            &requirements,
                            choices,
                        );
                        assert!(
                            bound <= point,
                            "{priority:?}: {low}..{high}, point {surplus}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn ties_prefer_actual_critical_with_the_selected_stim() {
        let mut request = request();
        request.stim = None;
        request.alacrity_reserve = Some(AlacrityReserve::None);
        let catalog = catalog_with_options(
            &request,
            &[ratings(2862, 2182, 100), ratings(2598, 2182, 0)],
            &[RawStats::default()],
        );
        let character = assemble(&catalog, &request).unwrap();
        assert!(character.buffs.stim_accuracy);
        assert_eq!(character.stats(&catalog).buffed_critical, 109);
    }

    #[test]
    fn fit_reports_both_floors_separately_and_uses_actual_buffs() {
        let mut request = request();
        let catalog = Catalog { items: vec![] };
        let mut character = Character::default();
        character.base = ratings(2861, 2181, 0);
        assert_eq!(
            dps_fit(&request, &character, &catalog).unwrap(),
            DpsFit::BelowFloor {
                accuracy_missing: 1,
                alacrity_missing: 1
            }
        );
        character.base = ratings(2862, 2403, 0);
        assert_eq!(
            dps_fit(&request, &character, &catalog).unwrap(),
            DpsFit::AboveReserve { actual: 221 }
        );
        request.alacrity_reserve = Some(AlacrityReserve::None);
        assert_eq!(
            dps_fit(&request, &character, &catalog).unwrap(),
            DpsFit::Ready
        );
        request.accuracy_goal = Some(AccuracyGoal::Percent(110.0));
        character.buffs.companion_accuracy = false;
        assert_eq!(
            dps_fit(&request, &character, &catalog).unwrap(),
            DpsFit::BelowFloor {
                accuracy_missing: 392,
                alacrity_missing: 0
            }
        );
        character.buffs.stim_accuracy = true;
        character.buffs.guild_alacrity = true;
        character.base = ratings(2990, 595, 0);
        assert_eq!(
            dps_fit(&request, &character, &catalog).unwrap(),
            DpsFit::Ready
        );
        request.alacrity_goal = Some(600);
        assert_eq!(
            dps_fit(&request, &character, &catalog).unwrap(),
            DpsFit::BelowFloor {
                accuracy_missing: 0,
                alacrity_missing: 5
            }
        );
    }

    #[test]
    fn explicit_stat_minimum_does_not_move_the_reserve_origin() {
        let mut request = request();
        let catalog = Catalog { items: vec![] };
        let mut character = Character::default();
        request.alacrity_goal = Some(2182 + 180);
        character.base = ratings(2862, 2182 + 194, 0);
        assert_eq!(
            dps_fit(&request, &character, &catalog).unwrap(),
            DpsFit::Ready
        );
        request.alacrity_goal = Some(2182 + 250);
        character.base.alacrity = 2182 + 250;
        assert_eq!(
            dps_fit(&request, &character, &catalog).unwrap(),
            DpsFit::AboveReserve { actual: 250 }
        );
        let catalog = catalog_with_options(
            &request,
            &[ratings(2862, 2432, 100), ratings(2912, 2442, 500)],
            &[RawStats::default()],
        );
        let character = assemble(&catalog, &request).unwrap();
        assert_eq!(character.stats(&catalog).alacrity, 2432);
        assert_eq!(
            dps_fit(&request, &character, &catalog).unwrap(),
            DpsFit::AboveReserve { actual: 250 }
        );
    }

    #[test]
    fn optimized_full_search_matches_independent_two_slot_two_augment_enumeration() {
        let source = Catalog::load();
        for (discipline, guild, base) in [
            ("Watchman", GuildBonus::None, 2182),
            ("Arsenal", GuildBonus::Alacrity, 0),
        ] {
            for stim in [Stim::None, Stim::Proficient] {
                for (goal, floor) in [
                    (AccuracyGoal::Percent(110.0), 2862),
                    (AccuracyGoal::Rating(3000), 3000),
                ] {
                    let mut request = request();
                    request.discipline = discipline.into();
                    request.guild = Some(guild);
                    request.stim = Some(stim);
                    request.accuracy_goal = Some(goal);
                    request.augments = Augments::Rating(318);
                    let stim_accuracy = if stim == Stim::Proficient { 264 } else { 0 };
                    let stim_critical = if stim == Stim::Proficient { 109 } else { 0 };
                    let gloves = [
                        ratings(floor - stim_accuracy - 50, base + 95, 100),
                        ratings(floor - stim_accuracy + 5, base + 75, 80),
                    ];
                    let boots = [ratings(0, 20, 50), ratings(10, 50, 5)];
                    let augments = [ratings(30, 20, 10), ratings(0, 35, 35)];
                    let mut catalog = catalog_with_options(&request, &gloves, &boots);
                    for item in &mut catalog.items {
                        if ["gloves", "boots"].contains(&item.category.as_str()) {
                            item.components = vec!["augment".into()];
                        }
                    }
                    let template = source
                        .items
                        .iter()
                        .find(|item| item.category == "augment" && item.rating == 318)
                        .unwrap();
                    for stats in augments {
                        let mut item = template.clone();
                        item.stats = stats;
                        item.price = 0;
                        catalog.items.push(item);
                    }
                    for reserve in [AlacrityReserve::None, AlacrityReserve::Range150To200] {
                        request.alacrity_reserve = Some(reserve);
                        for priority in [DpsPriority::Accuracy, DpsPriority::Balanced] {
                            request.dps_priority = Some(priority);
                            for minimum in [base, base + 180, base + 300] {
                                request.alacrity_goal = Some(minimum);
                                let mut candidates = Vec::new();
                                for glove in gloves {
                                    for boot in boots {
                                        for aug_a in augments {
                                            for aug_b in augments {
                                                let accuracy = glove.accuracy
                                                    + boot.accuracy
                                                    + aug_a.accuracy
                                                    + aug_b.accuracy
                                                    + stim_accuracy;
                                                let alacrity = glove.alacrity
                                                    + boot.alacrity
                                                    + aug_a.alacrity
                                                    + aug_b.alacrity;
                                                let critical = glove.critical
                                                    + boot.critical
                                                    + aug_a.critical
                                                    + aug_b.critical
                                                    + stim_critical;
                                                let missing_accuracy = (floor - accuracy).max(0);
                                                let missing_alacrity = (minimum - alacrity).max(0);
                                                let surplus = alacrity.max(minimum) - base;
                                                // Independent integer oracle; no evaluate or lower_bound calls.
                                                let (class, distance) =
                                                    if reserve == AlacrityReserve::None {
                                                        (0, surplus)
                                                    } else if (150..=200).contains(&surplus) {
                                                        (0, 0)
                                                    } else if surplus > 220 {
                                                        (2, surplus)
                                                    } else {
                                                        (
                                                            1,
                                                            if surplus < 150 {
                                                                150 - surplus
                                                            } else {
                                                                surplus - 200
                                                            },
                                                        )
                                                    };
                                                let excess = (accuracy - floor).max(0);
                                                let (first, second) = if class == 2 {
                                                    (distance, excess)
                                                } else if priority == DpsPriority::Accuracy {
                                                    (excess, distance)
                                                } else {
                                                    (excess + distance, 0)
                                                };
                                                candidates.push((
                                                    [
                                                        i64::from(
                                                            missing_accuracy > 0
                                                                || missing_alacrity > 0,
                                                        ),
                                                        i64::from(missing_accuracy > 0),
                                                        missing_accuracy,
                                                        missing_alacrity,
                                                        class,
                                                        first,
                                                        second,
                                                        -critical,
                                                    ],
                                                    (accuracy, alacrity, critical),
                                                ));
                                            }
                                        }
                                    }
                                }
                                candidates.sort_unstable();
                                let expected = candidates[0].1;
                                let result = assemble(&catalog, &request).unwrap();
                                let stats = result.stats(&catalog);
                                assert_eq!((stats.buffed_accuracy,stats.alacrity,stats.buffed_critical),expected,"{discipline}, {stim:?}, {goal:?}, {priority:?}, {reserve:?}, {minimum}");
                                assert_eq!(
                                    assemble(&catalog, &request).unwrap(),
                                    result,
                                    "deterministic equipment"
                                );
                                if minimum == base + 300 {
                                    assert!(
                                        matches!(dps_fit(&request,&result,&catalog).unwrap(),DpsFit::BelowFloor {alacrity_missing,..} if alacrity_missing > 0)
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn omitted_choices_and_partial_builds_keep_the_historical_objective() {
        let old: BuildRequest = serde_json::from_str(r#"{"discipline":"Watchman"}"#).unwrap();
        assert!(old.dps_priority.is_none() && old.alacrity_reserve.is_none());
        let mut request = request();
        request.slots = Some(vec![3]);
        request.accuracy_goal = Some(AccuracyGoal::Rating(0));
        request.alacrity_goal = Some(0);
        let catalog =
            catalog_with_options(&request, &[ratings(0, 500, 0), ratings(100, 0, 500)], &[]);
        let choices = assemble(&catalog, &request).unwrap();
        request.dps_priority = None;
        request.alacrity_reserve = None;
        assert_eq!(assemble(&catalog, &request).unwrap(), choices);
    }
}
