//! Partial target-rating upgrades on the actual equipped sockets.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AugmentQuantity {
    NewPurchases(usize),
    ExactReplacements(usize),
    UpToReplacements(usize),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AugmentRequest {
    pub advice: AdviceRequest,
    pub target_rating: u32,
    pub quantity: AugmentQuantity,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AugmentOption {
    pub option: AdviceOption,
    pub replacements: usize,
    pub owned_installations: usize,
    /// Cumulative replacements after each complete, independently safe stage.
    pub safe_prefix_replacements: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AugmentAdvice {
    pub request: AugmentRequest,
    pub baseline_stats: Stats,
    pub goals: AdviceGoals,
    pub eligible_sockets: usize,
    pub options: Vec<AugmentOption>,
    pub search_complete: bool,
    pub inspected_states: usize,
    pub search_scope: String,
    pub funds_rejections: usize,
    pub capacity_rejections: usize,
    pub diagnostics: Vec<String>,
}

#[derive(Clone)]
struct Upgrade {
    candidate: refit::Candidate,
    actions: Vec<AdviceAction>,
    matches: usize,
}

fn compare_upgrade(search: &refit::Search<'_>, a: &Upgrade, b: &Upgrade) -> Ordering {
    compare_stats(search, &a.candidate, &b.candidate)
        .then_with(|| a.candidate.cost.cmp(&b.candidate.cost))
        .then_with(|| a.actions.len().cmp(&b.actions.len()))
        .then_with(|| b.matches.cmp(&a.matches))
        .then_with(|| a.candidate.key.cmp(&b.candidate.key))
}

/// Deterministic bounded search. Only lower-rated or empty equipped augment
/// sockets are eligible; a target-rating item already installed is never a new
/// purchase or a replacement. Owned target augments in the bag (including those
/// bound to unequipped bag gear) can be installed in addition to the buy cap.
pub fn plan_augments(
    catalog: &Catalog,
    current: &Character,
    request: &AugmentRequest,
    cancel: &AtomicBool,
) -> Result<AugmentAdvice, String> {
    let mut order = request.advice.clone();
    if order.limits.max_states > 80_000
        || order.limits.beam_width == 0
        || order.limits.beam_width > 256
    {
        return Err("Invalid augment search limits".into());
    }
    // This rating describes new installations, not every existing socket.
    order.request.augments = Augments::Lowest;
    let max_edits = match request.quantity {
        AugmentQuantity::NewPurchases(n) => {
            order.limits.max_purchases = order.limits.max_purchases.min(n);
            14
        }
        AugmentQuantity::ExactReplacements(n) | AugmentQuantity::UpToReplacements(n) => n.min(14),
    };
    order.limits.max_edits = max_edits;
    let (search, prepared) = refit::prepare(
        catalog,
        current,
        &order.request,
        &order.locked_slots,
        cancel,
    )?;
    if prepared.buffs != current.buffs {
        return Err("Augment upgrades preserve current buffs; confirm matching discipline, guild and stim choices first".into());
    }
    let targets: Vec<_> = catalog
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item.category == "augment"
                && item.rating == request.target_rating
                && !item.is_archived()
        })
        .map(|(i, _)| i)
        .collect();
    if targets.is_empty() {
        return Err("Target augment rating is not available in the catalog".into());
    }
    let sockets: Vec<_> = current
        .equipment
        .iter()
        .enumerate()
        .filter(|(slot, _)| search.editable[*slot])
        .filter_map(|(slot, owned)| owned.map(|owned| (slot, owned)))
        .flat_map(|(slot, parent)| {
            catalog.items[parent.item]
                .components
                .iter()
                .enumerate()
                .filter(|(_, category)| *category == "augment")
                .filter_map(move |(socket, _)| {
                    let old = current
                        .modifications
                        .get(&parent.id)
                        .and_then(|v| v[socket]);
                    old.is_none_or(|o| catalog.items[o.item].rating < request.target_rating)
                        .then_some((slot, parent, socket))
                })
        })
        .collect();
    let mut report = AugmentAdvice {
        request: request.clone(), baseline_stats: current.stats(catalog), goals: goals(&search, current),
        eligible_sockets: sockets.len(), options: Vec::new(), search_complete: true, inspected_states: 0,
        search_scope: format!("Lower-rated/empty equipped augment sockets; target rating {}; forward and reverse socket orders; at most {} replacements, {} transactions, {} retained states per socket. Owned sources are free bag copies or modules on unequipped bag gear; installed target augments remain in place. Completeness is only within these orders and sources.", request.target_rating, max_edits, order.limits.max_states, order.limits.beam_width),
        funds_rejections: 0, capacity_rejections: 0, diagnostics: Vec::new(),
    };
    if let AugmentQuantity::ExactReplacements(n) = request.quantity {
        if n > sockets.len() {
            report.diagnostics.push(format!(
                "Exactly {n} replacements is impossible: only {} eligible sockets",
                sockets.len()
            ));
            return Ok(report);
        }
    }
    let initial = Upgrade {
        candidate: evaluate(&search, current.clone()),
        actions: Vec::new(),
        matches: 0,
    };
    let accepts = |n: usize| match request.quantity {
        AugmentQuantity::ExactReplacements(want) => n == want,
        _ => n <= max_edits,
    };
    // Keep distinct best zero-purchase and purchased alternatives. Complete
    // candidates are recorded immediately, including when cancellation occurs.
    let mut best: [Option<Upgrade>; 2] = [None, None];
    let record = |node: &Upgrade, best: &mut [Option<Upgrade>; 2]| {
        if accepts(node.actions.len()) {
            let bucket = usize::from(purchases(current, &node.candidate.character) > 0);
            if best[bucket]
                .as_ref()
                .is_none_or(|old| compare_upgrade(&search, node, old).is_lt())
            {
                best[bucket] = Some(node.clone());
            }
        }
    };
    record(&initial, &mut best);
    'orders: for reverse in [false, true] {
        let mut positions = sockets.clone();
        if reverse {
            positions.reverse();
        }
        let mut frontier = vec![initial.clone()];
        for (slot, parent, socket) in positions {
            let mut next = Vec::new();
            for node in &frontier {
                next.push(node.clone()); // Keeping this socket preserves its exact identity.
                if node.actions.len() >= max_edits {
                    continue;
                }
                let c = &node.candidate.character;
                let compatible = |i: usize| {
                    targets.contains(&i)
                        && build::role_item(&catalog.items[i], search.profile.role)
                        && build::slot_item(
                            &catalog.items[i],
                            slot,
                            search.profile.role,
                            &order.request,
                        )
                };
                let mut sources = Vec::new();
                for owned in c.inventory.iter().flatten() {
                    if compatible(owned.item) {
                        sources.push(AdviceSource::Bag(owned.id));
                    }
                    if let Some(modules) = c.modifications.get(&owned.id) {
                        for (s, module) in modules.iter().enumerate() {
                            if module.is_some_and(|o| compatible(o.item)) {
                                sources.push(AdviceSource::Bound(*owned, s));
                            }
                        }
                    }
                }
                if purchases(current, c) < order.limits.max_purchases {
                    sources.extend(
                        targets
                            .iter()
                            .copied()
                            .filter(|i| compatible(*i))
                            .map(AdviceSource::Buy),
                    );
                }
                for source in sources {
                    if cancel.load(AtomicOrdering::Relaxed)
                        || report.inspected_states >= order.limits.max_states
                    {
                        report.search_complete = false;
                        break 'orders;
                    }
                    report.inspected_states += 1;
                    let mut upgraded = c.clone();
                    match refit::replace_module(&mut upgraded, catalog, parent, socket, source) {
                        Ok(()) => {}
                        Err(crate::ActionError::InsufficientFunds) => {
                            report.funds_rejections += 1;
                            continue;
                        }
                        Err(crate::ActionError::InventoryFull) => {
                            report.capacity_rejections += 1;
                            continue;
                        }
                        Err(_) => continue,
                    }
                    let module = upgraded.modifications[&parent.id][socket].unwrap();
                    let stats = catalog.items[module.item].stats;
                    let mut shell = catalog.items[parent.item].stats;
                    for (s, other) in upgraded.modifications[&parent.id].iter().enumerate() {
                        if s != socket {
                            if let Some(other) = other {
                                shell += catalog.items[other.item].stats;
                            }
                        }
                    }
                    let matches = usize::from(
                        (stats.accuracy > 0 && shell.accuracy > 0)
                            || (stats.alacrity > 0 && shell.alacrity > 0)
                            || (stats.critical > 0 && shell.critical > 0)
                            || (stats.shield > 0 && shell.shield > 0)
                            || (stats.absorb > 0 && shell.absorb > 0)
                            || (stats.defense > 0 && shell.defense > 0),
                    );
                    let candidate = evaluate(&search, upgraded);
                    if !within(&order, current, &candidate) {
                        continue;
                    }
                    let mut actions = node.actions.clone();
                    actions.push(AdviceAction::ReplaceModule {
                        parent,
                        socket,
                        source,
                    });
                    let new = Upgrade {
                        candidate,
                        actions,
                        matches: node.matches + matches,
                    };
                    record(&new, &mut best);
                    next.push(new);
                }
            }
            next.sort_by(|a, b| compare_upgrade(&search, a, b));
            let mut seen = BTreeSet::new();
            next.retain(|n| seen.insert(n.candidate.key.clone()));
            if next.len() > order.limits.beam_width {
                report.search_complete = false;
                // Preserve budget/count diversity so cheap/free intermediate
                // paths and longer exact requests survive a narrow beam.
                let mut buckets = BTreeSet::new();
                let mut selected = Vec::new();
                let mut rest = Vec::new();
                for n in next {
                    if buckets.insert((purchases(current, &n.candidate.character), n.actions.len()))
                    {
                        selected.push(n);
                    } else {
                        rest.push(n);
                    }
                }
                selected.extend(rest);
                selected.truncate(order.limits.beam_width);
                frontier = selected;
            } else {
                frontier = next;
            }
        }
    }
    let mut best: Vec<_> = best.into_iter().flatten().collect();
    best.sort_by(|a, b| compare_upgrade(&search, a, b));
    for node in best {
        let option = build_advice_option(catalog, current, &order, &node.actions)?;
        let mut total = 0;
        let safe_prefix_replacements = option
            .stages
            .iter()
            .map(|stage| {
                total += stage.actions.len();
                total
            })
            .collect();
        report.options.push(AugmentOption {
            owned_installations: node.actions.len() - option.purchases,
            replacements: node.actions.len(),
            option,
            safe_prefix_replacements,
        });
    }
    if !report.search_complete {
        report.diagnostics.push("Among checked variants only: search limits or cancellation prevent an optimum or impossibility claim".into());
    }
    if report.options.iter().all(|o| !o.option.reached) {
        report.diagnostics.push(
            "No checked plan meets every mandatory target; no applicable stages are offered".into(),
        );
    }
    Ok(report)
}
