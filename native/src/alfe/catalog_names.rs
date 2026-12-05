//! Conservative spelling matches retain source spans, so numeric name suffixes
//! never become purchase quantities. Catalog indexes always retain identity.
use std::collections::HashSet;
use swtor_core::{alfe::typo_distance, Catalog, Character};

pub(super) struct NameMatch {
    pub start: usize,
    pub end: usize,
    pub items: Vec<usize>,
    score: usize,
}

fn words(text: &str) -> Vec<(usize, usize, &str)> {
    let mut result = Vec::new();
    let mut start = None;
    for (offset, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            start.get_or_insert(offset);
        } else if let Some(begin) = start.take() {
            result.push((begin, offset, &text[begin..offset]));
        }
    }
    if let Some(begin) = start {
        result.push((begin, text.len(), &text[begin..]));
    }
    result
}

pub(super) fn full_names(text: &str, catalog: &Catalog) -> Vec<NameMatch> {
    match_names(text, catalog, false, |_| false)
}

/// Inspecting or keeping an owned piece can refer to an archived item by name.
pub(super) fn full_names_for_character(
    text: &str,
    catalog: &Catalog,
    character: &Character,
) -> Vec<NameMatch> {
    let owned: HashSet<_> = character
        .equipment
        .iter()
        .chain(&character.inventory)
        .flatten()
        .map(|piece| piece.item)
        .collect();
    match_names(text, catalog, false, |id| owned.contains(&id))
}

pub(super) fn numeric_conflicts(text: &str, catalog: &Catalog) -> Vec<usize> {
    match_names(text, catalog, true, |_| false)
        .into_iter()
        .flat_map(|m| m.items)
        .collect()
}

fn match_names(
    text: &str,
    catalog: &Catalog,
    allow_numeric_conflict: bool,
    include_archived: impl Fn(usize) -> bool,
) -> Vec<NameMatch> {
    let input = words(text);
    let mut found: Vec<NameMatch> = Vec::new();
    let titles = catalog
        .items
        .iter()
        .enumerate()
        .filter(|(id, item)| !item.is_archived() || include_archived(*id))
        .flat_map(|(id, item)| item.names().map(move |name| (id, name)));
    for (item, title) in titles {
        let name = title.to_lowercase().replace('ё', "е");
        let expected = words(&name);
        if expected.is_empty() || input.len() < expected.len() {
            continue;
        }
        let trailing_punctuation = &name[expected[expected.len() - 1].1..];
        for window in input.windows(expected.len()) {
            let score = window
                .iter()
                .zip(&expected)
                .try_fold(0, |sum, (typed, expected)| {
                    let distance = if allow_numeric_conflict
                        && typed.2.chars().all(|c| c.is_ascii_digit())
                        && expected.2.chars().all(|c| c.is_ascii_digit())
                    {
                        usize::from(typed.2 != expected.2)
                    } else {
                        typo_distance(typed.2, expected.2)?
                    };
                    let score = sum + distance;
                    (score <= 2).then_some(score)
                });
            let Some(score) = score else { continue };
            let start = window[0].0;
            let last_word_end = window[window.len() - 1].1;
            let end = if text[last_word_end..].starts_with(trailing_punctuation) {
                last_word_end + trailing_punctuation.len()
            } else {
                last_word_end
            };
            if let Some(existing) = found.iter_mut().find(|m| m.start == start && m.end == end) {
                if score < existing.score {
                    existing.items.clear();
                    existing.score = score;
                }
                if score == existing.score && !existing.items.contains(&item) {
                    existing.items.push(item);
                }
            } else {
                found.push(NameMatch {
                    start,
                    end,
                    items: vec![item],
                    score,
                });
            }
        }
    }
    // A longer complete title takes precedence over its contained short title.
    // Disjoint titles remain visible and require separate purchase clauses.
    let retained: Vec<_> = found
        .iter()
        .map(|m| {
            !found.iter().any(|other| {
                other.start <= m.start
                    && other.end >= m.end
                    && (other.start != m.start || other.end != m.end)
                    && other.score <= m.score
            })
        })
        .collect();
    found
        .into_iter()
        .zip(retained)
        .filter_map(|(m, keep)| keep.then_some(m))
        .collect()
}

