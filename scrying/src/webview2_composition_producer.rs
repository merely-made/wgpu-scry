mod auth_permissions;
mod browser;
mod callbacks;
mod capture;
mod cookies;
mod downloads;
mod input;
mod navigation;
mod requests;
mod resources;
mod settings;
mod setup;
mod teardown;

pub use setup::CompositionRoot;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON,
    COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED,
    COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED, COREWEBVIEW2_DOWNLOAD_STATE,
    COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED, COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
    COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_UP, COREWEBVIEW2_MOUSE_EVENT_KIND,
    COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS, COREWEBVIEW2_MOVE_FOCUS_REASON,
    COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_CAMERA,
    COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS,
    COREWEBVIEW2_PERMISSION_STATE, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    COREWEBVIEW2_PERMISSION_STATE_DEFAULT, COREWEBVIEW2_PERMISSION_STATE_DENY,
    COREWEBVIEW2_PHYSICAL_KEY_STATUS, COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER,
    COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
    COREWEBVIEW2_PROCESS_FAILED_KIND_UNKNOWN_PROCESS_EXITED, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
    ICoreWebView2, ICoreWebView2_2, ICoreWebView2_4, ICoreWebView2_10, ICoreWebView2_11,
    ICoreWebView2_16, ICoreWebView2_28, ICoreWebView2AcceleratorKeyPressedEventArgs2,
    ICoreWebView2CompositionController, ICoreWebView2Controller, ICoreWebView2Cookie,
    ICoreWebView2CookieManager, ICoreWebView2DownloadOperation, ICoreWebView2Environment,
    ICoreWebView2Environment3, ICoreWebView2Environment6, ICoreWebView2Environment10,
    ICoreWebView2Environment15, ICoreWebView2EnvironmentOptions,
    ICoreWebView2PermissionRequestedEventArgs2,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    BasicAuthenticationRequestedEventHandler, BytesReceivedChangedEventHandler,
    CallDevToolsProtocolMethodCompletedHandler, CoTaskMemPWSTR, ContextMenuRequestedEventHandler,
    CoreWebView2EnvironmentOptions, CreateCoreWebView2CompositionControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    DownloadStartingEventHandler, ExecuteScriptCompletedHandler, FindStartCompletedHandler,
    GetCookiesCompletedHandler, NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
    PrintToPdfStreamCompletedHandler, ProcessFailedEventHandler, SourceChangedEventHandler,
    StateChangedEventHandler, WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
    WebResourceResponseReceivedEventHandler,
};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat};
use windows::UI::Composition::{Compositor, ContainerVisual, Visual};
use windows::Win32::Foundation::{E_POINTER, HGLOBAL, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{CoTaskMemFree, IStream, STREAM_SEEK_SET};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, HCURSOR, IDC_APPSTARTING, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_HELP,
    IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostMessageW, TranslateMessage, WM_CHAR,
    WM_DEADCHAR, WM_IME_CHAR, WM_IME_COMPOSITION, WM_IME_COMPOSITIONFULL, WM_IME_CONTROL,
    WM_IME_ENDCOMPOSITION, WM_IME_KEYDOWN, WM_IME_KEYUP, WM_IME_NOTIFY, WM_IME_REQUEST,
    WM_IME_SELECT, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_SYSCHAR,
    WM_SYSDEADCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows::core::{IInspectable, Interface, PCWSTR, PWSTR};
use windows_numerics::{Vector2, Vector3};

use crate::{
    AcceleratorKeyEvent, AuthChallenge, AuthDisposition, AuthSource, ColorPipeline, Cookie,
    CursorShape, DownloadDecision, DownloadDestinationRequest, DownloadId, FocusReason,
    KeyEventKind, KeyboardInput, MouseEventKind, MouseInput, NavigationEvent, PermissionDecision,
    PermissionKind, PermissionRequest, PhysicalKeyStatus, TextInputRect, TextInputState,
    UrlSchemeHandlerFn, UrlSchemeResponse, WebRequestId, WebSurfaceEvent,
};

use crate::windows_capture::{
    D3D11SharedTextureFactory, WebView2D3D11CaptureFrame, WebView2DxgiSharedHandleFrame,
};
use crate::{
    SystemWebviewBackend, WebSurfaceCapabilities, WebSurfaceError, WebSurfaceFrame, WebSurfaceMode,
};

use callbacks::Callbacks;
use downloads::{DownloadIdAllocator, WebView2DownloadRegistry};

const FIRST_FRAME_NUDGE_LABEL: &str = "WebView2CompositionProducer.first-frame";
const COOKIE_CHANGE_BRIDGE_MESSAGE: &str = "\0scrying:cookie-change";
const CONTEXT_MENU_BRIDGE_PREFIX: &str = "scrying:context-menu:";
const DROP_DETECTED_BRIDGE_PREFIX: &str = "scrying:drop-detected:";
const MEDIA_CAPTURE_BRIDGE_PREFIX: &str = "scrying:media-capture:";
const TEXT_INPUT_BRIDGE_PREFIX: &str = "scrying:text-input:";
const MAX_MESSAGES_PER_PUMP_SLICE: usize = 256;

pub type WebView2CookieChangeHandlerFn = Box<dyn Fn() + Send + Sync + 'static>;
pub type WebView2DownloadHandlerFn =
    Box<dyn Fn(DownloadDestinationRequest) -> DownloadDecision + Send + Sync + 'static>;
pub type WebView2AuthHandlerFn =
    Box<dyn Fn(AuthChallenge) -> AuthDisposition + Send + Sync + 'static>;
pub type WebView2PermissionHandlerFn =
    Box<dyn Fn(PermissionRequest) -> PermissionDecision + Send + Sync + 'static>;

#[derive(Clone, Copy, Debug)]
pub struct WebView2FindOptions {
    pub case_sensitive: bool,
    pub highlight_all_matches: bool,
    pub match_word: bool,
    pub suppress_default_find_dialog: bool,
    pub backwards: bool,
}

impl Default for WebView2FindOptions {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            highlight_all_matches: true,
            match_word: false,
            suppress_default_find_dialog: true,
            backwards: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WebView2FindResult {
    pub matched: bool,
    pub active_match_index: i32,
    pub match_count: i32,
}

#[derive(Clone, Debug)]
pub struct WebView2CompositionConfig {
    pub size: PhysicalSize<u32>,
    pub offset: (f32, f32),
    pub user_data_dir: PathBuf,
    pub download_dir: PathBuf,
    pub non_persistent: bool,
    pub diagnostic_backdrop: Option<(u8, u8, u8)>,
    pub navigation_timeout: Duration,
    pub frame_timeout: Duration,
    fence_synchronizer: Option<Arc<crate::native_frame::Dx12FenceSynchronizer>>,
}

impl WebView2CompositionConfig {
    pub fn new(size: PhysicalSize<u32>, user_data_dir: impl Into<PathBuf>) -> Self {
        let user_data_dir = user_data_dir.into();
        let download_dir = user_data_dir.join("downloads");
        Self {
            size,
            offset: (0.0, 0.0),
            user_data_dir,
            download_dir,
            non_persistent: false,
            diagnostic_backdrop: None,
            navigation_timeout: Duration::from_secs(5),
            frame_timeout: Duration::from_secs(2),
            fence_synchronizer: None,
        }
    }

    pub fn non_persistent(mut self) -> Self {
        self.non_persistent = true;
        self
    }

    pub fn with_offset(mut self, x: f32, y: f32) -> Self {
        self.offset = (x, y);
        self
    }

    pub fn with_diagnostic_backdrop(mut self, rgb: (u8, u8, u8)) -> Self {
        self.diagnostic_backdrop = Some(rgb);
        self
    }

    pub fn with_download_dir(mut self, download_dir: impl Into<PathBuf>) -> Self {
        self.download_dir = download_dir.into();
        self
    }

    pub fn with_dx12_fence_synchronizer(
        mut self,
        synchronizer: Arc<crate::native_frame::Dx12FenceSynchronizer>,
    ) -> Self {
        self.fence_synchronizer = Some(synchronizer);
        self
    }
}

pub struct WebView2CompositionFrame {
    pub frame: WebSurfaceFrame,
    pub content_size: PhysicalSize<u32>,
    pub generation: u64,
    pub resource_is_new: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CaptureMetrics {
    pub samples_received: u64,
    pub samples_consumed: u64,
    pub stale_frames_dropped: u64,
}

pub struct WebView2CompositionProducer {
    #[allow(dead_code)]
    parent_hwnd: HWND,
    size: PhysicalSize<u32>,
    frame_timeout: Duration,
    generation: u64,
    resource_epoch: u64,

    #[allow(dead_code)]
    composition_root: Arc<setup::CompositionRoot>,
    pane_container: ContainerVisual,
    webview_visual: ContainerVisual,

    #[allow(dead_code)]
    environment: ICoreWebView2Environment,
    #[allow(dead_code)]
    composition_controller: ICoreWebView2CompositionController,
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,

    capture_factory: D3D11SharedTextureFactory,
    #[allow(dead_code)]
    fence_synchronizer: Arc<crate::native_frame::Dx12FenceSynchronizer>,
    capture_device: IDirect3DDevice,
    capture_state: Option<CaptureState>,
    capture_samples_received: AtomicU64,
    capture_samples_consumed: AtomicU64,
    capture_stale_frames_dropped: AtomicU64,
    pending_snapshot: Option<(IStream, mpsc::Receiver<windows::core::Result<()>>)>,

    callbacks: Callbacks,
    cursor_queue: Arc<Mutex<VecDeque<CursorShape>>>,
    pending_cookies: Arc<Mutex<Option<Vec<Cookie>>>>,
    pending_find: Arc<Mutex<Option<Result<WebView2FindResult, String>>>>,
    pending_pdf: Arc<Mutex<Option<Result<Vec<u8>, String>>>>,
    cookie_change_handler: Arc<Mutex<Option<WebView2CookieChangeHandlerFn>>>,
    download_handler: Arc<Mutex<Option<WebView2DownloadHandlerFn>>>,
    auth_handler: Arc<Mutex<Option<WebView2AuthHandlerFn>>>,
    permission_handler: Arc<Mutex<Option<WebView2PermissionHandlerFn>>>,
    download_registry: Arc<Mutex<WebView2DownloadRegistry>>,
    resource_handlers: Arc<Mutex<HashMap<String, UrlSchemeHandlerFn>>>,
    requests: requests::Requests,
    default_context_menus_enabled: Arc<AtomicBool>,
    nav_starting_token: i64,
    nav_completed_token: i64,
    source_changed_token: i64,
    title_changed_token: i64,
    new_window_requested_token: i64,
    process_failed_token: i64,
    download_starting_token: i64,
    basic_auth_token: i64,
    permission_requested_token: i64,
    context_menu_requested_token: i64,
    web_message_token: i64,
    web_resource_response_received_token: i64,
    web_resource_requested_token: Option<i64>,
    page_starts_token: Option<i64>,
    accelerator_key_pressed_token: i64,
    cursor_changed_token: i64,
}

struct CaptureState {
    #[allow(dead_code)]
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    frame_arrivals: Arc<AtomicU64>,
    frame_arrivals_observed: u64,
    frame_arrived_token: i64,
    first_frame_emitted: bool,
}

impl WebView2CompositionProducer {
    pub fn size(&self) -> PhysicalSize<u32> {
        self.size
    }
}

impl crate::WebSurfaceProducer for WebView2CompositionProducer {
    fn capabilities(&self) -> WebSurfaceCapabilities {
        WebSurfaceCapabilities {
            backend: SystemWebviewBackend::WebView2,
            preferred_mode: WebSurfaceMode::ImportedTexture,
            imported_texture: crate::native_frame::CapabilityStatus::Supported,
            native_child_overlay: crate::native_frame::CapabilityStatus::Supported,
            cpu_snapshot: crate::native_frame::CapabilityStatus::Supported,
            supported_frames: vec![crate::native_frame::NativeFrameKind::Dx12SharedTexture],
            reason: "WebView2 CompositionController visual + Windows.Graphics.Capture + shared D3D11 NT-handle texture imported as Dx12SharedTexture; keyboard/text uses WebView2 CDP Input on the pure visual-hosted path.",
            features: crate::webview2_features_for_producer(),
        }
    }

    fn acquire_frame(&mut self) -> Result<WebSurfaceFrame, WebSurfaceError> {
        let full = self.acquire_full_frame()?;
        Ok(full.frame)
    }

    fn acquire_frame_with_transfer(
        &mut self,
        transfer: crate::FrameTransfer,
    ) -> Result<WebSurfaceFrame, WebSurfaceError> {
        if transfer == crate::FrameTransfer::GpuOnly {
            return match self.acquire_frame() {
                Ok(frame) => Ok(frame),
                Err(WebSurfaceError::NotReady(reason)) if self.capture_state.is_some() => {
                    Err(WebSurfaceError::NotReady(reason))
                },
                Err(WebSurfaceError::Unsupported(_) | WebSurfaceError::Platform(_))
                    if self.capture_state.is_none() =>
                {
                    Err(WebSurfaceError::UnsupportedTransfer {
                        requested: transfer,
                        backend: "WebView2",
                        reason: "the GPU capture route is unavailable".into(),
                    })
                },
                Err(error) => Err(error),
            };
        }
        if transfer == crate::FrameTransfer::PreferGpu {
            match self.acquire_frame() {
                Ok(frame) => return Ok(frame),
                Err(WebSurfaceError::NotReady(reason)) if self.capture_state.is_some() => {
                    return Err(WebSurfaceError::NotReady(reason));
                },
                Err(WebSurfaceError::Unsupported(_) | WebSurfaceError::Platform(_)) => {},
                Err(error) => return Err(error),
            }
        }

        let bytes = self.capture_snapshot_png()?;
        let pixels = image::load_from_memory(&bytes)
            .map_err(|_| WebSurfaceError::Platform("WebView2 PNG snapshot decode failed".into()))?
            .into_rgba8();
        let size = PhysicalSize::new(pixels.width(), pixels.height());
        self.generation = self.generation.saturating_add(1);
        Ok(WebSurfaceFrame::CpuRgba {
            size,
            pixels,
            generation: self.generation,
        })
    }

    fn try_acquire_frame(&mut self) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        WebView2CompositionProducer::try_acquire_frame(self).map(|frame| frame.map(|f| f.frame))
    }

    fn try_acquire_frame_with_transfer(
        &mut self,
        transfer: crate::FrameTransfer,
    ) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        let cpu_snapshot = |producer: &mut WebView2CompositionProducer| {
            if let Some(bytes) = producer.poll_snapshot_png()? {
                let pixels = image::load_from_memory(&bytes)
                    .map_err(|_| {
                        WebSurfaceError::Platform("WebView2 PNG snapshot decode failed".into())
                    })?
                    .into_rgba8();
                let size = PhysicalSize::new(pixels.width(), pixels.height());
                producer.generation = producer.generation.saturating_add(1);
                return Ok(Some(WebSurfaceFrame::CpuRgba {
                    size,
                    pixels,
                    generation: producer.generation,
                }));
            }
            producer.request_snapshot_png()?;
            Ok(None)
        };
        match transfer {
            crate::FrameTransfer::CpuOnly => cpu_snapshot(self),
            crate::FrameTransfer::GpuOnly => {
                match WebView2CompositionProducer::try_acquire_frame(self) {
                    Ok(Some(frame)) => Ok(Some(frame.frame)),
                    Ok(None) => Ok(None),
                    Err(WebSurfaceError::Unsupported(_) | WebSurfaceError::Platform(_))
                        if self.capture_state.is_none() =>
                    {
                        Err(WebSurfaceError::UnsupportedTransfer {
                            requested: transfer,
                            backend: "WebView2",
                            reason: "the GPU capture route is unavailable".into(),
                        })
                    },
                    Err(error) => Err(error),
                }
            },
            crate::FrameTransfer::PreferGpu => {
                match WebView2CompositionProducer::try_acquire_frame(self) {
                    Ok(Some(frame)) => Ok(Some(frame.frame)),
                    Ok(None) if self.capture_state.is_some() => Ok(None),
                    Ok(None) => cpu_snapshot(self),
                    Err(WebSurfaceError::NotReady(_)) => Ok(None),
                    Err(WebSurfaceError::Unsupported(_) | WebSurfaceError::Platform(_)) => {
                        cpu_snapshot(self)
                    },
                    Err(error) => Err(error),
                }
            },
        }
    }

    fn restart_capture_after_stall(&mut self) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::force_restart_capture(self);
        Ok(())
    }

    unsafe fn reparent_to_hwnd(
        &mut self,
        parent_hwnd: *mut std::ffi::c_void,
    ) -> Result<(), WebSurfaceError> {
        unsafe { WebView2CompositionProducer::reparent_to_hwnd(self, parent_hwnd) }
    }

    fn load_html(&mut self, html: &str) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::load_html(self, html)
    }

    fn load_url(&mut self, url: &str) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::load_url(self, url)
    }

    fn navigate_to_string(
        &mut self,
        html: &str,
        timeout: std::time::Duration,
    ) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::navigate_to_string(self, html, timeout)
    }

    fn resize(&mut self, size: PhysicalSize<u32>) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::resize(self, size)
    }

    fn set_offset(&mut self, x: f32, y: f32) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::set_offset(self, x, y)
    }

    fn navigate_to_url(
        &mut self,
        url: &str,
        timeout: std::time::Duration,
    ) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::navigate_to_url(self, url, timeout)
    }

    fn send_mouse_input(&mut self, event: MouseInput) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::send_mouse_input(self, event)
    }

    fn move_focus(&mut self, reason: FocusReason) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::move_focus(self, reason)
    }

    fn send_keyboard_input(&mut self, event: KeyboardInput) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::send_keyboard_input(self, event)
    }

    fn poll_navigation_event(&mut self) -> Option<NavigationEvent> {
        WebView2CompositionProducer::poll_navigation_event(self)
    }

    fn post_web_message(&mut self, message: &str) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::post_web_message(self, message)
    }

    fn poll_web_message(&mut self) -> Option<String> {
        WebView2CompositionProducer::poll_web_message(self)
    }

    fn poll_web_surface_event(&mut self) -> Option<WebSurfaceEvent> {
        WebView2CompositionProducer::poll_web_surface_event(self)
    }

    fn set_request_filter(
        &mut self,
        filter: Option<crate::RequestFilterFn>,
    ) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::set_request_filter(self, filter)
    }

    fn set_cookie(&mut self, cookie: &crate::Cookie) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::set_cookie(self, cookie)
    }

    fn request_cookies_for_url(
        &mut self,
        id: WebRequestId,
        url: &str,
    ) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::request_cookies_for_url(self, id, url)
    }

    fn request_script_result(
        &mut self,
        id: WebRequestId,
        script: &str,
    ) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::request_script_result(self, id, script)
    }

    fn execute_script_with_result(
        &mut self,
        script: &str,
        timeout: std::time::Duration,
    ) -> Result<String, WebSurfaceError> {
        WebView2CompositionProducer::execute_script_with_result(self, script, timeout)
    }

    fn capture_snapshot_png(&mut self) -> Result<Vec<u8>, WebSurfaceError> {
        WebView2CompositionProducer::capture_snapshot_png(self)
    }

    fn reload(&mut self) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::reload(self)
    }

    fn stop(&mut self) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::stop(self)
    }

    fn go_back(&mut self) -> Result<bool, WebSurfaceError> {
        WebView2CompositionProducer::go_back(self)
    }

    fn go_forward(&mut self) -> Result<bool, WebSurfaceError> {
        WebView2CompositionProducer::go_forward(self)
    }

    fn can_go_back(&self) -> bool {
        WebView2CompositionProducer::can_go_back(self)
    }

    fn can_go_forward(&self) -> bool {
        WebView2CompositionProducer::can_go_forward(self)
    }

    fn open_devtools_window(&mut self) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::open_devtools_window(self)
    }

    fn set_visible(&mut self, visible: bool) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::set_visible(self, visible)
    }

    fn apply_settings(
        &mut self,
        settings: &crate::WebSurfaceSettings,
    ) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::apply_settings(self, settings)
    }

    fn poll_cursor_shape(&mut self) -> Option<CursorShape> {
        WebView2CompositionProducer::poll_cursor_shape(self)
    }

    fn send_pointer_input(&mut self, event: crate::PointerInput) -> Result<(), WebSurfaceError> {
        WebView2CompositionProducer::send_pointer_input(self, event)
    }

    fn send_drag_input(&mut self, event: crate::DragInput) -> Result<(), WebSurfaceError> {
        let _ = event;
        Err(WebSurfaceError::Unsupported(
            "WebView2 drag/drop requires the host's OLE IDataObject; use WebView2CompositionProducer::drag_enter, drag_over, drag_leave, and drop_data",
        ))
    }
}

