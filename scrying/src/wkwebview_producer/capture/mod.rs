use std::ptr::NonNull;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use dispatch2::{DispatchQueue, DispatchRetained};
use dpi::PhysicalSize;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString};
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::kCVPixelFormatType_32BGRA;
use objc2_foundation::{NSError, NSObject, NSObjectProtocol};
use objc2_metal::{MTLCommandQueue, MTLDevice, MTLSharedEvent};
use objc2_screen_capture_kit::{
    SCFrameStatus, SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamFrameInfo,
    SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType,
};

use crate::WebSurfaceMode;

use super::producer::WkWebViewProducer;

mod async_start;
mod blocking;

pub(super) struct QueuedSampleBuffer(pub(super) CFRetained<CMSampleBuffer>);
unsafe impl Send for QueuedSampleBuffer {}

pub(super) type LatestSample = Mutex<Option<QueuedSampleBuffer>>;

pub(super) struct OutputDelegateState {
    pub(super) latest: Arc<LatestSample>,
    pub(super) samples_received: Arc<std::sync::atomic::AtomicU64>,
    pub(super) diagnostics: Arc<CaptureDiagnosticsState>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CaptureMetrics {
    pub samples_received: u64,
    pub samples_consumed: u64,
}

#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct CaptureDiagnostics {
    pub no_latest_sample: u64,
    pub sample_without_image_payload: u64,
    pub configuration_revision_pending: u64,
    pub source_dimension_mismatch: u64,
    pub empty_crop: u64,
    pub frame_status_missing: u64,
    pub frame_status_complete: u64,
    pub frame_status_idle: u64,
    pub frame_status_blank: u64,
    pub frame_status_suspended: u64,
    pub frame_status_started: u64,
    pub frame_status_stopped: u64,
    pub frame_status_unknown: u64,
    pub last_frame_status: Option<isize>,
    pub requested_config_revision: u64,
    pub applied_config_revision: u64,
    pub last_source_size: Option<PhysicalSize<u32>>,
    pub last_expected_source_size: Option<PhysicalSize<u32>>,
}

#[derive(Default)]
pub(super) struct CaptureDiagnosticsState {
    no_latest_sample: AtomicU64,
    sample_without_image_payload: AtomicU64,
    configuration_revision_pending: AtomicU64,
    source_dimension_mismatch: AtomicU64,
    empty_crop: AtomicU64,
    frame_status_missing: AtomicU64,
    frame_status_complete: AtomicU64,
    frame_status_idle: AtomicU64,
    frame_status_blank: AtomicU64,
    frame_status_suspended: AtomicU64,
    frame_status_started: AtomicU64,
    frame_status_stopped: AtomicU64,
    frame_status_unknown: AtomicU64,
    last_frame_status: Mutex<Option<isize>>,
    last_source_size: Mutex<Option<PhysicalSize<u32>>>,
    last_expected_source_size: Mutex<Option<PhysicalSize<u32>>>,
}

impl CaptureDiagnosticsState {
    pub(super) fn snapshot(
        &self,
        requested_config_revision: u64,
        applied_config_revision: u64,
    ) -> CaptureDiagnostics {
        use std::sync::atomic::Ordering;

        CaptureDiagnostics {
            no_latest_sample: self.no_latest_sample.load(Ordering::Relaxed),
            sample_without_image_payload: self.sample_without_image_payload.load(Ordering::Relaxed),
            configuration_revision_pending: self
                .configuration_revision_pending
                .load(Ordering::Relaxed),
            source_dimension_mismatch: self.source_dimension_mismatch.load(Ordering::Relaxed),
            empty_crop: self.empty_crop.load(Ordering::Relaxed),
            frame_status_missing: self.frame_status_missing.load(Ordering::Relaxed),
            frame_status_complete: self.frame_status_complete.load(Ordering::Relaxed),
            frame_status_idle: self.frame_status_idle.load(Ordering::Relaxed),
            frame_status_blank: self.frame_status_blank.load(Ordering::Relaxed),
            frame_status_suspended: self.frame_status_suspended.load(Ordering::Relaxed),
            frame_status_started: self.frame_status_started.load(Ordering::Relaxed),
            frame_status_stopped: self.frame_status_stopped.load(Ordering::Relaxed),
            frame_status_unknown: self.frame_status_unknown.load(Ordering::Relaxed),
            last_frame_status: self
                .last_frame_status
                .lock()
                .ok()
                .and_then(|status| *status),
            requested_config_revision,
            applied_config_revision,
            last_source_size: self.last_source_size.lock().ok().and_then(|size| *size),
            last_expected_source_size: self
                .last_expected_source_size
                .lock()
                .ok()
                .and_then(|size| *size),
        }
    }

