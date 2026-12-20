use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use dpi::PhysicalSize;
use webkit6::gdk;
use webkit6::gdk::prelude::*;
use webkit6::gio;
use webkit6::glib::object::Cast;
use webkit6::gtk;
use webkit6::gtk::prelude::*;
use webkit6::prelude::*;
use webkit6::{SnapshotOptions, SnapshotRegion};

use crate::{WebSurfaceError, WebSurfaceFrame};

use super::capture_readiness::is_initial_create_pending;
use super::helpers::pump_until;
use super::producer::WebKit6Producer;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TextureBacking {
    Dmabuf,
    Memory,
    OtherGpu,
}

impl WebKit6Producer {
    pub fn try_capture_cpu_snapshot(&self) -> Result<Option<WebSurfaceFrame>, WebSurfaceError> {
        if !self.snapshot_in_flight.get() {
            if !self.nav_state.borrow().committed_current_document || !self.webview.is_drawable() {
                return Ok(None);
            }
            self.first_capture_requested_at.set(
                self.first_capture_requested_at
                    .get()
                    .or(Some(Instant::now())),
            );
            *self.async_snapshot.borrow_mut() = None;
            self.snapshot_size.set(self.size);
            self.snapshot_in_flight.set(true);
            let result = self.async_snapshot.clone();
            self.webview.snapshot(
                SnapshotRegion::Visible,
                SnapshotOptions::empty(),
                gio::Cancellable::NONE,
                move |res| *result.borrow_mut() = Some(res),
            );
            return Ok(None);
        }
        let Some(result) = self.async_snapshot.borrow_mut().take() else {
            return Ok(None);
        };
        self.snapshot_in_flight.set(false);
        if self.snapshot_size.get() != self.size {
            return Ok(None);
        }
        let texture = match result {
            Ok(texture) => texture,
            Err(error) => {
                if !is_initial_create_pending(
                    &error,
                    self.generation.get() > 0,
                    self.first_capture_requested_at.get(),
                    Instant::now(),
                    self.frame_timeout,
                ) {
                    return Err(WebSurfaceError::Platform(format!(
                        "snapshot failed: {error}"
                    )));
                }
                return Ok(None);
            },
        };
        texture_to_frame(texture, self.next_generation()).map(Some)
    }

    pub fn capture_native(&self) -> Result<WebSurfaceFrame, WebSurfaceError> {
        match self.capture_via_paintable_render() {
            Ok(frame) => Ok(frame),
            Err(primary_err) => {
                self.capture_cpu_snapshot().map_err(|fallback_err| {
                    WebSurfaceError::Platform(format!(
                        "paintable-render path failed ({primary_err}); \
                         webkit snapshot fallback also failed: {fallback_err}"
                    ))
                })
            },
        }
    }

    fn capture_via_paintable_render(&self) -> Result<WebSurfaceFrame, WebSurfaceError> {
        let (texture, backing) = render_widget_to_texture(&self.webview)?;
        eprintln!(
            "scrying webkit6 capture_native: paintable-render texture backing = {:?} \
             (DMABUF→CpuRgba fallthrough is intentional; see capture.rs)",
            backing
        );

        let width = texture.width().max(0) as u32;
        let height = texture.height().max(0) as u32;
        if width == 0 || height == 0 {
            return Err(WebSurfaceError::Platform(format!(
                "paintable-render produced empty texture {width}x{height}"
            )));
        }

        let downloader = gdk::TextureDownloader::new(&texture);
        let format = downloader.format();
        let (bytes, stride) = downloader.download_bytes();
        let rgba =
            decode_memory_format(&bytes, stride, width, height, format).ok_or_else(|| {
                WebSurfaceError::Platform(format!(
                    "GdkMemoryFormat {format:?} not handled by webkit6 decode path"
                ))
            })?;

        let pixels = image::RgbaImage::from_raw(width, height, rgba).ok_or_else(|| {
            WebSurfaceError::Platform("failed to construct RgbaImage from downloaded bytes".into())
        })?;
        Ok(WebSurfaceFrame::CpuRgba {
            size: PhysicalSize::new(width, height),
            pixels,
            generation: self.next_generation(),
        })
    }

