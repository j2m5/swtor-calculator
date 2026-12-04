//! Offline RU/EN selection. Game names are data, not evidence of prose language.
use std::{collections::BTreeMap, sync::LazyLock};

fn normalize(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect()
}

#[derive(Default)]
struct Names(BTreeMap<String, Vec<Vec<String>>>);

impl Names {
    fn add(&mut self, name: &str) {
        let name = normalize(name);
        let tokens: Vec<String> = words(&name).into_iter().map(str::to_owned).collect();
        if let Some(first) = tokens.first() {
            let entries = self.0.entry(first.clone()).or_default();
            if !entries.contains(&tokens) {
                entries.push(tokens);
            }
        }
    }

    fn mark(&self, tokens: &[&str], neutral: &mut [bool]) {
        for (start, token) in tokens.iter().enumerate() {
            if let Some(names) = self.0.get(*token) {
                for name in names {
                    let end = start + name.len();
                    if end <= tokens.len()
                        && tokens[start..end].iter().zip(name).all(|(a, b)| *a == b)
                    {
                        neutral[start..end].fill(true);
                    }
                }
            }
        }
    }

    fn alias(&mut self, alias: &str) {
        for form in swtor_core::alfe::glossary_forms(&normalize(alias)) {
            self.add(&form);
        }
    }
}

fn is_russian(c: char) -> bool {
    ('а'..='я').contains(&c) || c == 'ё'
}

static GAME_NAMES: LazyLock<Names> = LazyLock::new(|| {
    let mut names = Names::default();
    for term in swtor_core::alfe::glossary_terms() {
        names.alias(term);
    }
    for bonus in super::bonuses::CATALOG.iter() {
        names.add(&bonus.name);
    }
    for implant in swtor_core::alfe::implants() {
        names.add(&implant.name);
    }
    for term in [
        "SWTOR",
        "PvE",
        "PvP",
        "DPS",
        "HPS",
        "AoE",
        "DoT",
        "BiS",
        "GCD",
        "HP",
        "IR",
        "MK",
        "XP",
        "Alfe",
        "AlfeAI",
        "Ollama",
        "llama.cpp",
        "AI_BASE_URL",
        "AI_MODEL",
        "AI_EXTRA_BODY",
        "AI_API_KEY",
        ".env",
        "UTF-8",
        "HTTP",
        "HTTPS",
        "JSON",
        "ALFE_BASE_URL",
        "ALFE_MODEL",
        "SQLite",
        "Rust",
        "Accuracy",
        "Alacrity",
        "Critical",
        "Mastery",
        "Endurance",
        "Power",
        "Defense",
        "Shield",
        "Absorb",
        "Accuracy Rating",
        "Alacrity Rating",
        "Critical Rating",
        "Defense Rating",
        "Shield Rating",
        "Absorb Rating",
        "Absorption Rating",
        "Fortitude",
        "Versatile",
        "Proficient",
        "Fortune",
        "Zeal",
        "билд",
        "аугмент",
        "ауг",
        "гир",
        "спек",
    ] {
        names.alias(term);
    }
    names
});

// russian() has no Catalog parameter. Cache just the checked-in item titles
// once, without loading item stats or reparsing a catalog for each user turn.
static USER_ITEM_NAMES: LazyLock<Names> = LazyLock::new(|| {
    #[derive(serde::Deserialize)]
    struct Title {
        name: String,
    }
    let items: Vec<Title> = serde_json::from_str(include_str!("../../data/catalog.json"))
        .expect("checked-in item titles");
    let mut names = Names::default();
    for item in items {
        names.add(&item.name);
    }
    names
});

fn without_quoted_values(text: &str) -> String {
    let mut result = String::new();
    let mut closing = None;
    for c in text.chars() {
        if closing == Some(c) {
            closing = None;
            result.push(' ');
        } else if closing.is_none() {
            closing = match c {
                '"' => Some('"'),
                '«' => Some('»'),
                '“' => Some('”'),
                _ => None,
            };
            result.push(if closing.is_some() { ' ' } else { c });
        }
    }
    // An unclosed quote may be ordinary prose rather than a title.
    if closing.is_some() {
        text.to_owned()
    } else {
        result
    }
}

