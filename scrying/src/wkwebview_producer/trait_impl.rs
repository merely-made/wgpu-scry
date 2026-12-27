use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use block2::RcBlock;
use dpi::PhysicalSize;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventType};
use objc2_foundation::{
    MainThreadMarker, NSDate, NSDefaultRunLoopMode, NSError, NSPoint, NSRunLoop, NSString, NSURL,
    NSURLRequest,
};

use crate::{
    CursorShape, DragInput, FocusReason, KeyEventKind, KeyboardInput, MouseEventKind, MouseInput,
    MouseVirtualKeys, NavigationEvent, PointerDevice, PointerEventKind, PointerInput, WebRequestId,
    WebSurfaceCapabilities, WebSurfaceError, WebSurfaceEvent, WebSurfaceFrame, WebSurfaceProducer,
    WebSurfaceSettings,
};

use super::helpers::{js_string_literal, key_modifier_flags};
use super::input::{MouseTarget, synthesize_mouse_event};
use super::producer::WkWebViewProducer;

impl WebSurfaceProducer for WkWebViewProducer {
    fn capabilities(&self) -> WebSurfaceCapabilities {
        self.capabilities.clone()
    }

    fn acquire_frame(&mut self) -> Result<WebSurfaceFrame, WebSurfaceError> {
        if self.capture.is_none() {
            return Ok(WebSurfaceFrame::OverlayOnly);
        }

        let timeout = self.config.frame_timeout;
        let start = Instant::now();
        let run_loop = NSRunLoop::currentRunLoop();
        loop {
            if let Some(frame) = self.try_acquire_frame()? {
                return Ok(frame);
            }
            if start.elapsed() >= timeout {
                return Err(WebSurfaceError::NotReady(
                    "no SCStream sample arrived within frame_timeout",
                ));
            }
            let until = NSDate::dateWithTimeIntervalSinceNow(0.008);
            let _ = run_loop.runMode_beforeDate(unsafe { NSDefaultRunLoopMode }, &until);
        }
    }

    fn acquire_frame_with_transfer(
        &mut self,
        transfer: crate::FrameTransfer,
    ) -> Result<WebSurfaceFrame, WebSurfaceError> {
        match transfer {
            crate::FrameTransfer::CpuOnly => self.capture_cpu_snapshot(),
            crate::FrameTransfer::GpuOnly => match self.acquire_frame()? {
                frame @ WebSurfaceFrame::Native(_) => Ok(frame),
                _ => Err(WebSurfaceError::UnsupportedTransfer {
                    requested: transfer,
                    backend: "WKWebView",
                    reason:
                        "ScreenCaptureKit capture is not active; the default mode is native overlay"
                            .into(),
                }),
            },
            crate::FrameTransfer::PreferGpu => {
                if self.capture.is_some() {
                    match self.acquire_frame() {
                        Ok(frame) => Ok(frame),
                        Err(WebSurfaceError::NotReady(reason)) => {
                            Err(WebSurfaceError::NotReady(reason))
                        },
                        Err(WebSurfaceError::Platform(_) | WebSurfaceError::Unsupported(_)) => {
                            self.capture_cpu_snapshot()
                        },
                        Err(error) => Err(error),
                    }
                } else {
                    self.capture_cpu_snapshot()
                }
            },
        }
    }

