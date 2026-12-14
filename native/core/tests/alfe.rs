use swtor_core::{alfe::*, Catalog, Character};

#[test]
fn pve_builds_ignore_expertise_augments_at_shared_and_exclusive_ratings() {
    let mut catalog = Catalog::load();
    let mut pvp = catalog.items.iter().find(|i| i.name == "Advanced Critical Augment 74").unwrap().clone();
    pvp.stats = swtor_core::RawStats { mastery: 9999, power: 9999, expertise: 200, ..Default::default() };
    pvp.rating = 1;
    pvp.name = "PvP test augment".into();
    catalog.items.push(pvp.clone());
    pvp.rating = 286;
    catalog.items.push(pvp);
    for discipline in ["Vengeance", "Corruption", "Darkness"] {
        let mut order = BuildRequest::for_discipline(discipline);
        order.slots = Some(vec![2]);
        for policy in [Augments::Lowest, Augments::Rating(286)] {
            order.augments = policy;
            let built = assemble(&catalog, &order).unwrap();
            let parent = built.equipment[2].unwrap();
            let installed = built.modifications[&parent.id][0].unwrap();
            assert_ne!(catalog.items[installed.item].name, "PvP test augment", "{discipline} {policy:?}");
        }
        order.augments = Augments::Rating(1);
        assert!(assemble(&catalog, &order).is_err());
    }
}

