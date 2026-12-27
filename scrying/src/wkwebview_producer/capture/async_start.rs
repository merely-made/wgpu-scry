use std::ptr::NonNull;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{MainThreadMarker, NSArray, NSError};
use objc2_metal::MTLDevice;
use objc2_screen_capture_kit::{
    SCContentFilter, SCShareableContent, SCStream, SCStreamOutputType, SCWindow,
};

use crate::{HostWgpuContext, InteropBackend, WebSurfaceError, WebSurfaceMode};

use super::super::producer::WkWebViewProducer;
use super::{
    AsyncMetalResources, CaptureDiagnosticsState, CaptureMetrics, CaptureStartResources,
    CaptureState, CaptureStateForMainThread, CaptureStatus, InProgressCaptureState, LatestSample,
    PendingCaptureSlot, StreamErrorDelegate, StreamOutputDelegate, host_window_pixel_size,
    make_stream_configuration, write_pending,
};

impl WkWebViewProducer {
    pub fn start_capture_async(&mut self, host: HostWgpuContext) -> Result<(), WebSurfaceError> {
        if self.capture.is_some() {
            return Ok(());
        }
        {
            let p = self
                .pending_capture
                .lock()
                .map_err(|_| WebSurfaceError::Platform("pending_capture lock poisoned".into()))?;
            if matches!(*p, PendingCaptureSlot::Starting) {
                return Ok(());
            }
        }

        if MainThreadMarker::new().is_none() {
            return Err(WebSurfaceError::Platform(
                "start_capture_async must be called on the main thread".into(),
            ));
        }
        if host.backend != InteropBackend::Metal {
            return Err(WebSurfaceError::Platform(format!(
                "start_capture_async requires a Metal wgpu backend, got {:?}",
                host.backend
            )));
        }

        let metal_device: Retained<ProtocolObject<dyn MTLDevice>> =
            unsafe { crate::wgpu_compat::metal_device(&host.device) }.ok_or_else(|| {
                WebSurfaceError::Platform("host wgpu device is not on the Metal backend".into())
            })?;

        let host_window = self.webview.window().ok_or_else(|| {
            WebSurfaceError::Platform(
                "WKWebView is not in a window — start_capture_async requires the parent NSView to be embedded in an NSWindow".into(),
            )
        })?;
        let target_window_number = host_window.windowNumber();
        if target_window_number <= 0 {
            return Err(WebSurfaceError::Platform(
                "host NSWindow has no valid windowNumber".into(),
            ));
        }
        let target_id = target_window_number as u32;
        let window_pixel_size = host_window_pixel_size(&host_window);

        let command_queue = metal_device.newCommandQueue().ok_or_else(|| {
            WebSurfaceError::Platform("MTLDevice::newCommandQueue returned nil".into())
        })?;
        let shared_event = metal_device.newSharedEvent().ok_or_else(|| {
            WebSurfaceError::Platform("MTLDevice::newSharedEvent returned nil".into())
        })?;

        *self
            .pending_capture
            .lock()
            .map_err(|_| WebSurfaceError::Platform("pending_capture lock poisoned".into()))? =
            PendingCaptureSlot::Starting;

        let pending = Arc::clone(&self.pending_capture);
        let metal_resources = AsyncMetalResources {
            metal_device,
            command_queue,
            shared_event,
        };
        let color_pipeline = self.config.color_pipeline;

        let outer_block =
            RcBlock::new(move |content: *mut SCShareableContent, err: *mut NSError| {
                if !err.is_null() {
                    let msg = unsafe { (*err).localizedDescription().to_string() };
                    write_pending(
                        &pending,
                        PendingCaptureSlot::Failed(format!("SCShareableContent failed: {msg}")),
                    );
                    return;
                }
                let Some(non_null) = NonNull::new(content) else {
                    write_pending(
                        &pending,
                        PendingCaptureSlot::Failed("SCShareableContent returned null".into()),
                    );
                    return;
                };
                let content: Retained<SCShareableContent> =
                    match unsafe { Retained::retain(non_null.as_ptr()) } {
                        Some(c) => c,
                        None => {
                            write_pending(
                                &pending,
                                PendingCaptureSlot::Failed(
                                    "Retained::retain on SCShareableContent returned None".into(),
                                ),
                            );
                            return;
                        }
                    };

                let windows: Retained<NSArray<SCWindow>> = unsafe { content.windows() };
                let mut matched: Option<Retained<SCWindow>> = None;
                for i in 0..windows.count() {
                    let window = windows.objectAtIndex(i);
                    if unsafe { window.windowID() } == target_id {
                        matched = Some(window);
                        break;
                    }
                }
                let target_window = match matched {
                    Some(w) => w,
                    None => {
                        write_pending(
                            &pending,
                            PendingCaptureSlot::Failed(format!(
                                "no SCWindow matched windowNumber {target_window_number}"
                            )),
                        );
                        return;
                    }
                };

                let filter = unsafe {
                    SCContentFilter::initWithDesktopIndependentWindow(
                        SCContentFilter::alloc(),
                        &target_window,
                    )
                };
                let stream_config = make_stream_configuration(window_pixel_size, color_pipeline);
                let stream_error = Arc::new(Mutex::new(None::<String>));
                let error_delegate = StreamErrorDelegate::new(Arc::clone(&stream_error));
                let stream = unsafe {
                    SCStream::initWithFilter_configuration_delegate(
                        SCStream::alloc(),
                        &filter,
                        &stream_config,
                        Some(ProtocolObject::from_ref(&*error_delegate)),
                    )
                };
                let latest: Arc<LatestSample> = Arc::new(Mutex::new(None));
                let samples_received = Arc::new(AtomicU64::new(0));
                let samples_consumed = Arc::new(AtomicU64::new(0));
                let diagnostics = Arc::new(CaptureDiagnosticsState::default());
                let output_delegate = StreamOutputDelegate::new(
                    Arc::clone(&latest),
                    Arc::clone(&samples_received),
                    Arc::clone(&diagnostics),
                );
                let sample_queue = DispatchQueue::new("scrying.wkwebview.sck-sample", None);
                if let Err(e) = unsafe {
                    stream.addStreamOutput_type_sampleHandlerQueue_error(
                        ProtocolObject::from_ref(&*output_delegate),
                        SCStreamOutputType::Screen,
                        Some(&sample_queue),
                    )
                } {
                    write_pending(
                        &pending,
                        PendingCaptureSlot::Failed(format!(
                            "addStreamOutput failed: {}",
                            e.localizedDescription()
                        )),
                    );
                    return;
                }

                let metal_device = metal_resources.metal_device.clone();
                let command_queue = metal_resources.command_queue.clone();
                let shared_event = metal_resources.shared_event.clone();
                let pending_inner = Arc::clone(&pending);
                let config_revision = Arc::new(AtomicU64::new(0));
                let applied_config_revision = Arc::new(AtomicU64::new(0));
                let configuration_error = Arc::new(Mutex::new(None));
                let in_progress = CaptureStartResources(InProgressCaptureState {
                    metal_device,
                    command_queue,
                    stream: stream.clone(),
                    output: output_delegate.clone(),
                    error_delegate: error_delegate.clone(),
                    sample_queue: sample_queue.clone(),
                    latest: Arc::clone(&latest),
                    stream_error: Arc::clone(&stream_error),
                    samples_received: Arc::clone(&samples_received),
                    samples_consumed: Arc::clone(&samples_consumed),
                    diagnostics: Arc::clone(&diagnostics),
                    config_revision,
                    applied_config_revision,
                    configuration_error,
                    shared_event,
                });

                let inner_block = RcBlock::new(move |err: *mut NSError| {
                    if !err.is_null() {
                        let msg = unsafe { (*err).localizedDescription().to_string() };
                        write_pending(
                            &pending_inner,
                            PendingCaptureSlot::Failed(format!("startCapture failed: {msg}")),
                        );
                        return;
                    }
                    let parts = &in_progress.0;
                    let cap = CaptureState {
                        metal_device: parts.metal_device.clone(),
                        command_queue: parts.command_queue.clone(),
                        stream: parts.stream.clone(),
                        output: parts.output.clone(),
                        _error_delegate: parts.error_delegate.clone(),
                        _sample_queue: parts.sample_queue.clone(),
                        latest: Arc::clone(&parts.latest),
                        stream_error: Arc::clone(&parts.stream_error),
                        samples_received: Arc::clone(&parts.samples_received),
                        samples_consumed: Arc::clone(&parts.samples_consumed),
                        diagnostics: Arc::clone(&parts.diagnostics),
                        last_emitted: None,
                        generation: AtomicU64::new(0),
                        config_revision: Arc::clone(&parts.config_revision),
                        applied_config_revision: Arc::clone(&parts.applied_config_revision),
                        configuration_error: Arc::clone(&parts.configuration_error),
                        shared_event: parts.shared_event.clone(),
                        next_signal_value: AtomicU64::new(0),
                    };
                    write_pending(
                        &pending_inner,
                        PendingCaptureSlot::Ready(CaptureStateForMainThread(cap)),
                    );
                });
                unsafe {
                    stream.startCaptureWithCompletionHandler(Some(&inner_block));
                }
            });

        unsafe {
            SCShareableContent::getShareableContentWithCompletionHandler(&outer_block);
        }
        Ok(())
    }

