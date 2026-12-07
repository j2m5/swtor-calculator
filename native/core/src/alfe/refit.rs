//! Incremental, bounded refit search. Every candidate is a real transactional
//! snapshot; no fabricated owned items, refunded purchases, or fresh-build reset.
use super::*;
use crate::{Catalog, Character, Item, OwnedItem, Stats, EQUIPMENT_SLOTS};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
};

const WIDTH: usize = 96;
const DEPTH: usize = 28;
const LIMIT: usize = 80_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefitResult {
    pub character: Character,
    pub reached: bool,
    pub cost: u64,
    pub changed_slots: Vec<usize>,
    pub stats: Stats,
    /// Units follow accuracy_goal (rating or percentage points).
    pub accuracy_shortfall: f64,
    pub alacrity_shortfall: i64,
    pub shield_shortfall: i64,
    pub constraint_violations: usize,
    /// True only when the result is proved within the stated scope.
    pub search_complete: bool,
    pub search_scope: String,
    pub inspected_states: usize,
    /// Actual failed transaction attempts; these do not prove the sole cause
    /// of an unmet target and can be nonzero even for a successful refit.
    pub funds_rejections: usize,
    pub capacity_rejections: usize,
    /// Observations, not assertions that an unsearched alternative is impossible.
    pub diagnostics: Vec<String>,
}

#[derive(Clone)]
pub(super) struct Candidate {
    pub(super) character: Character,
    pub(super) cost: u64,
    pub(super) stat_changes: usize,
    pub(super) borrowed: usize,
    pub(super) touched: Vec<usize>,
    pub(super) shortfall: [f64; 3],
    pub(super) violations: usize,
    pub(super) distance: f64,
    pub(super) key: Vec<u64>,
    pub(super) raw_targets: [i64; 3],
}
impl Candidate {
    pub(super) fn reached(&self) -> bool {
        self.violations == 0 && self.shortfall == [0.0; 3]
    }
    fn compare(&self, other: &Self, cheapest: bool) -> Ordering {
        other
            .reached()
            .cmp(&self.reached())
            .then_with(|| self.violations.cmp(&other.violations))
            .then_with(|| self.distance.total_cmp(&other.distance))
            .then_with(|| self.stat_changes.cmp(&other.stat_changes))
            .then_with(|| {
                if cheapest {
                    self.cost
                        .cmp(&other.cost)
                        .then_with(|| self.touched.len().cmp(&other.touched.len()))
                } else {
                    self.touched
                        .len()
                        .cmp(&other.touched.len())
                        .then_with(|| self.cost.cmp(&other.cost))
                }
            })
            .then_with(|| self.borrowed.cmp(&other.borrowed))
            .then_with(|| self.key.cmp(&other.key))
    }
}

fn valid_item(item: &Item, role: Role, slot: usize, request: &BuildRequest) -> bool {
    super::build::role_item(item, role) && super::build::slot_item(item, slot, role, request)
}

pub(super) fn gear_compatible(
    item: &Item,
    slot: usize,
    profile: &Discipline,
    request: &BuildRequest,
) -> bool {
    if item.category != EQUIPMENT_SLOTS[slot]
        || !valid_item(item, profile.role, slot, request)
        || !super::build::kalikoran_compatible(item, slot, profile, request)
    {
        return false;
    }
    if item.rating == 380 && slot <= 11 {
        return true;
    }
    match slot {
        7 | 8 => profile.keywords.iter().any(|k| item.name.contains(k)),
        10 | 11 => {
            let map = implants();
            match map
                .iter()
                .find(|i| i.name == profile.implants[slot - 10])
                .map(|i| i.stat.as_str())
            {
                Some("critical") => item.stats.critical > 0,
                Some("alacrity") => item.stats.alacrity > 0,
                Some("shield") => item.stats.shield > 0,
                Some("absorb") => item.stats.absorb > 0,
                _ => false,
            }
        }
        12 | 13 => {
            if profile.role == Role::Tank {
                item.name.ends_with("Shield Matrix") || item.name.ends_with("Avoidance")
            } else {
                item.name.ends_with(if slot == 12 {
                    "Focused Retribution"
                } else {
                    "Serendipitous Assault"
                })
            }
        }
        _ => true,
    }
}

