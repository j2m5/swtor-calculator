use super::{
    inflection, profiles,
    rules::{class_aliases, discipline_contexts, ContextTarget},
    typo_distance, Discipline, Role,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::LazyLock,
};

struct Entry {
    profile: Discipline,
    class_sides: Vec<BTreeSet<String>>,
    names: Vec<Vec<String>>,
}

impl Entry {
    fn has_class(&self, word: &str) -> bool {
        self.class_sides.iter().any(|side| side.contains(word))
    }

    fn matches_classes(&self, wanted: &[Vec<&str>], rejected: &[&[&str]]) -> bool {
        let here = |group: &[&str]| group.iter().any(|word| self.has_class(word));
        if !wanted.iter().all(|group| here(group)) {
            return false;
        }
        if !rejected.iter().any(|group| here(group)) {
            return true;
        }
        // A rejected mirror pair is still playable if its other side is explicitly selected.
        self.class_sides.iter().any(|side| {
            let on_side = |group: &[&str]| group.iter().any(|&word| side.contains(word));
            wanted.iter().any(|group| on_side(group))
                && !rejected.iter().any(|group| on_side(group))
        })
    }
}

struct Index {
    entries: Vec<Entry>,
    lemmas: BTreeSet<String>,
    forms: BTreeMap<String, Vec<String>>,
    class_words: BTreeSet<String>,
    contexts: BTreeMap<String, usize>,
}

fn normalize(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

static INDEX: LazyLock<Index> = LazyLock::new(|| {
    let mut index = Index {
        entries: vec![],
        lemmas: BTreeSet::new(),
        forms: BTreeMap::new(),
        class_words: BTreeSet::new(),
        contexts: BTreeMap::new(),
    };
    for profile in profiles() {
        let class_sides: Vec<BTreeSet<String>> = profile
            .bound_to_class
            .split('/')
            .map(|class| {
                std::iter::once(class)
                    .chain(
                        class_aliases(&profile.bound_to_class, class)
                            .iter()
                            .map(String::as_str),
                    )
                    .map(normalize)
                    .collect()
            })
            .collect();
        let names: Vec<Vec<String>> = profile
            .name
            .split('/')
            .chain(profile.aliases.iter().map(String::as_str))
            .map(|name| tokens(&normalize(name)).map(str::to_owned).collect())
            .collect();
        index
            .class_words
            .extend(class_sides.iter().flatten().cloned());
        index.lemmas.extend(names.iter().flatten().cloned());
        index.entries.push(Entry {
            profile,
            class_sides,
            names,
        });
    }
    index.lemmas.extend(index.class_words.iter().cloned());
    for lemma in &index.lemmas {
        for surface in inflection::forms(lemma) {
            index.forms.entry(surface).or_default().push(lemma.clone());
        }
    }
    for (id, context) in discipline_contexts().iter().enumerate() {
        for term in &context.terms {
            for surface in inflection::forms(&normalize(term)) {
                index.contexts.insert(surface, id);
            }
        }
    }
    index
});

// Activity names often accompany a build. In particular «для рейда» must not
// become «для рейджа» merely because the latter is a valid form of Rage.
static ACTIVITIES: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
    [
        "рейд",
        "рейдовый",
        "операция",
        "арена",
        "флешпоинт",
        "соло",
        "solo",
        "raid",
        "raids",
        "raiding",
        "pvp",
        "pve",
        "пвп",
        "пве",
    ]
    .into_iter()
    .flat_map(inflection::forms)
    .collect()
});

