use std::ptr::NonNull;
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{
    MainThreadMarker, NSArray, NSData, NSError, NSHTTPCookie, NSKeyedArchiver, NSKeyedUnarchiver,
    NSString, NSURL, NSURLRequest,
};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKDownload, WKFindConfiguration, WKFindResult,
    WKHTTPCookieStore, WKPDFConfiguration,
};

use crate::{
    AuthChallenge, AuthDisposition, ColorPipeline, Cookie, DownloadDecision,
    DownloadDestinationRequest, PermissionDecision, PermissionRequest, WebSurfaceError,
};

use super::cookies::{cookie_from_ns, ns_cookie_from};
use super::producer::WkWebViewProducer;

#[derive(Clone, Copy, Debug, Default)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub backwards: bool,
    pub wraps: bool,
}

impl WkWebViewProducer {
    pub fn load_url(&self, url: &str) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "load_url must be called on the main thread".into(),
            ));
        }
        let url_ns = NSString::from_str(url);
        let ns_url = NSURL::URLWithString(&url_ns)
            .ok_or_else(|| WebSurfaceError::Platform(format!("could not parse URL: {url}")))?;
        let request = NSURLRequest::requestWithURL(&ns_url);
        unsafe { self.webview().loadRequest(&request) };
        Ok(())
    }

    pub fn load_html(&self, html: &str) -> Result<(), WebSurfaceError> {
        self.load_html_inner(html, None)
    }

    pub fn load_html_with_base_url(
        &self,
        html: &str,
        base_url: &str,
    ) -> Result<(), WebSurfaceError> {
        let url_ns = NSString::from_str(base_url);
        let parsed = NSURL::URLWithString(&url_ns).ok_or_else(|| {
            WebSurfaceError::Platform(format!("could not parse base URL: {base_url}"))
        })?;
        self.load_html_inner(html, Some(&parsed))
    }

    fn load_html_inner(&self, html: &str, base_url: Option<&NSURL>) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "load_html must be called on the main thread".into(),
            ));
        }
        let html_ns = NSString::from_str(html);
        unsafe { self.webview().loadHTMLString_baseURL(&html_ns, base_url) };
        Ok(())
    }

    pub fn find_in_page(
        &mut self,
        query: &str,
        options: FindOptions,
    ) -> Result<(), WebSurfaceError> {
        let mtm = MainThreadMarker::new().ok_or_else(|| {
            WebSurfaceError::Platform("find_in_page must be called on the main thread".into())
        })?;
        let query_ns = NSString::from_str(query);
        let config = unsafe {
            let cfg = WKFindConfiguration::new(mtm);
            cfg.setBackwards(options.backwards);
            cfg.setCaseSensitive(options.case_sensitive);
            cfg.setWraps(options.wraps);
            cfg
        };
        let slot = Arc::clone(&self.pending_find);
        let block = RcBlock::new(move |result: NonNull<WKFindResult>| {
            let matched = unsafe { result.as_ref().matchFound() };
            if let Ok(mut s) = slot.lock() {
                *s = Some(matched);
            }
        });
        unsafe {
            self.webview()
                .findString_withConfiguration_completionHandler(&query_ns, Some(&config), &block);
        }
        Ok(())
    }

    pub fn poll_find_match(&mut self) -> Option<bool> {
        self.pending_find.lock().ok().and_then(|mut s| s.take())
    }

    pub fn request_pdf(&mut self) -> Result<(), WebSurfaceError> {
        let mtm = MainThreadMarker::new().ok_or_else(|| {
            WebSurfaceError::Platform("request_pdf must be called on the main thread".into())
        })?;
        let pdf_config = unsafe { WKPDFConfiguration::new(mtm) };
        let slot = Arc::clone(&self.pending_pdf);
        let block = RcBlock::new(move |data: *mut NSData, err: *mut NSError| {
            let result = if !err.is_null() {
                Err(unsafe { (*err).localizedDescription().to_string() })
            } else if data.is_null() {
                Err("PDF completion handler returned null data with no error".into())
            } else {
                let data: &NSData = unsafe { &*data };
                Ok(data.to_vec())
            };
            if let Ok(mut s) = slot.lock() {
                *s = Some(result);
            }
        });
        unsafe {
            self.webview()
                .createPDFWithConfiguration_completionHandler(Some(&pdf_config), &block);
        }
        Ok(())
    }

    pub fn poll_pdf(&mut self) -> Option<Result<Vec<u8>, String>> {
        self.pending_pdf.lock().ok().and_then(|mut s| s.take())
    }

    pub fn set_auth_handler<F>(&mut self, handler: F)
    where
        F: Fn(AuthChallenge) -> AuthDisposition + Send + Sync + 'static,
    {
        if let Ok(mut h) = self.auth_handler.lock() {
            *h = Some(Box::new(handler));
        }
    }

    pub fn clear_auth_handler(&mut self) {
        if let Ok(mut h) = self.auth_handler.lock() {
            *h = None;
        }
    }

    pub fn set_permission_handler<F>(&mut self, handler: F)
    where
        F: Fn(PermissionRequest) -> PermissionDecision + Send + Sync + 'static,
    {
        if let Ok(mut h) = self.permission_handler.lock() {
            *h = Some(Box::new(handler));
        }
    }

    pub fn clear_permission_handler(&mut self) {
        if let Ok(mut h) = self.permission_handler.lock() {
            *h = None;
        }
    }

    pub fn set_download_handler<F>(&mut self, handler: F)
    where
        F: Fn(DownloadDestinationRequest) -> DownloadDecision + Send + Sync + 'static,
    {
        if let Ok(mut h) = self.download_host_handler.lock() {
            *h = Some(Box::new(handler));
        }
    }

    pub fn clear_download_handler(&mut self) {
        if let Ok(mut h) = self.download_host_handler.lock() {
            *h = None;
        }
    }

    pub fn set_cursor_handler<F>(&mut self, handler: F)
    where
        F: Fn(crate::CursorShape) + Send + Sync + 'static,
    {
        if let Ok(mut h) = self.cursor_handler.lock() {
            *h = Some(Box::new(handler));
        }
    }

    pub fn clear_cursor_handler(&mut self) {
        if let Ok(mut h) = self.cursor_handler.lock() {
            *h = None;
        }
    }

    pub fn start_download(&mut self, url: &str) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "start_download must be called on the main thread".into(),
            ));
        }
        let url_ns = NSString::from_str(url);
        let ns_url = NSURL::URLWithString(&url_ns)
            .ok_or_else(|| WebSurfaceError::Platform(format!("could not parse URL: {url}")))?;
        let request = NSURLRequest::requestWithURL(&ns_url);

        struct SendDelegate(Retained<super::download_handler::DownloadHandler>);
        unsafe impl Send for SendDelegate {}
        let delegate = SendDelegate(self.download_handler_strong.clone());

        let block = RcBlock::new(move |download: NonNull<WKDownload>| {
            let download_ref = unsafe { download.as_ref() };
            unsafe {
                download_ref.setDelegate(Some(ProtocolObject::from_ref(&*delegate.0)));
            }
        });

        unsafe {
            self.webview()
                .startDownloadUsingRequest_completionHandler(&request, &block);
        }
        Ok(())
    }

    pub fn resume_download(
        &mut self,
        resume_data: &[u8],
        destination_path: std::path::PathBuf,
    ) -> Result<crate::DownloadId, WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "resume_download must be called on the main thread".into(),
            ));
        }
        if resume_data.is_empty() {
            return Err(WebSurfaceError::Platform(
                "resume_download called with empty resume_data".into(),
            ));
        }
        let ns_data = unsafe {
            NSData::dataWithBytes_length(
                resume_data.as_ptr() as *mut std::ffi::c_void,
                resume_data.len(),
            )
        };

        let id = self.allocate_download_id();

        if let Ok(mut state) = self.nav_state.lock() {
            state.push_navigation_event(crate::NavigationEvent::DownloadStarted {
                id,
                url: String::new(),
                suggested_filename: destination_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                destination_path: destination_path.clone(),
                total_bytes_expected: None,
            });
        }

        struct SendBundle {
            delegate: Retained<super::download_handler::DownloadHandler>,
            registry: Arc<Mutex<super::download_handler::DownloadRegistry>>,
            destination_path: std::path::PathBuf,
            id: crate::DownloadId,
        }
        unsafe impl Send for SendBundle {}
        let bundle = SendBundle {
            delegate: self.download_handler_strong.clone(),
            registry: Arc::clone(&self.download_registry),
            destination_path,
            id,
        };

        let block = RcBlock::new(move |download: NonNull<WKDownload>| {
            let download_ref = unsafe { download.as_ref() };
            let download_strong = unsafe { Retained::retain(NonNull::from(download_ref).as_ptr()) }
                .expect("Retained::retain on resumed WKDownload returned None");

            let pointer_key = Retained::as_ptr(&download_strong) as usize;
            if let Ok(mut registry) = bundle.registry.lock() {
                registry.by_pointer.insert(pointer_key, bundle.id);
                registry.by_id.insert(
                    bundle.id,
                    super::download_handler::DownloadEntry {
                        id: bundle.id,
                        destination_path: bundle.destination_path.clone(),
                        total_bytes_expected: None,
                        wk_download: download_strong,
                        last_progress_emit: std::time::Instant::now(),
                        last_progress_bytes: 0,
                        cancelled_by_host: false,
                    },
                );
            }

            unsafe {
                download_ref.setDelegate(Some(ProtocolObject::from_ref(&*bundle.delegate)));
            }
        });

        unsafe {
            self.webview()
                .resumeDownloadFromResumeData_completionHandler(&ns_data, &block);
        }
        Ok(id)
    }

    fn allocate_download_id(&self) -> crate::DownloadId {
        self.download_id_allocator.next()
    }

    pub fn cancel_download(&mut self, id: crate::DownloadId) -> Result<bool, WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "cancel_download must be called on the main thread".into(),
            ));
        }
        let (download, destination_path) = {
            let mut registry = self
                .download_registry
                .lock()
                .map_err(|_| WebSurfaceError::Platform("download registry lock poisoned".into()))?;
            let Some(entry) = registry.by_id.get(&id) else {
                return Ok(false);
            };
            let download = entry.wk_download.clone();
            let dest = entry.destination_path.clone();
            let pointer_key = Retained::as_ptr(&download) as usize;
            registry.by_pointer.remove(&pointer_key);
            registry.by_id.remove(&id);
            (download, dest)
        };

        let nav_state = Arc::clone(&self.nav_state);
        let block = RcBlock::new(move |resume_data: *mut NSData| {
            let resume_bytes = if resume_data.is_null() {
                None
            } else {
                let data: &NSData = unsafe { &*resume_data };
                let v = data.to_vec();
                if v.is_empty() { None } else { Some(v) }
            };
            if let Ok(mut state) = nav_state.lock() {
                state.push_navigation_event(crate::NavigationEvent::DownloadCancelled {
                    id,
                    destination_path: destination_path.clone(),
                    resume_data: resume_bytes,
                });
            }
        });
        unsafe { download.cancel(Some(&block)) };
        Ok(true)
    }

    pub fn request_all_cookies(&mut self) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "request_all_cookies must be called on the main thread".into(),
            ));
        }
        let store = unsafe { self.cookie_store() };
        let slot = Arc::clone(&self.pending_cookies);
        let block = RcBlock::new(move |array_ptr: NonNull<NSArray<NSHTTPCookie>>| {
            let array = unsafe { array_ptr.as_ref() };
            let mut out = Vec::with_capacity(array.count());
            for i in 0..array.count() {
                let ns_cookie = array.objectAtIndex(i);
                out.push(cookie_from_ns(&ns_cookie));
            }
            if let Ok(mut s) = slot.lock() {
                *s = Some(out);
            }
        });
        unsafe { store.getAllCookies(&block) };
        Ok(())
    }

    pub fn poll_cookies(&mut self) -> Option<Vec<Cookie>> {
        self.pending_cookies.lock().ok().and_then(|mut s| s.take())
    }

    pub fn set_cookie(&mut self, cookie: &Cookie) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "set_cookie must be called on the main thread".into(),
            ));
        }
        if cookie.same_site.is_some() {
            return Err(WebSurfaceError::Unsupported(
                "WKHTTPCookieStore path does not expose SameSite setters in scrying yet",
            ));
        }
        if cookie.partitioned {
            return Err(WebSurfaceError::Unsupported(
                "WKHTTPCookieStore path does not expose Partitioned cookie setters in scrying yet",
            ));
        }
        let ns_cookie = ns_cookie_from(cookie).ok_or_else(|| {
            WebSurfaceError::Platform(
                "could not construct NSHTTPCookie — required field (name/value/domain/path) was rejected by the cookie parser".into(),
            )
        })?;
        let store = unsafe { self.cookie_store() };
        unsafe { store.setCookie_completionHandler(&ns_cookie, None) };
        Ok(())
    }

    pub fn delete_cookie(
        &mut self,
        name: &str,
        domain: &str,
        path: &str,
    ) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "delete_cookie must be called on the main thread".into(),
            ));
        }
        let placeholder = Cookie {
            name: name.to_string(),
            value: String::new(),
            domain: domain.to_string(),
            path: path.to_string(),
            expires_at: None,
            is_secure: false,
            is_http_only: false,
            same_site: None,
            partitioned: false,
        };
        let ns_cookie = ns_cookie_from(&placeholder).ok_or_else(|| {
            WebSurfaceError::Platform("could not construct NSHTTPCookie for deletion".into())
        })?;
        let store = unsafe { self.cookie_store() };
        unsafe { store.deleteCookie_completionHandler(&ns_cookie, None) };
        Ok(())
    }

    pub fn set_cookie_change_handler(
        &mut self,
        handler: super::cookie_observer::CookieChangeHandlerFn,
    ) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "set_cookie_change_handler must be called on the main thread".into(),
            ));
        }
        let mut slot = self
            .cookie_change_handler
            .lock()
            .map_err(|_| WebSurfaceError::Platform("cookie_change_handler lock poisoned".into()))?;
        *slot = Some(handler);
        Ok(())
    }

    pub fn compile_and_apply_content_rule_list(
        &mut self,
        identifier: &str,
        encoded_json: &str,
    ) -> Result<(), WebSurfaceError> {
        let mtm = MainThreadMarker::new().ok_or_else(|| {
            WebSurfaceError::Platform(
                "compile_and_apply_content_rule_list must be called on the main thread".into(),
            )
        })?;
        let store = unsafe { WKContentRuleListStore::defaultStore(mtm) }.ok_or_else(|| {
            WebSurfaceError::Platform("WKContentRuleListStore::defaultStore returned nil".into())
        })?;
        let identifier_owned = identifier.to_string();
        let identifier_ns = NSString::from_str(identifier);
        let json_ns = NSString::from_str(encoded_json);
        let ucc = unsafe { self.webview().configuration().userContentController() };
        let block = RcBlock::new(move |list: *mut WKContentRuleList, err: *mut NSError| {
            if !err.is_null() {
                let msg = unsafe { (*err).localizedDescription() }.to_string();
                eprintln!(
                    "scrying: WKContentRuleList compile failed for {identifier_owned:?}: {msg}"
                );
                return;
            }
            let Some(list_ptr) = std::ptr::NonNull::new(list) else {
                eprintln!(
                    "scrying: WKContentRuleList compile returned nil with no error for {identifier_owned:?}"
                );
                return;
            };
            let Some(retained) = (unsafe { Retained::retain(list_ptr.as_ptr()) }) else {
                eprintln!(
                    "scrying: Retained::retain on WKContentRuleList returned None for {identifier_owned:?}"
                );
                return;
            };
            unsafe { ucc.addContentRuleList(&retained) };
        });
        unsafe {
            store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(&identifier_ns),
                Some(&json_ns),
                Some(&block),
            );
        }
        Ok(())
    }

    pub fn set_color_pipeline(&mut self, pipeline: ColorPipeline) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "set_color_pipeline must be called on the main thread".into(),
            ));
        }
        if self.config.color_pipeline == pipeline {
            return Ok(());
        }
        self.config.color_pipeline = pipeline;
        self.update_capture_for_layout_change();
        Ok(())
    }

    pub fn print(&mut self) -> Result<bool, WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "print must be called on the main thread".into(),
            ));
        }
        let info = objc2_app_kit::NSPrintInfo::sharedPrintInfo();
        let op = unsafe { self.webview().printOperationWithPrintInfo(&info) };
        Ok(op.runOperation())
    }

    pub fn clear_all_content_rule_lists(&mut self) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "clear_all_content_rule_lists must be called on the main thread".into(),
            ));
        }
        let ucc = unsafe { self.webview().configuration().userContentController() };
        unsafe { ucc.removeAllContentRuleLists() };
        Ok(())
    }

    pub fn clear_cookie_change_handler(&mut self) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "clear_cookie_change_handler must be called on the main thread".into(),
            ));
        }
        let mut slot = self
            .cookie_change_handler
            .lock()
            .map_err(|_| WebSurfaceError::Platform("cookie_change_handler lock poisoned".into()))?;
        *slot = None;
        Ok(())
    }

    pub fn serialize_interaction_state(&self) -> Option<Vec<u8>> {
        MainThreadMarker::new()?;
        let state = unsafe { self.webview().interactionState() }?;
        #[allow(deprecated)]
        let data = unsafe { NSKeyedArchiver::archivedDataWithRootObject(&state) };
        Some(data.to_vec())
    }

    pub fn restore_interaction_state(&mut self, bytes: &[u8]) -> Result<(), WebSurfaceError> {
        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "restore_interaction_state must be called on the main thread".into(),
            ));
        }
        let data = unsafe { NSData::dataWithBytes_length(bytes.as_ptr() as *mut _, bytes.len()) };
        #[allow(deprecated)]
        let obj = unsafe { NSKeyedUnarchiver::unarchiveObjectWithData(&data) }
            .ok_or_else(|| {
                WebSurfaceError::Platform(
                    "could not unarchive interaction state — blob may be corrupt or from an incompatible WebKit version".into(),
                )
            })?;
        unsafe { self.webview().setInteractionState(Some(&*obj)) };
        Ok(())
    }

    unsafe fn cookie_store(&self) -> Retained<WKHTTPCookieStore> {
        unsafe {
            let config = self.webview().configuration();
            let data_store = config.websiteDataStore();
            data_store.httpCookieStore()
        }
    }
}
