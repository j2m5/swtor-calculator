//! Explicit GCD and guild modifiers. Unrecognized text remains available to
//! the conservative build parser and the model's clarification loop.
use swtor_core::alfe::{GcdTarget, GuildBonus, LightningAlacrity};

pub(crate) struct Constraints {
    pub gcd: Option<GcdTarget>,
    pub guild: Option<GuildBonus>,
    pub lightning_alacrity: Option<LightningAlacrity>,
    pub residual: String,
}

pub(crate) fn parse(text: &str) -> Result<Constraints, String> {
    parse_partial(text)
}

/// A follow-up can inherit Zeal from the previous order. Validate the pair after merging.
pub(in crate::alfe) fn parse_partial(text: &str) -> Result<Constraints, String> {
    let normalized = text.to_lowercase().replace('ё', "е");
    let tokens = tokenize(&normalized);
    parse_tokens(&tokens)
}

impl Constraints {
    pub(in crate::alfe) fn replace_on(&self, original: &str) -> Option<String> {
        let previous = parse_partial(original).ok()?;
        let mut order = previous.residual;
        if let Some(guild) = self.guild.or(previous.guild) {
            order.push_str(match guild {
                GuildBonus::Alacrity => " with Zeal",
                GuildBonus::Fortune => " with Fortune",
                GuildBonus::None => " without guild bonus",
            });
        }
        if let Some(gcd) = self.gcd.or(previous.gcd) {
            order.push_str(match gcd {
                GcdTarget::Fast => " GCD 1.3",
                GcdTarget::Standard => " GCD 1.4",
            });
        }
        append_lightning(&mut order, self.lightning_alacrity.or(previous.lightning_alacrity));
        Some(order)
    }
}

pub(in crate::alfe) fn tokenize(normalized: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start = None;
    for (offset, ch) in normalized.char_indices() {
        let decimal = matches!(ch, '.' | ',')
            && normalized[..offset]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_digit())
            && normalized[offset + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit());
        let apostrophe = matches!(ch, '\'' | '’' | '‘')
            && start.is_some()
            && normalized[offset + ch.len_utf8()..].starts_with(char::is_alphanumeric);
        if ch.is_alphanumeric() || decimal || apostrophe {
            start.get_or_insert(offset);
        } else {
            if let Some(begin) = start.take() {
                tokens.push(&normalized[begin..offset]);
            }
            if !ch.is_whitespace() {
                tokens.push(&normalized[offset..offset + ch.len_utf8()]);
            }
        }
    }
    if let Some(begin) = start {
        tokens.push(&normalized[begin..]);
    }
    tokens
}

