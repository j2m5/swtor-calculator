use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::LazyLock;
use swtor_core::Buffs;

#[derive(Deserialize)]
pub(super) struct Bonus {
    pub name: String,
    description: String,
    group: String,
    icon: String,
    value: Value,
}

pub(super) static CATALOG: LazyLock<Vec<Bonus>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../data/buffs.json")).expect("bundled calculator buffs")
});

pub(super) fn facts(buffs: &Buffs, stims_only: bool) -> Value {
    let rows = CATALOG.iter().enumerate()
        .filter(|(_, b)| !stims_only || b.group == "stim")
        .map(|(index, b)| {
            let mut fact = json!({"name":b.name,"effect":b.description,"value":b.value,"active":buffs.active(index)});
            if b.group == "stim" {
                fact["color"] = json!(b.icon.strip_suffix(".png").and_then(|s| s.rsplit('_').next()));
            }
            fact
        });
    Value::Array(rows.collect())
}
