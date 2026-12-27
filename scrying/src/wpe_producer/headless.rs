use std::collections::HashMap;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::time::{Duration, Instant};

use glib::prelude::*;
use glib::translate::from_glib_full;
use wpe_platform::{BufferDMABuf, BufferExt, BufferSHM, PixelFormat};
use wpe_webkit::{NetworkSession, WebContext, WebView, WebViewExt};

use super::ffi;
use crate::native_frame::{DmaBufImage, DmaBufPlane, SyncMechanism};
use crate::{UrlSchemeHandlerFn, WebSurfaceError};

#[allow(dead_code)]
pub(super) fn pump_until(
    ctx: &glib::MainContext,
    deadline: Instant,
    mut cond: impl FnMut() -> bool,
) -> Result<(), WebSurfaceError> {
    while !cond() {
        if Instant::now() >= deadline {
            return Err(WebSurfaceError::NotReady(
                "WPE main-loop pump deadline exceeded",
            ));
        }
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

pub(super) fn build_producer_view(
    url_schemes: HashMap<String, UrlSchemeHandlerFn>,
) -> Result<(WebView, wpe_platform::View), WebSurfaceError> {
    let raw_display = unsafe { ffi::wpe_display_headless_new() };
    if raw_display.is_null() {
        return Err(WebSurfaceError::Platform(
            "wpe_display_headless_new() returned null; no headless WPE display available".into(),
        ));
    }
    let display: wpe_platform::Display = unsafe { from_glib_full(raw_display) };

    let context = WebContext::new();
    if !url_schemes.is_empty() {
        super::scheme_handler::register_all(&context, url_schemes);
    }
    let webview = WebView::builder()
        .display(&display)
        .network_session(&NetworkSession::new_ephemeral())
        .web_context(&context)
        .build();

    if webview.display().as_ref() != Some(&display) {
        return Err(WebSurfaceError::Platform(
            "WebView did not bind to the headless display".into(),
        ));
    }
    let view = webview
        .wpe_view()
        .ok_or_else(|| WebSurfaceError::Platform("WebView exposed no WPEView".into()))?;
    Ok((webview, view))
}

fn dmabuf_to_image(dmabuf: &BufferDMABuf) -> Option<DmaBufImage> {
    let (width, height) = (dmabuf.width(), dmabuf.height());
    if width <= 0 || height <= 0 || dmabuf.n_planes() == 0 {
        return None;
    }
    let source_planes = (0..dmabuf.n_planes())
        .map(|i| (dmabuf.fd(i), dmabuf.offset(i), dmabuf.stride(i)))
        .collect::<Vec<_>>();
    let (buffers, planes) = duplicate_plane_fds(source_planes, |fd| {
        if fd < 0 {
            return None;
        }
        unsafe { BorrowedFd::borrow_raw(fd) }
            .try_clone_to_owned()
            .ok()
    })?;
    DmaBufImage::from_owned_buffers(
        dpi::PhysicalSize::new(width as u32, height as u32),
        wgpu::TextureFormat::Bgra8UnormSrgb,
        dmabuf.format(),
        dmabuf.modifier(),
        buffers,
        planes,
        0,
        SyncMechanism::None,
        None,
    )
    .ok()
}

fn duplicate_plane_fds(
    source_planes: impl IntoIterator<Item = (i32, u32, u32)>,
    mut duplicate: impl FnMut(i32) -> Option<OwnedFd>,
) -> Option<(Vec<OwnedFd>, Vec<DmaBufPlane>)> {
    let mut buffers = Vec::new();
    let mut planes = Vec::new();
    for (buffer_index, (source_fd, offset, stride)) in source_planes.into_iter().enumerate() {
        buffers.push(duplicate(source_fd)?);
        planes.push(DmaBufPlane::new(buffer_index, offset, stride));
    }
    Some((buffers, planes))
}

pub(super) fn connect_buffer_rendered(view: &wpe_platform::View, sink: super::producer::FrameSink) {
    use std::sync::atomic::Ordering;
    use wpe_platform::ViewExt;

    view.connect_buffer_rendered(move |_view, buffer| {
        if sink.cpu_requested.load(Ordering::Acquire) {
            sink.pending_wpe_buffer.borrow_mut().take();
            match buffer_to_cpu_frame(buffer) {
                Ok(frame) => sink.submit_cpu(frame),
                Err(error) => sink.submit_cpu_error(error),
            }
            return;
        }

        let dmabuf = buffer.downcast_ref::<BufferDMABuf>();
        if dmabuf.is_none() && !buffer.is::<BufferSHM>() {
            sink.pending_wpe_buffer.borrow_mut().take();
            return;
        }
        let image = dmabuf.and_then(dmabuf_to_image);
        let generation = sink.generation.fetch_add(1, Ordering::Relaxed) + 1;
        *sink.pending_wpe_buffer.borrow_mut() = Some(super::producer::PendingWpeBuffer {
            buffer: buffer.clone(),
            generation,
            has_native_frame: image.is_some(),
        });

        if let Some(mut image) = image {
            image.set_generation(generation);
            sink.submit(image);
        }
    });
}

pub(super) fn buffer_to_cpu_frame(
    buffer: &wpe_platform::Buffer,
) -> Result<super::producer::CpuFrame, String> {
    let (width, height) = (buffer.width(), buffer.height());
    if width <= 0 || height <= 0 {
        return Err(format!(
            "WPE buffer has invalid dimensions {width}x{height}"
        ));
    }
    const DRM_FORMAT_ARGB8888: u32 = 0x3432_5241;
    const DRM_FORMAT_XRGB8888: u32 = 0x3432_5258;
    let opaque_alpha = if let Some(dmabuf) = buffer.downcast_ref::<BufferDMABuf>() {
        match dmabuf.format() {
            DRM_FORMAT_ARGB8888 => false,
            DRM_FORMAT_XRGB8888 => true,
            other => return Err(format!("WPE DMABUF FourCC {other:#x} is not CPU-readable")),
        }
    } else if let Some(shm) = buffer.downcast_ref::<BufferSHM>() {
        let format = shm.format();
        if format != PixelFormat::Argb8888 {
            return Err(format!("WPE SHM format {format:?} is not CPU-readable"));
        }
        false
    } else {
        return Err("WPE buffer type has no CPU pixel import implementation".into());
    };

    let bytes = buffer
        .import_to_pixels()
        .map_err(|error| error.message().to_owned())?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "WPE pixel dimensions overflow host address space".to_string())?;
    if bytes.len() != expected {
        return Err(format!(
            "WPE pixel import returned {} bytes, expected {expected}",
            bytes.len()
        ));
    }
    let mut rgba = vec![0; expected];
    for (src, dst) in bytes.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = if opaque_alpha { 255 } else { src[3] };
    }
    let pixels = image::RgbaImage::from_raw(width as u32, height as u32, rgba)
        .ok_or_else(|| "WPE CPU pixel dimensions did not match the returned data".to_string())?;
    Ok(super::producer::CpuFrame {
        size: dpi::PhysicalSize::new(width as u32, height as u32),
        pixels,
        generation: 0,
    })
}