fn spellings(word: &str) -> Vec<&'static str> {
    if let Some(lemma) = INDEX.lemmas.get(word) {
        return vec![lemma];
    }
    if let Some(exact) = INDEX.forms.get(word) {
        return exact.iter().map(String::as_str).collect();
    }
    // Ordinary request words and exact role descriptions shouldn't be corrected into names.
    if INDEX.contexts.contains_key(word)
        || ACTIVITIES.contains(word)
        || matches!(
            word,
            "билд"
                | "билда"
                | "собери"
                | "соберите"
                | "собрать"
                | "создай"
                | "хочу"
                | "мне"
                | "пожалуйста"
                | "полный"
                | "готовый"
                | "ситх"
                | "ситха"
                | "спек"
                | "спека"
                | "спеку"
                | "спеке"
                | "спеком"
                | "дисциплина"
                | "дисциплине"
                | "специализация"
                | "класс"
                | "класса"
                | "build"
                | "please"
                | "gear"
                | "spec"
                | "class"
                | "или"
        )
        || !(4..=48).contains(&word.chars().take(49).count())
        || !word.chars().all(char::is_alphabetic)
    {
        return vec![];
    }
    let mut best = usize::MAX;
    let mut result = BTreeSet::new();
    for (surface, lemmas) in &INDEX.forms {
        if let Some(distance) = typo_distance(word, surface) {
            if distance < best {
                best = distance;
                result.clear();
            }
            if distance == best {
                result.extend(lemmas.iter().map(String::as_str));
            }
        }
    }
    result.into_iter().collect()
}

fn role_term(word: &str) -> Option<Role> {
    match discipline_contexts()[*INDEX.contexts.get(word)?].target {
        ContextTarget::Role(role) => Some(role),
        ContextTarget::Disciplines(_) => None,
    }
}

impl Discipline {
    /// True for a glossary term that describes this discipline's role.
    pub fn recognizes_role(&self, word: &str) -> bool {
        role_term(&normalize(word)) == Some(self.role)
    }

    pub fn recognizes_word(&self, word: &str) -> bool {
        let word = normalize(word);
        if let Some(&hint) = INDEX.contexts.get(&word) {
            return discipline_contexts()[hint].target.applies_to(self);
        }
        INDEX
            .entries
            .iter()
            .find(|e| e.profile.name == self.name)
            .is_some_and(|entry| {
                spellings(&word)
                    .iter()
                    .any(|&w| entry.has_class(w) || entry.names.iter().flatten().any(|n| n == w))
            })
    }

    /// The class and discipline on the side specifically named by the player.
    pub fn mentioned_side(&self, query: &str) -> Option<(&str, &str)> {
        let entry = INDEX.entries.iter().find(|e| e.profile.name == self.name)?;
        let mut sides = BTreeSet::new();
        let text = normalize(query);
        let words: Vec<_> = tokens(&text).collect();
        for (i, &word) in words.iter().enumerate() {
            if exclusion_start(&words[..i]).is_some() {
                continue;
            }
            for lemma in spellings(word) {
                for (id, side) in entry.class_sides.iter().enumerate() {
                    if side.contains(lemma) {
                        sides.insert(id);
                    }
                }
            }
        }
        let mut sides = sides.into_iter();
        let side = sides.next()?;
        if sides.next().is_some() {
            return None;
        }
        Some((
            self.bound_to_class.split('/').nth(side)?,
            self.name.split('/').nth(side)?,
        ))
    }
}

/// A description like DoT or burst needs a class before it identifies a discipline.
pub fn needs_discipline_class(query: &str) -> bool {
    let query = normalize(query);
    let words: Vec<_> = tokens(&query).collect();
    words.iter().any(|w| {
        INDEX.contexts.get(*w).is_some_and(|&id| {
            matches!(
                discipline_contexts()[id].target,
                ContextTarget::Disciplines(_)
            )
        })
    }) && !words.iter().enumerate().any(|(i, w)| {
        exclusion_start(&words[..i]).is_none()
            && spellings(w).iter().any(|&s| INDEX.class_words.contains(s))
    })
}

// Match only local exclusion syntax; other request constraints (e.g. "без аугментов")
// must not change the polarity of a discipline named elsewhere.
fn exclusion_start(prefix: &[&str]) -> Option<usize> {
    match prefix {
        [.., "не" | "без" | "not" | "no" | "without" | "non"] => Some(prefix.len() - 1),
        [.., "not", "a" | "an" | "in" | "for"] | [.., "не", "в" | "на" | "для"] => {
            Some(prefix.len() - 2)
        }
        [.., "not", "in", "the"] => Some(prefix.len() - 3),
        _ => None,
    }
}

