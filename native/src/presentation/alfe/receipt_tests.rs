use super::*;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use std::path::PathBuf;
use swtor_core::{
    alfe::{prepare, BuildRequest, GameAction},
    saves::BuildStore,
    Character,
};

#[test]
fn advice_prefix_receipt_reopens_exact_state_commits_once_and_undoes() {
    use swtor_core::alfe::*;
    let mut f=Fixture::new();
    let mut request=BuildRequest::for_discipline("Watchman");
    request.gcd=Some(GcdTarget::Standard);
    request.guild=Some(GuildBonus::None);
    request.stim=Some(Stim::None);
    request.alacrity_reserve=Some(AlacrityReserve::None);
    request.augments=Augments::Rating(300);
    let before=assemble(&f.screen.catalog,&request).unwrap();
    f.screen.publish_character(&f.window,before.clone());
    let order=AugmentRequest{advice:AdviceRequest::new(request),target_rating:318,quantity:AugmentQuantity::ExactReplacements(4)};
    let analysis=plan_augments(&f.screen.catalog,&before,&order,&AtomicBool::new(false)).unwrap();
    let expected=replay_stages(&f.screen.catalog,&before,&analysis.options[0].option,2).unwrap();
    let proposal=f.screen.store().unwrap().begin_turn(None,"Show four upgrades").unwrap();
    let reports=serde_json::json!([{"tool":"plan_augments","arguments":{},"result":{"source":"calculator","simulation":true,"offer":{"version":1,"analysis_id":"analysis-1","origin":"equipped","baseline":before,"request":{"augments":order},"analysis":{"augments":analysis}}}}]);
    f.screen.store().unwrap().finish_turn(&proposal,"Four upgrades",&reports.to_string(),None).unwrap();
    let turn=f.screen.store().unwrap().begin_turn(Some(&proposal.chat_id),"Apply option 1, the first two replacements").unwrap();
    let history=f.screen.store().unwrap().turns(&turn.chat_id).unwrap();
    let context=runtime::BuildContext::restore(&history,&turn.id);
    let messages=conversation(&history,&turn.id).unwrap();
    assert!(messages.iter().all(|m|!m.content.contains("\"offer\"")&&!m.content.contains("\"after\"")));
    let config=runtime::ProviderConfig{base_url:"http://127.0.0.1:1/v1".into(),model:Some("unused".into()),timeout_ms:100,..Default::default()};
    let reply=runtime::run_with_context(&config,&f.screen.catalog,&before,&messages,&context,&AtomicBool::new(false),|_|{}).unwrap();
    assert_eq!(reply.character.as_ref(),Some(&expected),"{}",reply.text);
    assert!(reply.text.contains("Superior "),"Actual installed augment names are visible: {}",reply.text);
    let job=Job{turn:turn.clone(),russian:false,revision:f.screen.revision,cancel:Arc::new(AtomicBool::new(false)),events:mpsc::channel().1,progress:String::new()};
    let duplicate=reply.clone();
    commit_reply(&mut f.screen,&f.window,&job,reply,false).unwrap();
    assert_eq!(f.screen.character,expected);
    let stored=f.stored(&job);
    assert!(stored.answer.contains("The proposed changes were applied in the calculator."),"{}",stored.answer);
    let reopened=BuildStore::open(&f.path).unwrap();
    let stored=reopened.turns(&job.turn.chat_id).unwrap().pop().unwrap();
    let reports:serde_json::Value=serde_json::from_str(&stored.reports).unwrap();
    assert_eq!(serde_json::from_value::<Character>(reports[0]["result"]["after"].clone()).unwrap(),expected);
    let _=commit_reply(&mut f.screen,&f.window,&job,duplicate,false);
    assert_eq!(f.screen.character,expected);
    assert!(f.screen.store().unwrap().list().unwrap().is_empty());
    assert!(f.screen.undo_alfe_change(&f.window,&turn.id).unwrap());
    assert_eq!(f.screen.character,before);
    drop(reopened);
}

