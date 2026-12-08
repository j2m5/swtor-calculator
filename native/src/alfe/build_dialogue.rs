//! Trusted build dialogue state is restored from SQLite, never from model prose.
use super::{
    build_choices::{BuildDraft, BuildField, BuildMode},
    cancelled, clarification, game_tools, language, ChatMessage, ToolReport, TurnResult,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use swtor_core::{
    alfe::{self, BuildRequest, DpsFit, DpsPriority, GameAction},
    saves::{StoredTurn, TurnStatus},
    Catalog, Character, Stats,
};

const STATE: &str = "build_choices_state";
const COMPLETE: &str = "build_choices_completed";

#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    draft: BuildDraft,
    question: String,
    options: Vec<String>,
    before: Character,
    #[serde(default)]
    page: usize,
    #[serde(default)]
    incomplete_split: Option<String>,
}

#[derive(Default)]
pub(crate) struct BuildContext {
    pub(super) advice: super::advice::AdviceContext,
    pending: Option<Pending>,
    completed: Option<BuildDraft>,
    applied: Option<(BuildRequest, Option<serde_json::Value>)>,
}
impl BuildContext {
    pub(crate) fn has_advice(&self) -> bool {
        !self.advice.receipts.is_empty()
    }
    pub(crate) fn restore(turns: &[StoredTurn], latest: &str) -> Self {
        let Some(index) = turns.iter().position(|t| t.id == latest) else {
            return Self::default();
        };
        if index + 1 != turns.len() || turns[index].status != TurnStatus::Pending {
            return Self::default();
        }
        let mut restored = Self::default();
        restored.advice = super::advice::AdviceContext::restore(turns, latest);
        let mut applied_refit = None;
        for (position, turn) in turns[..index].iter().enumerate().rev() {
            if turn.status != TurnStatus::Done {
                continue;
            }
            let reports =
                serde_json::from_str::<Vec<ToolReport>>(&turn.reports).unwrap_or_default();
            if position + 1 == index {
                restored.pending = reports
                    .iter()
                    .find(|r| r.tool == STATE)
                    .and_then(|r| serde_json::from_value::<Pending>(r.result.clone()).ok())
                    .filter(|state| state.question == turn.answer && state.options == turn.reply_options());
            }
            if restored.applied.is_none() {
                if let Some((request, snapshot)) = successful_refit(&reports) {
                    applied_refit = Some(request.clone());
                    restored.applied = Some((request, snapshot));
                }
            }
            if let Some((draft, snapshot)) = successful_assemble(turn, &reports) {
                if restored.applied.is_none() && draft.mode == BuildMode::Apply {
                    restored.applied = Some((draft.request.clone(), snapshot));
                }
                if restored.completed.is_none() {
                    restored.completed = Some(match applied_refit.as_ref() {
                        Some(request) if draft.mode == BuildMode::Apply
                            && request.discipline == draft.request.discipline => {
                            merge_applied_refit(draft, request)
                        }
                        _ => draft,
                    });
                }
            }
            if restored.completed.is_some() && restored.applied.is_some() {
                break;
            }
        }
        restored
    }

    /// Breaking away from a pending question must not inherit its equip permission.
    pub(super) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }
    /// Goals belong to the active build only while its actual loadout still matches.
    /// A preview and a later manually changed character cannot supply this proof.
    pub(super) fn active_request(
        &self,
        catalog: &Catalog,
        character: &Character,
    ) -> Option<&BuildRequest> {
        let (request, saved) = self.applied.as_ref()?;
        let saved = saved.as_ref()?;
        let current = game_tools::snapshot(catalog, character);
        // Raw rating totals and buffs are the exact inputs to every derived percentage.
        // Comparing those inputs also works across a JSON/SQLite float round trip.
        (saved["equipment"] == current["equipment"]
            && saved["buffs"] == current["buffs"]
            && saved["stats"]["raw"] == current["stats"]["raw"])
            .then_some(request)
    }
    pub(super) fn refit_helmet(&self, discipline: &str) -> Option<bool> {
        let prior = self.completed.as_ref()?;
        (prior.mode == BuildMode::Apply && prior.request.discipline == discipline)
            .then_some(prior.request.entity_helmet)
            .flatten()
    }
    pub(super) fn restores_rebuild(&self, text: &str) -> bool {
        self.completed.is_some() && rebuild(text)
    }
}

fn successful_refit(reports: &[ToolReport]) -> Option<(BuildRequest, Option<serde_json::Value>)> {
    if let Some(report) = reports.iter().find(|r| r.tool == "apply_gear_advice" && r.result["simulation"] == false && r.result.get("error").is_none()) {
        let request = serde_json::from_value::<BuildRequest>(report.arguments["request"].clone()).ok()?;
        return Some((request,report.result.get("character").cloned()));
    }
    if reports.iter().any(|r| r.result.get("error").is_some()) {
        return None;
    }
    let report = reports.iter().find(|r| {
        r.tool == "apply_current_refit" && r.result["simulation"] == false
            && r.result["reached"] == true
            && r.result["facts"].as_array().is_some_and(|facts| facts.iter().any(|f| f["action"] == "refit"))
    })?;
    let request = serde_json::from_value::<BuildRequest>(report.arguments["request"].clone()).ok()?;
    let profile = alfe::resolve_discipline(&request.discipline).ok()?;
    request.alacrity_target(&profile, request.guild.unwrap_or(alfe::GuildBonus::None)).ok()?;
    Some((request, report.result.get("character").cloned()))
}