/// Return plausible canonical profiles, respecting explicit names, classes, and roles together.
pub fn search_disciplines(query: &str) -> Vec<Discipline> {
    let query = normalize(query);
    candidates(&tokens(&query).collect::<Vec<_>>(), |_, _| {})
}

/// Return the unique discipline and the words still to be checked by the build tool.
/// Only explicit class exclusions and "not X" disciplines of the selected class are consumed.
/// Equipment exclusions such as "без щита" must stay in the player's request.
pub fn resolve_build_terms(query: &str) -> Option<(Discipline, String)> {
    let query = normalize(query);
    let words: Vec<_> = tokens(&query).collect();
    let mut clauses = vec![];
    let mut found = candidates(&words, |kind, range| clauses.push((kind, range)));
    if found.len() != 1 {
        return None;
    }
    let profile = found.pop()?;
    if clauses.is_empty() {
        return Some((profile, query));
    }
    let mut keep = vec![true; words.len()];
    for (kind, mut range) in clauses {
        if matches!(kind, Exclusion::Discipline(id) if INDEX.entries[id].profile.bound_to_class != profile.bound_to_class)
            || !matches!(words[range.start], "не" | "not")
        {
            continue;
        }
        if range.start > 0
            && matches!(
                words[range.start - 1],
                "только" | "а" | "но" | "but" | "just" | "only"
            )
        {
            range.start -= 1;
        }
        if matches!(words.get(range.end).copied(), Some("а" | "но" | "but")) {
            range.end += 1;
        }
        keep[range].fill(false);
    }
    let rest = words
        .into_iter()
        .zip(keep)
        .filter_map(|(w, keep)| keep.then_some(w))
        .collect::<Vec<_>>()
        .join(" ");
    Some((profile, rest))
}

enum Exclusion {
    Class,
    Discipline(usize),
}

