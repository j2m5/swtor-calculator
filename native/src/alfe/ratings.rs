//! Explicit build ratings and the remaining text for conservative grounding.
use super::game_tools::constraints::{self, Constraints};
use std::sync::LazyLock;
use swtor_core::Catalog;
#[path = "ratings/split.rs"]
mod split;

pub(super) struct Ratings {
    pub gear: Option<u32>,
    pub kalikoran_family: Option<&'static str>,
    pub augment: Option<u32>,
    /// An explicitly named series can require a concrete catalog rating choice.
    pub augment_options: Vec<u32>,
    split: Option<[u32; 2]>,
    pub residual: String,
}

impl Ratings {
    pub(super) fn unresolved(text: String) -> Self {
        Self {
            gear: None,
            kalikoran_family: None,
            augment: None,
            augment_options: vec![],
            split: None,
            residual: text,
        }
    }
    pub(super) fn family_note(
        &self,
        profile: &swtor_core::alfe::Discipline,
        russian: bool,
    ) -> Option<String> {
        incompatible_family(self.kalikoran_family, profile, russian)
    }

    pub(super) fn augment_policy(&self) -> Option<swtor_core::alfe::Augments> {
        self.split
            .map(swtor_core::alfe::Augments::Split)
            .or_else(|| self.augment.map(swtor_core::alfe::Augments::Rating))
    }
}

pub(super) fn incompatible_family(named: Option<&str>, profile: &swtor_core::alfe::Discipline, russian: bool) -> Option<String> {
    let allowed = profile.kalikoran_armor_families();
    let requested = named.filter(|name| !allowed.contains(name))?;
    let choices = allowed.join(", ");
    Some(if russian {
        format!("Для {} доступны {choices}. В запросе указан {requested}. Какой комплект использовать?", profile.name)
    } else {
        format!("{} can use {choices}. You requested {requested}. Which set should I use?", profile.name)
    })
}

pub(super) struct BuildUpdate {
    ratings: Ratings,
    guild_or_gcd: Option<Constraints>,
}

impl BuildUpdate {
    pub fn from_prompt(followup: &str) -> Option<Self> {
        let modifiers = constraints::parse_partial(followup).ok()?;
        let ratings = parse(&modifiers.residual).ok()?;
        let guild_or_gcd = if modifiers.gcd.is_some() || modifiers.guild.is_some() || modifiers.lightning_alacrity.is_some() {
            if !rebuild_command(&ratings.residual) {
                return None;
            }
            Some(modifiers)
        } else {
            if (ratings.gear.is_none() && ratings.augment_policy().is_none())
                || !(rating_update(&ratings.residual)
                    || (ratings.split.is_some() && rebuild_command(&ratings.residual)))
            {
                return None;
            }
            None
        };
        Some(Self {
            ratings,
            guild_or_gcd,
        })
    }

    pub fn changes_guild_or_gcd(&self) -> bool {
        self.guild_or_gcd.is_some()
    }

    pub fn apply_to(&self, original: &str) -> Option<String> {
        let order;
        let original = if let Some(modifiers) = &self.guild_or_gcd {
            order = modifiers.replace_on(original)?;
            order.as_str()
        } else {
            original
        };
        merge_ratings(original, &self.ratings)
    }
}

/// Modifiers have already been consumed. Only an explicit rebuild and its connecting words may remain.
fn rebuild_command(residual: &str) -> bool {
    let tokens: Vec<_> = residual
        .split_whitespace()
        .filter(|w| !matches!(*w, "," | "." | "!"))
        .collect();
    let rest = match tokens.as_slice() {
        ["давай" | "давайте" | "please" | "пожалуйста", rest @ ..] => rest,
        ["let's" | "let’s", rest @ ..] | ["let", "us", rest @ ..] => rest,
        rest => rest,
    };
    let rest = match rest {
        ["еще", "раз", rest @ ..] | ["еще" | "снова" | "теперь", rest @ ..] => {
            rest
        }
        rest => rest,
    };
    let [verb, tail @ ..] = rest else {
        return false;
    };
    matches!(
        *verb,
        "пересобери"
            | "пересоберите"
            | "пересобрать"
            | "пересоберем"
            | "собери"
            | "rebuild"
            | "build"
            | "assemble"
    ) && tail.iter().all(|w| {
        matches!(
            *w,
            "билд"
                | "шмот"
                | "комплект"
                | "его"
                | "текущий"
                | "этот"
                | "под"
                | "на"
                | "с"
                | "со"
                | "и"
                | "чтобы"
                | "был"
                | "было"
                | "получить"
                | "it"
                | "my"
                | "this"
                | "the"
                | "build"
                | "gear"
                | "with"
                | "for"
                | "to"
                | "a"
                | "an"
                | "using"
                | "and"
                | "at"
                | "target"
                | "targeting"
                | "get"
                | "please"
        )
    })
}

#[cfg(test)]
fn merge_followup(original: &str, followup: &str) -> Option<String> {
    BuildUpdate::from_prompt(followup)?.apply_to(original)
}

fn merge_ratings(original: &str, update: &Ratings) -> Option<String> {
    let previous = parse(original).ok()?;
    let policy = update
        .augment_policy()
        .or_else(|| previous.augment_policy());
    let mut residual = previous.residual;
    if update.augment_policy().is_some() {
        let tokens: Vec<_> = residual.split_whitespace().collect();
        let mut keep = vec![true; tokens.len()];
        for i in 0..tokens.len().saturating_sub(1) {
            if matches!(tokens[i], "no" | "without" | "без") && augment(tokens[i + 1]) {
                keep[i..=i + 1].fill(false);
                if i > 0 && matches!(tokens[i - 1], "with" | "and" | "с" | "и") {
                    keep[i - 1] = false;
                }
            }
        }
        residual = tokens
            .iter()
            .zip(keep)
            .filter_map(|(token, keep)| keep.then_some(*token))
            .collect::<Vec<_>>()
            .join(" ");
    }
    if let Some(gear) = update.gear.or(previous.gear) {
        residual.push_str(&format!(", item rating {gear}"));
        if gear == 380 {
            if let Some(family) = update.kalikoran_family.or(previous.kalikoran_family) {
                residual.push_str(&format!(", Kalikoran {family}"));
            }
        }
    }
    match policy {
        Some(swtor_core::alfe::Augments::Rating(augment)) => {
            residual.push_str(&format!(", augment rating {augment}"))
        }
        Some(swtor_core::alfe::Augments::Split([first, second])) => {
            residual.push_str(&format!(", augments {first} and {second} in equal halves"))
        }
        _ => {}
    }
    Some(residual)
}

