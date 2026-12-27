#![cfg(target_os = "macos")]

use crate::native_frame::sync::InteropSynchronizer;
use crate::native_frame::{ImportedTexture, InteropError, NativeFrame, SyncMechanism};

#[derive(Default)]
pub struct MetalSharedEventSynchronizer;

impl InteropSynchronizer for MetalSharedEventSynchronizer {
    fn producer_complete(
        &self,
        _frame: &NativeFrame,
        mechanism: SyncMechanism,
    ) -> Result<(), InteropError> {
        match mechanism {
            SyncMechanism::None | SyncMechanism::ExplicitMetalEvent => Ok(()),
            other => Err(InteropError::UnsupportedSynchronization(other)),
        }
    }

    fn consumer_ready(
        &self,
        _texture: &ImportedTexture,
        mechanism: SyncMechanism,
    ) -> Result<(), InteropError> {
        match mechanism {
            SyncMechanism::None | SyncMechanism::ExplicitMetalEvent => Ok(()),
            other => Err(InteropError::UnsupportedSynchronization(other)),
        }
    }
}