fn merge_applied_refit(mut draft: BuildDraft, request: &BuildRequest) -> BuildDraft {
    let old = &mut draft.request;
    old.gcd = request.gcd.or(old.gcd);
    old.lightning_alacrity = request.lightning_alacrity.or(old.lightning_alacrity);
    draft
}

/// A partially rejected turn proves neither a completed variant nor an applied build.
fn successful_assemble(
    turn: &StoredTurn,
    reports: &[ToolReport],
) -> Option<(BuildDraft, Option<serde_json::Value>)> {
    if reports.iter().any(|r| {
        matches!(
            r.tool.as_str(),
            "prepare_actions" | "prepare_requested_build" | "buy_items" | "save_build"
        ) && r.result.get("error").is_some()
    }) {
        return None;
    }
    let completed = reports
        .iter()
        .find(|r| r.tool == COMPLETE)
        .and_then(|r| serde_json::from_value::<BuildDraft>(r.result.clone()).ok())
        .filter(|draft| matches!(draft.next_field(), None | Some(BuildField::EntityHelmet | BuildField::Gcd | BuildField::LightningAlacrity)));
    reports
        .iter()
        .filter(|r| {
            matches!(
                r.tool.as_str(),
                "prepare_requested_build"
                    | "simulate_requested_build"
                    | "prepare_actions"
                    | "simulate"
            ) && r.result.get("error").is_none()
                && r.result["facts"]
                    .as_array()
                    .is_some_and(|facts| facts.iter().any(|f| f["action"] == "assemble"))
        })
        .find_map(|report| {
            let mode = if report.result["simulation"] == true
                || matches!(
                    report.tool.as_str(),
                    "simulate" | "simulate_requested_build"
                ) {
                BuildMode::Preview
            } else {
                BuildMode::Apply
            };
            let draft = completed
                .as_ref()
                .filter(|draft| draft.mode == mode)
                .cloned()
                .or_else(|| {
                    // Legacy records contain the typed request rather than a completed marker.
                    let raw = report.arguments.get("request").or_else(|| {
                        report.arguments["actions"]
                            .as_array()?
                            .iter()
                            .find(|a| a["type"] == "assemble")?
                            .get("request")
                    })?;
                    let request = serde_json::from_value::<BuildRequest>(raw.clone()).ok()?;
                    if !request.is_full_build() {
                        return None;
                    }
                    Some(BuildDraft::from_request(
                        request,
                        mode,
                        language::russian(&[ChatMessage {
                            role: "user".into(),
                            content: turn.prompt.clone(),
                        }]),
                    ))
                })?;
            Some((draft, report.result.get("character").cloned()))
        })
}

#[cfg(test)]
mod restore_tests {
    use super::*;

    struct ExactRefitTool;
    impl super::super::ModelBackend for ExactRefitTool {
        fn next(
            &mut self,
            _: &[serde_json::Value],
            tools: &[serde_json::Value],
            _: &AtomicBool,
        ) -> Result<serde_json::Value, String> {
            let function = &tools[0]["function"];
            Ok(
                json!({"role":"assistant","tool_calls":[{"id":"refit","type":"function","function":{"name":function["name"],"arguments":function["parameters"]["enum"][0].to_string()}}]}),
            )
        }
    }

    fn finished(id: &str, result: &TurnResult) -> StoredTurn {
        let mut stored = turn(id, TurnStatus::Done, result.reports.clone());
        stored.answer = result.text.clone();
        stored
    }

