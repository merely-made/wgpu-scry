#[cfg(feature = "wgpu-30")]
pub extern crate wgpu_30 as wgpu;
#[cfg(feature = "wgpu-30")]
pub extern crate wgpu_hal_30 as wgpu_hal;

#[cfg(all(feature = "wgpu-29", not(feature = "wgpu-30")))]
pub extern crate wgpu_29 as wgpu;
#[cfg(all(feature = "wgpu-29", not(feature = "wgpu-30")))]
pub extern crate wgpu_hal_29 as wgpu_hal;

#[cfg(all(
    feature = "wgpu-28",
    not(feature = "wgpu-29"),
    not(feature = "wgpu-30")
))]
pub extern crate wgpu_28 as wgpu;
#[cfg(all(
    feature = "wgpu-28",
    not(feature = "wgpu-29"),
    not(feature = "wgpu-30")
))]
pub extern crate wgpu_hal_28 as wgpu_hal;

#[cfg(not(any(feature = "wgpu-28", feature = "wgpu-29", feature = "wgpu-30")))]
compile_error!(
    "scrying needs one wgpu version feature: enable `wgpu-30` (default), `wgpu-29`, or `wgpu-28`"
);

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn lock_fd_table() -> std::sync::MutexGuard<'static, ()> {
    static FD_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    FD_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub mod native_frame;
mod request_filter;

#[cfg(any(target_os = "macos", test))]
mod latest_image_sample;

#[cfg(target_os = "macos")]
mod wgpu_compat;

use dpi::PhysicalSize;
use thiserror::Error;

#[cfg(target_os = "windows")]
pub use native_frame::Dx12FenceSynchronizer;
pub use native_frame::{
    CapabilityStatus, DmaBufImage, DmaBufPlane, Dx12SharedTexture, HostWgpuContext, ImportOptions,
    ImportedTexture, InteropBackend, InteropError, MetalTextureRef, NativeFrame, NativeFrameKind,
    ProducerCapabilities, SyncMechanism, TextureImporter, UnsupportedReason, WgpuTextureImporter,
};
pub use request_filter::{PageRequest, RequestDecision, RequestFilterFn, RequestKind};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FrameTransfer {
    #[default]
    PreferGpu,
    GpuOnly,
    CpuOnly,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TransferPath {
    Cpu,
    Gpu,
}

#[cfg(target_os = "linux")]
pub use native_frame::dmabuf::{DmaBufDeviceError, build_dmabuf_capable_device};

#[cfg(target_os = "windows")]
pub mod windows_capture;

#[cfg(target_os = "windows")]
pub mod webview2_composition_producer;

#[cfg(target_os = "windows")]
pub use webview2_composition_producer::{
    CaptureMetrics, CompositionRoot as PlatformCompositionRoot,
    WebView2CompositionConfig as PlatformWebSurfaceConfig,
    WebView2CompositionProducer as PlatformWebSurfaceProducer,
};

#[cfg(target_os = "macos")]
pub mod wkwebview_producer;

#[cfg(target_os = "macos")]
pub use wkwebview_producer::{
    WkWebViewProducer as PlatformWebSurfaceProducer,
    WkWebViewProducerConfig as PlatformWebSurfaceConfig,
};

#[cfg(target_os = "macos")]
pub use wkwebview_producer::{
    CaptureMetrics, CaptureStatus, CookieChangeHandlerFn, WkWebViewProducer,
    WkWebViewProducerConfig,
};

#[cfg(target_os = "linux")]
pub mod wpe_producer;

#[cfg(all(target_os = "linux", feature = "webkitgtk-fallback"))]
pub mod webkitgtk_producer;

#[cfg(all(target_os = "linux", feature = "webkit6"))]
pub mod webkit6_producer;

#[cfg(all(target_os = "linux", feature = "webkit6"))]
pub use webkit6_producer::{
    WebKit6Producer as PlatformWebSurfaceProducer,
    WebKit6ProducerConfig as PlatformWebSurfaceConfig,
};

#[cfg(all(
    target_os = "linux",
    feature = "webkitgtk-fallback",
    not(feature = "webkit6")
))]
pub use webkitgtk_producer::{
    WebKitGtkProducer as PlatformWebSurfaceProducer,
    WebKitGtkProducerConfig as PlatformWebSurfaceConfig,
};

