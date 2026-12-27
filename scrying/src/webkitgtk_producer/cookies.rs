use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use soup::Cookie as SoupCookie;
use webkit2gtk::{CookieManager, CookieManagerExt, WebsiteDataManagerExt};

use crate::{Cookie, WebSurfaceError};

use super::helpers::pump_until;
use super::producer::WebKitGtkProducer;

impl WebKitGtkProducer {
    fn cookie_manager(&self) -> Result<CookieManager, WebSurfaceError> {
        self._data_manager.cookie_manager().ok_or_else(|| {
            WebSurfaceError::Platform("WebsiteDataManager has no cookie manager".into())
        })
    }

    pub fn request_cookies_for_url(&self, url: &str) -> Result<Vec<Cookie>, WebSurfaceError> {
        let manager = self.cookie_manager()?;
        let result: Rc<RefCell<Option<Result<Vec<Cookie>, String>>>> = Rc::new(RefCell::new(None));
        let r = result.clone();
        manager.cookies(url, webkit2gtk::gio::Cancellable::NONE, move |res| {
            let translated = match res {
                Ok(cookies) => Ok(cookies.into_iter().map(soup_to_scry).collect()),
                Err(e) => Err(e.to_string()),
            };
            *r.borrow_mut() = Some(translated);
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        pump_until(deadline, || result.borrow().is_some())?;
        let res = result.borrow_mut().take().ok_or(WebSurfaceError::NotReady(
            "WebKitGTK cookie get did not deliver in time",
        ))?;
        res.map_err(|e| WebSurfaceError::Platform(format!("cookie get failed: {e}")))
    }

    pub fn set_cookie(&self, cookie: &Cookie) -> Result<(), WebSurfaceError> {
        if cookie.same_site.is_some() {
            return Err(WebSurfaceError::Unsupported(
                "WebKitGTK cookie manager path does not expose SameSite setters in scrying yet",
            ));
        }
        if cookie.partitioned {
            return Err(WebSurfaceError::Unsupported(
                "WebKitGTK cookie manager path does not expose Partitioned cookie setters in scrying yet",
            ));
        }
        let mut soup_cookie = scry_to_soup(cookie);
        let manager = self.cookie_manager()?;
        let done: Rc<RefCell<Option<Result<(), String>>>> = Rc::new(RefCell::new(None));
        let d = done.clone();
        manager.add_cookie(
            &mut soup_cookie,
            webkit2gtk::gio::Cancellable::NONE,
            move |res| {
                *d.borrow_mut() = Some(res.map_err(|e| e.to_string()));
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        pump_until(deadline, || done.borrow().is_some())?;
        done.borrow_mut()
            .take()
            .ok_or(WebSurfaceError::NotReady(
                "WebKitGTK cookie add did not complete in time",
            ))?
            .map_err(|e| WebSurfaceError::Platform(format!("cookie add failed: {e}")))
    }

    pub fn delete_cookie(&self, cookie: &Cookie) -> Result<(), WebSurfaceError> {
        let mut soup_cookie = scry_to_soup(cookie);
        let manager = self.cookie_manager()?;
        let done: Rc<RefCell<Option<Result<(), String>>>> = Rc::new(RefCell::new(None));
        let d = done.clone();
        manager.delete_cookie(
            &mut soup_cookie,
            webkit2gtk::gio::Cancellable::NONE,
            move |res| {
                *d.borrow_mut() = Some(res.map_err(|e| e.to_string()));
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        pump_until(deadline, || done.borrow().is_some())?;
        done.borrow_mut()
            .take()
            .ok_or(WebSurfaceError::NotReady(
                "WebKitGTK cookie delete did not complete in time",
            ))?
            .map_err(|e| WebSurfaceError::Platform(format!("cookie delete failed: {e}")))
    }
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
        }
        None => -1,
    };
    let mut sc = SoupCookie::new(&c.name, &c.value, &c.domain, &c.path, max_age);
    sc.set_secure(c.is_secure);
    sc.set_http_only(c.is_http_only);
    sc
}
