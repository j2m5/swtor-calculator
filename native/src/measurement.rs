//! Explicitly opted-in benchmark IPC. No timer, filesystem access or state changes
//! are required when `SWTOR_MEASURE_DIR` is absent.
use std::path::PathBuf;

pub struct Measurement {
    directory: PathBuf,
    pub shop_ids: Vec<i32>,
}

impl Measurement {
    pub fn from_env() -> Option<Self> {
        std::env::var_os("SWTOR_MEASURE_DIR")
            .filter(|value| !value.is_empty())
            .map(|directory| Self::new(directory.into()))
    }

    fn new(directory: PathBuf) -> Self {
        let shop_ids = swtor_core::Catalog::load()
            .filter(&[], &[], &[])
            .into_iter()
            .map(|id| id as i32)
            .collect();
        Self { directory, shop_ids }
    }

    pub fn command(&self) -> Result<Option<String>, String> {
        let path = self.directory.join("command.txt");
        let command = match std::fs::read_to_string(&path) {
            Ok(value) => value.trim().to_owned(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("read measurement command: {error}")),
        };
        std::fs::remove_file(path).map_err(|error| error.to_string())?;
        if !matches!(command.as_str(), "ready" | "purchase" | "fill" | "inspect") {
            return Err(format!("unknown measurement command: {command}"));
        }
        Ok(Some(command))
    }

    /// Optional read-only page/dialog state, published atomically with inventory.
    pub fn inspect(
        &self,
        bag: &[i32],
        gear: &[i32],
        accuracy: i64,
        visible: &[i32],
        shop_scroll_y: f32,
        vendor_comment: &str,
        pages: serde_json::Value,
    ) -> Result<(), String> {
        if bag.len() < 108 || gear.len() != 14 || !shop_scroll_y.is_finite() {
            return Err(
                "inspection requires at least 108 bag slots, 14 gear slots and finite scroll position"
                    .into(),
            );
        }
        let json = serde_json::to_vec(&serde_json::json!({
            "bag_catalog_ids": bag,
            "gear_catalog_ids": gear,
            "accuracy": accuracy,
            "visible_catalog_ids": visible,
            "shop_scroll_y": shop_scroll_y,
            "vendor_comment": vendor_comment,
            "pages": pages,
        }))
        .map_err(|error| error.to_string())?;
        let pending = self.directory.join("inspect.tmp");
        std::fs::write(&pending, json).map_err(|error| error.to_string())?;
        std::fs::rename(pending, self.directory.join("inspect.json"))
            .map_err(|error| error.to_string())
    }

    /// Call only after dispatching the ordinary UI callback and rereading the
    /// window's actual catalog and bag models, never just the core character.
    /// Timestamp denotes model update verification, not compositor presentation.
    pub fn acknowledge(
        &self,
        phase: &str,
        catalog_count: usize,
        bag_slots: usize,
        occupied: usize,
    ) -> Result<(), String> {
        let unix_micros = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_micros();
        let expected = match phase {
            "ready" => Some(0),
            "purchase" => Some(1),
            "fill" => Some(108),
            "error" => None,
            _ => return Err(format!("unknown acknowledgement phase: {phase}")),
        };
        if expected.is_some()
            && (catalog_count != self.shop_ids.len() || bag_slots != 108 || Some(occupied) != expected)
        {
            return Err(format!("unexpected displayed model for {phase}: catalog={catalog_count}, bag={bag_slots}, occupied={occupied}"));
        }
        let json = format!("{{\"phase\":\"{phase}\",\"catalog_count\":{catalog_count},\"bag_slots\":{bag_slots},\"occupied\":{occupied},\"unix_micros\":{unix_micros}}}");
        let pending = self.directory.join(format!("{phase}.tmp"));
        std::fs::write(&pending, json).map_err(|error| error.to_string())?;
        std::fs::rename(pending, self.directory.join(format!("{phase}.json")))
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Measurement {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "swtor-measure-test-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).unwrap();
        Measurement::new(directory)
    }

    #[test]
    fn reads_a_command_once_and_rejects_unknown_commands() {
        let measurement = fixture();
        assert_eq!(measurement.command().unwrap(), None);
        std::fs::write(measurement.directory.join("command.txt"), "purchase").unwrap();
        assert_eq!(measurement.command().unwrap().as_deref(), Some("purchase"));
        assert_eq!(measurement.command().unwrap(), None);
        std::fs::write(measurement.directory.join("command.txt"), "../escape").unwrap();
        assert!(measurement.command().is_err());
        std::fs::remove_dir_all(measurement.directory).unwrap();
    }

    #[test]
    fn acknowledgement_requires_the_complete_expected_gui_model() {
        let measurement = fixture();
        let count = measurement.shop_ids.len();
        assert!(measurement.acknowledge("purchase", count, 108, 0).is_err());
        assert!(measurement
            .acknowledge("purchase", count - 1, 108, 1)
            .is_err());
        assert!(measurement.acknowledge("fill", count, 107, 108).is_err());
        assert!(measurement.acknowledge("../escape", count, 108, 1).is_err());
        assert!(!measurement.directory.join("purchase.json").exists());
        measurement.acknowledge("purchase", count, 108, 1).unwrap();
        let json = std::fs::read_to_string(measurement.directory.join("purchase.json")).unwrap();
        assert!(json.contains("\"phase\":\"purchase\""));
        assert!(json.contains("\"occupied\":1"));
        assert!(json.contains("\"unix_micros\":"));
        std::fs::remove_dir_all(measurement.directory).unwrap();
    }

    #[test]
    fn inspect_reports_real_slot_positions_and_visible_catalog_order() {
        let measurement = fixture();
        let mut bag = [-1; 108];
        bag[1] = 12;
        assert!(measurement
            .inspect(
                &bag[..107],
                &[-1; 14],
                0,
                &[12],
                0.0,
                "",
                serde_json::Value::Null
            )
            .is_err());
        measurement
            .inspect(
                &bag,
                &[-1; 14],
                640,
                &[12, 24],
                31.0,
                "Тест: \"готово\"\n\\",
                serde_json::json!({"active_page":"Builds"}),
            )
            .unwrap();
        let json = std::fs::read_to_string(measurement.directory.join("inspect.json")).unwrap();
        let inspection: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(inspection["bag_catalog_ids"][1], 12);
        assert_eq!(inspection["accuracy"], 640);
        assert_eq!(inspection["pages"]["active_page"], "Builds");
        assert_eq!(
            inspection["visible_catalog_ids"],
            serde_json::json!([12, 24])
        );
        assert_eq!(inspection["vendor_comment"], "Тест: \"готово\"\n\\");
        std::fs::remove_dir_all(measurement.directory).unwrap();
    }
}
