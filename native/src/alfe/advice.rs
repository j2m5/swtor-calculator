//! Read-only model tools. Full replay receipts never enter provider messages.
use super::{BuildContext, ChatMessage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use swtor_core::{alfe::*, Catalog, Character};
#[path = "advice/application.rs"]
mod application;
#[path = "advice/evidence.rs"]
mod evidence;
#[path = "advice/history.rs"]
mod history;
#[path = "advice/inputs.rs"]
mod inputs;
#[path = "advice/ordering.rs"]
mod ordering;
pub(super) use application::route;
pub(super) fn schemas() -> Vec<Value> {
    inputs::schemas()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AdviceOrigin {
    Equipped,
    Option {
        analysis_id: String,
        option_id: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AdviceOrder {
    Gear(AdviceRequest),
    Augments(AugmentRequest),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AdviceAnalysis {
    Gear(GearAdvice),
    Augments(AugmentAdvice),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct AdviceReceipt {
    pub version: u32,
    pub analysis_id: String,
    pub origin: AdviceOrigin,
    pub baseline: Character,
    pub request: AdviceOrder,
    pub analysis: AdviceAnalysis,
}
impl AdviceReceipt {
    pub(crate) fn order(&self) -> &AdviceRequest {
        match &self.request {
            AdviceOrder::Gear(r) => r,
            AdviceOrder::Augments(r) => &r.advice,
        }
    }
    pub(crate) fn options(&self) -> Vec<&AdviceOption> {
        match &self.analysis {
            AdviceAnalysis::Gear(r) => r.options.iter().collect(),
            AdviceAnalysis::Augments(r) => r.options.iter().map(|o| &o.option).collect(),
        }
    }
    pub(crate) fn option(&self, id: &str) -> Result<(usize, &AdviceOption), String> {
        let index = id
            .strip_prefix("option-")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|i| i.checked_sub(1))
            .ok_or("Unknown option reference")?;
        self.options()
            .get(index)
            .copied()
            .map(|o| (index, o))
            .ok_or_else(|| "Unknown option reference".into())
    }
    pub(crate) fn facts(&self, catalog: &Catalog) -> Value {
        evidence::facts(self, catalog)
    }
}

/// Populated only from calculator-owned reports, never from assistant prose.
#[derive(Clone, Default)]
pub(crate) struct AdviceContext {
    pub receipts: Vec<AdviceReceipt>,
    latest_analysis: Option<String>,
    turn_id: Option<String>,
    focus: Option<(String, String)>,
    pending: Option<application::Pending>,
    applied: Option<Character>,
    applied_order: Option<AdviceRequest>,
}
impl AdviceContext {
    pub(crate) fn find(&self, id: Option<&str>) -> Result<&AdviceReceipt, String> {
        match id {
            Some(id) => self.receipts.iter().find(|r| r.analysis_id == id),
            None => self
                .latest_analysis
                .as_deref()
                .and_then(|id| self.receipts.iter().find(|r| r.analysis_id == id))
                .or_else(|| self.receipts.last()),
        }
        .ok_or_else(|| {
            "No matching calculated alternative in this chat; ask which analysis to inspect".into()
        })
    }
    fn offer_shown(&mut self, id: &str) {
        self.latest_analysis = Some(id.into());
        self.focus = None;
        self.applied = None;
        self.applied_order = None;
    }
    fn explanation_shown(&mut self, id: &str, option: Option<&str>) {
        if !self
            .find(Some(id))
            .is_ok_and(|r| option.is_none_or(|option| r.option(option).is_ok()))
        {
            return;
        }
        self.latest_analysis = Some(id.into());
        if let Some(option) = option {
            self.focus = Some((id.into(), option.into()));
        } else if self
            .focus
            .as_ref()
            .is_some_and(|(selected, _)| selected != id)
        {
            self.focus = None;
        }
    }
    pub(super) fn model_facts(&self, catalog: &Catalog, current: &Character) -> Value {
        let latest = self.find(None).ok().map(|r| r.analysis_id.as_str());
        self.receipts
            .iter()
            .filter(|r| Some(r.analysis_id.as_str()) == latest)
            .chain(
                self.receipts
                    .iter()
                    .rev()
                    .filter(|r| Some(r.analysis_id.as_str()) != latest),
            )
            .take(6)
            .map(|r| {
                let mut facts = r.facts(catalog);
                let object = facts.as_object_mut().unwrap();
                object.remove("contributions");
                object.remove("search_scope");
                object.remove("request");
                if let Some(options) = object.get_mut("options").and_then(Value::as_array_mut) {
                    for option in options {
                        let o = option.as_object_mut().unwrap();
                        o.remove("changes");
                        if let Some(stages) = o.get_mut("stages").and_then(Value::as_array_mut) {
                            for stage in stages {
                                stage.as_object_mut().unwrap().remove("stats");
                            }
                        }
                    }
                }
                facts["matches_current_character"] = json!(r.baseline == *current);
                facts["default_analysis"] = json!(Some(r.analysis_id.as_str()) == latest);
                facts["analysis_number"] = json!(
                    self.receipts
                        .iter()
                        .position(|stored| stored.analysis_id == r.analysis_id)
                        .unwrap()
                        + 1
                );
                facts
            })
            .collect()
    }
}

/// Broad discussion gate only; semantic choice of analysis remains with the model.
pub(super) fn discussion(messages: &[ChatMessage]) -> bool {
    let text = messages
        .last()
        .map(|m| m.content.to_lowercase())
        .unwrap_or_default();
    if ["дешев", "дешёв", "cheapest", "cheaper", "minimum cost"]
        .iter()
        .any(|w| text.contains(w))
    {
        return false;
    }
    super::game_tools::is_advice(&text)
        || [
            "могу купить",
            "can afford",
            "could afford",
            "бюджет",
            "budget",
        ]
        .iter()
        .any(|w| text.contains(w))
}

pub(super) fn equipped_discussion(
    messages: &[ChatMessage],
    current: &Character,
    context: &AdviceContext,
) -> bool {
    if current.equipment.iter().all(Option::is_none) {
        return !context.receipts.is_empty();
    }
    let text = messages
        .last()
        .map(|m| m.content.to_lowercase())
        .unwrap_or_default();
    !context.receipts.is_empty()
        || [
            "my ",
            "equipped",
            "current gear",
            "мой ",
            "моего",
            "у меня",
            "надет",
            "откуда",
        ]
        .iter()
        .any(|w| text.contains(w))
}

pub(super) fn owned_reference(messages: &[ChatMessage], current: &Character) -> bool {
    let text = messages
        .last()
        .map(|m| m.content.to_lowercase())
        .unwrap_or_default();
    if !["owned", "bag", "из сумк", "экземпляр"]
        .iter()
        .any(|w| text.contains(w))
    {
        return false;
    }
    let ids: Vec<u64> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|s| s.parse().ok())
        .collect();
    current
        .equipment
        .iter()
        .chain(current.inventory.iter())
        .flatten()
        .any(|owned| ids.contains(&owned.id))
}

pub(super) fn references_option(messages: &[ChatMessage], context: &AdviceContext) -> bool {
    let text = messages
        .last()
        .map(|m| m.content.to_lowercase())
        .unwrap_or_default();
    !context.receipts.is_empty()
        && (["option", "alternative", "вариант"]
            .iter()
            .any(|w| text.contains(w))
            || context
                .receipts
                .iter()
                .any(|r| text.contains(&r.analysis_id.to_lowercase())))
}

pub(super) fn simulation(
    catalog: &Catalog,
    before: &Character,
    after: &Character,
    ru: bool,
) -> String {
    let labels = super::summary_slot_labels(ru);
    let changed: Vec<_> = (0..14)
        .filter(|&slot| {
            before.equipment[slot] != after.equipment[slot]
                || before.equipment[slot].is_some_and(|o| {
                    before.modifications.get(&o.id) != after.modifications.get(&o.id)
                })
        })
        .map(|s| labels[s])
        .collect();
    let a = before.stats(catalog);
    let b = after.stats(catalog);
    let subject = if changed.is_empty() {
        if ru {
            "Баффы или содержимое сумки".into()
        } else {
            "Buffs or bag contents".into()
        }
    } else {
        changed.join(", ")
    };
    if ru {
        format!("Примерка: {subject}. Точность {} → {} ({:+}), алакрити {} → {} ({:+}), крит {} → {} ({:+}). Стоимость {} кредитов. Персонаж не изменён.",a.buffed_accuracy,b.buffed_accuracy,b.buffed_accuracy-a.buffed_accuracy,a.alacrity,b.alacrity,b.alacrity-a.alacrity,a.buffed_critical,b.buffed_critical,b.buffed_critical-a.buffed_critical,before.balance.saturating_sub(after.balance))
    } else {
        format!("Preview: {subject}. Accuracy {} → {} ({:+}), alacrity {} → {} ({:+}), critical {} → {} ({:+}). Cost {} credits. The character is unchanged.",a.buffed_accuracy,b.buffed_accuracy,b.buffed_accuracy-a.buffed_accuracy,a.alacrity,b.alacrity,b.alacrity-a.alacrity,a.buffed_critical,b.buffed_critical,b.buffed_critical-a.buffed_critical,before.balance.saturating_sub(after.balance))
    }
}

pub(super) struct Session {
    pub context: AdviceContext,
    pub answer: Option<String>,
    selected: Vec<String>,
    computed: std::collections::BTreeSet<String>,
    schedules: Vec<String>,
}
impl Session {
    pub fn new(context: &AdviceContext) -> Self {
        Self {
            context: context.clone(),
            answer: None,
            selected: Vec::new(),
            computed: Default::default(),
            schedules: Vec::new(),
        }
    }
    pub fn execute(
        &mut self,
        name: &str,
        args: &Value,
        catalog: &Catalog,
        current: &Character,
        build: &BuildContext,
        conversation: &[ChatMessage],
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        let russian = super::language::russian(conversation);
        self.answer = None;
        if name == "explain_gear" {
            let selection: evidence::Selection = serde_json::from_value(args.clone())
                .map_err(|e| format!("Invalid evidence selection: {e}"))?;
            let receipt = self.context.find(selection.analysis_id.as_deref())?;
            let text = evidence::explain(
                receipt,
                &selection,
                &self.context,
                catalog,
                current,
                russian,
            )?;
            if !self.selected.contains(&text) {
                self.selected.push(text.clone());
            }
            if self.computed.contains(&receipt.analysis_id) {
                let schedule =
                    evidence::schedule(receipt, selection.option_id.as_deref(), catalog, russian)?;
                if !schedule.is_empty() && !self.schedules.contains(&schedule) {
                    self.schedules.push(schedule);
                }
            }
            let mut shown = std::collections::BTreeSet::new();
            self.answer = Some(
                self.schedules
                    .iter()
                    .chain(self.selected.iter())
                    .map(|t| {
                        t.lines()
                            .filter(|line| {
                                if line.starts_with("Result among the checked")
                                    || line.starts_with("Результат среди проверенных")
                                {
                                    shown.insert((*line).to_owned())
                                } else {
                                    true
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            );
            let id = receipt.analysis_id.clone();
            let result =
                json!({"source":"calculator","analysis_id":id,"text":text,"simulation":true});
            self.context
                .explanation_shown(&id, selection.option_id.as_deref());
            return Ok(result);
        }
        self.selected.clear();
        self.schedules.clear();
        let input: inputs::Input = serde_json::from_value(args.clone())
            .map_err(|e| format!("Invalid advice input: {e}"))?;
        let prior = if input.fresh.unwrap_or(false)
            || (input.analysis_id.is_none()
                && input.base_option_id.is_none()
                && self.context.applied.as_ref() == Some(current))
        {
            None
        } else if input.analysis_id.is_some() || !self.context.receipts.is_empty() {
            Some(self.context.find(input.analysis_id.as_deref())?)
        } else {
            None
        };
        let prior = if input.base_option_id.is_none() {
            let mut original = prior;
            for _ in 0..self.context.receipts.len() {
                match original.map(|r| &r.origin) {
                    Some(AdviceOrigin::Option { analysis_id, .. }) => {
                        original = Some(self.context.find(Some(analysis_id))?)
                    }
                    _ => break,
                }
            }
            original
        } else {
            prior
        };
        let (baseline, origin) = if let Some(option_id) = &input.base_option_id {
            let receipt = prior.ok_or("A base option requires its analysis reference")?;
            let (_, option) = receipt.option(option_id)?;
            (
                option.character.clone(),
                AdviceOrigin::Option {
                    analysis_id: receipt.analysis_id.clone(),
                    option_id: option_id.clone(),
                },
            )
        } else if let Some(receipt) = prior {
            // A new alternative uses the original basis, not the last candidate.
            // A changed active character requires a deliberate fresh analysis.
            if receipt.baseline != *current && !input.historical.unwrap_or(false) {
                return Err("The active character changed. Use fresh=true to analyze current equipment, or historical=true to compare the saved basis without applying it".into());
            }
            (receipt.baseline.clone(), receipt.origin.clone())
        } else {
            (current.clone(), AdviceOrigin::Equipped)
        };
        if baseline.equipment.iter().all(Option::is_none) {
            return Err("No equipped gear to analyze".into());
        }
        let inherited = prior
            .map(|r| &r.order().request)
            .or_else(|| {
                self.context
                    .applied_order
                    .as_ref()
                    .filter(|_| self.context.applied.as_ref() == Some(current))
                    .map(|o| &o.request)
            })
            .or_else(|| build.active_request(catalog, &baseline));
        let order = inputs::order(
            &input,
            inherited,
            prior.map(AdviceReceipt::order).or_else(|| {
                self.context
                    .applied_order
                    .as_ref()
                    .filter(|_| self.context.applied.as_ref() == Some(current))
            }),
            &baseline,
            conversation,
        )?;
        let (request, analysis) = match name {
            "analyze_gear" => {
                if input.target_rating.is_some() || input.quantity.is_some() {
                    return Err("Use plan_augments for partial augment upgrades".into());
                }
                let analysis = analyze_gear(catalog, &baseline, &order, cancel)?;
                (AdviceOrder::Gear(order), AdviceAnalysis::Gear(analysis))
            }
            "plan_augments" => {
                let request = AugmentRequest {
                    advice: order,
                    target_rating: input.target_rating.ok_or("Which augment rating?")?,
                    quantity: input.quantity.ok_or(
                        "Specify a purchase budget, exact replacements or up-to replacements",
                    )?,
                };
                if !input.fresh.unwrap_or(false) {
                    if let Some(receipt) = self.context.receipts.iter().rev().find(|r| {
                        r.version == 1
                            && r.baseline == baseline
                            && r.origin == origin
                            && matches!(&r.request, AdviceOrder::Augments(previous) if previous == &request)
                    }) {
                        super::cancelled(cancel)?;
                        // This is the already displayed historical calculation,
                        // not a new plan or a new schedule for this turn.
                        self.answer = Some(evidence::explain(
                            receipt,
                            &Default::default(),
                            &self.context,
                            catalog,
                            current,
                            russian,
                        )?);
                        let id = receipt.analysis_id.clone();
                        let result = json!({
                            "source": "calculator",
                            "simulation": true,
                            "reused": true,
                            "analysis_id": id,
                            "facts": receipt.facts(catalog),
                            "offer": receipt,
                        });
                        self.context.offer_shown(&id);
                        return Ok(result);
                    }
                }
                let analysis = plan_augments(catalog, &baseline, &request, cancel)?;
                (
                    AdviceOrder::Augments(request),
                    AdviceAnalysis::Augments(analysis),
                )
            }
            _ => return Err("Unknown advice tool".into()),
        };
        let receipt = AdviceReceipt {
            version: 1,
            analysis_id: match &self.context.turn_id {
                Some(turn) => format!("{turn}/analysis-{}", self.context.receipts.len() + 1),
                None => format!("analysis-{}", self.context.receipts.len() + 1),
            },
            origin,
            baseline,
            request,
            analysis,
        };
        let facts = receipt.facts(catalog);
        let explanation = evidence::explain(
            &receipt,
            &evidence::Selection::default(),
            &self.context,
            catalog,
            current,
            russian,
        )?;
        let schedule = evidence::schedule(&receipt, None, catalog, russian)?;
        self.answer = Some(if schedule.is_empty() {
            explanation
        } else {
            format!("{schedule}\n\n{explanation}")
        });
        let result = json!({"source":"calculator","simulation":true,"facts":facts,"offer":receipt});
        self.computed.insert(receipt.analysis_id.clone());
        let id = receipt.analysis_id.clone();
        self.context.receipts.push(receipt);
        self.context.offer_shown(&id);
        Ok(result)
    }
}
