//! Live Google Charts equivalent, using Slint software-rendered vector wedges and bars.
use crate::{
    CalculatorWindow, DashboardBar, DashboardCategory, DashboardData, DashboardSlice, DashboardTick,
};
use slint::{Color, ComponentHandle, ModelRc, VecModel};
use std::{f64::consts::TAU, rc::Rc};
use swtor_core::{Catalog, Character, Stats};

#[cfg(test)]
mod tests;

const NAMES: [&str; 10] = [
    "Mastery",
    "Endurance",
    "Power",
    "ForceTech Power",
    "Accuracy",
    "Alacrity",
    "Critical",
    "Shield",
    "Absorb",
    "Defense",
];
const COLORS: [u32; 10] = [
    0x3366cc, 0xdc3912, 0xff9900, 0x109618, 0x990099, 0x0099c6, 0xdd4477, 0x66aa00, 0xb82e2e,
    0x316395,
];

fn color(index: usize) -> Color {
    let c = COLORS[index];
    Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}
fn pie_values(stats: &Stats) -> [i64; 10] {
    [
        stats.mastery,
        stats.endurance,
        stats.power,
        stats.ft_power,
        stats.accuracy,
        stats.alacrity,
        stats.critical,
        stats.shield,
        stats.absorb,
        stats.defense,
    ]
}
fn portions(values: &[i64]) -> Vec<f64> {
    let total: f64 = values.iter().map(|v| (*v).max(0) as f64).sum();
    values
        .iter()
        .map(|v| {
            if total > 0.0 {
                (*v).max(0) as f64 / total
            } else {
                0.0
            }
        })
        .collect()
}
fn slice_at(portions: &[f64], x: f64, y: f64) -> Option<usize> {
    let (dx, dy) = (x - 220.0, y - 220.0);
    if dx * dx + dy * dy > 210.0 * 210.0 {
        return None;
    }
    let position = (dy.atan2(dx) + std::f64::consts::FRAC_PI_2).rem_euclid(TAU) / TAU;
    let mut end = 0.0;
    portions.iter().position(|p| {
        end += p;
        *p > 0.0 && position < end
    })
}
fn axis_max(value: i64) -> f64 {
    if value <= 0 {
        return 1.0;
    }
    let value = value as f64;
    let step = 10f64.powf(value.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * step)
        .find(|v| *v >= value)
        .unwrap_or(step * 10.0)
}
fn wedge(start: f64, portion: f64) -> String {
    if portion <= 0.0 {
        return String::new();
    }
    let point = |angle: f64| (220.0 + 210.0 * angle.sin(), 220.0 - 210.0 * angle.cos());
    let (sx, sy) = point(start * TAU);
    // Two arcs also handle the exact full-circle case, where one SVG arc is empty.
    let (mx, my) = point((start + portion / 2.0) * TAU);
    let (ex, ey) = point((start + portion) * TAU);
    format!("M 220 220 L {sx} {sy} A 210 210 0 0 1 {mx} {my} A 210 210 0 0 1 {ex} {ey} Z")
}
fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(rows)).into()
}

/// Register chart selection and accurate circular pointer hit testing once.
pub fn attach(window: &CalculatorWindow) {
    let weak = window.as_weak();
    window.global::<DashboardData>().on_clear_hover({
        let weak = weak.clone();
        move || {
            if let Some(window) = weak.upgrade() {
                let data = window.global::<DashboardData>();
                data.set_tooltip("".into());
                data.set_hovered_slice(-1);
            }
        }
    });
    window.global::<DashboardData>().on_select_slice({
        let weak = weak.clone();
        move |index| {
            if let Some(window) = weak.upgrade() {
                let data = window.global::<DashboardData>();
                data.set_selected_slice(if data.get_selected_slice() == index {
                    -1
                } else {
                    index
                });
            }
        }
    });
    // The model is the single source of truth; replacing it on refresh updates hit testing too.
    window
        .global::<DashboardData>()
        .on_pie_hit(move |x, y, click| {
            use slint::Model;
            let Some(window) = weak.upgrade() else {
                return;
            };
            let data = window.global::<DashboardData>();
            let slices = data.get_slices();
            let values: Vec<i64> = slices
                .iter()
                .map(|s| s.value.parse().unwrap_or(0))
                .collect();
            let fractions = portions(&values);
            let hit = slice_at(&fractions, x as f64, y as f64);
            data.set_hovered_slice(hit.map(|i| i as i32).unwrap_or(-1));
            data.set_tooltip_x((12.0 + x + 16.0).min(1170.0));
            data.set_tooltip_y((75.0 + y + 16.0).min(550.0));
            if click {
                data.set_selected_slice(
                    hit.map(|i| {
                        if data.get_selected_slice() == i as i32 {
                            -1
                        } else {
                            i as i32
                        }
                    })
                    .unwrap_or(-1),
                );
            }
            data.set_tooltip(
                hit.and_then(|i| {
                    slices
                        .row_data(i)
                        .map(|s| format!("{}\n{} ({:.1}%)", s.label, s.value, fractions[i] * 100.0))
                })
                .unwrap_or_default()
                .into(),
            );
        });
}