    pub fn capture_status(&mut self) -> CaptureStatus {
        if self.capture.is_some() {
            return CaptureStatus::Live;
        }
        let mut slot = match self.pending_capture.lock() {
            Ok(g) => g,
            Err(_) => return CaptureStatus::Failed("pending_capture poisoned".into()),
        };
        match std::mem::replace(&mut *slot, PendingCaptureSlot::Idle) {
            PendingCaptureSlot::Idle => {
                *slot = PendingCaptureSlot::Idle;
                CaptureStatus::Idle
            }
            PendingCaptureSlot::Starting => {
                *slot = PendingCaptureSlot::Starting;
                CaptureStatus::Starting
            }
            PendingCaptureSlot::Failed(msg) => {
                let report = msg.clone();
                *slot = PendingCaptureSlot::Failed(msg);
                CaptureStatus::Failed(report)
            }
            PendingCaptureSlot::Ready(CaptureStateForMainThread(state)) => {
                drop(slot);
                self.install_capture_state(state);
                CaptureStatus::Live
            }
        }
    }

    pub fn metal_shared_event(
        &self,
    ) -> Option<Retained<ProtocolObject<dyn objc2_metal::MTLSharedEvent>>> {
        self.capture
            .as_ref()
            .map(|capture| capture.shared_event.clone())
    }

