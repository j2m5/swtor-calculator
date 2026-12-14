use crate::alfe::build_choices::{BuildDraft, BuildField, BuildMode};
use swtor_core::{
    alfe::{AlacrityReserve, Augments, DpsPriority, GcdTarget, GuildBonus, LightningAlacrity, Stim},
    Catalog,
};

#[test]
fn gcd_choices_precede_guild_and_preserve_explicit_modifiers() {
    let catalog = Catalog::load();
    for (prompt, russian, choices) in [
        ("Build Vengeance with 318 augments", false, vec!["1.4s", "1.3s", "1.3s + Zeal"]),
        ("Собери венгу с 318 аугами", true, vec!["1,4 с", "1,3 с", "1,3 с + Zeal"]),
    ] {
        let draft = BuildDraft::start(prompt, &catalog, russian).unwrap();
        let question = draft.next_question(&catalog).unwrap();
        assert_eq!(question.options, choices);
        let answered = draft.answer(choices[2], &catalog).unwrap();
        assert_eq!(answered.request.gcd, Some(GcdTarget::Fast));
        assert_eq!(answered.request.guild, Some(GuildBonus::Alacrity));
        assert_eq!(answered.next_question(&catalog).unwrap().field, BuildField::Stim);
        let plain = draft.answer(choices[1], &catalog).unwrap();
        assert_eq!(plain.request.gcd, Some(GcdTarget::Fast));
        assert_eq!(plain.request.guild, None);
        assert_eq!(plain.next_question(&catalog).unwrap().field, BuildField::Guild);
    }
}

#[test]
fn explicit_guild_has_only_two_gcd_choices_and_short_replies_keep_it() {
    let catalog = Catalog::load();
    for (prompt, guild) in [
        ("Build Arsenal, 318 augments, Fortune", GuildBonus::Fortune),
        ("Build Carnage, 318 augments, Zeal", GuildBonus::Alacrity),
        ("Build Innovative Ordnance, 318 augments, no guild bonus", GuildBonus::None),
    ] {
        let draft = BuildDraft::start(prompt, &catalog, false).unwrap();
        assert_eq!(draft.next_question(&catalog).unwrap().options, vec!["1.4s", "1.3s"]);
        for answer in ["1.3s", "1,3с", "1,3 с", "GCD 1.3"] {
            let selected = draft.answer(answer, &catalog).unwrap();
            assert_eq!(selected.request.gcd, Some(GcdTarget::Fast), "{answer}");
            assert_eq!(selected.request.guild, Some(guild));
            assert_eq!(selected.next_question(&catalog).unwrap().field, BuildField::Stim);
        }
    }
}

#[test]
fn contextual_gcd_guild_reply_consumes_the_whole_answer() {
    let catalog = Catalog::load();
    let draft = BuildDraft::start("Собери венгу с 318 аугами", &catalog, true).unwrap();
    let selected = draft.answer("1,3 с гильдбафом", &catalog).unwrap();
    assert_eq!(selected.request.gcd, Some(GcdTarget::Fast));
    assert_eq!(selected.request.guild, Some(GuildBonus::Alacrity));
    assert!(selected.unresolved.is_empty());
    let ambiguous = draft.answer("1,3 с или 1,4 с", &catalog);
    assert!(ambiguous.is_err() || !ambiguous.unwrap().unresolved.is_empty());
}

#[test]
fn explicit_seconds_in_full_orders_skip_the_gcd_question_and_tank_switch_clears_the_goal() {
    let catalog = Catalog::load();
    for (prompt, guild) in [
        ("Build Arsenal for 1.3s with 318 augments, Fortune", GuildBonus::Fortune),
        ("Собери венгу на 1,3 с гильдбафом с 318 аугами", GuildBonus::Alacrity),
        ("Build Carnage for 1.3 seconds, 318 augments, no guild bonus", GuildBonus::None),
    ] {
        let draft = BuildDraft::start(prompt, &catalog, true).unwrap();
        assert_eq!(draft.request.gcd, Some(GcdTarget::Fast), "{draft:?}");
        assert_eq!(draft.request.guild, Some(guild));
        assert_eq!(draft.next_question(&catalog).unwrap().field, BuildField::Stim, "{draft:?}");
    }
    let draft = BuildDraft::start("Build Lightning for 1.3s with five stacks, 318 augments, no guild bonus, yellow stim, no reserve, balance, standard helmet", &catalog, false).unwrap();
    assert!(draft.to_request().is_ok(), "{draft:?}");
    assert_eq!(draft.answer("rebuild Darkness", &catalog).unwrap().request.gcd, None);
    assert_eq!(draft.answer("rebuild Darkness GCD 1.4", &catalog).unwrap().request.gcd, Some(GcdTarget::Standard));
}

