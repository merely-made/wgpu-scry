use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use scrying::webkit6_producer::{WebKit6Producer, WebKit6ProducerConfig};
use scrying::{Cookie, FrameTransfer, WebSurfaceError, WebSurfaceFrame, WebSurfaceProducer};

pub(super) fn run_transfer_test(
    producer: &mut WebKit6Producer,
) -> Result<WebSurfaceFrame, Box<dyn std::error::Error>> {
    let frame = poll_cpu_snapshot(producer)?;
    if !matches!(&frame, WebSurfaceFrame::CpuRgba { .. }) {
        return Err(format!("CpuOnly returned {:?}", frame.mode()).into());
    }
    match producer.try_acquire_frame_with_transfer(FrameTransfer::GpuOnly) {
        Err(WebSurfaceError::UnsupportedTransfer {
            requested: FrameTransfer::GpuOnly,
            ..
        }) => println!("PASS: GpuOnly refused CPU-only WebKitGTK 6 frame"),
        Err(error) => return Err(format!("unexpected GpuOnly error: {error}").into()),
        Ok(Some(frame)) => {
            return Err(format!("GpuOnly unexpectedly returned {:?}", frame.mode()).into());
        },
        Ok(None) => return Err("GpuOnly unexpectedly remained pending".into()),
    }
    Ok(frame)
}

fn poll_cpu_snapshot(
    producer: &mut dyn WebSurfaceProducer,
) -> Result<WebSurfaceFrame, WebSurfaceError> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut idle_ticks = 0u32;
    loop {
        match producer.try_acquire_frame_with_transfer(FrameTransfer::CpuOnly)? {
            Some(frame @ WebSurfaceFrame::CpuRgba { .. }) => {
                println!("PASS: async CpuOnly snapshot after {idle_ticks} idle polls");
                return Ok(frame);
            },
            Some(frame) => {
                return Err(WebSurfaceError::Platform(format!(
                    "CpuOnly polling returned {:?}",
                    frame.mode()
                )));
            },
            None => {
                idle_ticks = idle_ticks.saturating_add(1);
                let _ = glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            },
        }
        if Instant::now() >= deadline {
            return Err(WebSurfaceError::NotReady(
                "async WebKitGTK 6 CPU snapshot did not complete within 10 seconds",
            ));
        }
    }
}

pub(super) fn run_stress_test(
    producer: &mut WebKit6Producer,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::hash::{Hash, Hasher};

    let mut started_at = None;
    let mut heartbeat_at = Instant::now();
    let mut frames = 0u64;
    let mut messages = 0u64;
    let mut previous_frames = 0u64;
    let mut previous_messages = 0u64;
    let mut heartbeat_hash = None;
    let mut changed_frames = 0u64;
    let mut failures = 0u64;
    loop {
        let frame = producer.acquire_frame()?;
        let WebSurfaceFrame::CpuRgba { pixels, .. } = frame else {
            return Err(format!("stress expected CpuRgba, got {:?}", frame.mode()).into());
        };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        pixels.as_raw().hash(&mut hasher);
        let hash = hasher.finish();
        frames = frames.saturating_add(1);
        if heartbeat_hash.is_some_and(|previous| previous != hash) {
            changed_frames = changed_frames.saturating_add(1);
        }
        while producer.poll_web_message().is_some() {
            messages = messages.saturating_add(1);
        }
        let now = Instant::now();
        let started = *started_at.get_or_insert(now);
        if now.duration_since(heartbeat_at) >= Duration::from_secs(5) {
            if frames <= previous_frames
                || messages <= previous_messages
                || heartbeat_hash == Some(hash)
            {
                failures = failures.saturating_add(1);
            }
            println!("SCRY_STRESS frames={frames}");
            previous_frames = frames;
            previous_messages = messages;
            heartbeat_hash = Some(hash);
            heartbeat_at = now;
        }
        if now.duration_since(started) >= Duration::from_secs(600) {
            if frames > 0 && changed_frames > 0 && messages > 0 && failures == 0 {
                println!(
                    "SCRY_STRESS_DONE frames={frames} elapsed_ms={}",
                    now.duration_since(started).as_millis()
                );
                return Ok(());
            }
            return Err(format!(
                "SCRY_STRESS_FAIL frames={frames} messages={messages} failures={failures}"
            )
            .into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub(super) fn run_profile_test(size: PhysicalSize<u32>) -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!("scrying-profile-test-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root)?;
    }
    let dir_a = root.join("profile-a");
    let dir_b = root.join("profile-b");
    std::fs::create_dir_all(&dir_a)?;
    std::fs::create_dir_all(&dir_b)?;
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let a = WebKit6Producer::new(WebKit6ProducerConfig::new(size, &dir_a))?;
        let b = WebKit6Producer::new(WebKit6ProducerConfig::new(size, &dir_b))?;
        let url = "http://profile-isolation.test/";
        let expires_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs_f64()
            + 3600.0;
        let cookie = |value: &str| Cookie {
            name: "scrying_profile_isolation".into(),
            value: value.into(),
            domain: "profile-isolation.test".into(),
            path: "/".into(),
            expires_at: Some(expires_at),
            is_secure: false,
            is_http_only: false,
            same_site: None,
            partitioned: false,
        };
        a.set_cookie(&cookie("from-a"))?;
        let a_has = a
            .request_cookies_for_url(url)?
            .iter()
            .any(|c| c.name == "scrying_profile_isolation" && c.value == "from-a");
        let b_empty = !b
            .request_cookies_for_url(url)?
            .iter()
            .any(|c| c.name == "scrying_profile_isolation");
        b.set_cookie(&cookie("from-b"))?;
        let a_unchanged = a
            .request_cookies_for_url(url)?
            .iter()
            .any(|c| c.name == "scrying_profile_isolation" && c.value == "from-a");
        let b_has = b
            .request_cookies_for_url(url)?
            .iter()
            .any(|c| c.name == "scrying_profile_isolation" && c.value == "from-b");
        drop(a);
        let a = WebKit6Producer::new(WebKit6ProducerConfig::new(size, &dir_a))?;
        let a_persisted = a
            .request_cookies_for_url(url)?
            .iter()
            .any(|c| c.name == "scrying_profile_isolation" && c.value == "from-a");
        drop(b);
        let b = WebKit6Producer::new(WebKit6ProducerConfig::new(size, &dir_b))?;
        let b_persisted = b
            .request_cookies_for_url(url)?
            .iter()
            .any(|c| c.name == "scrying_profile_isolation" && c.value == "from-b");
        a.delete_cookie(&cookie("from-a"))?;
        b.delete_cookie(&cookie("from-b"))?;
        if a_has && b_empty && a_unchanged && b_has && a_persisted && b_persisted {
            println!(
                "PASS: persistent cookies are isolated across separate producer data directories and survive producer recreation"
            );
            Ok(())
        } else {
            Err(format!("FAIL: profile cookie isolation a_has={a_has} b_empty={b_empty} a_unchanged={a_unchanged} b_has={b_has} a_persisted={a_persisted} b_persisted={b_persisted}").into())
        }
    })();
    std::fs::remove_dir_all(&root)?;
    result
}