#[test]
fn explicit_no_stim() {
    let catalog = Catalog::load();
    let legacy: BuildRequest = serde_json::from_str(r#"{"discipline":"Vengeance"}"#).unwrap();
    assert_eq!(legacy.stim, None);
    let explicit: BuildRequest =
        serde_json::from_str(r#"{"discipline":"Vengeance","stim":"none"}"#).unwrap();
    assert_eq!(explicit.stim, Some(Stim::None));
    assert_eq!(serde_json::to_value(&explicit).unwrap()["stim"], "none");
    for (role, discipline) in [
        (Role::Damage, "Vengeance"),
        (Role::Healer, "Corruption"),
        (Role::Tank, "Darkness"),
    ] {
        for enabled in [Stim::Proficient, Stim::Versatile, Stim::Fortitude] {
            let mut character = Character::default();
            set_stim(&mut character, enabled);
            let selected = choose_stim(
                role,
                &character,
                &catalog,
                AccuracyGoal::Rating(2862),
                Some(Stim::None),
            )
            .unwrap();
            assert_eq!(selected, Stim::None);
            set_stim(&mut character, selected);
            assert!(!character.buffs.stim_accuracy);
            assert!(!character.buffs.stim_mastery);
            assert!(!character.buffs.stim_endurance);
            let stats = character.stats(&catalog);
            assert_eq!(stats.buffed_accuracy, stats.raw.accuracy);
        }
        let mut request = BuildRequest::for_discipline(discipline);
        request.stim = Some(Stim::None);
        let assembled = assemble(&catalog, &request).unwrap();
        assert_eq!(assembled.equipment.iter().flatten().count(), 14);
        assert!(!assembled.buffs.stim_accuracy);
        assert!(!assembled.buffs.stim_mastery);
        assert!(!assembled.buffs.stim_endurance);
        let stats = assembled.stats(&catalog);
        assert_eq!(stats.buffed_accuracy, stats.raw.accuracy);
        let automatic = assemble(&catalog, &BuildRequest::for_discipline(discipline)).unwrap();
        assert!(automatic.buffs.stim_accuracy
            || automatic.buffs.stim_mastery
            || automatic.buffs.stim_endurance);
    }
}

#[test]
fn role_stims_and_mirrors() {
    let catalog = Catalog::load();
    assert_eq!(profiles().len(), 24);
    let mut c = Character::default();
    for (name, alacrity, accuracy) in [
        ("Arsenal/Gunnery", true, false),
        ("Carnage/Combat", true, false),
        ("Darkness/Kinetic Combat", false, true),
        ("Immortal/Defense", false, true),
        ("Shield Tech/Shield Specialist", false, true),
        ("Vengeance/Vigilance", false, false),
    ] {
        for side in name.split('/') {
            let p = resolve_discipline(side).unwrap();
            apply_profile(&mut c, &catalog, &p, None, None, None).unwrap();
            assert_eq!(c.buffs.discipline_alacrity, alacrity, "{side}");
            assert_eq!(c.buffs.discipline_accuracy, accuracy, "{side}");
            assert!(c.buffs.guild_critical);
        }
    }
    apply_profile(
        &mut c,
        &catalog,
        &resolve_discipline("Darkness").unwrap(),
        None,
        None,
        None,
    )
    .unwrap();
    assert!(c.buffs.stim_endurance);
    assert_eq!(c.stats(&catalog).buffed_defense, 109);
    apply_profile(
        &mut c,
        &catalog,
        &resolve_discipline("Corruption").unwrap(),
        None,
        None,
        None,
    )
    .unwrap();
    assert!(c.buffs.stim_mastery && !c.buffs.stim_endurance && !c.buffs.discipline_accuracy);
    assert_eq!(c.stats(&catalog).buffed_power, 109);
    let boosted = c.stats(&catalog);
    let mut baseline = c.clone();
    baseline.buffs.stim_mastery = false;
    assert!(boosted.critical_chance_percent > baseline.stats(&catalog).critical_chance_percent);
    baseline.buffs.guild_critical = false;
    assert!(
        (c.stats(&catalog).critical_chance_percent - 5.0 - {
            let mut no_guild = c.clone();
            no_guild.buffs.guild_critical = false;
            no_guild.stats(&catalog).critical_chance_percent
        })
        .abs()
            < 1e-10
    );
    let before = c.clone();
    apply_profile(
        &mut c,
        &catalog,
        &resolve_discipline("Seer").unwrap(),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(before, c);
}

#[test]
fn accuracy_stim_uses_requested_units_and_role() {
    let catalog = Catalog::load();
    let mut c = Character::default();
    c.base.accuracy = 2460;
    assert_eq!(
        choose_stim(Role::Damage, &c, &catalog, AccuracyGoal::Rating(2694), None).unwrap(),
        Stim::Proficient
    );
    c.base.accuracy = 2693;
    for goal in [AccuracyGoal::Rating(2694), AccuracyGoal::Percent(110.0)] {
        assert_eq!(
            choose_stim(Role::Damage, &c, &catalog, goal, None).unwrap(),
            Stim::Proficient,
            "The closer red stim would leave the player below the minimum"
        );
    }
    c.base.accuracy = 2700;
    assert_eq!(
        choose_stim(Role::Damage, &c, &catalog, AccuracyGoal::Rating(2694), None).unwrap(),
        Stim::Versatile
    );
    assert_eq!(
        choose_stim(
            Role::Damage,
            &c,
            &catalog,
            AccuracyGoal::Rating(2694),
            Some(Stim::Proficient)
        )
        .unwrap(),
        Stim::Proficient
    );
    assert!(choose_stim(
        Role::Healer,
        &c,
        &catalog,
        AccuracyGoal::Rating(0),
        Some(Stim::Proficient)
    )
    .is_err());
    c.buffs.stim_accuracy = true;
    let goal = c.stats(&catalog).accuracy_white_percent;
    assert_eq!(
        choose_stim(
            Role::Damage,
            &c,
            &catalog,
            AccuracyGoal::Percent(goal),
            None
        )
        .unwrap(),
        Stim::Proficient
    );
}

#[test]
fn aliases_resolve_without_guessing_ambiguous_classes() {
    for alias in [
        "венженс джаггер",
        "Ситх джаггернаут в венженсе",
        "Vengeance Jugg",
        "Vigilance Guardian",
    ] {
        assert_eq!(
            resolve_discipline(alias).unwrap().name,
            "Vengeance/Vigilance"
        );
    }
    assert_eq!(resolve_discipline("шилдтех").unwrap().role, Role::Tank);
    assert!(resolve_discipline("джаггер").is_err());
    assert_eq!(search_disciplines("джаггер").len(), 3);
    assert!(resolve_discipline("unknown nonsense").is_err());
}

#[test]
fn russian_class_case_forms_limit_the_search_to_the_players_class() {
    for (word, class) in [
        ("снайпера", "Sniper/Gunslinger"),
        ("джаггерната", "Juggernaut/Guardian"),
        ("мародера", "Marauder/Sentinel"),
        ("наёмника", "Mercenary/Commando"),
    ] {
        let matches = search_disciplines(&format!("собери билд на {word}"));
        assert_eq!(matches.len(), 3, "{word}");
        assert!(matches.iter().all(|p| p.bound_to_class == class));
    }
    assert!(resolve_discipline("снайпера венженс").is_err());
}

#[test]
fn mercenary_phonetic_aliases_resolve_arsenal_and_are_recognized() {
    let arsenal = resolve_discipline("собери билд на мерсенари в дисциплине Arsenal")
        .expect("Mercenary Arsenal request");
    assert_eq!(arsenal.name, "Arsenal/Gunnery");
    for word in [
        "мерсенари",
        "мерсенарий",
        "мерсенери",
        "Arsenal",
        "Gunnery",
        "арсенал",
        "арсенале",
    ] {
        assert!(arsenal.recognizes_word(word), "{word}");
    }

    let arsenal =
        resolve_discipline("собери билд на мерсенари в арсенале").expect("Mercenary in Arsenal");
    assert_eq!(arsenal.name, "Arsenal/Gunnery");
    assert!(arsenal.recognizes_word("мерсенари"));

    let mercenary_options = search_disciplines("мерсенари");
    assert_eq!(mercenary_options.len(), 3);
    assert!(mercenary_options
        .iter()
        .all(|p| p.bound_to_class == "Mercenary/Commando"));
    assert!(resolve_discipline("мерсенари sniper").is_err());
}

#[test]
fn editable_glossary_covers_all_paired_classes_and_disciplines() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/alfe-glossary.json");
    let glossary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).expect("editable Alfe glossary exists"))
            .expect("editable Alfe glossary is valid JSON");
    let classes = glossary["classes"].as_object().expect("classes object");
    let disciplines = glossary["disciplines"]
        .as_object()
        .expect("disciplines object");
    assert_eq!(classes.len(), 8);
    assert_eq!(disciplines.len(), 24);
    let expected_classes = [
        "Juggernaut/Guardian",
        "Marauder/Sentinel",
        "Sorcerer/Sage",
        "Assassin/Shadow",
        "Sniper/Gunslinger",
        "Operative/Scoundrel",
        "Mercenary/Commando",
        "Powertech/Vanguard",
    ]
    .into_iter()
    .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        classes
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        expected_classes
    );
    let profiles = profiles();
    let expected_disciplines = profiles
        .iter()
        .map(|profile| profile.name.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        disciplines
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        expected_disciplines
    );
    for (pair, sides) in classes {
        let sides = sides.as_object().expect("paired class sides object");
        assert_eq!(sides.len(), 2);
        assert_eq!(
            sides
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            pair.split('/').collect::<std::collections::BTreeSet<_>>()
        );
    }
    for aliases in classes
        .values()
        .flat_map(|sides| sides.as_object().unwrap().values())
        .chain(disciplines.values())
    {
        let aliases = aliases.as_array().expect("aliases array");
        assert!(!aliases.is_empty());
        assert!(aliases
            .iter()
            .all(|alias| alias.as_str().is_some_and(|s| !s.trim().is_empty())));
    }
    for alias in ["мерсенари", "мерсенарий", "мерсенери"] {
        assert!(classes["Mercenary/Commando"]["Mercenary"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == alias));
    }
    assert!(disciplines.contains_key("Arsenal/Gunnery"));
    for profile in profiles {
        let aliases = disciplines[&profile.name].as_array().unwrap();
        assert_eq!(
            aliases
                .iter()
                .map(|value| value.as_str().unwrap())
                .collect::<Vec<_>>(),
            profile
                .aliases
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
        );
    }
    let mut owners = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    for (spec, aliases) in disciplines {
        for alias in aliases.as_array().unwrap() {
            owners
                .entry(alias.as_str().unwrap())
                .or_default()
                .push(spec);
        }
    }
    for (alias, _) in owners.into_iter().filter(|(_, owners)| owners.len() > 1) {
        assert!(resolve_discipline(alias).is_err(), "shared alias: {alias}");
    }
    for (pair, sides) in classes {
        for aliases in sides.as_object().unwrap().values() {
            for alias in aliases.as_array().unwrap() {
                let options = search_disciplines(alias.as_str().unwrap());
                assert!(
                    options.len() >= 3 && options.iter().any(|p| &p.bound_to_class == pair),
                    "{alias}"
                );
            }
        }
    }
    for rule in glossary["contexts"].as_array().unwrap() {
        assert!(!rule["terms"].as_array().unwrap().is_empty());
        match (rule["role"].as_str(), rule["disciplines"].as_array()) {
            (Some(role), None) => assert!(["tank", "heal", "dps"].contains(&role)),
            (None, Some(names)) => assert!(
                !names.is_empty()
                    && names
                        .iter()
                        .all(|n| disciplines.contains_key(n.as_str().unwrap()))
            ),
            _ => panic!("a context must name one role or discipline"),
        }
    }
}