#[test]
fn lightning_choices_are_explicit_serialized_and_removed_after_discipline_change() {
    let catalog = Catalog::load();
    for (prompt, russian) in [
        ("Build Lightning, 318 augments, GCD 1.3, Fortune, yellow stim, no reserve, balance, standard helmet", false),
        ("Собери телекинез, 318 ауги, ГКД 1,4, Fortune, жёлтый стим, без запаса, баланс, обычный шлем", true),
    ] {
        let draft = BuildDraft::start(prompt, &catalog, russian).unwrap();
        let question = draft.next_question(&catalog).unwrap();
        assert_eq!(question.field, BuildField::LightningAlacrity);
        assert_eq!(question.options.len(), 3);
        assert!(question.text.contains(if russian { "1,2" } else { "1.1" }));
        for (option, mode) in question.options.iter().zip([
            LightningAlacrity::Unbuffed, LightningAlacrity::FullStacks, LightningAlacrity::PolarityShift,
        ]) {
            let answered = draft.answer(option, &catalog).unwrap();
            let request = answered.to_request().unwrap();
            assert_eq!(request.lightning_alacrity, Some(mode), "{option}");
            let restored: BuildDraft = serde_json::from_str(&serde_json::to_string(&answered).unwrap()).unwrap();
            assert_eq!(restored, answered);
            assert_eq!(restored.answer("rebuild with 300 augments", &catalog).unwrap().request.lightning_alacrity, Some(mode));
            let changed = restored.answer("rebuild Watchman", &catalog).unwrap();
            assert_eq!(changed.request.lightning_alacrity, None);
        }
    }
}

#[test]
fn lightning_effects_in_explicit_orders_skip_the_question_and_other_specs_reject_them() {
    let catalog = Catalog::load();
    for effects in ["Polarity Shift", "Mental Alacrity", "PS", "5 stacks with Polarity Shift", "5 стаков + Polarity Shift/Mental Alacrity"] {
        let prompt = format!("Build Lightning, 318 augments, GCD 1.3, no guild bonus, yellow stim, no reserve, balance, standard helmet, {effects}");
        let draft = BuildDraft::start(&prompt, &catalog, false).unwrap();
        assert_eq!(draft.request.lightning_alacrity, Some(LightningAlacrity::PolarityShift), "{effects}: {draft:?}");
        assert!(draft.to_request().is_ok(), "{effects}: {draft:?}");
    }
    let draft = BuildDraft::start("Build Innovative Ordnance, 318 augments, GCD 1.3", &catalog, false).unwrap();
    assert_eq!(draft.next_question(&catalog).unwrap().field, BuildField::Guild);
    assert!(draft.answer("5 stacks with Polarity Shift", &catalog).is_err());
}

#[test]
fn contradictory_russian_gcd_and_lightning_choices_request_clarification_in_russian() {
    let catalog = Catalog::load();
    for (prompt, answer) in [
        ("Собери венгу с 318 аугами", "1,3 с или 1,4 с"),
        ("Собери Lightning с 318 аугами, ГКД 1,3", "без боевых бафов с Polarity Shift"),
    ] {
        let draft = BuildDraft::start(prompt, &catalog, true).unwrap();
        let error = draft.answer(answer, &catalog).unwrap_err();
        assert!(error.contains("Уточни ГКД и бафы"), "{error}");
        assert!(!error.contains("Clarify"), "{error}");
    }
}