/// Refresh from the same raw totals and equipped-item contributions as Vue.
/// Call after equip, unequip, modifications, import/reset, and when opening this page.
pub fn refresh(window: &CalculatorWindow, stats: &Stats, character: &Character, catalog: &Catalog) {
    let data = window.global::<DashboardData>();
    let values = pie_values(stats);
    let portions = portions(&values);
    let mut start = 0.0;
    let slices = values
        .iter()
        .enumerate()
        .map(|(i, value)| {
            let portion = portions[i];
            let angle = (start + portion / 2.0) * TAU;
            let slice = DashboardSlice {
                label: NAMES[i].into(),
                value: value.to_string().into(),
                color: color(i),
                percent: if portion >= 0.025 {
                    format!("{:.1}%", portion * 100.0).into()
                } else {
                    "".into()
                },
                label_x: (220.0 + 140.0 * angle.sin()) as f32,
                label_y: (220.0 - 140.0 * angle.cos()) as f32,
                commands: wedge(start, portion).into(),
            };
            start += portion;
            slice
        })
        .collect();
    data.set_slices(model(slices));
    data.set_empty_pie(portions.iter().all(|p| *p == 0.0));
    data.set_tooltip("".into());
    data.set_hovered_slice(-1);
    let mut equipment: Vec<(String, [i64; 5])> = character
        .equipment
        .iter()
        .flatten()
        .filter_map(|owned| {
            let item = catalog.items.get(owned.item)?;
            let s = character.item_stats(catalog, *owned);
            Some((
                item.category.clone(),
                [s.accuracy, s.alacrity, s.critical, s.shield, s.absorb],
            ))
        })
        .collect();
    if equipment.is_empty() {
        equipment.push(("Нет данных".into(), [0; 5]));
    }
    let maximum = axis_max(
        equipment
            .iter()
            .flat_map(|(_, s)| s)
            .copied()
            .max()
            .unwrap_or(0),
    );
    let mut bars = Vec::new();
    let mut categories = Vec::new();
    let group_width = 605.0 / equipment.len() as f32;
    for (index, (category, values)) in equipment.iter().enumerate() {
        categories.push(DashboardCategory {
            label: category.clone().into(),
            x: index as f32 * group_width,
            width: group_width,
        });
        for (series, value) in values.iter().enumerate() {
            bars.push(DashboardBar {
                category: category.clone().into(),
                label: NAMES[4 + series].into(),
                value: value.to_string().into(),
                color: color(series),
                x: index as f32 * group_width
                    + group_width * 0.19
                    + series as f32 * group_width * 0.124,
                width: (group_width * 0.124 - 1.0).max(1.0),
                height: ((*value).max(0) as f64 / maximum * 385.0) as f32,
                series: series as i32,
            });
        }
    }
    data.set_bars(model(bars));
    data.set_categories(model(categories));
    data.set_ticks(model(
        (0..=4)
            .map(|i| DashboardTick {
                label: if maximum <= 1.0 {
                    format!("{:.2}", maximum * i as f64 / 4.0)
                } else if maximum >= 1_000_000.0 && i > 0 {
                    format!("{:.1e}", maximum * i as f64 / 4.0)
                } else {
                    format!("{:.0}", maximum * i as f64 / 4.0)
                }
                .into(),
                y: 385.0 - i as f32 * 385.0 / 4.0,
            })
            .collect(),
    ));
}
