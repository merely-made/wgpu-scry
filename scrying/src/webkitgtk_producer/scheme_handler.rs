use std::collections::HashMap;

use soup::{MessageHeaders, MessageHeadersType};
use webkit2gtk::{
    URISchemeRequest, URISchemeRequestExt, URISchemeResponse, URISchemeResponseExt, WebContext,
    WebContextExt,
};

use crate::{UrlSchemeHandlerFn, UrlSchemeResponse};

pub(crate) fn register_all(context: &WebContext, schemes: HashMap<String, UrlSchemeHandlerFn>) {
    for (scheme, handler) in schemes {
        let scheme_clone = scheme.clone();
        let handler = handler.clone();
        context.register_uri_scheme(&scheme, move |request| {
            handle_request(&scheme_clone, &handler, request);
        });
    }
}

fn handle_request(scheme: &str, handler: &UrlSchemeHandlerFn, request: &URISchemeRequest) {
    let uri = request
        .uri()
        .map(|g| g.to_string())
        .unwrap_or_else(|| format!("{scheme}:"));
    let response: UrlSchemeResponse = handler(&uri);

    let body_len = response.body.len() as i64;
    let bytes = glib::Bytes::from_owned(response.body);
    let stream = webkit2gtk::gio::MemoryInputStream::from_bytes(&bytes);

    let scheme_response = URISchemeResponse::new(&stream, body_len);
    scheme_response.set_content_type(&response.mime_type);

    if !response.headers.is_empty() {
        let headers = MessageHeaders::new(MessageHeadersType::Response);
        for (name, value) in &response.headers {
            headers.append(name, value);
        }
        scheme_response.set_http_headers(headers);
    }

    request.finish_with_response(&scheme_response);
}
