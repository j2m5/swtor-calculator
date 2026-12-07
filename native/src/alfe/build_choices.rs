//! Pure, serializable choices for a full build. Runtime owns persistence and execution.
#[path = "build_choices/gear_constraints.rs"]
mod gear_constraints;
use super::{
    game_tools::{self, constraints},
    ratings, ChatMessage,
};
use serde::{Deserialize, Serialize};
use swtor_core::{
    alfe::{self, AlacrityReserve, Augments, BuildRequest, DpsPriority, GcdTarget, Role, Stim},
    Catalog,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum BuildMode {
    Apply,
    Preview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum BuildField {
    Discipline,
    Augments,
    Gcd,
    LightningAlacrity,
    Guild,
    Stim,
    Reserve,
    EntityHelmet,
    Priority,
    Constraints,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct BuildQuestion {
    pub field: BuildField,
    pub text: String,
    pub options: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct BuildDraft {
    /// Empty discipline and None fields represent choices still to be made.
    pub request: BuildRequest,
    /// BuildRequest defaults to Lowest, which is not an explicit player choice.
    pub augments: Option<Augments>,
    /// With no fixed stim, distinguish a delegated choice from an unanswered question.
    #[serde(default)]
    pub automatic_stim: bool,
    pub mode: BuildMode,
    pub russian: bool,
    pub source_text: String,
    pub unresolved: Vec<String>,
    pub discipline_options: Vec<String>,
    pub augment_options: Vec<u32>,
}

impl BuildDraft {
    pub fn start(prompt: &str, catalog: &Catalog, russian: bool) -> Option<Self> {
        let normalized = game_tools::normalize_request(prompt);
        let input = [ChatMessage {
            role: "user".into(),
            content: normalized.clone(),
        }];
        let advice = super::normalized_build_advice(&input)
            .filter(|command| super::recommends_full_build(command));
        let command = advice.as_deref().unwrap_or(&normalized);
        let (_, subject) = super::entity_helmet::parse(command).unwrap_or_else(|_| (None, command.to_owned()));
        let scope_text = game_tools::without_preview_modifiers(&subject);
        let scope = game_tools::Scope::from_conversation(&[ChatMessage {
            role: "user".into(),
            content: scope_text.clone(),
        }]);
        let direct_preview = [
            "только посмотреть ",
            "хочу только посмотреть ",
            "just preview ",
            "only preview ",
            "preview only ",
            "just show the result ",
            "only show the result ",
        ]
        .iter()
        .any(|prefix| normalized.starts_with(prefix))
            && !alfe::search_disciplines(&scope_text).is_empty()
            && !scope_text
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| {
                    matches!(
                        word,
                        "stats"
                            | "statistics"
                            | "formula"
                            | "formulas"
                            | "threshold"
                            | "thresholds"
                            | "helmet"
                    ) || word.starts_with("характеристик")
                        || word.starts_with("формул")
                        || word.starts_with("порог")
                        || word.starts_with("предмет")
                        || word.starts_with("шлем")
                });
        if (!scope.allowed.contains("assemble") && !direct_preview) || scope.weapon_only {
            return None;
        }
        let mut draft = Self {
            request: BuildRequest::for_discipline(""),
            augments: None,
            automatic_stim: false,
            mode: if advice.is_some() || game_tools::preview_only(&normalized) {
                BuildMode::Preview
            } else {
                BuildMode::Apply
            },
            russian,
            source_text: prompt.into(),
            unresolved: vec![],
            discipline_options: vec![],
            augment_options: vec![],
        };
        if let Err(error) = draft.merge(command, catalog, true) {
            draft.unresolved.push(error);
        }
        Some(draft)
    }

    /// Seed a same-chat revision from the successful, explicitly chosen build.
    pub fn from_request(request: BuildRequest, mode: BuildMode, russian: bool) -> Self {
        Self {
            augments: Some(request.augments.clone()),
            automatic_stim: false,
            request,
            mode,
            russian,
            source_text: String::new(),
            unresolved: vec![],
            discipline_options: vec![],
            augment_options: vec![],
        }
    }

    pub fn role(&self) -> Option<Role> {
        alfe::resolve_discipline(&self.request.discipline)
            .ok()
            .map(|p| p.role)
    }

    /// A rejected answer never modifies the previous draft.
    pub fn answer(&self, answer: &str, catalog: &Catalog) -> Result<Self, String> {
        let mut next = self.clone();
        let normalized = game_tools::normalize_request(answer);
        let correction = [
            "replace that condition with ",
            "вместо этого условия ",
            "вместо этого ",
        ]
        .iter()
        .find_map(|prefix| normalized.strip_prefix(prefix));
        if matches!(
            normalized.trim(),
            "без этого условия" | "drop that condition" | "remove that condition"
        ) || correction.is_some()
        {
            if next.unresolved.len() != 1 {
                return Err(next.message(
                    "Уточни, какое условие убрать.",
                    "Specify which condition to remove.",
                ));
            }
            next.unresolved.clear();
            if let Some(replacement) = correction {
                next.merge(replacement, catalog, false)?;
            }
        } else if matches!(
            normalized.trim(),
            "без этих условий" | "drop those conditions" | "remove those conditions"
        ) {
            next.unresolved.clear();
        } else {
            next.merge(answer, catalog, false)?;
        }
        next.source_text.push('\n');
        next.source_text.push_str(answer);
        Ok(next)
    }

    fn merge(
        &mut self,
        answer: &str,
        catalog: &Catalog,
        tolerate_incomplete: bool,
    ) -> Result<(), String> {
        let mut text = game_tools::normalize_request(answer);
        if game_tools::preview_only(&text) {
            self.mode = BuildMode::Preview;
        }
        text = game_tools::without_preview_modifiers(&text);
        // Consume the descriptions attached to our own visible guild choices.
        text = text
            .replace("fortune на крит", "fortune")
            .replace("zeal на алакрити", "zeal");
        let field = self.next_field();
        if field == Some(BuildField::Gcd) {
            text = match text.trim() {
                "1,3 с гильдбафом" | "1,3с гильдбафом" | "1.3s with guild buff"
                | "1.3 s with guild buff" => "GCD 1.3 with Zeal".into(),
                _ if text.starts_with("1.3") || text.starts_with("1,3")
                    || text.starts_with("1.4") || text.starts_with("1,4") => format!("GCD {text}"),
                _ => text,
            };
        }
        if field == Some(BuildField::LightningAlacrity)
            && matches!(text.trim(), "ps" | "ma") {
            text = "Polarity Shift".into();
        }
        let short_helmet = (field == Some(BuildField::EntityHelmet))
            .then(|| super::entity_helmet::short_answer(&text)).flatten();
        let (helmet, remaining) = super::entity_helmet::parse(&text).map_err(|_| self.message(
            "Уточни, нужно ли оставлять шлем без точности для рейдовой маски.",
            "Should the helmet stay free of Accuracy for a raid mask swap?",
        ))?;
        text = if short_helmet.is_some() { String::new() } else { remaining };
        if field == Some(BuildField::Stim)
            && matches!(
                text.trim(),
                "подбери сам" | "выбери сам" | "choose for me" | "pick for me"
            )
        {
            text = "auto stim".into();
        }
        // A bare rating is meaningful only while answering the augment question.
        if field == Some(BuildField::Augments) {
            let tiers = ratings::augment_tiers(catalog);
            let offered: Vec<_> = if self.augment_options.is_empty() {
                tiers.iter().map(|&(rating, _)| rating).collect()
            } else {
                self.augment_options.clone()
            };
            for rating in offered {
                if text.trim() == rating.to_string()
                    || tiers
                        .iter()
                        .any(|&(r, s)| r == rating && text.trim() == format!("{r} ({s})"))
                {
                    text = format!("{rating} augments");
                    break;
                }
            }
        }
        // This is a guild-buff description, not a second discipline vocabulary.
        for (phrase, canonical) in [
            ("под бафф на алакрити", "with Zeal"),
            ("под баф на алакрити", "with Zeal"),
            ("бафф на алакрити", "Zeal"),
            ("баф на алакрити", "Zeal"),
            ("бафф на крит", "Fortune"),
            ("баф на крит", "Fortune"),
        ] {
            text = text.replace(phrase, canonical);
        }
        if (text.starts_with("пополам ") || text.starts_with("поровну "))
            && !text.split_whitespace().any(ratings::augment)
        {
            text = format!("augments {text}");
        }
        let choices = match Explicit::parse(&text, self.request.discipline.is_empty()) {
            Ok(value) => value,
            Err(_) if tolerate_incomplete => Explicit {
                residual: text.clone(),
                ..Explicit::default()
            },
            Err(error) => return Err(error),
        };
        let (gear, remaining) =
            gear_constraints::GearConstraints::parse(&choices.residual, catalog)?;
        let modifiers = match constraints::parse_partial(&remaining) {
            Ok(value) => value,
            Err(_) if tolerate_incomplete => constraints::Constraints {
                gcd: None,
                guild: None,
                lightning_alacrity: None,
                residual: remaining,
            },
            Err(_) => return Err(self.message(
                "Уточни ГКД и бафы. Выбери один совместимый вариант.",
                "Clarify the GCD and buffs. Choose one compatible combination.",
            )),
        };
        let parsed = match ratings::parse_choices(&modifiers.residual, catalog) {
            Ok(value) => value,
            Err(_) if tolerate_incomplete => {
                ratings::Ratings::unresolved(modifiers.residual.clone())
            }
            Err(error) => return Err(error),
        };
        let selected = parsed.augment_policy().or(choices.augments);
        if parsed.augment_policy().is_some() && choices.augments == Some(Augments::None) {
            return Err(self.message(
                "Указаны и ауги, и отсутствие аугов.",
                "Both augments and no augments were requested.",
            ));
        }
        if let Some(policy) = &selected {
            let tiers = ratings::augment_tiers(catalog);
            let valid = |rating| tiers.iter().any(|&(r, _)| r == rating);
            if match policy {
                Augments::Rating(r) => !valid(*r),
                Augments::Split(pair) => !pair.iter().all(|r| valid(*r)),
                _ => false,
            } {
                return Err(self.message(
                    "Такого рейтинга аугов нет в каталоге.",
                    "That augment rating is not in the catalog.",
                ));
            }
        }
        let mut residual = parsed.residual.clone();
        let profiles = alfe::search_disciplines(&residual);
        let prior_role = self.role();
        let prior_discipline = self.request.discipline.clone();
        if let Some((profile, remaining)) = alfe::resolve_build_terms(&residual) {
            let named = parsed.kalikoran_family.or(self.request.armor_family.as_deref());
            if let Some(note) = ratings::incompatible_family(named, &profile, self.russian) {
                return Err(note);
            }
            self.request.discipline = profile.name.clone();
            self.discipline_options.clear();
            residual = remaining;
        } else if !profiles.is_empty() {
            self.discipline_options = profiles.iter().map(|p| p.name.clone()).collect();
            self.request.discipline.clear();
        }
        if !prior_discipline.is_empty() && prior_discipline != self.request.discipline
            && !alfe::resolve_discipline(&self.request.discipline)
                .is_ok_and(|profile| profile.supports_lightning_alacrity()) {
            self.request.lightning_alacrity = None;
        }
        self.request.lightning_alacrity = modifiers.lightning_alacrity.or(self.request.lightning_alacrity);
        if self.request.lightning_alacrity.is_some() && !self.request.discipline.is_empty()
            && !alfe::resolve_discipline(&self.request.discipline)
                .is_ok_and(|profile| profile.supports_lightning_alacrity()) {
                return Err(self.message(
                    "Эти боевые бафы доступны только Lightning/Telekinetics.",
                    "These combat buffs are available only for Lightning/Telekinetics.",
                ));
        }
        if prior_role != self.role() {
            if self
                .request
                .stim
                .is_some_and(|s| !allowed_stims(self.role()).contains(&s))
            {
                self.request.stim = None;
            }
            if self.role().is_some_and(|role| role != Role::Damage) {
                self.request.dps_priority = None;
                self.request.alacrity_reserve = None;
                self.request.entity_helmet = None;
                if modifiers.gcd.is_none() {
                    self.request.gcd = None;
                }
            }
        }
        if let Some(named) = parsed.kalikoran_family {
            if let Ok(profile) = alfe::resolve_discipline(&self.request.discipline) {
                if let Some(note) = parsed.family_note(&profile, self.russian) {
                    return Err(note);
                }
            }
            self.request.armor_family = Some(named.into());
        }
        if self.role().is_none_or(|role| role == Role::Damage) {
            self.request.entity_helmet = short_helmet.or(helmet).or(self.request.entity_helmet);
        }
        match choices.stim {
            Some(StimChoice::Automatic) => {
                self.request.stim = None;
                self.automatic_stim = true;
            }
            Some(StimChoice::Fixed(stim)) => {
                if self.role().is_some() && !allowed_stims(self.role()).contains(&stim) {
                    return Err(self.message(
                        "Этот стим не подходит выбранной роли.",
                        "That stim is not available for this role.",
                    ));
                }
                self.request.stim = Some(stim);
                self.automatic_stim = false;
            }
            None => {}
        }
        if let Some(guild) = modifiers.guild {
            self.request.guild = Some(guild);
        }
        if let Some(gcd) = modifiers.gcd {
            self.request.gcd = Some(gcd);
        }
        if let Some(rating) = parsed.gear {
            self.request.rating = Some(rating);
        }
        self.request.accuracy_goal = gear.accuracy.or(self.request.accuracy_goal);
        self.request.alacrity_goal = gear.alacrity.or(self.request.alacrity_goal);
        self.request.shield_goal = gear.shield.or(self.request.shield_goal);
        self.request.modular.extend(gear.shells);
        if let Some(policy) = selected {
            self.augments = Some(policy);
            self.augment_options.clear();
        }
        if !parsed.augment_options.is_empty() {
            self.augments = None;
            self.augment_options = parsed.augment_options;
        }
        if self.role().is_none_or(|role| role == Role::Damage) {
            if let Some(reserve) = choices.reserve {
                self.request.alacrity_reserve = Some(reserve);
            }
            if let Some(priority) = choices.priority {
                self.request.dps_priority = Some(priority);
            }
        } else if choices.reserve.is_some() || choices.priority.is_some() {
            return Err(self.message(
                "Запас и приоритет точности относятся к ДД.",
                "Reserve and accuracy priority are damage-role choices.",
            ));
        }
        let filler = "я хочу собери собрать соберите пересобери пересоберите создай дай билд комплект шмот снаряжение для ситх ситха в на дисциплине дисциплина спек спека спеке спеком пожалуйста мне полный готовый и с под i d would like want to build rebuild assemble please a an the for in discipline spec sith gear full and with from scratch нуля can could you";
        let profile = alfe::resolve_discipline(&self.request.discipline).ok();
        let tokens: Vec<_> = residual
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .filter(|w| !w.is_empty())
            .collect();
        let unknown: Vec<_> = tokens
            .into_iter()
            .filter(|word| {
                !filler.split_whitespace().any(|known| known == *word)
                    && !profile
                        .as_ref()
                        .is_some_and(|p| p.recognizes_word(word) || p.recognizes_role(word))
                    && !(profile.is_none()
                        && profiles
                            .iter()
                            .any(|p| p.recognizes_word(word) || p.recognizes_role(word)))
            })
            .collect();
        if !unknown.is_empty() {
            self.unresolved.push(unknown.join(" "));
        }
        Ok(())
    }

    pub(super) fn next_field(&self) -> Option<BuildField> {
        if self.request.discipline.is_empty() {
            if self.discipline_options.is_empty() && !self.unresolved.is_empty() {
                return Some(BuildField::Constraints);
            }
            return Some(BuildField::Discipline);
        }
        if self.augments.is_none() {
            return Some(BuildField::Augments);
        }
        let damage = self.role() == Some(Role::Damage);
        if damage && self.request.is_full_build() && self.request.gcd.is_none() {
            return Some(BuildField::Gcd);
        }
        if alfe::resolve_discipline(&self.request.discipline)
            .is_ok_and(|profile| profile.supports_lightning_alacrity())
            && self.request.is_full_build()
            && self.request.lightning_alacrity.is_none() {
            return Some(BuildField::LightningAlacrity);
        }
        if self.request.guild.is_none() {
            return Some(BuildField::Guild);
        }
        if self.request.stim.is_none() && !self.automatic_stim {
            return Some(BuildField::Stim);
        }
        if damage && self.request.alacrity_reserve.is_none() {
            return Some(BuildField::Reserve);
        }
        if !self.unresolved.is_empty() {
            return Some(BuildField::Constraints);
        }
        if damage && self.request.entity_helmet.is_none() {
            return Some(BuildField::EntityHelmet);
        }
        if damage && self.request.dps_priority.is_none() {
            return Some(BuildField::Priority);
        }
        None
    }

    pub fn next_question(&self, catalog: &Catalog) -> Option<BuildQuestion> {
        let field = self.next_field()?;
        let (text, options) = match field {
            BuildField::Discipline => (
                self.message(
                    "Какую дисциплину использовать для билда?",
                    "Which discipline should I use for the build?",
                ),
                self.discipline_options.clone(),
            ),
            BuildField::Augments => {
                let mut options: Vec<_> = ratings::augment_tiers(catalog)
                    .into_iter()
                    .filter(|(rating, _)| {
                        self.augment_options.is_empty() || self.augment_options.contains(rating)
                    })
                    .map(|(r, s)| format!("{r} ({s})"))
                    .collect();
                if self.augment_options.is_empty() {
                    options.push(self.message("Без аугов", "No augments"));
                }
                (
                    self.message("Какие аугменты поставить?", "Which augments should I use?"),
                    options,
                )
            }
            BuildField::Gcd => {
                let mut options = vec![self.message("1,4 с", "1.4s"), self.message("1,3 с", "1.3s")];
                if self.request.guild.is_none() {
                    options.push(self.message("1,3 с + Zeal", "1.3s + Zeal"));
                }
                (
                    self.message("Какой ГКД выбрать для сборки?", "Which GCD should I target for the build?"),
                    options,
                )
            }
            BuildField::LightningAlacrity => {
                let windows = if self.request.gcd == Some(GcdTarget::Fast) {
                    self.message("1,3 с обычно и 1,1 с в окне усиления", "1.3s normally and 1.1s during the boost")
                } else {
                    self.message("1,4 с обычно и 1,2 с в окне усиления", "1.4s normally and 1.2s during the boost")
                };
                (
                    self.message(
                        &format!("Какие боевые бафы Lightning/Telekinetics учитывать? Для Polarity Shift/Mental Alacrity проверю {windows}."),
                        &format!("Which Lightning/Telekinetics combat buffs should I include? For Polarity Shift/Mental Alacrity I will check {windows}."),
                    ),
                    vec![
                        self.message("Без боевых бафов", "No combat buffs"),
                        self.message("5 стаков спека", "5 discipline stacks"),
                        self.message("5 стаков + Polarity Shift/Mental Alacrity", "5 stacks + Polarity Shift/Mental Alacrity"),
                    ],
                )
            }
            BuildField::Guild => (
                self.message(
                    "Какой гильдбаф учитывать?",
                    "Which guild bonus should I use?",
                ),
                if self.russian {
                    vec!["Fortune на крит", "Zeal на алакрити", "Без гильдбафа"]
                } else {
                    vec!["Fortune", "Zeal", "No guild bonus"]
                }
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ),
            BuildField::Stim => (
                self.message("Какой стим использовать?", "Which stim should I use?"),
                allowed_stims(self.role())
                    .into_iter()
                    .map(|stim| match stim {
                        Stim::None => self.message("Без стима", "No stim"),
                        Stim::Versatile => self.message("Красный стим", "Red stim"),
                        Stim::Proficient => self.message("Жёлтый стим", "Yellow stim"),
                        Stim::Fortitude => self.message("Синий стим", "Blue stim"),
                    })
                    .chain(std::iter::once(self.message("Подбери сам", "Choose for me")))
                    .collect(),
            ),
            BuildField::Reserve => (
                self.message(
                    "Нужен ли запас алакрити над порогом ГКД?",
                    "Would you like an alacrity reserve above the GCD threshold?",
                ),
                vec![
                    self.message("Без запаса", "No reserve"),
                    self.message("Запас +150–200", "Reserve +150–200"),
                ],
            ),
            BuildField::Priority => (
                self.message(
                    "Какой приоритет использовать для ДД?",
                    "Which damage build priority should I use?",
                ),
                vec![
                    self.message("Точность к 110%", "Accuracy to 110%"),
                    self.message("Баланс", "Balance"),
                ],
            ),
            BuildField::EntityHelmet => (
                self.message(
                    "Планируешь менять шлем для Dreadful Entity или Hateful Entity? Под рейдовую маску я соберу всю точность в других слотах.",
                    "Will you swap helmets for Dreadful Entity or Hateful Entity? For a raid mask swap, I’ll put all Accuracy in other slots.",
                ),
                vec![self.message("Обычный шлем", "Standard helmet"), self.message("Под рейдовую маску", "Raid mask swap")],
            ),
            BuildField::Constraints => (
                format!(
                    "{} {}",
                    self.message(
                        "Уточни оставшиеся условия:",
                        "Please clarify the remaining requirements:"
                    ),
                    self.unresolved.join("; ")
                ),
                vec![],
            ),
        };
        Some(BuildQuestion {
            field,
            text,
            options,
        })
    }

    pub fn to_request(&self) -> Result<BuildRequest, String> {
        if self.next_field().is_some() {
            return Err(self.message(
                "Выбор параметров ещё не завершён.",
                "Build choices are not complete yet.",
            ));
        }
        let mut request = self.request.clone();
        request.augments = self
            .augments
            .clone()
            .expect("complete draft has explicit augments");
        Ok(request)
    }

    fn message(&self, russian: &str, english: &str) -> String {
        if self.russian { russian } else { english }.into()
    }
}

fn allowed_stims(role: Option<Role>) -> Vec<Stim> {
    match role {
        Some(Role::Healer) => vec![Stim::Versatile, Stim::None],
        Some(Role::Tank) => vec![Stim::Fortitude, Stim::None],
        _ => vec![Stim::Proficient, Stim::Versatile, Stim::None],
    }
}

#[derive(Clone, Copy, PartialEq)]
enum StimChoice {
    Fixed(Stim),
    Automatic,
}

#[derive(Default)]
struct Explicit {
    augments: Option<Augments>,
    stim: Option<StimChoice>,
    reserve: Option<AlacrityReserve>,
    priority: Option<DpsPriority>,
    residual: String,
}

impl Explicit {
    fn parse(text: &str, needs_discipline: bool) -> Result<Self, String> {
        let mut result = Self::default();
        let tokens = constraints::tokenize(text);
        let mut removed = vec![false; tokens.len()];
        // Match whole token phrases; unrecognized or incomplete conditions remain visible.
        let phrases = [
            ("без аугментов", 0, 0),
            ("no augments", 0, 0),
            ("without augments", 0, 0),
            ("без стима", 1, 0),
            ("без стимов", 1, 0),
            ("no stim", 1, 0),
            ("without stim", 1, 0),
            ("красный стим", 1, 1),
            ("красным стимом", 1, 1),
            ("red stim", 1, 1),
            ("versatile stim", 1, 1),
            ("желтый стим", 1, 2),
            ("желтым стимом", 1, 2),
            ("yellow stim", 1, 2),
            ("proficient stim", 1, 2),
            ("синий стим", 1, 3),
            ("синим стимом", 1, 3),
            ("blue stim", 1, 3),
            ("fortitude stim", 1, 3),
            ("автоподбор стима", 1, 4),
            ("подбери стим сам", 1, 4),
            ("стим подбери сам", 1, 4),
            ("auto stim", 1, 4),
            ("choose the stim for me", 1, 4),
            ("pick the stim for me", 1, 4),
            ("без запаса", 2, 0),
            ("no reserve", 2, 0),
            ("without reserve", 2, 0),
            ("запас +150–200", 2, 1),
            ("запас 150–200", 2, 1),
            ("запас +150-200", 2, 1),
            ("запас 150-200", 2, 1),
            ("reserve +150–200", 2, 1),
            ("reserve 150–200", 2, 1),
            ("reserve +150-200", 2, 1),
            ("reserve 150-200", 2, 1),
            ("точность к 110%", 3, 0),
            ("accuracy to 110%", 3, 0),
            ("accuracy priority", 3, 0),
            ("баланс", 3, 1),
            ("balance", 3, 1),
            ("balanced", 3, 1),
        ];
        for (phrase, field, value) in phrases {
            let pattern = constraints::tokenize(phrase);
            for start in 0..tokens.len() {
                let end = start + pattern.len();
                if end > tokens.len()
                    || removed[start..end].iter().any(|used| *used)
                    || tokens[start..end] != pattern
                {
                    continue;
                }
                if matches!(phrase, "balance" | "баланс")
                    && balance_is_discipline(&tokens[..start], needs_discipline)
                {
                    continue;
                }
                if start > 0 && matches!(tokens[start - 1], "not" | "не") {
                    return Err("Clarify the negated build choice".into());
                }
                match field {
                    0 => set(&mut result.augments, Augments::None)?,
                    1 => set(
                        &mut result.stim,
                        [
                            StimChoice::Fixed(Stim::None),
                            StimChoice::Fixed(Stim::Versatile),
                            StimChoice::Fixed(Stim::Proficient),
                            StimChoice::Fixed(Stim::Fortitude),
                            StimChoice::Automatic,
                        ][value],
                    )?,
                    2 => set(
                        &mut result.reserve,
                        [AlacrityReserve::None, AlacrityReserve::Range150To200][value],
                    )?,
                    _ => set(
                        &mut result.priority,
                        [DpsPriority::Accuracy, DpsPriority::Balanced][value],
                    )?,
                }
                removed[start..end].fill(true);
            }
        }
        for start in 0..tokens.len() {
            if let Some(length) = ratings::lowest_augment_phrase(&tokens[start..]) {
                let end = start + length;
                if !removed[start..end].iter().any(|used| *used) {
                    set(&mut result.augments, Augments::Lowest)?;
                    removed[start..end].fill(true);
                }
            }
        }
        result.residual = tokens
            .into_iter()
            .zip(removed)
            .filter_map(|(word, used)| (!used).then_some(word))
            .collect::<Vec<_>>()
            .join(" ");
        Ok(result)
    }
}

// Balance is also the Republic mirror of Madness. In the build subject it
// names the discipline; as an answer to the priority question it selects a mode.
fn balance_is_discipline(prefix: &[&str], needs_discipline: bool) -> bool {
    if prefix.is_empty() {
        return needs_discipline;
    }
    if prefix
        .iter()
        .any(|w| matches!(*w, "," | ";" | "priority" | "приоритет" | "режим"))
    {
        return false;
    }
    let candidates = alfe::search_disciplines(&prefix.join(" "));
    if !candidates.is_empty() {
        return candidates.iter().any(|p| p.name == "Madness/Balance");
    }
    prefix.iter().all(|w| {
        matches!(
            *w,
            "build"
                | "assemble"
                | "a"
                | "for"
                | "the"
                | "please"
                | "собери"
                | "создай"
                | "билд"
                | "на"
                | "для"
                | "в"
                | "спеке"
                | "дисциплине"
        )
    })
}

fn set<T: PartialEq>(current: &mut Option<T>, value: T) -> Result<(), String> {
    if current.as_ref().is_some_and(|old| *old != value) {
        return Err("Clarify conflicting build choices".into());
    }
    *current = Some(value);
    Ok(())
}
