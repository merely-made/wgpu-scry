use std::time::{Duration, Instant};

use webkit6::glib;

use crate::WebSurfaceError;

pub(crate) fn ensure_gtk_init() -> Result<(), WebSurfaceError> {
    if webkit6::gtk::is_initialized() {
        return Ok(());
    }
    webkit6::gtk::init().map_err(|e| {
        WebSurfaceError::Platform(format!(
            "gtk4::init() failed (no DISPLAY/WAYLAND_DISPLAY?): {e}"
        ))
    })
}

pub(crate) fn pump_until(
    deadline: Instant,
    mut cond: impl FnMut() -> bool,
) -> Result<(), WebSurfaceError> {
    let ctx = glib::MainContext::default();
    while !cond() {
        if Instant::now() >= deadline {
            return Err(WebSurfaceError::NotReady(
                "WebKitGTK 6 main-loop pump deadline exceeded",
            ));
        }
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

pub(crate) fn pump_once() {
    let _ = glib::MainContext::default().iteration(false);
}