    pub fn capture_cpu_snapshot(&self) -> Result<WebSurfaceFrame, WebSurfaceError> {
        let timeout = self.frame_timeout;
        let result: Rc<RefCell<Option<Result<gdk::Texture, String>>>> = Rc::new(RefCell::new(None));
        let r = result.clone();
        self.webview.snapshot(
            SnapshotRegion::Visible,
            SnapshotOptions::empty(),
            gio::Cancellable::NONE,
            move |res| {
                *r.borrow_mut() = Some(res.map_err(|e| e.to_string()));
            },
        );

        let deadline = Instant::now() + timeout;
        pump_until(deadline, || result.borrow().is_some())?;
        let texture = result
            .borrow_mut()
            .take()
            .ok_or(WebSurfaceError::NotReady(
                "WebKitGTK 6 snapshot did not deliver in time",
            ))?
            .map_err(|e| WebSurfaceError::Platform(format!("snapshot failed: {e}")))?;

        texture_to_frame(texture, self.next_generation())
    }

    pub fn capture_snapshot_png(&self) -> Result<Vec<u8>, WebSurfaceError> {
        let frame = self.capture_cpu_snapshot()?;
        let pixels = match frame {
            WebSurfaceFrame::CpuRgba { pixels, .. } => pixels,
            _ => {
                return Err(WebSurfaceError::Platform(
                    "capture_cpu_snapshot returned an unexpected frame variant".into(),
                ));
            },
        };
        let mut buf: Vec<u8> = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut buf);
        pixels
            .write_to(&mut cursor, image::ImageFormat::Png)
            .map_err(|e| WebSurfaceError::Platform(format!("PNG encode failed: {e}")))?;
        Ok(buf)
    }
}

fn texture_to_frame(
    texture: gdk::Texture,
    generation: u64,
) -> Result<WebSurfaceFrame, WebSurfaceError> {
    let width = texture.width().max(0) as u32;
    let height = texture.height().max(0) as u32;
    let stride = (width as usize) * 4;
    let mut buf = vec![0u8; stride * (height as usize)];
    texture.download(&mut buf, stride);
    let rgba = decode_bgra_premultiplied(&buf, stride, width, height);
    let pixels = image::RgbaImage::from_raw(width, height, rgba).ok_or_else(|| {
        WebSurfaceError::Platform("failed to construct RgbaImage from snapshot bytes".into())
    })?;
    Ok(WebSurfaceFrame::CpuRgba {
        size: PhysicalSize::new(width, height),
        pixels,
        generation,
    })
}

fn render_widget_to_texture(
    webview: &webkit6::WebView,
) -> Result<(gdk::Texture, TextureBacking), WebSurfaceError> {
    let alloc_w = WidgetExt::width(webview);
    let alloc_h = WidgetExt::height(webview);

    let paintable = gtk::WidgetPaintable::new(Some(webview));
    let intrinsic_w = paintable.intrinsic_width();
    let intrinsic_h = paintable.intrinsic_height();
    let width = if alloc_w > 0 { alloc_w } else { intrinsic_w };
    let height = if alloc_h > 0 { alloc_h } else { intrinsic_h };
    if width <= 0 || height <= 0 {
        return Err(WebSurfaceError::NotReady(
            "widget has no allocation or intrinsic size yet (paintable-render path)",
        ));
    }

    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, width as f64, height as f64);
    let node = snapshot.to_node().ok_or(WebSurfaceError::NotReady(
        "paintable snapshot produced no render node (widget tree empty?)",
    ))?;

    let native = webview.native().ok_or(WebSurfaceError::NotReady(
        "WebView has no GtkNative yet (window not mapped?)",
    ))?;
    let renderer = native.renderer().ok_or(WebSurfaceError::NotReady(
        "GtkNative has no realized GskRenderer yet",
    ))?;

    let texture = renderer.render_texture(&node, None);

    let backing = if texture.downcast_ref::<gdk::DmabufTexture>().is_some() {
        TextureBacking::Dmabuf
    } else if texture.downcast_ref::<gdk::MemoryTexture>().is_some() {
        TextureBacking::Memory
    } else {
        TextureBacking::OtherGpu
    };

    Ok((texture, backing))
}

fn decode_memory_format(
    buf: &[u8],
    stride: usize,
    width: u32,
    height: u32,
    format: gdk::MemoryFormat,
) -> Option<Vec<u8>> {
    use gdk::MemoryFormat as F;
    match format {
        F::B8g8r8a8Premultiplied => Some(decode_bgra_premultiplied(buf, stride, width, height)),
        F::R8g8b8a8Premultiplied => Some(decode_rgba_premultiplied(buf, stride, width, height)),
        F::B8g8r8a8 => Some(decode_bgra_unpremultiplied(buf, stride, width, height)),
        F::R8g8b8a8 => Some(decode_rgba_unpremultiplied(buf, stride, width, height)),
        _ => None,
    }
}

