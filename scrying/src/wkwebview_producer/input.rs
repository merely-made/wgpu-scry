use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSWindow};
use objc2_core_graphics::{CGEvent, CGScrollEventUnit};
use objc2_foundation::NSPoint;
use objc2_web_kit::WKWebView;

use crate::{MouseEventKind, MouseInput, MouseVirtualKeys, WebSurfaceError};

#[derive(Clone, Copy)]
pub(super) enum MouseTarget {
    MouseDown,
    MouseUp,
    MouseDragged,
    MouseMoved,
    RightMouseDown,
    RightMouseUp,
    RightMouseDragged,
    OtherMouseDown,
    OtherMouseUp,
    OtherMouseDragged,
    MouseExited,
    ScrollWheel,
}

pub(super) struct MouseDispatch {
    pub(super) event: Retained<NSEvent>,
    pub(super) target: MouseTarget,
}

pub(super) fn synthesize_mouse_event(
    webview: &WKWebView,
    window: &NSWindow,
    event: MouseInput,
) -> Result<MouseDispatch, WebSurfaceError> {
    let scale = window.backingScaleFactor().max(1.0);
    let bounds = webview.bounds();
    let x_local = f64::from(event.point.0) / scale;
    let y_local_top_left = f64::from(event.point.1) / scale;
    let y_local_bottom_left = bounds.size.height - y_local_top_left;
    let local_pt = NSPoint::new(x_local, y_local_bottom_left);
    let window_pt = webview.convertPoint_toView(local_pt, None);

    let modifier_flags = modifier_flags_from_virtual_keys(event.virtual_keys);
    let window_number = window.windowNumber();

    let (event_type, target, click_count, button_number, pressure) = match event.kind {
        MouseEventKind::LeftButtonDown => (
            NSEventType::LeftMouseDown,
            MouseTarget::MouseDown,
            1,
            0,
            1.0,
        ),
        MouseEventKind::LeftButtonUp => (NSEventType::LeftMouseUp, MouseTarget::MouseUp, 1, 0, 0.0),
        MouseEventKind::LeftButtonDoubleClick => (
            NSEventType::LeftMouseDown,
            MouseTarget::MouseDown,
            2,
            0,
            1.0,
        ),
        MouseEventKind::RightButtonDown => (
            NSEventType::RightMouseDown,
            MouseTarget::RightMouseDown,
            1,
            0,
            1.0,
        ),
        MouseEventKind::RightButtonUp => (
            NSEventType::RightMouseUp,
            MouseTarget::RightMouseUp,
            1,
            0,
            0.0,
        ),
        MouseEventKind::RightButtonDoubleClick => (
            NSEventType::RightMouseDown,
            MouseTarget::RightMouseDown,
            2,
            0,
            1.0,
        ),
        MouseEventKind::MiddleButtonDown => (
            NSEventType::OtherMouseDown,
            MouseTarget::OtherMouseDown,
            1,
            2,
            1.0,
        ),
        MouseEventKind::MiddleButtonUp => (
            NSEventType::OtherMouseUp,
            MouseTarget::OtherMouseUp,
            1,
            2,
            0.0,
        ),
        MouseEventKind::MiddleButtonDoubleClick => (
            NSEventType::OtherMouseDown,
            MouseTarget::OtherMouseDown,
            2,
            2,
            1.0,
        ),
        MouseEventKind::XButtonDown => (
            NSEventType::OtherMouseDown,
            MouseTarget::OtherMouseDown,
            1,
            event.mouse_data.max(3),
            1.0,
        ),
        MouseEventKind::XButtonUp => (
            NSEventType::OtherMouseUp,
            MouseTarget::OtherMouseUp,
            1,
            event.mouse_data.max(3),
            0.0,
        ),
        MouseEventKind::XButtonDoubleClick => (
            NSEventType::OtherMouseDown,
            MouseTarget::OtherMouseDown,
            2,
            event.mouse_data.max(3),
            1.0,
        ),
        MouseEventKind::Move => {
            if event.virtual_keys.left_button {
                (
                    NSEventType::LeftMouseDragged,
                    MouseTarget::MouseDragged,
                    0,
                    0,
                    0.0,
                )
            } else if event.virtual_keys.right_button {
                (
                    NSEventType::RightMouseDragged,
                    MouseTarget::RightMouseDragged,
                    0,
                    0,
                    0.0,
                )
            } else if event.virtual_keys.middle_button {
                (
                    NSEventType::OtherMouseDragged,
                    MouseTarget::OtherMouseDragged,
                    0,
                    2,
                    0.0,
                )
            } else {
                (NSEventType::MouseMoved, MouseTarget::MouseMoved, 0, 0, 0.0)
            }
        }
        MouseEventKind::Leave => (
            NSEventType::MouseExited,
            MouseTarget::MouseExited,
            0,
            0,
            0.0,
        ),
        MouseEventKind::Wheel | MouseEventKind::HorizontalWheel => {
            return synthesize_scroll_wheel_event(webview, window, event);
        }
    };

    let _ = button_number;

    let ns_event = if matches!(event_type, NSEventType::MouseExited) {
        unsafe {
            NSEvent::enterExitEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_trackingNumber_userData(
                event_type,
                window_pt,
                modifier_flags,
                0.0,
                window_number,
                None,
                0,
                0,
                std::ptr::null_mut(),
            )
        }
    } else {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            event_type,
            window_pt,
            modifier_flags,
            0.0,
            window_number,
            None,
            0,
            click_count,
            pressure,
        )
    };

    let ns_event = ns_event.ok_or_else(|| {
        WebSurfaceError::Platform(
            "NSEvent factory returned nil for the synthesized mouse event".into(),
        )
    })?;

    Ok(MouseDispatch {
        event: ns_event,
        target,
    })
}

