use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::CursorShape;

use super::producer::WpeProducer;

const HIT_TEST_CONTEXT_DOCUMENT: u32 = 1 << 1;
const HIT_TEST_CONTEXT_LINK: u32 = 1 << 2;
const HIT_TEST_CONTEXT_IMAGE: u32 = 1 << 3;
const HIT_TEST_CONTEXT_MEDIA: u32 = 1 << 4;
const HIT_TEST_CONTEXT_EDITABLE: u32 = 1 << 5;
const HIT_TEST_CONTEXT_SCROLLBAR: u32 = 1 << 6;
const HIT_TEST_CONTEXT_SELECTION: u32 = 1 << 7;

pub(super) fn install(
    webview: &wpe_webkit::WebView,
    cursor_slot: &Rc<RefCell<Option<CursorShape>>>,
) {
    use wpe_webkit::WebViewExt;

    let slot = cursor_slot.clone();
    let last = Rc::new(Cell::new(0u32));
    webview.connect_mouse_target_changed(move |_view, hit, _modifiers| {
        let context = hit.context();
        if context == last.get() {
            return;
        }
        last.set(context);
        *slot.borrow_mut() = Some(shape_from_hit_test(context));
    });
}

impl WpeProducer {
    #[cfg(feature = "wpe")]
    pub fn wait_for_cursor_shape<F: Fn(&CursorShape) -> bool>(
        &self,
        timeout: Duration,
        predicate: F,
    ) -> Option<CursorShape> {
        let ctx = &self.handles.main_context;
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(shape) = self.cursor_shape.borrow_mut().take() {
                if predicate(&shape) {
                    return Some(shape);
                }
            }
            if Instant::now() >= deadline {
                return None;
            }
            ctx.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

pub(super) fn shape_from_hit_test(context: u32) -> CursorShape {
    if context & HIT_TEST_CONTEXT_EDITABLE != 0 {
        CursorShape::Text
    } else if context & HIT_TEST_CONTEXT_LINK != 0 {
        CursorShape::Pointer
    } else if context & HIT_TEST_CONTEXT_SCROLLBAR != 0 {
        CursorShape::Default
    } else if context & HIT_TEST_CONTEXT_SELECTION != 0 {
        CursorShape::Text
    } else if context & (HIT_TEST_CONTEXT_IMAGE | HIT_TEST_CONTEXT_MEDIA) != 0 {
        CursorShape::Default
    } else if context & HIT_TEST_CONTEXT_DOCUMENT != 0 {
        CursorShape::Default
    } else {
        CursorShape::Default
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_wins_over_link() {
        let ctx = HIT_TEST_CONTEXT_EDITABLE | HIT_TEST_CONTEXT_LINK;
        assert_eq!(shape_from_hit_test(ctx), CursorShape::Text);
    }

    #[test]
    fn link_maps_to_pointer() {
        assert_eq!(
            shape_from_hit_test(HIT_TEST_CONTEXT_LINK),
            CursorShape::Pointer
        );
    }

    #[test]
    fn selection_maps_to_text() {
        assert_eq!(
            shape_from_hit_test(HIT_TEST_CONTEXT_SELECTION),
            CursorShape::Text
        );
    }

    #[test]
    fn bare_document_maps_to_default() {
        assert_eq!(
            shape_from_hit_test(HIT_TEST_CONTEXT_DOCUMENT),
            CursorShape::Default
        );
    }

    #[test]
    fn empty_bitmask_maps_to_default() {
        assert_eq!(shape_from_hit_test(0), CursorShape::Default);
    }

    #[test]
    fn image_maps_to_default_over_document() {
        let ctx = HIT_TEST_CONTEXT_IMAGE | HIT_TEST_CONTEXT_DOCUMENT;
        assert_eq!(shape_from_hit_test(ctx), CursorShape::Default);
    }
}