    pub(super) fn record_source_size(&self, size: PhysicalSize<u32>) {
        if let Ok(mut slot) = self.last_source_size.lock() {
            *slot = Some(size);
        }
        if let Ok(mut slot) = self.last_expected_source_size.lock() {
            *slot = None;
        }
    }

    pub(super) fn record_expected_source_size(&self, size: PhysicalSize<u32>) {
        if let Ok(mut slot) = self.last_expected_source_size.lock() {
            *slot = Some(size);
        }
    }

    pub(super) fn record_frame_status(&self, status: Option<SCFrameStatus>) {
        use std::sync::atomic::Ordering;

        let Some(status) = status else {
            self.frame_status_missing.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if let Ok(mut slot) = self.last_frame_status.lock() {
            *slot = Some(status.0);
        }
        match status {
            SCFrameStatus::Complete => self.frame_status_complete.fetch_add(1, Ordering::Relaxed),
            SCFrameStatus::Idle => self.frame_status_idle.fetch_add(1, Ordering::Relaxed),
            SCFrameStatus::Blank => self.frame_status_blank.fetch_add(1, Ordering::Relaxed),
            SCFrameStatus::Suspended => self.frame_status_suspended.fetch_add(1, Ordering::Relaxed),
            SCFrameStatus::Started => self.frame_status_started.fetch_add(1, Ordering::Relaxed),
            SCFrameStatus::Stopped => self.frame_status_stopped.fetch_add(1, Ordering::Relaxed),
            _ => self.frame_status_unknown.fetch_add(1, Ordering::Relaxed),
        };
    }
}

fn screen_frame_status(sample: &CMSampleBuffer) -> Option<SCFrameStatus> {
    let attachments = unsafe { sample.sample_attachments_array(false) }?;
    type FrameAttachments = CFArray<CFDictionary<CFString, CFNumber>>;
    let attachments: &FrameAttachments = unsafe { attachments.cast_unchecked() };
    let frame_info = attachments.get(0)?;
    let status_key: &CFString =
        unsafe { &*(SCStreamFrameInfoStatus as *const SCStreamFrameInfo).cast::<CFString>() };
    let status = frame_info.get(status_key)?;
    Some(SCFrameStatus(status.as_isize()?))
}

#[derive(Default)]
pub(super) struct CaptureSignal {
    pub(super) result: Option<Result<(), String>>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[ivars = OutputDelegateState]
    pub(super) struct StreamOutputDelegate;

    unsafe impl NSObjectProtocol for StreamOutputDelegate {}