#[test]
fn build_choices_receipt_commits_the_real_local_character_once_and_keeps_state_private() {
    let mut f = Fixture::new();
    let config = runtime::ProviderConfig { base_url: "http://127.0.0.1:1/v1".into(), model: Some("unused".into()), timeout_ms: 100, ..Default::default() };
    let first = f.screen.store().unwrap().begin_turn(None, "Собери Watchman, 318 ауги, ГКД 1,4, Fortune, красный стим, запас +150–200, под рейдовую маску").unwrap();
    let initial = f.screen.character.clone();
    let mut turn = first.clone();
    for selected in [None, Some("Баланс")] {
        if let Some(selected) = selected {
            turn = f.screen.store().unwrap().begin_choice(&first.chat_id, &first.id, selected).unwrap().unwrap();
        }
        let history = f.screen.store().unwrap().turns(&turn.chat_id).unwrap();
        let context = runtime::BuildContext::restore(&history, &turn.id);
        let messages = conversation(&history, &turn.id).unwrap();
        assert!(messages.iter().all(|m| !m.content.contains("build_choices_state") && !m.content.contains("\"before\"")));
        let reply = runtime::run_with_context(&config, &f.screen.catalog, &f.screen.character, &messages, &context, &AtomicBool::new(false), |_| {}).unwrap();
        if selected.is_some() { assert!(reply.character.is_some(), "{}\n{:?}", reply.text, reply.reports); }
        let job = Job { turn: turn.clone(), russian: true, revision: f.screen.revision, cancel: Arc::new(AtomicBool::new(false)), events: mpsc::channel().1, progress: String::new() };
        let duplicate = reply.clone();
        commit_reply(&mut f.screen, &f.window, &job, reply, false).unwrap();
        let stored = f.stored(&job);
        if selected.is_none() {
            assert_eq!(f.screen.character, initial);
            assert!(!stored.answer.contains("Билд применён"));
        } else {
            assert!(stored.answer.contains("Билд применён в калькуляторе."));
            assert!(stored.answer.contains("6238"));
            let actual = f.screen.character.clone();
            let _ = commit_reply(&mut f.screen, &f.window, &job, duplicate, false);
            assert_eq!(f.screen.character, actual);
            assert_eq!(actual.stats(&f.screen.catalog).buffed_accuracy, 2916);
            assert_eq!(actual.stats(&f.screen.catalog).alacrity, 2376);
        }
    }
    assert!(f.screen.store().unwrap().list().unwrap().is_empty());
}

struct TestPlatform;
impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

struct Fixture {
    window: CalculatorWindow,
    screen: Screen,
    path: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        slint::platform::set_platform(Box::new(TestPlatform)).unwrap();
        let window = CalculatorWindow::new().unwrap();
        let screen = Screen::new(&window);
        let path = std::env::temp_dir().join(format!(
            "swtor-receipt-{}-{}.sqlite3",
            std::process::id(),
            fastrand::u64(..)
        ));
        screen
            .database
            .set(BuildStore::open(&path).unwrap())
            .ok()
            .unwrap();
        Self {
            window,
            screen,
            path,
        }
    }
    fn job(&self, russian: bool) -> Job {
        let turn = self
            .screen
            .store()
            .unwrap()
            .begin_turn(
                None,
                if russian {
                    "собери билд"
                } else {
                    "assemble a build"
                },
            )
            .unwrap();
        Job {
            turn,
            russian,
            revision: self.screen.revision,
            cancel: Arc::new(AtomicBool::new(false)),
            events: mpsc::channel().1,
            progress: String::new(),
        }
    }
    fn built(&self, tool: &str, partial: bool) -> TurnResult {
        let mut request = BuildRequest::for_discipline("Darkness");
        if partial {
            request.slots = Some(vec![0]);
        }
        let prepared = prepare(
            &self.screen.catalog,
            &Character::default(),
            &[GameAction::Assemble { request }],
        )
        .unwrap();
        TurnResult {
            text: "Equipment details.".into(),
            character: Some(prepared.character),
            save_name: None,
            ask_save_name: false,
            reports: vec![ToolReport {
                tool: tool.into(),
                arguments: serde_json::json!({}),
                result: serde_json::json!({"simulation":false,"facts":prepared.facts}),
            }],
        }
    }
    fn stored(&self, job: &Job) -> StoredTurn {
        self.screen
            .store()
            .unwrap()
            .turns(&job.turn.chat_id)
            .unwrap()
            .into_iter().find(|turn| turn.id == job.turn.id).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.screen.database.take();
        std::fs::remove_file(&self.path).unwrap();
    }
}

