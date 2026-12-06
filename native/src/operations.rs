use crate::{CalculatorWindow, OperationsController, PylonRow};
use slint::{ComponentHandle, Model, VecModel};
use std::rc::Rc;

const COLORS: [i32; 6] = [0, 1, 2, 3, 4, 5];
const LEVELS: usize = 4;
const UNKNOWN_STEPS: i32 = -1;

impl PylonRow {
    fn preview(target: i32, center: i32) -> Self {
        Self {
            target,
            center,
            target_chosen: false,
            center_chosen: false,
            left_steps: UNKNOWN_STEPS,
            right_steps: UNKNOWN_STEPS,
        }
    }

    fn select_color(&mut self, center: bool, color: i32) {
        if !COLORS.contains(&color) {
            return;
        }
        if center {
            self.center = color;
            self.center_chosen = true;
        } else {
            self.target = color;
            self.target_chosen = true;
        }
        if self.target_chosen && self.center_chosen {
            let cycle = COLORS.len() as i32;
            self.left_steps = (self.center - self.target).rem_euclid(cycle);
            self.right_steps = (self.target - self.center).rem_euclid(cycle);
        }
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
        .map(|(target, center)| PylonRow::preview(target, center))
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
    fn both_colors_must_be_chosen_even_when_the_preview_already_matches() {
        for center_first in [false, true] {
            let mut row = PylonRow::preview(2, 2);
            assert_eq!((row.left_steps, row.right_steps), (-1, -1));
            row.select_color(center_first, 2);
            row.select_color(center_first, 2);
            assert_eq!(
                (row.target_chosen, row.center_chosen),
                (!center_first, center_first)
            );
            assert_eq!((row.left_steps, row.right_steps), (-1, -1));
            row.select_color(!center_first, 2);
            assert_eq!((row.left_steps, row.right_steps), (0, 0));
        }
    }

    #[test]
    fn each_turn_count_reaches_the_target_for_all_36_color_pairs() {
        for target in COLORS {
            for center in COLORS {
                let mut row = PylonRow::preview(0, 0);
                row.select_color(false, target);
                row.select_color(true, center);
                assert_eq!((row.target, row.center), (target, center));
                assert!((0..6).contains(&row.left_steps) && (0..6).contains(&row.right_steps));
                assert_eq!((center - row.left_steps).rem_euclid(6), target);
                assert_eq!((center + row.right_steps) % 6, target);
            }
        }
    }

    #[test]
    fn a_single_correction_can_change_direction_tie_or_match() {
        let mut row = PylonRow::preview(4, 3);
        row.select_color(false, 0);
        row.select_color(true, 5);
        assert_eq!((row.left_steps, row.right_steps), (5, 1));
        row.select_color(true, 3);
        assert_eq!((row.left_steps, row.right_steps), (3, 3));
        row.select_color(false, 2);
        assert_eq!((row.left_steps, row.right_steps), (1, 5));
        row.select_color(false, 3);
        assert_eq!((row.left_steps, row.right_steps), (0, 0));
    }

    #[test]
    fn invalid_color_does_not_confirm_a_random_preview() {
        let mut row = PylonRow::preview(1, 4);
        row.select_color(true, -1);
        row.select_color(false, 6);
        assert_eq!((row.target, row.center), (1, 4));
        assert!(!row.target_chosen && !row.center_chosen);
        assert_eq!((row.left_steps, row.right_steps), (-1, -1));
    }

    #[test]
    fn reset_generates_four_unconfirmed_rows_from_the_color_cycle() {
        let rows = random_rows();
        assert_eq!(rows.len(), 4);
        for (i, row) in rows.iter().enumerate() {
            assert!(COLORS.contains(&row.target) && COLORS.contains(&row.center));
            assert!(!rows[..i]
                .iter()
                .any(|r| r.target == row.target || r.center == row.center));
            assert!(!row.target_chosen && !row.center_chosen);
            assert_eq!((row.left_steps, row.right_steps), (-1, -1));
        }
    }
}
