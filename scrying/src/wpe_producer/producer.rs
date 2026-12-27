use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use dpi::PhysicalSize;

use crate::native_frame::{DmaBufImage, NativeFrame, SyncMechanism};
use crate::{
    WebRequestId, WebSurfaceCapabilities, WebSurfaceError, WebSurfaceEvent, WebSurfaceFrame,
    WebSurfaceProducer,
};

use super::WpeProducerConfig;

#[cfg(feature = "wpe")]
pub(super) type WebSurfaceEventQueue =
    std::rc::Rc<std::cell::RefCell<std::collections::VecDeque<WebSurfaceEvent>>>;

#[cfg(feature = "wpe")]
fn pop_legacy_web_message(
    legacy: &std::rc::Rc<std::cell::RefCell<std::collections::VecDeque<String>>>,
    ordered: &WebSurfaceEventQueue,
) -> Option<String> {
    let message = legacy.borrow_mut().pop_front()?;
    let mut ordered = ordered.borrow_mut();
    if let Some(index) = ordered
        .iter()
        .position(|event| matches!(event, WebSurfaceEvent::WebMessage(_)))
    {
        ordered.remove(index);
    }
    Some(message)
}

#[cfg(feature = "wpe")]
#[allow(dead_code)]
pub(super) struct WpeHandles {
    pub webview: wpe_webkit::WebView,
    pub view: wpe_platform::View,
    pub main_context: glib::MainContext,
}

pub struct WpeProducer {
    pub(super) capabilities: WebSurfaceCapabilities,
    pub(super) offset: (f32, f32),
    pub(super) pending_frame: Arc<Mutex<Option<DmaBufImage>>>,
    pub(super) pending_cpu_frame: Arc<Mutex<Option<CpuFrame>>>,
    pub(super) pending_cpu_error: Arc<Mutex<Option<String>>>,
    pub(super) cpu_requested: Arc<AtomicBool>,
    #[cfg(feature = "wpe")]
    pub(super) last_preferred_cpu_generation: u64,
    #[cfg(feature = "wpe")]
    pub(super) pending_wpe_buffer: PendingWpeBufferSlot,
    #[cfg_attr(not(feature = "wpe"), allow(dead_code))]
    pub(super) frame_timeout: std::time::Duration,
    pub(super) generation: Arc<AtomicU64>,
    #[cfg(feature = "wpe")]
    pub(super) handles: WpeHandles,
    #[cfg(feature = "wpe")]
    pub(super) nav_state: std::rc::Rc<std::cell::RefCell<super::navigation::NavState>>,
    #[cfg(feature = "wpe")]
    pub(super) web_surface_events: WebSurfaceEventQueue,
    #[cfg(feature = "wpe")]
    pub(super) web_messages: std::rc::Rc<std::cell::RefCell<std::collections::VecDeque<String>>>,
    #[cfg(feature = "wpe")]
    pub(super) cursor_shape: std::rc::Rc<std::cell::RefCell<Option<crate::CursorShape>>>,
    #[cfg(feature = "wpe")]
    #[allow(dead_code)]
    pub(super) next_download_id: std::rc::Rc<std::cell::Cell<u64>>,
}

#[cfg_attr(not(feature = "wpe"), allow(dead_code))]
pub(super) struct CpuFrame {
    pub size: PhysicalSize<u32>,
    pub pixels: image::RgbaImage,
    pub generation: u64,
}

#[cfg(feature = "wpe")]
pub(super) type PendingWpeBufferSlot = std::rc::Rc<std::cell::RefCell<Option<PendingWpeBuffer>>>;

#[cfg(feature = "wpe")]
pub(super) struct PendingWpeBuffer {
    pub buffer: wpe_platform::Buffer,
    pub generation: u64,
    pub has_native_frame: bool,
}

