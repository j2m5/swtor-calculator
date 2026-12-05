use crate::CalculatorWindow;

#[cfg(windows)]
pub fn attach(app: &CalculatorWindow) {
    use slint::winit_030::winit::{
        dpi::LogicalSize,
        event::WindowEvent,
        platform::windows::{IconExtWindows, WindowExtWindows},
        window::Icon,
    };
    use slint::winit_030::{EventResult, WinitWindowAccessor};
    use slint::ComponentHandle;

    let mut initialized = false;
    app.window().on_winit_window_event(move |window, event| {
        if !initialized || matches!(event, WindowEvent::ScaleFactorChanged { .. }) {
            initialized = window
                .with_winit_window(|native| {
                    let scale = match event {
                        WindowEvent::ScaleFactorChanged { scale_factor, .. } => *scale_factor,
                        _ => native.scale_factor(),
                    };
                    // Resource 1 is the multi-size icon embedded by winresource::set_icon.
                    let icon = |size| {
                        Icon::from_resource(
                            1,
                            Some(LogicalSize::new(size, size).to_physical(scale)),
                        )
                        .ok()
                    };
                    native.set_window_icon(icon(16.0));
                    native.set_taskbar_icon(icon(32.0));
                })
                .is_some();
        }
        EventResult::Propagate
    });
}

#[cfg(not(windows))]
pub fn attach(app: &CalculatorWindow) {
    let icon = slint::Image::load_from_data(
        include_bytes!(concat!(env!("OUT_DIR"), "/window-icon.png")),
        Some("png"),
    )
    .expect("decode embedded app icon");
    app.set_app_icon(icon);
}
