use super::{runtime, AlfeController, CalculatorWindow};
use slint::ComponentHandle;
use std::{cell::Cell, sync::mpsc};

pub(super) fn labels(quota: &runtime::Quota) -> (String, String) {
    let percent = u64::from(quota.remaining) * 100 / u64::from(quota.limit);
    let percent = if percent == 0 && quota.remaining > 0 {
        "<1%".into()
    } else {
        format!("{percent}%")
    };
    let minutes = quota.resets_in.div_ceil(60);
    let reset = match (minutes / 60, minutes % 60) {
        (0, 0) => String::new(),
        (0, m) => format!("Сброс через {m} мин"),
        (h, 0) => format!("Сброс через {h} ч"),
        (h, m) => format!("Сброс через {h} ч {m} мин"),
    };
    (format!("Лимит Alfe · {percent}"), reset)
}

fn display(w: &CalculatorWindow, result: Result<Option<runtime::Quota>, String>) {
    let view = w.global::<AlfeController>();
    let refresh = match &result {
        Ok(Some(q)) if q.resets_in > 0 => q.resets_in.min(60),
        _ => 60,
    };
    let (label, reset) = match result {
        Ok(Some(q)) => labels(&q),
        Ok(None) => (String::new(), String::new()),
        Err(_) => ("Лимит Alfe недоступен".into(), String::new()),
    };
    view.set_quota_label(label.into());
    view.set_quota_reset(reset.into());
    view.set_quota_refresh_seconds(refresh as i32);
}

pub(super) fn attach(w: &CalculatorWindow) {
    let (refresh, requests) = mpsc::sync_channel::<()>(1);
    let worker = Cell::new(Some((w.as_weak(), requests)));
    let window = w.as_weak();
    w.global::<AlfeController>().on_refresh_quota(move || {
        if let Some((weak, requests)) = worker.take() {
            // Start on first open. At most one read is queued behind the current read.
            let _ = std::thread::Builder::new()
                .name("Alfe quota".into())
                .spawn(move || {
                    while requests.recv().is_ok() {
                        let result = runtime::fetch_quota();
                        if weak
                            .upgrade_in_event_loop(move |w| display(&w, result))
                            .is_err()
                        {
                            break;
                        }
                    }
                });
        }
        if let Err(mpsc::TrySendError::Disconnected(())) = refresh.try_send(()) {
            if let Some(w) = window.upgrade() {
                display(&w, Err("Quota worker unavailable".into()));
            }
        }
    });
}