#[test]
fn likely_misspellings_resolve_by_catalog_context_and_ties_stay_ambiguous() {
    for (query, expected) in [
        ("снапйера вирулесн", "Virulence/Dirty Fighting"),
        ("джаггернаута венжнс", "Vengeance/Vigilance"),
        ("Jugernaut Vengence", "Vengeance/Vigilance"),
        ("build Kinetic Comabt", "Darkness/Kinetic Combat"),
        ("build Rage", "Rage/Focus"),
    ] {
        assert_eq!(resolve_discipline(query).expect(query).name, expected);
    }
    let distinct = search_disciplines("венженс или вируленс");
    assert_eq!(distinct.len(), 2);
    assert!(resolve_discipline("снайпера венжнс").is_err());
    assert!(resolve_discipline("build page").is_err()); // one edit from both Sage and Rage
    assert!(resolve_discipline("грфвщк").is_err());
    for query in [
        "собери билд для рейда",
        "собери билд для рейдов",
        "рейдовый билд",
    ] {
        assert!(search_disciplines(query).is_empty(), "{query}");
    }
    assert_eq!(
        search_disciplines("собери билд на джагу для рейдов").len(),
        3
    );
}

#[test]
fn venga_slang_resolves_to_vengeance_in_russian_cases() {
    for query in [
        "венга",
        "для венги",
        "на венгу",
        "в венге",
        "с венгой",
        "с венгою",
    ] {
        assert_eq!(
            resolve_discipline(query).expect(query).name,
            "Vengeance/Vigilance"
        );
    }
    assert!(resolve_discipline("снайпер в венге").is_err());
    assert!(resolve_discipline("венга или рейдж").is_err());
}