#[derive(Clone)]
pub(super) struct FrameSink {
    pub pending: Arc<Mutex<Option<DmaBufImage>>>,
    #[cfg_attr(not(feature = "wpe"), allow(dead_code))]
    pub pending_cpu: Arc<Mutex<Option<CpuFrame>>>,
    #[cfg_attr(not(feature = "wpe"), allow(dead_code))]
    pub pending_cpu_error: Arc<Mutex<Option<String>>>,
    #[cfg_attr(not(feature = "wpe"), allow(dead_code))]
    pub cpu_requested: Arc<AtomicBool>,
    #[cfg(feature = "wpe")]
    pub pending_wpe_buffer: PendingWpeBufferSlot,
    #[cfg_attr(not(feature = "wpe"), allow(dead_code))]
    pub generation: Arc<AtomicU64>,
}

impl FrameSink {
    pub fn submit(&self, frame: DmaBufImage) {
        let mut slot = match self.pending.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        let _evicted = slot.take();
        *slot = Some(frame);
    }

    #[cfg_attr(not(feature = "wpe"), allow(dead_code))]
    pub fn submit_cpu(&self, mut frame: CpuFrame) {
        frame.generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let mut slot = match self.pending_cpu.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        *slot = Some(frame);
    }

    #[cfg_attr(not(feature = "wpe"), allow(dead_code))]
    pub fn submit_cpu_error(&self, error: String) {
        let mut slot = match self.pending_cpu_error.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        *slot = Some(error);
    }
}

impl WpeProducer {
    #[cfg(feature = "wpe")]
    pub fn new(config: WpeProducerConfig) -> Result<Self, crate::WebSurfaceError> {
        Self::new_with_url_schemes(config, std::collections::HashMap::new())
    }

    #[cfg(feature = "wpe")]
    pub fn new_with_url_schemes(
        config: WpeProducerConfig,
        url_schemes: std::collections::HashMap<String, crate::UrlSchemeHandlerFn>,
    ) -> Result<Self, crate::WebSurfaceError> {
        use crate::WebSurfaceError;
        if config.size.width == 0 || config.size.height == 0 {
            return Err(WebSurfaceError::Platform(format!(
                "WPE producer size must be non-zero, got {}x{}",
                config.size.width, config.size.height
            )));
        }
        if unsafe { libc::gettid() != libc::getpid() } {
            return Err(WebSurfaceError::Platform(
                "WPE producers must be constructed on the process main thread".into(),
            ));
        }
        let main_context = glib::MainContext::default();
        let (webview, view) = super::headless::build_producer_view(url_schemes)?;
        let nav_state = std::rc::Rc::new(std::cell::RefCell::new(
            super::navigation::NavState::default(),
        ));
        let web_surface_events =
            std::rc::Rc::new(std::cell::RefCell::new(std::collections::VecDeque::new()));
        super::navigation::install_load_signals(&webview, &nav_state, web_surface_events.clone());
        let web_messages =
            std::rc::Rc::new(std::cell::RefCell::new(std::collections::VecDeque::new()));
        super::script_message::install(&webview, web_messages.clone(), web_surface_events.clone());
        super::ime::install(&webview, nav_state.clone());
        let cursor_shape: std::rc::Rc<std::cell::RefCell<Option<crate::CursorShape>>> =
            std::rc::Rc::new(std::cell::RefCell::new(None));
        super::cursor::install(&webview, &cursor_shape);

        let next_download_id = std::rc::Rc::new(std::cell::Cell::new(0u64));
        if let Some(session) = wpe_webkit::WebViewExt::network_session(&webview) {
            super::downloads::install(
                &session,
                config.data_dir.join("downloads"),
                nav_state.clone(),
                next_download_id.clone(),
            );
        }

        let producer = Self {
            capabilities: super::linux_wpe_capabilities(),
            offset: config.offset,
            pending_frame: Arc::new(Mutex::new(None)),
            pending_cpu_frame: Arc::new(Mutex::new(None)),
            pending_cpu_error: Arc::new(Mutex::new(None)),
            cpu_requested: Arc::new(AtomicBool::new(false)),
            last_preferred_cpu_generation: 0,
            pending_wpe_buffer: Default::default(),
            frame_timeout: config.frame_timeout,
            generation: Arc::new(AtomicU64::new(0)),
            handles: WpeHandles {
                webview,
                view,
                main_context,
            },
            nav_state,
            web_surface_events,
            web_messages,
            cursor_shape,
            next_download_id,
        };
        super::headless::connect_buffer_rendered(&producer.handles.view, producer.frame_sink());
        Ok(producer)
    }

