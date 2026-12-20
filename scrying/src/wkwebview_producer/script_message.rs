use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol, NSString};
use objc2_web_kit::{WKScriptMessage, WKScriptMessageHandler, WKUserContentController};

use super::nav_delegate::NavState;
use crate::{NavigationEvent, WebSurfaceEvent};

use super::nav_delegate::WebSurfaceEventQueue;

pub(super) const HOST_BRIDGE_HANDLER_NAME: &str = "scryingHostBridge";

pub(super) const HOST_BRIDGE_USER_SCRIPT: &str = r#"(function() {
    if (window.chrome && window.chrome.webview && window.chrome.webview._dispatchHostMessage) return;
    var listeners = [];
    window.chrome = window.chrome || {};
    window.chrome.webview = {
        postMessage: function(msg) {
            window.webkit.messageHandlers.scryingHostBridge.postMessage(msg);
        },
        addEventListener: function(type, handler) {
            if (type === 'message') listeners.push(handler);
        },
        removeEventListener: function(type, handler) {
            if (type === 'message') {
                var i = listeners.indexOf(handler);
                if (i >= 0) listeners.splice(i, 1);
            }
        }
    };
    Object.defineProperty(window.chrome.webview, '_dispatchHostMessage', {
        value: function(payload) {
            var event = { data: payload, source: window.chrome.webview };
            for (var i = 0; i < listeners.length; i++) {
                try { listeners[i](event); } catch (e) { console.error(e); }
            }
        },
        enumerable: false,
        writable: false,
        configurable: false
    });
})();
"#;

pub(super) struct ScriptMessageHandlerState {
    pub(super) messages: Arc<Mutex<VecDeque<String>>>,
    pub(super) web_surface_events: WebSurfaceEventQueue,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ScriptMessageHandlerState]
    pub(super) struct ScriptMessageHandler;

    unsafe impl NSObjectProtocol for ScriptMessageHandler {}

    unsafe impl WKScriptMessageHandler for ScriptMessageHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _ucc: &WKUserContentController, message: &WKScriptMessage) {
            let body = unsafe { message.body() };
            if let Some(ns_string) = body.downcast_ref::<NSString>() {
                let message = ns_string.to_string();
                if let Ok(mut queue) = self.ivars().messages.lock() {
                    queue.push_back(message.clone());
                }
                self.ivars()
                    .web_surface_events
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push_back(WebSurfaceEvent::WebMessage(message));
            }
        }
    }
);

impl ScriptMessageHandler {
    pub(super) fn new(
        mtm: MainThreadMarker,
        messages: Arc<Mutex<VecDeque<String>>>,
        web_surface_events: WebSurfaceEventQueue,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ScriptMessageHandlerState {
            messages,
            web_surface_events,
        });
        unsafe { msg_send![super(this), init] }
    }
}

pub(super) const CONTEXT_MENU_HANDLER_NAME: &str = "scryingContextMenu";

pub(super) const CONTEXT_MENU_USER_SCRIPT: &str = r#"(function() {
    if (window.__scryingContextMenuInstalled) return;
    window.__scryingContextMenuInstalled = true;
    document.addEventListener('contextmenu', function(e) {
        var linkUrl = '';
        var imageUrl = '';
        var node = e.target;
        while (node && node !== document) {
            if (!linkUrl && node.tagName === 'A' && node.href) {
                linkUrl = node.href;
            }
            if (!imageUrl && node.tagName === 'IMG' && node.src) {
                imageUrl = node.src;
            }
            if (linkUrl && imageUrl) break;
            node = node.parentNode;
        }
        var payload = [
            window.location.href,
            String(e.clientX),
            String(e.clientY),
            linkUrl,
            imageUrl,
        ].join('\u0000');
        try {
            window.webkit.messageHandlers.scryingContextMenu.postMessage(payload);
        } catch (_) { }
        if (window.__scryingSuppressContextMenu !== false) {
            e.preventDefault();
        }
    }, true);
})();
"#;

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Arc<Mutex<NavState>>]
    pub(super) struct ContextMenuMessageHandler;

    unsafe impl NSObjectProtocol for ContextMenuMessageHandler {}

    unsafe impl WKScriptMessageHandler for ContextMenuMessageHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(
            &self,
            _ucc: &WKUserContentController,
            message: &WKScriptMessage,
        ) {
            let body = unsafe { message.body() };
            let Some(ns_string) = body.downcast_ref::<NSString>() else {
                return;
            };
            let raw = ns_string.to_string();
            let parts: Vec<&str> = raw.split('\0').collect();
            if parts.len() != 5 {
                return;
            }
            let Ok(x) = parts[1].parse::<f64>() else { return; };
            let Ok(y) = parts[2].parse::<f64>() else { return; };
            let event = NavigationEvent::ContextMenuRequested {
                page_url: parts[0].to_string(),
                x,
                y,
                link_url: (!parts[3].is_empty()).then(|| parts[3].to_string()),
                image_url: (!parts[4].is_empty()).then(|| parts[4].to_string()),
            };
            if let Ok(mut state) = self.ivars().lock() {
                state.push_navigation_event(event);
            }
        }
    }
);

impl ContextMenuMessageHandler {
    pub(super) fn new(mtm: MainThreadMarker, nav_state: Arc<Mutex<NavState>>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(nav_state);
        unsafe { msg_send![super(this), init] }
    }
}

pub(super) const MEDIA_CAPTURE_HANDLER_NAME: &str = "scryingMediaCapture";