pub(super) fn take_retained_buffer_cpu_frame(
    sink: &super::producer::FrameSink,
) -> Option<Result<super::producer::CpuFrame, String>> {
    let pending = sink.pending_wpe_buffer.borrow_mut().take()?;
    Some(buffer_to_cpu_frame(&pending.buffer))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    #[test]
    fn partial_duplicate_failure_closes_earlier_descriptors() {
        use std::os::fd::{AsFd, AsRawFd};
        let _fd_lock = crate::lock_fd_table();
        let (read, _write) = std::io::pipe().expect("pipe");
        let read: std::os::fd::OwnedFd = read.into();
        let first_duplicate = Cell::new(-1);
        let calls = Cell::new(0);
        let source = read.as_raw_fd();
        let result = super::duplicate_plane_fds(vec![(source, 0, 16), (source, 16, 16)], |_| {
            let call = calls.get();
            calls.set(call + 1);
            if call == 0 {
                let duplicated = read.as_fd().try_clone_to_owned().ok()?;
                first_duplicate.set(duplicated.as_raw_fd());
                Some(duplicated)
            } else {
                None
            }
        });

        assert!(result.is_none());
        assert!(first_duplicate.get() >= 0);
        assert_eq!(
            unsafe { libc::fcntl(first_duplicate.get(), libc::F_GETFD) },
            -1,
            "the first successful duplicate must close after the next dup fails"
        );
    }

    #[test]
    #[ignore = "needs a headless WPE display (GPU + Wayland); run manually"]
    fn navigate_resize_and_render() {
        use crate::native_frame::{NativeFrame, SyncMechanism};
        use crate::wpe_producer::{WpeProducer, WpeProducerConfig};
        use crate::{NavigationEvent, WebSurfaceFrame, WebSurfaceProducer};
        use dpi::PhysicalSize;

        let config = WpeProducerConfig::new(PhysicalSize::new(256, 256), std::env::temp_dir());
        let mut producer = WpeProducer::new(config).expect("construct headless producer");

        producer
            .navigate_to_string(
                "<body style='margin:0;background:#1e90ff'></body>",
                std::time::Duration::from_secs(5),
            )
            .expect("navigate_to_string");

        let mut nav_events = Vec::new();
        while let Some(e) = producer.poll_navigation_event() {
            nav_events.push(e);
        }
        assert!(
            nav_events
                .iter()
                .any(|e| matches!(e, NavigationEvent::Completed { success: true, .. })),
            "expected a successful Completed event; got {:?}",
            nav_events
        );

        {
            let ctx = producer.handles.main_context.clone();
            let pending = producer.pending_frame.clone();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            super::pump_until(&ctx, deadline, || {
                pending.lock().map(|s| s.is_some()).unwrap_or(false)
            })
            .expect("a first frame should arrive within 5s of navigate completion");
        }

        let frame_1 = producer
            .acquire_frame()
            .expect("first frame after navigate");
        let WebSurfaceFrame::Native(NativeFrame::DmaBufImage(img1)) = frame_1 else {
            panic!("expected a DMABUF frame");
        };
        assert!(
            img1.size.width > 0 && img1.size.height > 0,
            "non-zero size 1"
        );
        assert!(!img1.planes().is_empty(), "at least one plane");
        assert!(img1.buffer_count() > 0, "owned descriptor buffer present");
        assert_eq!(img1.producer_sync, SyncMechanism::None);
        eprintln!(
            "smoke#1 (post-nav): {}x{} fourcc=0x{:08x} mod=0x{:016x} planes={}",
            img1.size.width,
            img1.size.height,
            img1.drm_format,
            img1.drm_modifier,
            img1.planes().len()
        );

        let requested = PhysicalSize::new(512, 384);
        assert!(matches!(
            producer.resize(requested),
            Err(crate::WebSurfaceError::Unsupported(_))
        ));
    }
}
