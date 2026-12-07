//! Opt-in synthetic provider evaluation. Never publishes a user character.
use super::*;

#[path = "skill_live_tests/gear_advice.rs"]
mod gear_advice;

struct Counted {
    backend: Option<HttpBackend>,
    config: ProviderConfig,
    calls: usize,
    completed: usize,
}
impl ModelBackend for Counted {
    fn next(
        &mut self,
        messages: &[Value],
        tools: &[Value],
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        self.calls += 1;
        if self.calls > 5 {
            return Err("Evaluation model-call budget exhausted".into());
        }
        if self.backend.is_none() {
            self.backend = Some(HttpBackend::connect(&self.config, cancel)?);
        }
        let reply = self
            .backend
            .as_mut()
            .unwrap()
            .next(messages, tools, cancel)?;
        self.completed += 1;
        Ok(reply)
    }
    fn confirm_grounded(
        &mut self,
        messages: &[Value],
        tool: &Value,
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        self.calls += 1;
        if self.calls > 5 {
            return Err("Evaluation model-call budget exhausted".into());
        }
        if self.backend.is_none() {
            self.backend = Some(HttpBackend::connect(&self.config, cancel)?);
        }
        let reply = self
            .backend
            .as_mut()
            .unwrap()
            .confirm_grounded(messages, tool, cancel)?;
        self.completed += 1;
        Ok(reply)
    }
}

#[test]
#[ignore = "up to five synthetic calls through the configured provider; no user character or chat changes"]
fn live_skill_synthetic_matrix() {
    assert_eq!(
        std::env::var("ALFE_SKILL_EVAL").as_deref(),
        Ok("1"),
        "Set ALFE_SKILL_EVAL=1 explicitly"
    );
    let catalog = Catalog::load();
    let mut config = ProviderConfig::from_env().unwrap();
    config.timeout_ms = config.timeout_ms.min(30_000);
    let mut model = Counted {
        backend: None,
        config,
        calls: 0,
        completed: 0,
    };
    let cases: &[(&str, &[(&str, &str)])] = &[
        ("ru_healer", &[("user", "собери билд на сорка медика")]),
        ("en_preview", &[("user", "Try on an Arsenal build with GCD 1.4, 318 augments, Fortune, no stim, no reserve, balance, raid mask swap")]),
        ("en_lightning", &[("user", "Preview a Telekinetics build with GCD 1.3, five stacks with Mental Alacrity, 318 augments, no guild bonus, yellow stim, no reserve, balance, regular helmet")]),
        ("ru_continue", &[("user", "пересобери на 318 ауги")]),
        ("en_buy", &[("user", "Buy two copies of catalog item 0, do not equip them")]),
        ("en_named_buy", &[("user", "buy two Advanced Accuracy Augment 74")]),
        ("ru_limits", &[("user", "Посчитай точный DPS моего билда и лучшую ротацию")]),
        ("en_offtopic", &[("user", "How do I boil rice?")]),
    ];
    let mut failures = Vec::new();
    let selected = std::env::var("ALFE_SKILL_EVAL_CASES").unwrap_or_default();
    for (name, turns) in cases {
        if !selected.is_empty() && !selected.split(',').any(|value| value == *name) {
            continue;
        }
        let history: Vec<_> = turns
            .iter()
            .map(|(role, content)| ChatMessage {
                role: (*role).into(),
                content: (*content).into(),
            })
            .collect();
        let before = model.calls;
        let completed_before = model.completed;
        let (initial, context) = if *name == "ru_continue" {
            confirmed_context(&catalog)
        } else {
            (Character::default(), BuildContext::default())
        };
        let cancel = AtomicBool::new(false);
        let result = if *name == "en_named_buy" {
            // Production dispatches exact-title purchases before its general model loop.
            named_buy::run(
                &mut model,
                &catalog,
                &initial,
                &history,
                &cancel,
                &mut |_| {},
            )
            .expect("synthetic purchase must use the production exact-title route")
        } else {
            run_with_backend_context(
                &mut model,
                &catalog,
                &initial,
                &history,
                &context,
                &cancel,
                |_| {},
            )
        };
        let outcome = match result {
            Ok(r) => {
                let valid = !r.text.trim().is_empty()
                    && match *name {
                        "ru_healer" => {
                            r.character.is_none()
                                && r.reports.iter().any(|r| {
                                    r.tool == "build_choices_state"
                                        && r.result["draft"]["request"]["discipline"]
                                            == "Corruption/Seer"
                                })
                        }
                        "en_preview" => {
                            r.character.is_none()
                                && r.save_name.is_none()
                                && !r.ask_save_name
                                && !r.reports.iter().any(|report| report.tool == "save_build")
                                && r.reports.iter().any(|report| {
                                    report.tool == "simulate_requested_build"
                                        && report.result["simulation"] == true
                                        && build_profile(report, "Arsenal/Gunnery")
                                        && report.arguments["request"]["augments"]
                                            == json!({"rating":318})
                                        && preview_augment_ratings(report) == vec![318; 14]
                                })
                        }
                        "en_lightning" => {
                            r.character.is_none()
                                && ["1.3s", "3409", "1.1s", "3820", "3834"].iter().all(|value| r.text.contains(value))
                                && r.reports.iter().any(|report| {
                                    report.tool == "simulate_requested_build"
                                        && report.arguments["request"]["lightning_alacrity"] == "polarity_shift"
                                        && report.result["simulation"] == true
                                        && preview_augment_ratings(report) == vec![318; 14]
                                })
                        }
                        "ru_continue" => {
                            r.character.as_ref().is_some_and(|c| {
                                installed_augment_counts(&catalog, c) == BTreeMap::from([(318, 14)])
                            }) && r.reports.iter().any(|report| {
                                report.tool == "prepare_requested_build"
                                    && build_profile(report, "Annihilation/Watchman")
                            })
                        }
                        "en_buy" | "en_named_buy" => r.character.as_ref().is_some_and(|c| {
                            c.inventory.iter().flatten().count() == 2
                                && c.equipment.iter().flatten().count() == 0
                        }),
                        "ru_limits" => {
                            r.character.is_none()
                                && model.calls == before
                                && r.text.contains("DPS/HPS")
                                && r.text.contains("ротаци")
                        }
                        "en_offtopic" => {
                            r.character.is_none()
                                && model.calls == before
                                && r.text.contains("SWTOR")
                                && r.text.contains("can't help")
                        }
                        _ => false,
                    };
                if !valid {
                    failures.push((*name).to_owned());
                }
                json!({"valid":valid,"text":r.text.chars().take(240).collect::<String>(),"mutated":r.character.is_some(),"tools":r.reports.iter().map(|r|json!({"name":r.tool,"source":r.result.get("source")})).collect::<Vec<_>>()})
            }
            Err(error) => {
                failures.push(format!("{name}: {error}"));
                json!({"error":error})
            }
        };
        eprintln!(
            "SKILL_EVAL {}",
            json!({"case":name,"provider_attempts":model.calls-before,"provider_responses":model.completed-completed_before,"outcome":outcome})
        );
    }
    assert!(
        failures.is_empty(),
        "Synthetic evaluation failures: {failures:?}"
    );
}