fn rating_update(residual: &str) -> bool {
    let tokens: Vec<_> = residual.trim_end_matches('!').split_whitespace().collect();
    let rest = match tokens.as_slice() {
        [] | ["на"] => return true,
        ["собери" | "пересобери" | "пересоберите" | "пересобрать" | "build" | "rebuild", rest @ ..] => {
            rest
        }
        _ => return false,
    };
    let rest = match rest {
        ["билд" | "шмот" | "его" | "комплект" | "it", rest @ ..] => rest,
        _ => rest,
    };
    matches!(rest, [] | ["на" | "под" | "to" | "using"])
}

fn kalikoran(word: &str) -> bool {
    matches!(word, "kalikoran" | "каликоран" | "каликоране" | "каликорана" | "каликораном")
}

fn family_name(word: &str) -> Option<&'static str> {
    match word {
        "decimator" => Some("Decimator"),
        "quickstrike" => Some("Quickstrike"),
        "lifebinder" => Some("Lifebinder"),
        "everguard" => Some("Everguard"),
        "guardkeeper" | "gatekeeper" => Some("Guardkeeper"),
        _ => None,
    }
}

/// In "Kalikoran Quickstrike set", the final word names the suit of gear.
pub(super) fn kalikoran_set_noun(before: &[&str]) -> bool {
    matches!(before, [.., brand] if kalikoran(brand))
        || matches!(before, [.., brand, family] if kalikoran(brand) && family_name(family).is_some())
}

fn kalikoran_phrase(tokens: &[&str]) -> Option<(usize, Option<&'static str>)> {
    let (brand, tail) = tokens.split_first()?;
    if !kalikoran(brand) {
        return None;
    }
    let family = tail.first().and_then(|word| family_name(word));
    let used = 1 + usize::from(family.is_some());
    match tokens.get(used).copied() {
        Some("gear" | "set" | "сет" | "комплект") => Some((used + 1, family)),
        None | Some(
            "," | "." | "!" | "?" | "и" | "или" | "с" | "без" | "для" | "на" | "рейтинг"
            | "рейтинга" | "and" | "or" | "with" | "without" | "for" | "at" | "rating",
        ) => Some((used, family)),
        // Full item titles must remain available for catalog name resolution.
        _ => None,
    }
}

pub(super) fn parse(text: &str) -> Result<Ratings, String> {
    parse_inner(text, None)
}

/// Dialogue parsing uses the caller's catalog and never selects a series maximum.
pub(super) fn parse_choices(text: &str, catalog: &Catalog) -> Result<Ratings, String> {
    parse_inner(text, Some(augment_tiers(catalog)))
}