#[test]
fn damage_build_asks_about_entity_masks_and_keeps_the_answer_on_rebuild() {
    let catalog = Catalog::load();
    for (prompt, ru) in [
        ("Build Watchman, GCD 1.4, no augments, Fortune, red stim, no reserve, balance", false),
        ("Собери венгу, ГКД 1,4, без аугов, Fortune, красный стим, без запаса, баланс", true),
    ] {
        let draft = BuildDraft::start(prompt, &catalog, ru).unwrap();
        let question = draft.next_question(&catalog).expect("missing Entity choice");
        assert!(question.text.contains("Dreadful Entity") && question.text.contains("Hateful Entity"));
        assert_eq!(question.options.len(), 2);
        for (i, option) in question.options.iter().enumerate() {
            let answered = draft.answer(option, &catalog).unwrap();
            let request = answered.to_request().unwrap();
            assert_eq!(request.entity_helmet, Some(i == 1), "{option}");
            let restored: BuildDraft = serde_json::from_str(&serde_json::to_string(&answered).unwrap()).unwrap();
            let rebuilt = restored.answer("rebuild with 318 augments", &catalog).unwrap().to_request().unwrap();
            assert_eq!(rebuilt.entity_helmet, request.entity_helmet);
            let switched = restored.answer("пересобери без учета обоих боссов Dreadful Entity/Hateful Entity", &catalog).unwrap();
            assert_eq!(switched.to_request().unwrap().entity_helmet, Some(false));
        }
    }
}

#[test]
fn build_choices_catalog_tiers_are_supplied_not_hardcoded() {
    let catalog = Catalog::load();
    let tiers = crate::alfe::ratings::augment_tiers(&catalog);
    assert_eq!(
        tiers,
        vec![(276, 73), (286, 74), (296, 83), (300, 77), (302, 86), (310, 86), (318, 86)]
    );
    let mut synthetic = catalog.clone();
    synthetic
        .items
        .retain(|i| i.category == "augment" && i.rating == 302);
    for item in &mut synthetic.items {
        item.rating = 306;
    }
    assert_eq!(
        crate::alfe::ratings::augment_tiers(&synthetic),
        vec![(306, 86)]
    );
    let draft = BuildDraft::start("Build Watchman with 86 augments", &synthetic, false).unwrap();
    assert_eq!(draft.augments, Some(Augments::Rating(306)));
}

#[test]
fn build_choices_ambiguous_series_and_multifield_slang_preserve_zeal() {
    let catalog = Catalog::load();
    let draft = BuildDraft::start(
        "Собери анни под бафф на алакрити с 86-ми аугами, ГКД 1,4",
        &catalog,
        true,
    )
    .unwrap();
    assert_eq!(draft.request.guild, Some(GuildBonus::Alacrity));
    let question = draft.next_question(&catalog).unwrap();
    assert_eq!(question.field, BuildField::Augments);
    assert_eq!(question.options, vec!["302 (86)", "310 (86)", "318 (86)"]);
    let draft = draft
        .answer("пополам 300 и 318, без стима", &catalog)
        .unwrap();
    assert_eq!(draft.augments, Some(Augments::Split([300, 318])));
    assert_eq!(draft.request.stim, Some(Stim::None));
    assert_eq!(draft.request.guild, Some(GuildBonus::Alacrity));
    assert_eq!(
        draft.next_question(&catalog).unwrap().field,
        BuildField::Reserve
    );
}

#[test]
fn build_choices_complete_prompt_and_serialization() {
    let catalog = Catalog::load();
    let draft = BuildDraft::start(
        "Собери Watchman, ГКД 1,4, 318 ауги, Fortune, красный стим, запас 150–200, баланс, для Hateful Entity",
        &catalog,
        true,
    )
    .unwrap();
    assert!(draft.next_question(&catalog).is_none(), "{draft:?}");
    let request = draft.to_request().unwrap();
    assert_eq!(request.augments, Augments::Rating(318));
    assert_eq!(request.stim, Some(Stim::Versatile));
    assert_eq!(
        request.alacrity_reserve,
        Some(AlacrityReserve::Range150To200)
    );
    assert_eq!(request.dps_priority, Some(DpsPriority::Balanced));
    assert_eq!(request.rating, None);
    assert_eq!(request.gcd, Some(GcdTarget::Standard));
    assert_eq!(swtor_core::alfe::build_defaults().target_rating, 380);
    assert_eq!(
        request.gcd_target(&swtor_core::alfe::resolve_discipline("Watchman").unwrap()),
        Some(GcdTarget::Standard)
    );
    let restored: BuildDraft =
        serde_json::from_str(&serde_json::to_string(&draft).unwrap()).unwrap();
    assert_eq!(restored, draft);
}