fn explicit_start(word: &str) -> Option<bool> {
    match word {
        "купи"
        | "купить"
        | "собери"
        | "собрать"
        | "сохрани"
        | "сохранить"
        | "покажи"
        | "показать"
        | "расскажи"
        | "объясни"
        | "ответь"
        | "сравни"
        | "проверь"
        | "поставь"
        | "надень"
        | "сними"
        | "замени"
        | "удали"
        | "загрузи"
        | "открой"
        | "давай"
        | "можешь"
        | "пожалуйста"
        | "теперь"
        | "хочу"
        | "нужен"
        | "нужно"
        | "мне"
        | "как"
        | "что"
        | "почему"
        | "где"
        | "сколько"
        | "два"
        | "две"
        | "один"
        | "одну"
        | "три" => Some(true),
        "buy" | "build" | "save" | "show" | "tell" | "explain" | "answer" | "compare" | "check"
        | "equip" | "unequip" | "replace" | "remove" | "delete" | "load" | "open" | "please"
        | "can" | "could" | "would" | "i" | "my" | "how" | "what" | "why" | "where" | "which"
        | "now" | "two" | "one" | "three" => Some(false),
        _ => None,
    }
}

/// A bare discipline/item, number or punctuation inherits the most recent
/// actual user phrase. Assistant and tool text never change the user's language.
pub(crate) fn russian(conversation: &[super::ChatMessage]) -> bool {
    let mut name_language = None;
    for message in conversation
        .iter()
        .rev()
        .filter(|message| message.role == "user")
    {
        // In a brand-new chat even slang-only input has a useful script. Keep
        // it as a fallback, never overriding an earlier actual user phrase.
        if name_language.is_none() {
            let original = normalize(&message.content);
            let ru = words(&original)
                .iter()
                .filter(|word| word.chars().any(is_russian))
                .count();
            let en = words(&original)
                .iter()
                .filter(|word| word.chars().any(|c| c.is_ascii_alphabetic()))
                .count();
            if ru + en > 0 {
                name_language = Some(ru > en);
            }
        }
        let normalized = normalize(&without_quoted_values(&message.content));
        let tokens = words(&normalized);
        let mut neutral = vec![false; tokens.len()];
        GAME_NAMES.mark(&tokens, &mut neutral);
        USER_ITEM_NAMES.mark(&tokens, &mut neutral);
        // The phrase's command/question has priority over a misspelled item
        // title that the exact neutral-name index cannot recognize.
        if let Some(word) = tokens.iter().zip(&neutral).find_map(|(word, ignored)| {
            (!ignored && word.chars().any(char::is_alphabetic)).then_some(*word)
        }) {
            if let Some(language) = explicit_start(word) {
                return language;
            }
        }
        let mut ru = 0;
        let mut en = 0;
        let mut first = None;
        for (word, ignored) in tokens.iter().zip(neutral) {
            if ignored {
                continue;
            }
            let has_ru = word.chars().any(is_russian);
            let has_en = word.chars().any(|c| c.is_ascii_alphabetic());
            if has_ru {
                ru += 1;
                first.get_or_insert(true);
            }
            if has_en {
                en += 1;
                first.get_or_insert(false);
            }
        }
        if ru + en > 0 {
            return if ru == en {
                first.unwrap_or(false)
            } else {
                ru > en
            };
        }
    }
    name_language.unwrap_or(false)
}