    #[test]
    fn successful_refits_keep_verified_gcd_choices_after_multiple_changes() {
        use super::super::{pending_refit, refit, refit_choice};
        use alfe::{Augments, GcdTarget, GuildBonus, LightningAlacrity, Stim};
        let catalog = Catalog::load();
        let cancel = AtomicBool::new(false);
        for preview_first in [false, true] {
            let mut request = BuildRequest::for_discipline("Lightning/Telekinetics");
            request.gcd = Some(GcdTarget::Fast);
            request.lightning_alacrity = Some(LightningAlacrity::PolarityShift);
            request.augments = Augments::Rating(318);
            request.guild = Some(GuildBonus::None);
            request.stim = Some(Stim::Proficient);
            request.entity_helmet = Some(false);
            request.alacrity_reserve = Some(alfe::AlacrityReserve::None);
            request.dps_priority = Some(DpsPriority::Balanced);
            let original = alfe::assemble(&catalog, &request).unwrap();
            let mut receipt = assembled(&request, false);
            receipt.result["character"] = game_tools::snapshot(&catalog, &original);
            let mut history = vec![turn("assemble", TurnStatus::Done, vec![receipt])];
            let mut updated = request.clone();
            updated.alacrity_goal = Some(4000);
            let result = refit::run(
                &mut ExactRefitTool,
                &catalog,
                &original,
                &[ChatMessage {
                    role: "user".into(),
                    content: "Improve my current Lightning build, alacrity 4000, apply changes"
                        .into(),
                }],
                refit::Order {
                    request: updated.clone(),
                    locked: vec![],
                    cheapest: false,
                },
                !preview_first,
                &cancel,
                |_| {},
            )
            .unwrap();
            let applied = if preview_first {
                history.push(finished("preview", &result));
                history.push(turn("accept", TurnStatus::Pending, vec![]));
                history.last_mut().unwrap().prompt = "Apply changes".into();
                let offer = pending_refit(&history, "accept").unwrap();
                let result = refit_choice(
                    Some(&offer),
                    &catalog,
                    &original,
                    &[ChatMessage {
                        role: "user".into(),
                        content: "Apply changes".into(),
                    }],
                    &cancel,
                )
                .unwrap()
                .unwrap();
                history.pop();
                result
            } else {
                result
            };
            let current = applied.character.as_ref().unwrap();
            assert!(
                current.equipment != original.equipment
                    || current.modifications != original.modifications
            );
            history.push(finished("applied", &applied));
            history.push(turn("next", TurnStatus::Pending, vec![]));
            let context = BuildContext::restore(&history, "next");
            let restored = context
                .active_request(&catalog, current)
                .expect("successful refit must prove the current build");
            assert_eq!(restored.gcd, request.gcd);
            assert_eq!(restored.lightning_alacrity, request.lightning_alacrity);
            assert_eq!(
                context.completed.as_ref().unwrap().request.alacrity_goal,
                request.alacrity_goal
            );
            assert_eq!(
                context.completed.as_ref().unwrap().request.augments,
                request.augments
            );
            let next = super::super::run_with_backend_context(
                &mut ExactRefitTool,
                &catalog,
                current,
                &[ChatMessage {
                    role: "user".into(),
                    content: "Improve my current Lightning build, alacrity 4200, apply changes"
                        .into(),
                }],
                &context,
                &cancel,
                |_| {},
            )
            .unwrap();
            let actual = next
                .reports
                .iter()
                .find(|r| r.tool == "apply_current_refit")
                .unwrap();
            assert_eq!(actual.arguments["request"]["gcd"], "1.3");
            assert_eq!(
                actual.arguments["request"]["lightning_alacrity"],
                "polarity_shift"
            );
            history.pop();
            history.push(finished("second", &next));
            history.push(turn("third", TurnStatus::Pending, vec![]));
            let context = BuildContext::restore(&history, "third");
            let latest_character = next.character.as_ref().unwrap_or(current);
            assert_eq!(
                context
                    .active_request(&catalog, latest_character)
                    .unwrap()
                    .gcd,
                Some(GcdTarget::Fast)
            );
            let mut manually_changed = latest_character.clone();
            manually_changed.buffs.guild_alacrity = true;
            assert!(context
                .active_request(&catalog, &manually_changed)
                .is_none());
        }
    }

