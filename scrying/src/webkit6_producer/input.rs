use crate::{
    DragEventKind, DragInput, KeyEventKind, KeyboardInput, MouseEventKind, MouseInput,
    MouseVirtualKeys, PointerEventKind, PointerInput,
};

use super::script_message::escape_for_js;

pub(crate) fn mouse_event_js(input: MouseInput) -> String {
    let (type_name, button, _is_wheel) = mouse_kind_to_type(input.kind);
    let buttons_mask = mouse_buttons_mask(&input.virtual_keys);
    let (x, y) = (input.point.0, input.point.1);

    if matches!(
        input.kind,
        MouseEventKind::Wheel | MouseEventKind::HorizontalWheel
    ) {
        let delta = input.mouse_data;
        let (dx, dy) = if matches!(input.kind, MouseEventKind::HorizontalWheel) {
            (delta, 0)
        } else {
            (0, -delta * 16 / 120)
        };
        return format!(
            r#"(function() {{
    var x = {x}, y = {y};
    var t = document.elementFromPoint(x, y) || document.body;
    if (!t) return;
    t.dispatchEvent(new WheelEvent("wheel", {{
        bubbles: true, cancelable: true, view: window,
        clientX: x, clientY: y,
        deltaX: {dx}, deltaY: {dy}, deltaMode: 0,
        ctrlKey: {ctrl}, shiftKey: {shift},
        buttons: {buttons_mask}
    }}));
}})();"#,
            ctrl = bool_lit(input.virtual_keys.control),
            shift = bool_lit(input.virtual_keys.shift),
        );
    }

    format!(
        r#"(function() {{
    var x = {x}, y = {y};
    var t = document.elementFromPoint(x, y) || document.body;
    if (!t) return;
    t.dispatchEvent(new MouseEvent("{type_name}", {{
        bubbles: true, cancelable: true, view: window,
        clientX: x, clientY: y, button: {button}, buttons: {buttons_mask},
        ctrlKey: {ctrl}, shiftKey: {shift}
    }}));
}})();"#,
        ctrl = bool_lit(input.virtual_keys.control),
        shift = bool_lit(input.virtual_keys.shift),
    )
}

pub(crate) fn pointer_event_js(input: PointerInput) -> String {
    let type_name = match input.kind {
        PointerEventKind::Down | PointerEventKind::Activate => "pointerdown",
        PointerEventKind::Up => "pointerup",
        PointerEventKind::Update => "pointermove",
        PointerEventKind::Enter => "pointerenter",
        PointerEventKind::Leave => "pointerleave",
        PointerEventKind::CaptureChanged => "pointercancel",
    };
    let pointer_type = match input.device {
        crate::PointerDevice::Touch => "touch",
        crate::PointerDevice::Pen => "pen",
        crate::PointerDevice::Mouse => "mouse",
    };
    let (x, y) = (input.point.0, input.point.1);
    format!(
        r#"(function() {{
    var x = {x}, y = {y};
    var t = document.elementFromPoint(x, y) || document.body;
    if (!t) return;
    t.dispatchEvent(new PointerEvent("{type_name}", {{
        bubbles: true, cancelable: true, view: window,
        pointerId: {id}, pointerType: "{pointer_type}",
        pressure: {pressure},
        clientX: x, clientY: y, isPrimary: true
    }}));
}})();"#,
        id = input.pointer_id,
        pressure = input.pressure,
    )
}

pub(crate) fn keyboard_event_js(input: &KeyboardInput) -> String {
    let type_name = match input.kind {
        KeyEventKind::Down => "keydown",
        KeyEventKind::Up => "keyup",
        KeyEventKind::ModifiersChanged => return String::new(),
    };
    let key = escape_for_js(&input.characters);
    let code = escape_for_js(&input.characters_ignoring_modifiers);
    format!(
        r#"(function() {{
    var t = document.activeElement || document.body;
    if (!t) return;
    t.dispatchEvent(new KeyboardEvent("{type_name}", {{
        bubbles: true, cancelable: true,
        key: {key}, code: {code}, keyCode: {keycode},
        ctrlKey: {ctrl}, shiftKey: {shift}, altKey: {alt}, metaKey: {meta},
        repeat: {repeat}
    }}));
}})();"#,
        keycode = input.virtual_key_code,
        ctrl = bool_lit(input.modifiers.control),
        shift = bool_lit(input.modifiers.shift),
        alt = bool_lit(input.modifiers.alt),
        meta = bool_lit(input.modifiers.meta),
        repeat = bool_lit(input.is_repeat),
    )
}

