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
