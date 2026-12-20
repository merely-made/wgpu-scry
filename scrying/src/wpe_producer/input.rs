use crate::{
    KeyEventKind, KeyboardInput, MouseEventKind, MouseInput, PointerDevice, PointerEventKind,
    PointerInput, WebSurfaceError,
};
use wpe_platform::{Event, EventType, InputSource, Modifiers, ViewExt};

pub(super) fn mouse_button_index(kind: MouseEventKind) -> Option<u32> {
    match kind {
        MouseEventKind::LeftButtonDown
        | MouseEventKind::LeftButtonUp
        | MouseEventKind::LeftButtonDoubleClick => Some(1),
        MouseEventKind::MiddleButtonDown
        | MouseEventKind::MiddleButtonUp
        | MouseEventKind::MiddleButtonDoubleClick => Some(2),
        MouseEventKind::RightButtonDown
        | MouseEventKind::RightButtonUp
        | MouseEventKind::RightButtonDoubleClick => Some(3),
        _ => None,
    }
}

pub(super) fn is_mouse_down(kind: MouseEventKind) -> bool {
    matches!(
        kind,
        MouseEventKind::LeftButtonDown
            | MouseEventKind::MiddleButtonDown
            | MouseEventKind::RightButtonDown
            | MouseEventKind::LeftButtonDoubleClick
            | MouseEventKind::MiddleButtonDoubleClick
            | MouseEventKind::RightButtonDoubleClick
    )
}

pub(super) fn mouse_press_count(kind: MouseEventKind) -> u32 {
    match kind {
        MouseEventKind::LeftButtonDoubleClick
        | MouseEventKind::MiddleButtonDoubleClick
        | MouseEventKind::RightButtonDoubleClick => 2,
        MouseEventKind::LeftButtonDown
        | MouseEventKind::MiddleButtonDown
        | MouseEventKind::RightButtonDown => 1,
        _ => 0,
    }
}

pub(super) fn wheel_deltas(ev: &MouseInput) -> (f64, f64) {
    match ev.kind {
        MouseEventKind::Wheel => (0.0, ev.mouse_data as f64),
        MouseEventKind::HorizontalWheel => (ev.mouse_data as f64, 0.0),
        _ => (0.0, 0.0),
    }
}

pub(super) fn pointer_kind_to_wpe(kind: PointerEventKind) -> Option<(EventType, bool)> {
    match kind {
        PointerEventKind::Update => Some((EventType::PointerMove, true)),
        PointerEventKind::Down | PointerEventKind::Activate => {
            Some((EventType::PointerDown, false))
        },
        PointerEventKind::Up => Some((EventType::PointerUp, false)),
        _ => None,
    }
}

pub(super) fn touch_kind_to_wpe(kind: PointerEventKind) -> Option<EventType> {
    match kind {
        PointerEventKind::Update => Some(EventType::TouchMove),
        PointerEventKind::Down | PointerEventKind::Activate => Some(EventType::TouchDown),
        PointerEventKind::Up => Some(EventType::TouchUp),
        PointerEventKind::Leave | PointerEventKind::CaptureChanged => Some(EventType::TouchCancel),
        _ => None,
    }
}

fn modifier_flags(m: crate::KeyModifierFlags) -> Modifiers {
    let mut bits = Modifiers::empty();
    bits.set(Modifiers::KEYBOARD_CONTROL, m.control);
    bits.set(Modifiers::KEYBOARD_SHIFT, m.shift);
    bits.set(Modifiers::KEYBOARD_ALT, m.alt);
    bits.set(Modifiers::KEYBOARD_META, m.meta);
    bits.set(Modifiers::KEYBOARD_CAPS_LOCK, m.caps_lock);
    bits
}

pub(super) fn dispatch_keyboard(view: &wpe_platform::View, ev: &KeyboardInput) {
    let ty = match ev.kind {
        KeyEventKind::Down => EventType::KeyboardKeyDown,
        KeyEventKind::Up => EventType::KeyboardKeyUp,
        KeyEventKind::ModifiersChanged => return,
    };
    let event = Event::keyboard_new(
        ty,
        view,
        InputSource::Keyboard,
        0,
        modifier_flags(ev.modifiers),
        ev.virtual_key_code,
        0,
    );
    view.event(&event);
}

pub(super) fn dispatch_mouse(view: &wpe_platform::View, ev: &MouseInput) {
    let (x, y) = (ev.point.0 as f64, ev.point.1 as f64);
    let none = Modifiers::empty();
    let event = match ev.kind {
        MouseEventKind::Wheel | MouseEventKind::HorizontalWheel => {
            let (dx, dy) = wheel_deltas(ev);
            Event::scroll_new(
                view,
                InputSource::Mouse,
                0,
                none,
                dx,
                dy,
                false,
                false,
                x,
                y,
            )
        },
        MouseEventKind::Move => Event::pointer_move_new(
            EventType::PointerMove,
            view,
            InputSource::Mouse,
            0,
            none,
            x,
            y,
            0.0,
            0.0,
        ),
        kind => {
            let Some(button) = mouse_button_index(kind) else {
                return;
            };
            let ty = if is_mouse_down(kind) {
                EventType::PointerDown
            } else {
                EventType::PointerUp
            };
            Event::pointer_button_new(
                ty,
                view,
                InputSource::Mouse,
                0,
                none,
                button,
                x,
                y,
                mouse_press_count(kind),
            )
        },
    };
    view.event(&event);
}

