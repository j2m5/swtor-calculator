#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RawStats {
    pub mastery: i64,
    pub endurance: i64,
    pub power: i64,
    pub ft_power: i64,
    pub accuracy: i64,
    pub alacrity: i64,
    pub critical: i64,
    pub shield: i64,
    pub absorb: i64,
    pub defense: i64,
    /// Raw PvP rating; no percentage conversion is assumed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub expertise: i64,
}
impl RawStats {
    pub(crate) fn parse(text: &str) -> Self {
        let mut result = Self::default();
        for entry in text.split(',').filter(|value| !value.trim().is_empty()) {
            let (name, value) = entry
                .trim()
                .split_once(':')
                .expect("catalog stat needs a value");
            let value: i64 = value
                .trim()
                .parse()
                .expect("catalog stat must be an integer");
            let destination = match name {
                "Mastery" => &mut result.mastery,
                "Endurance" => &mut result.endurance,
                "Power" => &mut result.power,
                "ForceTech Power" => &mut result.ft_power,
                "Accuracy Rating" => &mut result.accuracy,
                "Alacrity Rating" => &mut result.alacrity,
                "Critical Rating" => &mut result.critical,
                "Shield Rating" => &mut result.shield,
                "Absorption Rating" => &mut result.absorb,
                "Defense Rating" => &mut result.defense,
                "Expertise" | "Expertise Rating" => &mut result.expertise,
                _ => panic!("unknown checked-in catalog stat: {name}"),
            };
            *destination += value;
        }
        result
    }
}
impl std::ops::AddAssign for RawStats {
    fn add_assign(&mut self, rhs: Self) {
        self.mastery += rhs.mastery;
        self.endurance += rhs.endurance;
        self.power += rhs.power;
        self.ft_power += rhs.ft_power;
        self.accuracy += rhs.accuracy;
        self.alacrity += rhs.alacrity;
        self.critical += rhs.critical;
        self.shield += rhs.shield;
        self.absorb += rhs.absorb;
        self.defense += rhs.defense;
        self.expertise += rhs.expertise;
    }
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Buffs {
    pub class_mastery: bool,
    pub class_power: bool,
    pub class_critical: bool,
    pub class_endurance: bool,
    pub companion_health: bool,
    pub companion_critical: bool,
    pub companion_multiplier: bool,
    pub companion_accuracy: bool,
    pub companion_healing: bool,
    pub datacron_mastery: bool,
    pub datacron_endurance: bool,
    pub stim_accuracy: bool,
    pub stim_mastery: bool,
    pub stim_endurance: bool,
    pub guild_alacrity: bool,
    pub guild_critical: bool,
    pub discipline_alacrity: bool,
    pub discipline_accuracy: bool,
}
impl Default for Buffs {
    fn default() -> Self {
        Self {
            class_mastery: true,
            class_power: true,
            class_critical: true,
            class_endurance: true,
            companion_health: true,
            companion_critical: true,
            companion_multiplier: true,
            companion_accuracy: true,
            companion_healing: true,
            datacron_mastery: true,
            datacron_endurance: true,
            stim_accuracy: false,
            stim_mastery: false,
            stim_endurance: false,
            guild_alacrity: false,
            guild_critical: false,
            discipline_alacrity: false,
            discipline_accuracy: false,
        }
    }
}
impl Buffs {
    /// Same order as the first-screen source tables: class, companion, stim, misc.
    /// Unknown indices are inactive; toggling one returns an error.
    pub fn active(&self, index: usize) -> bool {
        [
            self.class_mastery,
            self.class_power,
            self.class_critical,
            self.class_endurance,
            self.companion_health,
            self.companion_multiplier,
            self.companion_healing,
            self.companion_critical,
            self.companion_accuracy,
            self.stim_accuracy,
            self.stim_mastery,
            self.stim_endurance,
            self.datacron_mastery,
            self.datacron_endurance,
            self.discipline_alacrity,
            self.discipline_accuracy,
            self.guild_alacrity,
            self.guild_critical,
        ]
        .get(index)
        .copied()
        .unwrap_or(false)
    }
    /// Enforce the original one-stim, one-discipline, one-guild-bonus limits.
    pub fn toggle(&mut self, index: usize) -> Result<(), &'static str> {
        if !self.active(index) {
            match index {
                9..=11 if (9..=11).any(|i| self.active(i)) => {
                    return Err("Нельзя активировать более одного стима одновременно")
                }
                14..=15 if (14..=15).any(|i| self.active(i)) => {
                    return Err(
                        "Нельзя активировать более одного бонуса от дисциплины одновременно",
                    )
                }
                16..=17 if (16..=17).any(|i| self.active(i)) => {
                    return Err("Нельзя активировать более одного гильдейского бонуса одновременно")
                }
                _ => {}
            }
        }
        let flag = match index {
            0 => &mut self.class_mastery,
            1 => &mut self.class_power,
            2 => &mut self.class_critical,
            3 => &mut self.class_endurance,
            4 => &mut self.companion_health,
            5 => &mut self.companion_multiplier,
            6 => &mut self.companion_healing,
            7 => &mut self.companion_critical,
            8 => &mut self.companion_accuracy,
            9 => &mut self.stim_accuracy,
            10 => &mut self.stim_mastery,
            11 => &mut self.stim_endurance,
            12 => &mut self.datacron_mastery,
            13 => &mut self.datacron_endurance,
            14 => &mut self.discipline_alacrity,
            15 => &mut self.discipline_accuracy,
            16 => &mut self.guild_alacrity,
            17 => &mut self.guild_critical,
            _ => return Err("Бонус не найден"),
        };
        *flag = !*flag;
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Stats {
    pub raw: RawStats,
    pub mastery: i64,
    pub endurance: i64,
    pub power: i64,
    pub ft_power: i64,
    pub accuracy: i64,
    pub alacrity: i64,
    pub critical: i64,
    pub shield: i64,
    pub absorb: i64,
    pub defense: i64,
    /// Raw PvP rating; no percentage conversion is assumed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub expertise: i64,
    pub buffed_mastery: i64,
    pub buffed_endurance: i64,
    pub buffed_power: i64,
    pub buffed_accuracy: i64,
    pub buffed_critical: i64,
    pub buffed_defense: i64,
    pub health: i64,
    pub bonus_damage_white: i64,
    pub bonus_damage_yellow: i64,
    pub bonus_healing: i64,
    pub accuracy_white_percent: f64,
    pub accuracy_yellow_percent: f64,
    pub alacrity_percent: f64,
    pub critical_chance_percent: f64,
    pub critical_multiplier_percent: f64,
    pub defense_percent: f64,
    pub shield_percent: f64,
    pub absorb_percent: f64,
    pub energy_regen: f64,
}

fn enabled(flag: bool, value: f64) -> f64 {
    if flag {
        value
    } else {
        0.0
    }
}
fn flat(flag: bool, value: i64) -> i64 {
    if flag {
        value
    } else {
        0
    }
}
fn percent(rating: i64, cap: f64, divisor: f64) -> f64 {
    cap * (1.0 - (1.0 - 0.01 / cap).powf((rating as f64 / f64::from(Stats::LEVEL)) / divisor))
        * 100.0
}

impl Stats {
    /// Character level used by the calculator's rating curves.
    pub const LEVEL: i32 = 85;

