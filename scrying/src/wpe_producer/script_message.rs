use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use super::producer::{WebSurfaceEventQueue, WpeProducer};
use crate::{WebRequestId, WebSurfaceError, WebSurfaceEvent};

pub(super) const SCRY_HANDLER_NAME: &str = "scry";

pub(super) const CHROME_WEBVIEW_SHIM: &str = r#"
(function() {
    if (window.chrome && window.chrome.webview && window.chrome.webview.__scryInstalled) {
        return;
    }
    var listeners = new Set();
    window.chrome = window.chrome || {};
    window.chrome.webview = {
        __scryInstalled: true,
        postMessage: function(msg) {
            window.webkit.messageHandlers.scry.postMessage(String(msg));
        },
        addEventListener: function(type, cb) {
            if (type === 'message') { listeners.add(cb); }
        },
        removeEventListener: function(type, cb) {
            if (type === 'message') { listeners.delete(cb); }
        },
        __scryDispatch: function(data) {
            listeners.forEach(function(cb) {
                try { cb({ data: data }); } catch (e) {}
            });
        }
    };
})();
"#;

pub(super) fn escape_for_js(s: &str) -> String {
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
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            },
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn enqueue_page_message(
    legacy: &Rc<RefCell<VecDeque<String>>>,
    ordered: &WebSurfaceEventQueue,
    message: String,
) {
    legacy.borrow_mut().push_back(message.clone());
    ordered
        .borrow_mut()
        .push_back(WebSurfaceEvent::WebMessage(message));
}

pub(super) fn request_script_result(
    producer: &WpeProducer,
    id: WebRequestId,
    script: &str,
) -> Result<(), WebSurfaceError> {
    let script = format!(
        "(() => {{ const value = (0, eval)({}); const json = JSON.stringify(value); return json === undefined ? 'null' : json; }})()",
        escape_for_js(script)
    );
    let ordered = producer.web_surface_events.clone();
    wpe_webkit::WebViewExt::evaluate_javascript(
        &producer.handles.webview,
        &script,
        None,
        None,
        None::<&gio::Cancellable>,
        move |result| {
            let completion = match result {
                Err(error) => Err(error.message().to_owned()),
                Ok(value) => match value.context().and_then(|context| context.exception()) {
                    Some(exception) => Err(exception
                        .message()
                        .map(String::from)
                        .unwrap_or_else(|| "WPE JavaScript evaluation raised an exception".into())),
                    None => Ok(value.to_str().into()),
                },
            };
            ordered
                .borrow_mut()
                .push_back(WebSurfaceEvent::ScriptCompleted {
                    id,
                    result: completion,
                });
        },
    );
    Ok(())
}

pub(super) fn install(
    webview: &wpe_webkit::WebView,
    queue: Rc<RefCell<VecDeque<String>>>,
    ordered_events: WebSurfaceEventQueue,
) {
    use wpe_webkit::{UserContentInjectedFrames, UserScript, UserScriptInjectionTime, WebViewExt};

    let ucm = webview
        .user_content_manager()
        .expect("WebKitWebView auto-creates a default UserContentManager");

    ucm.connect_script_message_received(Some(SCRY_HANDLER_NAME), move |_ucm, value| {
        enqueue_page_message(&queue, &ordered_events, value.to_str().into());
    });

    let registered = ucm.register_script_message_handler(SCRY_HANDLER_NAME, None);
    debug_assert!(
        registered,
        "scry handler name collision on a freshly-created UCM is impossible",
    );

    ucm.add_script(&UserScript::new(
        CHROME_WEBVIEW_SHIM,
        UserContentInjectedFrames::AllFrames,
        UserScriptInjectionTime::Start,
        &[],
        &[],
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_plain_ascii() {
        assert_eq!(escape_for_js("hello"), "\"hello\"");
    }

    #[test]
    fn escape_double_quote() {
        assert_eq!(escape_for_js("a\"b"), r#""a\"b""#);
    }

    #[test]
    fn escape_newline() {
        assert_eq!(escape_for_js("a\nb"), r#""a\nb""#);
    }

    #[test]
    fn escape_control_byte() {
        assert_eq!(escape_for_js("\x01"), "\"\\u0001\"");
    }

    #[test]
    fn escape_empty_string() {
        assert_eq!(escape_for_js(""), "\"\"");
    }

    #[test]
    fn page_message_is_mirrored_without_changing_ordered_payload() {
        let legacy = Rc::new(RefCell::new(VecDeque::new()));
        let ordered = Rc::new(RefCell::new(VecDeque::new()));
        enqueue_page_message(&legacy, &ordered, "from-page".into());

        assert_eq!(
            legacy.borrow_mut().pop_front().as_deref(),
            Some("from-page")
        );
        assert!(matches!(
            ordered.borrow_mut().pop_front(),
            Some(WebSurfaceEvent::WebMessage(message)) if message == "from-page"
        ));
    }
}
