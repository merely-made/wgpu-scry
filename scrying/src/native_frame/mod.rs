mod error;
mod sync;

#[cfg(target_os = "linux")]
pub(crate) mod dmabuf;

#[cfg(target_os = "windows")]
mod sync_dx12;

#[cfg(target_os = "macos")]
mod metal;

#[cfg(target_os = "macos")]
mod sync_metal;

use dpi::PhysicalSize;

pub use error::{InteropError, UnsupportedReason};
pub use sync::{
    ExplicitExternalSemaphoreSynchronizer, ImplicitOnlySynchronizer, InteropSynchronizer,
    NoopSynchronizer, SyncMechanism,
};

#[cfg(target_os = "windows")]
pub use sync_dx12::Dx12FenceSynchronizer;

#[cfg(target_os = "macos")]
pub use sync_metal::MetalSharedEventSynchronizer;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum InteropBackend {
    Vulkan,
    Metal,
    Dx12,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum NativeFrameKind {
    Dx12SharedTexture,
    MetalTextureRef,
    DmaBufImage,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CapabilityStatus {
    Supported,
    Partial(&'static str),
    Unsupported(UnsupportedReason),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProducerCapabilities {
    pub supported_frames: Vec<NativeFrameKind>,
}

#[derive(Clone, Debug)]
pub struct HostWgpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub backend: InteropBackend,
}

impl HostWgpuContext {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        Self {
            backend: detect_backend(&device),
            device,
            queue,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ImportOptions {
    pub allow_copy_fallback: bool,
}

impl ImportOptions {
    pub const fn transfer(&self) -> crate::FrameTransfer {
        if self.allow_copy_fallback {
            crate::FrameTransfer::PreferGpu
        } else {
            crate::FrameTransfer::GpuOnly
        }
    }
}

#[derive(Debug)]
pub struct ImportedTexture {
    pub texture: wgpu::Texture,
    pub format: wgpu::TextureFormat,
    pub size: PhysicalSize<u32>,
    pub generation: u64,
    pub consumer_sync: SyncMechanism,
}

#[derive(Debug)]
pub struct Dx12SharedTexture {
    pub size: PhysicalSize<u32>,
    pub format: wgpu::TextureFormat,
    pub generation: u64,
    pub producer_sync: SyncMechanism,
    pub fence_value: u64,
    #[cfg(target_os = "windows")]
    pub(crate) resource: grafting::Dx12SharedResource,
}

#[cfg(target_os = "windows")]
pub use grafting::Dx12SharedResource;

impl Dx12SharedTexture {
    #[cfg(target_os = "windows")]
    pub(crate) fn from_resource(
        size: PhysicalSize<u32>,
        format: wgpu::TextureFormat,
        generation: u64,
        producer_sync: SyncMechanism,
        fence_value: u64,
        resource: grafting::Dx12SharedResource,
    ) -> Self {
        Self {
            size,
            format,
            generation,
            producer_sync,
            fence_value,
            resource,
        }
    }

    #[cfg(target_os = "windows")]
    pub fn from_owned_handle(
        size: PhysicalSize<u32>,
        format: wgpu::TextureFormat,
        generation: u64,
        producer_sync: SyncMechanism,
        fence_value: u64,
        handle: std::os::windows::io::OwnedHandle,
    ) -> Self {
        Self::from_resource(
            size,
            format,
            generation,
            producer_sync,
            fence_value,
            grafting::Dx12SharedResource::from_owned_handle(handle),
        )
    }

    #[deprecated(note = "adopt the handle as an `OwnedHandle` and use `from_owned_handle`")]
    #[cfg(target_os = "windows")]
    pub unsafe fn from_raw_owned_handle(
        size: PhysicalSize<u32>,
        format: wgpu::TextureFormat,
        generation: u64,
        producer_sync: SyncMechanism,
        fence_value: u64,
        handle: *mut std::ffi::c_void,
    ) -> Option<Self> {
        if handle.is_null() {
            return None;
        }
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        Some(Self::from_owned_handle(
            size,
            format,
            generation,
            producer_sync,
            fence_value,
            handle,
        ))
    }
}

#[derive(Debug)]
pub struct MetalTextureRef {
    pub size: PhysicalSize<u32>,
    pub format: wgpu::TextureFormat,
    pub generation: u64,
    pub producer_sync: SyncMechanism,
    #[cfg(target_os = "macos")]
    pub(crate) raw_metal_texture:
        objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLTexture>>,
    pub signal_value: u64,
}

#[cfg(target_os = "macos")]
impl MetalTextureRef {
    pub fn from_retained(
        size: PhysicalSize<u32>,
        format: wgpu::TextureFormat,
        generation: u64,
        producer_sync: SyncMechanism,
        signal_value: u64,
        raw_metal_texture: objc2::rc::Retained<
            objc2::runtime::ProtocolObject<dyn objc2_metal::MTLTexture>,
        >,
    ) -> Self {
        Self {
            size,
            format,
            generation,
            producer_sync,
            raw_metal_texture,
            signal_value,
        }
    }

    pub fn into_retained(
        self,
    ) -> objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLTexture>> {
        self.raw_metal_texture
    }

    #[deprecated(note = "adopt the retain as a `Retained` and use `from_retained`")]
    pub unsafe fn from_raw_retained(
        size: PhysicalSize<u32>,
        format: wgpu::TextureFormat,
        generation: u64,
        producer_sync: SyncMechanism,
        signal_value: u64,
        raw_metal_texture: *mut std::ffi::c_void,
    ) -> Option<Self> {
        let raw_metal_texture = unsafe {
            objc2::rc::Retained::from_raw(
                raw_metal_texture
                    .cast::<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLTexture>>(),
            )
        }?;
        Some(Self::from_retained(
            size,
            format,
            generation,
            producer_sync,
            signal_value,
            raw_metal_texture,
        ))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DmaBufPlane {
    buffer_index: usize,
    offset: u32,
    stride: u32,
}

impl DmaBufPlane {
    pub fn new(buffer_index: usize, offset: u32, stride: u32) -> Self {
        Self {
            buffer_index,
            offset,
            stride,
        }
    }

    pub fn buffer_index(&self) -> usize {
        self.buffer_index
    }

    pub fn offset(&self) -> u32 {
        self.offset
    }

    pub fn stride(&self) -> u32 {
        self.stride
    }
}

#[derive(Debug)]
pub struct DmaBufImage {
    pub size: PhysicalSize<u32>,
    pub format: wgpu::TextureFormat,
    pub drm_format: u32,
    pub drm_modifier: u64,
    planes: Vec<DmaBufPlane>,
    pub generation: u64,
    pub producer_sync: SyncMechanism,
    #[cfg(target_os = "linux")]
    buffers: Vec<std::os::fd::OwnedFd>,
    #[cfg(target_os = "linux")]
    semaphore: Option<std::os::fd::OwnedFd>,
}

impl DmaBufImage {
    pub fn planes(&self) -> &[DmaBufPlane] {
        &self.planes
    }
}

#[cfg(target_os = "linux")]
impl DmaBufImage {
    pub fn from_owned_buffers(
        size: PhysicalSize<u32>,
        format: wgpu::TextureFormat,
        drm_format: u32,
        drm_modifier: u64,
        buffers: Vec<std::os::fd::OwnedFd>,
        planes: Vec<DmaBufPlane>,
        generation: u64,
        producer_sync: SyncMechanism,
        semaphore: Option<std::os::fd::OwnedFd>,
    ) -> Result<Self, InteropError> {
        if size.width == 0 || size.height == 0 {
            return Err(InteropError::InvalidFrame("DMABUF image has zero size"));
        }
        if planes.is_empty() {
            return Err(InteropError::InvalidFrame("DMABUF image has no planes"));
        }
        if buffers.is_empty() {
            return Err(InteropError::InvalidFrame(
                "DMABUF image has no descriptor buffers",
            ));
        }
        if planes
            .iter()
            .any(|plane| plane.buffer_index >= buffers.len())
        {
            return Err(InteropError::InvalidFrame(
                "DMABUF plane buffer index is out of range",
            ));
        }
        Ok(Self {
            size,
            format,
            drm_format,
            drm_modifier,
            planes,
            generation,
            producer_sync,
            buffers,
            semaphore,
        })
    }

    #[deprecated(note = "adopt the descriptors as `OwnedFd`s and use `from_owned_buffers`")]
    pub unsafe fn from_owned_raw_buffers(
        size: PhysicalSize<u32>,
        format: wgpu::TextureFormat,
        drm_format: u32,
        drm_modifier: u64,
        raw_buffers: Vec<i32>,
        planes: Vec<DmaBufPlane>,
        generation: u64,
        producer_sync: SyncMechanism,
        semaphore_fd: Option<i32>,
    ) -> Result<Self, InteropError> {
        use std::os::fd::FromRawFd;

        let mut custody = RawFdCustody::new(&raw_buffers, semaphore_fd);
        if raw_buffers.iter().any(|fd| *fd < 0) || semaphore_fd.is_some_and(|fd| fd < 0) {
            return Err(InteropError::InvalidFrame(
                "owned raw descriptors must be non-negative",
            ));
        }
        let mut unique = raw_buffers.clone();
        unique.sort_unstable();
        unique.dedup();
        if unique.len() != raw_buffers.len() || semaphore_fd.is_some_and(|fd| unique.contains(&fd))
        {
            return Err(InteropError::InvalidFrame(
                "owned raw descriptors must not alias",
            ));
        }
        let buffers = raw_buffers
            .into_iter()
            .map(|fd| {
                custody.disarm(fd);
                unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) }
            })
            .collect();
        let semaphore = semaphore_fd.map(|fd| {
            custody.disarm(fd);
            unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) }
        });
        Self::from_owned_buffers(
            size,
            format,
            drm_format,
            drm_modifier,
            buffers,
            planes,
            generation,
            producer_sync,
            semaphore,
        )
    }

    pub fn buffer_count(&self) -> usize {
        self.buffers.len()
    }

    pub fn buffer_fd(&self, buffer_index: usize) -> Option<std::os::fd::BorrowedFd<'_>> {
        use std::os::fd::AsFd;
        self.buffers.get(buffer_index).map(|fd| fd.as_fd())
    }

    pub fn semaphore_fd(&self) -> Option<i32> {
        use std::os::fd::AsRawFd;
        self.semaphore.as_ref().map(|fd| fd.as_raw_fd())
    }

    pub(crate) fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
    }

    pub(crate) fn set_producer_sync(&mut self, producer_sync: SyncMechanism) {
        self.producer_sync = producer_sync;
    }

    pub(crate) fn into_graft_import(
        self,
        drm_modifier: u64,
    ) -> Result<
        (
            grafting::vulkan_dmabuf::VulkanDmaBufImport,
            Option<std::os::fd::OwnedFd>,
        ),
        InteropError,
    > {
        let Self {
            size,
            format,
            drm_format,
            drm_modifier: _original_drm_modifier,
            planes,
            semaphore,
            buffers,
            ..
        } = self;
        let graft_planes = planes
            .iter()
            .map(|plane| grafting::vulkan_dmabuf::VulkanDmaBufPlane {
                buffer_index: plane.buffer_index,
                offset: u64::from(plane.offset),
                stride: u64::from(plane.stride),
            })
            .collect();
        let frame = grafting::vulkan_dmabuf::VulkanDmaBufImport::new(
            size,
            format,
            drm_format,
            drm_modifier,
            buffers,
            graft_planes,
            grafting::vulkan_dmabuf::VulkanDmaBufQueueOwnership::Foreign,
        )
        .map_err(|error| InteropError::Vulkan(error.to_string()))?;
        Ok((frame, semaphore))
    }
}

#[cfg(target_os = "linux")]
struct RawFdCustody {
    raw_fds: Vec<i32>,
}

#[cfg(target_os = "linux")]
impl RawFdCustody {
    fn new(raw_buffers: &[i32], semaphore_fd: Option<i32>) -> Self {
        let mut raw_fds = raw_buffers
            .iter()
            .copied()
            .chain(semaphore_fd)
            .filter(|fd| *fd >= 0)
            .collect::<Vec<_>>();
        raw_fds.sort_unstable();
        raw_fds.dedup();
        Self { raw_fds }
    }

    fn disarm(&mut self, raw_fd: i32) {
        if let Some(index) = self
            .raw_fds
            .iter()
            .position(|candidate| *candidate == raw_fd)
        {
            self.raw_fds.swap_remove(index);
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for RawFdCustody {
    fn drop(&mut self) {
        for raw_fd in &self.raw_fds {
            unsafe { libc::close(*raw_fd) };
        }
    }
}

#[non_exhaustive]
pub enum NativeFrame {
    Dx12SharedTexture(Dx12SharedTexture),
    MetalTextureRef(MetalTextureRef),
    DmaBufImage(DmaBufImage),
}

impl NativeFrame {
    pub fn kind(&self) -> NativeFrameKind {
        match self {
            NativeFrame::Dx12SharedTexture(_) => NativeFrameKind::Dx12SharedTexture,
            NativeFrame::MetalTextureRef(_) => NativeFrameKind::MetalTextureRef,
            NativeFrame::DmaBufImage(_) => NativeFrameKind::DmaBufImage,
        }
    }

    pub fn producer_sync(&self) -> SyncMechanism {
        match self {
            NativeFrame::Dx12SharedTexture(frame) => frame.producer_sync,
            NativeFrame::MetalTextureRef(frame) => frame.producer_sync,
            NativeFrame::DmaBufImage(frame) => frame.producer_sync,
        }
    }
}

pub trait TextureImporter {
    fn import_frame(
        &self,
        frame: NativeFrame,
        _options: &ImportOptions,
    ) -> Result<ImportedTexture, InteropError>;

    fn import_surface_frame(
        &self,
        frame: crate::WebSurfaceFrame,
        transfer: crate::FrameTransfer,
    ) -> Result<ImportedTexture, InteropError> {
        match frame {
            crate::WebSurfaceFrame::Native(frame) if transfer != crate::FrameTransfer::CpuOnly => {
                self.import_frame(frame, &ImportOptions::default())
            },
            crate::WebSurfaceFrame::Native(_) => Err(InteropError::UnsupportedTransfer {
                requested: transfer,
                frame_kind: "native GPU",
            }),
            crate::WebSurfaceFrame::CpuRgba { .. } | crate::WebSurfaceFrame::PngSnapshot { .. } => {
                Err(InteropError::UnsupportedTransfer {
                    requested: transfer,
                    frame_kind: "CPU",
                })
            },
            crate::WebSurfaceFrame::OverlayOnly => Err(InteropError::UnsupportedTransfer {
                requested: transfer,
                frame_kind: "overlay-only",
            }),
        }
    }
}

pub struct WgpuTextureImporter {
    host: HostWgpuContext,
    synchronizer: Box<dyn InteropSynchronizer>,
}

impl WgpuTextureImporter {
    pub fn new(host: HostWgpuContext) -> Self {
        #[cfg(target_os = "macos")]
        let synchronizer: Box<dyn InteropSynchronizer> = Box::new(MetalSharedEventSynchronizer);
        #[cfg(target_os = "linux")]
        let synchronizer: Box<dyn InteropSynchronizer> =
            Box::new(ExplicitExternalSemaphoreSynchronizer);
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let synchronizer: Box<dyn InteropSynchronizer> = Box::new(ImplicitOnlySynchronizer);
        Self { host, synchronizer }
    }

    pub fn with_synchronizer(
        host: HostWgpuContext,
        synchronizer: Box<dyn InteropSynchronizer>,
    ) -> Self {
        Self { host, synchronizer }
    }

    pub fn host(&self) -> &HostWgpuContext {
        &self.host
    }

    pub fn import_from_producer(
        &self,
        producer: &mut dyn crate::WebSurfaceProducer,
        transfer: crate::FrameTransfer,
    ) -> Result<ImportedTexture, crate::WebSurfaceError> {
        self.import_from_producer_with_path(producer, transfer)
            .map(|(texture, _path)| texture)
    }

    pub fn import_from_producer_with_path(
        &self,
        producer: &mut dyn crate::WebSurfaceProducer,
        transfer: crate::FrameTransfer,
    ) -> Result<(ImportedTexture, crate::TransferPath), crate::WebSurfaceError> {
        use crate::{FrameTransfer, WebSurfaceError};

        match transfer {
            FrameTransfer::GpuOnly => {
                let frame = producer.acquire_frame_with_transfer(FrameTransfer::GpuOnly)?;
                let imported = self
                    .import_surface_frame(frame, FrameTransfer::GpuOnly)
                    .map_err(WebSurfaceError::from)?;
                Ok((imported, crate::TransferPath::Gpu))
            },
            FrameTransfer::CpuOnly => {
                let frame = producer.acquire_frame_with_transfer(FrameTransfer::CpuOnly)?;
                let imported = self
                    .import_surface_frame(frame, FrameTransfer::CpuOnly)
                    .map_err(WebSurfaceError::from)?;
                Ok((imported, crate::TransferPath::Cpu))
            },
            FrameTransfer::PreferGpu => {
                let frame = match producer.acquire_frame_with_transfer(FrameTransfer::PreferGpu) {
                    Ok(frame) => frame,
                    Err(
                        WebSurfaceError::UnsupportedTransfer { .. } | WebSurfaceError::Platform(_),
                    ) => {
                        return self.import_cpu_fallback_with_path(producer);
                    },
                    Err(error) => return Err(error),
                };
                match frame {
                    crate::WebSurfaceFrame::Native(frame) => {
                        match self.import_frame(frame, &ImportOptions::default()) {
                            Ok(imported) => Ok((imported, crate::TransferPath::Gpu)),
                            Err(
                                InteropError::Unsupported(_)
                                | InteropError::UnsupportedTransfer { .. }
                                | InteropError::BackendMismatch { .. }
                                | InteropError::UnsupportedSynchronization(_)
                                | InteropError::Dx12(_)
                                | InteropError::Metal(_)
                                | InteropError::Vulkan(_),
                            ) => self.import_cpu_fallback_with_path(producer),
                            Err(error) => Err(error.into()),
                        }
                    },
                    frame @ (crate::WebSurfaceFrame::CpuRgba { .. }
                    | crate::WebSurfaceFrame::PngSnapshot { .. }) => {
                        let imported = self
                            .import_surface_frame(frame, FrameTransfer::CpuOnly)
                            .map_err(WebSurfaceError::from)?;
                        Ok((imported, crate::TransferPath::Cpu))
                    },
                    crate::WebSurfaceFrame::OverlayOnly => {
                        self.import_cpu_fallback_with_path(producer)
                    },
                }
            },
        }
    }

    pub fn try_import_from_producer_with_path(
        &self,
        producer: &mut dyn crate::WebSurfaceProducer,
        transfer: crate::FrameTransfer,
    ) -> Result<Option<(ImportedTexture, crate::TransferPath)>, crate::WebSurfaceError> {
        use crate::{FrameTransfer, WebSurfaceError};

        let acquired = match transfer {
            FrameTransfer::GpuOnly | FrameTransfer::CpuOnly | FrameTransfer::PreferGpu => {
                producer.try_acquire_frame_with_transfer(transfer)
            },
        };
        let acquired = match acquired {
            Ok(frame) => frame,
            Err(WebSurfaceError::NotReady(_)) => None,
            Err(error) => return Err(error),
        };
        let Some(frame) = acquired else {
            return Ok(None);
        };

        match transfer {
            FrameTransfer::GpuOnly => {
                let imported = self
                    .import_surface_frame(frame, FrameTransfer::GpuOnly)
                    .map_err(WebSurfaceError::from)?;
                Ok(Some((imported, crate::TransferPath::Gpu)))
            },
            FrameTransfer::CpuOnly => {
                let imported = self
                    .import_surface_frame(frame, FrameTransfer::CpuOnly)
                    .map_err(WebSurfaceError::from)?;
                Ok(Some((imported, crate::TransferPath::Cpu)))
            },
            FrameTransfer::PreferGpu => match frame {
                crate::WebSurfaceFrame::Native(frame) => {
                    match self.import_frame(frame, &ImportOptions::default()) {
                        Ok(imported) => Ok(Some((imported, crate::TransferPath::Gpu))),
                        Err(
                            InteropError::Unsupported(_)
                            | InteropError::UnsupportedTransfer { .. }
                            | InteropError::BackendMismatch { .. }
                            | InteropError::UnsupportedSynchronization(_)
                            | InteropError::Dx12(_)
                            | InteropError::Metal(_)
                            | InteropError::Vulkan(_),
                        ) => self.try_import_cpu_fallback_with_path(producer),
                        Err(error) => Err(error.into()),
                    }
                },
                frame @ (crate::WebSurfaceFrame::CpuRgba { .. }
                | crate::WebSurfaceFrame::PngSnapshot { .. }) => {
                    let imported = self
                        .import_surface_frame(frame, FrameTransfer::CpuOnly)
                        .map_err(WebSurfaceError::from)?;
                    Ok(Some((imported, crate::TransferPath::Cpu)))
                },
                crate::WebSurfaceFrame::OverlayOnly => {
                    self.try_import_cpu_fallback_with_path(producer)
                },
            },
        }
    }

    fn try_import_cpu_fallback_with_path(
        &self,
        producer: &mut dyn crate::WebSurfaceProducer,
    ) -> Result<Option<(ImportedTexture, crate::TransferPath)>, crate::WebSurfaceError> {
        let acquired = producer.try_acquire_frame_with_transfer(crate::FrameTransfer::CpuOnly);
        let acquired = match acquired {
            Ok(frame) => frame,
            Err(crate::WebSurfaceError::NotReady(_)) => None,
            Err(error) => return Err(error),
        };
        let Some(frame) = acquired else {
            return Ok(None);
        };
        let imported = self
            .import_surface_frame(frame, crate::FrameTransfer::CpuOnly)
            .map_err(crate::WebSurfaceError::from)?;
        Ok(Some((imported, crate::TransferPath::Cpu)))
    }

    pub fn import_from_producer_with_options(
        &self,
        producer: &mut dyn crate::WebSurfaceProducer,
        options: &ImportOptions,
    ) -> Result<ImportedTexture, crate::WebSurfaceError> {
        self.import_from_producer(producer, options.transfer())
    }

    fn import_cpu_fallback_with_path(
        &self,
        producer: &mut dyn crate::WebSurfaceProducer,
    ) -> Result<(ImportedTexture, crate::TransferPath), crate::WebSurfaceError> {
        let frame = producer.acquire_frame_with_transfer(crate::FrameTransfer::CpuOnly)?;
        let imported = self
            .import_surface_frame(frame, crate::FrameTransfer::CpuOnly)
            .map_err(crate::WebSurfaceError::from)?;
        Ok((imported, crate::TransferPath::Cpu))
    }

    fn upload_cpu_frame(
        &self,
        size: PhysicalSize<u32>,
        pixels: &image::RgbaImage,
        generation: u64,
    ) -> Result<ImportedTexture, InteropError> {
        if size.width == 0 || size.height == 0 {
            return Err(InteropError::InvalidFrame("CPU frame has zero dimensions"));
        }
        if pixels.dimensions() != (size.width, size.height) {
            return Err(InteropError::InvalidFrame(
                "CPU pixel dimensions do not match frame metadata",
            ));
        }
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = self.host.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scrying CPU frame upload"),
            size: wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        self.host.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 4),
                rows_per_image: Some(size.height),
            },
            wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
        );
        Ok(ImportedTexture {
            texture,
            format,
            size,
            generation,
            consumer_sync: SyncMechanism::None,
        })
    }
}

impl TextureImporter for WgpuTextureImporter {
    fn import_frame(
        &self,
        frame: NativeFrame,
        _options: &ImportOptions,
    ) -> Result<ImportedTexture, InteropError> {
        let producer_sync = frame.producer_sync();
        self.synchronizer.producer_complete(&frame, producer_sync)?;

        let imported = match frame {
            NativeFrame::Dx12SharedTexture(frame) => import_dx12_shared_texture(frame, &self.host),
            NativeFrame::MetalTextureRef(frame) => import_metal_texture_ref(frame, &self.host),
            NativeFrame::DmaBufImage(frame) => import_dmabuf_image(frame, &self.host),
        }?;

        self.synchronizer
            .consumer_ready(&imported, imported.consumer_sync)?;
        Ok(imported)
    }

    fn import_surface_frame(
        &self,
        frame: crate::WebSurfaceFrame,
        transfer: crate::FrameTransfer,
    ) -> Result<ImportedTexture, InteropError> {
        match frame {
            crate::WebSurfaceFrame::Native(frame) if transfer != crate::FrameTransfer::CpuOnly => {
                self.import_frame(frame, &ImportOptions::default())
            },
            crate::WebSurfaceFrame::Native(_) => Err(InteropError::UnsupportedTransfer {
                requested: transfer,
                frame_kind: "native GPU",
            }),
            crate::WebSurfaceFrame::CpuRgba {
                size,
                pixels,
                generation,
            } if transfer != crate::FrameTransfer::GpuOnly => {
                self.upload_cpu_frame(size, &pixels, generation)
            },
            crate::WebSurfaceFrame::PngSnapshot {
                size,
                bytes,
                generation,
            } if transfer != crate::FrameTransfer::GpuOnly => {
                let pixels = image::load_from_memory(&bytes)
                    .map_err(|_| InteropError::InvalidFrame("PNG frame could not be decoded"))?
                    .into_rgba8();
                self.upload_cpu_frame(size, &pixels, generation)
            },
            crate::WebSurfaceFrame::CpuRgba { .. } | crate::WebSurfaceFrame::PngSnapshot { .. } => {
                Err(InteropError::UnsupportedTransfer {
                    requested: transfer,
                    frame_kind: "CPU",
                })
            },
            crate::WebSurfaceFrame::OverlayOnly => Err(InteropError::UnsupportedTransfer {
                requested: transfer,
                frame_kind: "overlay-only",
            }),
        }
    }
}

fn import_dmabuf_image(
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] frame: DmaBufImage,
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] host: &HostWgpuContext,
) -> Result<ImportedTexture, InteropError> {
    #[cfg(target_os = "linux")]
    {
        return dmabuf::import(frame, host);
    }

    #[cfg(not(target_os = "linux"))]
    Err(InteropError::Unsupported(
        UnsupportedReason::HostBackendMismatch,
    ))
}