    #[test]
    fn no_op_apply_retains_a_new_lightning_policy_and_preview_or_invalid_refits_do_not() {
        use super::super::refit;
        use alfe::{Augments, GcdTarget, GuildBonus, LightningAlacrity, Stim};
        let catalog = Catalog::load();
        let cancel = AtomicBool::new(false);
        let mut request = BuildRequest::for_discipline("Lightning/Telekinetics");
        request.gcd = Some(GcdTarget::Fast);
        request.lightning_alacrity = Some(LightningAlacrity::PolarityShift);
        request.guild = Some(GuildBonus::None);
        request.stim = Some(Stim::Proficient);
        request.augments = Augments::Rating(318);
        request.dps_priority = Some(DpsPriority::Balanced);
        request.alacrity_reserve = Some(alfe::AlacrityReserve::None);
        request.entity_helmet = Some(false);
        let character = alfe::assemble(&catalog, &request).unwrap();
        let mut assembly = assembled(&request, false);
        assembly.result["character"] = game_tools::snapshot(&catalog, &character);
        let mut updated = request.clone();
        updated.lightning_alacrity = Some(LightningAlacrity::FullStacks);
        let apply = refit::run(
            &mut ExactRefitTool,
            &catalog,
            &character,
            &[ChatMessage {
                role: "user".into(),
                content: "Improve current Lightning with full stacks, apply changes".into(),
            }],
            refit::Order {
                request: updated.clone(),
                locked: vec![],
                cheapest: false,
            },
            true,
            &cancel,
            |_| {},
        )
        .unwrap();
        assert!(
            apply.character.is_none(),
            "already equipped gear should remain in place"
        );
        let mut history = vec![
            turn("assemble", TurnStatus::Done, vec![assembly.clone()]),
            finished("apply", &apply),
            turn("next", TurnStatus::Pending, vec![]),
        ];
        let restored = BuildContext::restore(&history, "next");
        assert_eq!(
            restored
                .active_request(&catalog, &character)
                .unwrap()
                .lightning_alacrity,
            updated.lightning_alacrity
        );
        assert_eq!(
            restored.completed.unwrap().request.lightning_alacrity,
            updated.lightning_alacrity
        );
        let mut preview_request = request.clone();
        preview_request.gcd = Some(GcdTarget::Standard);
        preview_request.lightning_alacrity = Some(LightningAlacrity::Unbuffed);
        let mut preview = assembled(&preview_request, false);
        preview.tool = "simulate_requested_build".into();
        preview.result["simulation"] = json!(true);
        history.insert(1, turn("another_variant", TurnStatus::Done, vec![preview]));
        let restored = BuildContext::restore(&history, "next");
        assert_eq!(
            restored.completed.as_ref().unwrap().mode,
            BuildMode::Preview
        );
        assert_eq!(
            restored.completed.as_ref().unwrap().request,
            preview_request
        );
        assert_eq!(
            restored
                .active_request(&catalog, &character)
                .unwrap()
                .lightning_alacrity,
            updated.lightning_alacrity
        );
        history.remove(1);
        for invalid in ["preview", "error", "not_reached", "legacy"] {
            let mut receipt = apply.reports[0].clone();
            match invalid {
                "preview" => {
                    receipt.tool = "preview_current_refit".into();
                    receipt.result["simulation"] = json!(true);
                }
                "error" => {
                    receipt.result["error"] = json!("Rejected");
                }
                "not_reached" => {
                    receipt.result["reached"] = json!(false);
                }
                "legacy" => {
                    receipt.result.as_object_mut().unwrap().remove("character");
                }
                _ => unreachable!(),
            }
            history[1] = turn("apply", TurnStatus::Done, vec![receipt]);
            let restored = BuildContext::restore(&history, "next");
            if invalid == "legacy" {
                assert!(restored.active_request(&catalog, &character).is_none());
            } else {
                assert_eq!(
                    restored
                        .active_request(&catalog, &character)
                        .unwrap()
                        .lightning_alacrity,
                    request.lightning_alacrity,
                    "{invalid}"
                );
            }
        }
    }

    fn turn(id: &str, status: TurnStatus, reports: Vec<ToolReport>) -> StoredTurn {
        StoredTurn {
            id: id.into(),
            prompt: "Собери билд для текущей дисциплины".into(),
            answer: "Результат расчёта".into(),
            status,
            reports: serde_json::to_string(&reports).unwrap(),
            created: String::new(),
            updated: String::new(),
            saved_key: None,
        }
    }

    fn assembled(request: &BuildRequest, actions: bool) -> ToolReport {
        ToolReport {
            tool: if actions {
                "prepare_actions"
            } else {
                "prepare_requested_build"
            }
            .into(),
            arguments: if actions {
                json!({"actions":[{"type":"assemble","request":request}]})
            } else {
                json!({"request":request})
            },
            result: json!({"simulation":false,"facts":[{"action":"assemble"}],"character":game_tools::snapshot(&Catalog::load(), &Character::default())}),
        }
    }

    #[test]
    fn partial_failure_does_not_restore_either_completed_or_applied_build() {
        let previous = BuildRequest::for_discipline("Watchman");
        let rejected = BuildRequest::for_discipline("Fury");
        for error_tool in [
            "prepare_actions",
            "prepare_requested_build",
            "buy_items",
            "save_build",
        ] {
            let turns = vec![
                turn(
                    "previous",
                    TurnStatus::Done,
                    vec![assembled(&previous, false)],
                ),
                turn(
                    "rejected",
                    TurnStatus::Done,
                    vec![
                        assembled(&rejected, true),
                        ToolReport {
                            tool: error_tool.into(),
                            arguments: json!({}),
                            result: json!({"error":"Action rejected"}),
                        },
                    ],
                ),
                turn("latest", TurnStatus::Pending, vec![]),
            ];
            let restored = BuildContext::restore(&turns, "latest");
            assert_eq!(
                restored.completed.as_ref().unwrap().request,
                previous,
                "{error_tool}"
            );
            assert!(restored.completed.as_ref().unwrap().russian);
            assert_eq!(
                restored.active_request(&Catalog::load(), &Character::default()),
                Some(&previous),
                "{error_tool}"
            );
        }
    }

    #[test]
    fn legacy_partial_request_is_not_a_completed_or_applied_full_build() {
        let mut partial = BuildRequest::for_discipline("Watchman");
        partial.slots = Some(vec![0]);
        for actions in [false, true] {
            let turns = vec![
                turn(
                    "partial",
                    TurnStatus::Done,
                    vec![assembled(&partial, actions)],
                ),
                turn("latest", TurnStatus::Pending, vec![]),
            ];
            let restored = BuildContext::restore(&turns, "latest");
            assert!(restored.completed.is_none());
            assert!(restored.applied.is_none());
        }
    }