    #[cfg(not(feature = "wpe"))]
    pub fn new(config: WpeProducerConfig) -> Result<Self, crate::WebSurfaceError> {
        if config.size.width == 0 || config.size.height == 0 {
            return Err(crate::WebSurfaceError::Platform(format!(
                "WPE producer size must be non-zero, got {}x{}",
                config.size.width, config.size.height
            )));
        }
        Ok(Self {
            capabilities: super::linux_wpe_capabilities(),
            offset: config.offset,
            pending_frame: Arc::new(Mutex::new(None)),
            pending_cpu_frame: Arc::new(Mutex::new(None)),
            pending_cpu_error: Arc::new(Mutex::new(None)),
            cpu_requested: Arc::new(AtomicBool::new(false)),
            frame_timeout: config.frame_timeout,
            generation: Arc::new(AtomicU64::new(0)),
        })
    }

    pub fn enqueue_dmabuf_frame(&mut self, mut frame: DmaBufImage) -> Result<(), WebSurfaceError> {
        if frame.size.width == 0 || frame.size.height == 0 {
            return Err(WebSurfaceError::Platform(
                "WPE DMABUF frame size must be non-zero".to_string(),
            ));
        }
        if frame.planes().is_empty() {
            return Err(WebSurfaceError::Platform(
                "WPE DMABUF frame did not include any planes".to_string(),
            ));
        }
        frame.set_generation(self.generation.fetch_add(1, Ordering::Relaxed) + 1);
        frame.set_producer_sync(if frame.semaphore_fd().is_some() {
            SyncMechanism::ExplicitExternalSemaphore
        } else {
            SyncMechanism::None
        });
        self.frame_sink().submit(frame);
        Ok(())
    }

    pub(super) fn frame_sink(&self) -> FrameSink {
        FrameSink {
            pending: self.pending_frame.clone(),
            pending_cpu: self.pending_cpu_frame.clone(),
            pending_cpu_error: self.pending_cpu_error.clone(),
            cpu_requested: self.cpu_requested.clone(),
            #[cfg(feature = "wpe")]
            pending_wpe_buffer: self.pending_wpe_buffer.clone(),
            generation: self.generation.clone(),
        }
    }

    #[cfg_attr(not(feature = "wpe"), allow(dead_code))]
    pub(super) fn take_cpu_frame(&mut self) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        if let Some(error) = self
            .pending_cpu_error
            .lock()
            .map_err(|_| WebSurfaceError::Platform("WPE CPU-frame error slot was poisoned".into()))?
            .take()
        {
            return Err(WebSurfaceError::UnsupportedTransfer {
                requested: crate::FrameTransfer::CpuOnly,
                backend: "WPE",
                reason: format!(
                    "the current WPE buffer could not be imported to CPU pixels: {error}"
                ),
            });
        }
        #[cfg(feature = "wpe")]
        if let Some(result) = super::headless::take_retained_buffer_cpu_frame(&self.frame_sink()) {
            let mut frame = result.map_err(|error| WebSurfaceError::UnsupportedTransfer {
                requested: crate::FrameTransfer::CpuOnly,
                backend: "WPE",
                reason: format!(
                    "the current WPE buffer could not be imported to CPU pixels: {error}"
                ),
            })?;
            frame.generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
            return Ok(Some(WebSurfaceFrame::CpuRgba {
                size: frame.size,
                pixels: frame.pixels,
                generation: frame.generation,
            }));
        }
        let frame = self
            .pending_cpu_frame
            .lock()
            .map_err(|_| WebSurfaceError::Platform("WPE CPU-frame slot was poisoned".into()))?
            .take();
        Ok(frame.map(|frame| WebSurfaceFrame::CpuRgba {
            size: frame.size,
            pixels: frame.pixels,
            generation: frame.generation,
        }))
    }

    pub fn try_acquire_frame(&mut self) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        let Some(frame) = self
            .pending_frame
            .lock()
            .map_err(|_| {
                WebSurfaceError::Platform("WPE pending frame mutex was poisoned".to_string())
            })?
            .take()
        else {
            return Ok(None);
        };
        Ok(Some(WebSurfaceFrame::Native(NativeFrame::DmaBufImage(
            frame,
        ))))
    }

    pub fn offset(&self) -> (f32, f32) {
        self.offset
    }
}