fn import_dx12_shared_texture(
    #[cfg_attr(not(target_os = "windows"), allow(unused_variables))] frame: Dx12SharedTexture,
    #[cfg_attr(not(target_os = "windows"), allow(unused_variables))] host: &HostWgpuContext,
) -> Result<ImportedTexture, InteropError> {
    #[cfg(target_os = "windows")]
    {
        if host.backend != InteropBackend::Dx12 {
            return Err(InteropError::BackendMismatch {
                expected: "Dx12",
                actual: "non-Dx12",
            });
        }

        let producer_sync = match frame.producer_sync {
            SyncMechanism::ExplicitFence => grafting::SyncMechanism::ExplicitFence,
            SyncMechanism::None => grafting::SyncMechanism::None,
            other => return Err(InteropError::UnsupportedSynchronization(other)),
        };
        let metadata = grafting::FrameMetadata {
            size: frame.size,
            format: frame.format,
            generation: frame.generation,
            producer_sync,
        };
        let g_host = grafting::HostWgpuContext::new(host.device.clone(), host.queue.clone());
        let g_frame =
            grafting::Dx12SharedTexture::new(metadata, frame.resource.clone(), frame.fence_value);
        let texture = grafting::import_dx12_shared_texture(g_frame, &g_host)
            .map_err(|e| InteropError::Dx12(e.to_string()))?;

        return Ok(ImportedTexture {
            texture,
            format: frame.format,
            size: frame.size,
            generation: frame.generation,
            consumer_sync: frame.producer_sync,
        });
    }

    #[cfg(not(target_os = "windows"))]
    Err(InteropError::Unsupported(
        UnsupportedReason::HostBackendMismatch,
    ))
}

