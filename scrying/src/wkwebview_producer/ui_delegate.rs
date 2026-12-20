use std::sync::{Arc, Mutex};

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol};
use objc2_web_kit::{
    WKFrameInfo, WKMediaCaptureType, WKNavigationAction, WKPermissionDecision, WKSecurityOrigin,
    WKUIDelegate, WKWebView, WKWebViewConfiguration, WKWindowFeatures,
};

use crate::{NavigationEvent, PermissionDecision, PermissionKind, PermissionRequest};

use super::nav_delegate::NavState;

pub type PermissionHandlerFn =
    Box<dyn Fn(PermissionRequest) -> PermissionDecision + Send + Sync + 'static>;

pub(super) struct UiDelegateIvars {
    pub(super) state: Arc<Mutex<NavState>>,
    pub(super) permission_handler: Arc<Mutex<Option<PermissionHandlerFn>>>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = UiDelegateIvars]
    pub(super) struct UiDelegate;

    unsafe impl NSObjectProtocol for UiDelegate {}

    unsafe impl WKUIDelegate for UiDelegate {
        #[unsafe(method(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_webview(
            &self,
            _webview: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            navigation_action: &WKNavigationAction,
            _window_features: &WKWindowFeatures,
        ) -> *mut WKWebView {
            let url = unsafe {
                navigation_action
                    .request()
                    .URL()
                    .and_then(|u| u.absoluteString())
            }
            .map(|s| s.to_string())
            .unwrap_or_default();
            if let Ok(mut state) = self.ivars().state.lock() {
                state.push_navigation_event(NavigationEvent::NewWindowRequested { url });
            }
            std::ptr::null_mut()
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn request_media_permission(
            &self,
            _web_view: &WKWebView,
            origin: &WKSecurityOrigin,
            frame: &WKFrameInfo,
            r#type: WKMediaCaptureType,
            decision_handler: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            let kind = match r#type {
                WKMediaCaptureType::Camera => PermissionKind::Camera,
                WKMediaCaptureType::Microphone => PermissionKind::Microphone,
                WKMediaCaptureType::CameraAndMicrophone => PermissionKind::CameraAndMicrophone,
                _ => PermissionKind::CameraAndMicrophone,
            };
            let decision = self.consult_permission_handler(origin, frame, kind);
            decision_handler.call((decision,));
        }

        #[unsafe(method(webView:requestDeviceOrientationAndMotionPermissionForOrigin:initiatedByFrame:decisionHandler:))]
        fn request_orientation_permission(
            &self,
            _web_view: &WKWebView,
            origin: &WKSecurityOrigin,
            frame: &WKFrameInfo,
            decision_handler: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            let decision =
                self.consult_permission_handler(origin, frame, PermissionKind::DeviceOrientation);
            decision_handler.call((decision,));
        }
    }
);

impl UiDelegate {
    pub(super) fn new(
        mtm: MainThreadMarker,
        nav_state: Arc<Mutex<NavState>>,
        permission_handler: Arc<Mutex<Option<PermissionHandlerFn>>>,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(UiDelegateIvars {
            state: nav_state,
            permission_handler,
        });
        unsafe { msg_send![super(this), init] }
    }

    fn consult_permission_handler(
        &self,
        origin: &WKSecurityOrigin,
        frame: &WKFrameInfo,
        kind: PermissionKind,
    ) -> WKPermissionDecision {
        let request_origin = security_origin_to_string(origin);
        let frame_url = unsafe { frame.request().URL() }
            .and_then(|u| u.absoluteString())
            .map(|s| s.to_string())
            .unwrap_or_default();
        let host_decision = self
            .ivars()
            .permission_handler
            .lock()
            .ok()
            .and_then(|guard| {
                guard.as_ref().map(|f| {
                    f(PermissionRequest {
                        origin: request_origin,
                        frame_url,
                        kind,
                    })
                })
            });
        match host_decision {
            Some(PermissionDecision::Grant) => WKPermissionDecision::Grant,
            Some(PermissionDecision::Deny) => WKPermissionDecision::Deny,
            None | Some(PermissionDecision::Prompt) => WKPermissionDecision::Prompt,
        }
    }
}

fn security_origin_to_string(origin: &WKSecurityOrigin) -> String {
    let scheme = unsafe { origin.protocol() }.to_string();
    let host = unsafe { origin.host() }.to_string();
    let port = unsafe { origin.port() };
    if scheme.is_empty() && host.is_empty() {
        String::new()
    } else if port == 0 {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    }
}