#[allow(dead_code)]
pub(crate) fn focus_page_js() -> &'static str {
    "(function() { if (document.body) document.body.focus(); })();"
}

pub(crate) fn drag_event_js(input: DragInput) -> String {
    let type_name = match input.kind {
        DragEventKind::Enter => "dragenter",
        DragEventKind::Over => "dragover",
        DragEventKind::Leave => "dragleave",
        DragEventKind::Drop => "drop",
    };
    let (x, y) = (input.point.0, input.point.1);
    format!(
        r#"(function() {{
    var x = {x}, y = {y};
    var t = document.elementFromPoint(x, y) || document.body;
    if (!t) return;
    var dt;
    try {{ dt = new DataTransfer(); }} catch (e) {{ dt = null; }}
    t.dispatchEvent(new DragEvent("{type_name}", {{
        bubbles: true, cancelable: true, view: window,
        clientX: x, clientY: y,
        ctrlKey: {ctrl}, shiftKey: {shift},
        dataTransfer: dt
    }}));
}})();"#,
        ctrl = bool_lit(input.virtual_keys.control),
        shift = bool_lit(input.virtual_keys.shift),
    )
}

fn mouse_kind_to_type(kind: MouseEventKind) -> (&'static str, u32, bool) {
    match kind {
        MouseEventKind::LeftButtonDown => ("mousedown", 0, false),
        MouseEventKind::LeftButtonUp => ("mouseup", 0, false),
        MouseEventKind::LeftButtonDoubleClick => ("dblclick", 0, false),
        MouseEventKind::MiddleButtonDown => ("mousedown", 1, false),
        MouseEventKind::MiddleButtonUp => ("mouseup", 1, false),
        MouseEventKind::MiddleButtonDoubleClick => ("dblclick", 1, false),
        MouseEventKind::RightButtonDown => ("mousedown", 2, false),
        MouseEventKind::RightButtonUp => ("mouseup", 2, false),
        MouseEventKind::RightButtonDoubleClick => ("dblclick", 2, false),
        MouseEventKind::XButtonDown => ("mousedown", 3, false),
        MouseEventKind::XButtonUp => ("mouseup", 3, false),
        MouseEventKind::XButtonDoubleClick => ("dblclick", 3, false),
        MouseEventKind::Move => ("mousemove", 0, false),
        MouseEventKind::Wheel => ("wheel", 0, true),
        MouseEventKind::HorizontalWheel => ("wheel", 0, true),
        MouseEventKind::Leave => ("mouseleave", 0, false),
    }
}

fn mouse_buttons_mask(vk: &MouseVirtualKeys) -> u32 {
    let mut mask = 0;
    if vk.left_button {
        mask |= 1;
    }
    if vk.right_button {
        mask |= 2;
    }
    if vk.middle_button {
        mask |= 4;
    }
    if vk.x_button1 {
        mask |= 8;
    }
    if vk.x_button2 {
        mask |= 16;
    }
    mask
}

