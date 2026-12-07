use super::{search_disciplines, BuildRequest};
use crate::{Catalog, Character, Stats, EQUIPMENT_SLOTS};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    #[serde(rename = "dps", alias = "damage")]
    Damage,
    #[serde(rename = "heal", alias = "healer")]
    Healer,
    #[serde(rename = "tank")]
    Tank,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stim {
    None,
    Versatile,
    Proficient,
    Fortitude,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DpsPriority {
    Accuracy,
    Balanced,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlacrityReserve {
    None,
    Range150To200,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DpsFit {
    Ready,
    AccuracyInEntityHelmet { rating: i64 },
    BelowFloor {
        accuracy_missing: i64,
        alacrity_missing: i64,
    },
    AboveReserve {
        actual: i64,
    },
}

/// Check the actual prepared character before applying a complete DPS build.
pub fn dps_fit(
    request: &BuildRequest,
    character: &Character,
    catalog: &Catalog,
) -> Result<DpsFit, String> {
    let profile = super::resolve_discipline(&request.discipline)?;
    request.validate_lightning_alacrity(&profile)?;
    if profile.role != Role::Damage || !request.is_full_build() {
        return Ok(DpsFit::Ready);
    }
    let goal = request.accuracy_target_with_buffs(&profile, &character.buffs);
    goal.validate()?;
    let accuracy_floor = match goal {
        AccuracyGoal::Rating(rating) => rating,
        AccuracyGoal::Percent(percent) => Stats::accuracy_rating_floor(percent, &character.buffs),
    };
    let base = request.base_gcd_floor(&character.buffs);
    let requested = request.alacrity_goal.unwrap_or(0);
    if !(0..=1_000_000).contains(&requested) {
        return Err("Invalid stat target".into());
    }
    let stats = character.stats(catalog);
    let accuracy_missing = accuracy_floor.saturating_sub(stats.buffed_accuracy).max(0);
    let alacrity_missing = base.max(requested).saturating_sub(stats.alacrity).max(0);
    if accuracy_missing > 0 || alacrity_missing > 0 {
        return Ok(DpsFit::BelowFloor {
            accuracy_missing,
            alacrity_missing,
        });
    }
    let actual = stats.alacrity.saturating_sub(base);
    if request.alacrity_reserve == Some(AlacrityReserve::Range150To200) && actual > 220 {
        return Ok(DpsFit::AboveReserve { actual });
    }
    if request.entity_helmet == Some(true) {
        if let Some(head) = character.equipment[0] {
            let rating = character.item_stats(catalog, head).accuracy;
            if rating > 0 {
                return Ok(DpsFit::AccuracyInEntityHelmet { rating });
            }
        }
    }
    Ok(DpsFit::Ready)
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccuracyGoal {
    Rating(i64),
    Percent(f64),
}
impl AccuracyGoal {
    pub fn validate(self) -> Result<(), String> {
        match self {
            Self::Rating(v) if (0..=1_000_000).contains(&v) => Ok(()),
            Self::Percent(v) if v.is_finite() && (0.0..=200.0).contains(&v) => Ok(()),
            _ => Err("Invalid accuracy target".into()),
        }
    }
    pub fn signed_difference(self, stats: &Stats) -> f64 {
        match self {
            Self::Rating(v) => (i128::from(stats.buffed_accuracy) - i128::from(v)) as f64,
            Self::Percent(v) => stats.accuracy_white_percent - v,
        }
    }
    pub fn deviation(self, stats: &Stats) -> f64 {
        self.signed_difference(stats).abs()
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Augments {
    #[default]
    Lowest,
    Rating(u32),
    /// Two ratings split evenly. An odd socket goes to the higher rating.
    Split([u32; 2]),
    None,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuildBonus {
    #[default]
    Fortune,
    Alacrity,
    None,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GcdTarget {
    #[default]
    #[serde(rename = "1.4")]
    Standard,
    #[serde(rename = "1.3")]
    Fast,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightningAlacrity {
    Unbuffed,
    FullStacks,
    PolarityShift,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GcdWindow {
    pub seconds: f64,
    pub floor: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GcdWindows {
    pub sustained: GcdWindow,
    pub burst: Option<GcdWindow>,
}

impl BuildRequest {
    pub(super) fn uses_dps_choices(&self, role: Role) -> bool {
        role == Role::Damage
            && self.is_full_build()
            && (self.dps_priority.is_some() || self.alacrity_reserve.is_some())
    }

    pub fn gcd_windows(&self, buffs: &crate::Buffs) -> GcdWindows {
        let seconds = match self.gcd.unwrap_or(GcdTarget::Standard) {
            GcdTarget::Standard => 1.4,
            GcdTarget::Fast => 1.3,
        };
        // Core entry points validate discipline-specific modes before evaluating gear.
        let mode = self.lightning_alacrity;
        let combat_bonus = match mode {
            Some(LightningAlacrity::FullStacks | LightningAlacrity::PolarityShift) => 5.0,
            _ => 0.0,
        };
        let sustained = GcdWindow {
            seconds,
            floor: Stats::alacrity_rating_floor_with_bonus(seconds, buffs, combat_bonus),
        };
        let burst = (mode == Some(LightningAlacrity::PolarityShift)).then(|| {
            let seconds = match self.gcd.unwrap_or(GcdTarget::Standard) {
                GcdTarget::Standard => 1.2,
                GcdTarget::Fast => 1.1,
            };
            GcdWindow {
                seconds,
                floor: Stats::alacrity_rating_floor_with_bonus(seconds, buffs, 25.0),
            }
        });
        GcdWindows { sustained, burst }
    }

    pub fn base_gcd_floor(&self, buffs: &crate::Buffs) -> i64 {
        let windows = self.gcd_windows(buffs);
        windows
            .sustained
            .floor
            .max(windows.burst.map_or(0, |window| window.floor))
    }

    fn validate_lightning_alacrity(&self, profile: &Discipline) -> Result<(), String> {
        if self.lightning_alacrity.is_some() && !profile.supports_lightning_alacrity() {
            return Err(
                "Lightning alacrity windows are available only for Lightning/Telekinetics".into(),
            );
        }
        Ok(())
    }

    pub fn is_full_build(&self) -> bool {
        self.slots.as_ref().is_none_or(|slots| {
            slots.len() == EQUIPMENT_SLOTS.len()
                && (0..EQUIPMENT_SLOTS.len()).all(|slot| slots.contains(&slot))
        })
    }

    pub fn accuracy_target(&self, profile: &Discipline) -> AccuracyGoal {
        let floor = profile.stats_requirement.accuracy;
        let goal = self.accuracy_goal.unwrap_or(AccuracyGoal::Rating(floor));
        if profile.role != Role::Damage || !self.is_full_build() {
            return goal;
        }
        match goal {
            AccuracyGoal::Rating(rating) => AccuracyGoal::Rating(rating.max(floor)),
            // Percent targets in requests use total white accuracy, including the companion bonus.
            AccuracyGoal::Percent(percent) => AccuracyGoal::Percent(percent.max(110.0)),
        }
    }

    /// Effective accuracy goal for the supplied character bonuses. Full DPS
    /// builds enforce 110%; partial builds retain their requested target.
    pub fn accuracy_target_with_buffs(
        &self,
        profile: &Discipline,
        buffs: &crate::Buffs,
    ) -> AccuracyGoal {
        let goal = self.accuracy_target(profile);
        if profile.role != Role::Damage || !self.is_full_build() {
            return goal;
        }
        let mut effective = buffs.clone();
        effective.discipline_accuracy = profile.passive == Passive::Accuracy;
        match goal {
            AccuracyGoal::Rating(rating) => {
                AccuracyGoal::Rating(rating.max(Stats::accuracy_rating_floor(110.0, &effective)))
            }
            percent => percent,
        }
    }

    pub fn gcd_target(&self, profile: &Discipline) -> Option<GcdTarget> {
        self.gcd.or_else(|| {
            (profile.role != Role::Tank && (self.alacrity_goal.is_none() || self.is_full_build()))
                .then_some(GcdTarget::Standard)
        })
    }

    pub fn alacrity_target(&self, profile: &Discipline, guild: GuildBonus) -> Result<i64, String> {
        self.validate_lightning_alacrity(profile)?;
        let requested = self.alacrity_goal.unwrap_or(0);
        if !(0..=1_000_000).contains(&requested) {
            return Err("Invalid stat target".into());
        }
        if self.gcd_target(profile).is_none() {
            return Ok(requested);
        }
        let buffs = crate::Buffs {
            discipline_alacrity: profile.passive == Passive::Alacrity,
            guild_alacrity: guild == GuildBonus::Alacrity,
            ..crate::Buffs::default()
        };
        let floor = self.base_gcd_floor(&buffs);
        Ok(floor.max(requested))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Passive {
    None,
    Alacrity,
    Accuracy,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Requirements {
    pub accuracy: i64,
    pub alacrity: i64,
    pub shield: i64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Discipline {
    pub name: String,
    #[serde(rename = "boundToClass")]
    pub bound_to_class: String,
    pub role: Role,
    #[serde(rename = "statsRequirement")]
    pub stats_requirement: Requirements,
    pub keywords: Vec<String>,
    pub implants: Vec<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub passive: Passive,
}
impl Discipline {
    pub fn supports_lightning_alacrity(&self) -> bool {
        self.name == "Lightning/Telekinetics"
    }

    pub fn kalikoran_armor_families(&self) -> &'static [&'static str] {
        match self.role {
            Role::Tank => &["Everguard", "Guardkeeper"],
            Role::Healer | Role::Damage => &["Decimator", "Quickstrike", "Lifebinder"],
        }
    }

    /// The level-85 armor and weapon family assigned to this combat style and role.
    pub fn kalikoran_family(&self) -> &'static str {
        match (self.role, self.bound_to_class.as_str()) {
            (Role::Healer, _) => "Lifebinder",
            (Role::Tank, "Assassin/Shadow") => "Guardkeeper",
            (Role::Tank, _) => "Everguard",
            (
                Role::Damage,
                "Juggernaut/Guardian" | "Marauder/Sentinel" | "Assassin/Shadow" | "Sorcerer/Sage",
            ) => "Decimator",
            (Role::Damage, _) => "Quickstrike",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Implant {
    pub name: String,
    pub stat: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BuildDefaults {
    #[serde(rename = "targetRating")]
    pub target_rating: u32,
    pub guild: GuildBonus,
}
#[derive(Deserialize)]
struct AlfeGlossary {
    classes: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    disciplines: BTreeMap<String, Vec<String>>,
    equipment_aliases: BTreeMap<String, String>,
    contexts: Vec<DisciplineContext>,
}

#[derive(Deserialize)]
pub(super) struct DisciplineContext {
    pub terms: Vec<String>,
    #[serde(flatten)]
    pub target: ContextTarget,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ContextTarget {
    Role(Role),
    Disciplines(Vec<String>),
}

impl ContextTarget {
    pub fn applies_to(&self, profile: &Discipline) -> bool {
        match self {
            Self::Role(role) => profile.role == *role,
            Self::Disciplines(names) => names.contains(&profile.name),
        }
    }
}
static ALFE_GLOSSARY: LazyLock<AlfeGlossary> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../data/alfe-glossary.json"))
        .expect("validated Alfe glossary")
});

pub fn equipment_alias(word: &str) -> Option<&'static str> {
    ALFE_GLOSSARY
        .equipment_aliases
        .get(word)
        .map(String::as_str)
}

/// Canonical names and player aliases that can appear in either chat language.
pub fn glossary_terms() -> impl Iterator<Item = &'static str> {
    let glossary = &*ALFE_GLOSSARY;
    let classes = glossary.classes.values().flat_map(|sides| {
        sides.iter().flat_map(|(class, aliases)| {
            std::iter::once(class.as_str()).chain(aliases.iter().map(String::as_str))
        })
    });
    let disciplines = glossary
        .disciplines
        .iter()
        .flat_map(|(pair, aliases)| pair.split('/').chain(aliases.iter().map(String::as_str)));
    let roles = glossary
        .contexts
        .iter()
        .flat_map(|context| context.terms.iter().map(String::as_str));
    classes.chain(disciplines).chain(roles)
}

pub fn profiles() -> Vec<Discipline> {
    let mut profiles: Vec<Discipline> =
        serde_json::from_str(include_str!("../../../data/disciplines.json"))
            .expect("validated profiles");
    for profile in &mut profiles {
        profile.aliases = ALFE_GLOSSARY
            .disciplines
            .get(&profile.name)
            .expect("every profile has a glossary entry")
            .clone();
    }
    profiles
}
pub fn implants() -> Vec<Implant> {
    serde_json::from_str(include_str!("../../../data/implants.json")).expect("validated implants")
}
pub fn build_defaults() -> BuildDefaults {
    serde_json::from_str(include_str!("../../../data/build-defaults.json"))
        .expect("validated build defaults")
}
pub(super) fn class_aliases(pair: &str, class: &str) -> &'static [String] {
    &ALFE_GLOSSARY.classes[pair][class]
}
pub(super) fn discipline_contexts() -> &'static [DisciplineContext] {
    &ALFE_GLOSSARY.contexts
}
pub fn resolve_discipline(query: &str) -> Result<Discipline, String> {
    let mut candidates = search_disciplines(query);
    if candidates.len() == 1 {
        Ok(candidates.remove(0))
    } else if candidates.is_empty() {
        Err(format!("Unknown discipline: {query}"))
    } else {
        Err(format!(
            "Specify discipline: {}",
            candidates
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }
}
pub fn set_stim(character: &mut Character, stim: Stim) {
    character.buffs.stim_mastery = stim == Stim::Versatile;
    character.buffs.stim_accuracy = stim == Stim::Proficient;
    character.buffs.stim_endurance = stim == Stim::Fortitude;
}
pub fn choose_stim(
    role: Role,
    gear: &Character,
    catalog: &Catalog,
    goal: AccuracyGoal,
    requested: Option<Stim>,
) -> Result<Stim, String> {
    goal.validate()?;
    if let Some(stim) = requested {
        let valid = stim == Stim::None
            || match role {
                Role::Damage => stim != Stim::Fortitude,
                Role::Healer => stim == Stim::Versatile,
                Role::Tank => stim == Stim::Fortitude,
            };
        return if valid {
            Ok(stim)
        } else {
            Err("Requested stim conflicts with the discipline role".into())
        };
    }
    match role {
        Role::Healer => Ok(Stim::Versatile),
        Role::Tank => Ok(Stim::Fortitude),
        Role::Damage => {
            let mut candidate = gear.clone();
            set_stim(&mut candidate, Stim::Versatile);
            let red = goal.signed_difference(&candidate.stats(catalog));
            set_stim(&mut candidate, Stim::Proficient);
            let yellow = goal.signed_difference(&candidate.stats(catalog));
            // Yellow only adds accuracy. Use it whenever red still falls short.
            Ok(if red < 0.0 && yellow > red {
                Stim::Proficient
            } else {
                Stim::Versatile
            })
        }
    }
}
pub fn apply_profile(
    character: &mut Character,
    catalog: &Catalog,
    profile: &Discipline,
    guild: Option<GuildBonus>,
    stim: Option<Stim>,
    goal: Option<AccuracyGoal>,
) -> Result<(), String> {
    let mut next = character.clone();
    next.buffs.discipline_alacrity = profile.passive == Passive::Alacrity;
    next.buffs.discipline_accuracy = profile.passive == Passive::Accuracy;
    let guild = guild.unwrap_or_else(|| build_defaults().guild);
    next.buffs.guild_critical = guild == GuildBonus::Fortune;
    next.buffs.guild_alacrity = guild == GuildBonus::Alacrity;
    let selected = choose_stim(
        profile.role,
        &next,
        catalog,
        goal.unwrap_or(AccuracyGoal::Rating(profile.stats_requirement.accuracy)),
        stim,
    )?;
    set_stim(&mut next, selected);
    *character = next;
    Ok(())
}
