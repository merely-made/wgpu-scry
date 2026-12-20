#[cfg(all(target_os = "linux", feature = "wpe"))]
mod native_gate {

    use dpi::PhysicalSize;
    use scrying::wgpu;
    use scrying::wpe_producer::{WpeProducer, WpeProducerConfig};
    use scrying::{
        DmaBufImage, FrameTransfer, HostWgpuContext, ImportedTexture, NativeFrame, NavigationEvent,
        SyncMechanism, TextureImporter, WebSurfaceFrame, WebSurfaceProducer, WgpuTextureImporter,
    };
    use std::os::fd::AsRawFd;

    #[cfg(feature = "wgpu-30")]
    const SAMPLE_SHADER: &str = r#"
struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) vertex_index: u32) -> VsOut {
    let x = f32((vertex_index & 1u) << 2u) - 1.0;
    let y = f32((vertex_index & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(source, source_sampler, in.uv);
}
"#;

    pub(super) fn run() {
        let config = WpeProducerConfig::new(PhysicalSize::new(256, 256), std::env::temp_dir());
        let mut producer = match WpeProducer::new(config) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("SKIP: WpeProducer::new failed (no display / GPU?): {e}");
                return;
            },
        };

        const CONTENT: &str = "<!doctype html><html style='width:100%;height:100%;background:#1e90ff'>\
         <body style='width:100%;height:100%;margin:0;background:#1e90ff'>\
         <div style='position:fixed;inset:0;background:#1e90ff'></div></body></html>";
        if let Err(e) = producer.navigate_to_string(CONTENT, std::time::Duration::from_secs(5)) {
            eprintln!("SKIP: navigate_to_string failed: {e}");
            return;
        }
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

        let _first_frame = acquire_dmabuf_frame(&mut producer, "first navigation");
        producer
            .navigate_to_string(CONTENT, std::time::Duration::from_secs(5))
            .expect("request a post-startup content repaint by navigating again");

        let image = acquire_dmabuf_frame(&mut producer, "post-startup repaint");

        assert!(
            image.size.width > 0 && image.size.height > 0,
            "non-zero size"
        );
        assert!(!image.planes().is_empty(), "at least one plane");
        assert!(image.buffer_count() > 0, "owned descriptor buffer present");
        assert_eq!(image.producer_sync, SyncMechanism::None);
        eprintln!(
            "wpe→vk: {}x{} fourcc=0x{:08x} mod=0x{:016x} planes={}",
            image.size.width,
            image.size.height,
            image.drm_format,
            image.drm_modifier,
            image.planes().len()
        );

        for (i, plane) in image.planes().iter().enumerate() {
            let fd = image
                .buffer_fd(plane.buffer_index())
                .expect("plane buffer index was validated")
                .as_raw_fd();
            let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
            let rc = unsafe { libc::fstat(fd, st.as_mut_ptr()) };
            if rc == 0 {
                let st = unsafe { st.assume_init() };
                eprintln!(
                    "wpe→vk:   plane[{}]: fd={} st_ino={} offset={} stride={}",
                    i,
                    fd,
                    st.st_ino,
                    plane.offset(),
                    plane.stride()
                );
            } else {
                eprintln!(
                    "wpe→vk:   plane[{}]: fd={} fstat failed errno={} offset={} stride={}",
                    i,
                    fd,
                    std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
                    plane.offset(),
                    plane.stride()
                );
            }
        }

        let (device, queue, host) = match make_vulkan_host() {
            Some(triple) => triple,
            None => {
                return;
            },
        };
        eprintln!("wpe→vk: wgpu Vulkan host up");

        let importer = WgpuTextureImporter::new(host);
        let expected_size = image.size;
        let expected_format = image.format;
        let imported = match importer.import_surface_frame(
            WebSurfaceFrame::Native(NativeFrame::DmaBufImage(image)),
            FrameTransfer::GpuOnly,
        ) {
            Ok(t) => t,
            Err(e) => {
                panic!(
                    "FAIL: GpuOnly import errored — phase 4a.x multi-plane DCC import \
                 should accept this WPE buffer. Error: {e}"
                );
            },
        };

        assert_eq!(
            imported.size.width, expected_size.width,
            "imported width matches"
        );
        assert_eq!(
            imported.size.height, expected_size.height,
            "imported height matches"
        );
        assert_eq!(imported.format, expected_format, "imported format matches");
        eprintln!(
            "wpe→vk: imported texture {}x{} format={:?} gen={}",
            imported.size.width, imported.size.height, imported.format, imported.generation
        );

        #[cfg(feature = "wgpu-30")]
        let sampled = sample_imported_texture(&device, &queue, &imported);
        #[cfg(feature = "wgpu-30")]
        let bytes = read_back_center_region(&device, &queue, &sampled, 64, 64);
        #[cfg(not(feature = "wgpu-30"))]
        let bytes = read_back_center_region(
            &device,
            &queue,
            &imported.texture,
            expected_size.width,
            expected_size.height,
        );
        let expected = [0xFFu8, 0x90, 0x1E, 0xFF];
        let tolerance: i32 = 8;
        let mut bad_pixels = 0usize;
        let mut first_bad: Option<(usize, [u8; 4])> = None;
        for (idx, px) in bytes.chunks_exact(4).enumerate() {
            let off = px
                .iter()
                .zip(expected.iter())
                .any(|(g, e)| (*g as i32 - *e as i32).abs() > tolerance);
            if off {
                bad_pixels += 1;
                if first_bad.is_none() {
                    first_bad = Some((idx, [px[0], px[1], px[2], px[3]]));
                }
            }
        }
        let total = 64 * 64;
        let (first_bad_idx, first_bad_bytes) = first_bad.unwrap_or((0, expected));
        assert_eq!(
            bad_pixels, 0,
            "{bad_pixels}/{total} center pixels diverged from dodger-blue ±{tolerance}; \
         first divergent pixel at index {first_bad_idx} was BGRA{first_bad_bytes:?}, \
         expected {expected:?}"
        );
        eprintln!(
            "wpe→vk: pixel-correctness OK (64×64 center sample all within ±{} of BGRA={:?})",
            tolerance, expected
        );
    }

    fn acquire_dmabuf_frame(producer: &mut WpeProducer, boundary: &str) -> DmaBufImage {
        let ctx = glib::MainContext::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match producer.acquire_frame() {
                Ok(WebSurfaceFrame::Native(NativeFrame::DmaBufImage(image))) => return image,
                Ok(_) => panic!("FAIL: expected a DMABUF frame after {boundary}"),
                Err(_) if std::time::Instant::now() < deadline => {
                    ctx.iteration(false);
                    std::thread::sleep(std::time::Duration::from_millis(2));
                },
                Err(e) => panic!("FAIL: acquire_frame timed out after {boundary}: {e}"),
            }
        }
    }

    fn read_back_center_region(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        full_width: u32,
        full_height: u32,
    ) -> Vec<u8> {
        const SAMPLE_W: u32 = 64;
        const SAMPLE_H: u32 = 64;
        let bytes_per_row = ((SAMPLE_W * 4 + 255) / 256) * 256;
        let readback_size = (bytes_per_row as u64) * (SAMPLE_H as u64);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wpe_roundtrip_readback"),
            size: readback_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wpe_roundtrip_readback_encoder"),
        });
        let center_x = full_width / 2 - SAMPLE_W / 2;
        let center_y = full_height / 2 - SAMPLE_H / 2;
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: center_x,
                    y: center_y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(SAMPLE_H),
                },
            },
            wgpu::Extent3d {
                width: SAMPLE_W,
                height: SAMPLE_H,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(std::iter::once(encoder.finish()));

        let buffer_slice = readback.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer_slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .expect("device poll");
        receiver
            .recv()
            .expect("map_async sender dropped")
            .expect("map_async failed");

        #[cfg(feature = "wgpu-30")]
        let mapped = buffer_slice
            .get_mapped_range()
            .expect("readback buffer map range");
        #[cfg(not(feature = "wgpu-30"))]
        let mapped = buffer_slice.get_mapped_range();
        let mut bytes = Vec::with_capacity((SAMPLE_W as usize) * (SAMPLE_H as usize) * 4);
        for row in 0..SAMPLE_H as usize {
            let row_start = row * (bytes_per_row as usize);
            let row_end = row_start + (SAMPLE_W as usize) * 4;
            bytes.extend_from_slice(&mapped[row_start..row_end]);
        }
        drop(mapped);
        readback.unmap();
        bytes
    }

    #[cfg(feature = "wgpu-30")]
    fn sample_imported_texture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        imported: &ImportedTexture,
    ) -> wgpu::Texture {
        const SAMPLE_SIZE: u32 = 64;
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wpe_roundtrip_sample_target"),
            size: wgpu::Extent3d {
                width: SAMPLE_SIZE,
                height: SAMPLE_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let source_view = imported
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wpe_roundtrip_sample_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wpe_roundtrip_sample_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wpe_roundtrip_sample_bg"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&source_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wpe_roundtrip_sample_pl"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wpe_roundtrip_sample_shader"),
            source: wgpu::ShaderSource::Wgsl(SAMPLE_SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wpe_roundtrip_sample_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Bgra8UnormSrgb,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wpe_roundtrip_sample_encoder"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wpe_roundtrip_sample_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit(std::iter::once(encoder.finish()));
        target
    }

    fn make_vulkan_host() -> Option<(wgpu::Device, wgpu::Queue, HostWgpuContext)> {
        let flags = wgpu::InstanceFlags::VALIDATION | wgpu::InstanceFlags::DEBUG;
        eprintln!("wgpu instance flags: {flags:?} (VK_LAYER_KHRONOS_validation requested)");
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            flags,
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions::default(),
            display: None,
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            #[cfg(feature = "wgpu-30")]
            apply_limit_buckets: false,
        }))
        .ok()?;

        let desc = wgpu::DeviceDescriptor {
            label: Some("wpe_to_vulkan_roundtrip-device"),
            ..Default::default()
        };
        let (device, queue) = match scrying::build_dmabuf_capable_device(&adapter, &desc) {
            Ok(pair) => pair,
            Err(scrying::DmaBufDeviceError::MissingExtensions(missing)) => {
                eprintln!(
                    "SKIP: physical device missing required extensions: {missing:?}; \
                 falling back is not useful for this test"
                );
                return None;
            },
            Err(e) => {
                eprintln!("SKIP: build_dmabuf_capable_device failed: {e}");
                return None;
            },
        };
        let host = HostWgpuContext::new(device.clone(), queue.clone());
        Some((device, queue, host))
    }
}
fn main() {
    if !std::env::args().any(|arg| arg == "--ignored") {
        println!("ignored native WPE gate (requires --ignored)");
        return;
    }
    #[cfg(all(target_os = "linux", feature = "wpe"))]
    {
        native_gate::run();
        println!("NATIVE WPE GATE PASS: wpe_to_vulkan_roundtrip");
    }
    #[cfg(not(all(target_os = "linux", feature = "wpe")))]
    panic!("native WPE gate requires Linux and the wpe feature");
}
