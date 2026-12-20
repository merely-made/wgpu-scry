use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gio::Cancellable;
use gio::prelude::CancellableExt;
use soup::Cookie as SoupCookie;
use wpe_webkit::{CookieManager, WebViewExt};

use super::producer::WpeProducer;
use crate::{Cookie, WebRequestId, WebSurfaceError, WebSurfaceEvent};

const COOKIE_OP_TIMEOUT: Duration = Duration::from_secs(3);

type CookieResult<T> = Rc<RefCell<Option<Result<T, String>>>>;

impl WpeProducer {
    fn cookie_manager(&self) -> Result<CookieManager, WebSurfaceError> {
        self.handles
            .webview
            .network_session()
            .ok_or(WebSurfaceError::NotReady(
                "WPE WebView has no network session yet",
            ))?
            .cookie_manager()
            .ok_or(WebSurfaceError::NotReady(
                "WPE network session has no cookie manager yet",
            ))
    }

    pub(super) fn begin_request_cookies_for_url(
        &self,
        id: WebRequestId,
        url: &str,
    ) -> Result<(), WebSurfaceError> {
        let ordered = self.web_surface_events.clone();
        self.cookie_manager()?
            .cookies(url, None::<&Cancellable>, move |result| {
                let result = result
                    .map(|cookies| cookies.into_iter().map(soup_to_scry).collect())
                    .map_err(|error| error.message().to_owned());
                ordered
                    .borrow_mut()
                    .push_back(WebSurfaceEvent::CookiesCompleted { id, result });
            });
        Ok(())
    }

    pub fn request_cookies_for_url(&self, url: &str) -> Result<Vec<Cookie>, WebSurfaceError> {
        let manager = self.cookie_manager()?;
        let cell: CookieResult<Vec<Cookie>> = Rc::new(RefCell::new(None));
        let cancellable = Cancellable::new();
        let sink = cell.clone();
        manager.cookies(url, Some(&cancellable), move |result| {
            *sink.borrow_mut() = Some(
                result
                    .map(|cookies| cookies.into_iter().map(soup_to_scry).collect())
                    .map_err(|error| error.message().to_owned()),
            );
        });
        self.wait_for_cookie_op(
            &cell,
            &cancellable,
            "WPE cookie get did not deliver in time",
        )?
        .map_err(|e| WebSurfaceError::Platform(format!("cookie get failed: {e}")))
    }

    pub fn set_cookie(&self, cookie: &Cookie) -> Result<(), WebSurfaceError> {
        if cookie.same_site.is_some() {
            return Err(WebSurfaceError::Unsupported(
                "WPE cookie manager path does not expose SameSite setters in scrying yet",
            ));
        }
        if cookie.partitioned {
            return Err(WebSurfaceError::Unsupported(
                "WPE cookie manager path does not expose Partitioned cookie setters in scrying yet",
            ));
        }
        self.run_op_cookie(cookie, CookieOp::Add)
    }

    pub fn delete_cookie(&self, cookie: &Cookie) -> Result<(), WebSurfaceError> {
        self.run_op_cookie(cookie, CookieOp::Delete)
    }

    fn run_op_cookie(&self, cookie: &Cookie, op: CookieOp) -> Result<(), WebSurfaceError> {
        let manager = self.cookie_manager()?;
        let cell: CookieResult<()> = Rc::new(RefCell::new(None));
        let cancellable = Cancellable::new();
        let sink = cell.clone();
        let done = move |result: Result<(), glib::Error>| {
            *sink.borrow_mut() = Some(result.map_err(|error| error.message().to_owned()));
        };
        let soup_cookie = scry_to_soup(cookie);
        match op {
            CookieOp::Add => manager.add_cookie(&soup_cookie, Some(&cancellable), done),
            CookieOp::Delete => manager.delete_cookie(&soup_cookie, Some(&cancellable), done),
        }
        self.wait_for_cookie_op(
            &cell,
            &cancellable,
            "WPE cookie op did not complete in time",
        )?
        .map_err(|e| WebSurfaceError::Platform(format!("cookie op failed: {e}")))
    }

    fn wait_for_cookie_op<T>(
        &self,
        cell: &CookieResult<T>,
        cancellable: &Cancellable,
        timeout_message: &'static str,
    ) -> Result<Result<T, String>, WebSurfaceError> {
        let deadline = Instant::now() + COOKIE_OP_TIMEOUT;
        let pumped = super::headless::pump_until(&self.handles.main_context, deadline, || {
            cell.borrow().is_some()
        });
        let value = cell.borrow_mut().take();
        match (pumped, value) {
            (_, Some(value)) => Ok(value),
            (Err(error), None) => {
                cancellable.cancel();
                Err(error)
            },
            (Ok(()), None) => {
                cancellable.cancel();
                Err(WebSurfaceError::NotReady(timeout_message))
            },
        }
    }
}

#[derive(Clone, Copy)]
enum CookieOp {
    Add,
    Delete,
}

fn soup_to_scry(mut sc: SoupCookie) -> Cookie {
    Cookie {
        name: sc.name().map(|g| g.to_string()).unwrap_or_default(),
        value: sc.value().map(|g| g.to_string()).unwrap_or_default(),
        domain: sc.domain().map(|g| g.to_string()).unwrap_or_default(),
        path: sc.path().map(|g| g.to_string()).unwrap_or_default(),
        expires_at: sc.expires().map(|dt| dt.to_unix() as f64),
        is_secure: sc.is_secure(),
        is_http_only: sc.is_http_only(),
        same_site: None,
        partitioned: false,
    }
}

fn scry_to_soup(c: &Cookie) -> SoupCookie {
    let max_age = match c.expires_at {
        Some(ts) => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as f64)
                .unwrap_or(0.0);
            let seconds = (ts - now).max(0.0) as i32;
            seconds.max(1)
        },
        None => -1,
    };
    let mut sc = SoupCookie::new(&c.name, &c.value, &c.domain, &c.path, max_age);
    sc.set_secure(c.is_secure);
    sc.set_http_only(c.is_http_only);
    sc
}