    pub fn capture_metrics(&self) -> CaptureMetrics {
        let Some(capture) = self.capture.as_ref() else {
            return CaptureMetrics::default();
        };
        CaptureMetrics {
            samples_received: capture
                .samples_received
                .load(std::sync::atomic::Ordering::Relaxed),
            samples_consumed: capture
                .samples_consumed
                .load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    pub fn capture_diagnostics(&self) -> super::CaptureDiagnostics {
        let Some(capture) = self.capture.as_ref() else {
            return super::CaptureDiagnostics::default();
        };
        capture.diagnostics.snapshot(
            capture
                .config_revision
                .load(std::sync::atomic::Ordering::Acquire),
            capture
                .applied_config_revision
                .load(std::sync::atomic::Ordering::Acquire),
        )
    }

    fn install_capture_state(&mut self, state: CaptureState) {
        self.capture = Some(state);
        self.capabilities.preferred_mode = WebSurfaceMode::ImportedTexture;
        self.capabilities.imported_texture = crate::native_frame::CapabilityStatus::Supported;
        self.capabilities.reason = "WkWebViewProducer slice B: ScreenCaptureKit → IOSurface → MetalTextureRef capture is live; consumer should render the imported texture each frame.";
        if let Ok(mut p) = self.pending_capture.lock() {
            *p = PendingCaptureSlot::Idle;
        }
    }
}
