use super::*;

#[test]
fn selected_options_and_shop_share_original_ids_after_multiple_selections() {
    let catalog = Catalog::load();
    let mut filters = Filters::default();
    filters.toggle("category", "chest");
    filters.toggle("category", "helmet");
    filters.toggle("rating", "344");
    let visible = filters.visible(&catalog);
    assert_eq!(visible.len(), 20);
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
    assert_eq!(filters.visible(&catalog).len(), 10);
    assert_eq!(
        Filters::default().visible(&catalog),
        (0..176).collect::<Vec<_>>()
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