pub(super) fn synthesize_scroll_wheel_event(
    webview: &WKWebView,
    window: &NSWindow,
    event: MouseInput,
) -> Result<MouseDispatch, WebSurfaceError> {
    let (wheel_count, wheel1, wheel2) = match event.kind {
        MouseEventKind::Wheel => (1u32, event.mouse_data, 0i32),
        MouseEventKind::HorizontalWheel => (2u32, 0i32, event.mouse_data),
        _ => unreachable!("synthesize_scroll_wheel_event called with non-wheel kind"),
    };
    let cg_event = CGEvent::new_scroll_wheel_event2(
        None,
        CGScrollEventUnit::Pixel,
        wheel_count,
        wheel1,
        wheel2,
        0,
    )
    .ok_or_else(|| {
        WebSurfaceError::Platform("CGEventCreateScrollWheelEvent2 returned nil".into())
    })?;

    let scale = window.backingScaleFactor().max(1.0);
    let x_local_pt = f64::from(event.point.0) / scale;
    let y_local_top_pt = f64::from(event.point.1) / scale;
    let bounds = webview.bounds();
    let local_pt = NSPoint::new(x_local_pt, bounds.size.height - y_local_top_pt);
    let window_pt = webview.convertPoint_toView(local_pt, None);
    let screen_pt = window.convertPointToScreen(window_pt);
    let primary_screen_height = objc2_app_kit::NSScreen::mainScreen(
        objc2_foundation::MainThreadMarker::new()
            .expect("synthesize_scroll_wheel_event must run on main thread"),
    )
    .map(|s| s.frame().size.height)
    .unwrap_or(0.0);
    let cg_location = objc2_core_foundation::CGPoint {
        x: screen_pt.x,
        y: primary_screen_height - screen_pt.y,
    };
    CGEvent::set_location(Some(&cg_event), cg_location);

    let mut cg_flags = objc2_core_graphics::CGEventFlags::empty();
    if event.virtual_keys.shift {
        cg_flags |= objc2_core_graphics::CGEventFlags::MaskShift;
    }
    if event.virtual_keys.control {
        cg_flags |= objc2_core_graphics::CGEventFlags::MaskControl;
    }
    CGEvent::set_flags(Some(&cg_event), cg_flags);

    let ns_event = NSEvent::eventWithCGEvent(&cg_event).ok_or_else(|| {
        WebSurfaceError::Platform("NSEvent::eventWithCGEvent returned nil".into())
    })?;
    Ok(MouseDispatch {
        event: ns_event,
        target: MouseTarget::ScrollWheel,
    })
}

pub(super) fn modifier_flags_from_virtual_keys(keys: MouseVirtualKeys) -> NSEventModifierFlags {
    let mut flags = NSEventModifierFlags::empty();
    if keys.shift {
        flags |= NSEventModifierFlags::Shift;
    }
    if keys.control {
        flags |= NSEventModifierFlags::Control;
    }
    flags
}
