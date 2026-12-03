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
    if bag.len() != 108 || gear.len() != 14 {
        return Err("displayed slot models must contain 108 bag and 14 gear slots".into());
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
            return measurement.inspect(
                &before.bag,
                &before.gear,
                before.accuracy,
                &before.catalog,
                before.shop_scroll_y,
            )
        }
        "ready" => {}
        "purchase" => {
            validate_benchmark("ready", &before.catalog, &before.bag)?;
            // Same callback used by the shop TouchArea's ordinary right click.
            ui.invoke_buy(before.catalog[0]);
        }
        "fill" => {
            validate_benchmark("purchase", &before.catalog, &before.bag)?;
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
    validate_benchmark(command, &after.catalog, &after.bag)?;
    measurement.acknowledge(
        command,
        after.catalog.len(),
        after.bag.len(),
        after.bag.iter().filter(|id| **id >= 0).count(),
    )
}

fn validate_benchmark(phase: &str, catalog: &[i32], bag: &[i32]) -> Result<(), String> {
    if catalog.len() != 176
        || bag.len() != 108
        || catalog
            .iter()
            .enumerate()
            .any(|(index, id)| *id != index as i32)
    {
        return Err(
            "benchmark requires the complete original-order catalog176 and bag108 models".into(),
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

    #[test]
    fn purchase_validation_checks_the_actual_displayed_original_item_id() {
        let catalog: Vec<i32> = (0..176).collect();
        let mut bag = vec![-1; 108];
        assert!(validate_benchmark("purchase", &catalog, &bag).is_err());
        bag[0] = 15;
        assert!(validate_benchmark("purchase", &catalog, &bag).is_err());
        bag[0] = 0;
        assert!(validate_benchmark("purchase", &catalog, &bag).is_ok());
    }

    #[test]
    fn full_bag_validation_requires_each_normal_purchase_to_reach_the_ui() {
        let catalog: Vec<i32> = (0..176).collect();
        let mut bag: Vec<i32> = (0..108).collect();
        assert!(validate_benchmark("fill", &catalog, &bag).is_ok());
        bag[107] = -1;
        assert!(validate_benchmark("fill", &catalog, &bag).is_err());
        bag[107] = 0;
        assert!(validate_benchmark("fill", &catalog, &bag).is_err());
        assert!(validate_benchmark("ready", &catalog, &[-1; 108]).is_ok());
    }
}