#[test]
fn player_slang_uses_case_compounds_and_the_class_to_resolve_descriptions() {
    for (query, expected) in [
        ("дот-мерка", "Innovative Ordnance/Assault Specialist"),
        (
            "дотового спека коммандос",
            "Innovative Ordnance/Assault Specialist",
        ),
        ("танкового шадоу", "Darkness/Kinetic Combat"),
        ("джага танк", "Immortal/Defense"),
        ("гард танк", "Immortal/Defense"),
        ("сорк хил", "Corruption/Seer"),
        ("сейдж хил", "Corruption/Seer"),
        ("сорка в хиловском спеке", "Corruption/Seer"),
        ("джаге в танковом спеке", "Immortal/Defense"),
        ("коррупшен", "Corruption/Seer"),
        ("танк птшки", "Shield Tech/Shield Specialist"),
        ("бурстовый спек вангарда", "Advanced Prototype/Tactics"),
        ("пиротехника для вангарда", "Pyrotech/Plasmatech"),
        ("дрели-медика", "Medicine/Sawbones"),
        ("в комбат-медике", "Bodyguard/Combat Medic"),
        ("сента в комбате", "Carnage/Combat"),
        ("опер на ножах", "Concealment/Scrapper"),
        ("инфильтрация у тени", "Deception/Infiltration"),
        ("задиру для дрели", "Concealment/Scrapper"),
        ("часового в концентрации", "Fury/Concentration"),
        ("ганса в дирти-файтинге", "Virulence/Dirty Fighting"),
        ("джагу в возмездии", "Vengeance/Vigilance"),
        (
            "Mercenary DoT spec",
            "Innovative Ordnance/Assault Specialist",
        ),
        ("tank Shadow", "Darkness/Kinetic Combat"),
    ] {
        assert_eq!(
            resolve_discipline(query).expect(query).name,
            expected,
            "{query}"
        );
    }
    let tanks = search_disciplines("собери билд на танка");
    assert_eq!(tanks.len(), 3);
    assert!(tanks.iter().all(|p| p.role == Role::Tank));
    let healers = search_disciplines("собери билд на хила");
    assert_eq!(healers.len(), 3);
    assert!(healers.iter().all(|p| p.role == Role::Healer));
    assert_eq!(
        resolve_discipline("дот Innovative Ordnance").unwrap().name,
        "Innovative Ordnance/Assault Specialist"
    );
    assert!(search_disciplines("шадоу не танк")
        .iter()
        .all(|p| p.role != Role::Tank));
    assert!(search_disciplines("Sage not a healer")
        .iter()
        .all(|p| p.role != Role::Healer));
    for ambiguous in [
        "дот",
        "бурстовый спек",
        "задира",
        "бой",
        "дот снайпера",
        "танковый мерк",
        "танковый шадоу в серенити",
    ] {
        assert!(resolve_discipline(ambiguous).is_err(), "{ambiguous}");
    }
}

