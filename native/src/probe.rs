//! Optional benchmark bridge: normal launches do not install a timer.
use crate::{measurement::Measurement, CalculatorWindow};
use slint::{ComponentHandle, Model, Timer, TimerMode};
use std::{cell::Cell, time::Duration};

/// Keep the returned timer alive alongside the window's event loop.
pub fn attach(ui: &CalculatorWindow) -> Option<Timer> {
    let measurement = Measurement::from_env()?;
    let weak = ui.as_weak();
    let failed = Cell::new(false);
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(5), move || {
        if failed.get() {
            return;
        }
        let Some(ui) = weak.upgrade() else { return };
        let result = measurement.command().and_then(|command| {
            if let Some(command) = command {
                execute(&ui, &measurement, &command)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            failed.set(true);
            eprintln!("Measurement probe stopped: {error}");
            if let Err(error) = measurement.acknowledge("error", 0, 0, 0) {
                eprintln!("Could not publish probe failure: {error}");
            }
        }
    });
    Some(timer)
}

struct Snapshot {
    catalog: Vec<i32>,
    bag: Vec<i32>,
    gear: Vec<i32>,
    accuracy: i64,
    shop_scroll_y: f32,
}

fn snapshot(ui: &CalculatorWindow) -> Result<Snapshot, String> {
    let catalog = ui.get_shop_rows().iter().map(|row| row.id).collect();
    let bag: Vec<i32> = ui
        .get_bag_rows()
        .iter()
        .map(|row| if row.occupied { row.item.id } else { -1 })
        .collect();
    let gear: Vec<i32> = ui
        .get_gear_rows()
        .iter()
        .map(|row| if row.occupied { row.item.id } else { -1 })
        .collect();
    if bag.len() < 108 || gear.len() != 14 {
        return Err("displayed slot models must contain at least 108 bag and 14 gear slots".into());
    }
    let accuracy_row = ui
        .get_stat_rows()
        .iter()
        .find(|row| row.group.as_str() == "Ratings" && row.label.as_str() == "Accuracy")
        .ok_or("displayed Ratings/Accuracy row is missing")?;
    let accuracy = accuracy_row
        .value
        .parse::<i64>()
        .map_err(|error| format!("displayed Accuracy is not an integer: {error}"))?;
    Ok(Snapshot {
        catalog,
        bag,
        gear,
        accuracy,
        shop_scroll_y: ui.get_shop_scroll_offset(),
    })
}

fn execute(ui: &CalculatorWindow, measurement: &Measurement, command: &str) -> Result<(), String> {
    let before = snapshot(ui)?;
    match command {
        "inspect" => {
            let dialogs = ui.global::<crate::Dialogs>();
            let alfe = ui.global::<crate::AlfeController>();
            let alfe_chats: Vec<_> = alfe
                .get_chats()
                .iter()
                .map(|row| {
                    serde_json::json!({
                        "id": row.id.as_str(), "title": row.title.as_str(),
                        "preview": row.preview.as_str(), "updated": row.updated.as_str(),
                    })
                })
                .collect();
            let alfe_messages: Vec<_> = alfe
                .get_messages()
                .iter()
                .map(|row| serde_json::json!({
                    "id": row.id.as_str(), "role": row.role.as_str(),
                    "text": row.text.as_str(), "time": row.time.as_str(),
                    "pending": row.pending,
                    "options": row.options.iter().map(|option| option.to_string()).collect::<Vec<_>>(),
                    "choices_active": row.choices_active,
                    "visible_words": row.text.split_whitespace().count(),
                }))
                .collect();
            let displayed_equipment: Vec<_> = ui
                .get_gear_rows()
                .iter()
                .map(|row| {
                    serde_json::json!({"occupied":row.occupied,"item":row.item.id,
                    "name":row.item.name.as_str(),"rating":row.item.rating.as_str(),
                    "detail":row.item.detail.as_str()})
                })
                .collect();
            let displayed_bag: Vec<_> = ui
                .get_bag_rows()
                .iter()
                .map(|row| {
                    serde_json::json!({"occupied":row.occupied,"item":row.item.id,
                    "name":row.item.name.as_str(),"detail":row.item.detail.as_str()})
                })
                .collect();
            let saved_builds: Vec<_> = ui
                .get_saved_builds()
                .iter()
                .map(|row| serde_json::json!({"key":row.key.as_str(),"name":row.name.as_str()}))
                .collect();
            let buffs: Vec<_> = ui
                .get_buff_rows()
                .iter()
                .map(|row| serde_json::json!({"label":row.label.as_str(),"active":row.active}))
                .collect();
            return measurement.inspect(
                &before.bag,
                &before.gear,
                before.accuracy,
                &before.catalog,
                before.shop_scroll_y,
                ui.get_vendor_comment().as_str(),
                serde_json::json!({
                    "active_page": format!("{:?}", ui.get_page()),
                    "update": {
                        "state": ui.get_update_state().as_str(),
                        "current_version": ui.get_app_version().as_str(),
                        "target_version": ui.get_update_version().as_str(),
                        "error": ui.get_update_error().as_str(),
                        "expanded": ui.get_update_expanded(),
                        "busy": ui.get_update_busy(),
                        "visible": ui.get_update_visible(),
                    },
                    "dialog_kind": format!("{:?}", dialogs.get_kind()),
                    "dialog_value": dialogs.get_value().as_str(),
                    "dialog_error": dialogs.get_error().as_str(),
                    "saved_build_count": saved_builds.len(),
                    "saved_builds": saved_builds,
                    "status": ui.get_status().as_str(),
                    "balance": ui.get_balance().as_str(),
                    "buffs": buffs,
                    "alfe": {
                        "opened": alfe.get_opened(),
                        "selected_id": alfe.get_selected_id().as_str(),
                        "title": alfe.get_title().as_str(),
                        "draft": alfe.get_draft().as_str(),
                        "pending": alfe.get_pending(),
                        "undo_id": alfe.get_undo_id().as_str(),
                        "status": alfe.get_status().as_str(),
                        "revealing": alfe.get_revealing(),
                        "retryable": alfe.get_retryable(),
                        "scroll_generation": alfe.get_scroll_generation(),
                        "chats": alfe_chats,
                        "messages": alfe_messages,
                        "displayed_equipment": displayed_equipment,
                        "displayed_bag": displayed_bag,
                    },
                }),
            );
        }
        "ready" => {}
        "purchase" => {
            validate_benchmark(
                "ready",
                &before.catalog,
                &before.bag,
                &measurement.shop_ids,
            )?;
            // Same callback used by the shop TouchArea's ordinary right click.
            ui.invoke_buy(before.catalog[0]);
        }
        "fill" => {
            validate_benchmark(
                "purchase",
                &before.catalog,
                &before.bag,
                &measurement.shop_ids,
            )?;
            for index in 1..108 {
                ui.invoke_buy(before.catalog[index]);
            }
        }
        _ => return Err(format!("unsupported probe command: {command}")),
    }
    // Callbacks synchronously refresh the real window models. The timer callback
    // is dispatched by the shown window's event loop. Timestamp immediately after
    // rereading and verifying those models; this is not a frame-presentation probe.
    let after = snapshot(ui)?;
    validate_benchmark(command, &after.catalog, &after.bag, &measurement.shop_ids)?;
    measurement.acknowledge(
        command,
        after.catalog.len(),
        after.bag.len(),
        after.bag.iter().filter(|id| **id >= 0).count(),
    )
}

fn validate_benchmark(
    phase: &str,
    catalog: &[i32],
    bag: &[i32],
    expected_ids: &[i32],
) -> Result<(), String> {
    if catalog != expected_ids || catalog.len() < 108 || bag.len() != 108 {
        return Err(
            "benchmark requires the complete shop in catalog order and 108 inventory slots".into(),
        );
    }
    let valid = match phase {
        "ready" => bag.iter().all(|id| *id == -1),
        "purchase" => bag[0] == catalog[0] && bag[1..].iter().all(|id| *id == -1),
        "fill" => bag
            .iter()
            .zip(catalog)
            .all(|(item, original)| item == original),
        _ => false,
    };
    if !valid {
        return Err(format!(
            "displayed bag does not reflect successful {phase} callback purchases"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active_shop() -> Vec<i32> {
        swtor_core::Catalog::load().filter(&[], &[], &[])
            .into_iter().map(|id| id as i32).collect()
    }

    #[test]
    fn archived_catalog_ids_can_leave_gaps_between_shop_rows() {
        let visible: Vec<i32> = (0..110).filter(|id| *id != 9).collect();
        let bag = vec![-1; 108];
        assert!(validate_benchmark("ready", &visible, &bag, &visible).is_ok());
        let mut wrong = visible.clone();
        wrong[9] = 9;
        assert!(validate_benchmark("ready", &wrong, &bag, &visible).is_err());
    }

    #[test]
    fn purchase_validation_checks_the_actual_displayed_original_item_id() {
        let catalog = active_shop();
        let mut bag = vec![-1; 108];
        assert!(validate_benchmark("purchase", &catalog, &bag, &catalog).is_err());
        bag[0] = catalog[1];
        assert!(validate_benchmark("purchase", &catalog, &bag, &catalog).is_err());
        bag[0] = catalog[0];
        assert!(validate_benchmark("purchase", &catalog, &bag, &catalog).is_ok());
        assert!(validate_benchmark(
            "purchase",
            &catalog[..catalog.len() - 1],
            &bag,
            &catalog
        )
        .is_err());
    }

    #[test]
    fn full_bag_validation_requires_each_normal_purchase_to_reach_the_ui() {
        let catalog = active_shop();
        let mut bag = catalog[..108].to_vec();
        assert!(validate_benchmark("fill", &catalog, &bag, &catalog).is_ok());
        bag[107] = -1;
        assert!(validate_benchmark("fill", &catalog, &bag, &catalog).is_err());
        bag[107] = catalog[0];
        assert!(validate_benchmark("fill", &catalog, &bag, &catalog).is_err());
        assert!(validate_benchmark("ready", &catalog, &[-1; 108], &catalog).is_ok());
    }
}
