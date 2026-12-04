//! Finite surface forms for normalized glossary tokens, never request stemming.

pub fn forms(word: &str) -> Vec<String> {
    let mut result = vec![word.to_owned()];
    // This API receives glossary tokens, not arbitrary text. Latin aliases,
    // short abbreviations, infinitives and indeclinable loanwords have no generated cases.
    if (word.chars().count() < 4
        && !matches!(word, "яды" | "син" | "сир" | "арс" | "дот" | "хил" | "бой"))
        || !word.chars().all(|c| ('а'..='я').contains(&c) || c == 'ё')
        || word.ends_with("ить")
        || word.ends_with("овать")
        || matches!(
            word,
            "коммандос" | "мандос" | "адвансед" | "инновейтив" | "кинетик"
        )
    {
        return result;
    }

    let (stem, endings): (&str, &[&str]) = if word == "стрелок" {
        (
            "стрелк",
            &["а", "у", "ом", "е", "и", "ов", "ам", "ами", "ах"],
        )
    } else if word == "бой" {
        ("бо", &["я", "ю", "ем", "е", "и", "ев", "ям", "ями", "ях"])
    } else if word == "ножи" {
        ("нож", &["ей", "ам", "ами", "ах"])
    } else if word == "яды" {
        ("яд", &["ов", "ам", "ами", "ах"])
    } else if let Some(stem) = word.strip_suffix("ый").or_else(|| word.strip_suffix("ой")) {
        (
            stem,
            &[
                "ого", "ому", "ым", "ом", "ая", "ую", "ой", "ое", "ые", "ых", "ыми",
            ],
        )
    } else if word.ends_with("кий") || word.ends_with("гий") || word.ends_with("хий") {
        (
            word.strip_suffix("ий").unwrap(),
            &[
                "ого", "ому", "им", "ом", "ая", "ую", "ой", "ое", "ие", "их", "ими",
            ],
        )
    } else if let Some(stem) = word.strip_suffix("ая") {
        (
            stem,
            &[
                "ой", "ую", "ого", "ому", "ым", "ом", "ый", "ое", "ые", "ых", "ыми",
            ],
        )
    } else if let Some(stem) = word.strip_suffix("ия") {
        (stem, &["ии", "ию", "ией", "иею", "иям", "иями", "иях"])
    } else if let Some(stem) = word.strip_suffix("ие") {
        (stem, &["ия", "ию", "ием", "ии", "иям", "иями", "иях"])
    } else if let Some(stem) = word.strip_suffix('а') {
        let last = stem.chars().last().unwrap();
        if "гкхжчшщ".contains(last) {
            (stem, &["и", "е", "у", "ой", "ою", "ам", "ами", "ах"])
        } else {
            (stem, &["ы", "е", "у", "ой", "ою", "ам", "ами", "ах"])
        }
    } else if let Some(stem) = word.strip_suffix('я') {
        (stem, &["и", "е", "ю", "ей", "ею", "ям", "ями", "ях"])
    } else if let Some(stem) = word.strip_suffix('ь') {
        if matches!(word, "тень" | "дрель" | "ненависть") || word.ends_with("ость")
        {
            (stem, &["и", "ью", "ей", "ям", "ями", "ях"])
        } else {
            (stem, &["я", "ю", "ем", "е", "и", "ей", "ям", "ями", "ях"])
        }
    } else if let Some(stem) = word.strip_suffix('й') {
        (stem, &["я", "ю", "ем", "е", "и", "ев", "ям", "ями", "ях"])
    } else if let Some(last) = word
        .chars()
        .last()
        .filter(|c| "бвгджзклмнпрстфхцчшщ".contains(*c))
    {
        if "гкхжчшщ".contains(last) {
            (word, &["а", "у", "ом", "е", "и", "ов", "ам", "ами", "ах"])
        } else {
            (word, &["а", "у", "ом", "е", "ы", "ов", "ам", "ами", "ах"])
        }
    } else {
        return result;
    };

    for ending in endings {
        let form = format!("{stem}{ending}");
        if !result.contains(&form) {
            result.push(form);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::forms;

    #[test]
    fn recognizes_declined_class_slang_without_losing_the_alias() {
        for (alias, expected) in [
            ("джага", "джаги"),
            ("джага", "джагу"),
            ("джага", "джагой"),
            ("сентинель", "сентинеля"),
            ("дрель", "дрели"),
            ("дрель", "дрелью"),
            ("тень", "тенью"),
            ("птшка", "птшки"),
            ("птшка", "птшкой"),
            ("негодяй", "негодяя"),
            ("часовой", "часового"),
            ("наемник", "наемником"),
            ("джаг", "джага"),
            ("син", "сина"),
        ] {
            let actual = forms(alias);
            assert!(actual.iter().any(|form| form == alias));
            assert!(
                actual.iter().any(|form| form == expected),
                "{alias}: missing {expected}"
            );
        }
    }

    #[test]
    fn recognizes_discipline_cases_and_descriptor_agreement() {
        for (alias, expected) in [
            ("задира", "задиру"),
            ("стрелок", "стрелка"),
            ("пиротехник", "пиротехника"),
            ("молния", "молнию"),
            ("резня", "резне"),
            ("защита", "защите"),
            ("концентрация", "концентрации"),
            ("ножи", "ножам"),
            ("яды", "ядах"),
            ("тень", "тенях"),
            ("бессмертие", "бессмертии"),
            ("танковый", "танковом"),
            ("бурстовый", "бурстовую"),
            ("дозорный", "дозорного"),
            ("ненависть", "ненавистью"),
        ] {
            assert!(
                forms(alias).iter().any(|form| form == expected),
                "{alias}: missing {expected}"
            );
        }
    }

    #[test]
    fn declines_short_role_nouns_and_sharpshooter_phrase_tokens() {
        for (alias, expected) in [
            ("дот", "дота"),
            ("хил", "хилом"),
            ("бой", "бою"),
            ("бой", "боя"),
            ("бой", "боем"),
            ("меткий", "меткого"),
            ("меткий", "меткому"),
            ("меткий", "метким"),
            ("меткий", "метком"),
            ("стрелок", "стрелку"),
            ("стрелок", "стрелком"),
        ] {
            assert!(
                forms(alias).iter().any(|form| form == expected),
                "{alias}: missing {expected}"
            );
        }
    }

    #[test]
    fn leaves_short_names_transcriptions_and_request_words_unchanged() {
        for word in [
            "ани",
            "анни",
            "io",
            "IO",
            "PowerTech",
            "пиро",
            "шадоу",
            "мерсенари",
            "ганнери",
            "коммандо",
            "коммандос",
            "фури",
            "фьюри",
            "леталити",
            "серенити",
            "дирти",
            "адвансед",
            "инновейтив",
            "собери",
            "дай",
            "для",
            "без",
            "123",
            "",
            "защита танк",
        ] {
            assert_eq!(forms(word), vec![word.to_owned()], "{word}");
        }
    }

    #[test]
    fn does_not_invent_removed_stems_or_impossible_soft_sign_cases() {
        for (alias, forbidden) in [
            ("джага", "джаг"),
            ("защита", "защит"),
            ("дрель", "дреля"),
            ("тень", "теня"),
            ("стрелок", "стрелока"),
            ("молния", "молние"),
        ] {
            assert!(
                !forms(alias).iter().any(|form| form == forbidden),
                "{alias}: invented {forbidden}"
            );
        }
    }
}