#[test]
fn medic_resolves_the_selected_class_healer_and_preserves_named_disciplines() {
    for (query, class, discipline) in [
        ("сорка медика", "Sorcerer", "Corruption"),
        ("медиком на сейдже", "Sage", "Seer"),
        ("Sorcerer medic", "Sorcerer", "Corruption"),
        ("скаундреля медика", "Scoundrel", "Sawbones"),
        ("мерк медик", "Mercenary", "Bodyguard"),
        ("Commando Combat Medic", "Commando", "Combat Medic"),
    ] {
        let profile = resolve_discipline(query).expect(query);
        assert_eq!(profile.role, Role::Healer, "{query}");
        assert_eq!(
            profile.mentioned_side(query),
            Some((class, discipline)),
            "{query}"
        );
    }
    assert_eq!(
        resolve_discipline("медик").unwrap().name,
        "Medicine/Sawbones"
    );
    assert_eq!(
        resolve_discipline("боевой медик").unwrap().name,
        "Bodyguard/Combat Medic"
    );
    for query in ["сорк боевой медик", "джаггернаут медик", "сорк медицина"]
    {
        assert!(search_disciplines(query).is_empty(), "{query}");
    }
    let remaining = search_disciplines("сорк не медик");
    assert_eq!(remaining.len(), 2);
    assert!(remaining.iter().all(|profile| profile.role != Role::Healer));
}

#[test]
fn class_alternatives_share_a_medic_role_and_require_a_choice() {
    for query in [
        "мерка или опера медика",
        "опера либо мерка медика",
        "для мерка или для опера хилера",
        "a merc or an operative healer",
    ] {
        let names: Vec<_> = search_disciplines(query)
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(
            names,
            ["Medicine/Sawbones", "Bodyguard/Combat Medic"],
            "{query}"
        );
    }
    for query in ["мерка или сина хилера", "сорка или сейджа медика"]
    {
        assert!(resolve_discipline(query).is_err(), "{query}");
    }
}

#[test]
fn excluded_discipline_names_leave_only_compatible_canonical_candidates() {
    for query in [
        "собери билд на джагу, только не рейдж",
        "на гарда не в фокусе",
        "build Guardian, not Focus",
        "build Juggernaut without Rage",
    ] {
        let names: Vec<_> = search_disciplines(query)
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(
            names,
            ["Immortal/Defense", "Vengeance/Vigilance"],
            "{query}"
        );
        assert!(resolve_discipline(query).is_err(), "{query}");
    }
    for query in ["не рейдж", "not Focus", "without Kinetic Combat"] {
        assert!(search_disciplines(query).is_empty(), "{query}");
        assert!(resolve_discipline(query).is_err(), "{query}");
    }
}

#[test]
fn affirmative_discipline_corrections_respect_exclusions_and_classes() {
    for query in [
        "на джагу не рейдж, а венженс",
        "build Guardian, not Focus but Vigilance",
        "build Vengeance, not Rage",
        "на джагу венженс, только не рейдж",
    ] {
        assert_eq!(
            resolve_discipline(query).expect(query).name,
            "Vengeance/Vigilance"
        );
    }
    for query in [
        "на снайпера не рейдж, а венженс",
        "на джагу рейдж, только не рейдж",
        "build Guardian Focus, not Rage",
        "на джагу не не рейдж",
        "build Guardian not not Focus",
        "на джагу не рейдж или венженс",
        "build Guardian not Focus or Vigilance",
        "build Guardian Vigilance or not Focus",
        "на джагу венженс или не рейдж",
    ] {
        assert!(search_disciplines(query).is_empty(), "{query}");
        assert!(resolve_discipline(query).is_err(), "{query}");
    }
}

#[test]
fn excluded_compound_names_do_not_leak_their_shorter_matches() {
    let remaining = search_disciplines("собери билд на джагу, не рейдж и без аугментов");
    assert_eq!(
        remaining
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["Immortal/Defense", "Vengeance/Vigilance"]
    );
    for (query, expected) in [
        (
            "build Shadow, not Kinetic Combat",
            vec!["Deception/Infiltration", "Hatred/Serenity"],
        ),
        (
            "build Commando, not Combat Medic",
            vec!["Arsenal/Gunnery", "Innovative Ordnance/Assault Specialist"],
        ),
    ] {
        let names: Vec<_> = search_disciplines(query)
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, expected, "{query}");
    }
    assert_eq!(
        resolve_discipline("build Kinetic Combat, not Combat Medic")
            .unwrap()
            .name,
        "Darkness/Kinetic Combat"
    );
    assert_eq!(
        resolve_discipline("собери билд на джагу в венженсе без аугментов")
            .unwrap()
            .name,
        "Vengeance/Vigilance"
    );
}

