use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    MainThreadMarker, NSData, NSDictionary, NSHTTPURLResponse, NSObject, NSObjectProtocol,
    NSString, NSURL, NSURLResponse,
};
use objc2_web_kit::{WKURLSchemeHandler, WKURLSchemeTask, WKWebView};

pub use crate::{UrlSchemeHandlerFn, UrlSchemeResponse};

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = UrlSchemeHandlerFn]
    pub(super) struct SchemeHandler;

    unsafe impl NSObjectProtocol for SchemeHandler {}

    unsafe impl WKURLSchemeHandler for SchemeHandler {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start_task(
            &self,
            _webview: &WKWebView,
            url_scheme_task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
            let request = unsafe { url_scheme_task.request() };
            let url = request.URL();
            let url_str = url
                .as_ref()
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string())
                .unwrap_or_default();
            let response = (self.ivars())(&url_str);
            let url_for_response = match url {
                Some(u) => u,
                None => return,
            };
            let ns_response = build_http_response(&url_for_response, &response);
            let data = unsafe {
                NSData::dataWithBytes_length(
                    response.body.as_ptr() as *mut std::ffi::c_void,
                    response.body.len(),
                )
            };
            unsafe {
                url_scheme_task.didReceiveResponse(&ns_response);
                url_scheme_task.didReceiveData(&data);
                url_scheme_task.didFinish();
            }
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop_task(
            &self,
            _webview: &WKWebView,
            _url_scheme_task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
        }
    }
);

impl SchemeHandler {
    pub(super) fn new(mtm: MainThreadMarker, handler: UrlSchemeHandlerFn) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(handler);
        unsafe { msg_send![super(this), init] }
    }
}

fn build_http_response(url: &NSURL, response: &UrlSchemeResponse) -> Retained<NSURLResponse> {
    let mut keys: Vec<Retained<NSString>> = Vec::with_capacity(2 + response.headers.len());
    let mut values: Vec<Retained<NSString>> = Vec::with_capacity(2 + response.headers.len());
    keys.push(NSString::from_str("Content-Type"));
    values.push(NSString::from_str(&response.mime_type));
    keys.push(NSString::from_str("Content-Length"));
    values.push(NSString::from_str(&response.body.len().to_string()));
    for (k, v) in &response.headers {
        keys.push(NSString::from_str(k));
        values.push(NSString::from_str(v));
    }
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let value_refs: Vec<&NSString> = values.iter().map(|v| &**v).collect();
    let header_dict = NSDictionary::from_slices(&key_refs, &value_refs);
    let http_version = NSString::from_str("HTTP/1.1");

    if let Some(http_response) = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
        NSHTTPURLResponse::alloc(),
        url,
        200,
        Some(&http_version),
        Some(&header_dict),
    ) {
        return unsafe { Retained::cast_unchecked(http_response) };
    }

    let mime_ns = NSString::from_str(&response.mime_type);
    let utf8 = NSString::from_str("utf-8");
    let length = response.body.len() as isize;
    NSURLResponse::initWithURL_MIMEType_expectedContentLength_textEncodingName(
        NSURLResponse::alloc(),
        url,
        Some(&mime_ns),
        length,
        Some(&utf8),
    )
}