#[test]
fn published_assemblies_put_a_localized_receipt_in_the_answer_and_reopened_history() {
    let mut f = Fixture::new();
    for (russian, tool, partial, source, receipt) in [
        (
            true,
            "prepare_requested_build",
            false,
            "automatic",
            "Билд применён в калькуляторе.",
        ),
        (
            false,
            "prepare_actions",
            false,
            "model_tool_call",
            "Build applied in the calculator.",
        ),
        (
            false,
            "prepare_requested_build",
            false,
            "confirmed_catalog_alternative",
            "Build applied in the calculator.",
        ),
        (
            true,
            "prepare_actions",
            true,
            "model_tool_call",
            "Билд применён в калькуляторе.",
        ),
    ] {
        let job = f.job(russian);
        let mut reply = f.built(tool, partial);
        reply.reports[0].result["source"] = serde_json::json!(source);
        let character = reply.character.clone().unwrap();
        let changed = character != f.screen.character;
        let revision = f.screen.revision;
        commit_reply(&mut f.screen, &f.window, &job, reply, false).unwrap();
        assert_eq!(f.screen.character, character);
        assert_eq!(f.screen.revision, revision + u64::from(changed));
        let expected = format!("Equipment details.\n\n{receipt}");
        assert_eq!(f.stored(&job).answer, expected);
        let reopened = BuildStore::open(&f.path).unwrap();
        assert_eq!(
            reopened.turns(&job.turn.chat_id).unwrap()[0].answer,
            expected
        );
    }
}

#[test]
fn previews_errors_and_non_assemble_changes_never_receive_an_application_receipt() {
    let mut f = Fixture::new();
    for (tool, action, simulation, error, character) in [
        ("simulate", "assemble", true, false, false),
        ("simulate_requested_build", "assemble", true, false, false),
        ("prepare_actions", "assemble", true, false, true),
        ("prepare_actions", "assemble", false, true, true),
        ("prepare_actions", "assemble", false, false, false),
        ("buy_items", "buy", false, false, true),
        ("prepare_actions", "equip", false, false, true),
        ("read_character", "assemble", false, false, true),
        ("save_build", "assemble", false, false, false),
    ] {
        let job = f.job(false);
        let mut result = serde_json::json!({"simulation":simulation,"facts":[{"action":action}]});
        if error {
            result["error"] = serde_json::json!("Rejected");
        }
        let reply = TurnResult {
            text: "Details.".into(),
            character: character.then(Character::default),
            save_name: (tool == "save_build").then(|| "Saved equipment".into()),
            ask_save_name: false,
            reports: vec![ToolReport {
                tool: tool.into(),
                arguments: serde_json::json!({"actions":[{"type":"assemble"}]}),
                result,
            }],
        };
        commit_reply(&mut f.screen, &f.window, &job, reply, false).unwrap();
        assert_eq!(
            f.stored(&job).answer,
            "Details.",
            "{tool}, {action}, simulation={simulation}, error={error}, character={character}"
        );
    }
}

#[test]
fn rejected_or_duplicate_finishes_do_not_publish_or_rewrite_the_answer() {
    let mut f = Fixture::new();
    for rejection in ["stale", "cancelled", "deleted", "duplicate", "save failure"] {
        let mut job = f.job(false);
        let mut reply = f.built("prepare_actions", true);
        match rejection {
            "stale" => f.screen.revision += 1,
            "cancelled" => f
                .screen
                .store()
                .unwrap()
                .fail_turn(&job.turn, "Stopped.")
                .unwrap(),
            "deleted" => {
                f.screen
                    .store()
                    .unwrap()
                    .delete_chat(&job.turn.chat_id)
                    .unwrap();
            }
            "duplicate" => {
                f.screen
                    .store()
                    .unwrap()
                    .finish_turn(&job.turn, "Existing answer.", "[]", None)
                    .unwrap();
                job.revision = f.screen.revision;
            }
            "save failure" => reply.save_name = Some(String::new()),
            _ => unreachable!(),
        }
        let before = f.screen.character.clone();
        let revision = f.screen.revision;
        let result = commit_reply(&mut f.screen, &f.window, &job, reply, false);
        assert_eq!(result.is_ok(), rejection == "duplicate", "{rejection}");
        assert_eq!(f.screen.character, before, "{rejection}");
        assert_eq!(f.screen.revision, revision, "{rejection}");
        if rejection != "deleted" {
            let turn = f.stored(&job);
            assert!(
                !turn.answer.contains("Build applied in the calculator."),
                "{rejection}"
            );
            if rejection == "duplicate" {
                assert_eq!(turn.answer, "Existing answer.");
            }
        }
    }
}

