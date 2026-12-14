//! Ground explicit order constraints independently of the model's arguments.
//! An unresolved quantity or discipline requires clarification, never a guess.
use super::{catalog_names, game_tools, ChatMessage};
use swtor_core::{
    alfe::{self, AccuracyGoal, Augments, BuildRequest, GameAction, GuildBonus, Stim},
    Catalog, Character,
};

pub(super) struct OrderValidation {
    text: String,
    history: Vec<String>,
}

#[derive(Clone)]
struct Purchase {
    count: u32,
    item: Option<usize>,
    category: Option<&'static str>,
    stat: Option<&'static str>,
}

impl OrderValidation {
    pub fn new(conversation: &[ChatMessage]) -> Self {
        Self {
            text: game_tools::request_text(conversation),
            history: conversation
                .iter()
                .rev()
                .skip(1)
                .map(|m| normalize(&m.content))
                .collect(),
        }
    }

    pub fn check(
        &self,
        actions: &[GameAction],
        prior: &[GameAction],
        current: &Character,
        catalog: &Catalog,
    ) -> Result<(), String> {
        let all: Vec<_> = prior.iter().chain(actions).collect();
        self.purchases(&all, catalog, false)?;
        if all
            .iter()
            .filter(|a| matches!(a, GameAction::Assemble { .. }))
            .count()
            > 1
        {
            return Err("Only one full build is allowed in one order".into());
        }
        for action in actions {
            match action {
                GameAction::Assemble { request } => self.build(request, catalog)?,
                GameAction::ApplyProfile {
                    discipline,
                    guild,
                    stim,
                    accuracy_goal,
                } => {
                    self.discipline(discipline)?;
                    self.bonuses(*guild, *stim)?;
                    self.accuracy(*accuracy_goal)?;
                }
                GameAction::Install {
                    modification_id, ..
                } if no_augments(&self.text) => {
                    if current
                        .inventory
                        .iter()
                        .flatten()
                        .find(|o| o.id == *modification_id)
                        .and_then(|o| catalog.items.get(o.item))
                        .is_some_and(|i| i.category == "augment")
                    {
                        return Err(
                            "The player excluded augments, including copies already in the bag"
                                .into(),
                        );
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn finish(&self, actions: &[GameAction], catalog: &Catalog) -> Result<(), String> {
        self.purchases(&actions.iter().collect::<Vec<_>>(), catalog, true)
    }

    /// Ask about unresolved input before interpreting a model's ungrounded
    /// completion as success. This never performs or authorizes a purchase.
    pub fn unresolved_purchase(&self, catalog: &Catalog) -> Option<String> {
        match purchase_clauses(&self.text, &self.history, catalog) {
            Err(error) => Some(error),
            Ok(clauses) if clauses.is_empty() => {
                Some("Clarify the exact purchase quantity before buying".into())
            }
            Ok(_) => None,
        }
    }

    fn purchases(
        &self,
        actions: &[&GameAction],
        catalog: &Catalog,
        complete: bool,
    ) -> Result<(), String> {
        if !actions.iter().any(|a| matches!(a, GameAction::Buy { .. })) {
            return Ok(());
        }
        let mut allowances = purchase_clauses(&self.text, &self.history, catalog)?;
        if allowances.is_empty() {
            return Err("Clarify the exact purchase quantity before buying".into());
        }
        // Consume specific clauses before general ones, so 'two of index 0 and
        // three other items' cannot spend the reserved copies on another item.
        allowances.sort_by_key(|p| {
            std::cmp::Reverse((p.item.is_some(), p.category.is_some(), p.stat.is_some()))
        });
        for action in actions {
            let GameAction::Buy { item, quantity } = action else {
                continue;
            };
            let entry = catalog.items.get(*item).ok_or("Unknown catalog item")?;
            if entry.is_archived() { return Err("Requested equipment is archived and unavailable; active gear uses rating 380".into()); }
            let mut left = *quantity;
            for allowance in &mut allowances {
                if allowance.item.is_some_and(|i| i != *item)
                    || allowance.category.is_some_and(|c| entry.category != c)
                {
                    continue;
                }
                if allowance.item.is_none()
                    && allowance.stat.is_some_and(|s| match s {
                        "critical" => entry.stats.critical == 0,
                        "accuracy" => entry.stats.accuracy == 0,
                        "alacrity" => entry.stats.alacrity == 0,
                        "shield" => entry.stats.shield == 0,
                        "absorb" => entry.stats.absorb == 0,
                        _ => false,
                    })
                {
                    continue;
                }
                let used = left.min(allowance.count);
                allowance.count -= used;
                left -= used;
                if left == 0 {
                    break;
                }
            }
            if left > 0 {
                return Err("Purchase exceeds the player's quantity or names a different item; clarify the order".into());
            }
        }
        if complete && allowances.iter().any(|p| p.count > 0) {
            return Err(
                "The requested purchase quantities are incomplete; no changes were applied".into(),
            );
        }
        Ok(())
    }

    fn discipline(&self, actual: &str) -> Result<(), String> {
        // Preview instructions are execution scope, not possible discipline
        // aliases (e.g. "save" must never become the nearby spelling "Sage").
        let query = game_tools::without_preview_modifiers(&self.text);
        let mut candidates = alfe::search_disciplines(&query);
        if candidates.is_empty()
            && has_any(
                &self.text,
                &["такой", "этот", "эту", "его", "it", "that", "this"],
            )
        {
            for text in &self.history {
                candidates = alfe::search_disciplines(text);
                if !candidates.is_empty() {
                    break;
                }
            }
        }
        if candidates.len() != 1 {
            return Err("Clarify the discipline before changing the build".into());
        }
        if alfe::resolve_discipline(actual)?.name != candidates[0].name {
            return Err("The discipline differs from the player's request".into());
        }
        Ok(())
    }

    fn bonuses(&self, guild: Option<GuildBonus>, stim: Option<Stim>) -> Result<(), String> {
        let t = &self.text;
        let requested_guild = game_tools::constraints::parse(t)?.guild;
        if requested_guild
            .is_some_and(|g| guild.unwrap_or_else(|| alfe::build_defaults().guild) != g)
        {
            return Err("The guild bonus differs from the player's request".into());
        }
        if requested_guild.is_none() && guild.is_some_and(|g| g != alfe::build_defaults().guild) {
            return Err("The player did not request a different guild bonus".into());
        }
        let requested_stim = if has_any(t, &["without stim", "no stim", "без стим"]) {
            Some(Stim::None)
        } else if has_any(
            t,
            &[
                "red stim",
                "versatile",
                "красный стим",
                "красным стим",
                "красного стима",
            ],
        ) {
            Some(Stim::Versatile)
        } else if has_any(
            t,
            &[
                "yellow stim",
                "proficient",
                "желтый стим",
                "желтым стим",
                "желтого стима",
            ],
        ) {
            Some(Stim::Proficient)
        } else if has_any(
            t,
            &[
                "blue stim",
                "fortitude",
                "синий стим",
                "синим стим",
                "синего стима",
            ],
        ) {
            Some(Stim::Fortitude)
        } else {
            None
        };
        if requested_stim.is_some_and(|s| stim != Some(s)) {
            return Err("The stim differs from the player's request".into());
        }
        if requested_stim.is_none() && stim.is_some() {
            return Err(
                "The player did not request a fixed stim; let the calculator select it".into(),
            );
        }
        Ok(())
    }

    fn accuracy(&self, actual: Option<AccuracyGoal>) -> Result<(), String> {
        if let Some((number, percent)) = target(&self.text, &["accuracy", "точност"]) {
            if !percent && number.fract() != 0.0 {
                return Err("Clarify whether the accuracy target is rating or percent".into());
            }
            let expected = if percent {
                AccuracyGoal::Percent(number)
            } else {
                AccuracyGoal::Rating(number as i64)
            };
            if actual != Some(expected) {
                return Err("The accuracy target differs from the player's request".into());
            }
        }
        Ok(())
    }

    pub(super) fn build(&self, request: &BuildRequest, catalog: &Catalog) -> Result<(), String> {
        self.discipline(&request.discipline)?;
        let profile = alfe::resolve_discipline(&request.discipline)?;
        let constraints = game_tools::constraints::parse(&self.text)?;
        if request.lightning_alacrity != constraints.lightning_alacrity {
            return Err("The Lightning alacrity choice differs from the player's request".into());
        }
        if constraints.gcd.is_some() && request.gcd != constraints.gcd {
            return Err("The GCD target differs from the player's request".into());
        }
        if constraints.gcd.is_none() && request.gcd.is_some_and(|g| g != alfe::GcdTarget::Standard)
        {
            return Err("The player did not request a different GCD target".into());
        }
        self.bonuses(request.guild, request.stim)?;
        self.accuracy(request.accuracy_goal)?;
        if target(&self.text, &["accuracy", "точност"]).is_none()
            && request
                .accuracy_goal
                .is_some_and(|g| g != AccuracyGoal::Rating(profile.stats_requirement.accuracy))
        {
            return Err("The player did not request a different accuracy target".into());
        }
        for (labels, actual, name) in [
            (
                &["alacrity", "скорост", "алакрити"][..],
                request.alacrity_goal,
                "alacrity",
            ),
            (&["shield", "щит"][..], request.shield_goal, "shield"),
        ] {
            if let Some((expected, percent)) = target(&constraints.residual, labels) {
                if percent || expected.fract() != 0.0 || actual != Some(expected as i64) {
                    return Err(format!(
                        "The {name} target differs from the player's request"
                    ));
                }
            } else {
                let expected = if name == "alacrity" {
                    let mut default_target = request.clone();
                    default_target.alacrity_goal = None;
                    default_target.alacrity_target(
                        &profile,
                        request
                            .guild
                            .unwrap_or_else(|| alfe::build_defaults().guild),
                    )?
                } else {
                    profile.stats_requirement.shield
                };
                if actual.is_some_and(|v| v != expected) {
                    return Err(format!(
                        "The player did not request a different {name} target"
                    ));
                }
            }
        }
        let tokens = tokens(&self.text);
        let ratings = super::ratings::parse(&self.text)?;
        if let Some(reason) = ratings.family_note(&profile, false) {
            return Err(reason);
        }
        if request.armor_family.as_deref() != ratings.kalikoran_family {
            return Err("The armor set differs from the player's request".into());
        }
        let (helmet, gear_text) = super::entity_helmet::parse(&self.text)?;
        if request.entity_helmet != helmet.filter(|_| profile.role == alfe::Role::Damage) {
            return Err("The Entity mask choice differs from the player's request".into());
        }
        if let Some(expected) = ratings.augment_policy() {
            let mut selected = request.augments;
            if let Augments::Split(pair) = &mut selected {
                pair.sort_unstable();
            }
            if selected != expected {
                return Err("The augment rating differs from the player's request".into());
            }
        } else if !no_augments(&self.text) {
            let lowest = catalog
                .items
                .iter()
                .filter(|i| !i.is_archived() && i.is_pve_augment())
                .map(|i| i.rating)
                .min();
            if request.augments != Augments::Lowest
                && !matches!(request.augments,Augments::Rating(r) if Some(r)==lowest)
            {
                return Err("The player did not request changing the default augments".into());
            }
        }
        if no_augments(&self.text) && request.augments != Augments::None {
            return Err("The player excluded augments".into());
        }
        let rating = ratings.gear;
        if rating.is_some() && request.rating != rating {
            return Err("The item rating differs from the player's request".into());
        }
        if rating.is_none() && request.rating.is_some() {
            return Err("The player did not request a strict item rating".into());
        }
        if let Some(slots) = requested_slots(&gear_text)? {
            let mut actual = request.slots.clone().unwrap_or_else(|| (0..14).collect());
            actual.sort_unstable();
            actual.dedup();
            if actual != slots {
                return Err("The equipment slots differ from the player's request".into());
            }
        } else if request.slots.is_some() {
            return Err("The player requested a full build, not a partial slot selection".into());
        }
        for index in request.modular.values() {
            let item = catalog.items.get(*index).ok_or("Unknown requested shell")?;
            if !self.text.contains(&normalize(&item.name))
                && explicit_index(&tokens) != Some(*index)
            {
                return Err(
                    "The requested modular shell was not identified by the player; clarify it"
                        .into(),
                );
            }
        }
        Ok(())
    }
}

fn normalize(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}
fn tokens(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '.' && c != '%')
        .filter(|s| !s.is_empty())
        .collect()
}
fn has_any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| text.contains(p))
}
fn no_augments(text: &str) -> bool {
    has_any(text, &["без ауг", "no augment", "without augment"])
}
fn explicit_index(tokens: &[&str]) -> Option<usize> {
    tokens.windows(2).find_map(|p| {
        if index_label(p[0]) {
            p[1].trim_end_matches('.').parse().ok()
        } else {
            None
        }
    })
}
fn index_label(word: &str) -> bool {
    word.starts_with("индекс") || ["index", "item", "предмет", "товар"].contains(&word)
}
fn count(word: &str) -> Option<u32> {
    match word {
        "one" | "a" | "an" | "один" | "одну" | "одно" | "одного" => Some(1),
        "two" | "два" | "две" => Some(2),
        "three" | "три" => Some(3),
        "four" | "четыре" => Some(4),
        "five" | "пять" => Some(5),
        "six" | "шесть" => Some(6),
        "seven" | "семь" => Some(7),
        "eight" | "восемь" => Some(8),
        "nine" | "девять" => Some(9),
        "ten" | "десять" => Some(10),
        "eleven" | "одиннадцать" => Some(11),
        "twelve" | "двенадцать" => Some(12),
        "thirteen" | "тринадцать" => Some(13),
        "fourteen" | "четырнадцать" => Some(14),
        "fifteen" | "пятнадцать" => Some(15),
        "sixteen" | "шестнадцать" => Some(16),
        "seventeen" | "семнадцать" => Some(17),
        "eighteen" | "восемнадцать" => Some(18),
        "nineteen" | "девятнадцать" => Some(19),
        "twenty" | "двадцать" => Some(20),
        "thirty" | "тридцать" => Some(30),
        "forty" | "сорок" => Some(40),
        "fifty" | "пятьдесят" => Some(50),
        "sixty" | "шестьдесят" => Some(60),
        "seventy" | "семьдесят" => Some(70),
        "eighty" | "восемьдесят" => Some(80),
        "ninety" | "девяносто" => Some(90),
        "hundred" | "сто" => Some(100),
        _ => word.parse::<u32>().ok().filter(|n| (1..=108).contains(n)),
    }
}

/// A deliberately narrow full-name purchase command. The caller still applies
/// scope, order validation and the ordinary atomic action path.
pub(super) fn named_purchase(
    text: &str,
    catalog: &Catalog,
) -> Option<Result<GameAction, Vec<String>>> {
    let text = normalize(text);
    if text.contains('?') || text.contains('\n') {
        return None;
    }
    let words = tokens(&text);
    if words.len() < 3 || !["buy", "купи"].contains(&words[0]) {
        return None;
    }
    // Restrict the entire suffix to a single full title. Qualifiers, advice,
    // negations and secondary commands cannot enter this shortcut.
    let names = catalog_names::full_names(&text, catalog);
    let full: Vec<_> = names
        .iter()
        .filter_map(|m| {
            let prefix: Vec<_> = text[..m.start].split_whitespace().collect();
            let quantity = match prefix.as_slice() {
                [command] if *command == words[0] => 1,
                [command, quantity] if *command == words[0] => count(quantity)?,
                _ => return None,
            };
            text[m.end..]
                .chars()
                .all(|c| c.is_whitespace() || c == '.' || c == '!')
                .then_some((m, quantity))
        })
        .collect();
    if full.len() != 1 {
        return None;
    }
    let (matched, quantity) = full[0];
    if matched.items.len() != 1 {
        return Some(Err(catalog_names::candidates(
            catalog,
            matched.items.iter().copied(),
        )));
    }
    Some(Ok(GameAction::Buy {
        item: matched.items[0],
        quantity,
    }))
}

/// Exact bag-only orders may name one full catalog title or one explicit
/// index. Consume the entire order so mixed commands and unknown restrictions
/// cannot be silently discarded by the deterministic purchase path.
pub(super) fn bag_only_purchase(text: &str, catalog: &Catalog) -> Option<Result<GameAction, Vec<String>>> {
    let text = game_tools::purchase_without_equipping(text)?;
    if text.split_whitespace().any(|word| {
        word.starts_with(['+', '-']) && word[1..].starts_with(|c: char| c.is_ascii_digit())
    }) {
        return None;
    }
    if let Some(result) = named_purchase(text, catalog) {
        return Some(result);
    }
    let terms = text.split_whitespace().collect::<Vec<_>>();
    let names = catalog_names::full_names(text, catalog);
    if let [matched] = names.as_slice() {
        let prefix = text[..matched.start].split_whitespace().collect::<Vec<_>>();
        let quantity = match prefix.as_slice() {
            ["buy", quantity, "copies", "of"]
            | ["купи", quantity, "экземпляра" | "экземпляров" | "штуки" | "штук"] => count(quantity)?,
            _ => return None,
        };
        if !text[matched.end..].chars().all(|c| c.is_whitespace() || matches!(c, '.' | '!')) {
            return None;
        }
        return named_purchase(&format!("{} {quantity} {}", terms[0], &text[matched.start..matched.end]), catalog);
    }
    let (quantity, index) = match terms.as_slice() {
        ["buy", quantity, "copies", "of", "catalog", "item", index]
        | ["buy", quantity, "catalog", "item", index]
        | ["buy", quantity, "item" | "index", index]
        | ["купи", quantity, "экземпляра" | "экземпляров", "предмета", "каталога", index]
        | ["купи", quantity, "экземпляра" | "экземпляров", "предмета", "с", "индексом", index]
        | ["купи", quantity, "предмета", "с", "индексом", index]
        | ["купи", quantity, "предмета", "каталога", index]
        | ["купи", quantity, "предмет" | "индекс", index] => (count(quantity)?, index.parse::<usize>().ok()?),
        _ => return None,
    };
    catalog.items.get(index)?;
    Some(Ok(GameAction::Buy { item: index, quantity }))
}
fn category(text: &str) -> Option<&'static str> {
    [
        ("augment", &["augment", "аугмент"][..]),
        ("helmet", &["helmet", "шлем"][..]),
        ("chest", &["chest", "нагруд"][..]),
        ("implant", &["implant", "имплант"][..]),
        ("relic", &["relic", "реликв"][..]),
    ]
    .into_iter()
    .find_map(|(c, labels)| has_any(text, labels).then_some(c))
}
fn stat(text: &str) -> Option<&'static str> {
    [
        ("critical", &["critical", "crit", "крит"][..]),
        ("accuracy", &["accuracy", "точност"][..]),
        ("alacrity", &["alacrity", "скорост", "алакрити"][..]),
        ("shield", &["shield", "щит"][..]),
        ("absorb", &["absorb", "поглощ"][..]),
    ]
    .into_iter()
    .find_map(|(s, labels)| has_any(text, labels).then_some(s))
}

