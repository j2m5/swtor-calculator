#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod artwork;
mod measurement;
mod presentation;
mod probe;

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let window = CalculatorWindow::new()?;
    artwork::attach(&window);
    presentation::attach(&window);
    let _measurement_timer = probe::attach(&window);
    window.run()
}