fn parse_tokens(tokens: &[&str]) -> Result<Constraints, String> {
    let mut result = Constraints {
        gcd: None,
        guild: None,
        lightning_alacrity: None,
        residual: String::new(),
    };
    let mut removed = vec![false; tokens.len()];
    result.lightning_alacrity = lightning_choice(tokens, &mut removed)?;
    for (i, token) in tokens.iter().enumerate() {
        if !matches!(*token, "gcd" | "гкд") {
            continue;
        }
        let next = gcd_number_index(tokens, i);
        let after = tokens.get(next).and_then(|v| window_gcd_value(v, result.lightning_alacrity));
        let before = i
            .checked_sub(1)
            .and_then(|j| {
                if unit(tokens[j]) {
                    j.checked_sub(1)
                } else {
                    Some(j)
                }
            })
            .and_then(|j| window_gcd_value(tokens[j], result.lightning_alacrity).map(|v| (j, v)));
        let (begin, mut end, value) = match (after, before) {
            (Some(value), None) => (i, next + 1, value),
            (None, Some((begin, value))) => (begin, i + 1, value),
            _ => return Err("Clarify the GCD: supported values are 1.4 and 1.3 seconds".into()),
        };
        if tokens.get(end).is_some_and(|v| unit(v)) {
            end += 1;
        }
        if tokens
            .get(end)
            .is_some_and(|v| matches!(*v, "%" | "-" | "/" | "or" | "или"))
        {
            return Err("Clarify the exact GCD: choose 1.4 or 1.3 seconds".into());
        }
        if begin > 0 && matches!(tokens[begin - 1], "without" | "no" | "not" | "без" | "не") {
            return Err("Clarify the negated GCD target".into());
        }
        if result.gcd.is_some_and(|previous| previous != value) {
            return Err("Clarify conflicting GCD targets: choose 1.4 or 1.3 seconds".into());
        }
        result.gcd = Some(value);
        consume(&tokens, &mut removed, begin, end);
    }
    // A unit makes "for 1.3s" an explicit time target, even without the GCD label.
    for (i, token) in tokens.iter().enumerate() {
        if removed[i] { continue; }
        let split = token.find(|c: char| c.is_alphabetic()).unwrap_or(token.len());
        let suffix_unit = split < token.len() && unit(&token[split..]);
        let separate_unit = tokens.get(i + 1).is_some_and(|next| unit(next));
        let numeric = token[..split].replace(',', ".").parse::<f64>().ok();
        if !(suffix_unit || separate_unit) || !numeric.is_some_and(|value| (1.0..=1.5).contains(&value)) {
            continue;
        }
        let value = window_gcd_value(token, result.lightning_alacrity)
            .ok_or("Clarify the GCD: supported values are 1.4 and 1.3 seconds")?;
        let end = i + 1 + usize::from(separate_unit);
        if tokens.get(end).is_some_and(|next| matches!(*next, "%" | "-" | "/" | "or" | "или"))
            || i.checked_sub(1).is_some_and(|previous| matches!(tokens[previous], "-" | "−" | "–" | "—" | "/" | "or" | "или"))
            || negation_start(tokens, i).is_some() {
            return Err("Clarify the exact GCD: choose 1.4 or 1.3 seconds".into());
        }
        if result.gcd.is_some_and(|previous| previous != value) {
            return Err("Clarify conflicting GCD targets: choose 1.4 or 1.3 seconds".into());
        }
        result.gcd = Some(value);
        consume(tokens, &mut removed, i, end);
    }
    let mut excludes_zeal = false;
    let mut i = 0;
    while i < tokens.len() {
        if removed[i] {
            i += 1;
            continue;
        }
        let mut end = i;
        let mut bonus = None;
        if matches!(tokens[i], "without" | "no" | "без")
            && tokens.get(i + 1).is_some_and(|v| guild_word(v))
        {
            end = i + 2;
            if tokens.get(end).is_some_and(|v| bonus_word(v)) {
                end += 1;
            }
            bonus = Some(GuildBonus::None);
        } else if let Some(value) = named_bonus(tokens[i]) {
            end = i + 1;
            if tokens.get(end).is_some_and(|v| guild_word(v)) {
                end += 1;
            }
            if tokens.get(end).is_some_and(|v| bonus_word(v)) {
                end += 1;
            }
            if tokens.get(end) == Some(&"(") {
                if let Some(detail_end) = alacrity_detail(tokens, end + 1) {
                    if tokens.get(detail_end) == Some(&")") {
                        end = detail_end + 1;
                    }
                }
            }
            bonus = Some(value);
        } else if guild_word(tokens[i]) {
            end = i + 1;
            if tokens.get(end).is_some_and(|v| bonus_word(v)) {
                end += 1;
            }
            if tokens
                .get(end)
                .is_some_and(|v| matches!(*v, "на" | "of" | "to"))
            {
                end += 1;
            }
            if let Some(value) = tokens.get(end).and_then(|v| named_bonus(v)) {
                bonus = Some(value);
                end += 1;
            } else if tokens.get(end).is_some_and(|v| matches!(*v, "крит" | "криту" | "крита" | "crit" | "critical")) {
                end += 1;
                bonus = Some(GuildBonus::Fortune);
            } else if let Some(detail_end) = alacrity_detail(tokens, end) {
                bonus = Some(GuildBonus::Alacrity);
                end = detail_end;
            } else if result.gcd == Some(GcdTarget::Fast)
                && fast_guild_suffix(tokens, &removed, i) {
                bonus = Some(GuildBonus::Alacrity);
            }
        } else if let Some(detail_end) = alacrity_detail(tokens, i) {
            if tokens.get(detail_end).is_some_and(|v| guild_word(v)) {
                end = detail_end + 1;
                if tokens.get(end).is_some_and(|v| bonus_word(v)) {
                    end += 1;
                }
                bonus = Some(GuildBonus::Alacrity);
            }
        }
        if let Some(value) = bonus {
            if let Some(begin) = negation_start(tokens, i) {
                if value != GuildBonus::Alacrity || result.guild == Some(value) {
                    return Err("Clarify the negated guild bonus".into());
                }
                excludes_zeal = true;
                consume(tokens, &mut removed, begin, end);
                i = end;
                continue;
            }
            if (excludes_zeal && value == GuildBonus::Alacrity)
                || result.guild.is_some_and(|previous| previous != value)
            {
                return Err("Clarify conflicting guild bonuses".into());
            }
            result.guild = Some(value);
            consume(&tokens, &mut removed, i, end);
            i = end;
        } else {
            i += 1;
        }
    }
    if excludes_zeal && result.guild.is_none() {
        let default = swtor_core::alfe::build_defaults().guild;
        result.guild = Some(if default == GuildBonus::Alacrity {
            GuildBonus::None
        } else {
            default
        });
    }
    result.residual = tokens
        .iter()
        .zip(removed)
        .filter_map(|(v, removed)| (!removed).then_some(*v))
        .collect::<Vec<_>>()
        .join(" ");
    Ok(result)
}