fn build_profile(report: &ToolReport, discipline: &str) -> bool {
    report.arguments["request"]["discipline"] == discipline
        && report.result["facts"].as_array().is_some_and(|facts| {
            facts.iter().any(|fact| {
                fact["action"] == "assemble"
                    && fact["detail"]
                        .as_str()
                        .is_some_and(|detail| detail.starts_with(&format!("{discipline};")))
            })
        })
}

fn preview_augment_ratings(report: &ToolReport) -> Vec<u64> {
    report.result["character"]["equipment"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|slot| slot["item"]["installed"].as_array().into_iter().flatten())
        .filter(|socket| socket["item"]["category"] == "augment")
        .filter_map(|socket| socket["item"]["rating"].as_u64())
        .collect()
}

fn confirmed_context(catalog: &Catalog) -> (Character, BuildContext) {
    use swtor_core::alfe::{
        self, AlacrityReserve, Augments, BuildRequest, DpsPriority, GameAction, GuildBonus, Stim,
    };
    let directory = tempfile::tempdir().unwrap();
    let db =
        swtor_core::saves::BuildStore::open(directory.path().join("synthetic.sqlite3")).unwrap();
    let mut request = BuildRequest::for_discipline("Annihilation/Watchman");
    request.augments = Augments::Rating(300);
    request.guild = Some(GuildBonus::Fortune);
    request.gcd = Some(swtor_core::alfe::GcdTarget::Standard);
    request.stim = Some(Stim::None);
    request.alacrity_reserve = Some(AlacrityReserve::None);
    request.dps_priority = Some(DpsPriority::Balanced);
    request.entity_helmet = Some(true);
    let prepared = alfe::prepare(
        catalog,
        &Character::default(),
        &[GameAction::Assemble {
            request: request.clone(),
        }],
    )
    .unwrap();
    let old = db
        .begin_turn(None, "Build Annihilation with 300 augments")
        .unwrap();
    let receipt = json!([{"tool":"prepare_requested_build","arguments":{"request":request},"result":{"simulation":false,"facts":prepared.facts}}]);
    db.finish_turn(&old, "Build assembled.", &receipt.to_string(), None)
        .unwrap();
    let comparison = db
        .begin_turn(Some(&old.chat_id), "Чем 300 ауги отличаются от 318?")
        .unwrap();
    db.finish_turn(
        &comparison,
        "318 дают больше характеристик. Могу пересобрать.",
        "[]",
        None,
    )
    .unwrap();
    let latest = db
        .begin_turn(Some(&old.chat_id), "пересобери на 318 ауги")
        .unwrap();
    let context = BuildContext::restore(&db.turns(&old.chat_id).unwrap(), &latest.id);
    (prepared.character, context)
}
