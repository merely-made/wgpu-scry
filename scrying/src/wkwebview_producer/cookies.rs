use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSArray, NSDate, NSDictionary, NSHTTPCookie, NSHTTPCookieDomain, NSHTTPCookieExpires,
    NSHTTPCookieName, NSHTTPCookiePath, NSHTTPCookieSecure, NSHTTPCookieValue, NSString, NSURL,
};

use crate::Cookie;

pub(super) fn cookie_from_ns(ns_cookie: &NSHTTPCookie) -> Cookie {
    let expires_at = ns_cookie.expiresDate().map(|d| d.timeIntervalSince1970());
    Cookie {
        name: ns_cookie.name().to_string(),
        value: ns_cookie.value().to_string(),
        domain: ns_cookie.domain().to_string(),
        path: ns_cookie.path().to_string(),
        expires_at,
        is_secure: ns_cookie.isSecure(),
        is_http_only: ns_cookie.isHTTPOnly(),
        same_site: None,
        partitioned: false,
    }
}

pub(super) fn ns_cookie_from(cookie: &Cookie) -> Option<Retained<NSHTTPCookie>> {
    if cookie.same_site.is_some() || cookie.partitioned {
        return None;
    }
    if cookie.is_http_only {
        return ns_cookie_from_http_only(cookie);
    }

    let name_ns = NSString::from_str(&cookie.name);
    let value_ns = NSString::from_str(&cookie.value);
    let domain_ns = NSString::from_str(&cookie.domain);
    let path_ns = NSString::from_str(&cookie.path);
    let secure_ns = NSString::from_str(if cookie.is_secure { "TRUE" } else { "FALSE" });

    let mut keys: Vec<&NSString> = vec![
        unsafe { NSHTTPCookieName },
        unsafe { NSHTTPCookieValue },
        unsafe { NSHTTPCookieDomain },
        unsafe { NSHTTPCookiePath },
        unsafe { NSHTTPCookieSecure },
    ];
    let mut values: Vec<Retained<AnyObject>> = vec![
        unsafe { Retained::cast_unchecked(name_ns) },
        unsafe { Retained::cast_unchecked(value_ns) },
        unsafe { Retained::cast_unchecked(domain_ns) },
        unsafe { Retained::cast_unchecked(path_ns) },
        unsafe { Retained::cast_unchecked(secure_ns) },
    ];
    if let Some(unix_ts) = cookie.expires_at {
        let date = NSDate::dateWithTimeIntervalSince1970(unix_ts);
        keys.push(unsafe { NSHTTPCookieExpires });
        values.push(unsafe { Retained::cast_unchecked(date) });
    }

    let value_refs: Vec<&AnyObject> = values.iter().map(|v| &**v).collect();
    let dict = NSDictionary::from_slices(&keys, &value_refs);
    unsafe { NSHTTPCookie::cookieWithProperties(&dict) }
}

fn ns_cookie_from_http_only(cookie: &Cookie) -> Option<Retained<NSHTTPCookie>> {
    let mut header = format!("{}={}", cookie.name, cookie.value);
    if !cookie.domain.is_empty() {
        header.push_str(&format!("; Domain={}", cookie.domain));
    }
    if !cookie.path.is_empty() {
        header.push_str(&format!("; Path={}", cookie.path));
    }
    if let Some(unix_ts) = cookie.expires_at {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let max_age = (unix_ts - now).max(0.0) as u64;
        header.push_str(&format!("; Max-Age={max_age}"));
    }
    if cookie.is_secure {
        header.push_str("; Secure");
    }
    header.push_str("; HttpOnly");

    let key = NSString::from_str("Set-Cookie");
    let value = NSString::from_str(&header);
    let header_dict = NSDictionary::from_slices(&[&*key], &[&*value]);

    let scheme = if cookie.is_secure { "https" } else { "http" };
    let host = if cookie.domain.is_empty() {
        "localhost".to_string()
    } else {
        cookie.domain.trim_start_matches('.').to_string()
    };
    let url_str = NSString::from_str(&format!("{scheme}://{host}/"));
    let url = NSURL::URLWithString(&url_str)?;

    let cookies: Retained<NSArray<NSHTTPCookie>> =
        NSHTTPCookie::cookiesWithResponseHeaderFields_forURL(&header_dict, &url);
    if cookies.count() == 0 {
        return None;
    }
    Some(cookies.objectAtIndex(0))
}
