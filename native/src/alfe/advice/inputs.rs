use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    pub analysis_id: Option<String>,
    pub base_option_id: Option<String>,
    pub fresh: Option<bool>,
    pub historical: Option<bool>,
    pub discipline: Option<String>,
    pub gcd: Option<GcdTarget>,
    pub lightning_alacrity: Option<LightningAlacrity>,
    pub alacrity_reserve: Option<AlacrityReserve>,
    pub entity_helmet: Option<bool>,
    pub dps_priority: Option<DpsPriority>,
    pub stim: Option<Stim>,
    pub guild: Option<GuildBonus>,
    pub locked_slots: Option<Vec<usize>>,
    pub unlocked_slots: Option<Vec<usize>>,
    pub max_purchases: Option<usize>,
    pub max_stat_changes: Option<usize>,
    pub target_rating: Option<u32>,
    pub quantity: Option<AugmentQuantity>,
}
fn named_profiles(text: &str) -> Vec<Discipline> {
    let normalized = text.to_lowercase().replace('ё', "е");
    let words: Vec<_> = normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let exact: Vec<_> = profiles()
        .into_iter()
        .filter(|p| {
            p.name
                .split('/')
                .chain(p.aliases.iter().map(String::as_str))
                .any(|alias| {
                    let alias = alias.to_lowercase().replace('ё', "е");
                    let parts: Vec<_> = alias.split_whitespace().map(glossary_forms).collect();
                    !parts.is_empty()
                        && words.windows(parts.len()).enumerate().any(|(i, window)| {
                            (i == 0 || !matches!(words[i - 1], "not" | "не" | "без" | "no"))
                                && window
                                    .iter()
                                    .zip(&parts)
                                    .all(|(word, forms)| forms.iter().any(|f| f == word))
                        })
                })
        })
        .collect();
    // Exact catalog aliases take precedence over a fuzzy match to ordinary
    // equipment wording (e.g. Russian mask wording resembling Marksmanship).
    if exact.len() == 1 {
        exact
    } else {
        search_disciplines(text)
    }
}
fn conversion_count(text: &str) -> Option<usize> {
    let words: Vec<_> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    for (i, word) in words.iter().enumerate() {
        if !(word.starts_with("конверс")
            || word.starts_with("смен")
            || word.starts_with("conversion"))
        {
            continue;
        }
        for word in words[i.saturating_sub(3)..i].iter().rev() {
            let count = match *word {
                "без" | "no" | "zero" | "ноль" => Some(0),
                "one" | "один" | "одну" | "одной" => Some(1),
                "two" | "две" | "двух" => Some(2),
                "three" | "три" | "трех" => Some(3),
                "four" | "четыре" | "четырех" => Some(4),
                n => n.parse().ok(),
            };
            if count.is_some() {
                return count;
            }
        }
    }
    None
}
// Guard unmistakable local count clauses only. General phrasing still belongs
// to the model; this does not try to parse a complete gear conversation.
fn augment_choices(input: &Input, text: &str) -> Result<(), String> {
    let Some(quantity) = input.quantity else {
        return Ok(());
    };
    let normalized = text.to_lowercase().replace('ё', "е");
    let mut tokens = super::super::game_tools::constraints::tokenize(&normalized);
    let mut choices = Vec::new();
    let mut count_positions = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        let count = match *token {
            "zero" | "ноль" => Some(0),
            "one" | "один" | "одна" | "одну" | "одного" => Some(1),
            "two" | "два" | "две" | "двух" => Some(2),
            "three" | "три" | "трех" => Some(3),
            "four" | "четыре" | "четырех" => Some(4),
            "five" | "пять" | "пяти" => Some(5),
            "six" | "шесть" | "шести" => Some(6),
            n => n.parse::<usize>().ok().filter(|n| *n <= 28),
        };
        let Some(count) = count else {
            continue;
        };
        let before = &tokens[i.saturating_sub(4)..i];
        let after = &tokens[i + 1..tokens.len().min(i + 4)];
        if before
            .iter()
            .chain(after)
            .any(|w| matches!(*w, "or" | "или"))
        {
            continue;
        }
        if !after.iter().any(|w| {
            w.starts_with("augment")
                || w.starts_with("ауг")
                || w.starts_with("replacement")
                || w.starts_with("замен")
                || matches!(*w, "socket" | "sockets")
        }) {
            continue;
        }
        let up_to = before.ends_with(&["up", "to"])
            || before.ends_with(&["at", "most"])
            || before.ends_with(&["не", "больше"])
            || before.ends_with(&["не", "более"])
            || before.last() == Some(&"до");
        if !up_to && before.iter().any(|w| matches!(*w, "not" | "не" | "never")) {
            continue;
        }
        let buying = before.iter().any(|w| {
            matches!(*w, "buy" | "purchase" | "afford")
                || w.starts_with("куп")
                || w.starts_with("покуп")
        });
        let choice = if buying {
            Some(AugmentQuantity::NewPurchases(count))
        } else if before
            .last()
            .is_some_and(|w| matches!(*w, "exactly" | "ровно"))
        {
            Some(AugmentQuantity::ExactReplacements(count))
        } else if up_to {
            Some(AugmentQuantity::UpToReplacements(count))
        } else {
            None
        };
        if let Some(choice) = choice {
            count_positions.push(i);
            if !choices.contains(&choice) {
                choices.push(choice);
            }
        }
    }
    // A purchase cap and a separate installation count may coexist. In that case
    // validate each against its corresponding field rather than conflating them.
    for choice in &choices {
        let matches = match choice {
            AugmentQuantity::NewPurchases(n) if choices.len() > 1 => {
                input.max_purchases.is_some_and(|cap| cap <= *n)
            }
            _ => *choice == quantity,
        };
        if !matches {
            return Err(
                "Augment quantity differs from the player's explicit purchase or replacement count"
                    .into(),
            );
        }
    }
    // Remove recognized counts so e.g. 'exactly 14 augments' is not interpreted
    // as augment series 14 by the shared rating parser.
    for i in count_positions {
        tokens[i] = "";
    }
    if let Ok(ratings) = super::super::ratings::parse(&tokens.join(" ")) {
        if input
            .target_rating
            .zip(ratings.augment)
            .is_some_and(|(a, b)| a != b)
        {
            return Err("Augment rating differs from the player's explicit grade or rating".into());
        }
    }
    Ok(())
}
pub(super) fn order(
    input: &Input,
    inherited: Option<&BuildRequest>,
    previous: Option<&AdviceRequest>,
    current: &Character,
    conversation: &[ChatMessage],
) -> Result<AdviceRequest, String> {
    let text = conversation
        .last()
        .map(|m| m.content.as_str())
        .unwrap_or_default();
    augment_choices(input, text)?;
    let explicit = super::super::game_tools::constraints::parse_partial(text)?;
    let named = named_profiles(text);
    let explicit_profile = if named.len() == 1 {
        named.first()
    } else {
        None
    };
    let discipline = input
        .discipline
        .as_deref()
        .or_else(|| explicit_profile.map(|p| p.name.as_str()))
        .or_else(|| inherited.map(|r| r.discipline.as_str()))
        .ok_or("Which discipline should I analyze?")?;
    let profile = resolve_discipline(discipline)?;
    if explicit_profile.is_some_and(|p| p.name != profile.name) {
        return Err("Discipline differs from the player's current choice".into());
    }
    let mut request = inherited
        .filter(|r| resolve_discipline(&r.discipline).is_ok_and(|p| p.name == profile.name))
        .cloned()
        .unwrap_or_else(|| BuildRequest::for_discipline(&profile.name));
    request.discipline = profile.name.clone();
    if input.gcd.zip(explicit.gcd).is_some_and(|(a, b)| a != b) {
        return Err("GCD differs from the player's current choice".into());
    }
    request.gcd = explicit.gcd.or(input.gcd).or(request.gcd);
    if profile.role == Role::Damage && request.gcd.is_none() {
        return Err("Which GCD should I preserve: 1.4 or 1.3 seconds?".into());
    }
    request.lightning_alacrity = explicit
        .lightning_alacrity
        .or(input.lightning_alacrity)
        .or(request.lightning_alacrity);
    if profile.supports_lightning_alacrity() && request.lightning_alacrity.is_none() {
        return Err("Which Lightning combat-buff window should I preserve?".into());
    }
    request.alacrity_reserve = input.alacrity_reserve.or(request.alacrity_reserve);
    request.entity_helmet = input.entity_helmet.or(request.entity_helmet);
    let normalized = text.to_lowercase().replace('ё', "е");
    let (helmet, _) = super::super::entity_helmet::parse(text)?;
    if input.entity_helmet.zip(helmet).is_some_and(|(a, b)| a != b) {
        return Err("Helmet policy differs from the player's current choice".into());
    }
    request.entity_helmet = helmet.or(request.entity_helmet);
    if normalized.contains("без запаса")
        || normalized.contains("no reserve")
        || normalized.contains("without reserve")
    {
        if input
            .alacrity_reserve
            .is_some_and(|r| r != AlacrityReserve::None)
        {
            return Err("Reserve differs from the player's current choice".into());
        }
        request.alacrity_reserve = Some(AlacrityReserve::None);
    }
    request.dps_priority = input.dps_priority.or(request.dps_priority);
    if input.guild.zip(explicit.guild).is_some_and(|(a, b)| a != b) {
        return Err("Guild bonus differs from the player's current choice".into());
    }
    // Keep confirmed hypothetical choices across alternatives. Only a new
    // analysis defaults to equipped buffs rather than build-from-scratch defaults.
    let confirmed = previous
        .map(|p| &p.request)
        .filter(|p| p.discipline == request.discipline);
    request.guild = Some(
        explicit
            .guild
            .or(input.guild)
            .or(confirmed.and_then(|p| p.guild))
            .unwrap_or(if current.buffs.guild_alacrity {
                GuildBonus::Alacrity
            } else if current.buffs.guild_critical {
                GuildBonus::Fortune
            } else {
                GuildBonus::None
            }),
    );
    request.stim = Some(input.stim.or(confirmed.and_then(|p| p.stim)).unwrap_or(
        if current.buffs.stim_accuracy {
            Stim::Proficient
        } else if current.buffs.stim_mastery {
            Stim::Versatile
        } else if current.buffs.stim_endurance {
            Stim::Fortitude
        } else {
            Stim::None
        },
    ));
    request.slots = None;
    let mut order = previous
        .cloned()
        .unwrap_or_else(|| AdviceRequest::new(request.clone()));
    order.request = request;
    if let Some(slots) = &input.locked_slots {
        if slots.iter().any(|&s| s >= 14) {
            return Err("Unknown equipment slot".into());
        }
        order.locked_slots.extend(slots);
    }
    if ["keep", "leave", "остав", "сохрани"]
        .iter()
        .any(|w| normalized.contains(w))
        && ["helmet", "шлем"].iter().any(|w| normalized.contains(w))
    {
        order.locked_slots.push(0);
    }
    if let Some(slots) = &input.unlocked_slots {
        if slots.iter().any(|&s| s >= 14) {
            return Err("Unknown equipment slot".into());
        }
        order.locked_slots.retain(|s| !slots.contains(s));
    }
    order.locked_slots.sort_unstable();
    order.locked_slots.dedup();
    if let Some(n) = input.max_purchases {
        if n > 28 {
            return Err("Purchase limit exceeds 28".into());
        }
        order.limits.max_purchases = n;
    } else if let Some(AugmentQuantity::NewPurchases(n)) = input.quantity {
        order.limits.max_purchases = n;
    }
    if let Some(n) = input.max_stat_changes {
        if n > 14 {
            return Err("Stat conversion limit exceeds 14".into());
        }
        if n > order.limits.max_stat_changes
            && !["конверс", "смен", "conversion", "stat change"]
                .iter()
                .any(|w| normalized.contains(w))
        {
            return Err("Paid stat conversions were not requested; keep max_stat_changes at its previous limit (zero initially)".into());
        }
        order.limits.max_stat_changes = n;
    }
    if let Some(limit) = conversion_count(&normalized) {
        if input.max_stat_changes.is_some_and(|n| n > limit) {
            return Err("Stat conversion limit exceeds the player's explicit count".into());
        }
        order.limits.max_stat_changes = input.max_stat_changes.unwrap_or(limit);
    }
    Ok(order)
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({"type":"function","function":{"name":name,"description":description,"parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}}})
}
pub(super) fn schemas() -> Vec<Value> {
    let string = json!({"type":"string"});
    let count = json!({"type":"integer","minimum":0,"maximum":28});
    let mut inputs = json!({"analysis_id":string,"base_option_id":string,"fresh":{"type":"boolean"},"historical":{"type":"boolean"},"discipline":string,
        "gcd":{"enum":["1.4","1.3"]},"lightning_alacrity":{"enum":["unbuffed","full_stacks","polarity_shift"]},
        "alacrity_reserve":{"enum":["none","range150_to200"]},"entity_helmet":{"type":"boolean"},"dps_priority":{"enum":["accuracy","balanced"]},
        "stim":{"enum":["none","versatile","proficient","fortitude"]},"guild":{"enum":["none","fortune","alacrity"]},
        "locked_slots":{"type":"array","items":{"type":"integer","minimum":0,"maximum":13}},"unlocked_slots":{"type":"array","items":{"type":"integer","minimum":0,"maximum":13},"description":"Only slots the player explicitly permits changing now; other prior locks remain."},"max_purchases":count,"max_stat_changes":{"type":"integer","minimum":0,"maximum":14,"description":"Defaults to zero; only raise when player explicitly asks to compare paid Kalikoran stat conversions. Use their count, never an arbitrary maximum."}});
    let gear = tool("analyze_gear","Read equipped gear and bag directly; read_character is usually redundant. Compare stat contributions and bounded alternatives on a copy. Preserve player restrictions. Inherit verified goals; ask only for missing goals. No equip/save/buy. Omit buffs to retain confirmed choices, otherwise equipped buffs. New alternatives use original basis; base_option_id explicitly rebases. fresh starts from current gear; historical explicitly compares an old basis. Limits count new purchases and paid conversions separately.",inputs.clone(),&[]);
    inputs["target_rating"] = json!({"type":"integer","minimum":1});
    inputs["quantity"] = json!({"oneOf":[
        {"type":"object","properties":{"new_purchases":count},"required":["new_purchases"],"additionalProperties":false},
        {"type":"object","properties":{"exact_replacements":count},"required":["exact_replacements"],"additionalProperties":false},
        {"type":"object","properties":{"up_to_replacements":count},"required":["up_to_replacements"],"additionalProperties":false}]});
    vec![gear,
        tool("plan_augments","Read equipped gear and bag directly; read_character is usually redundant. Compare partial augment upgrades, preserving shells and buffs. 'Can afford/buy N' means new_purchases:N; 'replace exactly N' means exact_replacements:N; 'up to N replacements' means up_to_replacements:N. Owned copies are separate. Return actual safe groups; only their cumulative replacement counts can be applied.",inputs,&["target_rating","quantity"]),
        tool("explain_gear","Select relevant verified facts for a concise answer in the current language. May use earlier calculated evidence without rerunning. Use contributions for sources; option/comparison for alternatives; stage for marginal benefit; order for why this sequence. Causal claims require a comparison changing only one condition. Unknown references must be clarified. Returns trusted answer; do not embellish its figures or reasons.",json!({"analysis_id":string,"option_id":string,"other_analysis_id":string,"other_option_id":string,
            "view":{"enum":["summary","contributions","option","comparison","stage","order"]},"stat":{"enum":["alacrity","accuracy","critical"]},"stage":{"type":"integer","minimum":1},"slots":{"type":"array","items":{"type":"integer","minimum":0,"maximum":13}}}),&["view"])]
}
