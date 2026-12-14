use super::super::{build_dialogue::BuildContext, run_with_backend_context};
use super::*;
use swtor_core::saves::{BuildStore, ChatTurnHandle};

pub(super) struct Dialogue {
    pub(super) db: BuildStore,
    pub(super) path: std::path::PathBuf,
    pub(super) chat_id: Option<String>,
    pub(super) current: Character,
    pub(super) model: Script,
}
impl Dialogue {
    pub(super) fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "swtor-build-dialogue-{}-{}.sqlite3",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        Self {
            db: BuildStore::open(&path).unwrap(),
            path,
            chat_id: None,
            current: Character::default(),
            model: Script {
                replies: vec![],
                seen: vec![],
            },
        }
    }
    pub(super) fn begin(&mut self, prompt: &str) -> ChatTurnHandle {
        let turn = self.db.begin_turn(self.chat_id.as_deref(), prompt).unwrap();
        self.chat_id = Some(turn.chat_id.clone());
        turn
    }
    fn execute(&mut self, turn: ChatTurnHandle, catalog: &Catalog) -> super::super::TurnResult {
        let turns = self.db.turns(&turn.chat_id).unwrap();
        let context = BuildContext::restore(&turns, &turn.id);
        // Production restores before trimming history. A single current message
        // here proves that choices never depend on replaying model conversation.
        let messages = chat(&turns.last().unwrap().prompt);
        let result = run_with_backend_context(
            &mut self.model,
            catalog,
            &self.current,
            &messages,
            &context,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        self.db
            .finish_turn(
                &turn,
                &result.text,
                &serde_json::to_string(&result.reports).unwrap(),
                None,
            )
            .unwrap();
        if let Some(character) = &result.character {
            self.current = character.clone();
        }
        result
    }
    pub(super) fn text(&mut self, prompt: &str, catalog: &Catalog) -> super::super::TurnResult {
        let turn = self.begin(prompt);
        self.execute(turn, catalog)
    }
    pub(super) fn choose(&mut self, contains: &str, catalog: &Catalog) -> super::super::TurnResult {
        let turns = self.db.turns(self.chat_id.as_deref().unwrap()).unwrap();
        let question = turns.last().unwrap();
        let option = question
            .reply_options()
            .into_iter()
            .find(|v| v.contains(contains))
            .expect(contains);
        let turn = self
            .db
            .begin_choice(self.chat_id.as_deref().unwrap(), &question.id, &option)
            .unwrap()
            .unwrap();
        assert!(self
            .db
            .begin_choice(self.chat_id.as_deref().unwrap(), &question.id, &option)
            .unwrap()
            .is_none());
        self.execute(turn, catalog)
    }
}
impl Drop for Dialogue {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[test]
fn augment_catalog_questions_list_both_pools_without_equipping_pvp_gear() {
    let catalog = Catalog::load();
    for (prompt, russian) in [
        ("Какие рейтинги аугов есть в калькуляторе?", true),
        ("Which augment ratings are available?", false),
    ] {
        let mut d = Dialogue::new();
        let result = d.text(prompt, &catalog);
        let pve = result.text.lines().find(|line| line.contains("PvE")).unwrap();
        let pvp = result.text.lines().find(|line| line.contains("Expertise")).unwrap();
        for choice in ["276 (73)", "286 (74)", "296 (83)", "300 (77)", "302 (86)", "310 (86)", "318 (86)"] {
            assert!(pve.contains(choice), "{prompt}: {pve}");
        }
        assert!(pvp.contains("276") && pvp.contains("PvP"), "{pvp}");
        assert!(result.character.is_none());
        let order = if russian { "Собери пвп билд на сорка с экспертизой" } else { "Build Watchman for PvP" };
        let result = d.text(order, &catalog);
        assert!(result.character.is_none());
        assert!(result.text.contains("PvE") && result.text.contains("Expertise"), "{}", result.text);
        let pvp_only = if russian { "Какие PvP-аугменты доступны?" } else { "Which PvP augments are available?" };
        let result = d.text(pvp_only, &catalog);
        assert!(result.text.contains("276") && !result.text.contains("296"), "{}", result.text);
        d.text(if russian { "Собери Watchman" } else { "Build Watchman" }, &catalog);
        let result = d.text(if russian { "276 ауги с экспертизой" } else { "276 PvP augments" }, &catalog);
        assert!(result.character.is_none());
        assert!(result.text.contains("Expertise"), "{}", result.text);
        assert!(d.model.seen.is_empty());
    }
}

#[test]
fn gcd_choice_restores_after_restart_and_the_zeal_option_supplies_both_choices() {
    let catalog = Catalog::load();
    for (prompt, expected, choice, stim_question) in [
        (
            "Собери Watchman, 318 ауги",
            json!(["1,4 с", "1,3 с", "1,3 с + Zeal"]),
            "1,3 с + Zeal",
            "стим",
        ),
        (
            "Build Watchman, 318 augments",
            json!(["1.4s", "1.3s", "1.3s + Zeal"]),
            "1.3s + Zeal",
            "stim",
        ),
    ] {
        let mut d = Dialogue::new();
        let original = d.current.clone();
        let question = d.text(prompt, &catalog);
        let clarification = question
            .reports
            .iter()
            .find(|r| r.tool == "clarify")
            .unwrap();
        assert_eq!(
            clarification.result["options"], expected,
            "{}",
            question.text
        );
        assert_eq!(d.current, original);
        d.db = BuildStore::open(&d.path).unwrap();
        let answer = d.choose(choice, &catalog);
        assert!(
            answer.text.to_lowercase().contains(stim_question),
            "{}",
            answer.text
        );
        let state = answer
            .reports
            .iter()
            .find(|r| r.tool == "build_choices_state")
            .unwrap();
        assert_eq!(state.result["draft"]["request"]["gcd"], "1.3");
        assert_eq!(state.result["draft"]["request"]["guild"], "alacrity");
        assert_eq!(d.current, original);
        assert!(d.model.seen.is_empty());
    }
}

#[test]
fn lightning_tag_with_english_ability_names_keeps_the_russian_chat_language() {
    let catalog = Catalog::load();
    let mut d = Dialogue::new();
    d.text("Собери Lightning, ГКД 1,3, 318 ауги, без гильдбафа, жёлтый стим, без запаса, обычный шлем", &catalog);
    let comparison = d.choose("5 стаков + Polarity Shift/Mental Alacrity", &catalog);
    let options = &comparison.reports.iter().find(|r| r.tool == "clarify").unwrap().result["options"];
    assert_eq!(options, &json!(["Точность к 110%", "Баланс"]));
    let result = d.choose("Баланс", &catalog);
    assert!(result.character.is_some());
    assert!(result.text.contains("1,1 с") && result.text.contains("3820"), "{}", result.text);
}

#[test]
fn lightning_windows_builds_use_the_selected_burst_floor_and_preserve_preview_state() {
    let catalog = Catalog::load();
    for (preview, reserve, alacrity, critical) in [
        (false, "no reserve", 3834, 5159),
        (false, "reserve 150–200", 3996, 4997),
        (true, "no reserve", 3834, 5159),
    ] {
        let mut d = Dialogue::new();
        let prompt = format!("Build Lightning, 318 augments, GCD 1.3, no guild bonus, yellow stim, {reserve}, standard helmet{}",
            if preview { ", just preview" } else { "" });
        let question = d.text(&prompt, &catalog);
        let clarification = question
            .reports
            .iter()
            .find(|r| r.tool == "clarify")
            .unwrap();
        assert_eq!(
            clarification.result["options"].as_array().unwrap().len(),
            3,
            "{}",
            question.text
        );
        assert!(
            clarification.result["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o.as_str().unwrap().contains("Polarity Shift")),
            "{}",
            question.text
        );
        assert_eq!(d.current, Character::default());
        d.db = BuildStore::open(&d.path).unwrap();
        let comparison = d.choose("Polarity Shift", &catalog);
        assert_eq!(d.current, Character::default());
        assert!(
            comparison.text.contains(&alacrity.to_string()),
            "{}",
            comparison.text
        );
        let result = d.choose("Balance", &catalog);
        let report = result
            .reports
            .iter()
            .find(|r| {
                matches!(
                    r.tool.as_str(),
                    "prepare_requested_build" | "simulate_requested_build"
                )
            })
            .unwrap();
        assert_eq!(
            report.arguments["request"]["lightning_alacrity"],
            "polarity_shift"
        );
        assert_eq!(report.result["simulation"], preview);
        assert_eq!(report.result["character"]["stats"]["buffed_accuracy"], 2910);
        assert_eq!(report.result["character"]["stats"]["alacrity"], alacrity);
        assert_eq!(
            report.result["character"]["stats"]["buffed_critical"],
            critical
        );
        assert_eq!(result.character.is_none(), preview);
        if let Some(character) = result.character.as_ref() {
            let stats = character.stats(&catalog);
            assert_eq!(
                (stats.buffed_accuracy, stats.alacrity, stats.buffed_critical),
                (2910, alacrity, critical)
            );
            assert!(!character.buffs.guild_alacrity && !character.buffs.discipline_alacrity);
            assert_eq!(
                super::super::installed_augment_counts(&catalog, character).get(&318),
                Some(&14)
            );
        } else {
            assert_eq!(d.current, Character::default());
            assert!(
                result.text.contains(&critical.to_string()),
                "{}",
                result.text
            );
        }
        assert!(d.model.seen.is_empty());
    }
}

#[test]
fn gcd_choice_keeps_an_explicit_guild_bonus_and_innovative_ordnance_uses_the_same_flow() {
    let catalog = Catalog::load();
    for (prompt, choice, guild) in [
        (
            "Build Innovative Ordnance, 318 augments, Fortune",
            "1.3s",
            "fortune",
        ),
        (
            "Build Innovative Ordnance, 318 augments, no guild bonus",
            "1.4s",
            "none",
        ),
        ("Собери арсенала, 318 ауги, Fortune", "1,3 с", "fortune"),
    ] {
        let mut d = Dialogue::new();
        let result = d.text(prompt, &catalog);
        let options = &result
            .reports
            .iter()
            .find(|r| r.tool == "clarify")
            .unwrap()
            .result["options"];
        assert_eq!(options.as_array().unwrap().len(), 2, "{}", result.text);
        assert!(!options
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o.as_str().unwrap().contains("Zeal")));
        let next = d.choose(choice, &catalog);
        let state = next
            .reports
            .iter()
            .find(|r| r.tool == "build_choices_state")
            .unwrap();
        assert_eq!(state.result["draft"]["request"]["guild"], guild);
        assert!(
            next.text.to_lowercase().contains("stim") || next.text.to_lowercase().contains("стим")
        );
        assert!(!next.text.contains("Polarity Shift"));
        assert_eq!(d.current, Character::default());
        assert!(d.model.seen.is_empty());
    }
}

#[test]
fn build_choices_runtime_watchman_restart_comparison_and_final_click_are_local() {
    let catalog = Catalog::load();
    let mut d = Dialogue::new();
    let original = d.current.clone();
    d.text("Собери Watchman, ГКД 1,4", &catalog);
    d.choose("Другие рейтинги", &catalog);
    d.choose("318", &catalog);
    d.choose("Fortune", &catalog);
    // Reopen the real SQLite database while waiting for the stim answer.
    d.db = BuildStore::open(&d.path).unwrap();
    d.choose("Красный", &catalog);
    let mask = d.choose("+150", &catalog);
    assert!(mask.text.contains("Dreadful Entity"));
    d.db = BuildStore::open(&d.path).unwrap();
    let compare = d.choose("Под рейдовую маску", &catalog);
    assert_eq!(d.current, original);
    assert_eq!(compare.text.matches("2916").count(), 2, "{}", compare.text);
    assert_eq!(compare.text.matches("+194").count(), 2, "{}", compare.text);
    assert_eq!(compare.text.matches("6238").count(), 2, "{}", compare.text);
    assert!(compare.text.contains("110."));
    let final_reply = d.choose("Баланс", &catalog);
    assert_eq!(d.current.equipment.iter().flatten().count(), 14);
    assert_eq!(
        super::super::installed_augment_counts(&catalog, &d.current).get(&318),
        Some(&14)
    );
    let stats = d.current.stats(&catalog);
    assert_eq!(d.current.item_stats(&catalog, d.current.equipment[0].unwrap()).accuracy, 0);
    assert_eq!(
        (stats.buffed_accuracy, stats.alacrity, stats.critical),
        (2916, 2376, 6238)
    );
    assert!(d.current.buffs.stim_mastery);
    assert!(final_reply.character.is_some());
    assert!(!final_reply.text.contains("применён")); // Only commit_reply adds a persisted receipt.
    assert!(d.model.seen.is_empty());
    assert!(d.db.list().unwrap().is_empty());
}

#[test]
fn build_choices_runtime_preview_rebuild_and_changed_character_are_safe() {
    let catalog = Catalog::load();
    let mut d = Dialogue::new();
    d.text("Build Watchman, GCD 1.4, just preview", &catalog);
    d.choose("More ratings", &catalog);
    d.choose("318", &catalog);
    d.choose("Fortune", &catalog);
    d.choose("Red", &catalog);
    d.choose("+150", &catalog);
    d.text("no", &catalog);
    let preview = d.choose("Balance", &catalog);
    assert!(preview.character.is_none());
    assert!(preview.text.contains("preview"));
    assert_eq!(d.current, Character::default());
    let completed = preview
        .reports
        .iter()
        .find(|r| r.tool == "build_choices_completed")
        .unwrap();
    let draft: super::super::build_choices::BuildDraft =
        serde_json::from_value(completed.result.clone()).unwrap();
    assert!(draft.to_request().is_ok());
    let revised = draft.answer("rebuild with 300 augments", &catalog).unwrap();
    assert_eq!(
        revised.request.discipline, draft.request.discipline,
        "{:?}",
        revised
    );
    let rebuilt = d.text("rebuild with 300 augments", &catalog);
    assert!(rebuilt.character.is_none());
    assert!(rebuilt.text.contains("preview"), "{}", rebuilt.text);
    assert!(d.model.seen.is_empty());

    let mut d = Dialogue::new();
    d.text("Собери Watchman, ГКД 1,4", &catalog);
    d.choose("Другие рейтинги", &catalog);
    d.choose("318", &catalog);
    d.choose("Fortune", &catalog);
    d.choose("Красный", &catalog);
    d.choose("+150", &catalog);
    d.choose("Обычный шлем", &catalog);
    d.current.buffs.stim_accuracy = true;
    let updated = d.choose("Баланс", &catalog);
    assert!(updated.character.is_none());
    assert!(d.current.buffs.stim_accuracy);
    assert!(updated.text.contains("изменился"));
    assert!(d.choose("Баланс", &catalog).character.is_some());
}

#[test]
fn build_choices_runtime_starts_with_catalog_augments_before_contacting_model() {
    let catalog = Catalog::load();
    let current = Character::default();
    let mut model = Script {
        replies: vec![],
        seen: vec![],
    };
    let result = run_with_backend(
        &mut model,
        &catalog,
        &current,
        &chat("Собери Watchman"),
        &AtomicBool::new(false),
        |_| {},
    )
    .expect("missing explicit choices produce a local question");
    assert!(result.character.is_none());
    assert!(result.save_name.is_none());
    assert!(model.seen.is_empty());
    let choices = result.reports.iter().find(|r| r.tool == "clarify").unwrap();
    assert_eq!(choices.result["question"], result.text);
    assert_eq!(choices.result["options"], json!([
        "276 (73)", "286 (74)", "296 (83)", "300 (77)", "302 (86)", "Другие рейтинги"
    ]));
    assert!(result
        .reports
        .iter()
        .any(|r| r.tool == "build_choices_state"));
}

#[test]
fn build_choices_runtime_complete_priority_order_uses_model_once_and_retains_choices() {
    let catalog = Catalog::load();
    for priority in ["accuracy to 110%", "balance"] {
        let prompt =
            format!("Build Watchman, GCD 1.4, 318 augments, Fortune, red stim, reserve 150–200, {priority}, for Hateful Entity");
        let mut d = Dialogue::new();
        let draft =
            super::super::build_choices::BuildDraft::start(&prompt, &catalog, false).unwrap();
        let request = draft.to_request().unwrap();
        d.model.replies.push(call(
            "1",
            "prepare_requested_build",
            super::super::compact_build_inputs(&request),
        ));
        let result = d.text(&prompt, &catalog);
        assert!(result.character.is_some(), "{}", result.text);
        assert_eq!(d.model.seen.len(), 1);
        assert!(result
            .reports
            .iter()
            .any(|r| r.tool == "build_choices_completed"));
        let rebuilt = d.text("rebuild with 300 augments", &catalog);
        assert!(rebuilt.character.is_some(), "{}", rebuilt.text);
        assert_eq!(
            super::super::installed_augment_counts(&catalog, &d.current).get(&300),
            Some(&14)
        );
        assert_eq!(d.model.seen.len(), 1);
        let request = &rebuilt
            .reports
            .iter()
            .find(|r| r.tool == "prepare_requested_build")
            .unwrap()
            .arguments["request"];
        assert_eq!(
            request["dps_priority"],
            json!(if priority == "balance" {
                "balanced"
            } else {
                "accuracy"
            })
        );
        assert_eq!(
            request["alacrity_reserve"],
            json!(swtor_core::alfe::AlacrityReserve::Range150To200)
        );
    }
}

#[test]
fn build_choices_runtime_yellow_comparison_displays_actual_buffed_critical() {
    let catalog = Catalog::load();
    let mut d = Dialogue::new();
    let compare = d.text(
        "Build Watchman, GCD 1.4, 318 augments, Fortune, yellow stim, reserve 150–200, standard helmet",
        &catalog,
    );
    let draft: super::super::build_choices::BuildDraft = serde_json::from_value(
        compare
            .reports
            .iter()
            .find(|r| r.tool == "build_choices_state")
            .unwrap()
            .result["draft"]
            .clone(),
    )
    .unwrap();
    for label in ["Accuracy to 110%", "Balance"] {
        let request = draft.answer(label, &catalog).unwrap().to_request().unwrap();
        let built = swtor_core::alfe::assemble(&catalog, &request).unwrap();
        let stats = built.stats(&catalog);
        assert!(stats.buffed_critical > stats.critical);
        let row = compare
            .text
            .lines()
            .find(|line| line.starts_with(label))
            .unwrap();
        assert!(
            row.contains(&format!("critical {}", stats.buffed_critical)),
            "{row}"
        );
        assert!(
            row.contains(&format!("alacrity {}", stats.alacrity)),
            "{row}"
        );
    }
    let result = d.choose("Balance", &catalog);
    assert!(result
        .text
        .contains(&d.current.stats(&catalog).buffed_critical.to_string()));
}

#[test]
fn build_choices_runtime_legacy_success_rebuild_keeps_discipline_and_asks_new_choices() {
    let catalog = Catalog::load();
    let mut d = Dialogue::new();
    let old = d.begin("Build Watchman without augments");
    let mut request = swtor_core::alfe::BuildRequest::for_discipline("Watchman");
    request.augments = swtor_core::alfe::Augments::None;
    let prepared = swtor_core::alfe::prepare(
        &catalog,
        &d.current,
        &[swtor_core::alfe::GameAction::Assemble {
            request: request.clone(),
        }],
    )
    .unwrap();
    let reports = json!([{"tool":"prepare_requested_build","arguments":{"request":request},"result":{"simulation":false,"facts":prepared.facts}}]);
    d.db.finish_turn(&old, "Build assembled.", &reports.to_string(), None)
        .unwrap();
    d.db = BuildStore::open(&d.path).unwrap();
    let result = d.text("rebuild with 318 augments", &catalog);
    assert!(result.text.contains("GCD"), "{}", result.text);
    assert!(result.character.is_none());
    assert!(d.model.seen.is_empty());
    let other = d.db.begin_turn(None, "A different chat").unwrap();
    let latest =
        d.db.turns(d.chat_id.as_deref().unwrap())
            .unwrap()
            .pop()
            .unwrap();
    let option = latest.reply_options().pop().unwrap();
    assert!(d
        .db
        .begin_choice(&other.chat_id, &latest.id, &option)
        .unwrap()
        .is_none());
}

fn watchman_with_fixed_ratings(accuracy: i64, alacrity: i64) -> Catalog {
    use swtor_core::alfe::{
        AlacrityReserve, Augments, BuildRequest, DpsPriority, GuildBonus, Stim,
    };
    let source = Catalog::load();
    let mut request = BuildRequest::for_discipline("Watchman");
    request.augments = Augments::None;
    request.guild = Some(GuildBonus::None);
    request.stim = Some(Stim::None);
    request.dps_priority = Some(DpsPriority::Balanced);
    request.alacrity_reserve = Some(AlacrityReserve::Range150To200);
    let base = swtor_core::alfe::assemble(&source, &request).unwrap();
    let mut items = Vec::new();
    for (slot, owned) in base.equipment.iter().enumerate() {
        let mut item = source.items[owned.unwrap().item].clone();
        item.price = 0;
        item.components.clear();
        item.stats = swtor_core::RawStats::default();
        if slot == 3 {
            item.stats.accuracy = accuracy;
            item.stats.alacrity = alacrity;
        }
        items.push(item);
    }
    Catalog { items }
}

#[test]
fn automatic_stim_compares_damage_builds_and_equips_the_winning_stim() {
    for (accuracy, yellow, name) in [
        (2862, false, "Versatile — red"),
        (2598, true, "Proficient — yellow"),
    ] {
        let catalog = watchman_with_fixed_ratings(accuracy, 2182);
        let mut d = Dialogue::new();
        d.text("Build Watchman, GCD 1.4, no augments, no guild bonus", &catalog);
        d.choose("Choose for me", &catalog);
        d.db = BuildStore::open(&d.path).unwrap();
        d.choose("No reserve", &catalog);
        d.choose("Standard helmet", &catalog);
        assert_eq!(d.current, Character::default());
        let built = d.choose("Accuracy to 110%", &catalog);
        let character = built.character.as_ref().unwrap();
        assert_eq!(character.stats(&catalog).buffed_accuracy, 2862);
        assert_eq!(character.buffs.stim_accuracy, yellow);
        assert_eq!(character.buffs.stim_mastery, !yellow);
        assert!(!character.buffs.stim_endurance);
        assert!(built.text.contains(name), "{}", built.text);
        if !yellow {
            let rebuilt = d.text("rebuild with accuracy rating 3126", &catalog);
            let revised = rebuilt.character.as_ref().unwrap();
            assert_eq!(revised.stats(&catalog).buffed_accuracy, 3126);
            assert!(revised.buffs.stim_accuracy && !revised.buffs.stim_mastery);
            assert!(rebuilt.text.contains("Proficient — yellow"), "{}", rebuilt.text);
        }
        assert!(d.model.seen.is_empty());
    }
}

#[test]
fn automatic_stim_follows_the_healer_and_tank_roles_after_reconfirmation() {
    let catalog = Catalog::load();
    for (prompt, option, mastery, name) in [
        (
            "Собери сорка медика, без аугов, без гильдбафа",
            "Подбери сам",
            true,
            "Versatile — красный",
        ),
        (
            "Build Shield Tech, no augments, no guild bonus",
            "Choose for me",
            false,
            "Fortitude — blue",
        ),
    ] {
        let mut d = Dialogue::new();
        d.text(prompt, &catalog);
        d.current.buffs.stim_accuracy = true;
        assert!(d.choose(option, &catalog).character.is_none());
        let built = d.choose(option, &catalog);
        assert!(built.character.is_some(), "{}", built.text);
        assert!(built.text.contains(name), "{}", built.text);
        assert_eq!(d.current.buffs.stim_mastery, mastery);
        assert_eq!(d.current.buffs.stim_endurance, !mastery);
        assert!(!d.current.buffs.stim_accuracy);
        assert!(d.model.seen.is_empty());
    }
}

#[test]
fn build_choices_runtime_above_220_reports_diagnostic_without_equipping() {
    let catalog = watchman_with_fixed_ratings(2862, 2403);
    let mut d = Dialogue::new();
    let question = d.text(
        "Build Watchman, GCD 1.4, no augments, no guild bonus, no stim, reserve 150–200, standard helmet",
        &catalog,
    );
    assert!(question.text.contains("+221"), "{}", question.text);
    let result = d.choose("Balance", &catalog);
    assert!(result.character.is_none());
    assert!(result.text.contains("+221") && result.text.contains("+220"));
    assert_eq!(d.current, Character::default());
    assert!(d.model.seen.is_empty());
}

#[test]
fn build_choices_production_full_preview_handles_balance_as_priority_not_discipline() {
    let catalog = Catalog::load();
    let prompt =
        "Recommend a Vengeance build, GCD 1.4\nwith\u{a0}Zeal, 286 augments, red stim, no reserve, balance, standard helmet";
    let request = super::super::build_choices::BuildDraft::start(prompt, &catalog, false)
        .unwrap()
        .to_request()
        .unwrap();
    let response = call(
        "1",
        "simulate_requested_build",
        super::super::compact_build_inputs(&request),
    );
    let body = json!({"choices":[{"finish_reason":"tool_calls","message":response}]}).to_string();
    let base = server(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ));
    let config =
        super::super::ProviderConfig::from_settings(Some(base), Some("fixture".into()), 3000)
            .unwrap();
    let reply = super::super::run(
        &config,
        &catalog,
        &Character::default(),
        &chat(prompt),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(reply.character.is_none());
    let report = reply
        .reports
        .iter()
        .find(|r| r.tool == "simulate_requested_build")
        .expect(&reply.text);
    assert_eq!(report.result["source"], "model_tool_call");
    assert_eq!(report.arguments["request"]["dps_priority"], "balanced");
    assert!(!reply.text.contains("Madness"));
}

#[test]
fn build_choices_runtime_switches_language_only_for_language_bearing_answers() {
    let catalog = Catalog::load();
    let mut d = Dialogue::new();
    d.text("Собери Watchman, ГКД 1,4", &catalog);
    let en = d.text("318 augments, Fortune, red stim, GCD 1.4", &catalog);
    assert!(en.text.contains("reserve"), "{}", en.text);
    d.choose("+150", &catalog);
    d.choose("Standard helmet", &catalog);
    let result = d.choose("Balance", &catalog);
    assert!(result.text.contains("Build assembled"));
    let ru = d.text("пересобери под 300 ауги", &catalog);
    assert!(ru.text.contains("Билд собран"), "{}", ru.text);
    let en = d.text("rebuild with 318 augments", &catalog);
    assert!(en.text.contains("Build assembled"));
}

#[test]
fn build_choices_model_tools_cannot_guess_missing_choices_or_ignore_unknown_locks() {
    let catalog = Catalog::load();
    let complete = "Build Watchman, GCD 1.4, 318 augments, Fortune, red stim, no reserve, balance, standard helmet";
    let request = super::super::build_choices::BuildDraft::start(complete, &catalog, false)
        .unwrap()
        .to_request()
        .unwrap();
    for prompt in [
        "Build Watchman".to_owned(),
        format!("{complete}, keep my helmet unchanged"),
        "maybe improve my character".into(),
    ] {
        let mut model = Script {
            replies: vec![
                call(
                    "1",
                    "prepare_actions",
                    json!({"actions":[{"type":"assemble","request":request}]}),
                ),
                json!({"role":"assistant","content":"Done."}),
            ],
            seen: vec![],
        };
        let reply = model_tool_turn(
            &mut model,
            &catalog,
            &Character::default(),
            &chat(&prompt),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(
            reply.character.is_none() && reply.save_name.is_none(),
            "{prompt}"
        );
        assert!(
            reply
                .reports
                .iter()
                .any(|r| r.tool == "prepare_actions" && r.result["error"].is_string()),
            "{:?}",
            reply.reports
        );
    }
}

#[test]
fn build_choices_runtime_unknown_lock_can_be_withdrawn_before_comparison() {
    let catalog = Catalog::load();
    let mut d = Dialogue::new();
    d.text("Build Watchman, GCD 1.4, for Hateful Entity, keep my helmet unchanged", &catalog);
    d.choose("More ratings", &catalog);
    d.choose("318", &catalog);
    d.choose("Fortune", &catalog);
    d.choose("Red", &catalog);
    let clarify = d.choose("+150", &catalog);
    assert!(clarify.character.is_none());
    assert!(
        clarify.text.contains("remaining requirements"),
        "{}",
        clarify.text
    );
    let comparison = d.text("drop that condition", &catalog);
    assert!(comparison.text.contains("2916"), "{}", comparison.text);
    assert!(d.choose("Balance", &catalog).character.is_some());
    assert!(d.model.seen.is_empty());
}

#[test]
fn build_choices_model_rechecks_caps_after_a_later_mutation_batch() {
    let catalog = Catalog::load();
    let prompt = "Build Watchman, GCD 1.4, 318 augments, Zeal, red stim, no reserve, balance, standard helmet";
    let request = super::super::build_choices::BuildDraft::start(prompt, &catalog, false)
        .unwrap()
        .to_request()
        .unwrap();
    let mut model = Script {
        replies: vec![
            call(
                "1",
                "prepare_actions",
                json!({"actions":[{"type":"assemble","request":request}]}),
            ),
            call(
                "2",
                "prepare_actions",
                json!({"actions":[{"type":"set_buff","index":16,"enabled":false}]}),
            ),
            json!({"role":"assistant","content":"Done."}),
        ],
        seen: vec![],
    };
    let reply = model_tool_turn(
        &mut model,
        &catalog,
        &Character::default(),
        &chat(&format!("{prompt}, enable Mark of Power")),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(
        reply.character.is_none(),
        "later model actions must not publish a build below its final GCD floor"
    );
    assert!(reply.text.contains("alacrity shortfall"), "{}", reply.text);
}

#[test]
fn build_choices_model_mutations_cannot_override_selected_stim_or_guild() {
    let catalog = Catalog::load();
    let prompt = "Build Watchman, GCD 1.4, 318 augments, Fortune, no stim, no reserve, balance, standard helmet";
    let request = super::super::build_choices::BuildDraft::start(prompt, &catalog, false)
        .unwrap()
        .to_request()
        .unwrap();
    for (index, enabled) in [(10, true), (17, false)] {
        for separate in [false, true] {
            let assemble = json!({"type":"assemble","request":request});
            let alter = json!({"type":"set_buff","index":index,"enabled":enabled});
            let mut replies = if separate {
                vec![
                    call("1", "prepare_actions", json!({"actions":[assemble]})),
                    call("2", "prepare_actions", json!({"actions":[alter]})),
                ]
            } else {
                vec![call(
                    "1",
                    "prepare_actions",
                    json!({"actions":[assemble,alter]}),
                )]
            };
            replies.push(json!({"role":"assistant","content":"Done."}));
            let mut model = Script {
                replies,
                seen: vec![],
            };
            let reply = model_tool_turn(
                &mut model,
                &catalog,
                &Character::default(),
                &chat(&format!("{prompt}, enable Mark of Power")),
                &AtomicBool::new(false),
                |_| {},
            )
            .unwrap();
            assert!(
                reply.character.is_none() && reply.save_name.is_none(),
                "buff {index}, separate={separate}"
            );
        }
    }
}

#[test]
fn build_choices_rejected_model_build_does_not_replace_successful_rebuild_choices() {
    let catalog = Catalog::load();
    let mut d = Dialogue::new();
    d.text(
        "Build Watchman, GCD 1.4, 318 augments, Fortune, red stim, no reserve, standard helmet",
        &catalog,
    );
    d.choose("Balance", &catalog);
    let candidate = "Build Watchman, GCD 1.4, 318 augments, Zeal, no stim, no reserve, balance, standard helmet";
    let request = super::super::build_choices::BuildDraft::start(candidate, &catalog, false)
        .unwrap()
        .to_request()
        .unwrap();
    let mut model = Script {
        replies: vec![
            call(
                "1",
                "prepare_actions",
                json!({"actions":[{"type":"assemble","request":request}]}),
            ),
            call(
                "2",
                "prepare_actions",
                json!({"actions":[{"type":"set_buff","index":16,"enabled":false}]}),
            ),
            json!({"role":"assistant","content":"Done."}),
        ],
        seen: vec![],
    };
    let prompt = format!("{candidate}, enable Mark of Power");
    let rejected = model_tool_turn(
        &mut model,
        &catalog,
        &d.current,
        &chat(&prompt),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(rejected.character.is_none());
    let turn = d.begin(&prompt);
    d.db.finish_turn(
        &turn,
        &rejected.text,
        &serde_json::to_string(&rejected.reports).unwrap(),
        None,
    )
    .unwrap();
    let rebuilt = d.text("rebuild with 300 augments", &catalog);
    let request = &rebuilt
        .reports
        .iter()
        .find(|r| r.tool == "prepare_requested_build")
        .unwrap()
        .arguments["request"];
    assert_eq!(request["guild"], "fortune");
    assert_eq!(request["stim"], "versatile");
}
