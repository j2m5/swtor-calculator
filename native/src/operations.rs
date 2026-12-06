use crate::{CalculatorWindow, OperationsController, PylonRow};
use slint::{ComponentHandle, Model, VecModel};
use std::rc::Rc;

const COLORS: [i32; 6] = [0, 1, 2, 3, 4, 5];
const LEVELS: usize = 4;

impl PylonRow {
    fn new(target: i32, center: i32) -> Self {
        let cycle = COLORS.len() as i32;
        Self {
            target,
            center,
            left_steps: (center - target).rem_euclid(cycle),
            right_steps: (target - center).rem_euclid(cycle),
        }
    }

    fn select_color(&mut self, change_center: bool, color: i32) {
        if !COLORS.contains(&color) {
            return;
        }
        *self = if change_center {
            Self::new(self.target, color)
        } else {
            Self::new(color, self.center)
        };
    }
}

fn random_rows() -> Vec<PylonRow> {
    let mut edges = COLORS;
    let mut centers = COLORS;
    fastrand::shuffle(&mut edges);
    fastrand::shuffle(&mut centers);
    edges
        .into_iter()
        .zip(centers)
        .take(LEVELS)
        .map(|(target, center)| PylonRow::new(target, center))
        .collect()
}

pub fn attach(window: &CalculatorWindow) {
    let controller = window.global::<OperationsController>();
    let rows = Rc::new(VecModel::<PylonRow>::default());
    controller.set_rows(rows.clone().into());
    controller.on_reset({
        let rows = rows.clone();
        move || rows.set_vec(random_rows())
    });
    controller.on_select_color(move |index, center, color| {
        let index = index as usize;
        if let Some(mut row) = rows.row_data(index) {
            row.select_color(center, color);
            rows.set_row_data(index, row);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_click_uses_the_generated_color_of_the_other_palette() {
        let mut edges = PylonRow::new(2, 5);
        edges.select_color(false, 0);
        assert_eq!(
            (
                edges.target,
                edges.center,
                edges.left_steps,
                edges.right_steps
            ),
            (0, 5, 5, 1)
        );

        let mut center = PylonRow::new(2, 5);
        center.select_color(true, 2);
        assert_eq!(
            (
                center.target,
                center.center,
                center.left_steps,
                center.right_steps
            ),
            (2, 2, 0, 0)
        );
    }

    #[test]
    fn all_36_generated_color_pairs_have_their_turn_counts_before_any_click() {
        for target in COLORS {
            for center in COLORS {
                let row = PylonRow::new(target, center);
                assert_eq!((row.target, row.center), (target, center));
                assert!((0..6).contains(&row.left_steps) && (0..6).contains(&row.right_steps));
                assert_eq!((center - row.left_steps).rem_euclid(6), target);
                assert_eq!((center + row.right_steps) % 6, target);
            }
        }
    }

    #[test]
    fn a_single_correction_can_change_direction_tie_or_match() {
        let mut row = PylonRow::new(0, 5);
        assert_eq!((row.left_steps, row.right_steps), (5, 1));
        row.select_color(true, 3);
        assert_eq!((row.left_steps, row.right_steps), (3, 3));
        row.select_color(false, 2);
        assert_eq!((row.left_steps, row.right_steps), (1, 5));
        row.select_color(false, 3);
        assert_eq!((row.left_steps, row.right_steps), (0, 0));
    }

    #[test]
    fn invalid_color_preserves_the_displayed_colors_and_turn_counts() {
        let mut row = PylonRow::new(1, 4);
        row.select_color(true, -1);
        row.select_color(false, 6);
        assert_eq!((row.target, row.center), (1, 4));
        assert_eq!((row.left_steps, row.right_steps), (3, 3));
    }

    #[test]
    fn reset_generates_four_rows_with_turn_counts_from_the_color_cycle() {
        let rows = random_rows();
        assert_eq!(rows.len(), 4);
        for (i, row) in rows.iter().enumerate() {
            assert!(COLORS.contains(&row.target) && COLORS.contains(&row.center));
            assert!(!rows[..i]
                .iter()
                .any(|r| r.target == row.target || r.center == row.center));
            assert!((0..6).contains(&row.left_steps) && (0..6).contains(&row.right_steps));
            assert_eq!((row.center - row.left_steps).rem_euclid(6), row.target);
            assert_eq!((row.center + row.right_steps) % 6, row.target);
        }
    }
}
