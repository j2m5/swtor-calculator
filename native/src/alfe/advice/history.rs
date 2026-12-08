use super::super::ToolReport;
use super::*;
use std::collections::BTreeMap;
use swtor_core::saves::{StoredTurn, TurnStatus};

impl AdviceContext {
    pub(crate) fn restore(turns: &[StoredTurn], latest: &str) -> Self {
        let Some(index) = turns.iter().position(|t| t.id == latest) else {
            return Self::default();
        };
        if index + 1 != turns.len() || turns[index].status != TurnStatus::Pending {
            return Self::default();
        }
        let mut context = Self {
            turn_id: Some(latest.into()),
            ..Self::default()
        };
        let mut aliases = BTreeMap::new();
        for (position, turn) in turns[..index].iter().enumerate() {
            if turn.status != TurnStatus::Done {
                continue;
            }
            let Ok(raw) = serde_json::from_str::<Vec<Value>>(&turn.reports) else {
                continue;
            };
            let reports: Vec<_> = raw
                .into_iter()
                .enumerate()
                .filter_map(|(n, r)| serde_json::from_value::<ToolReport>(r).ok().map(|r| (n, r)))
                .collect();
            for (n, report) in &reports {
                if matches!(report.tool.as_str(), "analyze_gear" | "plan_augments")
                    && report.result["source"] == "calculator"
                    && report.result["simulation"] == true
                    && report.result.get("error").is_none()
                {
                    let Ok(mut receipt) =
                        serde_json::from_value::<AdviceReceipt>(report.result["offer"].clone())
                    else {
                        continue;
                    };
                    if receipt.version != 1
                        || match &receipt.analysis {
                            AdviceAnalysis::Gear(_) => {
                                !matches!(receipt.request, AdviceOrder::Gear(_))
                            }
                            AdviceAnalysis::Augments(a) => {
                                !matches!(receipt.request, AdviceOrder::Augments(_))
                                    || a.options.iter().any(|o| {
                                        o.safe_prefix_replacements.len() != o.option.stages.len()
                                            || o.safe_prefix_replacements
                                                .windows(2)
                                                .any(|w| w[0] >= w[1])
                                            || o.safe_prefix_replacements
                                                .last()
                                                .is_some_and(|n| *n != o.replacements)
                                    })
                            }
                        }
                        || receipt.options().iter().any(|o| {
                            o.baseline != receipt.baseline
                                || o.changed_slots.iter().any(|s| *s >= 14)
                                || o.stages
                                    .iter()
                                    .any(|s| s.changed_slots.iter().any(|s| *s >= 14))
                        })
                    {
                        continue;
                    }
                    let old = receipt.analysis_id.clone();
                    if old.starts_with("analysis-") {
                        receipt.analysis_id = format!("{}/report-{n}", turn.id);
                    }
                    aliases.insert(old, receipt.analysis_id.clone());
                    if let AdviceOrigin::Option { analysis_id, .. } = &mut receipt.origin {
                        if let Some(id) = aliases.get(analysis_id) {
                            *analysis_id = id.clone();
                        }
                        if !context
                            .receipts
                            .iter()
                            .any(|r| r.analysis_id == *analysis_id)
                        {
                            continue;
                        }
                    }
                    let id = receipt.analysis_id.clone();
                    if !context
                        .receipts
                        .iter()
                        .any(|r| r.analysis_id == receipt.analysis_id)
                    {
                        context.receipts.push(receipt);
                    }
                    // Reusing an old ID changes the displayed/default plan,
                    // without creating or renumbering an analysis.
                    context.offer_shown(&id);
                }
                if report.tool == "explain_gear" && report.result.get("error").is_none() {
                    let raw = report.result["analysis_id"].as_str().unwrap_or_default();
                    let id = aliases.get(raw).map(String::as_str).unwrap_or(raw);
                    context.explanation_shown(id, report.arguments["option_id"].as_str());
                }
                if report.tool == "apply_gear_advice"
                    && report.result["simulation"] == false
                    && report.result.get("error").is_none()
                {
                    // The old proposal remains available as historical evidence;
                    // its exact baseline prevents replaying the old confirmation.
                    context.focus = None;
                    context.applied = serde_json::from_value(report.result["after"].clone()).ok();
                    context.applied_order =
                        serde_json::from_value(report.arguments["order"].clone()).ok();
                }
                if position + 1 == index
                    && report.tool == "gear_advice_selection"
                    && report.result["question"] == turn.answer
                    && !turn.reply_options().is_empty()
                {
                    context.pending = serde_json::from_value::<application::Pending>(
                        report.result["pending"].clone(),
                    )
                    .ok()
                    .filter(|p| p.matches(&turn.reply_options(), &context));
                }
            }
        }
        context
    }
}
