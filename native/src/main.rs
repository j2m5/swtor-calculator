#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod alfe;
mod app_icon;
mod artwork;
mod dashboard;
mod measurement;
mod operations;
mod presentation;
mod probe;
#[cfg(all(windows, target_arch = "x86_64"))]
mod update_ui;
#[cfg(all(windows, target_arch = "x86_64"))]
mod updates;

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let window = CalculatorWindow::new()?;
    app_icon::attach(&window);
    window.set_app_version(env!("CARGO_PKG_VERSION").into());
    window.set_physical_control_is_meta(cfg!(target_os = "macos"));
    artwork::attach(&window);
    dashboard::attach(&window);
    operations::attach(&window);
    presentation::attach(&window);
    #[cfg(all(windows, target_arch = "x86_64"))]
    update_ui::attach(&window);
    let _measurement_timer = probe::attach(&window);
    window.run()
}