#[cfg(all(
    target_os = "linux",
    not(feature = "webkit6"),
    not(feature = "webkitgtk-fallback")
))]
pub use wpe_producer::{
    WpeProducer as PlatformWebSurfaceProducer, WpeProducerConfig as PlatformWebSurfaceConfig,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum WebSurfaceMode {
    ImportedTexture,
    NativeChildOverlay,
    CpuSnapshot,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SystemWebviewBackend {
    WebView2,
    WkWebView,
    Wpe,
    WebKitGtk,
    Unknown,
}

impl SystemWebviewBackend {
    pub fn detect() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::WebView2
        }
        #[cfg(target_os = "macos")]
        {
            Self::WkWebView
        }
        #[cfg(all(target_os = "linux", feature = "webkit6"))]
        {
            Self::WebKitGtk
        }
        #[cfg(all(
            target_os = "linux",
            feature = "webkitgtk-fallback",
            not(feature = "webkit6")
        ))]
        {
            Self::WebKitGtk
        }
        #[cfg(all(
            target_os = "linux",
            not(feature = "webkit6"),
            not(feature = "webkitgtk-fallback")
        ))]
        {
            Self::Wpe
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            Self::Unknown
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct WebSurfaceCapabilities {
    pub backend: SystemWebviewBackend,
    pub preferred_mode: WebSurfaceMode,
    pub imported_texture: CapabilityStatus,
    pub native_child_overlay: CapabilityStatus,
    pub cpu_snapshot: CapabilityStatus,
    pub supported_frames: Vec<NativeFrameKind>,
    pub reason: &'static str,
    pub features: WebSurfaceFeatureCapabilities,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CookieCapabilities {
    pub read: CapabilityStatus,
    pub write: CapabilityStatus,
    pub delete: CapabilityStatus,
    pub change_events: CapabilityStatus,
    pub same_site: CapabilityStatus,
    pub partitioned: CapabilityStatus,
    pub http_only: CapabilityStatus,
    pub secure: CapabilityStatus,
    pub expires: CapabilityStatus,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ScriptCapabilities {
    pub execute: CapabilityStatus,
    pub result: CapabilityStatus,
    pub exceptions: CapabilityStatus,
    pub bounded_blocking: CapabilityStatus,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct WebSurfaceFeatureCapabilities {
    pub cookies: CookieCapabilities,
    pub script: ScriptCapabilities,
    pub page_capture: CapabilityStatus,
    pub devtools: CapabilityStatus,
    pub downloads: CapabilityStatus,
    pub popups: CapabilityStatus,
    pub drag_drop: CapabilityStatus,
    pub pointer_input: CapabilityStatus,
    pub touch_input: CapabilityStatus,
    pub ime: CapabilityStatus,
    pub find_in_page: CapabilityStatus,
    pub pdf_rendering: CapabilityStatus,
    pub profile_isolation: CapabilityStatus,
    pub process_recovery: CapabilityStatus,
    pub accessibility: CapabilityStatus,
    pub request_filter: CapabilityStatus,
    pub degradation_reasons: Vec<&'static str>,
}

impl WebSurfaceFeatureCapabilities {
    fn unsupported(reason: UnsupportedReason, explanation: &'static str) -> Self {
        let status = || CapabilityStatus::Unsupported(reason.clone());
        Self {
            cookies: CookieCapabilities {
                read: status(),
                write: status(),
                delete: status(),
                change_events: status(),
                same_site: status(),
                partitioned: status(),
                http_only: status(),
                secure: status(),
                expires: status(),
            },
            script: ScriptCapabilities {
                execute: status(),
                result: status(),
                exceptions: status(),
                bounded_blocking: status(),
            },
            page_capture: status(),
            devtools: status(),
            downloads: status(),
            popups: status(),
            drag_drop: status(),
            pointer_input: status(),
            touch_input: status(),
            ime: status(),
            find_in_page: status(),
            pdf_rendering: status(),
            profile_isolation: status(),
            process_recovery: status(),
            accessibility: status(),
            request_filter: status(),
            degradation_reasons: vec![explanation],
        }
    }
}

impl WebSurfaceCapabilities {
    pub fn probe(host: Option<&HostWgpuContext>) -> Self {
        match SystemWebviewBackend::detect() {
            SystemWebviewBackend::WebView2 => probe_webview2(host),
            SystemWebviewBackend::WkWebView => {
                let imported_texture = match host.map(|h| h.backend) {
                    Some(InteropBackend::Metal) => CapabilityStatus::Partial(
                        "requires an explicit successful start_capture or start_capture_async call and Screen Recording permission",
                    ),
                    Some(_) => CapabilityStatus::Unsupported(
                        crate::native_frame::UnsupportedReason::HostBackendMismatch,
                    ),
                    None => CapabilityStatus::Unsupported(
                        crate::native_frame::UnsupportedReason::HostBackendUnavailable,
                    ),
                };
                let features = wkwebview_features();
                Self {
                    backend: SystemWebviewBackend::WkWebView,
                    preferred_mode: WebSurfaceMode::NativeChildOverlay,
                    imported_texture,
                    native_child_overlay: CapabilityStatus::Supported,
                    cpu_snapshot: CapabilityStatus::Supported,
                    supported_frames: vec![NativeFrameKind::MetalTextureRef],
                    reason: "WKWebView producer starts as a NativeChildOverlay. A Metal-backed host may explicitly start ScreenCaptureKit capture; only a successful start changes the live producer capability to ImportedTexture. CpuSnapshot via takeSnapshot: is available independently.",
                    features,
                }
            },
            SystemWebviewBackend::Wpe => {
                #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
                let mut caps = linux_wpe_capabilities();
                if !cfg!(feature = "wpe") {
                    return caps;
                }
                #[cfg(target_os = "linux")]
                match host {
                    Some(host) => {
                        match crate::native_frame::dmabuf::probe_dmabuf_extensions(host) {
                            Ok(()) => {
                                caps.imported_texture = CapabilityStatus::Supported;
                                caps.preferred_mode = WebSurfaceMode::ImportedTexture;
                            },
                            Err(reason) => {
                                caps.imported_texture = CapabilityStatus::Unsupported(reason);
                                caps.preferred_mode = WebSurfaceMode::Unsupported;
                            },
                        }
                    },
                    None => {
                        caps.imported_texture = CapabilityStatus::Unsupported(
                            crate::native_frame::UnsupportedReason::HostBackendUnavailable,
                        );
                        caps.preferred_mode = WebSurfaceMode::Unsupported;
                    },
                }
                caps
            },
            SystemWebviewBackend::WebKitGtk => linux_webkitgtk_capabilities(),
            SystemWebviewBackend::Unknown => Self {
                backend: SystemWebviewBackend::Unknown,
                preferred_mode: WebSurfaceMode::Unsupported,
                imported_texture: CapabilityStatus::Unsupported(
                    crate::native_frame::UnsupportedReason::HostBackendUnavailable,
                ),
                native_child_overlay: CapabilityStatus::Unsupported(
                    crate::native_frame::UnsupportedReason::HostBackendUnavailable,
                ),
                cpu_snapshot: CapabilityStatus::Unsupported(
                    crate::native_frame::UnsupportedReason::HostBackendUnavailable,
                ),
                supported_frames: Vec::new(),
                reason: "No system-webview backend is defined for this platform.",
                features: WebSurfaceFeatureCapabilities::unsupported(
                    UnsupportedReason::HostBackendUnavailable,
                    "No system-webview backend is defined for this platform.",
                ),
            },
        }
    }

    pub fn producer_capabilities(&self) -> ProducerCapabilities {
        ProducerCapabilities {
            supported_frames: self.supported_frames.clone(),
        }
    }
}

#[cfg(target_os = "linux")]
fn linux_wpe_capabilities() -> WebSurfaceCapabilities {
    wpe_producer::linux_wpe_capabilities()
}

#[cfg(not(target_os = "linux"))]
fn linux_wpe_capabilities() -> WebSurfaceCapabilities {
    WebSurfaceCapabilities {
        backend: SystemWebviewBackend::Wpe,
        preferred_mode: WebSurfaceMode::Unsupported,
        imported_texture: CapabilityStatus::Unsupported(
            crate::native_frame::UnsupportedReason::PlatformNotImplemented,
        ),
        native_child_overlay: CapabilityStatus::Unsupported(
            crate::native_frame::UnsupportedReason::PlatformNotImplemented,
        ),
        cpu_snapshot: CapabilityStatus::Unsupported(
            crate::native_frame::UnsupportedReason::PlatformNotImplemented,
        ),
        supported_frames: Vec::new(),
        reason: "WPE is only available on Linux.",
        features: WebSurfaceFeatureCapabilities::unsupported(
            UnsupportedReason::PlatformNotImplemented,
            "WPE is only available on Linux.",
        ),
    }
}

#[cfg(all(target_os = "linux", feature = "webkit6"))]
fn linux_webkitgtk_capabilities() -> WebSurfaceCapabilities {
    webkit6_producer::linux_webkit6_capabilities()
}

#[cfg(all(
    target_os = "linux",
    feature = "webkitgtk-fallback",
    not(feature = "webkit6")
))]
fn linux_webkitgtk_capabilities() -> WebSurfaceCapabilities {
    webkitgtk_producer::linux_webkitgtk_capabilities()
}

#[cfg(not(all(
    target_os = "linux",
    any(feature = "webkit6", feature = "webkitgtk-fallback")
)))]
fn linux_webkitgtk_capabilities() -> WebSurfaceCapabilities {
    WebSurfaceCapabilities {
        backend: SystemWebviewBackend::WebKitGtk,
        preferred_mode: WebSurfaceMode::Unsupported,
        imported_texture: CapabilityStatus::Unsupported(
            crate::native_frame::UnsupportedReason::PlatformNotImplemented,
        ),
        native_child_overlay: CapabilityStatus::Unsupported(
            crate::native_frame::UnsupportedReason::PlatformNotImplemented,
        ),
        cpu_snapshot: CapabilityStatus::Unsupported(
            crate::native_frame::UnsupportedReason::PlatformNotImplemented,
        ),
        supported_frames: Vec::new(),
        reason: "WebKitGTK producer is only available on Linux with the `webkitgtk-fallback` (GTK 3 / WebKitGTK 4.1) or `webkit6` (GTK 4 / WebKitGTK 6.0) feature enabled.",
        features: WebSurfaceFeatureCapabilities::unsupported(
            UnsupportedReason::PlatformNotImplemented,
            "WebKitGTK producer is unavailable because its Linux feature is disabled.",
        ),
    }
}