fn append_lightning(text: &mut String, choice: Option<LightningAlacrity>) {
    if let Some(choice) = choice {
        text.push_str(match choice {
            LightningAlacrity::Unbuffed => " no combat buffs",
            LightningAlacrity::FullStacks => " 5 discipline stacks",
            LightningAlacrity::PolarityShift => " 5 stacks with Polarity Shift",
        });
    }
}

fn fast_guild_suffix(tokens: &[&str], removed: &[bool], start: usize) -> bool {
    for offset in 1..=4 {
        let Some(index) = start.checked_sub(offset) else { return false; };
        if removed[index] && gcd_value(tokens[index]) == Some(GcdTarget::Fast) {
            return true;
        }
        if !matches!(tokens[index], "with" | "the" | "a" | "с" | "со" | "+" | "s" | "sec" | "seconds") {
            return false;
        }
    }
    false
}

fn lightning_choice(tokens: &[&str], removed: &mut [bool]) -> Result<Option<LightningAlacrity>, String> {
    let mut unbuffed = false;
    let mut full_stacks = false;
    let mut burst = false;
    let named_context = swtor_core::alfe::resolve_build_terms(&tokens.join(" "))
        .is_some_and(|(profile, _)| profile.supports_lightning_alacrity());
    let mut i = 0;
    while i < tokens.len() {
        let rest = &tokens[i..];
        let mut length = 0;
        if rest.starts_with(&["no", "combat", "buffs"])
            || rest.starts_with(&["without", "combat", "buffs"])
            || rest.starts_with(&["без", "боевых", "бафов"])
            || rest.starts_with(&["без", "боевых", "баффов"]) {
            unbuffed = true;
            length = 3;
        } else if tokens[i] == "unbuffed" {
            unbuffed = true;
            length = 1;
        } else if rest.starts_with(&["5", "discipline", "stacks"])
            || rest.starts_with(&["5", "стаков", "спека"])
            || rest.starts_with(&["5", "стаками", "спека"])
            || rest.starts_with(&["пятью", "стаками", "спека"]) {
            full_stacks = true;
            length = 3;
        } else if rest.starts_with(&["5", "stacks"])
            || rest.starts_with(&["five", "stacks"])
            || rest.starts_with(&["full", "stacks"])
            || rest.starts_with(&["5", "стаков"])
            || rest.starts_with(&["5", "стаками"])
            || rest.starts_with(&["пять", "стаков"])
            || rest.starts_with(&["пятью", "стаками"])
            || rest.starts_with(&["полные", "стаки"])
            || rest.starts_with(&["focal", "lightning"]) {
            full_stacks = true;
            length = 2;
        } else if rest.starts_with(&["telekinetic", "focal", "point"]) {
            full_stacks = true;
            length = 3;
        } else if rest.starts_with(&["polarity", "shift"])
            || rest.starts_with(&["mental", "alacrity"])
            || rest.starts_with(&["полярити", "шифт"])
            || rest.starts_with(&["ментал", "алакрити"]) {
            burst = true;
            length = 2;
        } else if named_context && matches!(tokens[i], "ps" | "ma") {
            burst = true;
            length = 1;
        }
        if length == 0 {
            i += 1;
            continue;
        }
        if negation_start(tokens, i).is_some() {
            return Err("Clarify the negated Lightning alacrity effect".into());
        }
        consume(tokens, removed, i, i + length);
        i += length;
    }
    if unbuffed && (full_stacks || burst) {
        return Err("Clarify conflicting Lightning alacrity effects".into());
    }
    Ok(if burst { Some(LightningAlacrity::PolarityShift) }
        else if full_stacks { Some(LightningAlacrity::FullStacks) }
        else if unbuffed { Some(LightningAlacrity::Unbuffed) }
        else { None })
}

