use std::time::Duration;

use dpi::PhysicalSize;
use gtk::prelude::*;
use webkit2gtk::{SettingsExt, WebInspectorExt, WebViewExt};

use crate::{
    CursorShape, DragInput, FocusReason, KeyboardInput, MouseInput, NavigationEvent, PointerInput,
    WebSurfaceCapabilities, WebSurfaceError, WebSurfaceFrame, WebSurfaceMode, WebSurfaceProducer,
    WebSurfaceSettings,
};

use super::input;
use super::input_native;
use super::navigation::{arm_navigation, wait_for_load};
use super::producer::WebKitGtkProducer;
use super::script_message;

impl WebSurfaceProducer for WebKitGtkProducer {
    fn capabilities(&self) -> WebSurfaceCapabilities {
        self.capabilities.clone()
    }

    fn mode(&self) -> WebSurfaceMode {
        self.capabilities.preferred_mode
    }

    fn acquire_frame(&mut self) -> Result<WebSurfaceFrame, WebSurfaceError> {
        self.capture_cpu_snapshot()
    }

    fn try_acquire_frame(&mut self) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        Ok(None)
    }

    fn try_acquire_frame_with_transfer(
        &mut self,
        transfer: crate::FrameTransfer,
    ) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        match transfer {
            crate::FrameTransfer::GpuOnly => Err(WebSurfaceError::UnsupportedTransfer {
                requested: transfer,
                backend: "WebKitGTK",
                reason: "this producer exposes CPU snapshots, not native GPU frames".into(),
            }),
            crate::FrameTransfer::PreferGpu | crate::FrameTransfer::CpuOnly => {
                super::helpers::pump_once();
                self.try_capture_cpu_snapshot()
            },
        }
    }

    fn load_html(&mut self, html: &str) -> Result<(), WebSurfaceError> {
        WebKitGtkProducer::load_html(self, html, None);
        Ok(())
    }

    fn load_url(&mut self, url: &str) -> Result<(), WebSurfaceError> {
        WebKitGtkProducer::load_uri(self, url);
        Ok(())
    }

    fn navigate_to_string(&mut self, html: &str, timeout: Duration) -> Result<(), WebSurfaceError> {
        arm_navigation(&self.nav_state);
        self.webview.load_html(html, None);
        wait_for_load(&self.nav_state, timeout)
    }

    fn navigate_to_url(&mut self, url: &str, timeout: Duration) -> Result<(), WebSurfaceError> {
        arm_navigation(&self.nav_state);
        self.webview.load_uri(url);
        wait_for_load(&self.nav_state, timeout)
    }

    fn set_cookie(&mut self, cookie: &crate::Cookie) -> Result<(), WebSurfaceError> {
        WebKitGtkProducer::set_cookie(self, cookie)
    }

    fn resize(&mut self, size: PhysicalSize<u32>) -> Result<(), WebSurfaceError> {
        if size.width == 0 || size.height == 0 {
            return Err(WebSurfaceError::Platform(format!(
                "WebKitGTK producer size must be non-zero, got {}x{}",
                size.width, size.height
            )));
        }
        self.size = size;
        self.offscreen.resize(size.width as i32, size.height as i32);
        self.webview
            .set_size_request(size.width as i32, size.height as i32);
        Ok(())
    }

    fn set_offset(&mut self, x: f32, y: f32) -> Result<(), WebSurfaceError> {
        self.offset = (x, y);
        Ok(())
    }

    fn reload(&mut self) -> Result<(), WebSurfaceError> {
        self.webview.reload();
        Ok(())
    }

    fn stop(&mut self) -> Result<(), WebSurfaceError> {
        self.webview.stop_loading();
        Ok(())
    }

    fn go_back(&mut self) -> Result<bool, WebSurfaceError> {
        if self.webview.can_go_back() {
            self.webview.go_back();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn go_forward(&mut self) -> Result<bool, WebSurfaceError> {
        if self.webview.can_go_forward() {
            self.webview.go_forward();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn can_go_back(&self) -> bool {
        self.webview.can_go_back()
    }

    fn can_go_forward(&self) -> bool {
        self.webview.can_go_forward()
    }

    fn poll_navigation_event(&mut self) -> Option<NavigationEvent> {
        self.nav_state.borrow_mut().events.pop_front()
    }

    fn poll_cursor_shape(&mut self) -> Option<CursorShape> {
        self.cursor_shape.borrow_mut().take()
    }

    fn send_mouse_input(&mut self, event: MouseInput) -> Result<(), WebSurfaceError> {
        match input_native::dispatch_mouse(&self.webview, event) {
            Ok(()) => Ok(()),
            Err(_) => {
                self.run_input_js(&input::mouse_event_js(event));
                Ok(())
            },
        }
    }

    fn send_pointer_input(&mut self, event: PointerInput) -> Result<(), WebSurfaceError> {
        match input_native::dispatch_pointer(&self.webview, event) {
            Ok(()) => Ok(()),
            Err(_) => {
                self.run_input_js(&input::pointer_event_js(event));
                Ok(())
            },
        }
    }

    fn send_keyboard_input(&mut self, event: KeyboardInput) -> Result<(), WebSurfaceError> {
        match input_native::dispatch_keyboard(&self.webview, event.clone()) {
            Ok(()) => Ok(()),
            Err(_) => {
                let js = input::keyboard_event_js(&event);
                if !js.is_empty() {
                    self.run_input_js(&js);
                }
                Ok(())
            },
        }
    }

    fn move_focus(&mut self, _reason: FocusReason) -> Result<(), WebSurfaceError> {
        input_native::focus(&self.webview)?;
        self.run_input_js(input::focus_page_js());
        Ok(())
    }

    fn send_drag_input(&mut self, event: DragInput) -> Result<(), WebSurfaceError> {
        self.run_input_js(&input::drag_event_js(event));
        Ok(())
    }

    fn capture_snapshot_png(&mut self) -> Result<Vec<u8>, WebSurfaceError> {
        WebKitGtkProducer::capture_snapshot_png(self)
    }

    fn apply_settings(&mut self, settings: &WebSurfaceSettings) -> Result<(), WebSurfaceError> {
        if let Some(zoom) = settings.zoom_factor {
            self.webview.set_zoom_level(zoom);
        }
        if let Some(view_settings) = WebViewExt::settings(&self.webview) {
            if let Some(js_enabled) = settings.javascript_enabled {
                view_settings.set_enable_javascript(js_enabled);
            }
            if let Some(devtools_enabled) = settings.devtools_enabled {
                view_settings.set_enable_developer_extras(devtools_enabled);
            }
            if let Some(ua) = settings.user_agent.as_deref() {
                view_settings.set_user_agent(Some(ua));
            }
        }
        Ok(())
    }

    fn post_web_message(&mut self, message: &str) -> Result<(), WebSurfaceError> {
        let js = format!(
            "if (window.chrome && window.chrome.webview && window.chrome.webview.__scryDispatch) {{ \
                 window.chrome.webview.__scryDispatch({}); \
             }}",
            script_message::escape_for_js(message)
        );
        self.webview.evaluate_javascript(
            &js,
            None,
            None,
            webkit2gtk::gio::Cancellable::NONE,
            |_| { },
        );
        Ok(())
    }

    fn poll_web_message(&mut self) -> Option<String> {
        self.web_messages.borrow_mut().pop_front()
    }

    fn open_devtools_window(&mut self) -> Result<(), WebSurfaceError> {
        if let Some(view_settings) = WebViewExt::settings(&self.webview) {
            view_settings.set_enable_developer_extras(true);
        }
        match self.webview.inspector() {
            Some(inspector) => {
                inspector.show();
                Ok(())
            },
            None => Err(WebSurfaceError::Platform(
                "WebKitGTK WebView has no inspector".into(),
            )),
        }
    }
}

impl WebKitGtkProducer {
    pub fn send_text(&mut self, text: &str) -> Result<(), WebSurfaceError> {
        for c in text.chars() {
            let mut buf = [0u8; 4];
            let s = c.encode_utf8(&mut buf).to_string();
            self.send_keyboard_input(KeyboardInput {
                kind: crate::KeyEventKind::Down,
                virtual_key_code: 0,
                characters: s.clone(),
                characters_ignoring_modifiers: s.clone(),
                modifiers: crate::KeyModifierFlags::default(),
                is_repeat: false,
            })?;
            self.send_keyboard_input(KeyboardInput {
                kind: crate::KeyEventKind::Up,
                virtual_key_code: 0,
                characters: s.clone(),
                characters_ignoring_modifiers: s,
                modifiers: crate::KeyModifierFlags::default(),
                is_repeat: false,
            })?;
        }
        Ok(())
    }
}