#[test]
fn build_choices_discipline_and_role_specific_sequence() {
    let catalog = Catalog::load();
    let draft = BuildDraft::start("Собери джагу", &catalog, true).unwrap();
    assert_eq!(
        draft.next_question(&catalog).unwrap().field,
        BuildField::Discipline
    );
    let draft = draft.answer("венга", &catalog).unwrap();
    let question = draft.next_question(&catalog).unwrap();
    assert_eq!(question.field, BuildField::Augments);
    assert!(question.options.contains(&"Без аугов".into()));
    for (prompt, stim_option) in [
        ("Собери сорка медика", "Красный стим"),
        ("build an operative healer", "Red stim"),
        ("build a Shield Tech tank", "Blue stim"),
    ] {
        let draft = BuildDraft::start(prompt, &catalog, prompt.starts_with('С')).unwrap();
        let draft = draft
            .answer("no augments, no guild bonus", &catalog)
            .unwrap();
        let question = draft.next_question(&catalog).unwrap();
        assert_eq!(question.field, BuildField::Stim, "{draft:?}");
        let (none, automatic) = if draft.russian {
            ("Без стима", "Подбери сам")
        } else {
            ("No stim", "Choose for me")
        };
        assert_eq!(question.options, [stim_option, none, automatic]);
        let draft = draft.answer("no stim", &catalog).unwrap();
        assert!(draft.next_question(&catalog).is_none(), "{draft:?}");
        assert!(draft.to_request().is_ok());
    }
}

#[test]
fn automatic_stim_is_explicit_and_can_be_replaced_by_a_fixed_choice() {
    let catalog = Catalog::load();
    let pending = BuildDraft::start(
        "Build Watchman, GCD 1.4, 318 augments, Fortune, no reserve, balance, standard helmet",
        &catalog,
        false,
    )
    .unwrap();
    assert_eq!(
        pending.next_question(&catalog).unwrap().field,
        BuildField::Stim
    );
    let mut previous_version = serde_json::to_value(&pending).unwrap();
    previous_version.as_object_mut().unwrap().remove("automatic_stim");
    let restored: BuildDraft = serde_json::from_value(previous_version).unwrap();
    assert_eq!(restored, pending);
    for choice in ["Choose for me", "подбери стим сам"] {
        let automatic = pending.answer(choice, &catalog).unwrap();
        assert_eq!(automatic.to_request().unwrap().stim, None);
        let fixed = automatic.answer("no stim", &catalog).unwrap();
        assert_eq!(fixed.to_request().unwrap().stim, Some(Stim::None));
        let automatic = fixed.answer("rebuild with auto stim", &catalog).unwrap();
        assert_eq!(automatic.to_request().unwrap().stim, None);
    }
    assert!(pending.answer("auto stim and yellow stim", &catalog).is_err());
    let unspecified = BuildDraft::start("Build Watchman", &catalog, false)
        .unwrap()
        .answer("Choose for me", &catalog)
        .unwrap();
    let draft = unspecified
        .answer("GCD 1.4, 318 augments, Fortune, no reserve, balance", &catalog)
        .unwrap();
    assert_eq!(
        draft.next_question(&catalog).unwrap().field,
        BuildField::Stim
    );
}

#[test]
fn build_choices_preview_revisions_and_unknown_constraints_are_retained() {
    let catalog = Catalog::load();
    let draft = BuildDraft::start(
        "Build Arsenal with item rating 344, GCD 1.3, Zeal, preview only, keep my helmet",
        &catalog,
        false,
    )
    .unwrap();
    assert_eq!(draft.mode, BuildMode::Preview);
    let draft = draft
        .answer("318 augments, no stim, no reserve, balance", &catalog)
        .unwrap();
    assert_eq!(draft.request.rating, Some(344));
    assert_eq!(draft.request.gcd, Some(GcdTarget::Fast));
    assert!(!draft.unresolved.is_empty());
    assert!(draft.to_request().is_err());
    assert!(draft.source_text.contains("keep my helmet"));
}