#[test]
fn named_class_selects_the_correct_display_side() {
    for (prompt, class, name) in [
        ("джага танк", "Juggernaut", "Immortal"),
        ("гард танк", "Guardian", "Defense"),
        ("сорк хил", "Sorcerer", "Corruption"),
        ("сейдж хил", "Sage", "Seer"),
        ("собери пиро для вангарда", "Vanguard", "Plasmatech"),
    ] {
        let discipline = resolve_discipline(prompt).unwrap();
        assert_eq!(discipline.mentioned_side(prompt), Some((class, name)));
    }
    let immortal = resolve_discipline("immortal").unwrap();
    assert_eq!(immortal.mentioned_side("иммортал"), None);
    assert_eq!(immortal.mentioned_side("джага и гард"), None);
}

#[test]
fn rejected_class_names_do_not_select_that_class_or_its_side() {
    for query in [
        "танк, но не гард",
        "build a tank, not a Guardian",
        "танк, не на джаге",
    ] {
        let choices = search_disciplines(query);
        assert_eq!(choices.len(), 2, "{query}");
        assert!(choices
            .iter()
            .all(|p| p.role == Role::Tank && p.bound_to_class != "Juggernaut/Guardian"));
    }
    assert!(search_disciplines("не гард").is_empty());
    assert!(needs_discipline_class("дот, но не мерк"));
    assert!(!needs_discipline_class("дот коммандо, но не мерк"));
    assert!(search_disciplines("build Guardian, not Guardian").is_empty());
    let prompt = "build a tank for Guardian, not Juggernaut";
    let tank = resolve_discipline(prompt).unwrap();
    assert_eq!(tank.mentioned_side(prompt), Some(("Guardian", "Defense")));
}

#[test]
fn complete_build_for_vengeance() {
    let catalog = Catalog::load();
    let c = assemble(&catalog, &BuildRequest::for_discipline("венженс джаггер")).unwrap();
    assert_eq!(c.equipment.iter().flatten().count(), 14);
    assert!(c.inventory.iter().all(Option::is_none));
    for owned in &c.equipment {
        let owned = owned.unwrap();
        assert_eq!(catalog.items[owned.item].rating, 380);
        let mods = &c.modifications[&owned.id];
        assert_eq!(
            mods.iter().flatten().count(),
            catalog.items[owned.item].components.len()
        );
        let augment = mods
            .iter()
            .flatten()
            .find(|o| catalog.items[o.item].category == "augment")
            .unwrap();
        assert_eq!(catalog.items[augment.item].rating, 276);
        assert!(catalog.items[augment.item].is_pve_augment());
    }
    assert!(c.buffs.guild_critical && !c.buffs.discipline_accuracy);
    assert!(c.buffs.stim_accuracy || c.buffs.stim_mastery);
    assert!(c.stats(&catalog).buffed_accuracy >= 2862);
    assert!(c.stats(&catalog).alacrity >= 2182);
}

#[test]
fn modular_without_augments() {
    let catalog = Catalog::load();
    let shell = catalog
        .items
        .iter()
        .position(|i| i.category == "chest" && i.rating == 0)
        .unwrap();
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.modular.insert(2, shell);
    request.augments = Augments::None;
    let full = assemble(&catalog, &request).unwrap();
    assert!(full.stats(&catalog).alacrity >= 2182);

    // Ordering only the modular chest still fills every requested non-augment socket.
    request.slots = Some(vec![2]);
    let c = assemble(&catalog, &request).unwrap();
    let p = c.equipment[2].unwrap();
    assert_eq!(p.item, shell);
    for (socket, category) in catalog.items[shell].components.iter().enumerate() {
        if category == "augment" {
            assert!(c.modifications[&p.id][socket].is_none());
        } else {
            assert_eq!(
                catalog.items[c.modifications[&p.id][socket].unwrap().item].category,
                *category
            );
        }
    }
    assert!(!c
        .modifications
        .values()
        .flatten()
        .flatten()
        .any(|o| catalog.items[o.item].category == "augment"));
}

