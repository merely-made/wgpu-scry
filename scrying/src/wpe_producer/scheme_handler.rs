use std::collections::HashMap;

use soup::{MessageHeaders, MessageHeadersType};
use wpe_webkit::{URISchemeRequest, URISchemeResponse, WebContext};

use crate::{UrlSchemeHandlerFn, UrlSchemeResponse};

pub(crate) fn register_all(context: &WebContext, schemes: HashMap<String, UrlSchemeHandlerFn>) {
    for (scheme, handler) in schemes {
        let fallback_uri = format!("{scheme}:");
        context.register_uri_scheme(&scheme, move |request| {
            handle_request(request, &fallback_uri, &handler);
        });
    }
}

fn handle_request(request: &URISchemeRequest, fallback_uri: &str, handler: &UrlSchemeHandlerFn) {
    let uri = request
        .uri()
        .map(String::from)
        .unwrap_or_else(|| fallback_uri.to_owned());

    let response: UrlSchemeResponse = handler(&uri);

    let body_len = response.body.len() as i64;
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(response.body));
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