/// Check every remaining prose word, so a correct greeting cannot hide a
/// paragraph in another language. Canonical item names are matched as phrases,
/// not as a bag of exempt words such as "the", "of" or "is".
pub(super) fn matches(text: &str, russian: bool, catalog: &swtor_core::Catalog) -> bool {
    let normalized = normalize(text);
    let tokens = words(&normalized);
    if tokens.is_empty() {
        return false;
    }
    let mut neutral = vec![false; tokens.len()];
    GAME_NAMES.mark(&tokens, &mut neutral);
    USER_ITEM_NAMES.mark(&tokens, &mut neutral);
    let allowed = |word: &str| {
        word.chars().all(|c| {
            !c.is_alphabetic()
                || if russian {
                    is_russian(c)
                } else {
                    c.is_ascii_alphabetic()
                }
        })
    };
    if tokens
        .iter()
        .zip(&neutral)
        .any(|(word, ignored)| !ignored && !allowed(word))
    {
        // Normally the static catalog has already covered every item. Only
        // inspect caller-specific titles when unexplained foreign words remain;
        // do not allocate/rebuild another index for an ordinary reply.
        for item in &catalog.items {
            let name = normalize(&item.name);
            if name.is_empty() || !normalized.contains(&name) {
                continue;
            }
            let title = words(&name);
            if title.is_empty() || title.len() > tokens.len() {
                continue;
            }
            for start in 0..=tokens.len() - title.len() {
                if tokens[start..start + title.len()] == title {
                    neutral[start..start + title.len()].fill(true);
                }
            }
        }
    }
    let prose: Vec<&str> = tokens
        .iter()
        .zip(&neutral)
        .filter_map(|(word, ignored)| (!ignored).then_some(*word))
        .collect();
    if !russian
        && (prose
            .iter()
            .any(|word| matches!(*word, "bonjour" | "merci" | "hola" | "gracias"))
            || prose.windows(2).any(|pair| {
                matches!(
                    pair,
                    ["je", "suis"]
                        | ["je", "peux"]
                        | ["voici", "votre"]
                        | ["esta", "es"]
                        | ["la", "disciplina"]
                        | ["tu", "equipo"]
                )
            }))
    {
        return false;
    }
    tokens
        .iter()
        .zip(neutral)
        .all(|(word, ignored)| ignored || allowed(word))
}

#[cfg(test)]
mod tests {
    use super::{matches, russian};
    use crate::alfe::ChatMessage;
    use std::sync::LazyLock;
    static CATALOG: LazyLock<swtor_core::Catalog> = LazyLock::new(swtor_core::Catalog::load);

    #[test]
    fn russian_stim_explanation_can_quote_its_official_stat_labels() {
        let text = "Синий Advanced Kyrprax Fortitude Stim даёт +264 Endurance и +109 Defense Rating.";
        assert!(matches(text, true, &CATALOG));
        assert!(!matches(&format!("{text} You should use it."), true, &CATALOG));
    }

    fn chat(turns: &[(&str, &str)]) -> Vec<ChatMessage> {
        turns
            .iter()
            .map(|(role, content)| ChatMessage {
                role: (*role).into(),
                content: (*content).into(),
            })
            .collect()
    }

    #[test]
    fn language_follows_latest_real_user_phrase_and_ignores_assistant() {
        let mut turns = chat(&[
            ("user", "собери билд на сина танка"),
            ("assistant", "Which discipline do you want?"),
            ("user", "Darkness"),
        ]);
        assert!(russian(&turns));
        turns.push(ChatMessage {
            role: "user".into(),
            content: "Please save this build".into(),
        });
        assert!(!russian(&turns));
        turns.push(ChatMessage {
            role: "user".into(),
            content: "теперь покажи мой инвентарь".into(),
        });
        assert!(russian(&turns));
    }

    #[test]
    fn neutral_titles_numbers_and_symbols_inherit_in_both_directions() {
        for neutral in [
            "Darkness/Kinetic Combat",
            "Assassin",
            "Advanced Kyrprax Fortitude Stim",
            "344 + 286!",
            "?",
            "",
        ] {
            assert!(
                russian(&chat(&[("user", "собери мне билд"), ("user", neutral)])),
                "{neutral}"
            );
            assert!(
                !russian(&chat(&[
                    ("user", "build my character"),
                    ("assistant", "Выбери дисциплину"),
                    ("user", neutral)
                ])),
                "{neutral}"
            );
        }
        assert!(!russian(&[]));
    }