fn add_script_to_execute_on_document_created_blocking(
    webview: &ICoreWebView2,
    script: String,
) -> Result<(), WebSurfaceError> {
    let webview = webview.clone();
    AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            let script = CoTaskMemPWSTR::from(script.as_str());
            webview
                .AddScriptToExecuteOnDocumentCreated(*script.as_ref().as_pcwstr(), &handler)
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(|error_code, _script_id| error_code),
    )
    .map_err(|error| {
        WebSurfaceError::Platform(format!("AddScriptToExecuteOnDocumentCreated: {error}"))
    })
}

fn pump_messages_for(duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        unsafe {
            let mut message = MSG::default();
            let mut drained = 0;
            while drained < MAX_MESSAGES_PER_PUMP_SLICE
                && PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool()
            {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
                drained += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(16));
    }
}

fn pump_until(timeout: Duration, rx: &mpsc::Receiver<()>) -> Result<(), ()> {
    let deadline = Instant::now() + timeout;
    loop {
        if rx.try_recv().is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(());
        }
        unsafe {
            let mut message = MSG::default();
            let mut drained = 0;
            while drained < MAX_MESSAGES_PER_PUMP_SLICE
                && PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool()
            {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
                drained += 1;
                if rx.try_recv().is_ok() {
                    return Ok(());
                }
            }
        }
        std::thread::sleep(Duration::from_millis(16));
    }
}