#[test]
fn rendering_keeps_old_answers_unlabelled_and_reveals_the_persisted_receipt() {
    let mut f = Fixture::new();
    let old = f.job(false);
    let reply = f.built("prepare_actions", true);
    let reports = serde_json::to_string(&reply.reports).unwrap();
    f.screen
        .store()
        .unwrap()
        .finish_turn(&old.turn, "Old answer.", &reports, None)
        .unwrap();
    let mut job = f.job(false);
    job.turn = f
        .screen
        .store()
        .unwrap()
        .begin_turn(Some(&old.turn.chat_id), "assemble a build")
        .unwrap();
    commit_reply(&mut f.screen, &f.window, &job, reply, true).unwrap();
    let placeholder = Screen::new(&f.window);
    let screen = Rc::new(RefCell::new(std::mem::replace(&mut f.screen, placeholder)));
    let mut panel = Panel {
        screen: screen.clone(),
        selected: Some(old.turn.chat_id.clone()),
        drafts: HashMap::new(),
        jobs: HashMap::new(),
        rows: Rc::new(VecModel::default()),
        reveal: None,
        timer: Timer::default(),
    };
    panel.render(&f.window, Some(&job.turn.id)).unwrap();
    assert_eq!(panel.rows.row_data(2).unwrap().text.as_str(), "Old answer.");
    assert!(panel.reveal.is_some());
    panel.reveal_words(&f.window, true);
    let answer = panel.rows.row_data(panel.rows.row_count() - 1).unwrap();
    assert_eq!(answer.role.as_str(), "assistant");
    assert_eq!(
        answer.text.as_str(),
        "Equipment details.\n\nBuild applied in the calculator."
    );
    assert!(!f.window.global::<AlfeController>().get_revealing());
    let undo_id = f.window.global::<AlfeController>().get_undo_id();
    assert_eq!(undo_id.as_str(), format!("{}/assistant", job.turn.id));
    panel.show_chat(&f.window, None).unwrap();
    panel
        .show_chat(&f.window, Some(job.turn.chat_id.clone()))
        .unwrap();
    assert_eq!(f.window.global::<AlfeController>().get_undo_id(), undo_id);
    assert!(panel
        .screen
        .borrow_mut()
        .undo_alfe_change(&f.window, &job.turn.id)
        .unwrap());
    panel.render(&f.window, None).unwrap();
    let answer = panel.rows.row_data(panel.rows.row_count() - 1).unwrap();
    assert!(answer.text.contains("Change undone:"));
    assert!(f.window.global::<AlfeController>().get_undo_id().is_empty());
    drop(panel);
    f.screen = Rc::try_unwrap(screen).ok().unwrap().into_inner();
}

#[test]
fn undo_restores_exact_character_once_and_leaves_saved_builds_alone() {
    let mut f = Fixture::new();
    let first = f.job(true);
    let reply = f.built("prepare_actions", false);
    commit_reply(&mut f.screen, &f.window, &first, reply, false).unwrap();
    let before = f.screen.character.clone();
    let job = f.job(true);
    let mut reply = f.built("prepare_actions", true);
    reply.save_name = Some("Keep this build".into());
    commit_reply(&mut f.screen, &f.window, &job, reply, false).unwrap();
    let saved = f.screen.store().unwrap().list().unwrap();
    let saved_character = f
        .screen
        .store()
        .unwrap()
        .load(&saved[0].key, &f.screen.catalog)
        .unwrap();
    assert_ne!(f.screen.character, before);
    assert_eq!(
        f.window.global::<AlfeController>().get_undo_id().as_str(),
        format!("{}/assistant", job.turn.id)
    );
    assert!(f.screen.undo_alfe_change(&f.window, &job.turn.id).unwrap());
    assert_eq!(f.screen.character, before);
    assert_eq!(f.screen.store().unwrap().list().unwrap().len(), saved.len());
    assert_eq!(
        f.screen
            .store()
            .unwrap()
            .load(&saved[0].key, &f.screen.catalog)
            .unwrap(),
        saved_character
    );
    assert!(f.screen.undo_notes.contains_key(&job.turn.id));
    assert!(!f.screen.undo_alfe_change(&f.window, &job.turn.id).unwrap());
    assert!(f.window.global::<AlfeController>().get_undo_id().is_empty());
}