pub(super) fn dispatch_pointer(
    view: &wpe_platform::View,
    ev: &PointerInput,
) -> Result<(), WebSurfaceError> {
    let (x, y) = (ev.point.0 as f64, ev.point.1 as f64);
    let none = Modifiers::empty();

    if ev.device == PointerDevice::Touch {
        let Some(ty) = touch_kind_to_wpe(ev.kind) else {
            return Ok(());
        };
        let event = Event::touch_new(
            ty,
            view,
            InputSource::Touchscreen,
            0,
            none,
            ev.pointer_id,
            x,
            y,
        );
        view.event(&event);
        return Ok(());
    }

    let Some((ty, is_move)) = pointer_kind_to_wpe(ev.kind) else {
        return Ok(());
    };
    let source = match ev.device {
        PointerDevice::Pen => InputSource::Pen,
        _ => InputSource::Mouse,
    };
    let event = if is_move {
        Event::pointer_move_new(ty, view, source, 0, none, x, y, 0.0, 0.0)
    } else {
        let press_count = u32::from(ty == EventType::PointerDown);
        Event::pointer_button_new(ty, view, source, 0, none, 1, x, y, press_count)
    };
    view.event(&event);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_button_index_left_middle_right() {
        assert_eq!(mouse_button_index(MouseEventKind::LeftButtonDown), Some(1));
        assert_eq!(
            mouse_button_index(MouseEventKind::MiddleButtonDown),
            Some(2)
        );
        assert_eq!(mouse_button_index(MouseEventKind::RightButtonDown), Some(3));
    }

    #[test]
    fn mouse_button_index_double_clicks_match_single() {
        assert_eq!(
            mouse_button_index(MouseEventKind::LeftButtonDoubleClick),
            Some(1)
        );
    }

    #[test]
    fn mouse_button_index_non_button_kinds_return_none() {
        assert_eq!(mouse_button_index(MouseEventKind::Move), None);
        assert_eq!(mouse_button_index(MouseEventKind::Wheel), None);
        assert_eq!(mouse_button_index(MouseEventKind::XButtonDown), None);
    }

    #[test]
    fn is_mouse_down_classifies_correctly() {
        assert!(is_mouse_down(MouseEventKind::LeftButtonDown));
        assert!(is_mouse_down(MouseEventKind::MiddleButtonDoubleClick));
        assert!(!is_mouse_down(MouseEventKind::LeftButtonUp));
        assert!(!is_mouse_down(MouseEventKind::Move));
    }

    #[test]
    fn press_count_double_is_two_single_is_one_release_is_zero() {
        assert_eq!(mouse_press_count(MouseEventKind::LeftButtonDoubleClick), 2);
        assert_eq!(mouse_press_count(MouseEventKind::LeftButtonDown), 1);
        assert_eq!(mouse_press_count(MouseEventKind::LeftButtonUp), 0);
        assert_eq!(mouse_press_count(MouseEventKind::Move), 0);
    }

    #[test]
    fn wheel_deltas_vertical_and_horizontal() {
        let v = MouseInput {
            kind: MouseEventKind::Wheel,
            virtual_keys: Default::default(),
            mouse_data: 120,
            point: (0, 0),
        };
        assert_eq!(wheel_deltas(&v), (0.0, 120.0));
        let h = MouseInput {
            kind: MouseEventKind::HorizontalWheel,
            virtual_keys: Default::default(),
            mouse_data: -40,
            point: (0, 0),
        };
        assert_eq!(wheel_deltas(&h), (-40.0, 0.0));
        let m = MouseInput {
            kind: MouseEventKind::Move,
            virtual_keys: Default::default(),
            mouse_data: 999,
            point: (0, 0),
        };
        assert_eq!(wheel_deltas(&m), (0.0, 0.0));
    }

    #[test]
    fn pointer_kind_translation() {
        assert_eq!(
            pointer_kind_to_wpe(PointerEventKind::Update),
            Some((EventType::PointerMove, true))
        );
        assert_eq!(
            pointer_kind_to_wpe(PointerEventKind::Down),
            Some((EventType::PointerDown, false))
        );
        assert_eq!(
            pointer_kind_to_wpe(PointerEventKind::Up),
            Some((EventType::PointerUp, false))
        );
        assert_eq!(pointer_kind_to_wpe(PointerEventKind::Enter), None);
        assert_eq!(pointer_kind_to_wpe(PointerEventKind::Leave), None);
        assert_eq!(pointer_kind_to_wpe(PointerEventKind::CaptureChanged), None);
    }

    #[test]
    fn touch_kind_translation() {
        assert_eq!(
            touch_kind_to_wpe(PointerEventKind::Down),
            Some(EventType::TouchDown)
        );
        assert_eq!(
            touch_kind_to_wpe(PointerEventKind::Activate),
            Some(EventType::TouchDown)
        );
        assert_eq!(
            touch_kind_to_wpe(PointerEventKind::Up),
            Some(EventType::TouchUp)
        );
        assert_eq!(
            touch_kind_to_wpe(PointerEventKind::Update),
            Some(EventType::TouchMove)
        );
        assert_eq!(
            touch_kind_to_wpe(PointerEventKind::Leave),
            Some(EventType::TouchCancel)
        );
        assert_eq!(
            touch_kind_to_wpe(PointerEventKind::CaptureChanged),
            Some(EventType::TouchCancel)
        );
        assert_eq!(touch_kind_to_wpe(PointerEventKind::Enter), None);
    }
}