    /// Smallest rating that reaches a percentage on the unrounded shared curve.
    fn rating_for_percent(target: f64, cap: f64, divisor: f64) -> i64 {
        if target.is_nan() || target >= cap * 100.0 {
            return i64::MAX;
        }
        if target <= 0.0 {
            return 0;
        }
        // Bounded binary search also handles curves rounding to their cap.
        let mut low = 0_i64;
        let mut high = i64::MAX;
        while low < high {
            let mid = low + (high - low) / 2;
            if percent(mid, cap, divisor) >= target {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        low
    }

    /// Returns i64::MAX when the target is invalid or unreachable.
    pub fn accuracy_rating_floor(total_percent: f64, buffs: &Buffs) -> i64 {
        Self::rating_for_percent(
            total_percent
                - 100.0
                - enabled(buffs.companion_accuracy, 1.0)
                - enabled(buffs.discipline_accuracy, 10.0),
            0.3,
            3.2,
        )
    }

    pub fn alacrity_rating_floor(gcd_seconds: f64, buffs: &Buffs) -> i64 {
        Self::alacrity_rating_floor_with_bonus(gcd_seconds, buffs, 0.0)
    }

    pub(crate) fn alacrity_rating_floor_with_bonus(
        gcd_seconds: f64,
        buffs: &Buffs,
        combat_bonus: f64,
    ) -> i64 {
        if !gcd_seconds.is_finite() || gcd_seconds <= 0.0 {
            return i64::MAX;
        }
        Self::rating_for_percent(
            (1.5 / gcd_seconds - 1.0) * 100.0
                - enabled(buffs.discipline_alacrity, 3.0)
                - enabled(buffs.guild_alacrity, 5.0)
                - combat_bonus,
            0.3,
            3.2,
        )
    }

    pub(crate) fn calculate(raw: RawStats, b: &Buffs) -> Self {
        let mastery = ((raw.mastery + flat(b.datacron_mastery, 224) + flat(b.stim_mastery, 264))
            as f64
            * (1.0 + enabled(b.class_mastery, 0.05)))
        .ceil() as i64;
        let endurance =
            ((raw.endurance + flat(b.datacron_endurance, 72) + flat(b.stim_endurance, 264)) as f64
                * (1.0 + enabled(b.class_endurance, 0.05)))
            .ceil() as i64;
        let power = raw.power + flat(b.stim_mastery, 109);
        let accuracy = raw.accuracy + flat(b.stim_accuracy, 264);
        let critical = raw.critical + flat(b.stim_accuracy, 109);
        let defense = raw.defense + flat(b.stim_endurance, 109);
        let accuracy_percent = 100.0
            + percent(accuracy, 0.3, 3.2)
            + enabled(b.companion_accuracy, 1.0)
            + enabled(b.discipline_accuracy, 10.0);
        let alacrity_percent = percent(raw.alacrity, 0.3, 3.2)
            + enabled(b.discipline_alacrity, 3.0)
            + enabled(b.guild_alacrity, 5.0);
        let damage_bonus = 1.0 + enabled(b.class_power, 0.05);
        Self {
            raw,
            mastery: raw.mastery,
            endurance: raw.endurance,
            power: raw.power,
            ft_power: raw.ft_power,
            accuracy: raw.accuracy,
            alacrity: raw.alacrity,
            critical: raw.critical,
            shield: raw.shield,
            absorb: raw.absorb,
            defense: raw.defense,
            expertise: raw.expertise,
            buffed_mastery: mastery,
            buffed_endurance: endurance,
            buffed_power: power,
            buffed_accuracy: accuracy,
            buffed_critical: critical,
            buffed_defense: defense,
            health: ((105095.0 + endurance as f64 * 14.0)
                * (1.0 + enabled(b.companion_health, 0.01)))
            .ceil() as i64,
            bonus_damage_white: ((mastery as f64 * 0.2 + power as f64 * 0.23) * damage_bonus).ceil()
                as i64,
            bonus_damage_yellow: ((mastery as f64 * 0.2 + (power + raw.ft_power) as f64 * 0.23)
                * damage_bonus)
                .ceil() as i64,
            bonus_healing: ((mastery as f64 * 0.14 + (power + raw.ft_power) as f64 * 0.17)
                * damage_bonus)
                .ceil() as i64,
            accuracy_white_percent: accuracy_percent,
            accuracy_yellow_percent: accuracy_percent,
            alacrity_percent,
            critical_chance_percent: 5.0
                + percent(mastery, 0.2, 12.93)
                + percent(critical, 0.3, 2.41)
                + enabled(b.companion_critical, 1.0)
                + enabled(b.class_critical, 5.0)
                + enabled(b.guild_critical, 5.0),
            critical_multiplier_percent: 50.0
                + percent(critical, 0.3, 2.41)
                + enabled(b.companion_multiplier, 1.0),
            defense_percent: 5.0 + percent(defense, 0.3, 5.0),
            shield_percent: 5.0 + percent(raw.shield, 0.5, 2.079),
            absorb_percent: 20.0 + percent(raw.absorb, 0.5, 2.189),
            energy_regen: 5.0 * (1.0 + alacrity_percent / 100.0),
        }
    }
}

#[cfg(test)]
mod expertise_tests {
    use super::*;
    #[test]
    fn installed_augment_expertise_flows_into_item_and_character_totals() {
        use crate::{saves::BuildStore, Catalog, Character};
        let catalog = Catalog::load();
        let id = |name| catalog.items.iter().position(|item| item.name == name).unwrap();
        let mut character = Character::default();
        let bag = character.buy(&catalog, id("Intelligence Agent's Helmet")).unwrap();
        character.equip(&catalog, bag).unwrap();
        let shell = character.equipment[0].unwrap();
        let bag = character.buy(&catalog, id("Combative Critical Augment 73")).unwrap();
        let modification = character.inventory[bag].unwrap();
        let socket = character.install_modification(&catalog, shell, bag, modification).unwrap();
        assert_eq!(character.item_stats(&catalog, shell).expertise, 180);
        assert_eq!(character.stats(&catalog).expertise, 180);
        let store = BuildStore::open(":memory:").unwrap();
        let key = store.save("Combative 73", &character, &catalog).unwrap();
        let mut character = store.load(&key, &catalog).unwrap();
        assert_eq!(character.stats(&catalog).expertise, 180);
        character.extract_modification(&catalog, shell, socket).unwrap();
        assert_eq!(character.stats(&catalog).expertise, 0);
    }

    #[test]
    fn expertise_is_parsed_accumulated_and_retained_in_character_stats() {
        let mut raw = RawStats::parse("Expertise:260");
        raw += RawStats::parse("Expertise:130,Power:42");
        let result = serde_json::to_value(Stats::calculate(raw, &Buffs::default())).unwrap();
        assert_eq!(result["expertise"], 390);
        assert_eq!(result["raw"]["expertise"], 390);
        assert_eq!(result["power"], 42);
    }

    #[test]
    fn old_stats_round_trip_without_adding_zero_expertise() {
        let raw = serde_json::to_value(RawStats::default()).unwrap();
        assert!(raw.get("expertise").is_none());
        let old_raw: RawStats = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(serde_json::to_value(old_raw).unwrap(), raw);
        let stats = serde_json::to_value(Stats::calculate(old_raw, &Buffs::default())).unwrap();
        assert!(stats.get("expertise").is_none());
        let old_stats: Stats = serde_json::from_value(stats.clone()).unwrap();
        assert_eq!(serde_json::to_value(old_stats).unwrap(), stats);
    }
}
fn is_zero(value: &i64) -> bool {
    *value == 0
}
