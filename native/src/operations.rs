#[derive(Clone, Debug, PartialEq)]
struct Pylon {
    target: [u8; 4],
    center: [u8; 4],
    committed: [bool; 4],
    current: i32,
}
impl Pylon {
    fn new(target: [u8; 4], center: [u8; 4]) -> Self {
        Self {
            target,
            center,
            committed: [false; 4],
            current: 3,
        }
    }
    fn calibrate(&mut self, row: usize, center: bool, direction: i32) {
        if row >= 4 || self.committed[row] || ![-1, 1].contains(&direction) {
            return;
        }
        let value = if center {
            &mut self.center[row]
        } else {
            &mut self.target[row]
        };
        *value = (*value as i32 + direction).rem_euclid(6) as u8;
    }
    fn rotate(&mut self, direction: i32) {
        if self.current >= 0 {
            self.calibrate(self.current as usize, true, direction);
        }
    }
    fn commit(&mut self) -> bool {
        if self.current < 0 {
            return false;
        }
        let row = self.current as usize;
        if self.target[row] != self.center[row] {
            return false;
        }
        self.committed[row] = true;
        self.current -= 1;
        true
    }
    fn steps(&self, row: usize) -> (u8, u8) {
        (
            (self.center[row] + 6 - self.target[row]) % 6,
            (self.target[row] + 6 - self.center[row]) % 6,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colors_wrap_both_directions_and_sides_stay_paired() {
        let mut p = Pylon::new([0, 1, 2, 3], [5, 4, 3, 2]);
        p.calibrate(0, false, -1);
        assert_eq!(p.target[0], 5);
        p.calibrate(0, false, 1);
        assert_eq!(p.target[0], 0);
        p.calibrate(0, true, 1);
        assert_eq!(p.center[0], 0);
    }
    #[test]
    fn mismatches_cannot_commit_and_success_locks_bottom_up() {
        let mut p = Pylon::new([0, 1, 2, 3], [0, 1, 2, 2]);
        assert!(!p.commit());
        assert_eq!(p.current, 3);
        p.rotate(1);
        assert!(p.commit());
        assert_eq!(p.current, 2);
        p.calibrate(3, false, 1);
        p.calibrate(3, true, -1);
        assert_eq!((p.target[3], p.center[3]), (3, 3));
        assert!(p.commit());
        assert!(p.commit());
        assert!(p.commit());
        assert_eq!(p.current, -1);
        let finished = p.clone();
        p.rotate(1);
        assert!(!p.commit());
        assert_eq!(p, finished);
    }
    #[test]
    fn hints_match_every_color_and_rotation_direction() {
        for target in 0..6 {
            for center in 0..6 {
                let p = Pylon::new([target; 4], [center; 4]);
                let (left, right) = p.steps(3);
                let mut l = p.clone();
                for _ in 0..left {
                    l.rotate(-1)
                }
                assert_eq!(l.center[3], target);
                let mut r = p.clone();
                for _ in 0..right {
                    r.rotate(1)
                }
                assert_eq!(r.center[3], target);
                assert!(left < 6 && right < 6);
            }
        }
    }
    #[test]
    fn invalid_rows_and_directions_do_nothing() {
        let mut p = Pylon::new([0, 1, 2, 3], [3, 2, 1, 0]);
        let original = p.clone();
        p.calibrate(4, false, 1);
        p.calibrate(usize::MAX, true, -1);
        p.calibrate(0, false, 2);
        p.rotate(0);
        assert_eq!(p, original);
    }
}

fn random_pylon() -> Pylon {
    let mut target = [0, 1, 2, 3, 4, 5];
    let mut center = target;
    fastrand::shuffle(&mut target);
    fastrand::shuffle(&mut center);
    Pylon::new(
        target[..4].try_into().unwrap(),
        center[..4].try_into().unwrap(),
    )
}

fn publish(window: &crate::CalculatorWindow, pylon: &Pylon) {
    use slint::ComponentHandle;
    let rows = (0..4)
        .map(|row| {
            let (left, right) = pylon.steps(row);
            crate::PylonRow {
                target: pylon.target[row] as i32,
                center: pylon.center[row] as i32,
                committed: pylon.committed[row],
                left_steps: left as i32,
                right_steps: right as i32,
            }
        })
        .collect::<Vec<_>>();
    let controller = window.global::<crate::OperationsController>();
    controller.set_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    controller.set_current_row(pylon.current);
}

pub fn attach(window: &crate::CalculatorWindow) {
    use slint::ComponentHandle;
    use std::{cell::RefCell, rc::Rc};
    let state = Rc::new(RefCell::new(random_pylon()));
    publish(window, &state.borrow());
    let controller = window.global::<crate::OperationsController>();
    {
        let weak = window.as_weak();
        let state = state.clone();
        controller.on_calibrate(move |row, center, direction| {
            let Some(window) = weak.upgrade() else { return };
            if window.global::<crate::OperationsController>().get_mode() != 0 {
                return;
            }
            state
                .borrow_mut()
                .calibrate(row as usize, center, direction);
            window
                .global::<crate::OperationsController>()
                .set_message("".into());
            publish(&window, &state.borrow());
        });
    }
    {
        let weak = window.as_weak();
        let state = state.clone();
        controller.on_rotate(move |direction| {
            let Some(window) = weak.upgrade() else { return };
            if window.global::<crate::OperationsController>().get_mode() != 1 {
                return;
            }
            state.borrow_mut().rotate(direction);
            window
                .global::<crate::OperationsController>()
                .set_message("".into());
            publish(&window, &state.borrow());
        });
    }
    {
        let weak = window.as_weak();
        let state = state.clone();
        let message_timer = slint::Timer::default();
        controller.on_commit(move || {
            let Some(window) = weak.upgrade() else { return };
            let controller = window.global::<crate::OperationsController>();
            if controller.get_mode() != 1 {
                return;
            }
            let message = if state.borrow().current < 0 {
                "Фиксация невозможна"
            } else if state.borrow_mut().commit() {
                "Фиксация ряда"
            } else {
                "Все цвета должны совпадать"
            };
            controller.set_message(message.into());
            publish(&window, &state.borrow());
            let weak = window.as_weak();
            message_timer.start(
                slint::TimerMode::SingleShot,
                std::time::Duration::from_secs(5),
                move || {
                    if let Some(window) = weak.upgrade() {
                        let controller = window.global::<crate::OperationsController>();
                        if controller.get_message() == message {
                            controller.set_message("".into());
                        }
                    }
                },
            );
        });
    }
    {
        let weak = window.as_weak();
        let state = state.clone();
        controller.on_reset(move || {
            let Some(window) = weak.upgrade() else { return };
            *state.borrow_mut() = random_pylon();
            window
                .global::<crate::OperationsController>()
                .set_message("".into());
            publish(&window, &state.borrow());
        });
    }
    {
        let weak = window.as_weak();
        controller.on_set_mode(move |mode| {
            if ![0, 1].contains(&mode) {
                return;
            }
            let Some(window) = weak.upgrade() else { return };
            window
                .global::<crate::OperationsController>()
                .set_mode(mode);
        });
    }
    {
        let weak = window.as_weak();
        let state = state.clone();
        controller.on_open_pylons(move || {
            let Some(window) = weak.upgrade() else { return };
            let controller = window.global::<crate::OperationsController>();
            if !controller.get_opened() {
                *state.borrow_mut() = random_pylon();
                controller.set_mode(0);
                controller.set_message("".into());
                publish(&window, &state.borrow());
            }
            controller.set_opened(true);
        });
    }
    {
        let weak = window.as_weak();
        controller.on_back(move || {
            let Some(window) = weak.upgrade() else { return };
            let controller = window.global::<crate::OperationsController>();
            controller.set_opened(false);
            controller.set_message("".into());
        });
    }
}