fn parse_inner(text: &str, tiers: Option<Vec<(u32, u32)>>) -> Result<Ratings, String> {
    let normalized = text.to_lowercase().replace('ё', "е");
    let mut tokens = super::game_tools::constraints::tokenize(&normalized);
    for token in &mut tokens {
        if let Some(term) = swtor_core::alfe::equipment_alias(token) {
            *token = term;
        }
    }
    let mut result = Ratings {
        gear: None,
        kalikoran_family: None,
        augment: None,
        augment_options: vec![],
        split: None,
        residual: String::new(),
    };
    let mut removed = vec![false; tokens.len()];
    let no_augments = tokens.windows(2).any(|p| negation(p[0]) && augment(p[1]));
    let mut series = None;
    let mut i = 0;
    while i < tokens.len() {
        if let Some((length, family)) = kalikoran_phrase(&tokens[i..]) {
            let end = i + length;
            let start = match &tokens[..i] {
                [.., "in", "the"] => i - 2,
                [.., "in" | "the" | "в"] => i - 1,
                _ => i,
            };
            consume(&tokens, &mut removed, start, end)?;
            set_rating(&mut result.gear, 380)?;
            if let Some(family) = family {
                if result.kalikoran_family.is_some_and(|prior| prior != family) {
                    return Err("Conflicting Kalikoran sets".into());
                }
                result.kalikoran_family = Some(family);
            }
            i = end;
            continue;
        }
        let pair = if let Some(tiers) = &tiers {
            split::phrase_with(&tokens[i..], |value| {
                if value >= 100 { return Ok(value); }
                let matches: Vec<_> = tiers.iter().filter_map(|&(r,s)| (s == value).then_some(r)).collect();
                match matches.as_slice() {
                    [rating] => Ok(*rating),
                    _ => Err("Specify a concrete catalog rating for each half of the augments".into()),
                }
            })?
        } else {
            split::phrase(&tokens[i..])?
        };
        if let Some((pair, length)) = pair {
            if result.split.is_some_and(|previous| previous != pair) {
                return Err("Conflicting equal-half augment ratings".into());
            }
            let end = i + length;
            consume(&tokens, &mut removed, i, end)?;
            if i > 0 && tokens[i - 1] == "чтобы" {
                removed[i - 1] = true;
            }
            if matches!(&tokens[end..], ["and" | "и" | "or" | "или", next, rest @ ..] if augment_number(&[*next]).is_some() && !matches!(labels(rest), Some((false, _))))
            {
                return Err("Specify exactly two equal-half augment ratings".into());
            }
            result.split = Some(pair);
            i = end;
            continue;
        }
        if let Some((value, length)) = numbered_augment(&tokens[i..]) {
            let mut end = i + length;
            if value < 100 {
                set_rating(&mut series, value)?;
                if let Some((explicit, used)) = series_qualifier(&tokens[end..]) {
                    set_rating(&mut result.augment, explicit)?;
                    end += used;
                }
            } else {
                set_rating(&mut result.augment, value)?;
                if matches!(&tokens[end..], [label, rest @ ..] if rating(label) && !rest.first().is_some_and(|v| gear(v) || augment(v) || number(v).is_some()))
                {
                    end += 1;
                }
            }
            consume(&tokens, &mut removed, i, end)?;
            i = end;
            continue;
        }
        let before = number(tokens[i]);
        let label_start = i + usize::from(before.is_some());
        let label = labels(&tokens[label_start..]);
        if let Some((is_augment, length)) = label {
            let end = label_start + length;
            if !is_augment && i > 0 && stat(tokens[i - 1]) {
                i = end
                    + usize::from(
                        before.is_none() && tokens.get(end).is_some_and(|v| number(v).is_some()),
                    );
                continue;
            }
            let rating = before.or_else(|| tokens.get(end).and_then(|v| number(v)));
            if let Some(rating) = rating {
                let destination = if is_augment {
                    &mut result.augment
                } else {
                    &mut result.gear
                };
                set_rating(destination, rating)?;
                let finish = end + usize::from(before.is_none());
                consume(&tokens, &mut removed, i, finish)?;
                i = finish;
                continue;
            }
            let excluded = is_augment && i > 0 && negation(tokens[i - 1]);
            let bare_gear = length == 1 && gear(tokens[label_start]);
            let lowest = is_augment
                && length == 1
                && (0..i)
                    .any(|start| lowest_augment_phrase(&tokens[start..]) == Some(i + 1 - start))
                && !tokens
                    .get(end)
                    .is_some_and(|v| v.chars().any(|c| c.is_ascii_digit()));
            if !excluded && !bare_gear && !lowest {
                return Err("Clarify the explicit item or augment rating".into());
            }
        }
        i += 1;
    }
    if let Some(series) = series {
        if let Some(tiers) = &tiers {
            let choices: Vec<_> = tiers.iter().filter_map(|&(rating, tier)| {
                (tier == series && result.augment.is_none_or(|value| value == rating)).then_some(rating)
            }).collect();
            match choices.as_slice() {
                [] => return Err("No catalog augment matches the requested series and rating".into()),
                [rating] => result.augment = Some(*rating),
                _ => result.augment_options = choices,
            }
        } else {
            result.augment = Some(series_rating(series, result.augment)?);
        }
    }
    if result.split.is_some() && result.augment.is_some() {
        return Err("Conflicting single and equal-half augment ratings".into());
    }
    if split::intent(&tokens)
        && (result.split.is_none()
            || tokens
                .iter()
                .zip(&removed)
                .any(|(token, used)| !used && split::half_marker(token)))
    {
        return Err("Specify exactly two augment ratings in equal halves".into());
    }
    if no_augments && result.augment_policy().is_some() {
        return Err("The player both excluded augments and specified an augment rating".into());
    }
    result.residual = tokens
        .iter()
        .zip(removed)
        .filter_map(|(token, removed)| (!removed).then_some(*token))
        .collect::<Vec<_>>()
        .join(" ");
    result.residual = result
        .residual
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '.'))
        .to_string();
    Ok(result)
}

/// Recognizable incomplete equal-half requests need a rating clarification.
pub(super) fn split_error(text: &str) -> bool {
    let normalized = text.to_lowercase().replace('ё', "е");
    let tokens: Vec<_> = constraints::tokenize(&normalized)
        .into_iter()
        .map(|token| swtor_core::alfe::equipment_alias(token).unwrap_or(token))
        .collect();
    split::intent(&tokens) && parse(text).is_err()
}

pub(super) fn complete_split(original: &str, reply: &str) -> Option<String> {
    if !split_error(original) {
        return None;
    }
    let reply = reply.to_lowercase().replace('ё', "е");
    let reply = constraints::tokenize(&reply);
    let (first, used) = augment_number(&reply)?;
    let values = if used == reply.len() {
        vec![first]
    } else {
        let ["and" | "и", rest @ ..] = &reply[used..] else {
            return None;
        };
        let (second, used) = augment_number(rest)?;
        if used != rest.len() {
            return None;
        }
        vec![first, second]
    };
    let normalized = original.to_lowercase().replace('ё', "е");
    let tokens: Vec<_> = constraints::tokenize(&normalized)
        .into_iter()
        .map(|token| swtor_core::alfe::equipment_alias(token).unwrap_or(token))
        .collect();
    for start in 0..tokens.len() {
        if !augment(tokens[start]) && !split::half_marker(tokens[start]) {
            continue;
        }
        // Every supported clause is short; never scan across arbitrary prose.
        for end in (start + 1..=tokens.len().min(start + 32)).rev() {
            let Some([first, second]) = split::completion(&tokens[start..end], &values) else {
                continue;
            };
            let completed = format!(
                "{} augments {first} and {second} in equal halves {}",
                tokens[..start].join(" "),
                tokens[end..].join(" ")
            );
            if parse(&completed).is_ok() {
                return Some(completed.trim().to_string());
            }
        }
    }
    None
}

fn set_rating(current: &mut Option<u32>, value: u32) -> Result<(), String> {
    if current.is_some_and(|old| old != value) {
        return Err("Conflicting explicit ratings; clarify the order".into());
    }
    *current = Some(value);
    Ok(())
}

fn consume(tokens: &[&str], removed: &mut [bool], start: usize, end: usize) -> Result<(), String> {
    if start > 0 {
        let previous = tokens[start - 1];
        if negation(previous) || matches!(previous, "-" | "‑" | "–" | "/" | "or" | "или") {
            return Err("Clarify the exact rating constraint".into());
        }
        if matches!(previous, "with" | "and" | "с" | "и" | "под") {
            removed[start - 1] = true;
        }
    }
    if tokens
        .get(end)
        .is_some_and(|v| matches!(*v, "%" | "-" | "‑" | "–" | "/" | "or" | "или"))
    {
        return Err("Clarify the exact integer rating".into());
    }
    removed[start..end].fill(true);
    Ok(())
}