fn requested_rating(item: &Item, request: &BuildRequest) -> bool {
    if item.category == "augment" {
        return match request.augments {
            Augments::Rating(r) => item.rating == r,
            Augments::Split(_) => false, // Rejected before incremental search.
            Augments::None => false,
            Augments::Lowest => true,
        };
    }
    // Shells have rating zero; their modules carry the rating. Crystals have
    // their own fixed tier, independent of the requested equipment rating.
    item.rating == 0
        || item.category == "crystal"
        || request.rating.is_none_or(|r| item.rating == r)
}

fn identity(c: &Character) -> Vec<u64> {
    let mut key = vec![c.balance];
    for owned in c.equipment {
        key.push(owned.map_or(0, |o| o.id));
        key.push(owned.map_or(0, |o| o.item as u64 + 1));
    }
    for (parent, sockets) in &c.modifications {
        key.push(*parent);
        key.push(sockets.len() as u64);
        for socket in sockets {
            key.push(socket.map_or(0, |o| o.id));
            key.push(socket.map_or(0, |o| o.item as u64 + 1));
        }
    }
    key.push(u64::MAX);
    let mut bag: Vec<_> = c
        .inventory
        .iter()
        .flatten()
        .map(|o| (o.id, o.item))
        .collect();
    bag.sort_unstable();
    for (id, item) in bag {
        key.extend([id, item as u64]);
    }
    key
}

pub(super) struct Search<'a> {
    pub(super) catalog: &'a Catalog,
    pub(super) original: &'a Character,
    pub(super) request: &'a BuildRequest,
    pub(super) profile: Discipline,
    pub(super) accuracy: AccuracyGoal,
    pub(super) alacrity: i64,
    pub(super) shield: i64,
    pub(super) editable: [bool; 14],
    pub(super) purchases: BTreeMap<(usize, String), Vec<usize>>,
    // Ranks apply only to new purchases. Previously paid conversions are reusable.
    pub(super) purchase_ranks: Vec<(bool, bool)>,
    pub(super) funds_rejections: Cell<usize>,
    pub(super) capacity_rejections: Cell<usize>,
}

