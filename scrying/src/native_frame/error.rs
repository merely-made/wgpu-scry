use thiserror::Error;

use crate::FrameTransfer;
use crate::native_frame::sync::SyncMechanism;

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum UnsupportedReason {
    PlatformNotImplemented,
    HostBackendUnavailable,
    HostBackendMismatch,
    NativeImportNotYetImplemented,
}

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum InteropError {
    #[error("unsupported interop path: {0:?}")]
    Unsupported(UnsupportedReason),

    #[error("requested {requested:?} transfer cannot use this {frame_kind} frame")]
    UnsupportedTransfer {
        requested: FrameTransfer,
        frame_kind: &'static str,
    },

    #[error("backend mismatch: expected {expected}, found {actual}")]
    BackendMismatch {
        expected: &'static str,
        actual: &'static str,
    },

    #[error("invalid frame: {0}")]
    InvalidFrame(&'static str),

    #[error("unsupported synchronization mechanism: {0:?}")]
    UnsupportedSynchronization(SyncMechanism),

    #[error("D3D12 interop failed: {0}")]
    Dx12(String),

    #[error("metal interop failed: {0}")]
    Metal(String),

    #[error("vulkan interop failed: {0}")]
    Vulkan(String),
}