    #[test]
    fn older_goals_do_not_replace_a_more_recent_applied_build_without_a_snapshot() {
        let first = BuildRequest::for_discipline("Watchman");
        let latest = BuildRequest::for_discipline("Fury");
        let mut legacy_receipt = assembled(&latest, false);
        legacy_receipt
            .result
            .as_object_mut()
            .unwrap()
            .remove("character");
        let turns = vec![
            turn("first", TurnStatus::Done, vec![assembled(&first, false)]),
            turn("second", TurnStatus::Done, vec![legacy_receipt]),
            turn("pending", TurnStatus::Pending, vec![]),
        ];
        let restored = BuildContext::restore(&turns, "pending");
        assert_eq!(restored.completed.unwrap().request, latest);
        assert!(restored.applied.unwrap().1.is_none());
    }
}

pub(super) fn initial(catalog: &Catalog, messages: &[ChatMessage]) -> Option<BuildDraft> {
    let prompt = &messages.last()?.content;
    BuildDraft::start(prompt, catalog, language::russian(messages))
}

fn rebuild(text: &str) -> bool {
    let text = text.trim().to_lowercase().replace('ё', "е");
    (text.split_whitespace().any(|word| {
        matches!(
            word,
            "пересобери" | "пересоберите" | "пересоберем" | "пересобрать" | "rebuild"
        )
    }) || super::ratings::BuildUpdate::from_prompt(&text).is_some())
        && !["не пересоб", "don't rebuild", "do not rebuild"]
            .iter()
            .any(|s| text.contains(s))
}

fn explicit_rebuild(text: &str) -> bool {
    text.to_lowercase()
        .replace('ё', "е")
        .split_whitespace()
        .any(|word| {
            matches!(
                word,
                "пересобери" | "пересоберите" | "пересоберем" | "пересобрать" | "rebuild"
            )
        })
}

pub(super) fn route(
    context: &BuildContext,
    catalog: &Catalog,
    current: &Character,
    messages: &[ChatMessage],
    cancel: &AtomicBool,
) -> Option<Result<TurnResult, String>> {
    let text = &messages.last()?.content;
    let russian = language::russian(messages);
    if rebuild(text) && (context.pending.is_none() || explicit_rebuild(text)) {
        if let Some(previous) = &context.completed {
            return Some((|| {
                cancelled(cancel)?;
                let mut draft = match previous.answer(text, catalog) {
                    Ok(draft) => draft,
                    Err(_) if super::ratings::split_error(text) => {
                        return split_question(previous.clone(), text, catalog, current, cancel)
                    }
                    Err(error) => return Ok(TurnResult::answer(error)),
                };
                draft.russian = reply_language(previous, text);
                if super::ratings::BuildUpdate::from_prompt(text).is_some() {
                    // This existing parser independently accepts only a rating/
                    // guild/GCD revision and known connecting words.
                    draft.unresolved = previous.unresolved.clone();
                    draft.request.discipline = previous.request.discipline.clone();
                    draft.discipline_options = previous.discipline_options.clone();
                }
                advance(draft, catalog, current, cancel, 0)
            })());
        }
    }
    // A fresh explicit order starts new choices instead of replaying an old one.
    if let Some(draft) = initial(catalog, messages) {
        if let Some(question) = draft.next_question(catalog) {
            // Unknown restrictions are still handled by the model's normal tools.
            if question.field == BuildField::Constraints {
                return None;
            }
            return Some(advance(draft, catalog, current, cancel, 0));
        }
        return None;
    }
    let pending = context.pending.as_ref()?;
    let normalized = game_tools::normalize_request(text);
    let helmet_answer = super::entity_helmet::short_answer(&normalized).is_some()
        && pending.draft.next_field() == Some(BuildField::EntityHelmet);
    if !helmet_answer && game_tools::declines_request(&normalized) {
        return Some(Ok(TurnResult::answer(
            if pending.draft.russian {
                "Хорошо, оставляю текущую экипировку."
            } else {
                "Okay, keeping your current gear."
            }
            .into(),
        )));
    }
    if text == next_page(pending.draft.russian) && pending.options.iter().any(|o| o == text) {
        return Some(advance(
            pending.draft.clone(),
            catalog,
            current,
            cancel,
            pending.page + 1,
        ));
    }
    if let Some(original) = &pending.incomplete_split {
        if let Some(completed) = super::ratings::complete_split(original, text) {
            if let Some(augments) = super::ratings::parse(&completed)
                .ok()
                .and_then(|r| r.augment_policy())
            {
                let mut draft = pending.draft.clone();
                draft.augments = Some(augments);
                draft.request.augments = augments;
                draft.russian = reply_language(&pending.draft, text);
                return Some(advance(draft, catalog, current, cancel, 0));
            }
        }
    }
    // A previous app version could leave the stim question open before GCD was collected.
    let offered_choice = pending.options.iter().any(|o| o == text);
    let selected = if offered_choice
        && matches!(normalized.as_str(), "подбери сам" | "choose for me") {
        "auto stim"
    } else {
        text
    };
    let changed = pending.draft.answer(selected, catalog);
    let mut draft = match changed {
        Ok(draft) => draft,
        Err(error) => {
            return Some((|| {
                let mut reply = question(
                    pending.draft.clone(),
                    catalog,
                    current,
                    cancel,
                    pending.page,
                )?;
                prefix(&mut reply, &error);
                Ok(reply)
            })())
        }
    };
    // An offered tag belongs to the language of its question, even when it contains game names.
    draft.russian = if offered_choice { pending.draft.russian } else { reply_language(&pending.draft, text) };
    // Free text which specifies no parameter is a different request, not consent.
    let known = offered_choice
        || draft.request != pending.draft.request
        || draft.augments != pending.draft.augments
        || draft.automatic_stim != pending.draft.automatic_stim
        || draft.mode != pending.draft.mode
        || draft.unresolved.len() < pending.draft.unresolved.len();
    if !known {
        return None;
    }
    Some((|| {
        cancelled(cancel)?;
        if draft.next_question(catalog).is_none() && pending.before != *current {
            let mut refreshed = draft;
            if refreshed.role() == Some(alfe::Role::Damage) {
                refreshed.request.dps_priority = None;
            } else {
                // A fresh explicit parameter choice is needed after a shared-character change.
                refreshed.request.stim = None;
                refreshed.automatic_stim = false;
            }
            let mut reply = advance(refreshed, catalog, current, cancel, 0)?;
            prefix(
                &mut reply,
                if russian {
                    "Персонаж изменился. Расчёт обновлён; выбери вариант ещё раз."
                } else {
                    "The character changed. The calculation was refreshed; choose again."
                },
            );
            return Ok(reply);
        }
        advance(draft, catalog, current, cancel, 0)
    })())
}

