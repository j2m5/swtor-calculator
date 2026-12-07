use std::sync::atomic::AtomicBool;
use swtor_core::{alfe::*, Buffs, Catalog, Character};

fn lightning(mode: &str, gcd: GcdTarget) -> BuildRequest {
    let mut value = serde_json::to_value(BuildRequest::for_discipline("Lightning")).unwrap();
    value["lightning_alacrity"] = mode.into();
    value["gcd"] = serde_json::to_value(gcd).unwrap();
    serde_json::from_value(value).unwrap()
}

#[test]
fn lightning_targets_include_both_sustained_and_burst_windows() {
    let profile = resolve_discipline("Lightning").unwrap();
    for (mode, gcd, guild, expected) in [
        ("unbuffed", GcdTarget::Fast, GuildBonus::None, 5770),
        ("full_stacks", GcdTarget::Fast, GuildBonus::None, 3409),
        ("polarity_shift", GcdTarget::Fast, GuildBonus::None, 3820),
        ("polarity_shift", GcdTarget::Standard, GuildBonus::None, 595),
        ("full_stacks", GcdTarget::Fast, GuildBonus::Alacrity, 1588),
    ] {
        let request = lightning(mode, gcd);
        assert_eq!(
            request.alacrity_target(&profile, guild).unwrap(),
            expected,
            "{mode} {gcd:?} {guild:?}"
        );
    }
}

#[test]
fn gcd_windows_keep_burst_and_sustained_floors_separate() {
    let profile = resolve_discipline("Telekinetics").unwrap();
    assert!(profile.supports_lightning_alacrity());
    let mut request = lightning("polarity_shift", GcdTarget::Fast);
    let buffs = Buffs::default();
    let windows = request.gcd_windows(&buffs);
    assert_eq!(
        (windows.sustained.seconds, windows.sustained.floor),
        (1.3, 3409)
    );
    assert_eq!(
        (windows.burst.unwrap().seconds, windows.burst.unwrap().floor),
        (1.1, 3820)
    );
    assert_eq!(request.base_gcd_floor(&buffs), 3820);
    request.gcd = Some(GcdTarget::Standard);
    let windows = request.gcd_windows(&buffs);
    assert_eq!(
        (windows.sustained.seconds, windows.sustained.floor),
        (1.4, 595)
    );
    assert_eq!(
        (windows.burst.unwrap().seconds, windows.burst.unwrap().floor),
        (1.2, 0)
    );
    request.gcd = Some(GcdTarget::Fast);
    request.alacrity_goal = Some(4000);
    assert_eq!(
        request.alacrity_target(&profile, GuildBonus::None).unwrap(),
        4000
    );
    let mut zeal = buffs;
    zeal.guild_alacrity = true;
    let windows = request.gcd_windows(&zeal);
    assert!(windows.burst.unwrap().floor > windows.sustained.floor);
    assert_eq!(request.base_gcd_floor(&zeal), windows.burst.unwrap().floor);
}

#[test]
fn ordinary_profiles_and_legacy_requests_keep_existing_gcd_targets() {
    let catalog = Catalog::load();
    for (spec, floor) in [("Vengeance", 5770), ("Arsenal", 4272), ("Carnage", 4272)] {
        let profile = resolve_discipline(spec).unwrap();
        assert!(!profile.supports_lightning_alacrity());
        let mut request = BuildRequest::for_discipline(spec);
        request.gcd = Some(GcdTarget::Fast);
        assert_eq!(
            request.alacrity_target(&profile, GuildBonus::None).unwrap(),
            floor
        );
        assert_eq!(
            serde_json::to_value(&request)
                .unwrap()
                .get("lightning_alacrity"),
            None
        );
        request.lightning_alacrity = Some(LightningAlacrity::FullStacks);
        assert!(request.alacrity_target(&profile, GuildBonus::None).is_err());
        assert!(assemble(&catalog, &request).is_err());
        assert!(dps_fit(&request, &Character::default(), &catalog).is_err());
        assert!(refit(
            &catalog,
            &Character::default(),
            &request,
            &[],
            false,
            &AtomicBool::new(false)
        )
        .is_err());
    }
    let legacy: BuildRequest =
        serde_json::from_str(r#"{"discipline":"Lightning","gcd":"1.3"}"#).unwrap();
    assert_eq!(legacy.lightning_alacrity, None);
    assert_eq!(
        legacy
            .alacrity_target(&resolve_discipline("Lightning").unwrap(), GuildBonus::None)
            .unwrap(),
        5770
    );
    assert_eq!(legacy.gcd_windows(&Buffs::default()).burst, None);
}

#[test]
fn lightning_table_builds_use_the_selected_floor_without_permanent_combat_buffs() {
    let catalog = Catalog::load();
    for (reserve, goal, alacrity, critical) in [
        (AlacrityReserve::None, None, 3834, 5159),
        (AlacrityReserve::None, Some(3888), 3888, 5105),
        (AlacrityReserve::Range150To200, None, 3996, 4997),
    ] {
        let mut request = lightning("polarity_shift", GcdTarget::Fast);
        request.rating = Some(380);
        request.augments = Augments::Rating(318);
        request.guild = Some(GuildBonus::None);
        request.stim = Some(Stim::Proficient);
        request.entity_helmet = Some(false);
        request.dps_priority = Some(DpsPriority::Balanced);
        request.alacrity_reserve = Some(reserve);
        request.alacrity_goal = goal;
        let prepared = prepare(
            &catalog,
            &Character::default(),
            &[GameAction::Assemble {
                request: request.clone(),
            }],
        )
        .unwrap();
        let character = &prepared.character;
        assert_eq!(
            (
                prepared.stats.buffed_accuracy,
                prepared.stats.alacrity,
                prepared.stats.buffed_critical
            ),
            (2910, alacrity, critical)
        );
        assert!(!character.buffs.discipline_alacrity && !character.buffs.guild_alacrity);
        assert_eq!(
            dps_fit(&request, character, &catalog).unwrap(),
            DpsFit::Ready
        );
        let refitted = refit(
            &catalog,
            character,
            &request,
            &[],
            false,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(refitted.reached);
        assert_eq!(refitted.character.stats(&catalog).alacrity, alacrity);
    }
}

#[test]
fn fit_rejects_missing_burst_floor_and_measures_reserve_from_that_floor() {
    let catalog = Catalog::load();
    let mut request = lightning("polarity_shift", GcdTarget::Fast);
    request.alacrity_reserve = Some(AlacrityReserve::Range150To200);
    let mut character = Character::default();
    character.base.accuracy = 3000;
    character.base.alacrity = 3800;
    assert_eq!(
        dps_fit(&request, &character, &catalog).unwrap(),
        DpsFit::BelowFloor {
            accuracy_missing: 0,
            alacrity_missing: 20
        }
    );
    character.base.alacrity = 3996;
    assert_eq!(
        dps_fit(&request, &character, &catalog).unwrap(),
        DpsFit::Ready
    );
    character.base.alacrity = 4041;
    assert_eq!(
        dps_fit(&request, &character, &catalog).unwrap(),
        DpsFit::AboveReserve { actual: 221 }
    );
}