#[test]
fn unknown_equipment_condition_is_resolved_before_comparing_builds() {
    let catalog = Catalog::load();
    let draft = BuildDraft::start(
        "Build Watchman with GCD 1.4, 318 augments, Fortune, red stim, standard helmet, keep my helmet",
        &catalog,
        false,
    )
    .unwrap();
    let draft = draft.answer("no reserve", &catalog).unwrap();
    assert_eq!(
        draft.next_question(&catalog).unwrap().field,
        BuildField::Constraints
    );
    let corrected = draft.answer("drop that condition", &catalog).unwrap();
    assert_eq!(
        corrected.next_question(&catalog).unwrap().field,
        BuildField::Priority
    );
    assert!(corrected
        .answer("balance", &catalog)
        .unwrap()
        .to_request()
        .is_ok());
}

#[test]
fn build_choices_every_offered_label_round_trips_in_order() {
    let catalog = Catalog::load();
    for (prompt, russian) in [("Собери Watchman", true), ("Build Watchman", false)] {
        let mut draft = BuildDraft::start(prompt, &catalog, russian).unwrap();
        for field in [
            BuildField::Augments,
            BuildField::Gcd,
            BuildField::Guild,
            BuildField::Stim,
            BuildField::Reserve,
            BuildField::EntityHelmet,
            BuildField::Priority,
        ] {
            let question = draft.next_question(&catalog).unwrap();
            assert_eq!(question.field, field, "{draft:?}");
            for option in &question.options {
                let result = draft.answer(option, &catalog).unwrap();
                assert!(result.unresolved.is_empty(), "{option}: {result:?}");
                assert_eq!(result.russian, russian);
                assert_ne!(result.next_question(&catalog).map(|q| q.field), Some(field));
            }
            draft = draft.answer(&question.options[0], &catalog).unwrap();
        }
        assert!(draft.to_request().is_ok(), "{draft:?}");
    }
}

#[test]
fn build_choices_series_qualifiers_numeric_binding_and_conflicts() {
    let catalog = Catalog::load();
    let draft = BuildDraft::start(
        "Build Watchman with GCD 1.4, 86 augments (318), item rating 344, Zeal",
        &catalog,
        false,
    )
    .unwrap();
    assert_eq!(draft.augments, Some(Augments::Rating(318)));
    assert_eq!(draft.request.rating, Some(344));
    assert_eq!(
        draft.next_question(&catalog).unwrap().field,
        BuildField::Stim
    );
    let pending = BuildDraft::start("Собери анни с 86 аугами и Zeal", &catalog, true).unwrap();
    let selected = pending.answer("310", &catalog).unwrap();
    assert_eq!(selected.augments, Some(Augments::Rating(310)));
    assert!(selected.russian);
    for reply in [
        "no stim and red stim",
        "300 augments and no augments",
        "318 augments, item rating 344 and 340 rating",
    ] {
        assert!(pending.answer(reply, &catalog).is_err(), "{reply}");
    }
    assert_eq!(pending.augments, None);
}

#[test]
fn build_choices_revision_retains_request_constraints_and_changes_role_safely() {
    let catalog = Catalog::load();
    let complete = BuildDraft::start(
        "Build Watchman GCD 1.4, 318 augments, Zeal, yellow stim, no reserve, balance, for Dreadful Entity",
        &catalog,
        false,
    )
    .unwrap();
    let mut request = complete.to_request().unwrap();
    request.rating = Some(344);
    request.accuracy_goal = Some(swtor_core::alfe::AccuracyGoal::Rating(3000));
    let seeded = BuildDraft::from_request(request.clone(), BuildMode::Apply, true);
    let revised = seeded.answer("Rebuild with red stim", &catalog).unwrap();
    assert_eq!(
        revised.to_request().unwrap().accuracy_goal,
        request.accuracy_goal
    );
    assert_eq!(revised.to_request().unwrap().rating, Some(344));
    let healer = seeded.answer("Corruption", &catalog).unwrap();
    assert_eq!(healer.request.stim, None);
    assert_eq!(healer.request.dps_priority, None);
    assert_eq!(healer.request.alacrity_reserve, None);
    assert_eq!(
        healer.next_question(&catalog).unwrap().field,
        BuildField::Stim
    );
    assert!(healer.answer("yellow stim", &catalog).is_err());
}

