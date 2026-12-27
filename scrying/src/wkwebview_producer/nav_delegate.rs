use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    MainThreadMarker, NSError, NSObject, NSObjectProtocol, NSString, NSURLAuthenticationChallenge,
    NSURLCredential, NSURLCredentialPersistence, NSURLProtectionSpace,
    NSURLSessionAuthChallengeDisposition,
};
use objc2_web_kit::{
    WKDownload, WKNavigation, WKNavigationAction, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKWebView,
};

use crate::{AuthChallenge, AuthDisposition, NavigationEvent, WebSurfaceEvent};

use super::download_handler::DownloadHandler;

#[derive(Default)]
pub(super) struct NavState {
    pub(super) result: Option<Result<(), String>>,
    pub(super) events: VecDeque<NavigationEvent>,
    pub(super) web_surface_events: WebSurfaceEventQueue,
}

pub(super) type WebSurfaceEventQueue = Arc<Mutex<VecDeque<WebSurfaceEvent>>>;

impl NavState {
    pub(super) fn push_navigation_event(&mut self, event: NavigationEvent) {
        self.events.push_back(event.clone());
        self.web_surface_events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push_back(WebSurfaceEvent::Navigation(event));
    }
}

pub type AuthHandlerFn = Box<dyn Fn(AuthChallenge) -> AuthDisposition + Send + Sync + 'static>;

pub(super) struct NavDelegateIvars {
    pub(super) state: Arc<Mutex<NavState>>,
    pub(super) download_handler: Retained<DownloadHandler>,
    pub(super) auth_handler: Arc<Mutex<Option<AuthHandlerFn>>>,
}

