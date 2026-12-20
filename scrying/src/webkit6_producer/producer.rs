use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use dpi::PhysicalSize;
use webkit6::gtk;
use webkit6::gtk::prelude::*;
use webkit6::prelude::*;
use webkit6::{NetworkSession, UserContentManager, WebContext, WebView};

use crate::{CursorShape, UrlSchemeHandlerFn, WebSurfaceCapabilities, WebSurfaceError};

use super::config::WebKit6ProducerConfig;
use super::cursor;
use super::downloads;
use super::helpers::ensure_gtk_init;
use super::ime;
use super::navigation::{NavState, install_load_signals};
use super::scheme_handler;
use super::script_message;

pub struct WebKit6Producer {
    pub(crate) capabilities: WebSurfaceCapabilities,
    pub(crate) webview: WebView,
    pub(crate) window: gtk::Window,
    pub(crate) _context: WebContext,
    pub(crate) _network_session: NetworkSession,
    pub(crate) size: PhysicalSize<u32>,
    pub(crate) offset: (f32, f32),
    pub(crate) frame_timeout: std::time::Duration,
    pub(crate) generation: Cell<u64>,
    pub(crate) first_capture_requested_at: Cell<Option<std::time::Instant>>,
    pub(crate) async_snapshot:
        Rc<RefCell<Option<Result<webkit6::gdk::Texture, webkit6::glib::Error>>>>,
    pub(crate) snapshot_in_flight: Cell<bool>,
    pub(crate) snapshot_size: Cell<PhysicalSize<u32>>,
    pub(crate) nav_state: Rc<RefCell<NavState>>,
    pub(crate) web_messages: Rc<RefCell<VecDeque<String>>>,
    pub(crate) cursor_shape: Rc<RefCell<Option<CursorShape>>>,
}

impl WebKit6Producer {
    pub fn new(config: WebKit6ProducerConfig) -> Result<Self, WebSurfaceError> {
        Self::new_with_url_schemes(config, HashMap::new())
    }

    pub fn new_with_url_schemes(
        config: WebKit6ProducerConfig,
        url_schemes: HashMap<String, UrlSchemeHandlerFn>,
    ) -> Result<Self, WebSurfaceError> {
        ensure_gtk_init()?;

        if config.size.width == 0 || config.size.height == 0 {
            return Err(WebSurfaceError::Platform(format!(
                "WebKit6 producer size must be non-zero, got {}x{}",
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
        let network_session = NetworkSession::new(Some(&data_dir_str), Some(&data_dir_str));
        let cookie_manager = network_session.cookie_manager().ok_or_else(|| {
            WebSurfaceError::Platform("WebKitNetworkSession has no cookie manager".into())
        })?;
        let cookie_path = config.data_dir.join("cookies.sqlite");
        cookie_manager.set_persistent_storage(
            &cookie_path.to_string_lossy(),
            webkit6::CookiePersistentStorage::Sqlite,
        );
        let context = WebContext::new();
        if !url_schemes.is_empty() {
            scheme_handler::register_all(&context, url_schemes);
        }
        let ucm = UserContentManager::new();
        let webview = WebView::builder()
            .web_context(&context)
            .network_session(&network_session)
            .user_content_manager(&ucm)
            .build();

        let window = gtk::Window::new();
        window.set_decorated(false);
        window.set_default_size(config.size.width as i32, config.size.height as i32);
        webview.set_size_request(config.size.width as i32, config.size.height as i32);
        window.set_child(Some(&webview));
        window.set_opacity(0.0);
        window.present();

        let nav_state = Rc::new(RefCell::new(NavState::default()));
        install_load_signals(&webview, &nav_state);

        let web_messages: Rc<RefCell<VecDeque<String>>> = Rc::new(RefCell::new(VecDeque::new()));
        script_message::install(&ucm, &web_messages);
        ime::install(&ucm, &nav_state);

        let cursor_shape: Rc<RefCell<Option<CursorShape>>> = Rc::new(RefCell::new(None));
        cursor::install(&webview, &cursor_shape);

        let next_download_id: Rc<Cell<u64>> = Rc::new(Cell::new(0));
        downloads::install(
            &network_session,
            config.data_dir.join("downloads"),
            nav_state.clone(),
            next_download_id,
        );

        Ok(Self {
            capabilities: super::linux_webkit6_capabilities(),
            webview,
            window,
            _context: context,
            _network_session: network_session,
            size: config.size,
            offset: config.offset,
            frame_timeout: config.frame_timeout,
            generation: Cell::new(0),
            first_capture_requested_at: Cell::new(None),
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
        self.webview
            .evaluate_javascript(js, None, None, webkit6::gio::Cancellable::NONE, |_| {});
    }
}
