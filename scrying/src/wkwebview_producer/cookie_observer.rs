use std::sync::{Arc, Mutex};

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol};
use objc2_web_kit::{WKHTTPCookieStore, WKHTTPCookieStoreObserver};

pub type CookieChangeHandlerFn = Box<dyn Fn() + Send + Sync + 'static>;

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Arc<Mutex<Option<CookieChangeHandlerFn>>>]
    pub(super) struct CookieStoreObserver;

    unsafe impl NSObjectProtocol for CookieStoreObserver {}

    unsafe impl WKHTTPCookieStoreObserver for CookieStoreObserver {
        #[unsafe(method(cookiesDidChangeInCookieStore:))]
        fn cookies_did_change(&self, _cookie_store: &WKHTTPCookieStore) {
            let slot = self.ivars();
            if let Ok(guard) = slot.lock()
                && let Some(handler) = guard.as_ref()
            {
                handler();
            }
        }
    }
);

impl CookieStoreObserver {
    pub(super) fn new(
        mtm: MainThreadMarker,
        slot: Arc<Mutex<Option<CookieChangeHandlerFn>>>,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(slot);
        unsafe { msg_send![super(this), init] }
    }
}