#[test]
fn build_choices_absent_tier_and_gcd_keep_role_defaults() {
    let catalog = Catalog::load();
    let draft = BuildDraft::start(
        "Build Shield Tech no augments, no guild bonus, no stim",
        &catalog,
        false,
    )
    .unwrap();
    let request = draft.to_request().unwrap();
    assert_eq!(request.rating, None);
    assert_eq!(request.gcd, None);
    let profile = swtor_core::alfe::resolve_discipline(&request.discipline).unwrap();
    assert_eq!(request.gcd_target(&profile), None);
    let explicit = draft
        .answer("item rating 380 and GCD 1.4", &catalog)
        .unwrap();
    assert_eq!(explicit.request.rating, Some(380));
    assert_eq!(explicit.request.gcd, Some(GcdTarget::Standard));
}

#[test]
fn build_choices_incomplete_and_unknown_requirements_allow_explicit_correction() {
    let catalog = Catalog::load();
    let draft = BuildDraft::start(
        "Build Watchman with GCD 1.4, augment rating, Zeal, red stim, no reserve, balance, standard helmet",
        &catalog,
        false,
    )
    .unwrap();
    assert!(!draft.request.discipline.is_empty());
    assert_eq!(draft.request.guild, Some(GuildBonus::Alacrity));
    assert_eq!(draft.request.stim, Some(Stim::Versatile));
    assert!(!draft.unresolved.is_empty());
    let corrected = draft
        .answer("replace that condition with 318 augments", &catalog)
        .unwrap();
    assert!(corrected.to_request().is_ok(), "{corrected:?}");
    let restricted = corrected.answer("keep my helmet", &catalog).unwrap();
    assert!(restricted.to_request().is_err());
    let revised = restricted.answer("drop that condition", &catalog).unwrap();
    assert_eq!(
        revised.to_request().unwrap(),
        corrected.to_request().unwrap()
    );
    assert!(restricted.to_request().is_err());
}

#[test]
fn build_choices_ambiguous_discipline_keeps_preselected_damage_fields() {
    let catalog = Catalog::load();
    let draft = BuildDraft::start(
        "Собери джагу, ГКД 1,4, 318 ауги, Fortune, красный стим, запас 150–200, баланс, под рейдовую маску",
        &catalog,
        true,
    )
    .unwrap();
    assert_eq!(
        draft.next_question(&catalog).unwrap().field,
        BuildField::Discipline
    );
    let selected = draft.answer("венга", &catalog).unwrap();
    let request = selected.to_request().unwrap();
    assert_eq!(
        request.alacrity_reserve,
        Some(AlacrityReserve::Range150To200)
    );
    assert_eq!(request.dps_priority, Some(DpsPriority::Balanced));
}

#[test]
fn build_choices_explicit_preview_can_omit_build_verb() {
    let catalog = Catalog::load();
    for text in [
        "Только посмотреть Watchman, ГКД 1,4, 318 ауги, Fortune, красный стим, без запаса, баланс, обычный шлем",
        "Only preview Watchman, GCD 1.4, 318 augments, Fortune, red stim, no reserve, balance, standard helmet",
    ] {
        let draft = BuildDraft::start(text, &catalog, text.starts_with('Т')).unwrap();
        assert_eq!(draft.mode, BuildMode::Preview);
        assert!(draft.to_request().is_ok(), "{draft:?}");
    }
    for text in [
        "только посмотреть характеристики",
        "only preview stats",
        "Только посмотреть характеристики Watchman",
        "Only preview stats for Watchman",
        "Only preview the GCD threshold for Watchman",
        "Только посмотреть шлем Watchman",
        "What happens with Watchman?",
        "Buy a Versatile Augment 86",
    ] {
        assert!(BuildDraft::start(text, &catalog, false).is_none(), "{text}");
    }
}

#[test]
fn build_choices_explicit_lowest_and_ambiguous_mixed_series() {
    let catalog = Catalog::load();
    for text in [
        "собери Fury с самыми простыми аугами",
        "Build Fury with basic augments",
        "Build Fury with lowest augments",
    ] {
        let draft = BuildDraft::start(text, &catalog, false).unwrap();
        assert_eq!(draft.augments, Some(Augments::Lowest), "{draft:?}");
        assert!(draft.unresolved.is_empty(), "{draft:?}");
        assert_eq!(
            draft.next_question(&catalog).unwrap().field,
            BuildField::Gcd
        );
    }
    let draft = BuildDraft::start(
        "Build Fury with augments 77 and 86 in equal halves, Zeal",
        &catalog,
        false,
    )
    .unwrap();
    assert_eq!(draft.augments, None);
    assert!(!draft.unresolved.is_empty());
    assert_eq!(draft.request.guild, Some(GuildBonus::Alacrity));
}