fn reply_language(previous: &BuildDraft, text: &str) -> bool {
    let context = if previous.russian {
        "Собери билд"
    } else {
        "Build my character"
    };
    language::russian(&[
        ChatMessage {
            role: "user".into(),
            content: context.into(),
        },
        ChatMessage {
            role: "user".into(),
            content: text.into(),
        },
    ])
}

fn prefix(reply: &mut TurnResult, prefix: &str) {
    reply.text = format!("{prefix}\n\n{}", reply.text);
    for report in &mut reply.reports {
        if report.tool == "clarify" || report.tool == STATE {
            report.result["question"] = json!(reply.text);
        }
    }
}

fn next_page(russian: bool) -> &'static str {
    if russian {
        "Другие рейтинги"
    } else {
        "More ratings"
    }
}

fn question(
    draft: BuildDraft,
    catalog: &Catalog,
    current: &Character,
    cancel: &AtomicBool,
    page: usize,
) -> Result<TurnResult, String> {
    cancelled(cancel)?;
    let mut question = draft
        .next_question(catalog)
        .ok_or("Build question is already complete")?;
    if question.field == BuildField::Discipline {
        let profiles: Vec<_> = question
            .options
            .iter()
            .filter_map(|name| alfe::resolve_discipline(name).ok())
            .collect();
        if !profiles.is_empty() {
            question.text =
                game_tools::discipline_question(&profiles, &draft.source_text, draft.russian);
        }
        question.options = question
            .options
            .iter()
            .map(|name| {
                alfe::resolve_discipline(name)
                    .ok()
                    .and_then(|profile| {
                        profile
                            .mentioned_side(&draft.source_text)
                            .map(|(class, spec)| format!("{class} ({spec})"))
                    })
                    .unwrap_or_else(|| name.clone())
            })
            .collect();
    }
    if question.field == BuildField::Priority {
        let mut lines = Vec::new();
        let mut combat_windows = None;
        for (priority, label) in [DpsPriority::Accuracy, DpsPriority::Balanced]
            .into_iter()
            .zip(&question.options)
        {
            let mut variant = draft.clone();
            variant.request.dps_priority = Some(priority);
            let request = variant.to_request()?;
            let line = match alfe::assemble(catalog, &request) {
                Ok(character) => {
                    let stats = character.stats(catalog);
                    let floor = request.base_gcd_floor(&character.buffs);
                    combat_windows = super::reply_text::lightning_windows(&request, &character.buffs, draft.russian);
                    let profile = alfe::resolve_discipline(&request.discipline)?;
                    let accuracy_floor =
                        match request.accuracy_target_with_buffs(&profile, &character.buffs) {
                            alfe::AccuracyGoal::Rating(value) => value,
                            alfe::AccuracyGoal::Percent(value) => {
                                Stats::accuracy_rating_floor(value, &character.buffs)
                            }
                        };
                    let fit = alfe::dps_fit(&request, &character, catalog)?;
                    let numbers = if draft.russian {
                        format!("{label}: точность {:.2}% ({}), алакрити {}, запас {:+}, крит {}. Пороги в рейтинге: точность {accuracy_floor}, алакрити {floor}.", stats.accuracy_white_percent, stats.buffed_accuracy, stats.alacrity, stats.alacrity - floor, stats.buffed_critical)
                    } else {
                        format!("{label}: accuracy {:.2}% ({}), alacrity {}, reserve {:+}, critical {}. Rating minimums: accuracy {accuracy_floor}, alacrity {floor}.", stats.accuracy_white_percent, stats.buffed_accuracy, stats.alacrity, stats.alacrity - floor, stats.buffed_critical)
                    };
                    match fit_message(fit, draft.russian) {
                        Some(error) => format!("{numbers}\n{error}"),
                        None => numbers,
                    }
                }
                Err(error) => format!(
                    "{label}: {}",
                    super::diagnostics::for_player(&error, draft.russian, catalog)
                ),
            };
            lines.push(line);
            cancelled(cancel)?;
        }
        if let Some(windows) = combat_windows {
            question.text.push('\n');
            question.text.push_str(&windows);
        }
        question.text = format!("{}\n\n{}", question.text, lines.join("\n"));
    }
    if question.options.len() > 6 {
        let pages = question.options.len().div_ceil(5);
        question.options = question
            .options
            .into_iter()
            .skip((page % pages) * 5)
            .take(5)
            .collect();
        question.options.push(next_page(draft.russian).into());
    }
    let mut reply = clarification::builtin(question.text.clone(), question.options.clone());
    reply.reports.push(ToolReport {
        tool: STATE.into(),
        arguments: json!({}),
        result: json!(Pending {
            draft,
            question: question.text,
            options: question.options,
            before: current.clone(),
            page,
            incomplete_split: None,
        }),
    });
    Ok(reply)
}