/// Close an explicit stat-qualified order when the player identifies the item.
pub(super) fn clarified_stat_purchase(
    history: &[ChatMessage],
    catalog: &Catalog,
) -> Option<GameAction> {
    let [.., order, question, choice] = history else {
        return None;
    };
    if order.role != "user" || question.role != "assistant" || choice.role != "user" {
        return None;
    }
    let question = normalize(&question.content);
    let question_words = tokens(&question);
    if question.contains('\n')
        || !game_tools::is_clarification(&question)
        || !matches!(
            question_words.first().copied(),
            Some("which" | "what" | "какой" | "какие" | "какую")
        )
        || !question_words
            .iter()
            .any(|w| matches!(*w, "item" | "items" | "предмет" | "предметы"))
    {
        return None;
    }

    // Match the whole reply, including the sign. General mentions of an index
    // or a new instruction belong to the normal conversation.
    let choice = normalize(&choice.content);
    let choice_words: Vec<_> = choice
        .trim()
        .trim_end_matches(['.', '!'])
        .split_whitespace()
        .collect();
    let index = match choice_words.as_slice() {
        ["catalog", "item", id]
        | ["item", "index", id]
        | ["item", "with", "index", id]
        | ["предмет", "с", "индексом", id]
        | ["предмет", "индекс", id] => *id,
        _ => return None,
    };
    if !index.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let item: usize = index.parse().ok()?;
    let stats = &catalog.items.get(item)?.stats;

    let order = normalize(&order.content);
    let words: Vec<_> = order
        .trim()
        .trim_end_matches(['.', '!'])
        .split_whitespace()
        .collect();
    let ["buy" | "купи", number, rest @ ..] = words.as_slice() else {
        return None;
    };
    let stat_word = match rest {
        [s]
        | ["на" | "for", s]
        | [s, "item" | "items"]
        | ["предмет" | "предмета" | "предметы", "на", s] => *s,
        _ => return None,
    };
    if !number.chars().all(char::is_alphanumeric) {
        return None;
    }
    let quantity = count(number)?;
    let (wanted, rating) = match stat_word {
        "critical" | "crit" | "крит" => ("critical", stats.critical),
        "accuracy" | "точность" => ("accuracy", stats.accuracy),
        "alacrity" | "скорость" | "алакрити" => ("alacrity", stats.alacrity),
        "shield" | "щит" => ("shield", stats.shield),
        "absorb" | "поглощение" => ("absorb", stats.absorb),
        _ => return None,
    };
    (rating > 0 && stat(&question).is_none_or(|mentioned| mentioned == wanted))
        .then_some(GameAction::Buy { item, quantity })
}

