use std::collections::VecDeque;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use dpi::PhysicalSize;
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::NSView;
use objc2_foundation::NSKeyValueObservingOptions;
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSNotificationCenter, NSObjectNSKeyValueObserverRegistration,
    NSObjectProtocol, NSSize, NSString, ns_string,
};
use objc2_web_kit::{
    WKUserScript, WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use crate::native_frame;
use crate::{
    CursorShape, SystemWebviewBackend, WebSurfaceCapabilities, WebSurfaceError, WebSurfaceMode,
};

use super::capture::{CaptureState, PendingCaptureSlot};
use super::config::WkWebViewProducerConfig;
use super::download_handler::{
    DownloadHandler, DownloadHandlerFn, DownloadIdAllocator, DownloadRegistry,
};
use super::helpers::{backing_scale_for, ns_rect_from_pixels, profile_uuid_for_path};
use super::nav_delegate::{AuthHandlerFn, NavDelegate, NavState, WebSurfaceEventQueue};

pub type CursorHandlerFn = Box<dyn Fn(crate::CursorShape) + Send + Sync + 'static>;
use super::scheme_handler::{SchemeHandler, UrlSchemeHandlerFn};
use super::script_message::{
    CONTEXT_MENU_HANDLER_NAME, CONTEXT_MENU_USER_SCRIPT, ContextMenuMessageHandler,
    DROP_HANDLER_NAME, DROP_USER_SCRIPT, DropMessageHandler, HOST_BRIDGE_HANDLER_NAME,
    HOST_BRIDGE_USER_SCRIPT, MEDIA_CAPTURE_HANDLER_NAME, MEDIA_CAPTURE_USER_SCRIPT,
    MediaCaptureMessageHandler, ScriptMessageHandler,
};
use super::title_observer::TitleObserver;
use super::ui_delegate::{PermissionHandlerFn, UiDelegate};

pub struct WkWebViewProducer {
    pub(super) capabilities: WebSurfaceCapabilities,
    pub(super) webview: Retained<WKWebView>,
    pub(super) parent_view: Retained<NSView>,
    pub(super) nav_state: Arc<Mutex<NavState>>,
    _nav_delegate: Retained<NavDelegate>,
    _ui_delegate: Retained<UiDelegate>,
    _script_message_handler: Retained<ScriptMessageHandler>,
    title_observer: Retained<TitleObserver>,
    pub(super) web_messages: Arc<Mutex<VecDeque<String>>>,
    pub(super) web_surface_event_queue: WebSurfaceEventQueue,
    pub(super) last_cursor_shape: Option<CursorShape>,
    pub(super) cursor_shapes: VecDeque<CursorShape>,
    pub(super) config: WkWebViewProducerConfig,
    pub(super) mtm: MainThreadMarker,
    pub(super) capture: Option<CaptureState>,
    pub(super) snapshot_generation: u64,
    pub(super) pending_snapshot: Arc<Mutex<Option<PendingSnapshot>>>,
    pub(super) pending_capture: Arc<Mutex<PendingCaptureSlot>>,
    _scheme_handlers: Vec<Retained<SchemeHandler>>,
    pub(super) download_handler_strong: Retained<DownloadHandler>,
    pub(super) pending_find: Arc<Mutex<Option<bool>>>,
    pub(super) pending_pdf: PendingPdfSlot,
    pub(super) auth_handler: Arc<Mutex<Option<AuthHandlerFn>>>,
    pub(super) pending_cookies: Arc<Mutex<Option<Vec<crate::Cookie>>>>,
    pub(super) permission_handler: Arc<Mutex<Option<PermissionHandlerFn>>>,
    pub(super) dpi_pending: Arc<AtomicBool>,
    pub(super) dpi_observer: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    pub(super) download_registry: Arc<Mutex<DownloadRegistry>>,
    pub(super) download_id_allocator: Arc<DownloadIdAllocator>,
    pub(super) download_host_handler: Arc<Mutex<Option<DownloadHandlerFn>>>,
    pub(super) cursor_handler: Arc<Mutex<Option<CursorHandlerFn>>>,
    pub(super) cookie_change_handler:
        Arc<Mutex<Option<super::cookie_observer::CookieChangeHandlerFn>>>,
    pub(super) cookie_observer: Retained<super::cookie_observer::CookieStoreObserver>,
}

pub(super) type PendingPdfSlot = Arc<Mutex<Option<Result<Vec<u8>, String>>>>;

pub(super) enum PendingSnapshot {
    Tiff(Vec<u8>),
    Failed(String),
}

impl WkWebViewProducer {
    pub unsafe fn new(
        parent_view: *mut std::ffi::c_void,
        config: WkWebViewProducerConfig,
    ) -> Result<Self, WebSurfaceError> {
        unsafe { Self::new_with_url_schemes(parent_view, config, Vec::new()) }
    }

    pub unsafe fn new_with_url_schemes(
        parent_view: *mut std::ffi::c_void,
        config: WkWebViewProducerConfig,
        schemes: Vec<(String, UrlSchemeHandlerFn)>,
    ) -> Result<Self, WebSurfaceError> {
        let mtm = MainThreadMarker::new().ok_or(WebSurfaceError::Platform(
            "WkWebViewProducer::new must be called on the main thread".into(),
        ))?;

        let parent_view: Retained<NSView> = {
            let ptr = NonNull::new(parent_view as *mut NSView).ok_or(WebSurfaceError::Platform(
                "parent_view pointer was null".into(),
            ))?;
            unsafe { Retained::retain(ptr.as_ptr()) }.ok_or(WebSurfaceError::Platform(
                "failed to retain parent NSView".into(),
            ))?
        };

        let backing_scale = backing_scale_for(&parent_view);
        let frame = ns_rect_from_pixels(config.offset, config.size, backing_scale);

        let webview_config = unsafe { WKWebViewConfiguration::new(mtm) };

        if config.non_persistent {
            let data_store = unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) };
            unsafe {
                webview_config.setWebsiteDataStore(&data_store);
            }
        } else if !config.data_dir.as_os_str().is_empty() {
            let identifier = profile_uuid_for_path(&config.data_dir, mtm);
            let data_store =
                unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&identifier, mtm) };
            unsafe {
                webview_config.setWebsiteDataStore(&data_store);
            }
        }

        let mut scheme_handler_retained: Vec<Retained<SchemeHandler>> =
            Vec::with_capacity(schemes.len());
        for (scheme, handler) in schemes {
            let scheme_ns = NSString::from_str(&scheme);
            let delegate = SchemeHandler::new(mtm, handler);
            unsafe {
                webview_config.setURLSchemeHandler_forURLScheme(
                    Some(ProtocolObject::from_ref(&*delegate)),
                    &scheme_ns,
                );
            }
            scheme_handler_retained.push(delegate);
        }

        let web_surface_event_queue: WebSurfaceEventQueue = Arc::new(Mutex::new(VecDeque::new()));
        let nav_state = Arc::new(Mutex::new(NavState {
            web_surface_events: Arc::clone(&web_surface_event_queue),
            ..NavState::default()
        }));
        let web_messages: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
        let script_message_handler = ScriptMessageHandler::new(
            mtm,
            Arc::clone(&web_messages),
            Arc::clone(&web_surface_event_queue),
        );
        let context_menu_handler = ContextMenuMessageHandler::new(mtm, Arc::clone(&nav_state));
        let media_capture_handler = MediaCaptureMessageHandler::new(mtm, Arc::clone(&nav_state));
        let drop_handler = DropMessageHandler::new(mtm, Arc::clone(&nav_state));
        let bridge_handler_name = NSString::from_str(HOST_BRIDGE_HANDLER_NAME);
        let bridge_user_script_source = NSString::from_str(HOST_BRIDGE_USER_SCRIPT);
        let context_menu_handler_name = NSString::from_str(CONTEXT_MENU_HANDLER_NAME);
        let context_menu_user_script_source = NSString::from_str(CONTEXT_MENU_USER_SCRIPT);
        let media_capture_handler_name = NSString::from_str(MEDIA_CAPTURE_HANDLER_NAME);
        let media_capture_user_script_source = NSString::from_str(MEDIA_CAPTURE_USER_SCRIPT);
        let drop_handler_name = NSString::from_str(DROP_HANDLER_NAME);
        let drop_user_script_source = NSString::from_str(DROP_USER_SCRIPT);
        let user_content_controller = unsafe { webview_config.userContentController() };
        unsafe {
            user_content_controller.addScriptMessageHandler_name(
                ProtocolObject::from_ref(&*script_message_handler),
                &bridge_handler_name,
            );
            user_content_controller.addScriptMessageHandler_name(
                ProtocolObject::from_ref(&*context_menu_handler),
                &context_menu_handler_name,
            );
            user_content_controller.addScriptMessageHandler_name(
                ProtocolObject::from_ref(&*media_capture_handler),
                &media_capture_handler_name,
            );
            user_content_controller.addScriptMessageHandler_name(
                ProtocolObject::from_ref(&*drop_handler),
                &drop_handler_name,
            );
            let bridge_script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &bridge_user_script_source,
                WKUserScriptInjectionTime::AtDocumentStart,
                false,
            );
            user_content_controller.addUserScript(&bridge_script);
            let context_menu_script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &context_menu_user_script_source,
                WKUserScriptInjectionTime::AtDocumentStart,
                false,
            );
            user_content_controller.addUserScript(&context_menu_script);
            let media_capture_script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &media_capture_user_script_source,
                WKUserScriptInjectionTime::AtDocumentStart,
                false,
            );
            user_content_controller.addUserScript(&media_capture_script);
            let drop_script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &drop_user_script_source,
                WKUserScriptInjectionTime::AtDocumentStart,
                false,
            );
            user_content_controller.addUserScript(&drop_script);
            if let Some(value) = config.spellcheck_override {
                let value_literal = if value { "true" } else { "false" };
                let source = format!(
                    r#"(function() {{
    if (window.__scryingSpellcheckInstalled) return;
    window.__scryingSpellcheckInstalled = true;
    var v = '{value_literal}';
    function apply(el) {{
        if (el && el.setAttribute) {{
            try {{ el.setAttribute('spellcheck', v); }} catch (_) {{}}
        }}
    }}
    function applyAll(root) {{
        if (!root || !root.querySelectorAll) return;
        root.querySelectorAll('input, textarea, [contenteditable]').forEach(apply);
    }}
    applyAll(document);
    var observer = new MutationObserver(function(muts) {{
        muts.forEach(function(m) {{
            m.addedNodes.forEach(function(n) {{
                if (n.nodeType === 1) {{
                    apply(n);
                    applyAll(n);
                }}
            }});
        }});
    }});
    observer.observe(document.documentElement || document.body, {{
        childList: true, subtree: true,
    }});
}})();"#
                );
                let source_ns = NSString::from_str(&source);
                let spellcheck_script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                    WKUserScript::alloc(mtm),
                    &source_ns,
                    WKUserScriptInjectionTime::AtDocumentStart,
                    false,
                );
                user_content_controller.addUserScript(&spellcheck_script);
            }
        }

        let webview: Retained<WKWebView> = unsafe {
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &webview_config)
        };
        let download_registry: Arc<Mutex<DownloadRegistry>> =
            Arc::new(Mutex::new(DownloadRegistry::default()));
        let download_id_allocator = Arc::new(DownloadIdAllocator::new());
        let download_host_handler: Arc<Mutex<Option<DownloadHandlerFn>>> =
            Arc::new(Mutex::new(None));
        let cursor_handler: Arc<Mutex<Option<CursorHandlerFn>>> = Arc::new(Mutex::new(None));
        let auth_handler: Arc<Mutex<Option<AuthHandlerFn>>> = Arc::new(Mutex::new(None));
        let download_handler = DownloadHandler::new(
            mtm,
            Arc::clone(&nav_state),
            config.download_dir.clone(),
            Arc::clone(&download_registry),
            Arc::clone(&download_id_allocator),
            Arc::clone(&download_host_handler),
            Arc::clone(&auth_handler),
        );
        let nav_delegate = NavDelegate::new(
            mtm,
            Arc::clone(&nav_state),
            download_handler.clone(),
            Arc::clone(&auth_handler),
        );
        let title_observer = TitleObserver::new(mtm, Arc::clone(&nav_state), webview.clone());
        let permission_handler: Arc<Mutex<Option<PermissionHandlerFn>>> =
            Arc::new(Mutex::new(None));
        let ui_delegate =
            UiDelegate::new(mtm, Arc::clone(&nav_state), Arc::clone(&permission_handler));
        unsafe {
            webview.setNavigationDelegate(Some(ProtocolObject::from_ref(&*nav_delegate)));
            webview.setUIDelegate(Some(ProtocolObject::from_ref(&*ui_delegate)));
            webview.addObserver_forKeyPath_options_context(
                &title_observer,
                ns_string!("title"),
                NSKeyValueObservingOptions::New,
                std::ptr::null_mut(),
            );
            parent_view.addSubview(&webview);
        }

        let cookie_change_handler: Arc<
            Mutex<Option<super::cookie_observer::CookieChangeHandlerFn>>,
        > = Arc::new(Mutex::new(None));
        let cookie_observer = super::cookie_observer::CookieStoreObserver::new(
            mtm,
            Arc::clone(&cookie_change_handler),
        );
        unsafe {
            let store = webview.configuration().websiteDataStore().httpCookieStore();
            store.addObserver(ProtocolObject::from_ref(&*cookie_observer));
        }

        let dpi_pending = Arc::new(AtomicBool::new(false));
        let dpi_observer = if let Some(host_window) = parent_view.window() {
            let flag = Arc::clone(&dpi_pending);
            let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
                flag.store(true, Ordering::Release);
            });
            let center = NSNotificationCenter::defaultCenter();
            let token = unsafe {
                let host_window_obj: &AnyObject = (*host_window).as_ref();
                center.addObserverForName_object_queue_usingBlock(
                    Some(objc2_app_kit::NSWindowDidChangeBackingPropertiesNotification),
                    Some(host_window_obj),
                    None,
                    &block,
                )
            };
            Some(token)
        } else {
            None
        };

        Ok(Self {
            capabilities: WebSurfaceCapabilities {
                backend: SystemWebviewBackend::WkWebView,
                preferred_mode: WebSurfaceMode::NativeChildOverlay,
                imported_texture: native_frame::CapabilityStatus::Partial(
                    "requires an explicit successful start_capture or start_capture_async call and Screen Recording permission",
                ),
                native_child_overlay: native_frame::CapabilityStatus::Supported,
                cpu_snapshot: native_frame::CapabilityStatus::Supported,
                supported_frames: vec![native_frame::NativeFrameKind::MetalTextureRef],
                reason: "WKWebViewProducer starts as a NativeChildOverlay. A Metal-backed host may explicitly start ScreenCaptureKit capture; only a successful start changes this producer to ImportedTexture.",
                features: crate::wkwebview_features_for_producer(),
            },
            webview,
            parent_view,
            nav_state,
            _nav_delegate: nav_delegate,
            _ui_delegate: ui_delegate,
            _script_message_handler: script_message_handler,
            title_observer,
            web_messages,
            web_surface_event_queue,
            last_cursor_shape: None,
            cursor_shapes: VecDeque::new(),
            config,
            mtm,
            capture: None,
            snapshot_generation: 0,
            pending_snapshot: Arc::new(Mutex::new(None)),
            pending_capture: Arc::new(Mutex::new(PendingCaptureSlot::Idle)),
            _scheme_handlers: scheme_handler_retained,
            download_handler_strong: download_handler,
            pending_find: Arc::new(Mutex::new(None)),
            pending_pdf: Arc::new(Mutex::new(None)),
            auth_handler,
            pending_cookies: Arc::new(Mutex::new(None)),
            permission_handler,
            dpi_pending,
            dpi_observer,
            download_registry,
            download_id_allocator,
            download_host_handler,
            cursor_handler,
            cookie_change_handler,
            cookie_observer,
        })
    }

    pub(super) fn current_backing_scale(&self) -> objc2_core_foundation::CGFloat {
        backing_scale_for(&self.parent_view)
    }

    pub(super) fn flush_pending_dpi_change(&mut self) {
        if !self.dpi_pending.swap(false, Ordering::AcqRel) {
            return;
        }
        let size = self.config.size;
        if let Err(error) = self.resize_internal(size) {
            eprintln!("scrying: flush_pending_dpi_change: resize failed: {error}");
        }
    }

    pub(super) fn resize_internal(
        &mut self,
        size: PhysicalSize<u32>,
    ) -> Result<(), WebSurfaceError> {
        let scale = self.current_backing_scale();
        let ns_size = NSSize::new(
            f64::from(size.width) / scale,
            f64::from(size.height) / scale,
        );
        self.webview.setFrameSize(ns_size);
        self.config.size = size;
        self.update_capture_for_layout_change();
        Ok(())
    }

    pub(super) fn update_capture_for_layout_change(&self) {
        use super::capture::{
            complete_configuration_update, host_window_pixel_size, make_stream_configuration,
        };
        let Some(capture) = self.capture.as_ref() else {
            return;
        };
        let Some(window) = self.webview.window() else {
            return;
        };
        let new_cfg =
            make_stream_configuration(host_window_pixel_size(&window), self.config.color_pipeline);
        let new_revision = capture
            .config_revision
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        if let Ok(mut failure) = capture.configuration_error.lock() {
            *failure = None;
        }
        let requested = Arc::clone(&capture.config_revision);
        let applied = Arc::clone(&capture.applied_config_revision);
        let failure = Arc::clone(&capture.configuration_error);
        let completion = block2::RcBlock::new(move |err: *mut objc2_foundation::NSError| {
            let error =
                (!err.is_null()).then(|| unsafe { (*err).localizedDescription().to_string() });
            complete_configuration_update(&requested, &applied, &failure, new_revision, error);
        });
        unsafe {
            capture
                .stream
                .updateConfiguration_completionHandler(&new_cfg, Some(&completion));
        }
    }

    pub(super) fn observe_cursor_change(&mut self) {
        let _mtm = self.mtm;
        let shape = super::helpers::current_cursor_shape();
        if self.last_cursor_shape.as_ref() != Some(&shape) {
            self.cursor_shapes.push_back(shape.clone());
            self.last_cursor_shape = Some(shape.clone());
            if let Ok(guard) = self.cursor_handler.lock()
                && let Some(handler) = guard.as_ref()
            {
                handler(shape);
            }
        }
    }

    pub(super) fn reset_nav_result(&self) -> Result<(), WebSurfaceError> {
        let mut state = self
            .nav_state
            .lock()
            .map_err(|_| WebSurfaceError::Platform("nav_state lock poisoned".into()))?;
        state.result = None;
        Ok(())
    }

    pub(super) fn wait_for_nav_completion(
        &self,
        timeout: std::time::Duration,
        op_name: &'static str,
    ) -> Result<(), WebSurfaceError> {
        super::helpers::pump_until(timeout, || {
            let state = self.nav_state.lock().ok()?;
            state.result.clone()
        })
        .map_err(|_| WebSurfaceError::Platform(format!("{op_name} timed out after {timeout:?}")))?
        .map_err(WebSurfaceError::Platform)
    }

    pub(super) fn webview(&self) -> &WKWebView {
        &self.webview
    }
}

impl Drop for WkWebViewProducer {
    fn drop(&mut self) {
        self.stop_capture();

        unsafe {
            self.webview.setNavigationDelegate(None);
            self.webview.setUIDelegate(None);
            self.webview.removeObserver_forKeyPath_context(
                &self.title_observer,
                ns_string!("title"),
                std::ptr::null_mut(),
            );
            let config = self.webview.configuration();
            let ucc = config.userContentController();
            let bridge_name = NSString::from_str(HOST_BRIDGE_HANDLER_NAME);
            ucc.removeScriptMessageHandlerForName(&bridge_name);
            let store = config.websiteDataStore().httpCookieStore();
            store.removeObserver(ProtocolObject::from_ref(&*self.cookie_observer));
            self.webview.removeFromSuperview();
        }

        if let Some(token) = self.dpi_observer.take() {
            let center = NSNotificationCenter::defaultCenter();
            let observer_obj: &AnyObject = (*token).as_ref();
            unsafe {
                center.removeObserver(observer_obj);
            }
        }
        let _ = self.mtm;
    }
}
