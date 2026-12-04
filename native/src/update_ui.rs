use crate::{
    updates::{InstallOutcome, Offer, Updater},
    CalculatorWindow,
};
use slint::ComponentHandle;
use std::{cell::RefCell, path::PathBuf, process::Command, rc::Rc};

#[derive(Debug, PartialEq)]
enum Action {
    None,
    Install,
    Launch,
}

fn action(state: &str, active_work: bool) -> Action {
    if active_work {
        return Action::None;
    }
    match state {
        "available" | "failed" => Action::Install,
        "launch-failed" | "restart-required" => Action::Launch,
        _ => Action::None,
    }
}

/// A single background check. Results enter Slint through its event queue.
pub fn attach(ui: &CalculatorWindow) {
    let Some(updater) = Updater::configured() else {
        return;
    };
    // Capture before the updater renames the running image on Windows.
    let executable = std::env::current_exe().map_err(|error| error.to_string());
    let offer = Rc::new(RefCell::new(None::<Offer>));
    ui.set_update_state("checking".into());

    let weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        if weak.upgrade().is_some_and(|ui| ui.get_update_busy()) {
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            slint::CloseRequestResponse::HideWindow
        }
    });

    let weak = ui.as_weak();
    let selected = offer.clone();
    let installer = updater.clone();
    ui.on_update_install(move || {
        let Some(ui) = weak.upgrade() else { return };
        match action(ui.get_update_state().as_str(), ui.get_update_work_active()) {
            Action::None => {}
            Action::Launch => relaunch(&ui, &executable),
            Action::Install => {
                let Some(offer) = selected.borrow().clone() else {
                    return;
                };
                ui.set_update_state("installing".into());
                ui.set_update_error("".into());
                let weak = ui.as_weak();
                let installer = installer.clone();
                let executable = executable.clone();
                std::thread::spawn(move || {
                    let result = installer.install(&offer);
                    let _ = weak.upgrade_in_event_loop(move |ui| match result {
                        Ok(InstallOutcome::Updated) => relaunch(&ui, &executable),
                        Ok(InstallOutcome::RestartRequired(message)) => {
                            ui.set_update_error(message.into());
                            ui.set_update_state("restart-required".into());
                        }
                        Err(error) => {
                            ui.set_update_error(error.into());
                            ui.set_update_state("failed".into());
                        }
                    });
                });
            }
        }
    });

    let weak = ui.as_weak();
    // Rc remains on the event-loop thread; only the network result crosses threads.
    let (sender, receiver) = std::sync::mpsc::channel();
    ui.on_update_check_result(move || {
        let Ok(result) = receiver.try_recv() else {
            return;
        };
        let Some(ui) = weak.upgrade() else { return };
        match result {
            Ok(Some(found)) => {
                let found: Offer = found;
                ui.set_update_version(found.version.clone().into());
                *offer.borrow_mut() = Some(found);
                ui.set_update_state("available".into());
            }
            // Offline startup is silent, and does not change calculator behavior.
            Ok(None) | Err(_) => ui.set_update_state("idle".into()),
        }
    });
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = updater.check();
        if sender.send(result).is_ok() {
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_update_check_result());
        }
    });
}

fn relaunch(ui: &CalculatorWindow, executable: &Result<PathBuf, String>) {
    let result = executable.as_ref().map_err(Clone::clone).and_then(|path| {
        Command::new(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    });
    match result {
        Ok(()) => {
            let _ = slint::quit_event_loop();
        }
        Err(error) => {
            ui.set_update_error(error.into());
            ui.set_update_state("launch-failed".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_clicks_cannot_start_a_second_install() {
        assert_eq!(action("available", false), Action::Install);
        assert_eq!(action("installing", false), Action::None);
    }

    #[test]
    fn failed_launch_retries_without_downloading_again() {
        assert_eq!(action("launch-failed", false), Action::Launch);
        assert_eq!(action("restart-required", false), Action::Launch);
        assert_eq!(action("failed", false), Action::Install);
    }

    #[test]
    fn active_work_defers_restart() {
        assert_eq!(action("available", true), Action::None);
        assert_eq!(action("launch-failed", true), Action::None);
        assert_eq!(action("restart-required", true), Action::None);
    }
}