fn split_question(
    mut draft: BuildDraft,
    text: &str,
    catalog: &Catalog,
    current: &Character,
    cancel: &AtomicBool,
) -> Result<TurnResult, String> {
    draft.augments = None;
    draft.russian = reply_language(&draft, text);
    let mut reply = question(draft, catalog, current, cancel, 0)?;
    prefix(
        &mut reply,
        game_tools::split_question(language::russian(&[ChatMessage {
            role: "user".into(),
            content: text.into(),
        }])),
    );
    for report in &mut reply.reports {
        if report.tool == STATE {
            report.result["incomplete_split"] = json!(text);
        }
    }
    Ok(reply)
}

pub(super) fn fit_message(fit: DpsFit, russian: bool) -> Option<String> {
    match (fit, russian) {
        (DpsFit::Ready, _) => None,
        (DpsFit::AccuracyInEntityHelmet { rating }, true) => Some(format!("В шлеме осталось {rating} ед. точности. Для замены на рейдовую маску их нужно перенести в другие слоты.")),
        (DpsFit::AccuracyInEntityHelmet { rating }, false) => Some(format!("The helmet still supplies {rating} Accuracy. A raid mask swap requires that rating in other slots.")),
        (DpsFit::BelowFloor { accuracy_missing, alacrity_missing }, true) => Some(format!("Билд не применён. Недобор точности: {accuracy_missing}; недобор алакрити: {alacrity_missing}. Измени условия сборки.")),
        (DpsFit::BelowFloor { accuracy_missing, alacrity_missing }, false) => Some(format!("Build not applied. Accuracy shortfall: {accuracy_missing}; alacrity shortfall: {alacrity_missing}. Change the build conditions.")),
        (DpsFit::AboveReserve { actual }, true) => Some(format!("Билд не применён. Минимальный достижимый запас +{actual} превышает +220. Измени условия сборки.")),
        (DpsFit::AboveReserve { actual }, false) => Some(format!("Build not applied. The minimum achievable reserve +{actual} exceeds +220. Change the build conditions.")),
    }
}

pub(super) fn fit_diagnostic(
    request: &BuildRequest,
    character: &Character,
    catalog: &Catalog,
    russian: bool,
) -> Result<Option<String>, String> {
    let fit = alfe::dps_fit(request, character, catalog)?;
    if request.is_full_build() && fit == DpsFit::Ready {
        let b = &character.buffs;
        let stim_matches = request.stim.is_none_or(|stim| {
            [b.stim_accuracy, b.stim_mastery, b.stim_endurance]
                == [
                    stim == alfe::Stim::Proficient,
                    stim == alfe::Stim::Versatile,
                    stim == alfe::Stim::Fortitude,
                ]
        });
        let guild_matches = request.guild.is_none_or(|guild| {
            [b.guild_critical, b.guild_alacrity]
                == [
                    guild == alfe::GuildBonus::Fortune,
                    guild == alfe::GuildBonus::Alacrity,
                ]
        });
        if !stim_matches || !guild_matches {
            return Ok(Some(if russian {
                "Билд не применён: итоговый стим или гильдбаф отличается от выбранных условий. Уточни условия сборки."
            } else {
                "Build not applied: the final stim or guild bonus differs from your selected conditions. Clarify the build conditions."
            }.into()));
        }
    }
    let Some(mut message) = fit_message(fit, russian) else {
        return Ok(None);
    };
    if matches!(fit, DpsFit::BelowFloor { .. }) {
        let profile = alfe::resolve_discipline(&request.discipline)?;
        let accuracy = match request.accuracy_target_with_buffs(&profile, &character.buffs) {
            alfe::AccuracyGoal::Rating(value) => value,
            alfe::AccuracyGoal::Percent(value) => {
                Stats::accuracy_rating_floor(value, &character.buffs)
            }
        };
        let alacrity = request.base_gcd_floor(&character.buffs).max(request.alacrity_goal.unwrap_or_default());
        message.push_str(&if russian {
            format!(" Пороги в рейтинге: точность {accuracy}, алакрити {alacrity}.")
        } else {
            format!(" Rating minimums: accuracy {accuracy}, alacrity {alacrity}.")
        });
    }
    Ok(Some(message))
}

