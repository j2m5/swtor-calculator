use super::chat;
use crate::alfe::{game_tools, run, ProviderConfig};
use std::sync::atomic::AtomicBool;
use swtor_core::{alfe, Catalog, Character};

struct RoleBuilds {
    pair: &'static str,
    tank: bool,
    sides: [(&'static str, &'static [&'static str]); 2],
}

const BUILDS: &[RoleBuilds] = &[
    RoleBuilds {
        pair: "Corruption/Seer",
        tank: false,
        sides: [
            (
                "Sorcerer",
                &[
                    "собери билд на сорку хила",
                    "сделай билд на сорка медика",
                    "собери билд для сорки лекаря",
                    "build a sorc healer",
                ],
            ),
            (
                "Sage",
                &[
                    "собери билд на сейджа хилера",
                    "сделай билд для мудреца на отхил",
                ],
            ),
        ],
    },
    RoleBuilds {
        pair: "Medicine/Sawbones",
        tank: false,
        sides: [
            (
                "Operative",
                &[
                    "собери билд на опера хила",
                    "сделай билд на опера-медика",
                    "собери билд для оперативника на лечение",
                    "build an operative healer",
                ],
            ),
            (
                "Scoundrel",
                &[
                    "сделай билд на скаундреля медика",
                    "собери билд на дрель-хила",
                ],
            ),
        ],
    },
    RoleBuilds {
        pair: "Bodyguard/Combat Medic",
        tank: false,
        sides: [
            (
                "Mercenary",
                &[
                    "собери билд на мерка хила",
                    "сделай билд для наёмника хилера",
                    "собери билд на мерка для отхила",
                    "собери билд для мерка чтобы хилить",
                    "build a merc medic",
                ],
            ),
            (
                "Commando",
                &["сделай билд на мандо-хила", "build a mando healer"],
            ),
        ],
    },
    RoleBuilds {
        pair: "Immortal/Defense",
        tank: true,
        sides: [
            (
                "Juggernaut",
                &[
                    "собери билд на джагу танка",
                    "сделай билд для джаггера на танкование",
                    "build a jugg tank",
                ],
            ),
            (
                "Guardian",
                &[
                    "собери билд на гарда в танковом спеке",
                    "сделай билд для гвардиана-танка",
                ],
            ),
        ],
    },
    RoleBuilds {
        pair: "Darkness/Kinetic Combat",
        tank: true,
        sides: [
            (
                "Assassin",
                &[
                    "собери билд на сина танка",
                    "собери билд на ассасина чтобы танчить",
                    "build a sin tank",
                ],
            ),
            (
                "Shadow",
                &[
                    "сделай билд для шадика-танка",
                    "собери билд на тень для танкования",
                ],
            ),
        ],
    },
    RoleBuilds {
        pair: "Shield Tech/Shield Specialist",
        tank: true,
        sides: [
            (
                "Powertech",
                &[
                    "сделай билд на пт танка",
                    "собери билд на птшку в танковом спеке",
                    "build a PT for tanking",
                ],
            ),
            (
                "Vanguard",
                &["собери билд на вангарда танка", "build a VG tank"],
            ),
        ],
    },
];

const EITHER_HEALER: &str = "собери билд на мерка или опера хила";
const NEED_CLARIFICATION: &[&str] = &[
    "собери билд на хилера",
    "собери билд на танка",
    "собери билд на джагу медика",
    EITHER_HEALER,
];

fn check_orders(
    mut check: impl FnMut(&RoleBuilds, &str, &str, &str) -> Result<(), String>,
) -> Vec<String> {
    let mut failures = Vec::new();
    for group in BUILDS {
        for ((class, prompts), spec) in group.sides.into_iter().zip(group.pair.split('/')) {
            for &prompt in prompts {
                match check(group, class, spec, prompt) {
                    Ok(()) => eprintln!("OK {prompt} -> {class} / {spec}"),
                    Err(reason) => {
                        eprintln!("FAIL {prompt} -> {reason}");
                        failures.push(format!("{prompt}: {reason}"));
                    }
                }
            }
        }
    }
    failures
}

#[test]
fn role_orders_resolve_the_requested_discipline_and_side() {
    let failures = check_orders(|group, class, spec, prompt| {
        let history = chat(prompt);
        let normalized = game_tools::request_text(&history);
        let found = alfe::search_disciplines(&normalized);
        let Some(request) = game_tools::grounded_build(&history) else {
            return Err(format!(
                "no grounded order; candidates {:?}",
                found.iter().map(|p| &p.name).collect::<Vec<_>>()
            ));
        };
        if request != alfe::BuildRequest::for_discipline(group.pair)
            || found.len() != 1
            || found[0].mentioned_side(&normalized) != Some((class, spec))
        {
            return Err(format!(
                "unexpected discipline or mirror: {}",
                request.discipline
            ));
        }
        Ok(())
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn each_documented_class_alias_accepts_its_healing_or_tanking_terms() {
    let glossary: serde_json::Value =
        serde_json::from_str(include_str!("../../../data/alfe-glossary.json")).unwrap();
    let mut failures = Vec::new();
    let mut checked = 0;
    for group in BUILDS {
        let profile = alfe::resolve_discipline(group.pair).unwrap();
        let roles: &[&str] = if group.tank {
            &[
                "танка",
                "в танковом спеке",
                "для танкования",
                "чтобы танчить",
            ]
        } else {
            &[
                "хила",
                "медика",
                "хилера",
                "лекаря",
                "для отхила",
                "на лечение",
            ]
        };
        for ((class, _), spec) in group.sides.into_iter().zip(group.pair.split('/')) {
            let aliases = glossary["classes"][&profile.bound_to_class][class]
                .as_array()
                .unwrap();
            for alias in aliases
                .iter()
                .map(|value| value.as_str().unwrap())
                .chain([class])
            {
                for role in roles {
                    let prompt = format!("собери билд на {alias} {role}");
                    let request = game_tools::grounded_build(&chat(&prompt));
                    if request.is_none_or(|r| r.discipline != group.pair)
                        || profile.mentioned_side(&prompt) != Some((class, spec))
                    {
                        failures.push(prompt);
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures in {checked} combinations, first ten: {:?}",
        failures.len(),
        failures.iter().take(10).collect::<Vec<_>>()
    );
    eprintln!("{checked} class alias and role combinations resolved");
}

#[test]
fn choosing_between_two_classes_keeps_the_shared_role_and_gear_constraints() {
    let order = "собери билд на мерка или опера хила без аугментов";
    let options = alfe::search_disciplines(order);
    let sides: Vec<_> = options
        .iter()
        .filter_map(|p| p.mentioned_side(order))
        .collect();
    assert_eq!(
        sides,
        [("Operative", "Medicine"), ("Mercenary", "Bodyguard")]
    );
    let mut history = chat(order);
    let question = game_tools::discipline_question(&options, order, true);
    assert!(
        question.contains("Operative (Medicine)") && question.contains("Mercenary (Bodyguard)"),
        "{question}"
    );
    history.push(super::ChatMessage {
        role: "assistant".into(),
        content: question,
    });
    for (choice, pair) in [
        ("мерка", "Bodyguard/Combat Medic"),
        ("опера", "Medicine/Sawbones"),
    ] {
        let mut selected = history.clone();
        selected.extend(chat(choice));
        let request = game_tools::grounded_build(&selected).expect(choice);
        assert_eq!(request.discipline, pair, "{choice}");
        assert_eq!(request.augments, alfe::Augments::None);
    }
}

#[test]
fn role_words_do_not_discard_extra_conditions_or_authorize_ambiguous_orders() {
    for &prompt in NEED_CLARIFICATION.iter().chain(
        [
            "собери билд на сорка лекаря без неизвестных модулей",
            "собери билд на мерка для отхила с неизвестным имплантом",
            "собери билд на сина чтобы танчить только в синей броне",
            "собери билд на джагу не для танкования",
            "собери билд на сорка не на лечение",
        ]
        .iter(),
    ) {
        assert!(
            game_tools::grounded_build(&chat(prompt)).is_none(),
            "{prompt}"
        );
    }
}

#[test]
#[ignore = "runs the full role and slang matrix through the configured hosted API"]
fn live_hosted_role_builds() {
    let config = ProviderConfig::from_env().unwrap();
    assert!(config.is_hosted(), "Set AI_BASE_URL and AI_MODEL for this live check");
    let catalog = Catalog::load();
    let lowest_augment = catalog
        .items
        .iter()
        .filter(|item| item.category == "augment")
        .map(|item| item.rating)
        .min()
        .expect("augment catalog");
    let turn = |history: &[super::ChatMessage]| {
        run(
            &config,
            &catalog,
            &Character::default(),
            history,
            &AtomicBool::new(false),
            |_| {},
        )
    };
    let mut failures = check_orders(|group, class, spec, prompt| {
        let reply = turn(&chat(prompt))?;
        let tools: Vec<_> = reply.reports.iter().map(|r| r.tool.as_str()).collect();
        let summary = reply.text.lines().next().unwrap_or_default();
        let character = reply
            .character
            .as_ref()
            .ok_or_else(|| format!("{tools:?} {summary}"))?;
        let report = reply
            .reports
            .iter()
            .find(|r| r.tool == "prepare_requested_build")
            .ok_or_else(|| format!("equipped via {tools:?}; {summary}"))?;
        if report.result["source"] != "model_tool_call"
            || report.result["simulation"] != false
            || report.arguments["tool_arguments"]["discipline"] != group.pair
            || report.arguments["tool_arguments"]["augments"] != "lowest"
        {
            return Err(format!(
                "unexpected model call: {} {}",
                report.result["source"], report.arguments
            ));
        }
        let title = if prompt.starts_with("build ") {
            "Build assembled."
        } else {
            "Билд собран."
        };
        if summary != format!("{title} {class} — {spec}.") {
            return Err(format!(
                "unexpected class, discipline or reply language: {summary}"
            ));
        }
        let buffs = &character.buffs;
        if character.equipment.iter().flatten().count() != 14
            || !buffs.guild_critical
            || buffs.stim_accuracy
            || buffs.discipline_accuracy != group.tank
            || buffs.stim_endurance != group.tank
            || buffs.stim_mastery == group.tank
        {
            return Err("wrong equipment, stim or role bonuses".into());
        }
        let augmented = character.equipment.iter().flatten().all(|item| {
            character
                .modifications
                .get(&item.id)
                .into_iter()
                .flatten()
                .flatten()
                .any(|o| {
                    catalog.items[o.item].category == "augment"
                        && catalog.items[o.item].rating == lowest_augment
                })
        });
        if !augmented {
            return Err("missing lowest-rating augment on an equipped item".into());
        }
        Ok(())
    });
    for &prompt in NEED_CLARIFICATION {
        let mut history = chat(prompt);
        match turn(&history) {
            Ok(reply)
                if reply.character.is_none()
                    && !reply.ask_save_name
                    && reply.save_name.is_none()
                    && reply.text.contains('?')
                    && crate::alfe::language::matches(&reply.text, true, &catalog) =>
            {
                eprintln!(
                    "QUESTION {prompt} -> {}",
                    reply.text.lines().next().unwrap_or_default()
                );
                if prompt == EITHER_HEALER {
                    if !reply.text.contains("Operative (Medicine)")
                        || !reply.text.contains("Mercenary (Bodyguard)")
                    {
                        failures.push(format!("incorrect healer choices: {}", reply.text));
                    }
                    history.push(super::ChatMessage {
                        role: "assistant".into(),
                        content: reply.text,
                    });
                    history.extend(chat("опера"));
                    let selected = turn(&history).expect("live follow-up to the class choice");
                    if selected.character.as_ref().is_some_and(|c| {
                        c.equipment.iter().flatten().count() == 14 && c.buffs.stim_mastery
                    }) && selected
                        .text
                        .starts_with("Билд собран. Operative — Medicine.")
                        && selected.reports.iter().any(|r| {
                            r.tool == "prepare_requested_build"
                                && r.result["source"] == "model_tool_call"
                                && r.arguments["tool_arguments"]["discipline"]
                                    == "Medicine/Sawbones"
                        })
                    {
                        eprintln!("FOLLOW-UP опера -> Operative / Medicine");
                    } else {
                        failures.push(format!(
                            "опера after the class choice: {}",
                            selected.text.lines().next().unwrap_or_default()
                        ));
                    }
                }
            }
            Ok(reply) => failures.push(format!(
                "{prompt}: changed={}, reply={}",
                reply.character.is_some(),
                reply.text.lines().next().unwrap_or_default()
            )),
            Err(error) => failures.push(format!("{prompt}: {error}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
