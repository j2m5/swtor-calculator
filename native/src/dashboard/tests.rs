use super::*;

#[test]
fn empty_and_negative_ratings_have_no_hit_or_nan() {
    let values = [0, -30, 0];
    let portions = portions(&values);
    assert!(portions.iter().all(|p| *p == 0.0));
    assert_eq!(slice_at(&portions, 220.0, 100.0), None);
}

#[test]
fn pie_hit_uses_clockwise_angles_and_excludes_outside_circle() {
    let p = portions(&[1, 1, 0]);
    assert_eq!(slice_at(&p, 300.0, 220.0), Some(0));
    assert_eq!(slice_at(&p, 100.0, 220.0), Some(1));
    assert_eq!(slice_at(&p, 0.0, 0.0), None);
    assert_eq!(slice_at(&p, 220.0, 220.0), Some(0));
}

#[test]
fn extreme_ratings_do_not_overflow_and_axis_covers_values() {
    let p = portions(&[i64::MAX, i64::MAX, 0]);
    assert!((p[0] - 0.5).abs() < 1e-12);
    assert_eq!(axis_max(0), 1.0);
    assert_eq!(axis_max(501), 1000.0);
    assert!(axis_max(i64::MAX) >= i64::MAX as f64);
}

#[test]
fn one_nonzero_stat_draws_a_complete_circle_and_zero_has_no_path() {
    let path = wedge(0.0, 1.0);
    assert_eq!(path.matches("A 210 210").count(), 2);
    assert!(!path.contains("NaN"));
    assert_eq!(wedge(0.0, 0.0), "");
    assert_eq!(slice_at(&[1.0, 0.0], 220.0, 425.0), Some(0));
}

#[test]
fn pie_uses_unbuffed_values_in_original_store_order() {
    let s = Stats {
        mastery: 1,
        endurance: 2,
        power: 3,
        ft_power: 4,
        accuracy: 5,
        alacrity: 6,
        critical: 7,
        shield: 8,
        absorb: 9,
        defense: 10,
        buffed_mastery: 9999,
        ..Stats::default()
    };
    assert_eq!(pie_values(&s), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
}