#[cfg(feature = "wpe")]
impl WpeProducer {
    pub fn load_html(&self, html: &str, base_uri: Option<&str>) {
        super::navigation::arm_navigation(&self.nav_state);
        wpe_webkit::WebViewExt::load_html(&self.handles.webview, html, base_uri);
    }

    pub fn load_uri(&self, uri: &str) {
        super::navigation::arm_navigation(&self.nav_state);
        wpe_webkit::WebViewExt::load_uri(&self.handles.webview, uri);
    }

    pub fn wait_for_load(
        &self,
        timeout: std::time::Duration,
    ) -> Result<(), crate::WebSurfaceError> {
        super::navigation::wait_for_load(&self.handles.main_context, &self.nav_state, timeout)
    }

    pub fn wait_for_web_message(&self, timeout: std::time::Duration) -> Option<String> {
        let ctx = &self.handles.main_context;
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(m) = pop_legacy_web_message(&self.web_messages, &self.web_surface_events) {
                return Some(m);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            ctx.iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

impl Drop for WpeProducer {
    fn drop(&mut self) {
    }
}

impl WebSurfaceProducer for WpeProducer {
    fn capabilities(&self) -> WebSurfaceCapabilities {
        self.capabilities.clone()
    }

    fn acquire_frame(&mut self) -> Result<WebSurfaceFrame, WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            let deadline = std::time::Instant::now() + self.frame_timeout;
            loop {
                if let Some(frame) = self.try_acquire_frame()? {
                    return Ok(frame);
                }
                if std::time::Instant::now() >= deadline {
                    return Err(WebSurfaceError::NotReady(
                        "no DMABUF frame arrived before frame_timeout",
                    ));
                }
                let _ = self.handles.main_context.iteration(false);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        #[cfg(not(feature = "wpe"))]
        {
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn acquire_frame_with_transfer(
        &mut self,
        transfer: crate::FrameTransfer,
    ) -> Result<WebSurfaceFrame, WebSurfaceError> {
        if transfer != crate::FrameTransfer::CpuOnly {
            return self.acquire_frame();
        }

        #[cfg(feature = "wpe")]
        {
            self.pending_cpu_error
                .lock()
                .map_err(|_| {
                    WebSurfaceError::Platform("WPE CPU-frame error slot was poisoned".into())
                })?
                .take();
            self.cpu_requested.store(true, Ordering::Release);
            let deadline = std::time::Instant::now() + self.frame_timeout;
            loop {
                match self.take_cpu_frame() {
                    Ok(Some(frame)) => {
                        self.cpu_requested.store(false, Ordering::Release);
                        return Ok(frame);
                    },
                    Ok(None) => {},
                    Err(error) => {
                        self.cpu_requested.store(false, Ordering::Release);
                        return Err(error);
                    },
                }
                if std::time::Instant::now() >= deadline {
                    self.cpu_requested.store(false, Ordering::Release);
                    return Err(WebSurfaceError::NotReady(
                        "no CPU-readable WPE buffer arrived before frame_timeout",
                    ));
                }
                let _ = self.handles.main_context.iteration(false);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        #[cfg(not(feature = "wpe"))]
        {
            Err(WebSurfaceError::UnsupportedTransfer {
                requested: transfer,
                backend: "WPE",
                reason: "the `wpe` feature is disabled".into(),
            })
        }
    }

    fn try_acquire_frame(&mut self) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        WpeProducer::try_acquire_frame(self)
    }

    fn try_acquire_frame_with_transfer(
        &mut self,
        transfer: crate::FrameTransfer,
    ) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            match transfer {
                crate::FrameTransfer::GpuOnly => {
                    self.cpu_requested.store(false, Ordering::Release);
                    let _ = self.handles.main_context.iteration(false);
                    WpeProducer::try_acquire_frame(self)
                },
                crate::FrameTransfer::CpuOnly => match self.take_cpu_frame() {
                    Ok(Some(frame)) => {
                        self.cpu_requested.store(false, Ordering::Release);
                        Ok(Some(frame))
                    },
                    Ok(None) => {
                        self.cpu_requested.store(true, Ordering::Release);
                        let _ = self.handles.main_context.iteration(false);
                        match self.take_cpu_frame() {
                            Ok(Some(frame)) => {
                                self.cpu_requested.store(false, Ordering::Release);
                                Ok(Some(frame))
                            },
                            Ok(None) => Ok(None),
                            Err(error) => {
                                self.cpu_requested.store(false, Ordering::Release);
                                Err(error)
                            },
                        }
                    },
                    Err(error) => {
                        self.cpu_requested.store(false, Ordering::Release);
                        Err(error)
                    },
                },
                crate::FrameTransfer::PreferGpu => {
                    self.cpu_requested.store(false, Ordering::Release);
                    let _ = self.handles.main_context.iteration(false);
                    if let Some(frame) = WpeProducer::try_acquire_frame(self)? {
                        return Ok(Some(frame));
                    }
                    let retained = self
                        .pending_wpe_buffer
                        .borrow()
                        .as_ref()
                        .map(|buffer| (buffer.generation, buffer.has_native_frame));
                    let Some((generation, has_native_frame)) = retained else {
                        return Ok(None);
                    };
                    if has_native_frame || generation <= self.last_preferred_cpu_generation {
                        return Ok(None);
                    }
                    match self.take_cpu_frame() {
                        Ok(Some(frame)) => {
                            self.last_preferred_cpu_generation = generation;
                            Ok(Some(frame))
                        },
                        Ok(None) => Ok(None),
                        Err(error) => Err(error),
                    }
                },
            }
        }
        #[cfg(not(feature = "wpe"))]
        {
            Err(WebSurfaceError::UnsupportedTransfer {
                requested: transfer,
                backend: "WPE",
                reason: "the `wpe` feature is disabled".into(),
            })
        }
    }

    fn load_html(&mut self, html: &str) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            WpeProducer::load_html(self, html, None);
            Ok(())
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = html;
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn load_url(&mut self, url: &str) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            WpeProducer::load_uri(self, url);
            Ok(())
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = url;
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn navigate_to_string(
        &mut self,
        html: &str,
        timeout: std::time::Duration,
    ) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            WpeProducer::load_html(self, html, None);
            self.wait_for_load(timeout)
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = (html, timeout);
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn navigate_to_url(
        &mut self,
        url: &str,
        timeout: std::time::Duration,
    ) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            self.load_uri(url);
            self.wait_for_load(timeout)
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = (url, timeout);
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn set_cookie(&mut self, cookie: &crate::Cookie) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            WpeProducer::set_cookie(self, cookie)
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = cookie;
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn resize(&mut self, size: PhysicalSize<u32>) -> Result<(), WebSurfaceError> {
        if size.width == 0 || size.height == 0 {
            return Err(WebSurfaceError::Platform(format!(
                "WPE producer size must be non-zero, got {}x{}",
                size.width, size.height
            )));
        }
        Err(WebSurfaceError::Unsupported(
            "the WPE 2.52 headless backend has a fixed render-target size",
        ))
    }

    fn set_offset(&mut self, x: f32, y: f32) -> Result<(), WebSurfaceError> {
        self.offset = (x, y);
        Ok(())
    }

    fn poll_navigation_event(&mut self) -> Option<crate::NavigationEvent> {
        #[cfg(feature = "wpe")]
        {
            let event = self.nav_state.borrow_mut().events.pop_front()?;
            let mut ordered = self.web_surface_events.borrow_mut();
            if let Some(index) = ordered
                .iter()
                .position(|event| matches!(event, WebSurfaceEvent::Navigation(_)))
            {
                ordered.remove(index);
            }
            Some(event)
        }
        #[cfg(not(feature = "wpe"))]
        {
            None
        }
    }

    fn poll_web_surface_event(&mut self) -> Option<WebSurfaceEvent> {
        #[cfg(feature = "wpe")]
        {
            let event = self.web_surface_events.borrow_mut().pop_front()?;
            match &event {
                WebSurfaceEvent::Navigation(_) => {
                    self.nav_state.borrow_mut().events.pop_front();
                },
                WebSurfaceEvent::WebMessage(_) => {
                    self.web_messages.borrow_mut().pop_front();
                },
                _ => {},
            }
            Some(event)
        }
        #[cfg(not(feature = "wpe"))]
        {
            None
        }
    }

    fn request_script_result(
        &mut self,
        id: WebRequestId,
        script: &str,
    ) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            super::script_message::request_script_result(self, id, script)
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = (id, script);
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn request_cookies_for_url(
        &mut self,
        id: WebRequestId,
        url: &str,
    ) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            WpeProducer::begin_request_cookies_for_url(self, id, url)
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = (id, url);
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn send_keyboard_input(&mut self, event: crate::KeyboardInput) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            super::input::dispatch_keyboard(&self.handles.view, &event);
            Ok(())
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = event;
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn send_mouse_input(&mut self, event: crate::MouseInput) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            super::input::dispatch_mouse(&self.handles.view, &event);
            Ok(())
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = event;
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn send_pointer_input(&mut self, event: crate::PointerInput) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            super::input::dispatch_pointer(&self.handles.view, &event)
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = event;
            Err(WebSurfaceError::Unsupported(
                "WpeProducer compiled without `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn post_web_message(&mut self, message: &str) -> Result<(), WebSurfaceError> {
        #[cfg(feature = "wpe")]
        {
            let escaped = super::script_message::escape_for_js(message);
            let script = format!(
                "window.chrome && window.chrome.webview && \
                 window.chrome.webview.__scryDispatch && \
                 window.chrome.webview.__scryDispatch({escaped});"
            );
            wpe_webkit::WebViewExt::evaluate_javascript(
                &self.handles.webview,
                &script,
                None,
                None,
                None::<&gio::Cancellable>,
                |_| {},
            );
            Ok(())
        }
        #[cfg(not(feature = "wpe"))]
        {
            let _ = message;
            Err(WebSurfaceError::Unsupported(
                "WpeProducer built without the `wpe` feature; rebuild with --features wpe",
            ))
        }
    }

    fn poll_web_message(&mut self) -> Option<String> {
        #[cfg(feature = "wpe")]
        {
            pop_legacy_web_message(&self.web_messages, &self.web_surface_events)
        }
        #[cfg(not(feature = "wpe"))]
        {
            None
        }
    }

    fn poll_cursor_shape(&mut self) -> Option<crate::CursorShape> {
        #[cfg(feature = "wpe")]
        {
            self.cursor_shape.borrow_mut().take()
        }
        #[cfg(not(feature = "wpe"))]
        {
            None
        }
    }
}

#[cfg(all(test, feature = "wpe"))]
mod tests {
    use super::*;

    #[test]
    fn worker_constructor_is_refused_before_webkit_initialization() {
        let message = std::thread::spawn(|| {
            let config = WpeProducerConfig::new(PhysicalSize::new(256, 256), std::env::temp_dir());
            match WpeProducer::new(config) {
                Err(WebSurfaceError::Platform(message)) => message,
                _ => panic!("worker construction must return a typed main-thread refusal"),
            }
        })
        .join()
        .unwrap();
        assert!(message.contains("process main thread"));
    }

    #[test]
    fn legacy_message_pop_removes_its_ordered_mirror() {
        let legacy = std::rc::Rc::new(std::cell::RefCell::new(std::collections::VecDeque::from([
            "page-message".to_owned(),
        ])));
        let ordered =
            std::rc::Rc::new(std::cell::RefCell::new(std::collections::VecDeque::from([
                WebSurfaceEvent::Navigation(crate::NavigationEvent::Starting {
                    url: "https://example.test/".to_owned(),
                }),
                WebSurfaceEvent::WebMessage("page-message".to_owned()),
            ])));

        assert_eq!(
            pop_legacy_web_message(&legacy, &ordered).as_deref(),
            Some("page-message")
        );
        assert!(legacy.borrow().is_empty());
        assert!(matches!(
            ordered.borrow().front(),
            Some(WebSurfaceEvent::Navigation(_))
        ));
        assert_eq!(ordered.borrow().len(), 1);
    }
}

#[cfg(test)]
mod fd_tests {
    use super::*;
    use crate::native_frame::{DmaBufImage, DmaBufPlane, SyncMechanism};
    use std::os::fd::{FromRawFd, OwnedFd};

    fn pipe_fd() -> i32 {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        unsafe { libc::close(fds[1]) };
        fds[0]
    }

    fn fd_open(fd: i32) -> bool {
        unsafe { libc::fcntl(fd, libc::F_GETFD) != -1 }
    }

    fn frame_with_fd(fd: i32) -> DmaBufImage {
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        DmaBufImage::from_owned_buffers(
            dpi::PhysicalSize::new(4, 4),
            wgpu::TextureFormat::Bgra8UnormSrgb,
            0,
            0,
            vec![fd],
            vec![DmaBufPlane::new(0, 0, 16)],
            0,
            SyncMechanism::None,
            None,
        )
        .expect("test fd must be owned")
    }

    #[test]
    fn evicting_stale_frame_closes_its_fds() {
        let _fd_lock = crate::lock_fd_table();
        let sink = FrameSink {
            pending: Arc::new(Mutex::new(None)),
            pending_cpu: Arc::new(Mutex::new(None)),
            pending_cpu_error: Arc::new(Mutex::new(None)),
            cpu_requested: Arc::new(AtomicBool::new(false)),
            #[cfg(feature = "wpe")]
            pending_wpe_buffer: Default::default(),
            generation: Arc::new(AtomicU64::new(0)),
        };
        let stale_fd = pipe_fd();
        sink.submit(frame_with_fd(stale_fd));
        let fresh_fd = pipe_fd();
        sink.submit(frame_with_fd(fresh_fd));
        assert!(
            !fd_open(stale_fd),
            "stale frame's fd must be closed on eviction"
        );
        assert!(fd_open(fresh_fd), "fresh frame's fd must remain open");
    }

    #[cfg(not(feature = "wpe"))]
    #[test]
    fn dropping_producer_closes_unconsumed_fd() {
        let _fd_lock = crate::lock_fd_table();
        use crate::wpe_producer::WpeProducerConfig;
        let leftover_fd = pipe_fd();
        {
            let producer = WpeProducer::new(WpeProducerConfig::new(
                dpi::PhysicalSize::new(8, 8),
                std::env::temp_dir(),
            ))
            .expect("non-wpe stub constructor must succeed");
            *producer.pending_frame.lock().unwrap() = Some(frame_with_fd(leftover_fd));
        }
        assert!(
            !fd_open(leftover_fd),
            "unconsumed frame's fd must be closed when producer drops"
        );
    }
}
