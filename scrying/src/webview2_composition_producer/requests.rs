use super::*;

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SERVICE_WORKER, ICoreWebView2_22,
    ICoreWebView2WebResourceRequest, ICoreWebView2WebResourceRequestedEventArgs,
};
use windows::core::w;

use crate::{PageRequest, RequestDecision, RequestFilterFn, RequestKind};

#[derive(Clone, Default)]
pub(super) struct Requests(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    filter: Option<RequestFilterFn>,
    opening: Option<String>,
}

impl WebView2CompositionProducer {
    pub fn set_request_filter(
        &mut self,
        filter: Option<RequestFilterFn>,
    ) -> Result<(), WebSurfaceError> {
        let asks = filter.is_some();
        if asks {
            self.ensure_web_resource_requested_handler()?;
            self.ensure_page_starts_are_noted()?;
        }
        let asked = std::mem::replace(&mut self.requests.held().filter, filter).is_some();
        match asks == asked {
            true => Ok(()),
            false => self.ask_about_every_request(asks),
        }
    }

    fn ask_about_every_request(&self, ask: bool) -> Result<(), WebSurfaceError> {
        let (every, any) = (w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        let sources = COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT
            | COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SERVICE_WORKER;
        let done = match (self.webview.cast::<ICoreWebView2_22>(), ask) {
            (Ok(webview), true) => unsafe {
                webview.AddWebResourceRequestedFilterWithRequestSourceKinds(every, any, sources)
            },
            (Ok(webview), false) => unsafe {
                webview.RemoveWebResourceRequestedFilterWithRequestSourceKinds(every, any, sources)
            },
            (Err(_), true) => unsafe { self.webview.AddWebResourceRequestedFilter(every, any) },
            (Err(_), false) => unsafe { self.webview.RemoveWebResourceRequestedFilter(every, any) },
        };
        done.map_err(platform("WebResourceRequested filter for every request"))
    }

    fn ensure_page_starts_are_noted(&mut self) -> Result<(), WebSurfaceError> {
        if self.page_starts_token.is_some() {
            return Ok(());
        }
        let requests = self.requests.clone();
        let handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                requests.held().opening = Some(unsafe { read_pwstr_from(|uri| args.Uri(uri)) });
            }
            Ok(())
        }));
        let mut token = 0i64;
        unsafe { self.webview.add_NavigationStarting(&handler, &mut token) }
            .map_err(platform("add_NavigationStarting (request filter)"))?;
        self.page_starts_token = Some(token);
        Ok(())
    }
}

impl Requests {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn answer(
        &self,
        webview: Option<&ICoreWebView2>,
        environment: &ICoreWebView2Environment,
        args: &ICoreWebView2WebResourceRequestedEventArgs,
        url: String,
    ) -> windows::core::Result<()> {
        let Some(filter) = self.held().filter.clone() else {
            return Ok(());
        };
        let request = unsafe { args.Request()? };
        let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT(0);
        unsafe { args.ResourceContext(&mut context)? };
        let kind = self.kind(context, &url);
        let page = webview
            .filter(|_| kind != RequestKind::Page)
            .and_then(source);
        let asked = PageRequest {
            url,
            method: unsafe { read_pwstr_from(|method| request.Method(method)) },
            kind,
            page,
            asker: asker(&request),
        };
        let (status, reason, headers) = match (filter(&asked), kind) {
            (RequestDecision::Allow, _) => return Ok(()),
            (RequestDecision::Block, RequestKind::Page | RequestKind::Frame) => {
                (204, w!("Blocked"), String::new())
            },
            (RequestDecision::Block, _) => (403, w!("Blocked"), String::new()),
            (RequestDecision::Redirect(address), _) => {
                let readable_by = header(&request, w!("Origin")).map(|origin| {
                    format!(
                        "Access-Control-Allow-Origin: {origin}\r\n\
                         Access-Control-Allow-Credentials: true\r\n"
                    )
                });
                let readable_by = readable_by.unwrap_or_default();
                (
                    307,
                    w!("Redirected"),
                    format!("Location: {address}\r\n{readable_by}"),
                )
            },
        };
        let headers = CoTaskMemPWSTR::from(headers.as_str());
        let headers = *headers.as_ref().as_pcwstr();
        let response =
            unsafe { environment.CreateWebResourceResponse(None, status, reason, headers)? };
        unsafe { args.SetResponse(&response) }
    }

    fn kind(&self, context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT, url: &str) -> RequestKind {
        match context {
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => {
                let mut held = self.held();
                let opening = held.opening.as_deref().map(without_fragment);
                match opening == Some(without_fragment(url)) {
                    true => {
                        held.opening = None;
                        RequestKind::Page
                    },
                    false => RequestKind::Frame,
                }
            },
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => RequestKind::Script,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => RequestKind::Style,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => RequestKind::Image,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => RequestKind::Font,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA
            | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK => RequestKind::Media,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
            | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
            | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => RequestKind::Data,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => RequestKind::Socket,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => RequestKind::Ping,
            _ => RequestKind::Other,
        }
    }
}

fn source(webview: &ICoreWebView2) -> Option<String> {
    Some(unsafe { read_pwstr_from(|source| webview.Source(source)) }).filter(|url| !url.is_empty())
}

fn header(request: &ICoreWebView2WebResourceRequest, name: PCWSTR) -> Option<String> {
    let headers = unsafe { request.Headers() }.ok()?;
    let value = unsafe { read_pwstr_from(|value| headers.GetHeader(name, value)) };
    Some(value).filter(|value| !value.is_empty())
}

fn asker(request: &ICoreWebView2WebResourceRequest) -> Option<String> {
    header(request, w!("Origin"))
        .filter(|origin| origin != "null")
        .or_else(|| header(request, w!("Referer")))
}

fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}