pub(super) fn webview_url_string(web_view: &WKWebView) -> String {
    unsafe { web_view.URL() }
        .and_then(|url| url.absoluteString())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = NavDelegateIvars]
    pub(super) struct NavDelegate;

    unsafe impl NSObjectProtocol for NavDelegate {}

    unsafe impl WKNavigationDelegate for NavDelegate {
        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn did_start(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            let url = webview_url_string(web_view);
            if let Ok(mut state) = self.ivars().state.lock() {
                state.push_navigation_event(NavigationEvent::Starting { url });
            }
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            let url = webview_url_string(web_view);
            if let Ok(mut state) = self.ivars().state.lock() {
                state.push_navigation_event(NavigationEvent::AddressChanged { url });
            }
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            let url = webview_url_string(web_view);
            if let Ok(mut state) = self.ivars().state.lock() {
                state.push_navigation_event(NavigationEvent::Completed { url, success: true });
                state.result = Some(Ok(()));
            }
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(
            &self,
            web_view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            let url = webview_url_string(web_view);
            let message = error.localizedDescription().to_string();
            if let Ok(mut state) = self.ivars().state.lock() {
                state.push_navigation_event(NavigationEvent::Completed {
                    url,
                    success: false,
                });
                state.result = Some(Err(message));
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            web_view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            let url = webview_url_string(web_view);
            let message = error.localizedDescription().to_string();
            if let Ok(mut state) = self.ivars().state.lock() {
                state.push_navigation_event(NavigationEvent::Completed {
                    url,
                    success: false,
                });
                state.result = Some(Err(message));
            }
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn process_terminated(&self, _web_view: &WKWebView) {
            if let Ok(mut state) = self.ivars().state.lock() {
                state.push_navigation_event(NavigationEvent::ContentProcessTerminated);
            }
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_policy_for_response(
            &self,
            _web_view: &WKWebView,
            navigation_response: &WKNavigationResponse,
            decision_handler: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let can_show = unsafe { navigation_response.canShowMIMEType() };
            let policy = if can_show {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Download
            };
            decision_handler.call((policy,));
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn nav_response_did_become_download(
            &self,
            _web_view: &WKWebView,
            _response: &WKNavigationResponse,
            download: &WKDownload,
        ) {
            unsafe {
                download.setDelegate(Some(ProtocolObject::from_ref(
                    &*self.ivars().download_handler,
                )));
            }
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn nav_action_did_become_download(
            &self,
            _web_view: &WKWebView,
            _action: &WKNavigationAction,
            download: &WKDownload,
        ) {
            unsafe {
                download.setDelegate(Some(ProtocolObject::from_ref(
                    &*self.ivars().download_handler,
                )));
            }
        }

        #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
        fn did_receive_auth_challenge(
            &self,
            web_view: &WKWebView,
            challenge: &NSURLAuthenticationChallenge,
            completion_handler: &block2::DynBlock<
                dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential),
            >,
        ) {
            let url = webview_url_string(web_view);
            let (host, auth_method, realm) = match read_protection_space(challenge) {
                Some(ps) => {
                    let host = ps.host().to_string();
                    let auth_method = ps.authenticationMethod().to_string();
                    let realm = ps.realm().map(|r| r.to_string()).unwrap_or_default();
                    (host, auth_method, realm)
                },
                None => (String::new(), String::new(), String::new()),
            };
            if let Ok(mut state) = self.ivars().state.lock() {
                state.push_navigation_event(NavigationEvent::AuthChallenged {
                    url: url.clone(),
                    host: host.clone(),
                    auth_method: auth_method.clone(),
                    source: crate::AuthSource::Page,
                });
            }

            let disposition = if let Ok(guard) = self.ivars().auth_handler.lock() {
                guard.as_ref().map(|f| {
                    f(AuthChallenge {
                        url,
                        host,
                        auth_method,
                        realm,
                        source: crate::AuthSource::Page,
                    })
                })
            } else {
                None
            };

            match disposition {
                None | Some(AuthDisposition::PerformDefault) => {
                    completion_handler.call((
                        NSURLSessionAuthChallengeDisposition::PerformDefaultHandling,
                        std::ptr::null_mut(),
                    ));
                },
                Some(AuthDisposition::Cancel) => {
                    completion_handler.call((
                        NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge,
                        std::ptr::null_mut(),
                    ));
                },
                Some(AuthDisposition::RejectProtectionSpace) => {
                    completion_handler.call((
                        NSURLSessionAuthChallengeDisposition::RejectProtectionSpace,
                        std::ptr::null_mut(),
                    ));
                },
                Some(AuthDisposition::UseCredential { username, password }) => {
                    let user_ns = NSString::from_str(&username);
                    let pass_ns = NSString::from_str(&password);
                    let credential = NSURLCredential::initWithUser_password_persistence(
                        NSURLCredential::alloc(),
                        &user_ns,
                        &pass_ns,
                        NSURLCredentialPersistence::ForSession,
                    );
                    completion_handler.call((
                        NSURLSessionAuthChallengeDisposition::UseCredential,
                        Retained::as_ptr(&credential) as *mut _,
                    ));
                },
            }
        }
    }
);

impl NavDelegate {
    pub(super) fn new(
        mtm: MainThreadMarker,
        state: Arc<Mutex<NavState>>,
        download_handler: Retained<DownloadHandler>,
        auth_handler: Arc<Mutex<Option<AuthHandlerFn>>>,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(NavDelegateIvars {
            state,
            download_handler,
            auth_handler,
        });
        unsafe { msg_send![super(this), init] }
    }
}

pub(super) fn read_protection_space(
    challenge: &NSURLAuthenticationChallenge,
) -> Option<Retained<NSURLProtectionSpace>> {
    use objc2::ffi;
    use objc2::runtime::{AnyObject, Sel};
    use std::ptr::NonNull;

    let sel = objc2::sel!(protectionSpace);

    let responds: bool = unsafe { msg_send![challenge, respondsToSelector: sel] };
    if !responds {
        return None;
    }

    type Imp = unsafe extern "C" fn(*const AnyObject, Sel) -> *mut NSURLProtectionSpace;
    let imp: Imp = unsafe { std::mem::transmute(ffi::objc_msgSend as *const ()) };
    let receiver = challenge as *const NSURLAuthenticationChallenge as *const AnyObject;
    let raw = unsafe { imp(receiver, sel) };

    let non_null = NonNull::new(raw)?;
    unsafe { Retained::retain(non_null.as_ptr()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_callback_keeps_legacy_and_ordered_copies() {
        let mut state = NavState::default();
        state.push_navigation_event(NavigationEvent::Starting {
            url: "https://example.test".into(),
        });

        assert!(matches!(
            state.events.pop_front(),
            Some(NavigationEvent::Starting { url }) if url == "https://example.test"
        ));
        assert!(matches!(
            state.web_surface_events.lock().unwrap().pop_front(),
            Some(WebSurfaceEvent::Navigation(NavigationEvent::Starting { url }))
                if url == "https://example.test"
        ));
    }
}