#[inline]
fn decode_bgra_premultiplied(buf: &[u8], stride: usize, width: u32, height: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height as usize {
        let row_start = y * stride;
        for x in 0..width as usize {
            let px = row_start + x * 4;
            let b = buf[px] as u32;
            let g = buf[px + 1] as u32;
            let r = buf[px + 2] as u32;
            let a = buf[px + 3] as u32;
            let (r8, g8, b8) = unpremul_rgb(r, g, b, a);
            rgba.extend_from_slice(&[r8, g8, b8, a as u8]);
        }
    }
    rgba
}

#[inline]
fn decode_rgba_premultiplied(buf: &[u8], stride: usize, width: u32, height: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height as usize {
        let row_start = y * stride;
        for x in 0..width as usize {
            let px = row_start + x * 4;
            let r = buf[px] as u32;
            let g = buf[px + 1] as u32;
            let b = buf[px + 2] as u32;
            let a = buf[px + 3] as u32;
            let (r8, g8, b8) = unpremul_rgb(r, g, b, a);
            rgba.extend_from_slice(&[r8, g8, b8, a as u8]);
        }
    }
    rgba
}

#[inline]
fn decode_bgra_unpremultiplied(buf: &[u8], stride: usize, width: u32, height: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height as usize {
        let row_start = y * stride;
        for x in 0..width as usize {
            let px = row_start + x * 4;
            let b = buf[px];
            let g = buf[px + 1];
            let r = buf[px + 2];
            let a = buf[px + 3];
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    rgba
}

#[inline]
fn decode_rgba_unpremultiplied(buf: &[u8], stride: usize, width: u32, height: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height as usize {
        let row_start = y * stride;
        for x in 0..width as usize {
            let px = row_start + x * 4;
            rgba.extend_from_slice(&buf[px..px + 4]);
        }
    }
    rgba
}

#[inline]
fn unpremul_rgb(r: u32, g: u32, b: u32, a: u32) -> (u8, u8, u8) {
    if a == 0 {
        (0, 0, 0)
    } else if a == 255 {
        (r as u8, g as u8, b as u8)
    } else {
        (
            unpremultiply(r, a),
            unpremultiply(g, a),
            unpremultiply(b, a),
        )
    }
}

#[inline]
fn unpremultiply(channel: u32, alpha: u32) -> u8 {
    (((channel * 255) + (alpha / 2)) / alpha).min(255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_premul_opaque_red_decodes() {
        let buf = [0u8, 0, 255, 255];
        let out = decode_bgra_premultiplied(&buf, 4, 1, 1);
        assert_eq!(out, vec![255, 0, 0, 255]);
    }

    #[test]
    fn bgra_premul_halfalpha_red_unpremultiplies() {
        let buf = [0u8, 0, 128, 128];
        let out = decode_bgra_premultiplied(&buf, 4, 1, 1);
        assert_eq!(out, vec![255, 0, 0, 128]);
    }

    #[test]
    fn rgba_unpremul_passthrough() {
        let buf = [42u8, 99, 200, 220];
        let out = decode_rgba_unpremultiplied(&buf, 4, 1, 1);
        assert_eq!(out, vec![42, 99, 200, 220]);
    }

    #[test]
    fn bgra_unpremul_swaps_channels() {
        let buf = [10u8, 20, 30, 40];
        let out = decode_bgra_unpremultiplied(&buf, 4, 1, 1);
        assert_eq!(out, vec![30, 20, 10, 40]);
    }

    #[test]
    fn decode_memory_format_dispatches_known_formats() {
        let bgra_pre = [0u8, 0, 255, 255];
        let rgba_pre = [255u8, 0, 0, 255];
        let bgra = [10u8, 20, 30, 40];
        let rgba = [11u8, 22, 33, 44];

        let out1 =
            decode_memory_format(&bgra_pre, 4, 1, 1, gdk::MemoryFormat::B8g8r8a8Premultiplied);
        assert_eq!(out1, Some(vec![255, 0, 0, 255]));
        let out2 =
            decode_memory_format(&rgba_pre, 4, 1, 1, gdk::MemoryFormat::R8g8b8a8Premultiplied);
        assert_eq!(out2, Some(vec![255, 0, 0, 255]));
        let out3 = decode_memory_format(&bgra, 4, 1, 1, gdk::MemoryFormat::B8g8r8a8);
        assert_eq!(out3, Some(vec![30, 20, 10, 40]));
        let out4 = decode_memory_format(&rgba, 4, 1, 1, gdk::MemoryFormat::R8g8b8a8);
        assert_eq!(out4, Some(vec![11, 22, 33, 44]));
    }

    #[test]
    fn decode_memory_format_returns_none_for_unhandled() {
        let buf = vec![0u8; 16];
        let out = decode_memory_format(&buf, 8, 1, 1, gdk::MemoryFormat::R16g16b16a16Float);
        assert!(out.is_none());
    }
}
