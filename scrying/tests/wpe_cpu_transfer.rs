#[cfg(all(target_os = "linux", feature = "wpe"))]
mod native_gate {
    use dpi::PhysicalSize;
    use scrying::wgpu;
    use scrying::wpe_producer::{WpeProducer, WpeProducerConfig};
    use scrying::{
        FrameTransfer, HostWgpuContext, InteropError, TextureImporter, WebSurfaceFrame,
        WebSurfaceProducer, WgpuTextureImporter,
    };

    pub(super) fn run() {
        let mut config = WpeProducerConfig::new(
            PhysicalSize::new(256, 256),
            std::env::temp_dir().join("scrying-wpe-cpu-transfer"),
        );
        config.frame_timeout = std::time::Duration::from_secs(10);
        let mut producer = match WpeProducer::new(config) {
            Ok(producer) => producer,
            Err(error) => {
                eprintln!("SKIP: WPE producer could not start: {error}");
                return;
            },
        };
        let html = "<!doctype html><html><body style='margin:0;background:#1e90ff;width:100vw;height:100vh'></body></html>";
        if let Err(error) = producer.navigate_to_string(html, std::time::Duration::from_secs(10)) {
            eprintln!("SKIP: WPE navigation failed: {error}");
            return;
        }

        let cpu_frame = match next_transfer_frame(&mut producer, FrameTransfer::CpuOnly) {
            Ok(frame) => frame,
            Err(error) => panic!("WPE CpuOnly acquisition failed: {error}"),
        };
        let (size, pixels, generation) = match cpu_frame {
            WebSurfaceFrame::CpuRgba {
                size,
                pixels,
                generation,
            } => (size, pixels, generation),
            other => panic!(
                "CpuOnly produced the wrong frame mode: {}",
                other.mode() as u8
            ),
        };
        assert!(size.width > 0 && size.height > 0);
        assert_eq!(pixels.dimensions(), (size.width, size.height));
        assert!(
            generation > 0,
            "CPU frame should carry a producer generation"
        );

        let Some(host) = make_vulkan_host() else {
            eprintln!("SKIP: no Vulkan device with WPE DMABUF extensions");
            return;
        };
        let importer = WgpuTextureImporter::new(host);
        producer
            .navigate_to_string(html, std::time::Duration::from_secs(10))
            .expect("request a fresh WPE frame for the tagged native import");
        let (_native, native_path) =
            poll_import_with_path(&importer, &mut producer, FrameTransfer::GpuOnly)
                .expect("GpuOnly should import the native WPE DMABUF");
        assert_eq!(native_path, scrying::TransferPath::Gpu);
        let unchanged_static_page =
            importer.try_import_from_producer_with_path(&mut producer, FrameTransfer::PreferGpu);
        assert!(
            matches!(unchanged_static_page, Ok(None)),
            "a consumed static native publication must not be reclassified as a fresh CPU frame"
        );
        let changed_html = "<!doctype html><html><body style='margin:0;background:#ed6237;width:100vw;height:100vh'></body></html>";
        producer
            .navigate_to_string(changed_html, std::time::Duration::from_secs(10))
            .expect("request a fresh WPE frame for the preferred Vulkan path");
        let (_preferred_native, preferred_native_path) =
            poll_import_with_path(&importer, &mut producer, FrameTransfer::PreferGpu)
                .expect("PreferGpu should prefer importable WPE DMABUF on Vulkan");
        assert_eq!(preferred_native_path, scrying::TransferPath::Gpu);
        let rejected = importer.import_surface_frame(
            WebSurfaceFrame::CpuRgba {
                size,
                pixels: pixels.clone(),
                generation,
            },
            FrameTransfer::GpuOnly,
        );
        assert!(matches!(
            rejected,
            Err(InteropError::UnsupportedTransfer {
                requested: FrameTransfer::GpuOnly,
                frame_kind: "CPU"
            })
        ));

        let uploaded = importer
            .import_surface_frame(
                WebSurfaceFrame::CpuRgba {
                    size,
                    pixels,
                    generation,
                },
                FrameTransfer::CpuOnly,
            )
            .expect("CpuOnly should upload the WPE pixels to a host-owned wgpu texture");
        assert_eq!(uploaded.size, size);
        assert_eq!(uploaded.format, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(uploaded.generation, generation);

        let capabilities = producer.capabilities();
        let mut cpu_only = CpuOnlyProducer::new(&capabilities);
        let (preferred, path) = importer
            .import_from_producer_with_path(&mut cpu_only, FrameTransfer::PreferGpu)
            .expect(
                "PreferGpu should retry through CPU pixels when GPU acquisition is unavailable",
            );
        assert_eq!(path, scrying::TransferPath::Cpu);
        assert_eq!(preferred.size, PhysicalSize::new(2, 2));
        assert_eq!(preferred.format, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(
            cpu_only.requests,
            vec![FrameTransfer::PreferGpu, FrameTransfer::CpuOnly]
        );

        let mut pending = CpuOnlyProducer::pending(&capabilities);
        let pending_result =
            importer.import_from_producer_with_path(&mut pending, FrameTransfer::PreferGpu);
        assert!(matches!(
            pending_result,
            Err(scrying::WebSurfaceError::NotReady(_))
        ));
        assert_eq!(pending.requests, vec![FrameTransfer::PreferGpu]);

        producer
            .navigate_to_string(html, std::time::Duration::from_secs(10))
            .expect("request a fresh WPE frame for strict reverse-direction refusal");
        let native = next_native_frame(&mut producer);
        let refused = importer.import_surface_frame(native, FrameTransfer::CpuOnly);
        assert!(matches!(
            refused,
            Err(InteropError::UnsupportedTransfer {
                requested: FrameTransfer::CpuOnly,
                frame_kind: "native GPU"
            })
        ));

        if let Some(gl_host) = make_gl_host() {
            producer
                .navigate_to_string(html, std::time::Duration::from_secs(10))
                .expect("request a fresh WPE frame for forced host-backend mismatch");
            let gl_importer = WgpuTextureImporter::new(gl_host);
            let (fallback, path) =
                poll_import_with_path(&gl_importer, &mut producer, FrameTransfer::PreferGpu)
                    .expect(
                        "PreferGpu should use WPE CPU pixels after Vulkan import is rejected on GL",
                    );
            assert_eq!(path, scrying::TransferPath::Cpu);
            assert_eq!(fallback.format, wgpu::TextureFormat::Rgba8Unorm);
            assert!(fallback.size.width > 0 && fallback.size.height > 0);
            eprintln!(
                "SCRY_TRANSFER_WPE_FORCED_FALLBACK size={}x{} generation={}",
                fallback.size.width, fallback.size.height, fallback.generation
            );
            if std::env::args().any(|arg| arg == "--stress-test") {
                run_stress(&mut producer, &gl_importer);
            }
        } else {
            eprintln!("SKIP: Mesa GL adapter unavailable for forced WPE import fallback");
        }
        eprintln!(
            "SCRY_TRANSFER_WPE_CPU_OK size={}x{} generation={} format={:?}",
            size.width, size.height, generation, uploaded.format
        );
        eprintln!("NATIVE WPE CPU TRANSFER GATE PASS");
    }

    fn make_vulkan_host() -> Option<HostWgpuContext> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            flags: wgpu::InstanceFlags::VALIDATION,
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
        let descriptor = wgpu::DeviceDescriptor {
            label: Some("wpe_cpu_transfer_device"),
            ..Default::default()
        };
        match scrying::build_dmabuf_capable_device(&adapter, &descriptor) {
            Ok((device, queue)) => Some(HostWgpuContext::new(device, queue)),
            Err(error) => {
                eprintln!("SKIP: WPE-compatible Vulkan device unavailable: {error}");
                None
            },
        }
    }

    fn make_gl_host() -> Option<HostWgpuContext> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::GL,
            flags: wgpu::InstanceFlags::empty(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions::default(),
            display: None,
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
            #[cfg(feature = "wgpu-30")]
            apply_limit_buckets: false,
        }))
        .ok()?;
        let descriptor = wgpu::DeviceDescriptor {
            label: Some("wpe_cpu_fallback_gl_device"),
            ..Default::default()
        };
        match pollster::block_on(adapter.request_device(&descriptor)) {
            Ok((device, queue)) => Some(HostWgpuContext::new(device, queue)),
            Err(error) => {
                eprintln!("SKIP: Mesa GL device unavailable: {error}");
                None
            },
        }
    }

    fn run_stress(producer: &mut WpeProducer, importer: &WgpuTextureImporter) {
        let animated_html = "<!doctype html><html><head><style>html,body{margin:0;width:100%;height:100%}body{animation:colors 1s steps(1,end) infinite}@keyframes colors{0%,49%{background:#1e90ff}50%,100%{background:#ed6237}}</style></head><body></body></html>";
        producer
            .navigate_to_string(animated_html, std::time::Duration::from_secs(10))
            .expect("load animated WPE page for the CPU-fallback soak");
        let mut frames = 0u64;
        let mut started = None;
        let mut last_heartbeat = std::time::Instant::now();
        loop {
            let imported = match importer.import_from_producer(producer, FrameTransfer::PreferGpu) {
                Ok(imported) => imported,
                Err(scrying::WebSurfaceError::NotReady(_)) => continue,
                Err(error) => panic!("WPE PreferGpu fallback failed on GL: {error}"),
            };
            assert_eq!(imported.format, wgpu::TextureFormat::Rgba8Unorm);
            frames += 1;
            let now = std::time::Instant::now();
            let began = *started.get_or_insert(now);
            if last_heartbeat.elapsed() >= std::time::Duration::from_secs(5) {
                println!("SCRY_STRESS frames={frames}");
                last_heartbeat = now;
            }
            if began.elapsed() >= std::time::Duration::from_secs(600) {
                println!(
                    "SCRY_STRESS_DONE frames={frames} elapsed_ms={}",
                    began.elapsed().as_millis()
                );
                return;
            }
        }
    }

    struct CpuOnlyProducer {
        capabilities: scrying::WebSurfaceCapabilities,
        requests: Vec<FrameTransfer>,
        generation: u64,
        gpu_pending: bool,
    }

    fn next_native_frame(producer: &mut WpeProducer) -> WebSurfaceFrame {
        next_transfer_frame(producer, FrameTransfer::GpuOnly).expect("WPE GPU frame")
    }

    fn next_transfer_frame(
        producer: &mut dyn WebSurfaceProducer,
        transfer: FrameTransfer,
    ) -> Result<WebSurfaceFrame, scrying::WebSurfaceError> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match producer.try_acquire_frame_with_transfer(transfer)? {
                Some(frame) => return Ok(frame),
                None => {},
            }
            if std::time::Instant::now() >= deadline {
                return Err(scrying::WebSurfaceError::NotReady(
                    "WPE transfer poll timed out",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn poll_import_with_path(
        importer: &WgpuTextureImporter,
        producer: &mut dyn WebSurfaceProducer,
        transfer: FrameTransfer,
    ) -> Result<(scrying::ImportedTexture, scrying::TransferPath), scrying::WebSurfaceError> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match importer.try_import_from_producer_with_path(producer, transfer)? {
                Some(result) => return Ok(result),
                None if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                },
                None => {
                    return Err(scrying::WebSurfaceError::NotReady(
                        "WPE import poll timed out",
                    ));
                },
            }
        }
    }

    impl CpuOnlyProducer {
        fn new(capabilities: &scrying::WebSurfaceCapabilities) -> Self {
            Self {
                capabilities: capabilities.clone(),
                requests: Vec::new(),
                generation: 0,
                gpu_pending: false,
            }
        }

        fn pending(capabilities: &scrying::WebSurfaceCapabilities) -> Self {
            Self {
                gpu_pending: true,
                ..Self::new(capabilities)
            }
        }

        fn cpu_frame(&mut self) -> WebSurfaceFrame {
            self.generation += 1;
            WebSurfaceFrame::CpuRgba {
                size: PhysicalSize::new(2, 2),
                pixels: image::RgbaImage::from_pixel(2, 2, image::Rgba([30, 144, 255, 255])),
                generation: self.generation,
            }
        }
    }

    impl WebSurfaceProducer for CpuOnlyProducer {
        fn capabilities(&self) -> scrying::WebSurfaceCapabilities {
            self.capabilities.clone()
        }

        fn acquire_frame(&mut self) -> Result<WebSurfaceFrame, scrying::WebSurfaceError> {
            Ok(self.cpu_frame())
        }

        fn acquire_frame_with_transfer(
            &mut self,
            transfer: FrameTransfer,
        ) -> Result<WebSurfaceFrame, scrying::WebSurfaceError> {
            self.requests.push(transfer);
            match transfer {
                FrameTransfer::PreferGpu if self.gpu_pending => {
                    Err(scrying::WebSurfaceError::NotReady("native frame pending"))
                },
                FrameTransfer::PreferGpu | FrameTransfer::GpuOnly => {
                    Err(scrying::WebSurfaceError::UnsupportedTransfer {
                        requested: transfer,
                        backend: "CPU-only test producer",
                        reason: "native GPU frames are unavailable".into(),
                    })
                },
                FrameTransfer::CpuOnly => Ok(self.cpu_frame()),
            }
        }
    }
}

fn main() {
    if !std::env::args().any(|arg| arg == "--ignored") {
        println!("ignored native WPE CPU gate (requires --ignored)");
        return;
    }
    #[cfg(all(target_os = "linux", feature = "wpe"))]
    native_gate::run();
}