    fn try_acquire_frame(&mut self) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        WkWebViewProducer::try_acquire_frame(self)
    }

    fn try_acquire_frame_with_transfer(
        &mut self,
        transfer: crate::FrameTransfer,
    ) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        let cpu_snapshot = |producer: &mut WkWebViewProducer| {
            if let Some(frame) = producer.poll_snapshot() {
                return frame.map(Some);
            }
            producer.request_snapshot()?;
            Ok(None)
        };
        match transfer {
            crate::FrameTransfer::CpuOnly => cpu_snapshot(self),
            crate::FrameTransfer::GpuOnly => match WkWebViewProducer::try_acquire_frame(self)? {
                Some(frame @ WebSurfaceFrame::Native(_)) => Ok(Some(frame)),
                Some(_) => Err(WebSurfaceError::UnsupportedTransfer {
                    requested: transfer,
                    backend: "WKWebView",
                    reason: "ScreenCaptureKit did not produce a native frame".into(),
                }),
                None if self.capture.is_some() => Ok(None),
                None => Err(WebSurfaceError::UnsupportedTransfer {
                    requested: transfer,
                    backend: "WKWebView",
                    reason: "ScreenCaptureKit is not active".into(),
                }),
            },
            crate::FrameTransfer::PreferGpu => {
                if self.capture.is_some() {
                    match WkWebViewProducer::try_acquire_frame(self) {
                        Ok(Some(frame @ WebSurfaceFrame::Native(_))) => return Ok(Some(frame)),
                        Ok(Some(_)) => {},
                        Ok(None) => return Ok(None),
                        Err(WebSurfaceError::NotReady(_)) => return Ok(None),
                        Err(WebSurfaceError::Unsupported(_) | WebSurfaceError::Platform(_)) => {},
                        Err(error) => return Err(error),
                    }
                }
                cpu_snapshot(self)
            },
        }
    }

    fn load_html(&mut self, html: &str) -> Result<(), WebSurfaceError> {
        WkWebViewProducer::load_html(self, html)
    }

    fn load_url(&mut self, url: &str) -> Result<(), WebSurfaceError> {
        WkWebViewProducer::load_url(self, url)
    }

    fn navigate_to_string(
        &mut self,
        html: &str,
        timeout: std::time::Duration,
    ) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "navigate_to_string must be called on the main thread".into(),
            ));
        }

        self.reset_nav_result()?;

        let html_ns = NSString::from_str(html);
        unsafe {
            self.webview().loadHTMLString_baseURL(&html_ns, None);
        }

        self.wait_for_nav_completion(timeout, "navigate_to_string")
    }

    fn navigate_to_url(
        &mut self,
        url: &str,
        timeout: std::time::Duration,
    ) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "navigate_to_url must be called on the main thread".into(),
            ));
        }

        let url_ns = NSString::from_str(url);
        let ns_url = NSURL::URLWithString(&url_ns)
            .ok_or_else(|| WebSurfaceError::Platform(format!("could not parse URL: {url}")))?;
        let request = NSURLRequest::requestWithURL(&ns_url);

        self.reset_nav_result()?;
        unsafe {
            self.webview().loadRequest(&request);
        }
        self.wait_for_nav_completion(timeout, "navigate_to_url")
    }

    fn set_cookie(&mut self, cookie: &crate::Cookie) -> Result<(), WebSurfaceError> {
        WkWebViewProducer::set_cookie(self, cookie)
    }

    fn move_focus(&mut self, _reason: FocusReason) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "move_focus must be called on the main thread".into(),
            ));
        }
        let window = self.webview().window().ok_or_else(|| {
            WebSurfaceError::Platform(
                "WKWebView is not in a window — move_focus requires the parent NSView to be embedded in an NSWindow".into(),
            )
        })?;
        let made_first = window.makeFirstResponder(Some(self.webview()));
        if !made_first {
            return Err(WebSurfaceError::Platform(
                "NSWindow rejected makeFirstResponder for the WKWebView".into(),
            ));
        }
        Ok(())
    }

    fn poll_navigation_event(&mut self) -> Option<NavigationEvent> {
        let event = self
            .nav_state
            .lock()
            .ok()
            .and_then(|mut state| state.events.pop_front())?;
        let mut ordered = self
            .web_surface_event_queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(index) = ordered
            .iter()
            .position(|event| matches!(event, WebSurfaceEvent::Navigation(_)))
        {
            ordered.remove(index);
        }
        Some(event)
    }

    fn poll_web_surface_event(&mut self) -> Option<WebSurfaceEvent> {
        let event = self
            .web_surface_event_queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()?;
        match &event {
            WebSurfaceEvent::Navigation(_) => {
                self.nav_state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .events
                    .pop_front();
            },
            WebSurfaceEvent::WebMessage(_) => {
                self.web_messages
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .pop_front();
            },
            _ => {},
        }
        Some(event)
    }

    fn request_cookies_for_url(
        &mut self,
        _id: WebRequestId,
        _url: &str,
    ) -> Result<(), WebSurfaceError> {
        Err(WebSurfaceError::Unsupported(
            "WKHTTPCookieStore does not expose an exact URL-scoped cookie query; scrying cannot safely reconstruct host-only matching from Cookie",
        ))
    }

    fn request_script_result(
        &mut self,
        id: WebRequestId,
        script: &str,
    ) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "request_script_result must be called on the main thread".into(),
            ));
        }

        let source = format!("JSON.stringify(eval({}))", js_string_literal(script));
        let source = NSString::from_str(&source);
        let events = Arc::clone(&self.web_surface_event_queue);
        let settled = Arc::new(AtomicBool::new(false));
        let completion = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            if settled.swap(true, Ordering::AcqRel) {
                return;
            }
            let result = unsafe { result.as_ref() };
            let error = unsafe { error.as_ref() };
            let result = match error {
                Some(error) => Err(error.localizedDescription().to_string()),
                None => match result.and_then(|value| value.downcast_ref::<NSString>()) {
                    Some(value) => Ok(value.to_string()),
                    None => Ok("null".to_owned()),
                },
            };
            events
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push_back(WebSurfaceEvent::ScriptCompleted { id, result });
        });
        unsafe {
            self.webview()
                .evaluateJavaScript_completionHandler(&source, Some(&completion));
        }
        Ok(())
    }

    fn reload(&mut self) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "reload must be called on the main thread".into(),
            ));
        }
        unsafe {
            self.webview().reload();
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "stop must be called on the main thread".into(),
            ));
        }
        unsafe {
            self.webview().stopLoading();
        }
        Ok(())
    }

    fn go_back(&mut self) -> Result<bool, WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "go_back must be called on the main thread".into(),
            ));
        }
        if !unsafe { self.webview().canGoBack() } {
            return Ok(false);
        }
        unsafe {
            self.webview().goBack();
        }
        Ok(true)
    }

    fn go_forward(&mut self) -> Result<bool, WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "go_forward must be called on the main thread".into(),
            ));
        }
        if !unsafe { self.webview().canGoForward() } {
            return Ok(false);
        }
        unsafe {
            self.webview().goForward();
        }
        Ok(true)
    }

    fn can_go_back(&self) -> bool {
        unsafe { self.webview().canGoBack() }
    }

    fn can_go_forward(&self) -> bool {
        unsafe { self.webview().canGoForward() }
    }

    fn set_visible(&mut self, visible: bool) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "set_visible must be called on the main thread".into(),
            ));
        }
        self.webview().setHidden(!visible);
        Ok(())
    }

    fn apply_settings(&mut self, settings: &WebSurfaceSettings) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "apply_settings must be called on the main thread".into(),
            ));
        }
        if let Some(zoom) = settings.zoom_factor {
            unsafe {
                self.webview().setPageZoom(zoom);
            }
        }
        if let Some(ua) = settings.user_agent.as_ref() {
            let ua_ns = NSString::from_str(ua);
            unsafe {
                self.webview().setCustomUserAgent(Some(&ua_ns));
            }
        }
        if let Some(devtools) = settings.devtools_enabled {
            unsafe {
                self.webview().setInspectable(devtools);
            }
        }
        if let Some(js) = settings.javascript_enabled {
            unsafe {
                let config = self.webview().configuration();
                let prefs = config.preferences();
                #[allow(deprecated)]
                prefs.setJavaScriptEnabled(js);
            }
        }
        if let Some(policy) = settings.inactive_scheduling_policy {
            unsafe {
                use objc2::sel;
                let config = self.webview().configuration();
                let prefs = config.preferences();
                let prefs_obj: &objc2::runtime::AnyObject = prefs.as_ref();
                if prefs_obj
                    .class()
                    .responds_to(sel!(setInactiveSchedulingPolicy:))
                {
                    let value = match policy {
                        crate::InactiveSchedulingPolicy::Suspend => {
                            objc2_web_kit::WKInactiveSchedulingPolicy::Suspend
                        },
                        crate::InactiveSchedulingPolicy::Throttle => {
                            objc2_web_kit::WKInactiveSchedulingPolicy::Throttle
                        },
                        crate::InactiveSchedulingPolicy::None => {
                            objc2_web_kit::WKInactiveSchedulingPolicy::None
                        },
                    };
                    prefs.setInactiveSchedulingPolicy(value);
                }
            }
        }
        if let Some(menus_enabled) = settings.default_context_menus_enabled {
            let js = if menus_enabled {
                "window.__scryingSuppressContextMenu = false;"
            } else {
                "delete window.__scryingSuppressContextMenu;"
            };
            let js_ns = NSString::from_str(js);
            unsafe {
                self.webview()
                    .evaluateJavaScript_completionHandler(&js_ns, None);
            }
        }
        Ok(())
    }

    fn post_web_message(&mut self, message: &str) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "post_web_message must be called on the main thread".into(),
            ));
        }
        let js_payload = js_string_literal(message);
        let js_source = format!(
            "if (window.chrome && window.chrome.webview && window.chrome.webview._dispatchHostMessage) {{ window.chrome.webview._dispatchHostMessage({js_payload}); }}"
        );
        let js_ns = NSString::from_str(&js_source);
        unsafe {
            self.webview()
                .evaluateJavaScript_completionHandler(&js_ns, None);
        }
        Ok(())
    }

    fn poll_web_message(&mut self) -> Option<String> {
        let message = self
            .web_messages
            .lock()
            .ok()
            .and_then(|mut q| q.pop_front())?;
        let mut ordered = self
            .web_surface_event_queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(index) = ordered
            .iter()
            .position(|event| matches!(event, WebSurfaceEvent::WebMessage(_)))
        {
            ordered.remove(index);
        }
        Some(message)
    }

    fn send_keyboard_input(&mut self, event: KeyboardInput) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "send_keyboard_input must be called on the main thread".into(),
            ));
        }
        let window = self.webview().window().ok_or_else(|| {
            WebSurfaceError::Platform(
                "WKWebView is not in a window — send_keyboard_input requires the parent NSView to be embedded in an NSWindow".into(),
            )
        })?;
        let window_number = window.windowNumber();

        let event_type = match event.kind {
            KeyEventKind::Down => NSEventType::KeyDown,
            KeyEventKind::Up => NSEventType::KeyUp,
            KeyEventKind::ModifiersChanged => NSEventType::FlagsChanged,
        };
        let modifier_flags = key_modifier_flags(event.modifiers);
        let characters = NSString::from_str(&event.characters);
        let characters_ignoring = NSString::from_str(&event.characters_ignoring_modifiers);

        let ns_event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            event_type,
            NSPoint::new(0.0, 0.0),
            modifier_flags,
            0.0,
            window_number,
            None,
            &characters,
            &characters_ignoring,
            event.is_repeat,
            event.virtual_key_code as u16,
        )
        .ok_or_else(|| {
            WebSurfaceError::Platform(
                "NSEvent::keyEventWithType returned nil for the synthesized key event".into(),
            )
        })?;

        match event.kind {
            KeyEventKind::Down => self.webview().keyDown(&ns_event),
            KeyEventKind::Up => self.webview().keyUp(&ns_event),
            KeyEventKind::ModifiersChanged => self.webview().flagsChanged(&ns_event),
        }
        Ok(())
    }

    fn send_mouse_input(&mut self, event: MouseInput) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "send_mouse_input must be called on the main thread".into(),
            ));
        }
        let window = self.webview().window().ok_or_else(|| {
            WebSurfaceError::Platform(
                "WKWebView is not in a window — send_mouse_input requires the parent NSView to be embedded in an NSWindow".into(),
            )
        })?;

        let dispatch = synthesize_mouse_event(self.webview(), &window, event)?;
        let ns_event = dispatch.event;
        match dispatch.target {
            MouseTarget::MouseDown => self.webview().mouseDown(&ns_event),
            MouseTarget::MouseUp => self.webview().mouseUp(&ns_event),
            MouseTarget::MouseDragged => self.webview().mouseDragged(&ns_event),
            MouseTarget::MouseMoved => self.webview().mouseMoved(&ns_event),
            MouseTarget::RightMouseDown => self.webview().rightMouseDown(&ns_event),
            MouseTarget::RightMouseUp => self.webview().rightMouseUp(&ns_event),
            MouseTarget::RightMouseDragged => self.webview().rightMouseDragged(&ns_event),
            MouseTarget::OtherMouseDown => self.webview().otherMouseDown(&ns_event),
            MouseTarget::OtherMouseUp => self.webview().otherMouseUp(&ns_event),
            MouseTarget::OtherMouseDragged => self.webview().otherMouseDragged(&ns_event),
            MouseTarget::MouseExited => self.webview().mouseExited(&ns_event),
            MouseTarget::ScrollWheel => self.webview().scrollWheel(&ns_event),
        }
        self.observe_cursor_change();
        Ok(())
    }

    fn poll_cursor_shape(&mut self) -> Option<CursorShape> {
        self.cursor_shapes.pop_front()
    }

    fn send_drag_input(&mut self, _event: DragInput) -> Result<(), WebSurfaceError> {
        Err(WebSurfaceError::Unsupported(
            "WkWebViewProducer::send_drag_input — capture-mode drag forwarding requires \
             NSDraggingInfo synthesis (SPI); overlay-mode drag works automatically through \
             AppKit's responder chain without producer involvement",
        ))
    }

    fn send_pointer_input(&mut self, event: PointerInput) -> Result<(), WebSurfaceError> {
        let _ = event.device;
        let _ = event.pointer_id;
        let _ = event.pressure;
        let _ = event.tilt;

        let kind = match event.kind {
            PointerEventKind::Activate | PointerEventKind::Down => MouseEventKind::LeftButtonDown,
            PointerEventKind::Up => MouseEventKind::LeftButtonUp,
            PointerEventKind::Update | PointerEventKind::Enter => MouseEventKind::Move,
            PointerEventKind::Leave => MouseEventKind::Leave,
            PointerEventKind::CaptureChanged => {
                return Ok(());
            },
        };
        let mut virtual_keys = MouseVirtualKeys::default();
        if matches!(
            event.kind,
            PointerEventKind::Down | PointerEventKind::Update | PointerEventKind::Activate
        ) && event.device != PointerDevice::Mouse
        {
            virtual_keys.left_button = true;
        }
        let synthetic = MouseInput {
            kind,
            virtual_keys,
            mouse_data: 0,
            point: event.point,
        };
        self.send_mouse_input(synthetic)
    }

    fn resize(&mut self, size: PhysicalSize<u32>) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "resize must be called on the main thread".into(),
            ));
        }
        self.dpi_pending
            .store(false, std::sync::atomic::Ordering::Release);
        self.resize_internal(size)
    }

    fn set_offset(&mut self, x: f32, y: f32) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "set_offset must be called on the main thread".into(),
            ));
        }
        let scale = self.current_backing_scale();
        let ns_origin = NSPoint::new(f64::from(x) / scale, f64::from(y) / scale);
        self.webview().setFrameOrigin(ns_origin);
        self.config.offset = (x, y);
        self.update_capture_for_layout_change();
        Ok(())
    }
}