pub(super) fn candidates(
    catalog: &Catalog,
    indexes: impl IntoIterator<Item = usize>,
) -> Vec<String> {
    let mut names: Vec<_> = indexes
        .into_iter()
        .filter_map(|i| {
            catalog
                .items
                .get(i)
                .filter(|item| !item.is_archived())
                .map(|item| item.name.clone())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

fn search_text(item: &swtor_core::Item) -> String {
    item.names()
        .chain([item.category.as_str(), item.statmodifiers.as_str()])
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(super) fn search(
    catalog: &Catalog,
    query: &str,
    category: &str,
    rating: Option<u64>,
) -> Vec<usize> {
    let eligible = |index: usize| {
        let entry = &catalog.items[index];
        !entry.is_archived()
            && (category.is_empty() || entry.category == category)
            && rating.is_none_or(|r| u64::from(entry.rating) == r)
    };
    let exact: Vec<_> = catalog
        .items
        .iter()
        .enumerate()
        .filter(|(index, entry)| {
            if !eligible(*index) {
                return false;
            }
            let searchable = search_text(entry);
            query.split_whitespace().all(|word| {
                if word.chars().all(|c| c.is_ascii_digit()) {
                    words(&searchable).iter().any(|token| token.2 == word)
                } else {
                    searchable.contains(word)
                }
            })
        })
        .map(|(index, _)| index)
        .collect();
    if !exact.is_empty() || query.is_empty() {
        return exact;
    }
    let query_words = words(query);
    if query_words.is_empty() {
        return vec![];
    }
    let mut best = usize::MAX;
    let mut found = Vec::new();
    for (index, entry) in catalog
        .items
        .iter()
        .enumerate()
        .filter(|(index, _)| eligible(*index))
    {
        let searchable = search_text(entry);
        let expected = words(&searchable);
        let score = query_words.iter().try_fold(0, |sum, typed| {
            let distance = expected
                .iter()
                .filter_map(|word| typo_distance(typed.2, word.2))
                .min()?;
            let score = sum + distance;
            (score <= 2).then_some(score)
        });
        if let Some(score) = score {
            if score < best {
                found.clear();
                best = score;
            }
            if score == best {
                found.push(index);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::{game_tools, validation, ChatMessage};
    use serde_json::json;
    use swtor_core::{alfe::GameAction, Catalog, Character};

    #[test]
    fn archived_name_resolution_is_scoped_to_items_in_this_characters_save() {
        let catalog = test_catalog(&["Rakata Force Lord's Helmet", "Rakata Pummeler's Helmet"]);
        let text = "keep rakata force lord's helmet";
        let mut current = Character::default();
        assert!(super::full_names_for_character(text, &catalog, &current).is_empty());
        current.inventory[3] = Some(swtor_core::OwnedItem { id: 8, item: 0 });
        let names = super::full_names_for_character(text, &catalog, &current);
        assert_eq!(names.first().expect("owned bag item").items, [0]);
        current.equipment[0] = current.inventory[3].take();
        let names = super::full_names_for_character(text, &catalog, &current);
        assert_eq!(names.first().expect("equipped item").items, [0]);
        assert!(super::full_names_for_character(
            "keep rakata pummeler's helmet",
            &catalog,
            &current
        )
        .is_empty());
        assert!(super::full_names(text, &catalog).is_empty());
    }

    #[test]
    fn archived_names_never_match_search_purchase_or_suggestions() {
        let catalog = Catalog::load();
        let archived = catalog
            .items
            .iter()
            .position(|item| item.name == "Rakata Force Lord's Helmet")
            .unwrap();
        assert!(super::full_names("buy Rakata Force Lord's Helmet", &catalog).is_empty());
        assert!(super::numeric_conflicts("buy Rakata Force Lord's Helmet", &catalog).is_empty());
        assert!(super::search(&catalog, "rakata", "", None).is_empty());
        assert!(super::search(&catalog, "rakta", "", None).is_empty());
        assert!(super::candidates(&catalog, [archived]).is_empty());
        assert!(super::search(&catalog, "", "", None)
            .iter()
            .all(|&id| !catalog.items[id].is_archived()));
        assert!(validation::named_purchase("buy Rakata Force Lord's Helmet", &catalog).is_none());
    }

    fn test_catalog(names: &[&str]) -> Catalog {
        Catalog {
            items: names
                .iter()
                .map(|name| {
                    serde_json::from_value(json!({
            "name": name, "category":"augment", "rating":300, "quality":"gold", "icon":"", "price":1
        })).unwrap()
                })
                .collect(),
        }
    }
    fn check(text: &str, item: usize, quantity: u32, catalog: &Catalog) -> Result<(), String> {
        let order = validation::OrderValidation::new(&[ChatMessage {
            role: "user".into(),
            content: text.into(),
        }]);
        let actions = [GameAction::Buy { item, quantity }];
        order.check(&actions, &[], &Character::default(), catalog)?;
        order.finish(&actions, catalog)
    }
    #[test]
    fn raid_mask_alias_resolves_one_real_helmet_for_search_and_purchase() {
        let catalog = Catalog::load();
        let mask = catalog
            .items
            .iter()
            .position(|i| i.name == "Dread Guard's Corrupted Mask")
            .expect("real mask");
        let crest = catalog
            .items
            .iter()
            .position(|i| i.name == "Crest of the Dread Master")
            .expect("real crest");
        for (name, id) in [
            ("Dreadful Mask", mask),
            ("Dread Guard's Corrupted Mask", mask),
            ("Crest of the Dread Master", crest),
        ] {
            let text = name.to_lowercase();
            assert_eq!(super::search(&catalog, &text, "helmet", Some(0)), [id]);
            assert!(check(&format!("купи {name}"), id, 1, &catalog).is_ok());
            assert!(check(
                &format!("купи {name}"),
                if id == mask { crest } else { mask },
                1,
                &catalog
            )
            .is_err());
        }
    }

    #[test]
    fn catalog_spelling_corrects_full_names_and_preserves_numeric_suffix() {
        let catalog = test_catalog(&[
            "Advanced Accuracy Augment 74",
            "Advanced Accuracy Augment 73",
        ]);
        assert!(check("купи два Advnaced Accurcy Augment 74", 0, 2, &catalog).is_ok());
        assert!(check("buy Advanced Accurcy Augment 74", 0, 1, &catalog).is_ok());
        assert!(check("buy two Advanced Accurcy Augment 74", 1, 2, &catalog).is_err());
    }
    #[test]
    fn catalog_spelling_ties_name_candidates_and_rejects_conflicts() {
        let catalog = test_catalog(&["Advanced Blast Augment 74", "Advanced Blest Augment 74"]);
        let error = check("buy two Advanced Blist Augment 74", 0, 2, &catalog).unwrap_err();
        assert!(error.contains("Advanced Blast Augment 74"), "{error}");
        assert!(error.contains("Advanced Blest Augment 74"), "{error}");
        assert!(check("buy two Advanced Blast Augment 74", 0, 2, &catalog).is_ok());
        assert!(check("buy two Advanced Blast Augment 74 index 1", 1, 2, &catalog).is_err());
        assert!(check(
            "buy two Advanced Blast Augment 74 rating 344",
            0,
            2,
            &catalog
        )
        .is_err());
    }
    #[test]
    fn catalog_spelling_search_respects_rating_and_exact_priority() {
        let catalog = test_catalog(&[
            "Advanced Accuracy Augment 74",
            "Advanced Accuracy Augment 73",
        ]);
        let result =
            game_tools::search(&catalog, &json!({"query":"Advnaced Accurcy Augment 74"})).unwrap();
        assert_eq!(result["total"], 1);
        assert_eq!(result["items"][0]["item"], 0);
        assert_eq!(
            game_tools::search(
                &catalog,
                &json!({"query":"Advnaced Accurcy Augment 74", "rating":344})
            )
            .unwrap()["total"],
            0
        );
    }
    #[test]
    fn catalog_spelling_does_not_guess_a_different_numeric_title() {
        let mut catalog = test_catalog(&["Advanced Accuracy Augment 74"]);
        catalog.items[0].stats.accuracy = 100;
        assert!(check("buy two Advanced Accuracy Augment 75", 0, 2, &catalog).is_err());
        let catalog = test_catalog(&["Advanced Accuracy Augment 174"]);
        assert_eq!(
            game_tools::search(&catalog, &json!({"query":"Advanced Accuracy Augment 74"})).unwrap()
                ["total"],
            0
        );
    }
    #[test]
    fn named_purchase_accepts_the_complete_parenthesized_variant() {
        let catalog = test_catalog(&[
            "Active Reload Package (Critical)",
            "Active Reload Package (Alacrity)",
        ]);
        assert!(matches!(
            validation::named_purchase("buy two Active Reload Package (Alacrity)!", &catalog),
            Some(Ok(GameAction::Buy {
                item: 1,
                quantity: 2
            }))
        ));
        assert!(validation::named_purchase(
            "buy Active Reload Package (Alacrity) and equip it",
            &catalog
        )
        .is_none());
    }

    #[test]
    fn catalog_spelling_literal_helper_and_guards() {
        let catalog = test_catalog(&["Advanced Accuracy Augment 74"]);
        for text in [
            "купи два Advnaced Accurcy Augment 74",
            "buy two Advanced Accurcy Augment 74!",
        ] {
            assert!(matches!(
                validation::named_purchase(text, &catalog),
                Some(Ok(GameAction::Buy {
                    item: 0,
                    quantity: 2
                }))
            ));
        }
        for text in [
            "don't buy two Advanced Accuracy Augment 74",
            "не купи два Advanced Accuracy Augment 74",
            "should I buy two Advanced Accuracy Augment 74?",
            "buy two Advanced Accuracy Augment 74 rating 344",
            "buy two Advanced Accuracy Augment 74 without augments",
            "buy two Advanced Accuracy Augment 74 and equip",
            "buy two Advanced Accuracy Augment 75",
            "buy two Advanced Accuracy Augment 74?",
        ] {
            assert!(
                validation::named_purchase(text, &catalog).is_none(),
                "{text}"
            );
        }
        let catalog = test_catalog(&["Advanced Blast Augment 74", "Advanced Blest Augment 74"]);
        assert_eq!(
            validation::named_purchase("buy two Advanced Blist Augment 74", &catalog)
                .unwrap()
                .unwrap_err()
                .len(),
            2
        );
    }
    #[test]
    fn catalog_spelling_history_and_competing_named_items_remain_grounded() {
        let catalog = test_catalog(&["Advanced Blast Augment 74", "Advanced Blest Augment 74"]);
        let order = validation::OrderValidation::new(&[
            ChatMessage {
                role: "assistant".into(),
                content: "Advanced Balst Augment 74".into(),
            },
            ChatMessage {
                role: "user".into(),
                content: "buy two of those".into(),
            },
        ]);
        assert!(order
            .check(
                &[GameAction::Buy {
                    item: 0,
                    quantity: 2
                }],
                &[],
                &Character::default(),
                &catalog
            )
            .is_ok());
        assert!(check(
            "buy two Advanced Blast Augment 74 or Advanced Blest Augment 74",
            0,
            2,
            &catalog
        )
        .is_err());
        let result =
            game_tools::search(&catalog, &json!({"query":"Advanced Blast Augment 74"})).unwrap();
        assert_eq!(result["total"], 1);
        let result =
            game_tools::search(&catalog, &json!({"query":"Advanced Blist Augment 74"})).unwrap();
        assert_eq!(result["total"], 2);
        assert_eq!(result["items"][0]["name"], "Advanced Blast Augment 74");
    }
    #[test]
    fn catalog_spelling_real_catalog_has_one_canonical_accuracy_augment() {
        let catalog = Catalog::load();
        let result =
            game_tools::search(&catalog, &json!({"query":"Advnaced Accurcy Augment 74"})).unwrap();
        assert_eq!(result["total"], 1);
        assert_eq!(result["items"][0]["name"], "Advanced Accuracy Augment 74");
        let index = result["items"][0]["item"].as_u64().unwrap() as usize;
        assert!(check("купи два Advnaced Accurcy Augment 74", index, 2, &catalog).is_ok());
    }
    #[test]
    fn catalog_spelling_literal_helper_accepts_implicit_one_and_whitespace() {
        let catalog = test_catalog(&["Advanced Accuracy Augment 74"]);
        for (text, expected) in [
            ("купи Advanced Accuraccy Augmnt 74", 1),
            ("  buy   Advanced  Accuracy  Augment 74  ", 1),
            ("  купи   два   Advanced  Accurcy   Augment 74!  ", 2),
        ] {
            assert!(
                matches!(validation::named_purchase(text, &catalog), Some(Ok(GameAction::Buy { item:0, quantity })) if quantity == expected),
                "{text}"
            );
        }
        for text in [
            "buy only Advanced Accuracy Augment 74",
            "buy Advanced Accuracy Augment 74 rating 344",
            "buy, two Advanced Accuracy Augment 74",
        ] {
            assert!(
                validation::named_purchase(text, &catalog).is_none(),
                "{text}"
            );
        }
        let catalog = test_catalog(&["Advanced Blast Augment 74", "Advanced Blest Augment 74"]);
        assert_eq!(
            validation::named_purchase("купи Advanced Blist Augment 74", &catalog)
                .unwrap()
                .unwrap_err()
                .len(),
            2
        );
    }
    #[test]
    fn catalog_spelling_malformed_literal_quantities_never_default_to_one() {
        let catalog = test_catalog(&[
            "Advanced Accuracy Augment 74",
            "Advanced Critical Augment 74",
        ]);
        for quantity in [
            "0", "109", "1.5", "-2", "-1.5", "дваа", "twwo", "zero", "ноль",
        ] {
            for command in ["buy", "купи"] {
                let text = format!("{command} {quantity} Advanced Accuraccy Augmnt 74");
                for (item, proposed) in [(0, 1), (0, 2), (1, 1)] {
                    let error = check(&text, item, proposed, &catalog).unwrap_err();
                    assert!(
                        error.contains("Clarify") && error.contains("quantity"),
                        "{text}: {error}"
                    );
                }
                assert!(validation::named_purchase(&text, &catalog).is_none());
            }
        }
        for (text, quantity) in [
            ("buy Advanced Accuracy Augment 74", 1),
            ("buy a Advanced Accuracy Augment 74", 1),
            ("buy twenty one Advanced Accuracy Augment 74", 21),
            ("buy twenty-one Advanced Accuracy Augment 74", 21),
            ("buy one hundred eight Advanced Accuracy Augment 74", 108),
            ("buy two Advanced Accuracy Augment 74 index 0 rating 300", 2),
        ] {
            assert!(check(text, 0, quantity, &catalog).is_ok(), "{text}");
        }
    }
}