fn advance(
    draft: BuildDraft,
    catalog: &Catalog,
    current: &Character,
    cancel: &AtomicBool,
    page: usize,
) -> Result<TurnResult, String> {
    if draft.next_question(catalog).is_some() {
        return question(draft, catalog, current, cancel, page);
    }
    cancelled(cancel)?;
    let request = draft.to_request()?;
    let prepared = match alfe::prepare(
        catalog,
        current,
        &[GameAction::Assemble {
            request: request.clone(),
        }],
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            return Ok(TurnResult::answer(super::diagnostics::for_player(
                &error,
                draft.russian,
                catalog,
            )))
        }
    };
    if let Some(message) = fit_diagnostic(&request, &prepared.character, catalog, draft.russian)? {
        // Retain choices in the same question so a correction can be recalculated.
        let mut retry = draft.clone();
        retry.request.dps_priority = None;
        let mut reply = question(retry, catalog, current, cancel, 0)?;
        prefix(&mut reply, &message);
        return Ok(reply);
    }
    cancelled(cancel)?;
    let simulation = draft.mode == BuildMode::Preview;
    let text = super::build_summary(
        catalog,
        &prepared.character,
        &request,
        simulation,
        draft.russian,
        &draft.source_text,
    );
    let mut reply = TurnResult::answer(text);
    reply.reports.push(ToolReport {
        tool: if simulation { "simulate_requested_build" } else { "prepare_requested_build" }.into(),
        arguments: json!({"request":request}),
        result: json!({"source":"local_build_choices","simulation":simulation,"facts":prepared.facts,"cost":prepared.cost,"character":game_tools::snapshot(catalog,&prepared.character)}),
    });
    reply.reports.push(completed(draft));
    if !simulation {
        reply.character = Some(prepared.character);
    }
    Ok(reply)
}

pub(super) fn completed(draft: BuildDraft) -> ToolReport {
    ToolReport {
        tool: COMPLETE.into(),
        arguments: json!({}),
        result: json!(draft),
    }
}

/// A model can resolve a named shell or numeric target, but cannot invent the
/// player's augment, guild, stim, reserve, or priority choices.
pub(super) fn validate_model(
    request: &BuildRequest,
    catalog: &Catalog,
    messages: &[ChatMessage],
) -> Result<(), String> {
    if !request.is_full_build() {
        return Ok(());
    }
    let Some(draft) = model_draft(catalog, messages) else {
        return Err("Clarify the explicit full-build request and choices before assembling".into());
    };
    let expected = draft.to_request()?;
    if expected.gcd != request.gcd {
        return Err("The GCD target differs from the player's request".into());
    }
    if expected.lightning_alacrity != request.lightning_alacrity
        || expected.augments != request.augments
        || expected.guild != request.guild
        || expected.stim != request.stim
        || expected.dps_priority != request.dps_priority
        || expected.entity_helmet != request.entity_helmet
        || expected.armor_family != request.armor_family
        || expected.alacrity_reserve != request.alacrity_reserve
    {
        return Err("Build choices differ from the player's explicit choices".into());
    }
    Ok(())
}

pub(super) fn exact_request(
    request: &BuildRequest,
    catalog: &Catalog,
    messages: &[ChatMessage],
) -> bool {
    let Some(expected) = model_draft(catalog, messages).and_then(|d| d.to_request().ok()) else {
        return false;
    };
    let mut actual = request.clone();
    if let Ok(profile) = alfe::resolve_discipline(&actual.discipline) {
        actual.discipline = profile.name;
    }
    actual == expected
}

fn model_draft(catalog: &Catalog, messages: &[ChatMessage]) -> Option<BuildDraft> {
    let mut text = game_tools::request_text(messages);
    // A separate, explicitly named buff action is not an unknown build lock.
    // Its permission still goes through Scope and ordinary action validation.
    for bonus in super::bonuses::CATALOG.iter() {
        for verb in [
            ", включи ",
            " и включи ",
            ", enable ",
            " and enable ",
            ", activate ",
            " and activate ",
        ] {
            let suffix = format!("{verb}{}", bonus.name.to_lowercase());
            if let Some(prefix) = text.strip_suffix(&suffix) {
                text = prefix.to_owned();
            }
        }
    }
    BuildDraft::start(&text, catalog, language::russian(messages))
}