fn gcd_value(token: &str) -> Option<GcdTarget> {
    let split = token
        .find(|c: char| c.is_alphabetic())
        .unwrap_or(token.len());
    if split < token.len() && !unit(&token[split..]) {
        return None;
    }
    let token = &token[..split];
    match token {
        "1.4" | "1,4" => Some(GcdTarget::Standard),
        "1.3" | "1,3" => Some(GcdTarget::Fast),
        _ => None,
    }
}

fn window_gcd_value(token: &str, lightning: Option<LightningAlacrity>) -> Option<GcdTarget> {
    gcd_value(token).or_else(|| {
        if lightning != Some(LightningAlacrity::PolarityShift) { return None; }
        let split = token.find(|c: char| c.is_alphabetic()).unwrap_or(token.len());
        if split < token.len() && !unit(&token[split..]) { return None; }
        match &token[..split] {
            "1.1" | "1,1" => Some(GcdTarget::Fast),
            "1.2" | "1,2" => Some(GcdTarget::Standard),
            _ => None,
        }
    })
}

/// A short answer to our GCD question may replace only the requested GCD.
/// All equipment and guild constraints remain user supplied.
pub(crate) fn gcd_reply(original: &str, reply: &str) -> Option<String> {
    let tokens = tokenize(reply);
    if let [value, rest @ ..] = tokens.as_slice() {
        if gcd_value(value).is_some() && !rest.is_empty() {
            let bonus = parse(&rest.join(" ")).ok()?;
            if bonus.guild.is_some() && bonus.residual.trim().is_empty() {
                return gcd_reply(original, &format!("GCD {reply}"));
            }
        }
    }
    if let Ok(choice) = parse(reply) {
        if let Some(gcd) = choice.gcd.filter(|_| choice.residual.trim().is_empty()) {
            // A complete visible answer can replace an invalid GCD as well as
            // the explicitly chosen guild bonus. Reuse the numeric reply path
            // to remove the old target, retaining every unrelated restriction.
            let value = if gcd == GcdTarget::Fast { "1.3" } else { "1.4" };
            let updated = gcd_reply(original, value)?;
            let normalized = updated.to_lowercase();
            let previous = parse_partial(&normalized).ok()?;
            let guild = choice.guild.or(previous.guild);
            let mut answer = format!("{} GCD {value}{}", previous.residual, match guild {
                Some(GuildBonus::Alacrity) => " with Zeal",
                Some(GuildBonus::Fortune) => " with Fortune",
                Some(GuildBonus::None) => " with no guild bonus",
                None => "",
            });
            append_lightning(&mut answer, choice.lightning_alacrity.or(previous.lightning_alacrity));
            return Some(answer);
        }
        if let Some(guild) = choice.guild.filter(|_| choice.residual.trim().is_empty()) {
            let previous = parse_partial(original).ok()?;
            let gcd = previous.gcd?;
            let mut answer = format!(
                "{} GCD {} with {}",
                previous.residual,
                if gcd == GcdTarget::Fast { "1.3" } else { "1.4" },
                match guild {
                    GuildBonus::Alacrity => "Zeal",
                    GuildBonus::Fortune => "Fortune",
                    GuildBonus::None => "no guild bonus",
                }
            );
            append_lightning(&mut answer, choice.lightning_alacrity.or(previous.lightning_alacrity));
            return Some(answer);
        }
    }
    let answer = tokenize(reply);
    let answer = match answer.as_slice() {
        ["then" | "тогда" | "выбираю", rest @ ..] => rest,
        rest => rest,
    };
    let value = match answer {
        [value] | ["gcd" | "гкд", value] => gcd_value(value)?,
        [value, suffix] if unit(suffix) => gcd_value(value)?,
        _ => return None,
    };
    let normalized_original = original.to_lowercase().replace('ё', "е");
    let original_tokens = tokenize(&normalized_original);
    let mut removed = vec![false; original_tokens.len()];
    for (i, token) in original_tokens.iter().enumerate() {
        if !matches!(*token, "gcd" | "гкд") {
            continue;
        }
        let next = gcd_number_index(&original_tokens, i);
        let next_number = original_tokens
            .get(next)
            .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()));
        let (begin, mut end) = if next_number {
            (i, next + 1)
        } else {
            let mut begin = i.checked_sub(1)?;
            if unit(original_tokens[begin]) {
                begin = begin.checked_sub(1)?;
            }
            if !original_tokens[begin].starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            (begin, i + 1)
        };
        if original_tokens.get(end).is_some_and(|v| unit(v)) {
            end += 1;
        }
        consume(&original_tokens, &mut removed, begin, end);
    }
    if !removed.iter().any(|v| *v) {
        return None;
    }
    let residual = original_tokens
        .iter()
        .zip(removed)
        .filter_map(|(v, removed)| (!removed).then_some(*v))
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!(
        "{residual} GCD {}",
        if value == GcdTarget::Fast {
            "1.3"
        } else {
            "1.4"
        }
    ))
}
fn unit(token: &str) -> bool {
    matches!(
        token,
        "s" | "sec"
            | "secs"
            | "second"
            | "seconds"
            | "с"
            | "сек"
            | "секунда"
            | "секунды"
            | "секунд"
    )
}
fn guild_word(token: &str) -> bool {
    token == "guild" || token.starts_with("гильд") || token.starts_with("гилд")
}
fn bonus_word(token: &str) -> bool {
    matches!(token, "bonus" | "buff") || token.starts_with("бонус") || token.starts_with("баф")
}
fn alacrity(token: &str) -> bool {
    token == "alacrity" || token.starts_with("алакрити") || token.starts_with("скорост")
}
fn gcd_number_index(tokens: &[&str], label: usize) -> usize {
    label
        + 1
        + usize::from(
            tokens
                .get(label + 1)
                .is_some_and(|v| matches!(*v, "of" | "в" | "на")),
        )
}
fn negation_start(tokens: &[&str], mut begin: usize) -> Option<usize> {
    for _ in 0..3 {
        let previous = begin.checked_sub(1)?;
        if matches!(tokens[previous], "without" | "no" | "not" | "без" | "не") {
            return Some(previous);
        }
        if tokens[previous] == "%" && previous > 0 && tokens[previous - 1] == "5" {
            begin = previous - 1;
            if begin > 0 && tokens[begin - 1] == "+" {
                begin -= 1;
            }
            continue;
        }
        if !matches!(
            tokens[previous],
            "the" | "a" | "with" | "с" | "этого" | "этим"
        ) {
            return None;
        }
        begin = previous;
    }
    None
}
/// Consume the known five-percent guild description only when explicitly bound
/// to alacrity. Other percentages and stat targets remain in the residual.
fn alacrity_detail(tokens: &[&str], start: usize) -> Option<usize> {
    let bracket = tokens.get(start) == Some(&"(");
    let detail = start + usize::from(bracket);
    let mut end = if tokens.get(detail).is_some_and(|v| alacrity(v)) {
        five_percent(tokens, detail + 1).unwrap_or(detail + 1)
    } else {
        let mut end = five_percent(tokens, detail)?;
        if tokens
            .get(end)
            .is_some_and(|v| matches!(*v, "к" | "на" | "to" | "of"))
        {
            end += 1;
        }
        if !tokens.get(end).is_some_and(|v| alacrity(v)) {
            return None;
        }
        end + 1
    };
    if bracket {
        if tokens.get(end) != Some(&")") {
            return None;
        }
        end += 1;
    }
    Some(end)
}
fn five_percent(tokens: &[&str], start: usize) -> Option<usize> {
    let bracket = tokens.get(start) == Some(&"(");
    let mut end = start + usize::from(bracket);
    if tokens.get(end) == Some(&"+") {
        end += 1;
    }
    if tokens.get(end) != Some(&"5") || tokens.get(end + 1) != Some(&"%") {
        return None;
    }
    end += 2;
    if bracket {
        if tokens.get(end) != Some(&")") {
            return None;
        }
        end += 1;
    }
    Some(end)
}
fn named_bonus(token: &str) -> Option<GuildBonus> {
    match token {
        "zeal" | "зил" | "зилом" | "зила" | "зилу" | "рвение" | "рвением" => {
            Some(GuildBonus::Alacrity)
        }
        "fortune" | "фортуна" | "фортуну" | "фортуной" => {
            Some(GuildBonus::Fortune)
        }
        _ => None,
    }
}
fn consume(tokens: &[&str], removed: &mut [bool], begin: usize, end: usize) {
    removed[begin..end].fill(true);
    let mut begin = begin;
    if begin > 0 && matches!(tokens[begin - 1], "a" | "the") {
        begin -= 1;
        removed[begin] = true;
    }
    if begin > 0 && matches!(tokens[begin - 1], "with" | "and" | "с" | "со" | "и") {
        removed[begin - 1] = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_gcd_or_guild_preserves_the_explicit_lightning_strategy() {
        let original = "Build Lightning with GCD 1.3, Fortune, 5 stacks with Polarity Shift";
        for answer in ["GCD 1.4", "Zeal", "1.4 with Zeal"] {
            let updated = gcd_reply(original, answer).unwrap();
            let parsed = parse(&updated).unwrap();
            assert_eq!(parsed.lightning_alacrity, Some(LightningAlacrity::PolarityShift), "{answer}: {updated}");
            assert!(parsed.residual.contains("lightning"));
        }
        let changed = parse("with Zeal").unwrap().replace_on(original).unwrap();
        let parsed = parse(&changed).unwrap();
        assert_eq!(parsed.lightning_alacrity, Some(LightningAlacrity::PolarityShift));
        assert_eq!(parsed.guild, Some(GuildBonus::Alacrity));
    }

    #[test]
    fn ambiguous_or_negated_lightning_effects_are_not_guessed() {
        for text in [
            "Build Lightning without Polarity Shift",
            "Build Lightning no combat buffs with 5 stacks",
            "Build Lightning without five stacks",
            "Build Lightning with 5 stacks or Polarity Shift",
        ] {
            let parsed = parse(text);
            assert!(parsed.is_err() || parsed.unwrap().residual.contains("or"), "{text}");
        }
    }

    #[test]
    fn natural_stack_forms_and_combined_gcd_guild_descriptions_keep_the_modifiers() {
        for wording in ["с 5 стаками", "с пятью стаками", "с 5 стаками спека"] {
            let parsed = parse(&format!("Lightning {wording} и Zeal на ГКД 1,3")).unwrap();
            assert_eq!(parsed.lightning_alacrity, Some(LightningAlacrity::FullStacks), "{wording}");
            assert_eq!(parsed.guild, Some(GuildBonus::Alacrity));
        }
        let parsed = parse("Lightning с 5 стаками и Polarity Shift, ГКД 1,3").unwrap();
        assert_eq!(parsed.lightning_alacrity, Some(LightningAlacrity::PolarityShift));
        for wording in ["ГКД 1,3 с гильдбафом", "GCD 1.3 with guild buff", "GCD 1.3s + guild bonus"] {
            let parsed = parse(wording).unwrap();
            assert_eq!(parsed.guild, Some(GuildBonus::Alacrity), "{wording}");
            assert_eq!(parsed.gcd, Some(GcdTarget::Fast));
        }
        assert!(parse("ГКД 1,3 с гильдбафом и Fortune").is_err());
        for wording in ["лайт с PS", "телекинез с MA", "Lightning with PS"] {
            assert_eq!(parse(wording).unwrap().lightning_alacrity, Some(LightningAlacrity::PolarityShift), "{wording}");
        }
        assert_eq!(parse("MA").unwrap().lightning_alacrity, None);
    }

    #[test]
    fn seconds_targets_validate_both_polarity_windows_and_never_accept_unstated_modes() {
        for (text, gcd) in [
            ("Build Lightning for 1.1s with Polarity Shift", GcdTarget::Fast),
            ("Build Lightning for GCD 1.2 with Mental Alacrity", GcdTarget::Standard),
            ("Build Lightning for 1.3s, 1.1s with Polarity Shift", GcdTarget::Fast),
            ("Build Lightning for 1.4s, 1.2s with Polarity Shift", GcdTarget::Standard),
        ] {
            assert_eq!(parse(text).unwrap().gcd, Some(gcd), "{text}");
        }
        for text in [
            "Build Lightning for 1.1s",
            "Build Arsenal for 1.2s",
            "Build Lightning for GCD 1.4, 1.1s with Polarity Shift",
            "Build Lightning for 1.3s, 1.2s with Polarity Shift",
            "Build Arsenal for 1.3s or 1.4s",
            "Build Arsenal for 1.3s%",
            "Build Arsenal not 1.3s",
            "Build Arsenal for -1.3s",
            "Build Arsenal for 1.3 or 1.4s",
            "Build Arsenal for 1.3–1.4s",
            "Build Arsenal for 1.3s with guild buff and Fortune",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn explicit_fast_gcd_supports_excluded_zeal() {
        for request in [
            "Build Vengeance with GCD 1.3 without Zeal",
            "Build Vengeance with GCD 1.3 no Zeal",
            "собери венгу на ГКД 1,3 без Zeal",
            "собери венгу на ГКД 1,3 без зила",
            "Build Vengeance with GCD 1.3 without the Zeal guild buff",
            "Build Vengeance with GCD 1.3 without +5% guild alacrity",
        ] {
            assert_eq!(parse(request).unwrap().gcd, Some(GcdTarget::Fast), "{request}");
        }
    }

    #[test]
    fn choosing_standard_after_excluding_zeal_keeps_the_build() {
        let original = "build vengeance without zeal with gcd 1.3";
        assert!(parse(original).is_ok());
        let revised = gcd_reply(original, "then 1.4").unwrap();
        let constraints = parse(&revised).unwrap();
        assert_eq!(constraints.gcd, Some(GcdTarget::Standard));
        assert_eq!(constraints.guild, Some(GuildBonus::Fortune));
        assert!(constraints.residual.contains("vengeance"));
        assert!(parse("build vengeance without zeal with zeal").is_err());
    }

    #[test]
    fn natural_gcd_phrasing_and_five_percent_guild_descriptions_keep_the_target() {
        use crate::alfe::{game_tools, ChatMessage};
        for request in [
            "Build Vengeance with Zeal and GCD of 1.3",
            "собери билд венженс с зилом и ГКД в 1,3 с",
            "собери билд венженс с гильдбафом на алакрити +5% и ГКД в 1,3 с",
            "собери билд венженс с гильдбафом на +5% к алакрити и ГКД в 1,3 с",
            "Build Vengeance with +5% alacrity guild bonus and GCD of 1.3",
            "Build Vengeance with Zeal (+5% alacrity) and GCD of 1.3",
            "Build Vengeance with guild bonus (+5% alacrity) and GCD of 1.3",
        ] {
            let chat = [ChatMessage {
                role: "user".into(),
                content: request.into(),
            }];
            let build = game_tools::grounded_build(&chat).expect(request);
            assert_eq!(build.guild, Some(GuildBonus::Alacrity), "{request}");
            assert_eq!(build.gcd, Some(GcdTarget::Fast), "{request}");
        }
    }
}
