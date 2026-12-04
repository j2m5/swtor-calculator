//! Small, read-only terminology questions resolved from the shared SWTOR glossary.

pub(super) fn answer(question: &str) -> Option<String> {
    let question = question.trim().to_lowercase().replace('ё', "е");
    let question = question.trim_end_matches('?').trim();
    let (subject, russian) = if let Some(subject) = ["что значит ", "что означает ", "что такое "]
        .iter()
        .find_map(|prefix| question.strip_prefix(prefix))
    {
        (subject, true)
    } else if let Some(subject) = question.strip_prefix("what is ") {
        (subject, false)
    } else if let Some(subject) = question
        .strip_prefix("what does ")
        .and_then(|subject| subject.strip_suffix(" mean"))
    {
        (subject, false)
    } else {
        return None;
    };
    let subject = subject.trim();
    // Restrict this shortcut to a single term. Compound questions and commands
    // must reach the normal assistant rather than lose part of the user's intent.
    if subject.is_empty()
        || !subject
            .chars()
            .all(|c| c.is_alphanumeric() || c.is_whitespace() || c == '-' || c == '/')
    {
        return None;
    }
    let words: Vec<_> = subject
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let profiles = swtor_core::alfe::search_disciplines(subject);
    let first = profiles.first()?;
    // A class-only term can have three disciplines, but every subject token
    // must belong to every candidate. This rejects "dot merc and Arsenal".
    if profiles.iter().any(|profile| {
        profile.bound_to_class != first.bound_to_class
            || words.iter().any(|word| !profile.recognizes_word(word))
    }) {
        return None;
    }
    let subject_class = first.mentioned_side(subject).map(|(class, _)| class);
    let mut lines = vec![if profiles.len() == 1 {
        if russian {
            format!("«{subject}» — дисциплина {}.", first.name)
        } else {
            format!("“{subject}” means the {} discipline.", first.name)
        }
    } else if let Some(class) = subject_class {
        if russian {
            format!("«{subject}» — это {class}.")
        } else {
            format!("“{subject}” means {class}.")
        }
    } else if russian {
        format!(
            "«{subject}» — {}. Доступные дисциплины и их зеркала.",
            first.bound_to_class
        )
    } else {
        format!(
            "“{subject}” is a class in the {} mirror pair. Its disciplines:",
            first.bound_to_class
        )
    }];
    for profile in &profiles {
        let mut sides: Vec<_> = profile
            .bound_to_class
            .split('/')
            .zip(profile.name.split('/'))
            .collect();
        if let Some(side) = profile.mentioned_side(subject) {
            sides.sort_by_key(|candidate| *candidate != side);
        }
        lines.push(
            sides
                .into_iter()
                .map(|(class, discipline)| format!("{discipline} — {class}"))
                .collect::<Vec<_>>()
                .join(" · "),
        );
    }
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::answer;

    #[test]
    fn explains_russian_dot_merc_with_correct_mirrors() {
        let text = answer("что значит дот-мерк?").expect("known player term");
        assert!(text.contains("Innovative Ordnance/Assault Specialist"));
        assert!(text.contains("Innovative Ordnance — Mercenary"));
        assert!(text.contains("Assault Specialist — Commando"));
        assert!(text.contains("дисциплин"));
    }

    #[test]
    fn explains_class_slang_without_choosing_one_discipline() {
        let text = answer("что такое ганс?").expect("known class slang");
        assert!(text.starts_with("«ганс» — это Gunslinger."));
        assert!(text.contains("Virulence — Sniper"));
        assert!(text.contains("Dirty Fighting — Gunslinger"));
        assert!(text.contains("Engineering — Sniper"));
        assert!(text.contains("Marksmanship — Sniper"));
    }

    #[test]
    fn uses_question_language_for_english_equivalents() {
        for question in ["What is dot merc?", "What does dot merc mean?"] {
            let text = answer(question).expect("English term question");
            assert!(text.contains("discipline"));
            assert!(text.contains("Innovative Ordnance — Mercenary"));
            assert!(text.contains("Assault Specialist — Commando"));
        }
        let text = answer("What is Gunslinger?").expect("English class question");
        assert!(text.contains("Gunslinger"));
        assert!(text.contains("Dirty Fighting — Gunslinger"));
    }

    #[test]
    fn does_not_intercept_commands_unknown_terms_or_complex_advice() {
        for question in [
            "собери билд на дот-мерка",
            "что значит дот-мерк и собери билд?",
            "что такое ганс и купи аугменты?",
            "что значит дот-мерк? собери билд",
            "что значит дот-мерк и вируленс?",
            "что значит дот-мерк и арсенал?",
            "что такое неизвестный термин?",
            "что такое мерк для новичка и как им играть?",
            "What is dot merc and build one?",
            "What does dot merc mean and buy augments?",
            "What is Gunslinger? Equip a build.",
            "What is dot merc for PvP?",
            "What is an unknown class?",
            "What is better, dot merc or Arsenal?",
            "",
        ] {
            assert!(answer(question).is_none(), "must delegate: {question}");
        }
    }
}
