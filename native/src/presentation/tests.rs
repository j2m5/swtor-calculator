use super::*;
use std::collections::HashSet;

#[test]
fn all_greetings_and_all_other_purchase_lines_are_reachable() {
    let lines = VendorComments::load();
    fastrand::seed(314);
    let greetings: HashSet<_> = (0..512).map(|_| lines.greeting()).collect();
    assert_eq!(greetings.len(), lines.on_load.len());
    assert!(lines
        .on_buy
        .iter()
        .all(|sale| !greetings.contains(sale.as_str())));
    for previous in std::iter::once("").chain(lines.on_buy.iter().map(String::as_str)) {
        let actual: HashSet<_> = (0..128).map(|_| lines.after_purchase(previous)).collect();
        let eligible: HashSet<_> = lines
            .on_buy
            .iter()
            .map(String::as_str)
            .filter(|s| *s != previous)
            .collect();
        assert_eq!(actual, eligible);
    }
}

#[test]
fn selected_options_and_shop_share_original_ids_after_multiple_selections() {
    let catalog = Catalog::load();
    let mut filters = Filters::default();
    filters.toggle("category", "chest");
    filters.toggle("category", "helmet");
    filters.toggle("rating", "380");
    let visible = filters.visible(&catalog);
    assert_eq!(visible.len(), 24);
    assert!(visible.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(visible
        .iter()
        .all(|i| ["helmet", "chest"].contains(&catalog.items[*i].category.as_str())));
    assert_eq!(
        filters
            .options("category")
            .iter()
            .filter(|row| row.selected)
            .count(),
        2
    );
    filters.toggle("category", "chest");
    assert_eq!(filters.visible(&catalog).len(), 12);
    let active = Filters::default().visible(&catalog);
    assert!(active.iter().all(|&id| !catalog.items[id].name.starts_with("Rakata ")));
    assert!(active.iter().any(|&id| catalog.items[id].name == "Advanced Accuracy Augment 74"));
    assert!(active.iter().any(|&id| catalog.items[id].name == "Crest of the Dread Master"));
    assert_eq!(active.len() + 106, catalog.items.len());
}

#[test]
fn rating_filter_exposes_all_active_augment_ratings_once_and_filters_original_ids() {
    let catalog = Catalog::load();
    let mut filters = Filters::default();
    let options = filters.options("rating");
    let values: Vec<_> = options.iter().map(|row| row.value.to_string()).collect();
    assert_eq!(&values[..2], ["340", "380"]);
    let mut expected = vec![340, 380];
    let mut augment_ratings: Vec<_> = catalog.items.iter()
        .filter(|item| item.category == "augment" && !item.is_archived())
        .map(|item| item.rating).collect();
    augment_ratings.sort_unstable();
    augment_ratings.dedup();
    for rating in augment_ratings {
        if !expected.contains(&rating) { expected.push(rating); }
    }
    assert_eq!(values, expected.iter().map(u32::to_string).collect::<Vec<_>>());
    assert!(!values.iter().any(|value| value == "344"));
    for rating in [276, 286, 296, 300, 302, 310, 318] {
        filters.toggle("rating", &rating.to_string());
        let visible = filters.visible(&catalog);
        assert!(!visible.is_empty());
        assert!(visible.iter().all(|&id| catalog.items[id].rating == rating));
        assert!(filters.options("rating").iter().any(|row| row.value.as_str() == rating.to_string() && row.selected));
        filters.toggle("rating", &rating.to_string());
    }
    filters.toggle("rating", "344");
    assert!(filters.ratings.is_empty());
}

#[test]
fn rating_filter_includes_new_catalog_augment_tiers_and_deduplicates_shared_ratings() {
    let mut catalog = Catalog::load();
    let mut next_tier = catalog.items.iter().find(|item| item.is_pvp_augment()).unwrap().clone();
    next_tier.rating = 278;
    catalog.items.push(next_tier.clone());
    catalog.items.push(next_tier);
    let mut filters = Filters::for_catalog(&catalog);
    assert_eq!(filters.options("rating").iter().filter(|row| row.value == "278").count(), 1);
    filters.toggle("rating", "278");
    assert_eq!(filters.visible(&catalog), [catalog.items.len() - 2, catalog.items.len() - 1]);
}

#[test]
fn rating_filter_exposes_380_and_selects_only_the_new_shop_items() {
    let catalog = Catalog::load();
    let mut filters = Filters::default();
    filters.toggle("rating", "380");
    assert!(filters.options("rating").iter().all(|row| row.value != "344"));
    assert!(filters.options("rating").iter().any(|row| row.value == "380" && row.selected));
    filters.toggle("category", "ear");
    let entries = filters.visible(&catalog);
    assert!(entries.iter().any(|&id| catalog.items[id].name == "Kalikoran Adept Device"));
    assert!(entries.iter().all(|&id| catalog.items[id].category == "ear" && catalog.items[id].rating == 380));
}

#[test]
fn name_filter_matches_item_labels_and_aliases_with_other_filters() {
    let catalog = Catalog::load();
    let mut filters = Filters::default();
    let names = |filters: &Filters| {
        filters
            .visible(&catalog)
            .into_iter()
            .map(|id| catalog.items[id].name.as_str())
            .collect::<Vec<_>>()
    };
    filters.name = "  DfUl MaS  ".into();
    assert_eq!(names(&filters), ["Dread Guard's Corrupted Mask"]);
    filters.toggle("rating", "380");
    assert!(names(&filters).is_empty());
    filters.toggle("category", "helmet");
    filters.name = "r's hEAdgEaR (ACCu".into();
    assert_eq!(names(&filters), ["Kalikoran Decimator's Headgear"]);
    filters.name = "  ".into();
    assert_eq!(names(&filters).len(), 12);
    filters = Filters::default();
    filters.name = "Rakata".into();
    assert!(names(&filters).is_empty());
    filters.toggle("category", "augment");
    filters.toggle("quality", "prototype");
    for (grade, rating) in [("73", 276), ("83", 296)] {
        filters.name = format!("augment {grade}").into();
        let visible = filters.visible(&catalog);
        assert_eq!(visible.iter().filter(|&&id| catalog.items[id].is_pve_augment()).count(), 7);
        assert!(visible.iter().all(|&id| catalog.items[id].rating == rating));
    }
    filters.name = "combative critical augment 73".into();
    assert_eq!(names(&filters), ["Combative Critical Augment 73"]);
}

#[test]
fn shop_labels_identify_the_tertiary_on_every_decimator_helmet() {
    let catalog = Catalog::load();
    let mut icons = Icons::default();
    let mut names = Vec::new();
    for (index, item) in catalog.items.iter().enumerate() {
        if item.category == "helmet" && item.name.starts_with("Kalikoran Decimator's ") {
            icons.0.insert(item.icon.clone(), Image::default());
            names.push(item_row(index, item, &mut icons).name.to_string());
        }
    }
    names.sort();
    assert_eq!(
        names,
        [
            "Kalikoran Decimator's Headgear (Accuracy)",
            "Kalikoran Decimator's Headgear (Alacrity)",
            "Kalikoran Decimator's Headgear (Critical)",
        ]
    );
}

#[test]
fn displayed_stats_preserve_group_order_rounding_and_units() {
    let catalog = Catalog::load();
    let stats = stat_rows(&Character::default().stats(&catalog));
    let value = |group: &str, label: &str| {
        stats
            .iter()
            .find(|r| r.group == group && r.label == label)
            .unwrap()
            .value
            .as_str()
    };
    assert_eq!(stats.len(), 24);
    assert_eq!(value("Ratings", "Mastery"), "1443");
    assert_eq!(value("Ratings", "Accuracy"), "0");
    assert_eq!(value("Ranged/Melee", "Accuracy"), "101.00%");
    assert_eq!(value("Force/Tech", "Energy regen rate"), "5.00");
    assert_eq!(value("Defense", "Health"), "122591");
}

#[test]
fn positive_expertise_is_displayed_as_a_raw_rating_without_changing_existing_rows() {
    let mut value = serde_json::to_value(Character::default().stats(&Catalog::load())).unwrap();
    value["expertise"] = serde_json::json!(260);
    let stats: Stats = serde_json::from_value(value).unwrap();
    let rows = stat_rows(&stats);
    assert_eq!(rows.len(), 25);
    let row = rows.iter().find(|r| r.label == "Expertise").unwrap();
    assert_eq!(row.group, "Ratings");
    assert_eq!(row.value, "260");
    assert_eq!(rows[9].label, "Health");
}