    unsafe impl SCStreamOutput for StreamOutputDelegate {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(
            &self,
            _stream: &SCStream,
            sample_buffer: &CMSampleBuffer,
            r#type: SCStreamOutputType,
        ) {
            if r#type != SCStreamOutputType::Screen {
                return;
            }
            let state = self.ivars();
            state
                .samples_received
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            state
                .diagnostics
                .record_frame_status(screen_frame_status(sample_buffer));
            let image = unsafe { sample_buffer.image_buffer() }.map(|_| {
                let retained = unsafe { CFRetained::retain(NonNull::from(sample_buffer)) };
                QueuedSampleBuffer(retained)
            });
            if image.is_none() {
                state
                    .diagnostics
                    .sample_without_image_payload
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            crate::latest_image_sample::update_latest_image(&state.latest, image);
        }
    }
);

impl StreamOutputDelegate {
    pub(super) fn new(
        latest: Arc<LatestSample>,
        samples_received: Arc<std::sync::atomic::AtomicU64>,
        diagnostics: Arc<CaptureDiagnosticsState>,
    ) -> Retained<Self> {
        let this = Self::alloc().set_ivars(OutputDelegateState {
            latest,
            samples_received,
            diagnostics,
        });
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    #[unsafe(super = NSObject)]
    #[ivars = Arc<Mutex<Option<String>>>]
    pub(super) struct StreamErrorDelegate;

    unsafe impl NSObjectProtocol for StreamErrorDelegate {}

    unsafe impl SCStreamDelegate for StreamErrorDelegate {
        #[unsafe(method(stream:didStopWithError:))]
        fn did_stop(&self, _stream: &SCStream, error: &NSError) {
            if let Ok(mut slot) = self.ivars().lock() {
                *slot = Some(error.localizedDescription().to_string());
            }
        }
    }
);

impl StreamErrorDelegate {
    pub(super) fn new(error_slot: Arc<Mutex<Option<String>>>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(error_slot);
        unsafe { msg_send![super(this), init] }
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum CaptureStatus {
    Idle,
    Starting,
    Live,
    Failed(String),
}

pub(super) enum PendingCaptureSlot {
    Idle,
    Starting,
    Ready(CaptureStateForMainThread),
    Failed(String),
}

pub(super) struct CaptureStateForMainThread(pub(super) CaptureState);
unsafe impl Send for CaptureStateForMainThread {}

pub(super) struct AsyncMetalResources {
    pub(super) metal_device: Retained<ProtocolObject<dyn MTLDevice>>,
    pub(super) command_queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pub(super) shared_event: Retained<ProtocolObject<dyn MTLSharedEvent>>,
}
unsafe impl Send for AsyncMetalResources {}

pub(super) struct CaptureStartResources(pub(super) InProgressCaptureState);
unsafe impl Send for CaptureStartResources {}

pub(super) struct InProgressCaptureState {
    pub(super) metal_device: Retained<ProtocolObject<dyn MTLDevice>>,
    pub(super) command_queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pub(super) stream: Retained<SCStream>,
    pub(super) output: Retained<StreamOutputDelegate>,
    pub(super) error_delegate: Retained<StreamErrorDelegate>,
    pub(super) sample_queue: DispatchRetained<DispatchQueue>,
    pub(super) latest: Arc<LatestSample>,
    pub(super) stream_error: Arc<Mutex<Option<String>>>,
    pub(super) samples_received: Arc<AtomicU64>,
    pub(super) samples_consumed: Arc<AtomicU64>,
    pub(super) diagnostics: Arc<CaptureDiagnosticsState>,
    pub(super) config_revision: Arc<AtomicU64>,
    pub(super) applied_config_revision: Arc<AtomicU64>,
    pub(super) configuration_error: Arc<Mutex<Option<ConfigurationFailure>>>,
    pub(super) shared_event: Retained<ProtocolObject<dyn MTLSharedEvent>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ConfigurationFailure {
    pub(super) revision: u64,
    pub(super) message: String,
}

pub(super) fn complete_configuration_update(
    requested: &AtomicU64,
    applied: &AtomicU64,
    failure: &Mutex<Option<ConfigurationFailure>>,
    revision: u64,
    error: Option<String>,
) {
    use std::sync::atomic::Ordering;

    if requested.load(Ordering::Acquire) != revision {
        return;
    }

    if let Some(message) = error {
        if let Ok(mut slot) = failure.lock() {
            *slot = Some(ConfigurationFailure { revision, message });
        }
        return;
    }

    applied.fetch_max(revision, Ordering::Release);
}

pub(super) fn write_pending(pending: &Arc<Mutex<PendingCaptureSlot>>, state: PendingCaptureSlot) {
    if let Ok(mut s) = pending.lock() {
        *s = state;
    }
}

pub(super) struct CaptureState {
    pub(super) metal_device: Retained<ProtocolObject<dyn MTLDevice>>,
    pub(super) command_queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pub(super) stream: Retained<SCStream>,
    pub(super) output: Retained<StreamOutputDelegate>,
    pub(super) _error_delegate: Retained<StreamErrorDelegate>,
    pub(super) _sample_queue: DispatchRetained<DispatchQueue>,
    pub(super) latest: Arc<LatestSample>,
    pub(super) stream_error: Arc<Mutex<Option<String>>>,
    pub(super) samples_received: Arc<AtomicU64>,
    pub(super) samples_consumed: Arc<AtomicU64>,
    pub(super) diagnostics: Arc<CaptureDiagnosticsState>,
    pub(super) last_emitted:
        Option<Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLTexture>>>,
    pub(super) generation: AtomicU64,
    pub(super) shared_event: Retained<ProtocolObject<dyn MTLSharedEvent>>,
    pub(super) next_signal_value: AtomicU64,
    pub(super) config_revision: Arc<AtomicU64>,
    pub(super) applied_config_revision: Arc<AtomicU64>,
    pub(super) configuration_error: Arc<Mutex<Option<ConfigurationFailure>>>,
}

pub(super) fn make_stream_configuration(
    window_pixel_size: PhysicalSize<u32>,
    color_pipeline: crate::ColorPipeline,
) -> Retained<SCStreamConfiguration> {
    use objc2_core_graphics::{
        kCGColorSpaceDisplayP3, kCGColorSpaceExtendedLinearDisplayP3, kCGColorSpaceSRGB,
    };
    use objc2_core_video::kCVPixelFormatType_64RGBAHalf;
    unsafe {
        let cfg = SCStreamConfiguration::new();
        cfg.setWidth(window_pixel_size.width.max(1) as usize);
        cfg.setHeight(window_pixel_size.height.max(1) as usize);
        let (cv_pixel_format, color_space_name) = match color_pipeline {
            crate::ColorPipeline::Srgb => (kCVPixelFormatType_32BGRA, kCGColorSpaceSRGB),
            crate::ColorPipeline::DisplayP3 => (kCVPixelFormatType_32BGRA, kCGColorSpaceDisplayP3),
            crate::ColorPipeline::Hdr16f => (
                kCVPixelFormatType_64RGBAHalf,
                kCGColorSpaceExtendedLinearDisplayP3,
            ),
        };
        cfg.setPixelFormat(cv_pixel_format);
        cfg.setColorSpaceName(color_space_name);
        cfg.setShowsCursor(false);
        cfg.setQueueDepth(2);
        cfg
    }
}

pub(super) fn metal_pixel_format_for(
    pipeline: crate::ColorPipeline,
) -> objc2_metal::MTLPixelFormat {
    match pipeline {
        crate::ColorPipeline::Srgb | crate::ColorPipeline::DisplayP3 => {
            objc2_metal::MTLPixelFormat::BGRA8Unorm
        }
        crate::ColorPipeline::Hdr16f => objc2_metal::MTLPixelFormat::RGBA16Float,
    }
}

pub(super) fn wgpu_format_for(pipeline: crate::ColorPipeline) -> wgpu::TextureFormat {
    match pipeline {
        crate::ColorPipeline::Srgb | crate::ColorPipeline::DisplayP3 => {
            wgpu::TextureFormat::Bgra8Unorm
        }
        crate::ColorPipeline::Hdr16f => wgpu::TextureFormat::Rgba16Float,
    }
}

pub(super) fn host_window_pixel_size(window: &objc2_app_kit::NSWindow) -> PhysicalSize<u32> {
    let scale = window.backingScaleFactor().max(1.0);
    let frame = window.frame();
    PhysicalSize::new(
        ((frame.size.width * scale).round() as u32).max(1),
        ((frame.size.height * scale).round() as u32).max(1),
    )
}

pub(super) fn webview_window_rect(
    webview: &objc2_web_kit::WKWebView,
    window: &objc2_app_kit::NSWindow,
) -> objc2_core_foundation::CGRect {
    let local_bounds = webview.bounds();
    let window_pt_rect = webview.convertRect_toView(local_bounds, None);
    let frame_height = window.frame().size.height;
    let content_height = window
        .contentView()
        .map(|cv| cv.frame().size.height)
        .unwrap_or(frame_height);
    let chrome_height = (frame_height - content_height).max(0.0);
    let y_in_content_top = content_height - window_pt_rect.origin.y - window_pt_rect.size.height;
    let y_in_frame_top = y_in_content_top + chrome_height;
    objc2_core_foundation::CGRect {
        origin: objc2_core_foundation::CGPoint {
            x: window_pt_rect.origin.x,
            y: y_in_frame_top,
        },
        size: objc2_core_foundation::CGSize {
            width: window_pt_rect.size.width,
            height: window_pt_rect.size.height,
        },
    }
}

impl WkWebViewProducer {
    pub fn stop_capture(&mut self) {
        let Some(capture) = self.capture.take() else {
            return;
        };

        unsafe {
            capture.stream.stopCaptureWithCompletionHandler(None);
            let _ = capture.stream.removeStreamOutput_type_error(
                ProtocolObject::from_ref(&*capture.output),
                SCStreamOutputType::Screen,
            );
        }

        self.capabilities.preferred_mode = WebSurfaceMode::NativeChildOverlay;
        self.capabilities.imported_texture = crate::native_frame::CapabilityStatus::Unsupported(
            crate::native_frame::UnsupportedReason::PlatformNotImplemented,
        );
        self.capabilities.reason =
            "WkWebViewProducer slice B: capture stopped; reverting to overlay surface.";
        if let Ok(mut p) = self.pending_capture.lock() {
            *p = PendingCaptureSlot::Idle;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    use dpi::PhysicalSize;

    use super::{
        CaptureDiagnosticsState, ConfigurationFailure, SCFrameStatus, complete_configuration_update,
    };

    #[test]
    fn failed_configuration_never_acknowledges_its_revision() {
        let requested = AtomicU64::new(4);
        let applied = AtomicU64::new(3);
        let failure = Mutex::new(None);

        complete_configuration_update(
            &requested,
            &applied,
            &failure,
            4,
            Some("SCK rejected the output dimensions".into()),
        );

        assert_eq!(applied.load(Ordering::Acquire), 3);
        assert_eq!(
            *failure.lock().unwrap(),
            Some(ConfigurationFailure {
                revision: 4,
                message: "SCK rejected the output dimensions".into(),
            })
        );
    }

    #[test]
    fn stale_configuration_completion_cannot_change_current_state() {
        let requested = AtomicU64::new(8);
        let applied = AtomicU64::new(7);
        let failure = Mutex::new(None);

        complete_configuration_update(
            &requested,
            &applied,
            &failure,
            7,
            Some("old request failed".into()),
        );

        assert_eq!(applied.load(Ordering::Acquire), 7);
        assert_eq!(*failure.lock().unwrap(), None);
    }

    #[test]
    fn successful_configuration_acknowledges_current_revision() {
        let requested = AtomicU64::new(9);
        let applied = AtomicU64::new(8);
        let failure = Mutex::new(None);

        complete_configuration_update(&requested, &applied, &failure, 9, None);

        assert_eq!(applied.load(Ordering::Acquire), 9);
        assert_eq!(*failure.lock().unwrap(), None);
    }

    #[test]
    fn diagnostics_snapshot_distinguishes_pre_import_drop_paths() {
        let diagnostics = CaptureDiagnosticsState::default();
        diagnostics.no_latest_sample.fetch_add(2, Ordering::Relaxed);
        diagnostics
            .sample_without_image_payload
            .fetch_add(3, Ordering::Relaxed);
        diagnostics
            .configuration_revision_pending
            .fetch_add(5, Ordering::Relaxed);
        diagnostics
            .source_dimension_mismatch
            .fetch_add(7, Ordering::Relaxed);
        diagnostics.empty_crop.fetch_add(11, Ordering::Relaxed);
        diagnostics.record_frame_status(None);
        diagnostics.record_frame_status(Some(SCFrameStatus::Complete));
        diagnostics.record_frame_status(Some(SCFrameStatus::Idle));
        diagnostics.record_frame_status(Some(SCFrameStatus::Blank));
        diagnostics.record_frame_status(Some(SCFrameStatus::Suspended));
        diagnostics.record_frame_status(Some(SCFrameStatus::Started));
        diagnostics.record_frame_status(Some(SCFrameStatus::Stopped));
        diagnostics.record_frame_status(Some(SCFrameStatus(99)));
        diagnostics.record_source_size(PhysicalSize::new(2048, 1536));
        diagnostics.record_expected_source_size(PhysicalSize::new(2048, 1500));

        let snapshot = diagnostics.snapshot(9, 8);
        assert_eq!(snapshot.no_latest_sample, 2);
        assert_eq!(snapshot.sample_without_image_payload, 3);
        assert_eq!(snapshot.configuration_revision_pending, 5);
        assert_eq!(snapshot.source_dimension_mismatch, 7);
        assert_eq!(snapshot.empty_crop, 11);
        assert_eq!(snapshot.frame_status_missing, 1);
        assert_eq!(snapshot.frame_status_complete, 1);
        assert_eq!(snapshot.frame_status_idle, 1);
        assert_eq!(snapshot.frame_status_blank, 1);
        assert_eq!(snapshot.frame_status_suspended, 1);
        assert_eq!(snapshot.frame_status_started, 1);
        assert_eq!(snapshot.frame_status_stopped, 1);
        assert_eq!(snapshot.frame_status_unknown, 1);
        assert_eq!(snapshot.last_frame_status, Some(99));
        assert_eq!(snapshot.requested_config_revision, 9);
        assert_eq!(snapshot.applied_config_revision, 8);
        assert_eq!(
            snapshot.last_source_size,
            Some(PhysicalSize::new(2048, 1536))
        );
        assert_eq!(
            snapshot.last_expected_source_size,
            Some(PhysicalSize::new(2048, 1500))
        );
    }
}
