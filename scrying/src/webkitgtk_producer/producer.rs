use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use dpi::PhysicalSize;
use gtk::prelude::*;
use webkit2gtk::{
    CookieManagerExt, CookiePersistentStorage, WebContext, WebView, WebViewExt, WebsiteDataManager,
    WebsiteDataManagerExt,
};

use crate::{CursorShape, UrlSchemeHandlerFn, WebSurfaceCapabilities, WebSurfaceError};

use super::config::WebKitGtkProducerConfig;
use super::cursor;
use super::downloads;
use super::helpers::ensure_gtk_init;
use super::ime;
use super::navigation::{NavState, install_load_signals};
use super::scheme_handler;
use super::script_message;

pub struct WebKitGtkProducer {
    pub(crate) capabilities: WebSurfaceCapabilities,
    pub(crate) webview: WebView,
    pub(crate) offscreen: gtk::OffscreenWindow,
    pub(crate) _context: WebContext,
    pub(crate) _data_manager: WebsiteDataManager,
    pub(crate) size: PhysicalSize<u32>,
    pub(crate) offset: (f32, f32),
    pub(crate) frame_timeout: std::time::Duration,
    pub(crate) generation: Cell<u64>,
    pub(crate) async_snapshot: Rc<RefCell<Option<Result<gtk::cairo::ImageSurface, String>>>>,
    pub(crate) snapshot_in_flight: Cell<bool>,
    pub(crate) snapshot_size: Cell<PhysicalSize<u32>>,
    pub(crate) nav_state: Rc<RefCell<NavState>>,
    pub(crate) web_messages: Rc<RefCell<VecDeque<String>>>,
    pub(crate) cursor_shape: Rc<RefCell<Option<CursorShape>>>,
}

impl WebKitGtkProducer {
    pub fn new(config: WebKitGtkProducerConfig) -> Result<Self, WebSurfaceError> {
        Self::new_with_url_schemes(config, HashMap::new())
    }

    pub fn new_with_url_schemes(
        config: WebKitGtkProducerConfig,
        url_schemes: HashMap<String, UrlSchemeHandlerFn>,
    ) -> Result<Self, WebSurfaceError> {
        ensure_gtk_init()?;

        if config.size.width == 0 || config.size.height == 0 {
            return Err(WebSurfaceError::Platform(format!(
                "WebKitGTK producer size must be non-zero, got {}x{}",
                config.size.width, config.size.height
            )));
        }
        std::fs::create_dir_all(&config.data_dir).map_err(|err| {
            WebSurfaceError::Platform(format!(
                "could not create data_dir {:?}: {err}",
                config.data_dir
            ))
        })?;

        let data_dir_str = config.data_dir.to_string_lossy().to_string();
        let data_manager = WebsiteDataManager::builder()
            .base_data_directory(&data_dir_str)
            .base_cache_directory(&data_dir_str)
            .build();
        let cookie_manager = data_manager.cookie_manager().ok_or_else(|| {
            WebSurfaceError::Platform("WebsiteDataManager has no cookie manager".into())
        })?;
        let cookie_path = config.data_dir.join("cookies.sqlite");
        cookie_manager.set_persistent_storage(
            &cookie_path.to_string_lossy(),
            CookiePersistentStorage::Sqlite,
        );
        let context = WebContext::with_website_data_manager(&data_manager);
        if !url_schemes.is_empty() {
            scheme_handler::register_all(&context, url_schemes);
        }

        let nav_state = Rc::new(RefCell::new(NavState::default()));
        let downloads_dir = config.data_dir.join("downloads");
        let next_download_id = Rc::new(Cell::new(0u64));
        downloads::install(&context, downloads_dir, nav_state.clone(), next_download_id);

        let webview = WebView::with_context(&context);

        let offscreen = gtk::OffscreenWindow::new();
        offscreen.set_default_size(config.size.width as i32, config.size.height as i32);
        webview.set_size_request(config.size.width as i32, config.size.height as i32);
        offscreen.add(&webview);
        offscreen.show_all();

        install_load_signals(&webview, &nav_state);

        let web_messages: Rc<RefCell<VecDeque<String>>> = Rc::new(RefCell::new(VecDeque::new()));
        if let Some(ucm) = WebViewExt::user_content_manager(&webview) {
            script_message::install(&ucm, &web_messages);
            ime::install(&ucm, &nav_state);
        }

        let cursor_shape: Rc<RefCell<Option<CursorShape>>> = Rc::new(RefCell::new(None));
        cursor::install(&webview, &cursor_shape);

        Ok(Self {
            capabilities: super::linux_webkitgtk_capabilities(),
            webview,
            offscreen,
            _context: context,
            _data_manager: data_manager,
            size: config.size,
            offset: config.offset,
            frame_timeout: config.frame_timeout,
            generation: Cell::new(0),
            async_snapshot: Rc::new(RefCell::new(None)),
            snapshot_in_flight: Cell::new(false),
            snapshot_size: Cell::new(config.size),
            nav_state,
            web_messages,
            cursor_shape,
        })
    }

    pub(crate) fn next_generation(&self) -> u64 {
        let next = self.generation.get().saturating_add(1);
        self.generation.set(next);
        next
    }

    pub fn offset(&self) -> (f32, f32) {
        self.offset
    }

    pub fn size(&self) -> PhysicalSize<u32> {
        self.size
    }

    pub(crate) fn run_input_js(&self, js: &str) {
        self.webview.evaluate_javascript(
            js,
            None,
            None,
            webkit2gtk::gio::Cancellable::NONE,
            |_| {},
        );
    }
}