fn webview2_features(imported_texture: &CapabilityStatus) -> WebSurfaceFeatureCapabilities {
    let host_reason = if *imported_texture == CapabilityStatus::Supported {
        None
    } else {
        Some("WebView2 imported frames require a D3D12 host device; overlay remains available.")
    };
    let mut degradation_reasons = vec![
        "WebView2 cookie enumeration does not round-trip SameSite or Partitioned attributes.",
        "WebView2 surfaces script execution failures as WebSurfaceError text; structured JavaScript exception fields are not preserved.",
        "WebView2 drag forwarding is exposed through concrete IDataObject methods, not the portable trait method.",
        "WebView2 accessibility-tree export is not exposed by this producer.",
        "The WebView2 request filter does not see web sockets or a shared worker's own requests.",
    ];
    if let Some(reason) = host_reason {
        degradation_reasons.push(reason);
    }
    WebSurfaceFeatureCapabilities {
        cookies: CookieCapabilities {
            read: CapabilityStatus::Supported,
            write: CapabilityStatus::Supported,
            delete: CapabilityStatus::Supported,
            change_events: CapabilityStatus::Supported,
            same_site: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
            partitioned: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
            http_only: CapabilityStatus::Supported,
            secure: CapabilityStatus::Supported,
            expires: CapabilityStatus::Supported,
        },
        script: ScriptCapabilities {
            execute: CapabilityStatus::Supported,
            result: CapabilityStatus::Supported,
            exceptions: CapabilityStatus::Partial(
                "Execution failures surface as WebSurfaceError text; structured JavaScript exception fields are not preserved.",
            ),
            bounded_blocking: CapabilityStatus::Supported,
        },
        page_capture: CapabilityStatus::Supported,
        devtools: CapabilityStatus::Supported,
        downloads: CapabilityStatus::Supported,
        popups: CapabilityStatus::Supported,
        drag_drop: CapabilityStatus::Partial(
            "Use WebView2CompositionProducer::drag_enter/drag_over/drag_leave/drop_data with an IDataObject.",
        ),
        pointer_input: CapabilityStatus::Supported,
        touch_input: CapabilityStatus::Partial(
            "SendPointerInput accepts native touch events, but the headed runtime probe observed no DOM pointerdown; pointerup arrived with a different pointer id.",
        ),
        ime: CapabilityStatus::Partial(
            "WebView2 forwards keyboard and IME messages, but native OS IME ownership remains with the host.",
        ),
        find_in_page: CapabilityStatus::Supported,
        pdf_rendering: CapabilityStatus::Supported,
        profile_isolation: CapabilityStatus::Supported,
        process_recovery: CapabilityStatus::Supported,
        accessibility: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        request_filter: CapabilityStatus::Partial(
            "WebView2 opens web sockets without asking the host, and asking about a shared worker's own requests stops the worker on later pages.",
        ),
        degradation_reasons,
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn webview2_features_for_producer() -> WebSurfaceFeatureCapabilities {
    webview2_features(&CapabilityStatus::Supported)
}

fn wkwebview_features() -> WebSurfaceFeatureCapabilities {
    let degradation_reasons = vec![
        "WKWebView cookie setters and reads do not round-trip SameSite or Partitioned attributes.",
        "WKHTTPCookieStore exposes all-cookie reads but not an exact URL-scoped query; the portable URL request is refused because host-only matching cannot be reconstructed safely.",
        "WKWebView script results complete asynchronously; JavaScript exception details are reduced to NSError text.",
        "WKWebView capture-mode drag forwarding cannot synthesize NSDraggingInfo; overlay drags remain native.",
        "WKWebView maps touch and pen input to mouse events, dropping pointer identity, pressure, and tilt.",
        "WKWebView exposes inspector attachment through setInspectable, but cannot open Safari Web Inspector programmatically.",
        "WKWebView accessibility-tree export is not exposed by this producer.",
    ];
    WebSurfaceFeatureCapabilities {
        cookies: CookieCapabilities {
            read: CapabilityStatus::Supported,
            write: CapabilityStatus::Supported,
            delete: CapabilityStatus::Supported,
            change_events: CapabilityStatus::Supported,
            same_site: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
            partitioned: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
            http_only: CapabilityStatus::Supported,
            secure: CapabilityStatus::Supported,
            expires: CapabilityStatus::Supported,
        },
        script: ScriptCapabilities {
            execute: CapabilityStatus::Supported,
            result: CapabilityStatus::Supported,
            exceptions: CapabilityStatus::Partial(
                "JavaScript exception details are reduced to NSError text.",
            ),
            bounded_blocking: CapabilityStatus::Unsupported(
                UnsupportedReason::PlatformNotImplemented,
            ),
        },
        page_capture: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        devtools: CapabilityStatus::Partial("Safari Web Inspector must attach externally."),
        downloads: CapabilityStatus::Supported,
        popups: CapabilityStatus::Supported,
        drag_drop: CapabilityStatus::Partial("Capture-mode host drag payloads are unavailable."),
        pointer_input: CapabilityStatus::Partial(
            "Touch and pen metadata are reduced to mouse events.",
        ),
        touch_input: CapabilityStatus::Partial(
            "WKWebView touch pointer input is synthesized as mouse input; pointer identity and touch-specific DOM behavior are not preserved.",
        ),
        ime: CapabilityStatus::Supported,
        find_in_page: CapabilityStatus::Supported,
        pdf_rendering: CapabilityStatus::Supported,
        profile_isolation: CapabilityStatus::Supported,
        process_recovery: CapabilityStatus::Supported,
        accessibility: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        request_filter: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        degradation_reasons,
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn wkwebview_features_for_producer() -> WebSurfaceFeatureCapabilities {
    wkwebview_features()
}

fn probe_webview2(host: Option<&HostWgpuContext>) -> WebSurfaceCapabilities {
    let imported_texture = match host.map(|host| host.backend) {
        Some(InteropBackend::Dx12) => CapabilityStatus::Supported,
        Some(_) => CapabilityStatus::Unsupported(
            crate::native_frame::UnsupportedReason::HostBackendMismatch,
        ),
        None => CapabilityStatus::Unsupported(
            crate::native_frame::UnsupportedReason::HostBackendUnavailable,
        ),
    };

    let preferred_mode = if imported_texture == CapabilityStatus::Supported {
        WebSurfaceMode::ImportedTexture
    } else {
        WebSurfaceMode::NativeChildOverlay
    };
    let features = webview2_features(&imported_texture);

    WebSurfaceCapabilities {
        backend: SystemWebviewBackend::WebView2,
        preferred_mode,
        imported_texture,
        native_child_overlay: CapabilityStatus::Supported,
        cpu_snapshot: CapabilityStatus::Supported,
        supported_frames: vec![NativeFrameKind::Dx12SharedTexture],
        reason: "Windows target path is WebView2 CompositionController visual capture into a D3D texture, then Dx12SharedTexture import. Pure visual hosting uses WebView2 CDP Input for keyboard/text; native OS IME ownership remains host-driven.",
        features,
    }
}

#[non_exhaustive]
pub enum WebSurfaceFrame {
    Native(NativeFrame),
    CpuRgba {
        size: PhysicalSize<u32>,
        pixels: image::RgbaImage,
        generation: u64,
    },
    PngSnapshot {
        size: PhysicalSize<u32>,
        bytes: Vec<u8>,
        generation: u64,
    },
    OverlayOnly,
}

impl WebSurfaceFrame {
    pub fn mode(&self) -> WebSurfaceMode {
        match self {
            Self::Native(_) => WebSurfaceMode::ImportedTexture,
            Self::CpuRgba { .. } | Self::PngSnapshot { .. } => WebSurfaceMode::CpuSnapshot,
            Self::OverlayOnly => WebSurfaceMode::NativeChildOverlay,
        }
    }
}

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum WebSurfaceError {
    #[error("web surface mode is unsupported: {0}")]
    Unsupported(&'static str),
    #[error("requested {requested:?} frame transfer is unsupported by {backend}: {reason}")]
    UnsupportedTransfer {
        requested: FrameTransfer,
        backend: &'static str,
        reason: String,
    },
    #[error("frame is not ready yet: {0}")]
    NotReady(&'static str),
    #[error(transparent)]
    Interop(#[from] InteropError),
    #[error("native host migration is indeterminate: {0}")]
    HostMigrationIndeterminate(String),
    #[error("platform capture failed: {0}")]
    Platform(String),
}

#[derive(Clone, Debug)]
pub struct UrlSchemeResponse {
    pub mime_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

impl UrlSchemeResponse {
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

pub type UrlSchemeHandlerFn =
    std::sync::Arc<dyn Fn(&str) -> UrlSchemeResponse + Send + Sync + 'static>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhysicalKeyStatus {
    pub repeat_count: u32,
    pub scan_code: u32,
    pub is_extended_key: bool,
    pub is_menu_key_down: bool,
    pub was_key_down: bool,
    pub is_key_released: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcceleratorKeyEvent {
    pub kind: KeyEventKind,
    pub is_system_key: bool,
    pub virtual_key_code: u32,
    pub key_event_lparam: i32,
    pub physical_key_status: PhysicalKeyStatus,
    pub browser_accelerator_key_enabled: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextInputRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextInputState {
    pub element_kind: String,
    pub input_type: String,
    pub input_mode: String,
    pub autocomplete: String,
    pub is_multiline: bool,
    pub is_password: bool,
    pub selection_start: u32,
    pub selection_end: u32,
    pub caret_rect: TextInputRect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputPurpose {
    Text,
    Search,
    Email,
    Url,
    Tel,
    Numeric,
    Decimal,
    Password,
    OneTimeCode,
    Disabled,
}

impl TextInputState {
    pub fn purpose(&self) -> InputPurpose {
        let autocomplete = self.autocomplete.as_str();
        if self.is_password || autocomplete.contains("password") {
            return InputPurpose::Password;
        }
        if autocomplete == "one-time-code" {
            return InputPurpose::OneTimeCode;
        }
        match self.input_mode.as_str() {
            "none" => return InputPurpose::Disabled,
            "tel" => return InputPurpose::Tel,
            "email" => return InputPurpose::Email,
            "url" => return InputPurpose::Url,
            "search" => return InputPurpose::Search,
            "numeric" => return InputPurpose::Numeric,
            "decimal" => return InputPurpose::Decimal,
            "text" => return InputPurpose::Text,
            _ => {},
        }
        match self.input_type.as_str() {
            "search" => InputPurpose::Search,
            "email" => InputPurpose::Email,
            "url" => InputPurpose::Url,
            "tel" => InputPurpose::Tel,
            "number" => InputPurpose::Decimal,
            _ => InputPurpose::Text,
        }
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum NavigationEvent {
    Starting { url: String },
    AddressChanged { url: String },
    Completed { url: String, success: bool },
    TitleChanged { title: String },
    NewWindowRequested { url: String },
    ContentProcessTerminated,
    AuthChallenged {
        url: String,
        host: String,
        auth_method: String,
        source: AuthSource,
    },
    DownloadStarted {
        id: DownloadId,
        url: String,
        suggested_filename: String,
        destination_path: std::path::PathBuf,
        total_bytes_expected: Option<u64>,
    },
    DownloadProgress {
        id: DownloadId,
        bytes_received: u64,
        total_bytes_expected: Option<u64>,
    },
    DownloadFinished {
        id: DownloadId,
        destination_path: std::path::PathBuf,
        error: Option<String>,
    },
    DownloadCancelled {
        id: DownloadId,
        destination_path: std::path::PathBuf,
        resume_data: Option<Vec<u8>>,
    },
    DropDetected {
        x: f64,
        y: f64,
        file_count: u32,
        primary_url: Option<String>,
    },
    MediaCaptureStateChanged {
        audio_active_tracks: u32,
        video_active_tracks: u32,
    },
    ContextMenuRequested {
        page_url: String,
        x: f64,
        y: f64,
        link_url: Option<String>,
        image_url: Option<String>,
    },
    AcceleratorKeyPressed { event: AcceleratorKeyEvent },
    TextInputFocused { state: TextInputState },
    TextInputChanged { state: TextInputState },
    TextInputBlurred,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct DownloadId(pub u64);

#[derive(Clone, Debug)]
pub struct DownloadDestinationRequest {
    pub id: DownloadId,
    pub url: String,
    pub suggested_filename: String,
    pub mime_type: String,
    pub total_bytes_expected: Option<u64>,
}

#[derive(Clone, Debug)]
pub enum DownloadDecision {
    AcceptAt(std::path::PathBuf),
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuthSource {
    Page,
    Download,
}

#[derive(Clone, Debug)]
pub struct AuthChallenge {
    pub url: String,
    pub host: String,
    pub auth_method: String,
    pub realm: String,
    pub source: AuthSource,
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum AuthDisposition {
    PerformDefault,
    Cancel,
    RejectProtectionSpace,
    UseCredential { username: String, password: String },
}

#[derive(Clone, Debug)]
pub struct PermissionRequest {
    pub origin: String,
    pub frame_url: String,
    pub kind: PermissionKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum PermissionKind {
    Camera,
    Microphone,
    CameraAndMicrophone,
    DeviceOrientation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum PermissionDecision {
    Grant,
    Deny,
    Prompt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

#[derive(Clone, Debug)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub expires_at: Option<f64>,
    pub is_secure: bool,
    pub is_http_only: bool,
    pub same_site: Option<SameSite>,
    pub partitioned: bool,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct WebRequestId(u64);

impl WebRequestId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum WebSurfaceEvent {
    Navigation(NavigationEvent),
    WebMessage(String),
    ScriptCompleted {
        id: WebRequestId,
        result: Result<String, String>,
    },
    CookiesCompleted {
        id: WebRequestId,
        result: Result<Vec<Cookie>, String>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum FocusReason {
    Programmatic,
    Next,
    Previous,
}

#[derive(Clone, Copy, Debug)]
pub struct MouseInput {
    pub kind: MouseEventKind,
    pub virtual_keys: MouseVirtualKeys,
    pub mouse_data: i32,
    pub point: (i32, i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum MouseEventKind {
    LeftButtonDown,
    LeftButtonUp,
    LeftButtonDoubleClick,
    MiddleButtonDown,
    MiddleButtonUp,
    MiddleButtonDoubleClick,
    RightButtonDown,
    RightButtonUp,
    RightButtonDoubleClick,
    XButtonDown,
    XButtonUp,
    XButtonDoubleClick,
    Move,
    Wheel,
    HorizontalWheel,
    Leave,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MouseVirtualKeys {
    pub control: bool,
    pub shift: bool,
    pub left_button: bool,
    pub middle_button: bool,
    pub right_button: bool,
    pub x_button1: bool,
    pub x_button2: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct PointerInput {
    pub kind: PointerEventKind,
    pub device: PointerDevice,
    pub pointer_id: u32,
    pub point: (i32, i32),
    pub pressure: f32,
    pub tilt: (f32, f32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum PointerEventKind {
    Activate,
    Down,
    Enter,
    Leave,
    Up,
    Update,
    CaptureChanged,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum PointerDevice {
    Touch,
    Pen,
    Mouse,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum CursorShape {
    Default,
    Pointer,
    Text,
    Wait,
    Crosshair,
    Move,
    NotAllowed,
    Help,
    Progress,
    ResizeNs,
    ResizeEw,
    ResizeNeSw,
    ResizeNwSe,
    ResizeAll,
    Grab,
    Grabbing,
    ZoomIn,
    ZoomOut,
    Custom(String),
}

#[derive(Clone, Debug)]
pub struct KeyboardInput {
    pub kind: KeyEventKind,
    pub virtual_key_code: u32,
    pub characters: String,
    pub characters_ignoring_modifiers: String,
    pub modifiers: KeyModifierFlags,
    pub is_repeat: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum KeyEventKind {
    Down,
    Up,
    ModifiersChanged,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct KeyModifierFlags {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
    pub caps_lock: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct DragInput {
    pub kind: DragEventKind,
    pub virtual_keys: MouseVirtualKeys,
    pub point: (i32, i32),
    pub allowed_effects: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DragEventKind {
    Enter,
    Over,
    Leave,
    Drop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColorPipeline {
    #[default]
    Srgb,
    DisplayP3,
    Hdr16f,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InactiveSchedulingPolicy {
    Suspend,
    Throttle,
    None,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebSurfaceSettings {
    pub zoom_factor: Option<f64>,
    pub user_agent: Option<String>,
    pub devtools_enabled: Option<bool>,
    pub javascript_enabled: Option<bool>,
    pub default_context_menus_enabled: Option<bool>,
    pub builtin_accelerator_keys_enabled: Option<bool>,
    pub inactive_scheduling_policy: Option<InactiveSchedulingPolicy>,
}

pub trait WebSurfaceProducer {
    fn capabilities(&self) -> WebSurfaceCapabilities;

    fn mode(&self) -> WebSurfaceMode {
        self.capabilities().preferred_mode
    }

    fn acquire_frame(&mut self) -> Result<WebSurfaceFrame, WebSurfaceError>;

    fn acquire_frame_with_transfer(
        &mut self,
        transfer: FrameTransfer,
    ) -> Result<WebSurfaceFrame, WebSurfaceError> {
        let frame = self.acquire_frame()?;
        let supported = match transfer {
            FrameTransfer::PreferGpu => !matches!(&frame, WebSurfaceFrame::OverlayOnly),
            FrameTransfer::GpuOnly => matches!(&frame, WebSurfaceFrame::Native(_)),
            FrameTransfer::CpuOnly => matches!(
                &frame,
                WebSurfaceFrame::CpuRgba { .. } | WebSurfaceFrame::PngSnapshot { .. }
            ),
        };
        if supported {
            Ok(frame)
        } else {
            Err(WebSurfaceError::UnsupportedTransfer {
                requested: transfer,
                backend: "selected system-webview producer",
                reason: "the acquired frame does not provide the requested transfer path".into(),
            })
        }
    }

    fn try_acquire_frame(&mut self) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        self.acquire_frame().map(Some)
    }

    fn try_acquire_frame_with_transfer(
        &mut self,
        transfer: FrameTransfer,
    ) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        let _ = transfer;
        Err(WebSurfaceError::Unsupported(
            "producer does not provide a nonblocking transfer-policy poll",
        ))
    }

    fn restart_capture_after_stall(&mut self) -> Result<(), WebSurfaceError> {
        Ok(())
    }

    unsafe fn reparent_to_hwnd(
        &mut self,
        parent_hwnd: *mut std::ffi::c_void,
    ) -> Result<(), WebSurfaceError> {
        let _ = parent_hwnd;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::reparent_to_hwnd is only implemented by the Windows WebView2 composition producer",
        ))
    }

    fn load_html(&mut self, html: &str) -> Result<(), WebSurfaceError> {
        let _ = html;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::load_html is not implemented for this platform",
        ))
    }

    fn load_url(&mut self, url: &str) -> Result<(), WebSurfaceError> {
        let _ = url;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::load_url is not implemented for this platform",
        ))
    }

    fn navigate_to_string(
        &mut self,
        html: &str,
        timeout: std::time::Duration,
    ) -> Result<(), WebSurfaceError> {
        let _ = (html, timeout);
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::navigate_to_string is not implemented for this platform",
        ))
    }

    fn resize(&mut self, size: PhysicalSize<u32>) -> Result<(), WebSurfaceError> {
        let _ = size;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::resize is not implemented for this platform",
        ))
    }

    fn set_offset(&mut self, x: f32, y: f32) -> Result<(), WebSurfaceError> {
        let _ = (x, y);
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::set_offset is not implemented for this platform",
        ))
    }

    fn navigate_to_url(
        &mut self,
        url: &str,
        timeout: std::time::Duration,
    ) -> Result<(), WebSurfaceError> {
        let _ = (url, timeout);
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::navigate_to_url is not implemented for this platform",
        ))
    }

    fn send_mouse_input(&mut self, event: MouseInput) -> Result<(), WebSurfaceError> {
        let _ = event;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::send_mouse_input is not implemented for this platform",
        ))
    }

    fn move_focus(&mut self, reason: FocusReason) -> Result<(), WebSurfaceError> {
        let _ = reason;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::move_focus is not implemented for this platform",
        ))
    }

    fn poll_navigation_event(&mut self) -> Option<NavigationEvent> {
        None
    }

    fn post_web_message(&mut self, message: &str) -> Result<(), WebSurfaceError> {
        let _ = message;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::post_web_message is not implemented for this platform",
        ))
    }

    fn poll_web_message(&mut self) -> Option<String> {
        None
    }

    fn poll_web_surface_event(&mut self) -> Option<WebSurfaceEvent> {
        None
    }

    fn set_request_filter(
        &mut self,
        filter: Option<RequestFilterFn>,
    ) -> Result<(), WebSurfaceError> {
        let _ = filter;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::set_request_filter is not implemented for this platform",
        ))
    }

    fn set_cookie(&mut self, cookie: &Cookie) -> Result<(), WebSurfaceError> {
        let _ = cookie;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::set_cookie is not implemented for this platform",
        ))
    }

    fn request_cookies_for_url(
        &mut self,
        id: WebRequestId,
        url: &str,
    ) -> Result<(), WebSurfaceError> {
        let _ = (id, url);
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::request_cookies_for_url is not implemented for this platform",
        ))
    }

    fn request_script_result(
        &mut self,
        id: WebRequestId,
        script: &str,
    ) -> Result<(), WebSurfaceError> {
        let _ = (id, script);
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::request_script_result is not implemented for this platform",
        ))
    }

    fn execute_script_with_result(
        &mut self,
        script: &str,
        timeout: std::time::Duration,
    ) -> Result<String, WebSurfaceError> {
        let _ = (script, timeout);
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::execute_script_with_result is not implemented for this platform",
        ))
    }

    fn capture_snapshot_png(&mut self) -> Result<Vec<u8>, WebSurfaceError> {
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::capture_snapshot_png is not implemented for this platform",
        ))
    }

    fn send_pointer_input(&mut self, event: PointerInput) -> Result<(), WebSurfaceError> {
        let _ = event;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::send_pointer_input is not implemented for this platform",
        ))
    }

    fn send_keyboard_input(&mut self, event: KeyboardInput) -> Result<(), WebSurfaceError> {
        let _ = event;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::send_keyboard_input is not implemented for this platform",
        ))
    }

    fn send_drag_input(&mut self, event: DragInput) -> Result<(), WebSurfaceError> {
        let _ = event;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::send_drag_input is not implemented for this platform",
        ))
    }

    fn poll_cursor_shape(&mut self) -> Option<CursorShape> {
        None
    }

    fn reload(&mut self) -> Result<(), WebSurfaceError> {
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::reload is not implemented for this platform",
        ))
    }

    fn stop(&mut self) -> Result<(), WebSurfaceError> {
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::stop is not implemented for this platform",
        ))
    }

    fn go_back(&mut self) -> Result<bool, WebSurfaceError> {
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::go_back is not implemented for this platform",
        ))
    }

    fn go_forward(&mut self) -> Result<bool, WebSurfaceError> {
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::go_forward is not implemented for this platform",
        ))
    }

    fn can_go_back(&self) -> bool {
        false
    }

    fn can_go_forward(&self) -> bool {
        false
    }

    fn open_devtools_window(&mut self) -> Result<(), WebSurfaceError> {
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::open_devtools_window is not implemented for this platform",
        ))
    }

    fn set_visible(&mut self, visible: bool) -> Result<(), WebSurfaceError> {
        let _ = visible;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::set_visible is not implemented for this platform",
        ))
    }

    fn apply_settings(&mut self, settings: &WebSurfaceSettings) -> Result<(), WebSurfaceError> {
        let _ = settings;
        Err(WebSurfaceError::Unsupported(
            "WebSurfaceProducer::apply_settings is not implemented for this platform",
        ))
    }
}