fn candidates(
    tokens: &[&str],
    mut excluded_clause: impl FnMut(Exclusion, Range<usize>),
) -> Vec<Discipline> {
    let mut words: Vec<_> = tokens.iter().map(|w| spellings(w)).collect();
    // Inside the class buff's full name, "Mark" does not name a second discipline.
    for (start, phrase) in tokens.windows(3).enumerate() {
        if phrase == ["mark", "of", "power"] {
            for options in &mut words[start..start + phrase.len()] {
                options.clear();
            }
        }
    }
    let mut classes: Vec<Vec<&str>> = vec![];
    let mut rejected_classes = vec![];
    let mut previous_class = None;
    let mut class_choice = false;
    for (i, options) in words.iter().enumerate() {
        if options.is_empty() || !options.iter().all(|&w| INDEX.class_words.contains(w)) {
            continue;
        }
        if let Some(start) = exclusion_start(&tokens[..i]) {
            if exclusion_start(&tokens[..start]).is_some() {
                return vec![];
            }
            rejected_classes.push(options.as_slice());
            excluded_clause(Exclusion::Class, start..i + 1);
        } else {
            // Only join alternatives between class names. A choice between pieces of gear
            // elsewhere in the order must not weaken the class constraint.
            let prefix = &tokens[..i];
            let connector = match prefix {
                [.., "или" | "либо" | "or"] => Some(1),
                [.., "или" | "либо", "на" | "для"] | [.., "or", "a" | "an"] => Some(2),
                _ => None,
            };
            if let Some(group) = classes
                .last_mut()
                .filter(|_| connector.is_some_and(|len| previous_class == i.checked_sub(len + 1)))
            {
                group.extend_from_slice(options);
                class_choice = true;
            } else {
                classes.push(options.clone());
            }
            previous_class = Some(i);
        }
    }
    let mut longest = vec![0; words.len()];
    let mut hits = Vec::new();
    let mut named = BTreeSet::new();
    let mut excluded = BTreeSet::new();
    for (id, entry) in INDEX.entries.iter().enumerate() {
        // With a tie between a class and discipline (e.g. "page" for Sage/Rage),
        // keep both meanings unless a separate class or role disambiguates it.
        if words.iter().enumerate().any(|(i, options)| {
            exclusion_start(&tokens[..i]).is_none()
                && options.iter().any(|&w| entry.has_class(w))
                && options.iter().any(|&w| !INDEX.class_words.contains(w))
        }) {
            named.insert(id);
        }
        for name in &entry.names {
            // In "мерк или опер медик", the role qualifies both classes.
            if class_choice
                && matches!(name.as_slice(), [class, role] if entry.has_class(class) && role_term(role).is_some())
            {
                continue;
            }
            for (start, window) in words.windows(name.len()).enumerate() {
                if window
                    .iter()
                    .zip(name)
                    .all(|(options, word)| options.contains(&word.as_str()))
                {
                    let span = start..start + name.len();
                    for width in &mut longest[span.clone()] {
                        *width = (*width).max(name.len());
                    }
                    hits.push((id, span));
                }
            }
        }
    }
    // A word inside a discipline name inherits that name's meaning and negation (e.g. "not Combat Medic").
    let hints: BTreeSet<_> = tokens
        .iter()
        .enumerate()
        .filter(|(i, _)| longest[*i] <= 1)
        .filter_map(|(i, word)| {
            let hint = *INDEX.contexts.get(*word)?;
            let excluded = exclusion_start(&tokens[..i]).is_some();
            Some((hint, excluded))
        })
        .collect();
    // "Kinetic Combat" takes precedence over its contained name "Combat".
    for (id, span) in hits {
        // With a class, "медик" describes its healer. A full name like "Combat Medic" stays specific.
        if !classes.is_empty() && span.len() == 1 && role_term(tokens[span.start]).is_some() {
            continue;
        }
        if longest[span.clone()].contains(&span.len()) {
            if let Some(start) = exclusion_start(&tokens[..span.start]) {
                // Double negatives and coordinated alternatives have uncertain scope.
                // Let the caller ask rather than treating a later name as affirmative.
                if exclusion_start(&tokens[..start]).is_some()
                    || tokens[..start]
                        .iter()
                        .rev()
                        .take_while(|&&word| !matches!(word, "а" | "but"))
                        .any(|&word| matches!(word, "или" | "or"))
                    || tokens[span.end..]
                        .iter()
                        .enumerate()
                        .take_while(|(_, &word)| !matches!(word, "а" | "but"))
                        .any(|(offset, &word)| {
                            matches!(word, "или" | "либо" | "or")
                                || matches!(word, "и" | "and")
                                    && !matches!(
                                        tokens.get(span.end + offset + 1).copied(),
                                        Some(
                                            "без"
                                                | "с"
                                                | "только"
                                                | "рейтинг"
                                                | "without"
                                                | "no"
                                                | "with"
                                                | "only"
                                                | "rating"
                                        )
                                    )
                        })
                {
                    return vec![];
                }
                excluded.insert(id);
                excluded_clause(Exclusion::Discipline(id), start..span.end);
            } else {
                named.insert(id);
            }
        }
    }
    if named.is_empty()
        && classes.is_empty()
        && (hints.is_empty()
            || hints.iter().any(|&(id, _)| {
                matches!(
                    discipline_contexts()[id].target,
                    ContextTarget::Disciplines(_)
                )
            }))
    {
        return vec![];
    }
    let matches: Vec<_> = INDEX
        .entries
        .iter()
        .enumerate()
        .filter(|(id, entry)| {
            (named.is_empty() || named.contains(id))
                && !excluded.contains(id)
                && entry.matches_classes(&classes, &rejected_classes)
                && hints.iter().all(|&(hint, excluded)| {
                    discipline_contexts()[hint]
                        .target
                        .applies_to(&entry.profile)
                        != excluded
                })
        })
        .map(|(_, entry)| entry.profile.clone())
        .collect();
    // A choice between classes never authorizes selecting the only compatible one for the player.
    if class_choice && matches.len() == 1 {
        return vec![];
    }
    matches
}