pub(super) const MEDIA_CAPTURE_USER_SCRIPT: &str = r#"(function() {
    if (window.__scryingMediaCaptureInstalled) return;
    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) return;
    window.__scryingMediaCaptureInstalled = true;
    var audioCount = 0, videoCount = 0;
    function notify() {
        try {
            window.webkit.messageHandlers.scryingMediaCapture.postMessage(
                'audio:' + audioCount + ',video:' + videoCount
            );
        } catch (_) { }
    }
    var origGUM = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
    navigator.mediaDevices.getUserMedia = function(constraints) {
        return origGUM(constraints).then(function(stream) {
            stream.getTracks().forEach(function(track) {
                if (track.kind === 'audio') audioCount++;
                else if (track.kind === 'video') videoCount++;
                track.addEventListener('ended', function() {
                    if (track.kind === 'audio') audioCount = Math.max(0, audioCount - 1);
                    else if (track.kind === 'video') videoCount = Math.max(0, videoCount - 1);
                    notify();
                });
            });
            notify();
            return stream;
        });
    };
})();
"#;

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Arc<Mutex<NavState>>]
    pub(super) struct MediaCaptureMessageHandler;

    unsafe impl NSObjectProtocol for MediaCaptureMessageHandler {}

    unsafe impl WKScriptMessageHandler for MediaCaptureMessageHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(
            &self,
            _ucc: &WKUserContentController,
            message: &WKScriptMessage,
        ) {
            let body = unsafe { message.body() };
            let Some(ns_string) = body.downcast_ref::<NSString>() else {
                return;
            };
            let raw = ns_string.to_string();
            let mut audio: Option<u32> = None;
            let mut video: Option<u32> = None;
            for pair in raw.split(',') {
                let mut parts = pair.splitn(2, ':');
                let key = parts.next();
                let val = parts.next().and_then(|s| s.parse::<u32>().ok());
                match (key, val) {
                    (Some("audio"), Some(v)) => audio = Some(v),
                    (Some("video"), Some(v)) => video = Some(v),
                    _ => {}
                }
            }
            let (Some(audio), Some(video)) = (audio, video) else {
                return;
            };
            if let Ok(mut state) = self.ivars().lock() {
                state.push_navigation_event(NavigationEvent::MediaCaptureStateChanged {
                    audio_active_tracks: audio,
                    video_active_tracks: video,
                });
            }
        }
    }
);

impl MediaCaptureMessageHandler {
    pub(super) fn new(mtm: MainThreadMarker, nav_state: Arc<Mutex<NavState>>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(nav_state);
        unsafe { msg_send![super(this), init] }
    }
}

pub(super) const DROP_HANDLER_NAME: &str = "scryingDrop";

pub(super) const DROP_USER_SCRIPT: &str = r#"(function() {
    if (window.__scryingDropInstalled) return;
    window.__scryingDropInstalled = true;
    document.addEventListener('drop', function(e) {
        if (!e.dataTransfer) return;
        var types = Array.from(e.dataTransfer.types || []);
        var hasFiles = e.dataTransfer.files && e.dataTransfer.files.length > 0;
        var hasUriList = types.indexOf('text/uri-list') !== -1;
        var hasImage = types.some(function(t) { return t.indexOf('image/') === 0; });
        if (!hasFiles && !hasUriList && !hasImage) return;
        var primaryUrl = '';
        var uriList = e.dataTransfer.getData('text/uri-list') || '';
        if (uriList) {
            var lines = uriList.split(/\r?\n/);
            for (var i = 0; i < lines.length; i++) {
                var line = lines[i];
                if (line && line.charAt(0) !== '#') {
                    primaryUrl = line;
                    break;
                }
            }
        }
        if (!primaryUrl) {
            primaryUrl = e.dataTransfer.getData('text/plain') || '';
        }
        var payload = [
            String(e.clientX),
            String(e.clientY),
            String(e.dataTransfer.files ? e.dataTransfer.files.length : 0),
            primaryUrl,
        ].join('\u0000');
        try {
            window.webkit.messageHandlers.scryingDrop.postMessage(payload);
        } catch (_) { }
    }, true);
})();
"#;

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Arc<Mutex<NavState>>]
    pub(super) struct DropMessageHandler;

    unsafe impl NSObjectProtocol for DropMessageHandler {}

    unsafe impl WKScriptMessageHandler for DropMessageHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(
            &self,
            _ucc: &WKUserContentController,
            message: &WKScriptMessage,
        ) {
            let body = unsafe { message.body() };
            let Some(ns_string) = body.downcast_ref::<NSString>() else {
                return;
            };
            let raw = ns_string.to_string();
            let parts: Vec<&str> = raw.split('\0').collect();
            if parts.len() != 4 {
                return;
            }
            let Ok(x) = parts[0].parse::<f64>() else { return; };
            let Ok(y) = parts[1].parse::<f64>() else { return; };
            let Ok(file_count) = parts[2].parse::<u32>() else { return; };
            let event = NavigationEvent::DropDetected {
                x,
                y,
                file_count,
                primary_url: (!parts[3].is_empty()).then(|| parts[3].to_string()),
            };
            if let Ok(mut state) = self.ivars().lock() {
                state.push_navigation_event(event);
            }
        }
    }
);

impl DropMessageHandler {
    pub(super) fn new(mtm: MainThreadMarker, nav_state: Arc<Mutex<NavState>>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(nav_state);
        unsafe { msg_send![super(this), init] }
    }
}