#[test]
fn all_profiles_and_strict_restrictions() {
    let catalog = Catalog::load();
    for profile in profiles() {
        let c = assemble(&catalog, &BuildRequest::for_discipline(&profile.name)).unwrap();
        assert_eq!(c.equipment.iter().flatten().count(), 14, "{}", profile.name);
        assert_eq!(c.buffs.stim_endurance, profile.role == Role::Tank);
        if profile.role == Role::Healer {
            assert!(c.buffs.stim_mastery);
        }
        for (n, name) in profile.implants.iter().enumerate() {
            let selected = &catalog.items[c.equipment[10 + n].unwrap().item];
            assert!(selected
                .names()
                .any(|candidate| candidate.starts_with(name.split(" (").next().unwrap())));
        }
    }
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.rating = Some(381);
    assert!(assemble(&catalog, &request).is_err());
    request.rating = Some(344);
    assert!(
        assemble(&catalog, &request).is_err(),
        "Explicit rating must not silently downgrade implants"
    );
    request.rating = None;
    request.augments = Augments::Rating(999);
    assert!(assemble(&catalog, &request).is_err());
    request.augments = Augments::Rating(300);
    request.slots = Some(vec![7, 8]);
    request.stim = Some(Stim::Versatile);
    let c = assemble(&catalog, &request).unwrap();
    assert_eq!(c.equipment.iter().flatten().count(), 2);
    assert!(c.buffs.stim_mastery);
    assert!(c
        .modifications
        .values()
        .flatten()
        .flatten()
        .filter(|o| catalog.items[o.item].category == "augment")
        .all(|o| catalog.items[o.item].rating == 300));
}

#[test]
fn future_defaults_and_partial_duplicate_destinations() {
    let mut catalog = Catalog::load();
    // Keep a hypothetical future tier distinct from the real named 380 sets.
    catalog.items.retain(|item| item.rating != 380);
    for item in &mut catalog.items {
        if item.rating == 344 {
            item.name = item.name.replacen("Rakata ", "Future ", 1);
            item.rating = 384;
        }
    }
    let request = BuildRequest::for_discipline("Vengeance");
    let c = assemble_with_defaults(
        &catalog,
        &request,
        &BuildDefaults {
            target_rating: 384,
            guild: GuildBonus::Alacrity,
        },
    )
    .unwrap();
    assert_eq!(catalog.items[c.equipment[0].unwrap().item].rating, 384);
    assert_eq!(catalog.items[c.equipment[10].unwrap().item].rating, 340);
    assert!(c.buffs.guild_alacrity && !c.buffs.guild_critical);
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.slots = Some(vec![11, 13]);
    request.augments = Augments::None;
    let c = assemble(&Catalog::load(), &request).unwrap();
    assert!(c.equipment[11].is_some() && c.equipment[13].is_some());
    assert!(c.equipment[10].is_none() && c.equipment[12].is_none());
}