impl Search<'_> {
    fn transaction(&self, result: Result<(), crate::ActionError>) -> bool {
        match result {
            Ok(()) => true,
            Err(crate::ActionError::InsufficientFunds) => {
                self.funds_rejections.set(self.funds_rejections.get() + 1);
                false
            }
            Err(crate::ActionError::InventoryFull) => {
                self.capacity_rejections
                    .set(self.capacity_rejections.get() + 1);
                false
            }
            Err(_) => false,
        }
    }
    pub(super) fn candidate(&self, c: Character) -> Candidate {
        let stats = c.stats(self.catalog);
        let accuracy = if self.profile.role == Role::Damage || self.request.accuracy_goal.is_some()
        {
            (-self.accuracy.signed_difference(&stats)).max(0.0)
        } else {
            0.0
        };
        let shortfall = [
            accuracy,
            (self.alacrity - stats.alacrity).max(0) as f64,
            (self.shield - stats.shield).max(0) as f64,
        ];
        let mut violations = 0;
        let mut touched = Vec::new();
        for slot in 0..14 {
            let old = self.original.equipment[slot];
            let new = c.equipment[slot];
            if old != new
                || old.is_some_and(|o| {
                    self.original.modifications.get(&o.id) != c.modifications.get(&o.id)
                })
            {
                touched.push(slot);
            }
            if let Some(owned) = new {
                let item = &self.catalog.items[owned.item];
                if !requested_rating(item, self.request) {
                    violations += 1;
                }
                if !valid_item(item, self.profile.role, slot, self.request) {
                    violations += 1;
                }
                if !super::build::kalikoran_compatible(item, slot, &self.profile, self.request) {
                    violations += 1;
                }
                if self
                    .request
                    .modular
                    .get(&slot)
                    .is_some_and(|i| *i != owned.item)
                {
                    violations += 1;
                }
                for module in c
                    .modifications
                    .get(&owned.id)
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let m = &self.catalog.items[module.item];
                    if !requested_rating(m, self.request) {
                        violations += 1;
                    }
                    if !valid_item(m, self.profile.role, slot, self.request) {
                        violations += 1;
                    }
                    if m.category == "augment" && self.request.augments == Augments::None {
                        violations += 1;
                    }
                }
            } else if self.request.modular.contains_key(&slot) {
                violations += 1;
            }
        }
        let accuracy_scale = match self.accuracy {
            AccuracyGoal::Rating(v) => v.max(1) as f64,
            AccuracyGoal::Percent(_) => 10.0,
        };
        let distance = shortfall[0] / accuracy_scale
            + shortfall[1] / self.alacrity.max(1) as f64
            + shortfall[2] / self.shield.max(1) as f64;
        let mut stat_changes = 0;
        let mut borrowed = 0;
        for owned in c
            .equipment
            .iter()
            .chain(&c.inventory)
            .flatten()
            .filter(|o| o.id >= self.original.next_id)
        {
            let (changed, off_family) = self.purchase_ranks[owned.item];
            stat_changes += usize::from(changed);
            borrowed += usize::from(off_family);
        }
        Candidate {
            stat_changes,
            borrowed,
            cost: self.original.balance - c.balance,
            touched,
            shortfall,
            violations,
            raw_targets: [stats.raw.accuracy, stats.raw.alacrity, stats.raw.shield],
            distance,
            key: identity(&c),
            character: c,
        }
    }

    fn sources(
        &self,
        c: &Character,
        slot: usize,
        category: &str,
        parent: Option<OwnedItem>,
    ) -> Vec<AdviceSource> {
        let mut sources = Vec::new();
        for owned in c.inventory.iter().flatten() {
            let item = &self.catalog.items[owned.item];
            if !item.is_archived()
                && item.category == category
                && requested_rating(item, self.request)
                && if parent.is_some() {
                    valid_item(item, self.profile.role, slot, self.request)
                } else {
                    gear_compatible(item, slot, &self.profile, self.request)
                        || (self.request.modular.get(&slot) == Some(&owned.item)
                            && super::build::kalikoran_compatible(
                                item,
                                slot,
                                &self.profile,
                                self.request,
                            )
                            && valid_item(item, self.profile.role, slot, self.request))
                }
            {
                if self
                    .request
                    .modular
                    .get(&slot)
                    .is_none_or(|i| parent.is_some() || *i == owned.item)
                {
                    sources.push(AdviceSource::Bag(owned.id));
                }
            }
        }
        if parent.is_some() {
            for donor in c
                .equipment
                .iter()
                .enumerate()
                .filter(|(s, _)| self.editable[*s])
                .filter_map(|(_, o)| *o)
                .chain(c.inventory.iter().flatten().copied())
            {
                if Some(donor) == parent {
                    continue;
                }
                if let Some(sockets) = c.modifications.get(&donor.id) {
                    for (socket, module) in sockets.iter().enumerate() {
                        if let Some(module) = module {
                            let item = &self.catalog.items[module.item];
                            // Moving a legally installed module between two
                            // equipped parents cannot increase any aggregate
                            // target. Leave it installed; ordinary replacements
                            // transfer compatible sockets automatically.
                            if let Some(donor_slot) =
                                c.equipment.iter().position(|o| *o == Some(donor))
                            {
                                if valid_item(item, self.profile.role, donor_slot, self.request)
                                    && requested_rating(item, self.request)
                                {
                                    continue;
                                }
                            }
                            if !item.is_archived()
                                && item.category == category
                                && requested_rating(item, self.request)
                                && valid_item(item, self.profile.role, slot, self.request)
                            {
                                sources.push(AdviceSource::Bound(donor, socket));
                            }
                        }
                    }
                }
            }
        }
        if let Some(indexes) = self.purchases.get(&(slot, category.to_string())) {
            // A purchase of an available loose copy never improves a refit.
            for index in indexes {
                if !c.inventory.iter().flatten().any(|o| o.item == *index) {
                    sources.push(AdviceSource::Buy(*index));
                }
            }
        }
        sources
    }

    pub(super) fn neighbors(
        &self,
        state: &Candidate,
        cancel: &AtomicBool,
        mut accept: impl FnMut(Character, AdviceAction) -> bool,
    ) -> Result<bool, String> {
        let c = &state.character;
        for slot in 0..14 {
            if !self.editable[slot] {
                continue;
            }
            if cancel.load(AtomicOrdering::Relaxed) {
                return Err("Refit cancelled".into());
            }
            for source in self.sources(c, slot, EQUIPMENT_SLOTS[slot], None) {
                if let Some(current) = c.equipment[slot] {
                    if matches!(source, AdviceSource::Buy(i) if i == current.item) {
                        continue;
                    }
                }
                let mut next = c.clone();
                if self.transaction(replace_gear(&mut next, self.catalog, slot, source))
                    && !accept(next, AdviceAction::ReplaceGear { slot, source })
                {
                    return Ok(false);
                }
            }
            let Some(parent) = c.equipment[slot] else {
                continue;
            };
            for (socket, category) in self.catalog.items[parent.item]
                .components
                .iter()
                .enumerate()
            {
                let old = c.modifications.get(&parent.id).and_then(|s| s[socket]);
                if old.is_some_and(|o| {
                    !valid_item(
                        &self.catalog.items[o.item],
                        self.profile.role,
                        slot,
                        self.request,
                    ) || (category == "augment" && self.request.augments == Augments::None)
                }) {
                    let mut next = c.clone();
                    if self.transaction(
                        next.extract_modification(self.catalog, parent, socket)
                            .map(|_| ()),
                    ) && !accept(next, AdviceAction::ExtractModule { parent, socket })
                    {
                        return Ok(false);
                    }
                }
                if category == "augment" && self.request.augments == Augments::None {
                    continue;
                }
                for source in self.sources(c, slot, category, Some(parent)) {
                    if source
                        .item(c)
                        .is_some_and(|i| old.is_some_and(|o| o.item == i))
                    {
                        continue;
                    }
                    let mut next = c.clone();
                    if self.transaction(replace_module(
                        &mut next,
                        self.catalog,
                        parent,
                        socket,
                        source,
                    )) && !accept(
                        next,
                        AdviceAction::ReplaceModule {
                            parent,
                            socket,
                            source,
                        },
                    ) {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum AdviceSource {
    Bag(u64),
    Bound(OwnedItem, usize),
    Buy(usize),
}
impl AdviceSource {
    fn item(self, c: &Character) -> Option<usize> {
        match self {
            Self::Bag(id) => c
                .inventory
                .iter()
                .flatten()
                .find(|o| o.id == id)
                .map(|o| o.item),
            Self::Bound(parent, socket) => c
                .modifications
                .get(&parent.id)?
                .get(socket)?
                .map(|o| o.item),
            Self::Buy(i) => Some(i),
        }
    }
    fn acquire(self, c: &mut Character, catalog: &Catalog) -> Result<usize, crate::ActionError> {
        match self {
            Self::Bag(id) => c
                .inventory
                .iter()
                .position(|o| o.is_some_and(|o| o.id == id))
                .ok_or(crate::ActionError::StaleItem),
            Self::Bound(parent, socket) => c.extract_modification(catalog, parent, socket),
            Self::Buy(i) => c.buy(catalog, i),
        }
    }
}

pub(super) fn replace_module(
    c: &mut Character,
    catalog: &Catalog,
    parent: OwnedItem,
    socket: usize,
    source: AdviceSource,
) -> Result<(), crate::ActionError> {
    let bag = source.acquire(c, catalog)?;
    let module = c.inventory[bag].ok_or(crate::ActionError::EmptySlot)?;
    if c.modifications
        .get(&parent.id)
        .is_some_and(|s| s[socket].is_some())
    {
        c.extract_modification(catalog, parent, socket)?;
    }
    let bag = c
        .inventory
        .iter()
        .position(|o| *o == Some(module))
        .ok_or(crate::ActionError::StaleItem)?;
    c.install_modification(catalog, parent, bag, module)?;
    Ok(())
}

pub(super) fn replace_gear(
    c: &mut Character,
    catalog: &Catalog,
    slot: usize,
    source: AdviceSource,
) -> Result<(), crate::ActionError> {
    let bag = source.acquire(c, catalog)?;
    let replacement = c.inventory[bag].ok_or(crate::ActionError::EmptySlot)?;
    let previous = c.equipment[slot];
    if previous.is_some() {
        c.unequip(catalog, slot)?;
    }
    let bag = c
        .inventory
        .iter()
        .position(|o| *o == Some(replacement))
        .ok_or(crate::ActionError::StaleItem)?;
    let destination = c.equip(catalog, bag)?;
    if destination != slot {
        c.equipment.swap(destination, slot);
    }
    if let Some(old) = previous {
        let sockets = c.modifications.get(&old.id).cloned().unwrap_or_default();
        for (socket, module) in sockets.into_iter().enumerate() {
            let Some(module) = module else {
                continue;
            };
            if catalog.items[module.item].is_archived() {
                continue;
            }
            let category = &catalog.items[module.item].category;
            if let Some(target) = catalog.items[replacement.item]
                .components
                .iter()
                .position(|c| c == category)
            {
                if c.modifications
                    .get(&replacement.id)
                    .is_none_or(|s| s[target].is_none())
                {
                    let bag = c.extract_modification(catalog, old, socket)?;
                    c.install_modification(catalog, replacement, bag, module)?;
                }
            }
        }
    }
    Ok(())
}

fn purchase_options(
    catalog: &Catalog,
    profile: &Discipline,
    request: &BuildRequest,
    slot: usize,
    category: &str,
) -> Vec<usize> {
    if category == "augment" && request.augments == Augments::None {
        return Vec::new();
    }
    if category == EQUIPMENT_SLOTS[slot] {
        if let Some(index) = request.modular.get(&slot) {
            return vec![*index];
        }
    }
    let mut options: Vec<_> = catalog
        .items
        .iter()
        .enumerate()
        .filter(|(_, i)| !i.is_archived() && i.category == category)
        .filter(|(_, i)| {
            if category == EQUIPMENT_SLOTS[slot] {
                gear_compatible(i, slot, profile, request)
                    && request.purchase_rank(i, profile) != (true, true)
            } else {
                valid_item(i, profile.role, slot, request)
            }
        })
        .map(|(i, _)| i)
        .collect();
    let tier = if category == "augment" {
        match request.augments {
            Augments::Rating(r) => Some(r),
            _ => options.iter().map(|i| catalog.items[*i].rating).min(),
        }
    } else {
        request
            .rating
            .filter(|_| category != "crystal")
            .or_else(|| {
                options
                    .iter()
                    .map(|i| catalog.items[*i].rating)
                    .filter(|r| *r <= build_defaults().target_rating)
                    .max()
            })
    };
    options.retain(|i| Some(catalog.items[*i].rating) == tier);
    super::build::distinct_purchases(catalog, options, request, profile)
}

/// Propose a refit of the actual character. The bounded search reports its
/// limits explicitly; `reached = false` is never a proof of global impossibility.
pub fn refit(
    catalog: &Catalog,
    current: &Character,
    request: &BuildRequest,
    locked: &[usize],
    cheapest: bool,
    cancel: &AtomicBool,
) -> Result<RefitResult, String> {
    let (search, character) = prepare(catalog, current, request, locked, cancel)?;
    let initial = search.candidate(character);
    let proved_noop = initial.reached();
    let mut best = initial.clone();
    let mut frontier = vec![initial];
    let mut seen = BTreeSet::new();
    seen.insert(best.key.clone());
    let mut inspected = 0;
    let mut truncated = false;
    let mut proved_best = proved_noop;
    if !proved_noop {
        for depth in 0..DEPTH {
            let mut next: Vec<Candidate> = Vec::new();
            for state in &frontier {
                let exhausted = search.neighbors(state, cancel, |c, _| {
                    inspected += 1;
                    let candidate = search.candidate(c);
                    if seen.insert(candidate.key.clone()) {
                        if candidate.compare(&best, cheapest).is_lt() {
                            best = candidate.clone();
                        }
                        if best.reached()
                            && best.cost == 0
                            && best.stat_changes == 0
                            && best.borrowed == 0
                            && best.touched.len() <= 1
                        {
                            // Initial gear failed; one touched slot and zero cost
                            // meet both theoretical objective lower bounds.
                            proved_best = true;
                            return false;
                        }
                        // Keep target diversity instead of permutations filling
                        // the beam. A merge explicitly forfeits completeness.
                        if let Some(old) = next.iter_mut().find(|old| {
                            old.raw_targets == candidate.raw_targets
                                && old.cost == candidate.cost
                                && old.touched.len() == candidate.touched.len()
                                && old.violations == candidate.violations
                        }) {
                            truncated = true;
                            if candidate.compare(old, cheapest).is_lt() {
                                *old = candidate;
                            }
                        } else {
                            next.push(candidate);
                        }
                        if next.len() > WIDTH * 2 {
                            next.sort_by(|a, b| a.compare(b, cheapest));
                            next.truncate(WIDTH);
                            truncated = true;
                        }
                    }
                    inspected < LIMIT
                })?;
                if !exhausted {
                    if !proved_best {
                        truncated = true;
                    }
                    break;
                }
            }
            if proved_best {
                break;
            }
            next.sort_by(|a, b| a.compare(b, cheapest));
            if next.len() > WIDTH {
                truncated = true;
                next.truncate(WIDTH);
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
            if inspected >= LIMIT {
                break;
            }
            if depth + 1 == DEPTH {
                truncated = true;
            }
        }
    }
    if cancel.load(AtomicOrdering::Relaxed) {
        return Err("Refit cancelled".into());
    }
    let reached = best.reached();
    let mut diagnostics = Vec::new();
    if best.violations > 0 {
        diagnostics.push(format!("{} equipment constraints remain unsatisfied (role/family/legendary effect/accuracy placement, explicit ratings, requested shell or augment removal); locked slots were preserved", best.violations));
    }
    if !reached && !search.editable.iter().any(|e| *e) {
        diagnostics.push("All equipment slots are locked or excluded from editing".into());
    }
    if !reached && current.balance == 0 {
        diagnostics
            .push("No purchase budget; only owned items and free transfers were considered".into());
    }
    if !reached && search.funds_rejections.get() > 0 {
        diagnostics.push(format!("{} candidate transactions exceeded the available balance; this does not prove that more credits alone would reach the targets", search.funds_rejections.get()));
    }
    if !reached && search.capacity_rejections.get() > 0 {
        diagnostics.push(format!(
            "{} candidate transactions required more free inventory space",
            search.capacity_rejections.get()
        ));
    }
    if !reached && current.inventory.iter().all(Option::is_some) {
        diagnostics.push(
            "Inventory is full; normal transactions requiring a free cell cannot proceed".into(),
        );
    }
    if truncated && !proved_best {
        diagnostics.push("Bounded search: best found candidate; neither global optimality nor impossibility is proved".into());
    }
    let stats = best.character.stats(catalog);
    Ok(RefitResult { character: best.character, reached, cost: best.cost,
        changed_slots: best.touched, stats, accuracy_shortfall: best.shortfall[0],
        alacrity_shortfall: best.shortfall[1] as i64, shield_shortfall: best.shortfall[2] as i64,
        constraint_violations: best.violations, search_complete: proved_best || !truncated,
        funds_rejections: search.funds_rejections.get(), capacity_rejections: search.capacity_rejections.get(),
        search_scope: format!("Actual owned gear and bag; purchases at requested/default category tiers; fixed current guild/stim unless requested; empty slots may remain empty when all targets are met; compatible sockets follow replaced parents. At most {DEPTH} gear/socket edits, {WIDTH} retained states per depth, {LIMIT} evaluated transactions, with target-state diversity pruning. Best found within this scope; no global optimum or impossibility claim."), inspected_states: inspected, diagnostics })
}

pub(super) fn prepare<'a>(
    catalog: &'a Catalog,
    current: &'a Character,
    request: &'a BuildRequest,
    locked: &[usize],
    cancel: &AtomicBool,
) -> Result<(Search<'a>, Character), String> {
    if matches!(request.augments, Augments::Split(_)) {
        return Err("Mixed augment ratings require a full rebuild".into());
    }
    if cancel.load(AtomicOrdering::Relaxed) {
        return Err("Refit cancelled".into());
    }
    if locked.iter().any(|s| *s >= 14) {
        return Err("Unknown locked equipment slot".into());
    }
    if request.slots.as_ref().is_some_and(|s| {
        s.is_empty()
            || s.iter().any(|s| *s >= 14)
            || s.iter().collect::<BTreeSet<_>>().len() != s.len()
    }) {
        return Err("Slots must contain distinct equipment destinations (0–13)".into());
    }
    for owned in current
        .inventory
        .iter()
        .chain(current.equipment.iter())
        .flatten()
        .chain(current.modifications.values().flatten().flatten())
    {
        if owned.item >= catalog.items.len() {
            return Err("Unknown owned catalog item".into());
        }
    }
    let mut ids = BTreeSet::new();
    for owned in current
        .inventory
        .iter()
        .chain(current.equipment.iter())
        .flatten()
        .chain(current.modifications.values().flatten().flatten())
    {
        if owned.id == 0 || !ids.insert(owned.id) {
            return Err("Duplicate or invalid owned item identity".into());
        }
    }
    if current.next_id == u64::MAX || ids.last().is_some_and(|id| *id >= current.next_id) {
        return Err("Invalid next owned item identity".into());
    }
    for (parent_id, sockets) in &current.modifications {
        let parent = current
            .inventory
            .iter()
            .chain(current.equipment.iter())
            .flatten()
            .find(|o| o.id == *parent_id)
            .ok_or("Modification parent is not owned")?;
        let layout = &catalog.items[parent.item].components;
        if sockets.len() != layout.len()
            || sockets
                .iter()
                .zip(layout)
                .any(|(m, category)| m.is_some_and(|m| catalog.items[m.item].category != *category))
        {
            return Err("Invalid owned socket layout".into());
        }
    }
    for (slot, owned) in current.equipment.iter().enumerate() {
        if owned.is_some_and(|o| catalog.items[o.item].category != EQUIPMENT_SLOTS[slot]) {
            return Err("Owned equipment is in an incompatible slot".into());
        }
    }
    let profile = resolve_discipline(&request.discipline)?;
    request.validate_armor_family(&profile)?;
    let guild = request.guild.unwrap_or(if current.buffs.guild_alacrity {
        GuildBonus::Alacrity
    } else if current.buffs.guild_critical {
        GuildBonus::Fortune
    } else {
        GuildBonus::None
    });
    // Refit targets always describe the complete actual equipment, even when
    // only a subset is editable.
    let mut full_request = request.clone();
    full_request.slots = None;
    let accuracy = full_request.accuracy_target_with_buffs(&profile, &current.buffs);
    accuracy.validate()?;
    let alacrity = full_request.alacrity_target(&profile, guild)?;
    let shield = request
        .shield_goal
        .unwrap_or(profile.stats_requirement.shield);
    if !(0..=1_000_000).contains(&shield) {
        return Err("Invalid shield target".into());
    }
    let mut character = current.clone();
    character.buffs.discipline_accuracy = profile.passive == Passive::Accuracy;
    character.buffs.discipline_alacrity = profile.passive == Passive::Alacrity;
    character.buffs.guild_alacrity = guild == GuildBonus::Alacrity;
    character.buffs.guild_critical = guild == GuildBonus::Fortune;
    if let Some(stim) = request.stim {
        choose_stim(profile.role, &character, catalog, accuracy, Some(stim))?;
        set_stim(&mut character, stim);
    } else {
        let incompatible = match profile.role {
            Role::Damage => character.buffs.stim_endurance,
            Role::Healer => character.buffs.stim_accuracy || character.buffs.stim_endurance,
            Role::Tank => character.buffs.stim_accuracy || character.buffs.stim_mastery,
        };
        if incompatible {
            let stim = choose_stim(profile.role, &character, catalog, accuracy, None)?;
            set_stim(&mut character, stim);
        }
    }
    let editable = std::array::from_fn(|s| {
        !locked.contains(&s)
            && request
                .slots
                .as_ref()
                .is_none_or(|slots| slots.contains(&s))
    });
    for (slot, index) in &request.modular {
        let item = catalog.items.get(*index).ok_or("Unknown requested shell")?;
        if item.is_archived()
            || *slot >= 14
            || item.category != EQUIPMENT_SLOTS[*slot]
            || !item.components.iter().any(|c| c != "augment")
            || !valid_item(item, profile.role, *slot, request)
            || !super::build::kalikoran_compatible(item, *slot, &profile, request)
        {
            return Err("Requested shell is incompatible with slot".into());
        }
    }
    let mut purchases = BTreeMap::new();
    for slot in 0..14 {
        if !editable[slot] {
            continue;
        }
        let categories: BTreeSet<_> = catalog
            .items
            .iter()
            .filter(|i| i.category == EQUIPMENT_SLOTS[slot])
            .flat_map(|i| i.components.iter().map(String::as_str))
            .chain(std::iter::once(EQUIPMENT_SLOTS[slot]))
            .collect();
        for category in categories {
            purchases.insert(
                (slot, category.to_owned()),
                purchase_options(catalog, &profile, request, slot, category),
            );
        }
    }
    let purchase_ranks = catalog
        .items
        .iter()
        .map(|item| request.purchase_rank(item, &profile))
        .collect();
    let search = Search {
        purchase_ranks,
        catalog,
        original: current,
        request,
        profile,
        accuracy,
        alacrity,
        shield,
        editable,
        purchases,
        funds_rejections: Cell::new(0),
        capacity_rejections: Cell::new(0),
    };
    Ok((search, character))
}
