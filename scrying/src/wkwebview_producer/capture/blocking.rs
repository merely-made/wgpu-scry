use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use dpi::PhysicalSize;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetHeight, CVPixelBufferGetIOSurface, CVPixelBufferGetWidth,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSError};
use objc2_metal::{
    MTLBlitCommandEncoder, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue, MTLDevice,
    MTLStorageMode, MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};
use objc2_screen_capture_kit::{
    SCContentFilter, SCShareableContent, SCStream, SCStreamOutputType, SCWindow,
};

use crate::native_frame::MetalTextureRef as NativeMetalTextureRef;
use crate::{
    HostWgpuContext, InteropBackend, NativeFrame, SyncMechanism, WebSurfaceError, WebSurfaceFrame,
    WebSurfaceMode,
};

use super::super::helpers::pump_until;
use super::super::producer::WkWebViewProducer;
use super::{
    CaptureDiagnosticsState, CaptureSignal, CaptureState, LatestSample, QueuedSampleBuffer,
    StreamErrorDelegate, StreamOutputDelegate, host_window_pixel_size, make_stream_configuration,
};

impl WkWebViewProducer {
    pub fn start_capture(
        &mut self,
        host: HostWgpuContext,
        timeout: Duration,
    ) -> Result<(), WebSurfaceError> {
        if self.capture.is_some() {
            return Ok(());
        }

        let mtm = MainThreadMarker::new().ok_or_else(|| {
            WebSurfaceError::Platform("start_capture must be called on the main thread".into())
        })?;

        if host.backend != InteropBackend::Metal {
            return Err(WebSurfaceError::Platform(format!(
                "start_capture requires a Metal wgpu backend, got {:?}",
                host.backend
            )));
        }

        let metal_device: Retained<ProtocolObject<dyn MTLDevice>> =
            unsafe { crate::wgpu_compat::metal_device(&host.device) }.ok_or_else(|| {
                WebSurfaceError::Platform("host wgpu device is not on the Metal backend".into())
            })?;

        let target_window = self.resolve_target_window(timeout)?;
        let host_window = self.webview.window().ok_or_else(|| {
            WebSurfaceError::Platform(
                "WKWebView is not in a window — start_capture requires the producer's parent NSView to be embedded in an NSWindow".into(),
            )
        })?;
        let window_pixel_size = host_window_pixel_size(&host_window);

        let command_queue = metal_device.newCommandQueue().ok_or_else(|| {
            WebSurfaceError::Platform("MTLDevice::newCommandQueue returned nil".into())
        })?;
        let shared_event = metal_device.newSharedEvent().ok_or_else(|| {
            WebSurfaceError::Platform("MTLDevice::newSharedEvent returned nil".into())
        })?;

        let filter = unsafe {
            SCContentFilter::initWithDesktopIndependentWindow(
                SCContentFilter::alloc(),
                &target_window,
            )
        };

        let stream_config =
            make_stream_configuration(window_pixel_size, self.config.color_pipeline);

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

        unsafe {
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*output_delegate),
                    SCStreamOutputType::Screen,
                    Some(&sample_queue),
                )
                .map_err(|e| {
                    WebSurfaceError::Platform(format!(
                        "addStreamOutput failed: {}",
                        e.localizedDescription()
                    ))
                })?;
        }

        let signal = Arc::new(Mutex::new(CaptureSignal::default()));
        {
            let signal = Arc::clone(&signal);
            let block = RcBlock::new(move |err: *mut NSError| {
                let result = if err.is_null() {
                    Ok(())
                } else {
                    let msg = unsafe { (*err).localizedDescription().to_string() };
                    Err(msg)
                };
                if let Ok(mut s) = signal.lock() {
                    s.result = Some(result);
                }
            });
            unsafe {
                stream.startCaptureWithCompletionHandler(Some(&block));
            }
        }

        match pump_until(timeout, || {
            signal.lock().ok().and_then(|s| s.result.clone())
        }) {
            Ok(Ok(())) => {}
            Ok(Err(msg)) => {
                return Err(WebSurfaceError::Platform(format!(
                    "startCapture failed: {}",
                    msg
                )));
            }
            Err(()) => {
                return Err(WebSurfaceError::Platform(format!(
                    "startCapture did not resolve within {:?}",
                    timeout
                )));
            }
        }

        self.capture = Some(CaptureState {
            metal_device,
            command_queue,
            stream,
            output: output_delegate,
            _error_delegate: error_delegate,
            _sample_queue: sample_queue,
            latest,
            stream_error,
            samples_received,
            samples_consumed,
            diagnostics,
            last_emitted: None,
            generation: AtomicU64::new(0),
            config_revision: Arc::new(AtomicU64::new(0)),
            applied_config_revision: Arc::new(AtomicU64::new(0)),
            configuration_error: Arc::new(Mutex::new(None)),
            shared_event,
            next_signal_value: AtomicU64::new(0),
        });

        self.capabilities.preferred_mode = WebSurfaceMode::ImportedTexture;
        self.capabilities.imported_texture = crate::native_frame::CapabilityStatus::Supported;
        self.capabilities.reason = "WkWebViewProducer slice B: ScreenCaptureKit → IOSurface → MetalTextureRef capture is live; consumer should render the imported texture each frame.";
        let _ = mtm;
        Ok(())
    }

    pub(super) fn resolve_target_window(
        &self,
        timeout: Duration,
    ) -> Result<Retained<SCWindow>, WebSurfaceError> {
        let host_window =
            self.webview
                .window()
                .ok_or_else(|| WebSurfaceError::Platform(
                    "WKWebView is not in a window — start_capture requires the producer's parent NSView to be embedded in an NSWindow".into(),
                ))?;
        let target_window_number = host_window.windowNumber();
        if target_window_number <= 0 {
            return Err(WebSurfaceError::Platform(
                "host NSWindow has no valid windowNumber".into(),
            ));
        }

        struct WindowQueryResult {
            matched: Option<Retained<SCWindow>>,
            error: Option<String>,
        }
        unsafe impl Send for WindowQueryResult {}

        let signal: Arc<Mutex<Option<WindowQueryResult>>> = Arc::new(Mutex::new(None));
        let target_id = target_window_number as u32;
        {
            let signal = Arc::clone(&signal);
            let block = RcBlock::new(move |content: *mut SCShareableContent, err: *mut NSError| {
                let result = if !err.is_null() {
                    WindowQueryResult {
                        matched: None,
                        error: Some(unsafe { (*err).localizedDescription().to_string() }),
                    }
                } else if let Some(non_null) = NonNull::new(content) {
                    let content: Option<Retained<SCShareableContent>> =
                        unsafe { Retained::retain(non_null.as_ptr()) };
                    match content {
                        Some(content) => {
                            let windows: Retained<NSArray<SCWindow>> = unsafe { content.windows() };
                            let mut matched: Option<Retained<SCWindow>> = None;
                            for i in 0..windows.count() {
                                let window = windows.objectAtIndex(i);
                                if unsafe { window.windowID() } == target_id {
                                    matched = Some(window);
                                    break;
                                }
                            }
                            WindowQueryResult {
                                matched,
                                error: None,
                            }
                        }
                        None => WindowQueryResult {
                            matched: None,
                            error: Some("Retained<SCShareableContent> failed".into()),
                        },
                    }
                } else {
                    WindowQueryResult {
                        matched: None,
                        error: Some("SCShareableContent was null".into()),
                    }
                };
                if let Ok(mut s) = signal.lock() {
                    *s = Some(result);
                }
            });
            unsafe {
                SCShareableContent::getShareableContentWithCompletionHandler(&block);
            }
        }

        let result = pump_until(timeout, || {
            signal.lock().ok().and_then(|mut s| s.take())
        })
        .map_err(|()| {
            WebSurfaceError::Platform(format!(
                "SCShareableContent did not resolve within {:?} (Screen Recording permission may be denied)",
                timeout
            ))
        })?;

        if let Some(msg) = result.error {
            return Err(WebSurfaceError::Platform(format!(
                "SCShareableContent failed: {}",
                msg
            )));
        }
        result.matched.ok_or_else(|| {
            WebSurfaceError::Platform(format!(
                "no SCWindow matched the WKWebView's host windowNumber {}",
                target_window_number
            ))
        })
    }

    pub fn try_acquire_frame(&mut self) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        self.flush_pending_dpi_change();
        let Some(capture) = self.capture.as_mut() else {
            return Ok(None);
        };

        if let Ok(mut slot) = capture.stream_error.lock()
            && let Some(msg) = slot.take()
        {
            return Err(WebSurfaceError::Platform(format!(
                "SCStream stopped with error: {}",
                msg
            )));
        }

        if let Ok(slot) = capture.configuration_error.lock()
            && let Some(failure) = slot.as_ref()
            && failure.revision
                == capture
                    .config_revision
                    .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(WebSurfaceError::Platform(format!(
                "SCStream updateConfiguration failed for revision {}: {}",
                failure.revision, failure.message
            )));
        }

        let sample = match capture.latest.lock() {
            Ok(mut slot) => match slot.take() {
                Some(QueuedSampleBuffer(buffer)) => buffer,
                None => {
                    capture
                        .diagnostics
                        .no_latest_sample
                        .fetch_add(1, Ordering::Relaxed);
                    return Ok(None);
                }
            },
            Err(_) => {
                return Err(WebSurfaceError::Platform(
                    "latest-sample lock poisoned".into(),
                ));
            }
        };

        let Some(image_buffer) = (unsafe { sample.image_buffer() }) else {
            capture
                .diagnostics
                .sample_without_image_payload
                .fetch_add(1, Ordering::Relaxed);
            return Ok(None);
        };
        let pixel_buffer: &CVPixelBuffer = &image_buffer;

        let iosurface = CVPixelBufferGetIOSurface(Some(pixel_buffer)).ok_or_else(|| {
            WebSurfaceError::Platform(
                "CVPixelBuffer was not IOSurface-backed (configure SCStreamConfiguration to BGRA)"
                    .into(),
            )
        })?;

        let source_width = CVPixelBufferGetWidth(pixel_buffer);
        let source_height = CVPixelBufferGetHeight(pixel_buffer);
        capture
            .diagnostics
            .record_source_size(PhysicalSize::new(source_width as u32, source_height as u32));

        let revision = capture
            .config_revision
            .load(std::sync::atomic::Ordering::Relaxed);
        let applied = capture
            .applied_config_revision
            .load(std::sync::atomic::Ordering::Relaxed);
        if applied < revision {
            capture
                .diagnostics
                .configuration_revision_pending
                .fetch_add(1, Ordering::Relaxed);
            return Ok(None);
        }

        let host_window_for_dims = self.webview.window().ok_or_else(|| {
            WebSurfaceError::Platform("WKWebView's host window vanished mid-capture".into())
        })?;
        let expected_dims = super::host_window_pixel_size(&host_window_for_dims);
        capture
            .diagnostics
            .record_expected_source_size(expected_dims);
        if source_width as u32 != expected_dims.width
            || source_height as u32 != expected_dims.height
        {
            capture
                .diagnostics
                .source_dimension_mismatch
                .fetch_add(1, Ordering::Relaxed);
            return Ok(None);
        }

        let metal_format = super::metal_pixel_format_for(self.config.color_pipeline);
        let source_descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                metal_format,
                source_width,
                source_height,
                false,
            )
        };
        source_descriptor.setUsage(MTLTextureUsage::ShaderRead);
        source_descriptor.setStorageMode(MTLStorageMode::Shared);

        let source_texture: Retained<ProtocolObject<dyn MTLTexture>> = capture
            .metal_device
            .newTextureWithDescriptor_iosurface_plane(&source_descriptor, &iosurface, 0)
            .ok_or_else(|| {
                WebSurfaceError::Platform(
                    "MTLDevice::newTextureWithDescriptor:iosurface:plane: returned nil".into(),
                )
            })?;

        let host_window = host_window_for_dims;
        let webview_rect_pts = super::webview_window_rect(&self.webview, &host_window);
        let scale = host_window.backingScaleFactor().max(1.0);
        let crop_x = (webview_rect_pts.origin.x * scale).round().max(0.0) as usize;
        let crop_y = (webview_rect_pts.origin.y * scale).round().max(0.0) as usize;
        let crop_w_raw = (webview_rect_pts.size.width * scale).round().max(1.0) as usize;
        let crop_h_raw = (webview_rect_pts.size.height * scale).round().max(1.0) as usize;
        let crop_w = crop_w_raw.min(source_width.saturating_sub(crop_x));
        let crop_h = crop_h_raw.min(source_height.saturating_sub(crop_y));
        if crop_w == 0 || crop_h == 0 {
            capture
                .diagnostics
                .empty_crop
                .fetch_add(1, Ordering::Relaxed);
            return Ok(None);
        }

        let dest_descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                metal_format,
                crop_w,
                crop_h,
                false,
            )
        };
        dest_descriptor.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::RenderTarget);
        dest_descriptor.setStorageMode(MTLStorageMode::Shared);

        let dest_texture: Retained<ProtocolObject<dyn MTLTexture>> = capture
            .metal_device
            .newTextureWithDescriptor(&dest_descriptor)
            .ok_or_else(|| {
                WebSurfaceError::Platform(
                    "MTLDevice::newTextureWithDescriptor: (dest) returned nil".into(),
                )
            })?;

        let cmd_buf = capture.command_queue.commandBuffer().ok_or_else(|| {
            WebSurfaceError::Platform("MTLCommandQueue::commandBuffer returned nil".into())
        })?;
        let blit = cmd_buf.blitCommandEncoder().ok_or_else(|| {
            WebSurfaceError::Platform("MTLCommandBuffer::blitCommandEncoder returned nil".into())
        })?;
        unsafe {
            blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                &source_texture,
                0,
                0,
                objc2_metal::MTLOrigin { x: crop_x, y: crop_y, z: 0 },
                objc2_metal::MTLSize { width: crop_w, height: crop_h, depth: 1 },
                &dest_texture,
                0,
                0,
                objc2_metal::MTLOrigin { x: 0, y: 0, z: 0 },
            );
        }
        blit.endEncoding();
        let signal_value = capture.next_signal_value.fetch_add(1, Ordering::Relaxed) + 1;
        cmd_buf.encodeSignalEvent_value(
            ProtocolObject::from_ref(&*capture.shared_event),
            signal_value,
        );
        cmd_buf.commit();
        cmd_buf.waitUntilCompleted();

        let frame_texture = dest_texture.clone();
        let frame = NativeMetalTextureRef::from_retained(
            PhysicalSize::new(crop_w as u32, crop_h as u32),
            super::wgpu_format_for(self.config.color_pipeline),
            capture.generation.fetch_add(1, Ordering::Relaxed),
            SyncMechanism::ExplicitMetalEvent,
            signal_value,
            frame_texture,
        );

        capture.last_emitted = Some(dest_texture);
        capture.samples_consumed.fetch_add(1, Ordering::Relaxed);

        Ok(Some(WebSurfaceFrame::Native(NativeFrame::MetalTextureRef(
            frame,
        ))))
    }
}
