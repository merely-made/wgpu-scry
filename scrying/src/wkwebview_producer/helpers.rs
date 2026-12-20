use std::path::Path;
use std::time::Instant;

use dpi::PhysicalSize;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::{NSCursor, NSEventModifierFlags, NSView};
use objc2_foundation::{
    MainThreadMarker, NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSRunLoop, NSSize, NSString,
    NSUUID,
};

use crate::CursorShape;

pub(super) fn profile_uuid_for_path(path: &Path, _mtm: MainThreadMarker) -> Retained<NSUUID> {
    let bytes = path.as_os_str().as_encoded_bytes();
    let mut h = profile_uuid_helpers::FNV1A_128_OFFSET;
    for &b in bytes {
        h ^= b as u128;
        h = h.wrapping_mul(profile_uuid_helpers::FNV1A_128_PRIME);
    }
    let mut out = h.to_be_bytes();
    out[6] = (out[6] & 0x0F) | 0x80;
    out[8] = (out[8] & 0x3F) | 0x80;
    let formatted = format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        out[0],
        out[1],
        out[2],
        out[3],
        out[4],
        out[5],
        out[6],
        out[7],
        out[8],
        out[9],
        out[10],
        out[11],
        out[12],
        out[13],
        out[14],
        out[15],
    );
    let ns_string = NSString::from_str(&formatted);
    NSUUID::initWithUUIDString(NSUUID::alloc(), &ns_string)
        .expect("FNV-1a UUID string should always parse as a valid NSUUID")
}

mod profile_uuid_helpers {
    pub(super) const FNV1A_128_OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    pub(super) const FNV1A_128_PRIME: u128 = 0x0000000001000000000000000000013b;
}

pub(super) fn backing_scale_for(parent_view: &NSView) -> objc2_core_foundation::CGFloat {
    if let Some(window) = parent_view.window() {
        return window.backingScaleFactor();
    }
    1.0
}

pub(super) fn ns_rect_from_pixels(
    offset_pixels: (f32, f32),
    size_pixels: PhysicalSize<u32>,
    backing_scale: objc2_core_foundation::CGFloat,
) -> NSRect {
    let origin = NSPoint::new(
        f64::from(offset_pixels.0) / backing_scale,
        f64::from(offset_pixels.1) / backing_scale,
    );
    let size = NSSize::new(
        f64::from(size_pixels.width) / backing_scale,
        f64::from(size_pixels.height) / backing_scale,
    );
    NSRect::new(origin, size)
}

#[allow(deprecated)]
pub(super) fn current_cursor_shape() -> CursorShape {
    let Some(current) = NSCursor::currentSystemCursor() else {
        return CursorShape::Default;
    };
    let candidates: [(CursorShape, Retained<NSCursor>); 13] = [
        (CursorShape::Default, NSCursor::arrowCursor()),
        (CursorShape::Text, NSCursor::IBeamCursor()),
        (CursorShape::Pointer, NSCursor::pointingHandCursor()),
        (CursorShape::Crosshair, NSCursor::crosshairCursor()),
        (CursorShape::Grab, NSCursor::openHandCursor()),
        (CursorShape::Grabbing, NSCursor::closedHandCursor()),
        (
            CursorShape::NotAllowed,
            NSCursor::operationNotAllowedCursor(),
        ),
        (CursorShape::Help, NSCursor::contextualMenuCursor()),
        (CursorShape::ResizeNs, NSCursor::resizeUpDownCursor()),
        (CursorShape::ResizeEw, NSCursor::resizeLeftRightCursor()),
        (CursorShape::Move, NSCursor::dragCopyCursor()),
        (CursorShape::Pointer, NSCursor::dragLinkCursor()),
        (CursorShape::Wait, NSCursor::disappearingItemCursor()),
    ];
    for (shape, candidate) in &candidates {
        if &*current == candidate.as_ref() {
            return shape.clone();
        }
    }
    CursorShape::Default
}

pub(super) fn key_modifier_flags(keys: crate::KeyModifierFlags) -> NSEventModifierFlags {
    let mut flags = NSEventModifierFlags::empty();
    if keys.shift {
        flags |= NSEventModifierFlags::Shift;
    }
    if keys.control {
        flags |= NSEventModifierFlags::Control;
    }
    if keys.alt {
        flags |= NSEventModifierFlags::Option;
    }
    if keys.meta {
        flags |= NSEventModifierFlags::Command;
    }
    if keys.caps_lock {
        flags |= NSEventModifierFlags::CapsLock;
    }
    flags
}

pub(super) fn js_string_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(super) fn pump_until<T>(
    timeout: std::time::Duration,
    mut predicate: impl FnMut() -> Option<T>,
) -> Result<T, ()> {
    let start = Instant::now();
    let run_loop = NSRunLoop::currentRunLoop();
    loop {
        if let Some(value) = predicate() {
            return Ok(value);
        }
        if start.elapsed() >= timeout {
            return Err(());
        }
        let until = NSDate::dateWithTimeIntervalSinceNow(0.016);
        let _ = run_loop.runMode_beforeDate(unsafe { NSDefaultRunLoopMode }, &until);
    }
}

#[cfg(test)]
mod tests {
    use super::js_string_literal;

    #[test]
    fn js_string_literal_escapes_quotes_and_backslashes() {
        assert_eq!(js_string_literal("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn js_string_literal_escapes_short_form_control_chars() {
        assert_eq!(js_string_literal("a\nb\tc\rd"), "\"a\\nb\\tc\\rd\"");
    }

    #[test]
    fn js_string_literal_escapes_generic_control_chars() {
        assert_eq!(js_string_literal("\x07"), "\"\\u0007\"");
    }

    #[test]
    fn js_string_literal_escapes_line_separators() {
        assert_eq!(js_string_literal("\u{2028}"), "\"\\u2028\"");
        assert_eq!(js_string_literal("\u{2029}"), "\"\\u2029\"");
    }

    #[test]
    fn js_string_literal_passes_unicode() {
        assert_eq!(js_string_literal("héllo 🦀"), "\"héllo 🦀\"");
    }
}