#[derive(Clone, Debug)]
pub struct OverlayOnlyProducer {
    capabilities: WebSurfaceCapabilities,
}

impl OverlayOnlyProducer {
    pub fn new(capabilities: WebSurfaceCapabilities) -> Self {
        Self { capabilities }
    }
}

impl WebSurfaceProducer for OverlayOnlyProducer {
    fn capabilities(&self) -> WebSurfaceCapabilities {
        self.capabilities.clone()
    }

    fn acquire_frame(&mut self) -> Result<WebSurfaceFrame, WebSurfaceError> {
        Ok(WebSurfaceFrame::OverlayOnly)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_frame_reports_overlay_mode() {
        assert_eq!(
            WebSurfaceFrame::OverlayOnly.mode(),
            WebSurfaceMode::NativeChildOverlay
        );
    }

    #[test]
    fn unknown_host_on_windows_does_not_promise_imported_texture() {
        let caps = probe_webview2(None);
        assert_eq!(caps.backend, SystemWebviewBackend::WebView2);
        assert_eq!(caps.preferred_mode, WebSurfaceMode::NativeChildOverlay);
        assert_eq!(
            caps.imported_texture,
            CapabilityStatus::Unsupported(
                crate::native_frame::UnsupportedReason::HostBackendUnavailable,
            )
        );
        assert_eq!(caps.features.cookies.read, CapabilityStatus::Supported);
        assert!(matches!(
            caps.features.cookies.same_site,
            CapabilityStatus::Unsupported(_)
        ));
        assert!(matches!(
            caps.features.cookies.partitioned,
            CapabilityStatus::Unsupported(_)
        ));
        assert_eq!(caps.features.script.result, CapabilityStatus::Supported);
        assert!(matches!(
            caps.features.script.exceptions,
            CapabilityStatus::Partial(_)
        ));
        assert_eq!(caps.features.pointer_input, CapabilityStatus::Supported);
        assert!(matches!(
            caps.features.touch_input,
            CapabilityStatus::Partial(_)
        ));
        assert_eq!(caps.features.find_in_page, CapabilityStatus::Supported);
        assert_eq!(caps.features.pdf_rendering, CapabilityStatus::Supported);
        assert_eq!(caps.features.profile_isolation, CapabilityStatus::Supported);
        assert_eq!(caps.features.process_recovery, CapabilityStatus::Supported);
        assert!(matches!(
            caps.features.drag_drop,
            CapabilityStatus::Partial(_)
        ));
        assert!(matches!(
            caps.features.accessibility,
            CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented)
        ));
        assert!(!caps.features.degradation_reasons.is_empty());
    }