#[test]
fn read_only_replies_keep_undo_but_actual_manual_changes_and_later_alfe_changes_invalidate_it() {
    let mut f = Fixture::new();
    let job = f.job(false);
    let reply = f.built("prepare_actions", true);
    commit_reply(&mut f.screen, &f.window, &job, reply, false).unwrap();
    let readonly = f.job(false);
    commit_reply(
        &mut f.screen,
        &f.window,
        &readonly,
        TurnResult {
            text: "Help".into(),
            character: None,
            save_name: None,
            ask_save_name: false,
            reports: vec![],
        },
        false,
    )
    .unwrap();
    assert!(f.screen.alfe_undo.is_some());
    // A rejected manual action is not a mutation.
    let revision = f.screen.revision;
    assert!(f
        .screen
        .apply(&f.window, super::super::Action::Move(0, 0))
        .is_err());
    assert_eq!(f.screen.revision, revision);
    assert!(f.screen.alfe_undo.is_some());
    f.screen
        .apply(&f.window, super::super::Action::Buff(0))
        .unwrap();
    assert!(!f.screen.undo_alfe_change(&f.window, &job.turn.id).unwrap());
    let next = f.job(false);
    let reply = f.built("prepare_actions", true);
    commit_reply(&mut f.screen, &f.window, &next, reply, false).unwrap();
    assert!(!f.screen.undo_alfe_change(&f.window, &job.turn.id).unwrap());
    assert!(f.screen.undo_alfe_change(&f.window, &next.turn.id).unwrap());
}

#[test]
fn undo_invalidates_inflight_changes_and_deleted_origin_cannot_restore() {
    let mut f = Fixture::new();
    let applied = f.job(false);
    let reply = f.built("prepare_actions", true);
    commit_reply(&mut f.screen, &f.window, &applied, reply, false).unwrap();
    let inflight = f.job(false);
    let late = f.built("prepare_actions", false);
    assert!(f
        .screen
        .undo_alfe_change(&f.window, &applied.turn.id)
        .unwrap());
    let restored = f.screen.character.clone();
    assert!(commit_reply(&mut f.screen, &f.window, &inflight, late, false).is_err());
    assert_eq!(f.screen.character, restored);
    let applied = f.job(false);
    let reply = f.built("prepare_actions", true);
    commit_reply(&mut f.screen, &f.window, &applied, reply, false).unwrap();
    let before = f.screen.character.clone();
    f.screen
        .store()
        .unwrap()
        .delete_chat(&applied.turn.chat_id)
        .unwrap();
    assert!(!f
        .screen
        .undo_alfe_change(&f.window, &applied.turn.id)
        .unwrap());
    assert_eq!(f.screen.character, before);
    assert!(f.window.global::<AlfeController>().get_undo_id().is_empty());
}

#[test]
fn unchanged_publication_and_rejected_finish_do_not_replace_the_last_undo() {
    let mut f = Fixture::new();
    let applied = f.job(false);
    let reply = f.built("prepare_actions", true);
    commit_reply(&mut f.screen, &f.window, &applied, reply, false).unwrap();
    let expected = f.window.global::<AlfeController>().get_undo_id();
    let readonly = f.job(false);
    let revision = f.screen.revision;
    let reply = TurnResult {
        text: "Unchanged".into(),
        character: Some(f.screen.character.clone()),
        save_name: None,
        ask_save_name: false,
        reports: vec![],
    };
    commit_reply(&mut f.screen, &f.window, &readonly, reply, false).unwrap();
    assert_eq!(f.screen.revision, revision);
    assert_eq!(f.window.global::<AlfeController>().get_undo_id(), expected);
    let rejected = f.job(false);
    f.screen
        .store()
        .unwrap()
        .fail_turn(&rejected.turn, "Stopped")
        .unwrap();
    let reply = f.built("prepare_actions", false);
    assert!(commit_reply(&mut f.screen, &f.window, &rejected, reply, false).is_err());
    assert_eq!(f.window.global::<AlfeController>().get_undo_id(), expected);
    assert!(f
        .screen
        .undo_alfe_change(&f.window, &applied.turn.id)
        .unwrap());
}

#[test]
fn refit_receipts_require_a_real_successful_refit_publication() {
    let mut f = Fixture::new();
    for (russian, simulation, error, character) in [
        (true, false, false, true),
        (false, false, false, true),
        (true, true, false, true),
        (true, false, true, true),
        (true, false, false, false),
    ] {
        let job = f.job(russian);
        let mut reply = f.built("apply_current_refit", true);
        if !character {
            reply.character = None;
        }
        reply.reports[0].result =
            serde_json::json!({"simulation":simulation,"facts":[{"action":"refit"}]});
        if error {
            reply.reports[0].result["error"] = serde_json::json!("Rejected");
        }
        commit_reply(&mut f.screen, &f.window, &job, reply, false).unwrap();
        let text = f.stored(&job).answer;
        let expected = character && !simulation && !error;
        assert_eq!(
            text.contains(if russian {
                "Предложенные замены применены в калькуляторе."
            } else {
                "The proposed changes were applied in the calculator."
            }),
            expected
        );
        assert!(!text.contains("Build applied in the calculator."));
    }
}