fn import_metal_texture_ref(
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))] frame: MetalTextureRef,
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))] host: &HostWgpuContext,
) -> Result<ImportedTexture, InteropError> {
    #[cfg(target_os = "macos")]
    {
        metal::import(frame, host)
    }

    #[cfg(not(target_os = "macos"))]
    Err(InteropError::Unsupported(
        UnsupportedReason::HostBackendMismatch,
    ))
}

fn detect_backend(device: &wgpu::Device) -> InteropBackend {
    unsafe {
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "windows"))]
        if device.as_hal::<wgpu::wgc::api::Vulkan>().is_some() {
            return InteropBackend::Vulkan;
        }

        #[cfg(target_vendor = "apple")]
        if device.as_hal::<wgpu::wgc::api::Metal>().is_some() {
            return InteropBackend::Metal;
        }

        #[cfg(target_os = "windows")]
        if device.as_hal::<wgpu::wgc::api::Dx12>().is_some() {
            return InteropBackend::Dx12;
        }
    }

    InteropBackend::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn implicit_synchronizer_accepts_none() {
        assert!(ImplicitOnlySynchronizer::validate(SyncMechanism::None).is_ok());
    }

    #[test]
    fn implicit_synchronizer_rejects_explicit_fence() {
        assert!(matches!(
            ImplicitOnlySynchronizer::validate(SyncMechanism::ExplicitFence),
            Err(InteropError::UnsupportedSynchronization(
                SyncMechanism::ExplicitFence
            ))
        ));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn dmabuf_frame_reports_kind_and_sync() {
        use std::os::fd::FromRawFd;

        let _fd_lock = crate::lock_fd_table();
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        unsafe { libc::close(fds[1]) };
        let buffer = unsafe { std::os::fd::OwnedFd::from_raw_fd(fds[0]) };
        let frame = NativeFrame::DmaBufImage(
            DmaBufImage::from_owned_buffers(
                PhysicalSize::new(16, 16),
                wgpu::TextureFormat::Bgra8Unorm,
                0x34325241,
                0,
                vec![buffer],
                vec![DmaBufPlane::new(0, 0, 64)],
                1,
                SyncMechanism::ExplicitExternalSemaphore,
                None,
            )
            .expect("valid owned DMABUF frame"),
        );

        assert_eq!(frame.kind(), NativeFrameKind::DmaBufImage);
        assert_eq!(
            frame.producer_sync(),
            SyncMechanism::ExplicitExternalSemaphore
        );
    }
}