fn platform<E: std::fmt::Display>(context: &'static str) -> impl FnOnce(E) -> WebSurfaceError {
    move |error| WebSurfaceError::Platform(format!("{context} failed: {error}"))
}

fn stream_to_bytes(stream: &IStream) -> windows::core::Result<Vec<u8>> {
    unsafe { stream.Seek(0, STREAM_SEEK_SET, None)? };
    let mut bytes = Vec::new();
    loop {
        let mut chunk = [0u8; 8192];
        let mut read = 0u32;
        unsafe {
            stream
                .Read(
                    chunk.as_mut_ptr() as *mut std::ffi::c_void,
                    chunk.len() as u32,
                    Some(&mut read),
                )
                .ok()?;
        }
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read as usize]);
    }
    Ok(bytes)
}

unsafe fn read_pwstr_from<F>(read: F) -> String
where
    F: FnOnce(*mut PWSTR) -> windows::core::Result<()>,
{
    let mut value = PWSTR::null();
    if read(&mut value).is_ok() {
        unsafe { consume_pwstr(value) }
    } else {
        String::new()
    }
}

unsafe fn read_bool_from<F>(read: F) -> bool
where
    F: FnOnce(*mut windows::core::BOOL) -> windows::core::Result<()>,
{
    let mut value = windows::core::BOOL::default();
    read(&mut value).is_ok() && value.as_bool()
}

unsafe fn consume_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}