#[inline]
fn bool_lit(b: bool) -> &'static str {
    if b { "true" } else { "false" }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::{KeyModifierFlags, PointerDevice};

    #[test]
    fn mouse_event_js_left_button_down_dispatches_mousedown() {
        let input = MouseInput {
            kind: MouseEventKind::LeftButtonDown,
            point: (10, 20),
            virtual_keys: MouseVirtualKeys::default(),
            mouse_data: 0,
        };
        let js = mouse_event_js(input);
        assert!(js.contains(r#"new MouseEvent("mousedown""#));
        assert!(js.contains("clientX: x, clientY: y"));
        assert!(js.contains("var x = 10, y = 20"));
        assert!(js.contains("button: 0"));
    }

    #[test]
    fn mouse_event_js_wheel_uses_wheel_event() {
        let input = MouseInput {
            kind: MouseEventKind::Wheel,
            point: (0, 0),
            virtual_keys: MouseVirtualKeys::default(),
            mouse_data: 120,
        };
        let js = mouse_event_js(input);
        assert!(js.contains(r#"new WheelEvent("wheel""#));
        assert!(js.contains("deltaY: -16"));
        assert!(js.contains("deltaX: 0"));
    }

    #[test]
    fn keyboard_event_js_modifiers_changed_is_empty() {
        let input = KeyboardInput {
            kind: KeyEventKind::ModifiersChanged,
            virtual_key_code: 0,
            characters: String::new(),
            characters_ignoring_modifiers: String::new(),
            modifiers: KeyModifierFlags::default(),
            is_repeat: false,
        };
        assert!(keyboard_event_js(&input).is_empty());
    }

    #[test]
    fn keyboard_event_js_keydown_carries_modifiers() {
        let input = KeyboardInput {
            kind: KeyEventKind::Down,
            virtual_key_code: 65,
            characters: "a".into(),
            characters_ignoring_modifiers: "KeyA".into(),
            modifiers: KeyModifierFlags {
                shift: true,
                control: true,
                alt: false,
                meta: false,
                caps_lock: false,
            },
            is_repeat: false,
        };
        let js = keyboard_event_js(&input);
        assert!(js.contains(r#"new KeyboardEvent("keydown""#));
        assert!(js.contains(r#"key: "a""#));
        assert!(js.contains(r#"code: "KeyA""#));
        assert!(js.contains("keyCode: 65"));
        assert!(js.contains("ctrlKey: true"));
        assert!(js.contains("shiftKey: true"));
        assert!(js.contains("altKey: false"));
        assert!(js.contains("metaKey: false"));
    }

    #[test]
    fn keyboard_event_js_escapes_quotes_in_characters() {
        let input = KeyboardInput {
            kind: KeyEventKind::Down,
            virtual_key_code: 0,
            characters: "\"".into(),
            characters_ignoring_modifiers: "\\".into(),
            modifiers: KeyModifierFlags::default(),
            is_repeat: false,
        };
        let js = keyboard_event_js(&input);
        assert!(js.contains(r#"key: "\"""#));
        assert!(js.contains(r#"code: "\\""#));
    }

    #[test]
    fn pointer_event_js_touch_uses_pointer_event() {
        let input = PointerInput {
            kind: PointerEventKind::Down,
            device: PointerDevice::Touch,
            point: (5, 7),
            pointer_id: 42,
            pressure: 0.5,
            tilt: (0.0, 0.0),
        };
        let js = pointer_event_js(input);
        assert!(js.contains(r#"new PointerEvent("pointerdown""#));
        assert!(js.contains(r#"pointerType: "touch""#));
        assert!(js.contains("pointerId: 42"));
        assert!(js.contains("pressure: 0.5"));
    }

    #[test]
    fn drag_event_js_drop_uses_drag_event() {
        let input = DragInput {
            kind: DragEventKind::Drop,
            virtual_keys: MouseVirtualKeys::default(),
            point: (100, 200),
            allowed_effects: 0,
        };
        let js = drag_event_js(input);
        assert!(js.contains(r#"new DragEvent("drop""#));
        assert!(js.contains("var x = 100, y = 200"));
    }

    #[test]
    fn mouse_buttons_mask_encodes_each_button() {
        let mut vk = MouseVirtualKeys::default();
        vk.left_button = true;
        vk.right_button = true;
        assert_eq!(super::mouse_buttons_mask(&vk), 1 | 2);
        let mut vk = MouseVirtualKeys::default();
        vk.middle_button = true;
        vk.x_button1 = true;
        vk.x_button2 = true;
        assert_eq!(super::mouse_buttons_mask(&vk), 4 | 8 | 16);
    }
}