#[test]
fn named_shell_and_rating_targets_survive_later_choices() {
    use swtor_core::alfe::AccuracyGoal;
    let catalog = Catalog::load();
    let mask = catalog
        .items
        .iter()
        .position(|item| item.name == "Crest of the Dread Master")
        .unwrap();
    for (prompt, accuracy) in [
        (
            "Build Watchman with Crest of the Dread Master, accuracy 110%, alacrity rating 2300",
            AccuracyGoal::Percent(110.0),
        ),
        (
            "Собери Watchman с Crest of the Dread Master, точность 2916, алакрити 2300",
            AccuracyGoal::Rating(2916),
        ),
    ] {
        let draft = BuildDraft::start(prompt, &catalog, true).unwrap();
        let draft = draft
            .answer(
                "ГКД 1,4, 318 ауги, Fortune, красный стим, запас 150–200, баланс, под рейдовую маску",
                &catalog,
            )
            .unwrap();
        let request = draft
            .to_request()
            .unwrap_or_else(|_| panic!("unresolved {:?}", draft.unresolved));
        assert_eq!(request.accuracy_goal, Some(accuracy));
        assert_eq!(request.alacrity_goal, Some(2300));
        assert_eq!(request.modular.get(&0), Some(&mask));
    }
}

#[test]
fn stats_and_shells_keep_distinct_units_and_respect_exclusions() {
    let catalog = Catalog::load();
    let draft =
        BuildDraft::start("Build Shield Tech with shield rating 4100", &catalog, false).unwrap();
    assert_eq!(draft.request.shield_goal, Some(4100));
    let draft = BuildDraft::start(
        "Build Watchman without Crest of the Dread Master, accuracy to 110%, reserve +150–200",
        &catalog,
        false,
    )
    .unwrap();
    assert!(draft.request.modular.is_empty());
    assert!(draft.request.accuracy_goal.is_none());
    assert!(draft.request.alacrity_goal.is_none());
    let ambiguous = BuildDraft::start("Build Watchman with alacrity 8%", &catalog, false).unwrap();
    assert!(ambiguous.request.alacrity_goal.is_none());
    assert!(!ambiguous.unresolved.is_empty());
}

#[test]
fn recommending_a_build_starts_preview_and_preserves_choices() {
    let catalog = Catalog::load();
    for prompt in [
        "Recommend a Vengeance build with Zeal",
        "Посоветуй билд на джагу в венге с Zeal",
    ] {
        let draft = BuildDraft::start(prompt, &catalog, false).unwrap();
        assert_eq!(draft.mode, BuildMode::Preview);
        assert_eq!(draft.request.guild, Some(GuildBonus::Alacrity));
        assert_eq!(draft.request.discipline, "Vengeance/Vigilance");
        assert!(draft.unresolved.is_empty(), "{:?}", draft.unresolved);
        assert_eq!(
            draft.next_question(&catalog).unwrap().field,
            BuildField::Augments
        );
    }
    assert!(BuildDraft::start("Посоветуй стим для Watchman", &catalog, true).is_none());
}

#[test]
fn balance_discipline_and_balanced_priority_can_be_requested_together() {
    let catalog = Catalog::load();
    for (prompt, russian) in [
        ("Build Balance", false),
        ("Собери билд на сейджа в балансе", true),
        (
            "Build Sage Balance, 318 augments, Fortune, red stim, no reserve, balance, standard helmet",
            false,
        ),
    ] {
        let draft = BuildDraft::start(prompt, &catalog, russian).unwrap();
        assert_eq!(draft.request.discipline, "Madness/Balance", "{prompt}");
        assert_eq!(
            draft.request.dps_priority,
            if prompt.contains("318") {
                Some(DpsPriority::Balanced)
            } else {
                None
            }
        );
    }
}
