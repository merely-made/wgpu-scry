use std::time::{Duration, Instant};

use crate::WebSurfaceError;

pub(crate) fn ensure_gtk_init() -> Result<(), WebSurfaceError> {
    if gtk::is_initialized() {
        if !gtk::is_initialized_main_thread() {
            return Err(WebSurfaceError::Platform(
                "GTK is initialized on a different thread; the WebKitGTK producer can only be constructed on the GTK main thread".into(),
            ));
        }
        return Ok(());
    }
    gtk::init().map_err(|e| {
        WebSurfaceError::Platform(format!(
            "gtk::init() failed (no DISPLAY/WAYLAND_DISPLAY?): {e}"
        ))
    })
}

pub(crate) fn pump_until(
    deadline: Instant,
    mut cond: impl FnMut() -> bool,
) -> Result<(), WebSurfaceError> {
    while !cond() {
        if Instant::now() >= deadline {
            return Err(WebSurfaceError::NotReady(
                "WebKitGTK main-loop pump deadline exceeded",
            ));
        }
        gtk::main_iteration_do(false);
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

pub(crate) fn pump_once() {
    let _ = glib::MainContext::default().iteration(false);
}