    #[test]
    fn default_host_migration_is_explicitly_unsupported() {
        let mut producer = OverlayOnlyProducer::new(probe_webview2(None));
        let result = unsafe { producer.reparent_to_hwnd(0x1234usize as *mut _) };
        assert!(matches!(result, Err(WebSurfaceError::Unsupported(_))));
    }

    #[test]
    fn wkwebview_matrix_reports_async_script_and_remaining_limits() {
        let features = wkwebview_features();
        assert_eq!(features.script.result, CapabilityStatus::Supported);
        assert!(matches!(
            features.script.exceptions,
            CapabilityStatus::Partial(_)
        ));
        assert!(matches!(
            features.script.bounded_blocking,
            CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented)
        ));
        assert!(matches!(features.devtools, CapabilityStatus::Partial(_)));
        assert_eq!(features.downloads, CapabilityStatus::Supported);
        assert!(matches!(features.touch_input, CapabilityStatus::Partial(_)));
        assert_eq!(features.find_in_page, CapabilityStatus::Supported);
        assert_eq!(features.pdf_rendering, CapabilityStatus::Supported);
        assert_eq!(features.profile_isolation, CapabilityStatus::Supported);
        assert_eq!(features.process_recovery, CapabilityStatus::Supported);
        assert!(matches!(
            features.page_capture,
            CapabilityStatus::Unsupported(_)
        ));
    }

    #[test]
    fn indeterminate_host_migration_has_a_distinct_terminal_error() {
        let error = WebSurfaceError::HostMigrationIndeterminate("unknown native host".into());
        assert!(matches!(
            error,
            WebSurfaceError::HostMigrationIndeterminate(_)
        ));
    }
}
