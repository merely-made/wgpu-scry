use std::sync::{Arc, Mutex};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    MainThreadMarker, NSDictionary, NSKeyValueChangeKey, NSObject, NSObjectProtocol, NSString,
};
use objc2_web_kit::WKWebView;

use crate::NavigationEvent;

use super::nav_delegate::NavState;

pub(super) struct TitleObserverIvars {
    pub(super) nav_state: Arc<Mutex<NavState>>,
    pub(super) webview: Retained<WKWebView>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = TitleObserverIvars]
    pub(super) struct TitleObserver;

    unsafe impl NSObjectProtocol for TitleObserver {}

    impl TitleObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>,
            _context: *mut std::ffi::c_void,
        ) {
            if key_path.map(|k| k.to_string()).as_deref() != Some("title") {
                return;
            }
            let ivars = self.ivars();
            let title = unsafe { ivars.webview.title() }
                .map(|s| s.to_string())
                .unwrap_or_default();
            if let Ok(mut state) = ivars.nav_state.lock() {
                state.push_navigation_event(NavigationEvent::TitleChanged { title });
            }
        }
    }
);

impl TitleObserver {
    pub(super) fn new(
        mtm: MainThreadMarker,
        nav_state: Arc<Mutex<NavState>>,
        webview: Retained<WKWebView>,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TitleObserverIvars { nav_state, webview });
        unsafe { msg_send![super(this), init] }
    }
}