fn copy_count(fragment: &str) -> Option<u32> {
    let mut words = fragment
        .trim()
        .trim_end_matches([',', ';', '.', '!'])
        .split_whitespace();
    let number = words.next()?;
    let unit = words.next()?;
    if words.next().is_some()
        || !number.chars().all(char::is_alphanumeric)
        || !matches!(
            unit,
            "copy" | "copies" | "piece" | "pieces" | "шт" | "штука" | "штуки" | "штук"
                | "экземпляр" | "экземпляра" | "экземпляров"
        )
    {
        return None;
    }
    count(number)
}

fn purchase_clauses(
    text: &str,
    history: &[String],
    catalog: &Catalog,
) -> Result<Vec<Purchase>, String> {
    if game_tools::purchase_without_equipping(text).is_some() {
        let Some(Ok(GameAction::Buy { item, quantity })) = bag_only_purchase(text, catalog) else {
            return Err("Clarify the exact catalog item and quantity before buying".into());
        };
        return Ok(vec![Purchase { count: quantity, item: Some(item), category: None, stat: None }]);
    }
    let order = text.replace(" and ", ";").replace(" и ", ";");
    let mut clauses = order.split_inclusive([',', ';']).peekable();
    let mut result = vec![];
    while let Some(part) = clauses.next() {
        let clause = part.trim_end_matches([',', ';']);
        if has_any(
            clause,
            &[
                "install",
                "установ",
                "поставь",
                "equip",
                "надень",
                "сохрани",
                "save",
                "enable",
                "disable",
                "включи",
                "выключи",
                "extract",
                "извлеки",
            ],
        ) && !has_any(clause, &["buy", "purchase", "купи", "закупи"])
        {
            continue;
        }
        let words = tokens(clause);
        if category(clause) != Some("augment")
            && words.iter().any(|w| matches!(*w, "rakata" | "раката"))
        {
            return Err("Requested equipment is archived and unavailable; active gear uses rating 380".into());
        }
        let names = catalog_names::full_names(clause, catalog);
        // A full title permits an omitted count, but an undecodable explicit
        // count must not silently become one. Inspect the literal prefix so a
        // minus sign or decimal point cannot disappear during tokenization.
        for name in &names {
            let prefix: Vec<_> = clause[..name.start].split_whitespace().collect();
            if let [command, quantity] = prefix.as_slice() {
                let compound = quantity.split_once('-').is_some_and(|(tens, units)| {
                    count(tens).is_some_and(|n| (20..=90).contains(&n) && n % 10 == 0)
                        && count(units).is_some_and(|n| (1..=9).contains(&n))
                        && tens.chars().all(char::is_alphabetic)
                        && units.chars().all(char::is_alphabetic)
                });
                if ["buy", "купи"].contains(command) && count(quantity).is_none() && !compound {
                    return Err("Clarify the exact purchase quantity before buying".into());
                }
            }
        }
        if names.is_empty() {
            let conflicts = catalog_names::numeric_conflicts(clause, catalog);
            if !conflicts.is_empty() {
                return Err(format!(
                    "Clarify the numeric item name; available candidates: {}",
                    catalog_names::candidates(catalog, conflicts).join("; ")
                ));
            }
        }
        if names.len() > 1 || names.first().is_some_and(|m| m.items.len() > 1) {
            return Err(format!(
                "Clarify the exact catalog item before buying: {}",
                catalog_names::candidates(
                    catalog,
                    names.iter().flat_map(|m| m.items.iter().copied())
                )
                .join("; ")
            ));
        }
        let named_item = names.first().and_then(|m| m.items.first()).copied();
        let index = explicit_index(&words);
        if index.is_some() && named_item.is_some() && index != named_item {
            return Err(
                "The catalog index conflicts with the named item; clarify the order".into(),
            );
        }
        let mut item = index.or(named_item);
        let quantity_text = names
            .first()
            .map(|m| format!("{} {}", &clause[..m.start], &clause[m.end..]))
            .unwrap_or_else(|| clause.into());
        if let Some(item) = named_item.and_then(|i| catalog.items.get(i)) {
            let remaining_words = tokens(&quantity_text);
            if near_rating(&remaining_words, &["rating", "рейтинг"])
                .is_some_and(|r| item.rating != r)
                || category(&quantity_text).is_some_and(|c| item.category != c)
                || stat(&quantity_text).is_some_and(|s| match s {
                    "critical" => item.stats.critical == 0,
                    "accuracy" => item.stats.accuracy == 0,
                    "alacrity" => item.stats.alacrity == 0,
                    "shield" => item.stats.shield == 0,
                    "absorb" => item.stats.absorb == 0,
                    _ => false,
                })
            {
                return Err(
                    "The named item conflicts with the requested constraints; clarify the order"
                        .into(),
                );
            }
        }
        if item.is_none()
            && has_any(
                clause,
                &[
                    "those",
                    "these",
                    "them",
                    "that",
                    "this",
                    "таких",
                    "такие",
                    "этих",
                    "эти ",
                    "этот",
                    "эту",
                    "него",
                    "них",
                ],
            )
        {
            for context in history {
                let context_words = tokens(context);
                let mut mentioned: Vec<_> = context_words
                    .windows(2)
                    .filter_map(|p| {
                        if index_label(p[0]) {
                            p[1].trim_end_matches('.').parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .chain(
                        catalog_names::full_names(context, catalog)
                            .iter()
                            .flat_map(|m| m.items.iter().copied())
                            .collect::<Vec<_>>(),
                    )
                    .collect();
                mentioned.sort_unstable();
                mentioned.dedup();
                if mentioned.len() > 1 {
                    return Err("Clarify which of the previously discussed items to buy".into());
                }
                if let Some(index) = mentioned.first() {
                    item = Some(*index);
                    break;
                }
            }
            if item.is_none() {
                return Err("Clarify which item the purchase refers to".into());
            }
        }
        if item.is_none() {
            let category = category(clause);
            let stat = stat(clause);
            let rating = near_rating(&words, &["rating", "рейтинг", "augment", "аугмент"]);
            let candidates: Vec<_> = catalog
                .items
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    !entry.is_archived() && category.is_none_or(|c| entry.category == c)
                        && rating.is_none_or(|r| entry.rating == r)
                        && stat.is_none_or(|s| match s {
                            "critical" => entry.stats.critical > 0,
                            "accuracy" => entry.stats.accuracy > 0,
                            "alacrity" => entry.stats.alacrity > 0,
                            "shield" => entry.stats.shield > 0,
                            "absorb" => entry.stats.absorb > 0,
                            _ => false,
                        })
                })
                .map(|(i, _)| i)
                .collect();
            if candidates.len() != 1 {
                return Err(
                    "Clarify the exact catalog item before buying; several items fit this request"
                        .into(),
                );
            }
            item = candidates.first().copied();
        }
        let quantity_words = tokens(&quantity_text);
        if has_any(
            clause,
            &["a few", "some ", "several ", "несколько", "немного"],
        ) {
            return Err("Clarify the exact purchase quantity before buying".into());
        }
        let mut quantity = quantity_words.iter().enumerate().find_map(|(n, w)| {
            if n > 0
                && (index_label(quantity_words[n - 1])
                    || ["rating", "рейтинг"].contains(&quantity_words[n - 1]))
            {
                return None;
            }
            let first = count(w)?;
            if first == 1 && quantity_words.get(n + 1) == Some(&"hundred") {
                return Some(
                    100 + quantity_words
                        .get(n + 2)
                        .and_then(|w| count(w))
                        .filter(|n| *n <= 8)
                        .unwrap_or(0),
                );
            }
            if (first == 100 || (first >= 20 && first % 10 == 0)) && w.parse::<u32>().is_err() {
                return Some(
                    first
                        + quantity_words
                            .get(n + 1)
                            .and_then(|w| count(w))
                            .filter(|n| *n <= 9)
                            .unwrap_or(0),
                );
            }
            Some(first)
        });
        if part.ends_with(',') {
            if let Some(copies) = clauses.peek().and_then(|next| copy_count(next)) {
                if quantity.is_some_and(|earlier| earlier != copies) {
                    return Err("Clarify the exact purchase quantity before buying".into());
                }
                quantity = Some(copies);
                clauses.next();
            }
        }
        if let Some(count) = quantity.or_else(|| item.map(|_| 1)) {
            result.push(Purchase {
                count,
                item,
                category: category(clause),
                stat: stat(clause),
            });
        } else if has_any(clause, &["buy", "purchase", "купи", "закупи"]) {
            return Err("Clarify the exact purchase quantity before buying".into());
        }
    }
    Ok(result)
}
fn target(text: &str, labels: &[&str]) -> Option<(f64, bool)> {
    let words = tokens(text);
    words.iter().enumerate().find_map(|(n, w)| {
        if !labels.iter().any(|label| w.starts_with(label)) {
            return None;
        }
        words
            .iter()
            .enumerate()
            .skip(n + 1)
            .take(3)
            .find_map(|(i, word)| {
                let number = word.trim_end_matches('%').parse::<f64>().ok()?;
                Some((
                    number,
                    word.ends_with('%')
                        || words.get(i + 1).is_some_and(|next| {
                            *next == "%" || next.starts_with("процент") || *next == "percent"
                        }),
                ))
            })
    })
}
fn near_rating(words: &[&str], labels: &[&str]) -> Option<u32> {
    words.iter().enumerate().find_map(|(n, w)| {
        if !labels.iter().any(|label| w.starts_with(label)) {
            return None;
        }
        words
            .iter()
            .skip(n + 1)
            .take(2)
            .find_map(|w| w.parse::<u32>().ok().filter(|n| (200..=999).contains(n)))
    })
}
fn requested_slots(text: &str) -> Result<Option<Vec<usize>>, String> {
    let residual = game_tools::without_preview_modifiers(text);
    let text = residual.as_str();
    let mentions_slots_only = |text: &str| {
        text.split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "only" | "только"))
    };
    if !mentions_slots_only(text) {
        return Ok(None);
    }
    // A phrase like «только не рейдж» excludes a discipline. The remaining
    // words still carry every item/slot restriction separately.
    let selection = alfe::resolve_build_terms(text);
    let text = selection.as_ref().map_or(text, |(_, terms)| terms.as_str());
    if !mentions_slots_only(text) {
        return Ok(None);
    }
    let mut slots = vec![];
    for (names, destinations) in [
        (&["weapon", "оруж"][..], &[7, 8][..]),
        (&["helmet", "шлем"][..], &[0][..]),
        (&["chest", "нагруд"][..], &[2][..]),
        (&["implant", "имплант"][..], &[10, 11][..]),
        (&["relic", "реликв"][..], &[12, 13][..]),
    ] {
        if has_any(text, names) {
            slots.extend_from_slice(destinations);
        }
    }
    if slots.is_empty() {
        return Err("Clarify the requested equipment slots".into());
    }
    slots.sort_unstable();
    slots.dedup();
    Ok(Some(slots))
}

#[cfg(test)]
mod preview_slot_tests {
    use super::*;

    #[test]
    fn preview_only_does_not_request_equipment_slots() {
        for text in [
            "посоветуй билд на джагу в венге. хочу только посмотреть результат, ничего не надевай и не сохраняй",
            "build vengeance, only preview",
            "собери vengeance, только посмотреть",
        ] {
            assert_eq!(requested_slots(text).unwrap(), None, "{text}");
        }
        for (text, expected) in [
            ("build vengeance only helmets, just preview", vec![0]),
            ("собери венгу только оружие, только посмотреть", vec![7, 8]),
            (
                "build vengeance only helmets and relics, only preview",
                vec![0, 12, 13],
            ),
        ] {
            assert_eq!(requested_slots(text).unwrap(), Some(expected), "{text}");
        }
        assert!(requested_slots("build vengeance only mystery slots").is_err());
    }
}