    #[test]
    fn new_chat_uses_bare_name_script_only_when_no_real_user_language_exists() {
        for text in ["син танк", "даркнесс", "??? даркнесс 344"] {
            assert!(russian(&chat(&[("user", text)])), "{text}");
            assert!(
                !russian(&chat(&[("user", "Please build a tank"), ("user", text)])),
                "{text}"
            );
        }
        assert!(!russian(&chat(&[("user", "Darkness")])));
        assert!(russian(&chat(&[
            ("user", "Собери танка"),
            ("user", "Darkness")
        ])));
    }

    #[test]
    fn counts_phrase_words_not_foreign_item_titles_or_slang() {
        for text in [
            "купи Advanced Kyrprax Fortitude Stim",
            "покажи Rakata Duelist's Helmet",
            "собери билд Innovative Ordnance/Assault Specialist",
            "купи два Advanced Accuraccy Augmnt 74",
            "сохрани билд под названием \"The Best Build In The Whole Galaxy\"",
        ] {
            assert!(russian(&chat(&[("user", text)])), "{text}");
        }
        for text in [
            "please build сина танка",
            "can you equip two items for джага?",
            "show my хил gear",
            "buy два аугмента для сина",
        ] {
            assert!(!russian(&chat(&[("user", text)])), "{text}");
        }
    }

    #[test]
    fn rejects_foreign_paragraph_after_short_correct_introduction() {
        assert!(!matches("Готово.\n\nThe correct discipline for your build is Darkness. Let me prepare the actions for your build.", true, &CATALOG));
        assert!(!matches(
            "Done.\n\nТвой билд собран и все предметы уже установлены.",
            false,
            &CATALOG
        ));
        assert!(!matches("Билд собран.\n这是你的装备。", true, &CATALOG));
        assert!(!matches(
            "Your build is ready.\n这是你的装备。",
            false,
            &CATALOG
        ));
    }

    #[test]
    fn accepts_target_prose_with_canonical_names_and_swtor_terms() {
        for text in [
            "Билд собран. Assassin — Darkness. Экипировано: 14. Аугментов: 14.",
            "Куплен Advanced Kyrprax Fortitude Stim. Rakata Duelist's Helmet: 344.",
            "Для сина танка: Darkness/Kinetic Combat, PvE, DPS, SWTOR 7.0.",
            "AlfeAI: Ollama HTTP 503. Проверь ALFE_BASE_URL и ALFE_MODEL. JSON, SQLite, Rust, llama.cpp.",
        ] {
            assert!(matches(text, true, &CATALOG), "{text}");
        }
        for text in [
            "Your Assassin build is ready. Darkness/Kinetic Combat: 14 items.",
            "For сина танка, equip Advanced Kyrprax Fortitude Stim.",
            "Darkness/Kinetic Combat · 344 / 286 · 14",
            "14 + 14",
        ] {
            assert!(matches(text, false, &CATALOG), "{text}");
        }
    }

    #[test]
    fn rejects_empty_rewrites_and_unambiguous_foreign_latin_prose() {
        for text in [
            "",
            "?",
            "...",
            "Done.\n\nVoici votre equipement.",
            "Done.\n\nHola, esta es la disciplina.",
        ] {
            assert!(!matches(text, false, &CATALOG), "{text}");
        }
        assert!(matches("344", true, &CATALOG));
    }

    #[test]
    fn does_not_ignore_individual_words_from_multiword_names() {
        assert!(!matches(
            "Готово. The helmet is ready for your character.",
            true,
            &CATALOG
        ));
        assert!(!matches(
            "Ready. Сначала выбери свой предмет.",
            false,
            &CATALOG
        ));
        // A custom caller-provided item must be treated as one complete neutral title.
        let mut catalog = (*CATALOG).clone();
        let mut item = catalog.items[0].clone();
        item.name = "The Long Title Of A Very Rare Item".into();
        catalog.items.push(item);
        assert!(matches(
            "Куплен The Long Title Of A Very Rare Item.",
            true,
            &catalog
        ));
        assert!(!matches("Куплен. The item is ready.", true, &catalog));
    }
}