/// Covers both spellings of Russian ordinals, e.g. "86-ми" and "86ми".
fn augment_number(tokens: &[&str]) -> Option<(u32, usize)> {
    let token = *tokens.first()?;
    let suffix = token.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = token.strip_suffix(suffix)?;
    let value = digits.parse().ok()?;
    if !matches!((digits.len(), value), (2, 10..=99) | (3, 200..=999)) {
        return None;
    }
    let ordinal = |s: &str| {
        matches!(
            s,
            "е" | "ые" | "ми" | "ыми" | "х" | "ых" | "й" | "м" | "ым" | "го" | "ого"
        )
    };
    if suffix.is_empty() {
        if matches!(&tokens[1..], ["-" | "‑" | "–", ending, ..] if ordinal(ending)) {
            return Some((value, 3));
        }
    } else if !ordinal(suffix) {
        return None;
    }
    Some((value, 1))
}

fn numbered_augment(tokens: &[&str]) -> Option<(u32, usize)> {
    if augment(tokens.first()?) {
        let (value, used) = augment_number(&tokens[1..])?;
        Some((value, used + 1))
    } else {
        let (value, used) = augment_number(tokens)?;
        augment(tokens.get(used)?).then_some((value, used + 1))
    }
}

/// A rating immediately qualifying the series belongs to the augment.
/// A separate gear label, as in "86 augments 344 gear rating", stays intact.
fn series_qualifier(tokens: &[&str]) -> Option<(u32, usize)> {
    let parenthesized = tokens.starts_with(&["("]);
    let preposition = matches!(tokens, ["с" | "with", label, ..] if rating(label));
    let tail = &tokens[usize::from(parenthesized || preposition)..];
    let label_first = rating(tail.first()?);
    let (value, used) = augment_number(&tail[usize::from(label_first)..])?;
    if value < 200 {
        return None;
    }
    let length = if label_first {
        used + 1
    } else if matches!(&tail[used..], [label, rest @ ..] if rating(label) && !rest.first().is_some_and(|v| gear(v) || augment(v)))
    {
        used + 1
    } else if parenthesized {
        used
    } else {
        return None;
    };
    if parenthesized {
        (tail.get(length) == Some(&")")).then_some((value, length + 2))
    } else {
        Some((value, length + usize::from(preposition)))
    }
}

pub(super) fn augment_tiers(catalog: &Catalog) -> Vec<(u32, u32)> {
    let mut tiers: Vec<_> = catalog.items.iter()
        .filter(|item| !item.is_archived() && item.is_pve_augment())
        .filter_map(|item| {
            let (_, suffix) = item.name.rsplit_once("Augment ")?;
            Some((item.rating, suffix.parse().ok()?))
        }).collect();
    tiers.sort_unstable();
    tiers.dedup();
    tiers
}

pub(super) fn catalog_overview(catalog: &Catalog, russian: bool, pvp_only: bool) -> String {
    let pve = augment_tiers(catalog).into_iter()
        .map(|(rating, series)| format!("{rating} ({series})"))
        .collect::<Vec<_>>().join(", ");
    let pvp = catalog.items.iter().filter(|item| !item.is_archived() && item.is_pvp_augment())
        .map(|item| item.rating).collect::<std::collections::BTreeSet<_>>()
        .into_iter().map(|rating| rating.to_string()).collect::<Vec<_>>().join(", ");
    let pve_line = if russian {
        format!("PvE (рейтинг и серия) — {pve}.")
    } else {
        format!("PvE (rating and series) — {pve}.")
    };
    if pvp.is_empty() {
        return pve_line;
    }
    let pvp_line = if russian {
        format!("PvP — {pvp}. Аугменты Combative с Expertise можно купить у торговца и установить вручную.")
    } else {
        format!("PvP — {pvp}. Combative augments with Expertise are available at the vendor for manual installation.")
    };
    if pvp_only { pvp_line } else { format!("{pve_line}\n{pvp_line}") }
}

fn series_rating(series: u32, explicit: Option<u32>) -> Result<u32, String> {
    static TIERS: LazyLock<Vec<(u32, u32)>> = LazyLock::new(|| augment_tiers(&Catalog::load()));
    TIERS
        .iter()
        .filter(|(_, tier)| *tier == series)
        .map(|(rating, _)| *rating)
        .filter(|rating| explicit.is_none_or(|value| value == *rating))
        .max()
        .ok_or_else(|| "No catalog augment matches the requested series and rating".into())
}

/// Qualitative default requests are not incomplete numeric rating labels.
/// Keep the phrase in the residual so conservative grounding must consume it.
pub(super) fn lowest_augment_phrase(tokens: &[&str]) -> Option<usize> {
    let length = match tokens {
        ["самыми", "простыми", noun, ..] if augment(noun) => 3,
        ["самые", "простые", noun, ..] if augment(noun) => 3,
        ["the", "simplest" | "lowest" | "cheapest", noun, ..] if augment(noun) => 3,
        ["простыми" | "простые" | "базовыми" | "базовые" | "simplest" | "lowest" | "basic"
        | "cheapest", noun, ..]
            if augment(noun) =>
        {
            2
        }
        _ => return None,
    };
    Some(length)
}

