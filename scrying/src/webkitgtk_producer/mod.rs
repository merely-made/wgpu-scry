#![cfg(all(target_os = "linux", feature = "webkitgtk-fallback"))]

mod capture;
mod config;
mod cookies;
mod cursor;
mod downloads;
mod helpers;
mod ime;
mod input;
mod input_native;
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

pub use config::WebKitGtkProducerConfig;
pub use producer::WebKitGtkProducer;

pub(crate) fn linux_webkitgtk_capabilities() -> WebSurfaceCapabilities {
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
        reason: "WebKitGTK producer hosts an offscreen WebKitWebView and emits CpuRgba snapshots via webkit_web_view_get_snapshot. Native GPU texture import (DMABUF / wlroots screencopy) is future work; native overlay is structurally out-of-scope for the offscreen-rendering shape.",
        features: gtk_features(),
    }
}

fn gtk_features() -> WebSurfaceFeatureCapabilities {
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
        devtools: CapabilityStatus::Supported,
        downloads: CapabilityStatus::Supported,
        popups: CapabilityStatus::Supported,
        drag_drop: CapabilityStatus::Partial(
            "GTK drag forwarding synthesizes DOM events without a native data payload.",
        ),
        pointer_input: CapabilityStatus::Partial(
            "GTK pointer forwarding falls back to JS synthesis when native dispatch is unavailable.",
        ),
        touch_input: CapabilityStatus::Partial(
            "Touch pointer dispatch falls back to untrusted JavaScript PointerEvents if native GTK dispatch fails.",
        ),
        ime: CapabilityStatus::Partial(
            "GTK exposes host keyboard/commit and caret observability, but does not forward native preedit text.",
        ),
        find_in_page: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        pdf_rendering: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        profile_isolation: CapabilityStatus::Supported,
        process_recovery: CapabilityStatus::Supported,
        accessibility: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        request_filter: CapabilityStatus::Unsupported(UnsupportedReason::PlatformNotImplemented),
        degradation_reasons: vec![
            "the compatibility acquire_frame CPU snapshot pumps GTK; transfer-aware polling is asynchronous",
            "GTK cookie-change events and accessibility-tree export are not exposed by this producer.",
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_matrix_names_gtk_degradations() {
        let caps = linux_webkitgtk_capabilities();
        assert_eq!(caps.features.page_capture, CapabilityStatus::Supported);
        assert_eq!(caps.features.popups, CapabilityStatus::Supported);
        assert!(matches!(
            caps.features.cookies.same_site,
            CapabilityStatus::Unsupported(_)
        ));
        assert!(matches!(
            caps.features.drag_drop,
            CapabilityStatus::Partial(_)
        ));
        assert!(matches!(caps.features.ime, CapabilityStatus::Partial(_)));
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
        assert_eq!(caps.features.process_recovery, CapabilityStatus::Supported);
        assert!(matches!(
            caps.features.accessibility,
            CapabilityStatus::Unsupported(_)
        ));
    }
}