#[test]
fn solver_matches_full_enumeration_on_small_catalog() {
    use swtor_core::RawStats;
    let template = Catalog::load().items[9].clone();
    let mut items = vec![];
    for category in ["helmet", "ear", "augment"] {
        for (n, (accuracy, alacrity, critical)) in [(400, 0, 0), (0, 390, 0), (0, 0, 410)]
            .into_iter()
            .enumerate()
        {
            let mut item = template.clone();
            item.name = format!("Force Lord {category} {n}");
            item.category = category.into();
            item.rating = if category == "augment" { 286 } else { 344 };
            item.price = 1;
            item.components = if category == "augment" {
                vec![]
            } else {
                vec!["augment".into()]
            };
            item.stats = RawStats {
                accuracy,
                alacrity,
                critical,
                ..RawStats::default()
            };
            items.push(item);
        }
    }
    let mut catalog = Catalog { items };
    // Enumerate every legal loadout and stim independently of the solver's
    // pruning, dominance and stim selection, including impossible joint floors.
    for (accuracy, alacrity, stim) in [
        (700, 750, None),
        (700, 1_200, None),
        (1_500, 750, None),
        (665, 0, None),
        (664, 750, Some(Stim::Proficient)),
        (700, 750, Some(Stim::Versatile)),
        (0, 0, None),
    ] {
        let mut request = BuildRequest::for_discipline("Vengeance");
        request.slots = Some(vec![0, 9]);
        request.entity_helmet = Some(true);
        request.accuracy_goal = Some(AccuracyGoal::Rating(accuracy));
        request.alacrity_goal = Some(alacrity);
        request.stim = stim;
        let score = |c: &Character| {
            let s = c.stats(&catalog);
            let a = s.buffed_accuracy - accuracy;
            let l = s.alacrity - alacrity;
            (
                a < 0 || l < 0,
                a < 0,
                (-a).max(0),
                (-l).max(0),
                a.max(0),
                l.max(0),
                -s.critical,
                -s.power,
            )
        };
        let mut best = None;
        for helmet in 1..3 {
            for ear in 3..6 {
                for a in 7..9 {
                    for b in 6..9 {
                        for chosen in [Stim::Versatile, Stim::Proficient] {
                            if stim.is_some_and(|s| s != chosen) {
                                continue;
                            }
                            let mut c = Character::default();
                            for (gear, augment) in [(helmet, a), (ear, b)] {
                                let slot = c.buy(&catalog, gear).unwrap();
                                let parent = c.inventory[slot].unwrap();
                                c.equip(&catalog, slot).unwrap();
                                let slot = c.buy(&catalog, augment).unwrap();
                                c.install_modification(
                                    &catalog,
                                    parent,
                                    slot,
                                    c.inventory[slot].unwrap(),
                                )
                                .unwrap();
                            }
                            c.buffs.guild_critical = true;
                            c.buffs.stim_mastery = chosen == Stim::Versatile;
                            c.buffs.stim_accuracy = chosen == Stim::Proficient;
                            let candidate = score(&c);
                            if best.as_ref().is_none_or(|old| candidate < *old) {
                                best = Some(candidate);
                            }
                        }
                    }
                }
            }
        }
        let solved = assemble(&catalog, &request).unwrap();
        assert_eq!(
            score(&solved),
            best.unwrap(),
            "accuracy={accuracy}, alacrity={alacrity}, stim={stim:?}"
        );
        let helmet = solved.equipment[0].unwrap();
        assert_eq!(catalog.items[helmet.item].stats.accuracy, 0);
        assert!(solved.modifications[&helmet.id]
            .iter()
            .flatten()
            .all(|m| catalog.items[m.item].stats.accuracy == 0));
        assert_eq!(
            solved,
            assemble(&catalog, &request).unwrap(),
            "Tie resolution is deterministic"
        );
    }
    // Each selected augment can match its parent's stat. The lexicographically
    // first purchase order puts accuracy on the chest; arranging it on the ear
    // instead preserves the two floors and lets both augments match.
    let mut matching_catalog = Catalog {
        items: vec![
            catalog.items[1].clone(),
            catalog.items[3].clone(),
            catalog.items[6].clone(),
            catalog.items[7].clone(),
        ],
    };
    matching_catalog.items[0].category = "chest".into();
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.slots = Some(vec![2, 9]);
    request.stim = Some(Stim::Versatile);
    request.accuracy_goal = Some(AccuracyGoal::Rating(800));
    request.alacrity_goal = Some(780);
    let matched = assemble(&matching_catalog, &request).unwrap();
    assert_eq!(matched.stats(&matching_catalog).buffed_accuracy, 800);
    assert_eq!(matched.stats(&matching_catalog).alacrity, 780);
    for slot in [2, 9] {
        let parent = matched.equipment[slot].unwrap();
        let augment = matched.modifications[&parent.id]
            .iter()
            .flatten()
            .next()
            .unwrap();
        let gear = matching_catalog.items[parent.item].stats;
        let aug = matching_catalog.items[augment.item].stats;
        assert!((gear.accuracy > 0 && aug.accuracy > 0) || (gear.alacrity > 0 && aug.alacrity > 0));
    }
    // Modular matching uses the enhancement, even though the shell has no stats.
    let mut enhancement = matching_catalog.items[3].clone();
    enhancement.category = "enhancement".into();
    enhancement.rating = 344;
    matching_catalog.items.push(enhancement);
    matching_catalog.items[0].stats = RawStats::default();
    matching_catalog.items[0]
        .components
        .insert(0, "enhancement".into());
    request.modular.insert(2, 0);
    let matched = assemble(&matching_catalog, &request).unwrap();
    let chest = matched.equipment[2].unwrap();
    let mods = &matched.modifications[&chest.id];
    assert!(mods.iter().flatten().any(|m| {
        let item = &matching_catalog.items[m.item];
        item.category == "augment" && item.stats.alacrity == 390
    }));
    let ear = matched.equipment[9].unwrap();
    assert!(matched.modifications[&ear.id]
        .iter()
        .flatten()
        .any(|m| matching_catalog.items[m.item].stats.accuracy == 400));

    // An unaffordable first option must not make an otherwise affordable
    // catalog fail during construction of the initial pruning bound.
    catalog.items[1].price = u64::MAX;
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.slots = Some(vec![0, 9]);
    request.accuracy_goal = Some(AccuracyGoal::Rating(700));
    request.alacrity_goal = Some(750);
    assert!(assemble(&catalog, &request).is_ok());
    catalog.items[1].price = 1;
    // Explicit modular shells cannot bypass their destination's accuracy rule.
    catalog.items[0].components.insert(0, "enhancement".into());
    let mut request = BuildRequest::for_discipline("Vengeance");
    request.slots = Some(vec![0]);
    request.entity_helmet = Some(true);
    request.modular.insert(0, 0);
    assert!(assemble(&catalog, &request).is_err());
}
