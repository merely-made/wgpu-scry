#![cfg(all(target_os = "linux", feature = "webkit6"))]

mod capture;
mod capture_readiness;
mod config;
mod cookies;
mod cursor;
mod downloads;
mod helpers;
mod ime;
mod input;
mod navigation;
mod producer;
mod scheme_handler;
mod script_message;
mod trait_impl;

use crate::native_frame::{CapabilityStatus, UnsupportedReason};
use crate::{
    CookieCapabilities, ScriptCapabilities, SystemWebviewBackend, WebSurfaceCapabilities,
    WebSurfaceFeatureCapabilities, WebSurfaceMode,
};

pub use config::WebKit6ProducerConfig;
pub use producer::WebKit6Producer;

pub(crate) fn linux_webkit6_capabilities() -> WebSurfaceCapabilities {
    WebSurfaceCapabilities {
        backend: SystemWebviewBackend::WebKitGtk,
        preferred_mode: WebSurfaceMode::CpuSnapshot,
        imported_texture: CapabilityStatus::Unsupported(
            UnsupportedReason::NativeImportNotYetImplemented,
        ),
        native_child_overlay: CapabilityStatus::Unsupported(
            UnsupportedReason::PlatformNotImplemented,
        ),
        cpu_snapshot: CapabilityStatus::Supported,
        supported_frames: Vec::new(),
        reason: "WebKitGTK 6.0 / GTK 4 producer: hidden gtk4::Window hosting the WebKitWebView, CpuRgba snapshots via webkit_web_view_get_snapshot → gdk::Texture::download, with input, cookie, download, and scheme-handler bridges wired; the capability matrix reports remaining degradations explicitly.",
        features: gtk6_features(),
    }
}

fn gtk6_features() -> WebSurfaceFeatureCapabilities {
    WebSurfaceFeatureCapabilities {
        cookies: CookieCapabilities {
            read: CapabilityStatus::Supported,
            write: CapabilityStatus::Supported,
            delete: CapabilityStatus::Supported,
            change_events: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
            same_site: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
            partitioned: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
            http_only: CapabilityStatus::Supported,
            secure: CapabilityStatus::Supported,
            expires: CapabilityStatus::Supported,
        },
        script: ScriptCapabilities {
            execute: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
            result: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
            exceptions: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
            bounded_blocking: CapabilityStatus::Unsupported(
                UnsupportedReason::PlatformNotImplemented,
            ),
        },
        page_capture: CapabilityStatus::Supported,
        devtools: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        downloads: CapabilityStatus::Supported,
        popups: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        drag_drop: CapabilityStatus::Partial(
            "GTK 4 drag forwarding synthesizes DOM events without a native data payload.",
        ),
        pointer_input: CapabilityStatus::Partial(
            "GTK 4 pointer forwarding is JS-synthesized and may not preserve native event trust or device metadata.",
        ),
        touch_input: CapabilityStatus::Partial(
            "Touch is synthesized as untrusted JavaScript PointerEvents, not native input.",
        ),
        ime: CapabilityStatus::Partial(
            "GTK 4 exposes host keyboard/commit and caret observability, but does not forward native preedit text.",
        ),
        find_in_page: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        pdf_rendering: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        profile_isolation: CapabilityStatus::Supported,
        process_recovery: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        accessibility: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        request_filter: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        degradation_reasons: vec![
            "the compatibility acquire_frame CPU snapshot pumps GTK; transfer-aware polling is asynchronous",
            "GTK 4 cookie-change events, developer tools, and accessibility-tree export are not exposed by this producer.",
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_matrix_names_gtk6_degradations() {
        let caps = linux_webkit6_capabilities();
        assert_eq!(caps.features.page_capture, CapabilityStatus::Supported);
        assert!(matches!(
            caps.features.cookies.partitioned,
            CapabilityStatus::Unsupported(_)
        ));
        assert!(matches!(
            caps.features.drag_drop,
            CapabilityStatus::Partial(_)
        ));
        assert!(matches!(caps.features.ime, CapabilityStatus::Partial(_)));
        assert!(matches!(
            caps.features.devtools,
            CapabilityStatus::Unsupported(_)
        ));
        assert!(matches!(
            caps.features.touch_input,
            CapabilityStatus::Partial(_)
        ));
        assert!(matches!(
            caps.features.find_in_page,
            CapabilityStatus::Unsupported(_)
        ));
        assert!(matches!(
            caps.features.pdf_rendering,
            CapabilityStatus::Unsupported(_)
        ));
        assert_eq!(caps.features.profile_isolation, CapabilityStatus::Supported);
        assert!(matches!(
            caps.features.process_recovery,
            CapabilityStatus::Unsupported(_)
        ));
    }
}