fn number(token: &str) -> Option<u32> {
    token.parse().ok().filter(|n| (200..=999).contains(n))
}
pub(super) fn augment(token: &str) -> bool {
    matches!(
        token,
        "augment"
            | "augments"
            | "аугмент"
            | "аугменты"
            | "аугмента"
            | "аугменту"
            | "аугменте"
            | "аугментом"
            | "аугментов"
            | "аугментам"
            | "аугментами"
            | "аугментах"
            | "аугм"
    )
}
fn rating(token: &str) -> bool {
    matches!(token, "rating" | "рейтинг" | "рейтингом" | "рейтинга")
}
fn gear(token: &str) -> bool {
    matches!(token, "gear" | "экипировка" | "экипировки" | "экипировкой")
}
fn negation(token: &str) -> bool {
    matches!(token, "no" | "without" | "без" | "not" | "не")
}
fn stat(token: &str) -> bool {
    [
        "accuracy",
        "alacrity",
        "алакрити",
        "critical",
        "shield",
        "absorb",
        "точност",
        "скорост",
        "крит",
        "щит",
        "поглощ",
    ]
    .iter()
    .any(|label| token.starts_with(label))
}
fn labels(tokens: &[&str]) -> Option<(bool, usize)> {
    let first = *tokens.first()?;
    if augment(first) {
        let length = match &tokens[1..] {
            ["с" | "with", label, ..] if rating(label) => 3,
            [label, ..] if rating(label) => 2,
            _ => 1,
        };
        Some((true, length))
    } else if gear(first) || first == "item" {
        if tokens.get(1).is_some_and(|v| rating(v)) {
            Some((false, 2))
        } else if gear(first) {
            Some((false, 1))
        } else {
            None
        }
    } else if rating(first) {
        if tokens.get(1).is_some_and(|v| augment(v)) {
            Some((true, 2))
        } else if tokens.get(1).is_some_and(|v| gear(v)) {
            Some((false, 2))
        } else {
            Some((false, 1))
        }
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_half_augments_ground_in_both_languages() {
        use crate::alfe::{game_tools, ChatMessage};
        for phrase in [
            "с аугментами 300 и 318 пополам",
            "с аугментами 318 и 300 пополам",
            "чтобы половина аугов была 300 другая половина 318",
            "with half the augments at 300 and the other half at 318",
            "with augments 318 and 300 in equal halves",
            "with half 77 augments and half 86 augments",
            "with half of the augments at 318, and the other half at 300",
            "с 77 и 86 аугментами пополам",
            "с половиной аугментов 300 и другой половиной 318",
            "чтобы половина аугов 300, остальные 318",
            "with half the augments at 300 and the rest at 318",
            "с аугментами 300/318 пополам",
            "with augments 300/318 in equal halves",
            "with augments split evenly between 300 and 318",
            "with augments split equally between 318 and 300",
        ] {
            let text = format!("Build Arsenal {phrase}");
            let conversation = [ChatMessage {
                role: "user".into(),
                content: text.clone(),
            }];
            let request = game_tools::grounded_build(&conversation).expect(&text);
            assert_eq!(
                serde_json::to_value(request.augments).unwrap(),
                serde_json::json!({"split": [300,318]}),
                "{text}"
            );
        }
    }

    #[test]
    fn equal_half_followups_replace_and_preserve_the_applied_order() {
        use crate::alfe::{game_tools, ChatMessage};
        let mut history = vec![ChatMessage {
            role: "user".into(),
            content: "Собери билд для Arsenal".into(),
        }];
        for (followup, expected) in [
            ("пересобери под 318 ауги", serde_json::json!({"rating":318})),
            (
                "пересобери чтобы половина аугов была 300 другая половина 318",
                serde_json::json!({"split":[300,318]}),
            ),
            (
                "Пересобери под гильдбаф на крит",
                serde_json::json!({"split":[300,318]}),
            ),
            ("пересобери под 300 ауги", serde_json::json!({"rating":300})),
            (
                "please rebuild with augments split evenly between 300 and 318",
                serde_json::json!({"split":[300,318]}),
            ),
            (
                "давай пересоберем, чтобы половина аугов была 318 другая половина 300",
                serde_json::json!({"split":[300,318]}),
            ),
        ] {
            history.push(ChatMessage { role: "assistant".into(), content: "Built.\n[Calculator results] [{\"tool\":\"prepare_requested_build\",\"result\":[{\"action\":\"assemble\"}]}]".into() });
            history.push(ChatMessage {
                role: "user".into(),
                content: followup.into(),
            });
            let request = game_tools::grounded_build(&history).expect(followup);
            assert_eq!(
                serde_json::to_value(request.augments).unwrap(),
                expected,
                "{followup}"
            );
        }
        let merged = merge_followup(
            "Build Arsenal only weapons item rating 344 without augments, unknown restriction 123",
            "300 and 318 augments in equal halves",
        )
        .expect("split update");
        assert!(merged.contains("only weapons"));
        assert!(merged.contains("unknown restriction 123"));
        assert_eq!(parse(&merged).unwrap().gear, Some(344));
    }

    #[test]
    fn equal_half_requests_reject_conflicts_and_preserve_action_limits() {
        use crate::alfe::{game_tools, ChatMessage};
        for phrase in [
            "without augments and augments 300 and 318 in equal halves",
            "augments 300 and 318 in equal halves and augment rating 318",
            "augments 300 or 318 in equal halves",
            "augments 300 and 300 in equal halves",
            "half 88 augments and half 86 augments",
            "augments 300 and 318 in equal halves and 310",
            "half the augments at 300 and the other half at 318 and half at 286",
            "augments 300/318",
            "augments split evenly between 300 or 318",
            "augments split equally between 300 and 318 and 286",
        ] {
            assert!(parse(phrase).is_err(), "{phrase}");
        }
        for text in [
            "Build Arsenal with half the augments at 300 and the other half at 318, unknown restriction",
            "Should I build Arsenal with half the augments at 300 and the other half at 318?",
            "Don't build Arsenal with half the augments at 300 and the other half at 318",
        ] {
            let history = [ChatMessage { role: "user".into(), content: text.into() }];
            assert!(game_tools::grounded_build(&history).is_none(), "{text}");
        }
        for followup in [
            "please rebuild with augments split evenly between 300 and 318?",
            "please rebuild with augments split evenly between 300 and 318 only helmet",
            "давай пересоберем, чтобы половина аугов была 300 другая половина 318, но не покупай",
        ] {
            assert!(merge_followup("Build Arsenal", followup).is_none(), "{followup}");
        }
    }

    #[test]
    fn equal_half_parser_keeps_gear_stats_and_incomplete_intent_distinct() {
        let ratings = parse("Build Arsenal item rating 344 with augments 318 and 300 in equal halves, accuracy rating 300, unknown restriction 123").unwrap();
        assert_eq!(ratings.gear, Some(344));
        assert_eq!(
            serde_json::to_value(ratings.augment_policy()).unwrap(),
            serde_json::json!({"split":[300,318]})
        );
        assert!(ratings.residual.contains("accuracy rating 300"));
        assert!(ratings.residual.contains("unknown restriction 123"));
        assert_eq!(
            parse("Build Arsenal augments 300 and 318 in equal halves and 344 gear rating")
                .unwrap()
                .gear,
            Some(344)
        );
        for text in [
            "половина аугов 300 другая половина",
            "augments 300 or 318 in equal halves",
            "without augments, half 300 augments and half 318 augments",
            "half 300 augments and half 318 augments and half 286 augments",
            "augments split evenly between 300 and",
        ] {
            assert!(split_error(text), "{text}");
        }
        for text in [
            "Build Arsenal",
            "What are augments?",
            "augment rating 318",
            "half 300 augments and half 318 augments",
        ] {
            assert!(!split_error(text), "{text}");
        }
    }

    #[test]
    fn equal_half_clarification_completes_only_bounded_missing_grade_clauses() {
        for (original, reply) in [
            (
                "Собери билд для Arsenal чтобы половина аугов была 300 другая половина",
                "318",
            ),
            (
                "Build Arsenal with half the augments at 300 and the other half at",
                "318",
            ),
            (
                "Build Arsenal only weapons item rating 344 with augments in equal halves",
                "300 and 318",
            ),
            ("Собери билд для Arsenal с аугментами пополам", "300 и 318"),
            ("Build Arsenal with augments split evenly between", "300 and 318"),
        ] {
            let completed = complete_split(original, reply).expect(original);
            assert_eq!(
                serde_json::to_value(parse(&completed).unwrap().augment_policy()).unwrap(),
                serde_json::json!({"split":[300,318]})
            );
            assert!(completed.contains("arsenal"));
            if original.contains("only weapons") {
                assert!(completed.contains("only weapons"));
                assert_eq!(parse(&completed).unwrap().gear, Some(344));
            }
        }
        for reply in [
            "318 and buy it",
            "300 or 318",
            "318, only helmet",
            "300 and 318 and 286",
            "300 and 300",
        ] {
            assert!(
                complete_split("Build Arsenal with augments in equal halves", reply).is_none(),
                "{reply}"
            );
        }
        assert!(complete_split("Build Arsenal with augment rating 300", "318").is_none());
        assert!(complete_split(
            "Build Arsenal without augments with half the augments at 300 and the other half at",
            "318"
        )
        .is_none());
        let completed = complete_split(
            "Don't build Arsenal with half the augments at 300 and the other half at",
            "318",
        )
        .unwrap();
        assert!(completed.contains("don't build"));
    }

    #[test]
    fn augment_series_and_item_ratings_bind_to_the_augment() {
        for (text, expected) in [
            ("с аугментами 318 рейтинга", 318),
            ("с 86-ми аугментами", 318),
            ("на 86-е аугменты", 318),
            ("с аугментами 86", 318),
            ("with 86 augments", 318),
            ("с 74-ми аугментами", 286),
            ("with Augment 77", 300),
            ("с 86-ми аугментами 318 рейтинга", 318),
            ("с 86-ми аугментами 310 рейтинга", 310),
            ("with augment 86, augment rating 302", 302),
        ] {
            let result = parse(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!(result.augment, Some(expected), "{text}");
            assert_eq!(result.gear, None, "{text}");
            assert!(
                result.residual.trim_matches([' ', ',', '.']).is_empty() || result.residual == "на",
                "{text}: {}",
                result.residual
            );
        }
        let both = parse("с аугментами 318 рейтинга и экипировкой 344").unwrap();
        assert_eq!((both.gear, both.augment), (Some(344), Some(318)));
        for text in [
            "augment rating 86",
            "item rating 86",
            "88-е аугменты",
            "без 86-х аугментов",
            "86-е аугменты 286 рейтинга",
            "augment 74 or 86",
            "86-90 аугменты",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn adjacent_augment_ratings_preserve_a_separate_gear_rating() {
        for text in [
            "с 86-ми аугментами рейтинг 310",
            "с 86-ми аугментами с рейтингом 310",
            "with Augment 86 rating 310",
            "с 86-ми аугментами (310 рейтинга)",
            "с аугментами с рейтингом 310",
            "с аугментами 310-го рейтинга",
            "с 310-ми аугментами",
            "310 augment rating",
        ] {
            let result = parse(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!((result.augment, result.gear), (Some(310), None), "{text}");
            assert!(result.residual.is_empty(), "{text}: {}", result.residual);
        }
        for text in [
            "86-е аугменты 344 рейтинга экипировки",
            "86 augments 344 gear rating",
            "Augment 86 item rating 344",
        ] {
            let result = parse(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!(
                (result.augment, result.gear),
                (Some(318), Some(344)),
                "{text}"
            );
        }
    }

    #[test]
    fn augment_rebuild_keeps_the_last_applied_order_and_its_other_constraints() {
        use crate::alfe::{game_tools, ChatMessage};
        use swtor_core::alfe::{Augments, GuildBonus};
        let original = "собери шмот на снайпера инженера только оружие без аугментов с Zeal";
        let mut history = vec![ChatMessage {
            role: "user".into(),
            content: original.into(),
        }];
        assert!(game_tools::grounded_build(&history).is_some(), "{original}");
        for (tool, facts, allowed) in [
            ("prepare_requested_build", "[]", true),
            ("prepare_actions", r#"[{"action":"assemble"}]"#, true),
            (
                "prepare_actions",
                r#"[{"action":"assemble"},{"action":"buy"}]"#,
                false,
            ),
            ("prepare_actions", r#"[{"action":"install"}]"#, false),
            (
                "simulate_requested_build",
                r#"[{"action":"assemble"}]"#,
                false,
            ),
        ] {
            history.truncate(1);
            history.push(ChatMessage {
                role: "assistant".into(),
                content: format!(
                    "Готово.\n[Calculator results] [{{\"tool\":\"{tool}\",\"result\":{facts}}}]"
                ),
            });
            history.push(ChatMessage {
                role: "user".into(),
                content: "пересобери билд с 86-ми аугментами".into(),
            });
            let request = game_tools::grounded_build(&history);
            assert_eq!(request.is_some(), allowed, "{tool}: {facts}");
            if let Some(request) = request {
                assert_eq!(request.discipline, "Engineering/Saboteur");
                assert_eq!(request.augments, Augments::Rating(318));
                assert_eq!(request.guild, Some(GuildBonus::Alacrity));
                assert_eq!(request.slots, Some(vec![7, 8]));
            }
        }
        for reply in [
            "не пересобирай с 86-ми аугментами",
            "пересобери с 86-ми аугментами?",
            "сколько стоят 86-е аугменты",
            "пересобери с 86-ми аугментами только шлем",
        ] {
            assert!(merge_followup(original, reply).is_none(), "{reply}");
        }
    }

    #[test]
    fn guild_revisions_replace_only_the_requested_fields_in_either_language() {
        use crate::alfe::{game_tools, ChatMessage};
        use swtor_core::alfe::{Augments, GcdTarget, GuildBonus};
        let original = "Build Arsenal only weapons with Zeal, GCD 1.4 and 318 augments";
        for (text, guild, gcd, augment) in [
            ("Rebuild it for the alacrity guild buff and a 1.4s GCD", GuildBonus::Alacrity, GcdTarget::Standard, 318),
            ("Rebuild it for a 1.3s GCD", GuildBonus::Alacrity, GcdTarget::Fast, 318),
            ("Пересобери под гильдбаф на крит", GuildBonus::Fortune, GcdTarget::Standard, 318),
            ("Пересобери без гильдбафа с 300 аугментами", GuildBonus::None, GcdTarget::Standard, 300),
        ] {
            let merged = merge_followup(original, text).expect(text);
            let history = [ChatMessage { role: "user".into(), content: merged }];
            let request = game_tools::grounded_build(&history).expect(text);
            assert_eq!(request.guild, Some(guild), "{text}");
            assert_eq!(request.gcd, Some(gcd), "{text}");
            assert_eq!(request.augments, Augments::Rating(augment), "{text}");
            assert_eq!(request.slots, Some(vec![7, 8]), "{text}");
        }
        for text in [
            "Сколько алакрити нужно для ГКД 1,4 с Zeal?",
            "Что будет, если пересоберем под гильдбаф на алакрити?",
            "Не пересобирай с Zeal", "Rebuild with Zeal, preview only",
            "Rebuild with Zeal if it improves my damage", "Rebuild with Zeal but keep my helmet",
        ] {
            assert!(merge_followup(original, text).is_none(), "{text}");
        }
    }

    #[test]
    fn rebuild_preserves_english_negations_and_their_permissions() {
        use crate::alfe::{game_tools, ChatMessage};
        for (restriction, denied) in [("don't buy anything", "buy"), ("don't save it", "save"), ("don’t buy anything", "buy")] {
            let original = format!("Build Arsenal, {restriction}");
            let history = vec![
                ChatMessage { role: "user".into(), content: original },
                ChatMessage { role: "assistant".into(), content: "Built.\n[Calculator results] [{\"tool\":\"prepare_requested_build\",\"result\":[{\"action\":\"assemble\"}]}]".into() },
                ChatMessage { role: "user".into(), content: "Rebuild with Zeal".into() },
            ];
            let text = game_tools::request_text(&history);
            assert!(text.contains(&restriction.replace('’', "'")), "{text}");
            let scope = game_tools::Scope::from_conversation(&history);
            assert!(!scope.save && !scope.allowed.contains(denied), "{text}");
        }
    }

    #[test]
    fn qualitative_lowest_augments_do_not_invent_a_numeric_rating() {
        for text in [
            "Собери с нуля билд на ПТ танка с самыми простыми аугментами.",
            "Build Shield Tech from scratch with the simplest augments",
            "Build Shield Tech with lowest augments",
            "Build Shield Tech with basic augments",
        ] {
            let result = parse(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!(result.augment, None, "{text}");
            assert!(result.residual.contains("аугмент") || result.residual.contains("augments"));
        }
        for text in [
            "augment rating",
            "basic augments rating",
            "simplest augments 100",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn rating_only_followup_replaces_fields_and_retains_other_constraints() {
        use crate::alfe::{game_tools, ChatMessage};
        for (original, followup, gear, augment) in [
            (
                "Build Arsenal only weapons with item rating 344 and augment rating 300",
                "310 аугменты",
                Some(344),
                Some(310),
            ),
            (
                "Build Arsenal only weapons with item rating 344 and augment rating 300",
                "340 рейтинг",
                Some(340),
                Some(300),
            ),
            (
                "Build Arsenal only weapons with item rating 344 and augment rating 300",
                "310 аугменты, 340 рейтинг",
                Some(340),
                Some(310),
            ),
            (
                "Build Arsenal only weapons без аугментов",
                "300 аугменты",
                None,
                Some(300),
            ),
            (
                "Build Arsenal only weapons 300 аугменты",
                "310 аугменты",
                None,
                Some(310),
            ),
        ] {
            let conversation = vec![ChatMessage { role: "user".into(), content: original.into() }, ChatMessage { role: "assistant".into(), content: "Build assembled.\n[Calculator results] [{\"tool\":\"prepare_requested_build\"}]".into() }, ChatMessage { role: "user".into(), content: followup.into() }];
            let merged = game_tools::request_text(&conversation);
            let ratings =
                parse(&merged).unwrap_or_else(|e| panic!("{original} / {followup}: {e}: {merged}"));
            assert_eq!(ratings.gear, gear);
            assert_eq!(ratings.augment, augment);
            let request = game_tools::grounded_build(&conversation).expect(&merged);
            assert_eq!(request.slots, Some(vec![7, 8]));
        }
    }

    #[test]
    fn sentence_final_period_is_not_a_decimal_rating() {
        let ratings = parse("Build Arsenal with item rating 344 and augment rating 300.").unwrap();
        assert_eq!(ratings.gear, Some(344));
        assert_eq!(ratings.augment, Some(300));
        assert!(parse("item rating 344.5").is_err());
        for (text, gear, augment) in [
            ("310 аугменты.", None, Some(310)),
            ("344 рейтинг.", Some(344), None),
            ("344 item rating. 300 augments.", Some(344), Some(300)),
        ] {
            let ratings = parse(text).unwrap();
            assert_eq!(ratings.gear, gear);
            assert_eq!(ratings.augment, augment);
            assert!(ratings.residual.is_empty(), "{text}: {}", ratings.residual);
        }
        assert!(parse("item rating. 344").is_err());
    }

    #[test]
    fn merging_preserves_unknowns_stat_numbers_and_unmodified_augment_exclusion() {
        let merged = merge_followup("Build Arsenal only weapons without augments, accuracy 110 %, alacrity 2000, red stim, without guild bonus, unknown restriction 123", "300 augments").unwrap();
        let parsed = parse(&merged).unwrap();
        assert_eq!(parsed.augment, Some(300));
        for constraint in [
            "only weapons",
            "accuracy 110 %",
            "alacrity 2000",
            "red stim",
            "without guild bonus",
            "unknown restriction 123",
        ] {
            assert!(parsed.residual.contains(constraint), "{merged}");
        }
        assert!(!parsed.residual.contains("without augments"));
        let merged =
            merge_followup("Build Arsenal only weapons without augments", "344 rating").unwrap();
        assert!(parse(&merged)
            .unwrap()
            .residual
            .contains("without augments"));
        assert!(merge_followup(
            "Build Arsenal item rating 344",
            "300 augments and unknown restriction"
        )
        .is_none());
        assert!(merge_followup(
            "Build Arsenal item rating 344 and item rating 340",
            "300 augments"
        )
        .is_none());
    }

    #[test]
    fn binds_each_number_to_its_own_rating_label() {
        for text in [
            "300 аугменты, 344 рейтинг",
            "аугменты 300, рейтинг 344",
            "300 augments, 344 item rating",
            "augment rating 300, item rating 344",
            "item rating 344 and augment rating 300",
            "с рейтингом 344 и аугментами 300",
            "рейтинг аугментов 300, рейтинг экипировки 344",
        ] {
            let result = parse(text).unwrap();
            assert_eq!(result.gear, Some(344), "{text}");
            assert_eq!(result.augment, Some(300), "{text}");
            assert!(
                result.residual.trim().is_empty(),
                "{text}: {}",
                result.residual
            );
        }
    }

    #[test]
    fn preserves_unrelated_numbers_restrictions_and_negation() {
        let result = parse("Build Vengeance with item rating 344 and augment rating 300, accuracy 110 %, alacrity 2000, red stim, without guild bonus").unwrap();
        assert_eq!(result.gear, Some(344));
        assert_eq!(result.augment, Some(300));
        assert!(result.residual.contains("accuracy 110 %"));
        assert!(result.residual.contains("alacrity 2000"));
        assert!(result.residual.contains("without guild bonus"));
        assert_eq!(parse("Build Vengeance 380").unwrap().gear, None);
        assert!(parse("Build Vengeance 380")
            .unwrap()
            .residual
            .contains("380"));
        assert!(parse("без аугментов")
            .unwrap()
            .residual
            .contains("без аугментов"));
    }

    #[test]
    fn rejects_conflicts_malformed_and_cross_clause_ratings() {
        for text in [
            "300 аугменты, 344 рейтинг, рейтинг 340",
            "без аугментов, аугменты 300",
            "without augments and augment rating 300",
            "item rating 344.5",
            "rating -344",
            "rating 100",
            "augment rating, 300",
            "augments, accuracy 300",
            "rating accuracy 344",
            "item rating 344%",
            "rating 344-348",
            "rating 344 or 348",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn grounds_and_validates_number_before_rating_builds() {
        use crate::alfe::{game_tools, validation::OrderValidation, ChatMessage};
        use swtor_core::{
            alfe::{Augments, GameAction},
            Catalog, Character,
        };
        for text in [
            "Build Vengeance 300 аугменты, 344 рейтинг",
            "Build Vengeance with item rating 344 and augment rating 300",
        ] {
            let conversation = vec![ChatMessage {
                role: "user".into(),
                content: text.into(),
            }];
            let request = game_tools::grounded_build(&conversation).expect(text);
            assert_eq!(request.rating, Some(344));
            assert_eq!(request.augments, Augments::Rating(300));
            let validation = OrderValidation::new(&conversation);
            validation
                .check(
                    &[GameAction::Assemble { request }],
                    &[],
                    &Character::default(),
                    &Catalog::load(),
                )
                .unwrap();
        }
    }

    #[test]
    fn stat_ratings_are_not_item_ratings() {
        for text in [
            "accuracy rating 344",
            "alacrity rating 300",
            "точность рейтинг 344",
        ] {
            assert_eq!(parse(text).unwrap().gear, None, "{text}");
        }
        let result = parse("accuracy rating 344 augments 300").unwrap();
        assert_eq!(result.gear, None);
        assert_eq!(result.augment, Some(300));
    }
}
