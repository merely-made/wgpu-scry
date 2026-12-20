#![cfg(target_os = "linux")]

use std::process::ExitCode;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use scrying::wpe_producer::{WpeProducer, WpeProducerConfig};
use scrying::{NativeFrame, WebSurfaceCapabilities, WebSurfaceFrame, WebSurfaceProducer};

const DEFAULT_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>scrying wpe smoke</title></head>
<body style="margin:0;display:flex;align-items:center;justify-content:center;
height:100vh;background:linear-gradient(135deg,#0f172a,#7c3aed);color:#fde68a;
font:bold 64px system-ui,sans-serif">scrying &middot; wpe &middot; dmabuf</body></html>"#;

const STRESS_HTML: &str = r#"<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;width:100%;height:100%;display:grid;place-items:center;color:white;
font:32px system-ui;background:hsl(200 65% 30%)}
</style></head><body>WPE stress <span id="tick">0</span><script>
let n=0;setInterval(()=>{n++;document.body.style.background=`hsl(${n*31%360} 65% 30%)`;
document.querySelector('#tick').textContent=n},250);
setInterval(()=>window.chrome.webview.postMessage('stress:'+n),1000);
</script></body></html>"#;

const FRAME_ACQUIRE_BUDGET: Duration = Duration::from_secs(10);

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("demo-wpe: {err}");
            ExitCode::FAILURE
        }
    }
}

struct Args {
    url: Option<String>,
    snapshot_test: bool,
    probe_only: bool,
    stress_test: bool,
    width: u32,
    height: u32,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let mut args = std::env::args().skip(1);
        let mut out = Args {
            url: None,
            snapshot_test: false,
            probe_only: false,
            stress_test: false,
            width: 800,
            height: 600,
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--url" => out.url = Some(args.next().ok_or("--url needs a value")?),
                "--width" => {
                    out.width = args
                        .next()
                        .ok_or("--width needs a value")?
                        .parse()
                        .map_err(|e| format!("invalid --width: {e}"))?;
                }
                "--height" => {
                    out.height = args
                        .next()
                        .ok_or("--height needs a value")?
                        .parse()
                        .map_err(|e| format!("invalid --height: {e}"))?;
                }
                "--snapshot-test" => out.snapshot_test = true,
                "--probe-only" => out.probe_only = true,
                "--stress-test" => out.stress_test = true,
                "--help" | "-h" => {
                    println!(
                        "demo-wpe — WPEWebKit / WPEPlatform headless runtime probe for scrying\n\n\
                         USAGE: demo-wpe [--url URL] [--width N] [--height N]\n\
                                         [--snapshot-test] [--probe-only] [--stress-test]\n\n\
                         Default: navigate to an inline HTML page, acquire one DMABUF\n\
                         frame, print plane metadata, close plane fds, exit 0.\n\
                         --probe-only       print WebSurfaceCapabilities + exit 0\n\
                         --snapshot-test    exit 1 if no frame arrives within ~10 s\n\
                         --url URL          navigate to URL instead of inline HTML"
                    );
                    std::process::exit(0);
                }
                _ => return Err(format!("unknown arg: {arg}")),
            }
        }
        Ok(out)
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse().map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;

    let caps = WebSurfaceCapabilities::probe(None);
    println!("backend: {:?}", caps.backend);
    println!("preferred mode: {:?}", caps.preferred_mode);
    println!("CPU snapshot: {:?}", caps.cpu_snapshot);
    println!("features: {:#?}", caps.features);
    println!("supported native frames: {:?}", caps.supported_frames);
    println!("reason: {}", caps.reason);
    if args.probe_only {
        return Ok(());
    }

    let data_dir = std::env::temp_dir().join("scrying-demo-wpe-data");
    let config = WpeProducerConfig::new(PhysicalSize::new(args.width, args.height), &data_dir);
    let mut producer = WpeProducer::new(config).map_err(|e| {
        format!(
            "WpeProducer::new failed (needs a working GPU + Wayland session): {e}"
        )
    })?;

    let nav_timeout = Duration::from_secs(5);
    if args.stress_test {
        producer.navigate_to_string(STRESS_HTML, nav_timeout)?;
        return run_stress_test(&mut producer);
    }
    match &args.url {
        Some(url) => {
            println!("navigating to {url}");
            producer.navigate_to_url(url, nav_timeout)?;
        }
        None => {
            println!("navigating to inline HTML");
            producer.navigate_to_string(DEFAULT_HTML, nav_timeout)?;
        }
    }
    while producer.poll_navigation_event().is_some() {}

    let frame_result = acquire_with_pump(&mut producer, FRAME_ACQUIRE_BUDGET);
    let frame = match frame_result {
        Ok(f) => f,
        Err(e) => {
            if args.snapshot_test {
                return Err(format!("FAIL: no DMABUF frame within {FRAME_ACQUIRE_BUDGET:?}: {e}").into());
            }
            return Err(format!("no DMABUF frame within {FRAME_ACQUIRE_BUDGET:?}: {e}").into());
        }
    };

    match &frame {
        WebSurfaceFrame::Native(NativeFrame::DmaBufImage(img)) => {
            println!(
                "DMABUF frame: {}x{} fmt={:?} drm_fourcc=0x{:08x} modifier=0x{:016x} gen={}",
                img.size.width,
                img.size.height,
                img.format,
                img.drm_format,
                img.drm_modifier,
                img.generation,
            );
            println!("planes: {}", img.planes().len());
            for (i, plane) in img.planes().iter().enumerate() {
                println!(
                    "  plane[{i}]: buffer={} offset={} stride={}",
                    plane.buffer_index(),
                    plane.offset(),
                    plane.stride()
                );
            }
            if let Some(fd) = img.semaphore_fd() {
                println!("producer semaphore fd: {fd}");
            }
            if args.snapshot_test {
                if img.size.width == 0 || img.size.height == 0 {
                    return Err("FAIL: zero-sized DMABUF frame".into());
                }
                if img.planes().is_empty() {
                    return Err("FAIL: DMABUF frame had no planes".into());
                }
                println!("PASS: DMABUF frame is non-empty");
            }
        }
        other => {
            return Err(format!(
                "FAIL: expected DmaBufImage frame, got mode {:?}",
                other.mode()
            )
            .into());
        }
    }
    Ok(())
}

fn run_stress_test(producer: &mut WpeProducer) -> Result<(), Box<dyn std::error::Error>> {
    let mut started_at = None;
    let mut heartbeat_at = Instant::now();
    let mut frames = 0u64;
    let mut messages = 0u64;
    let mut previous_frames = 0u64;
    let mut previous_messages = 0u64;
    let mut previous_generation = None;
    let mut changed_generations = 0u64;
    let mut failures = 0u64;

    loop {
        let frame = acquire_with_pump(producer, FRAME_ACQUIRE_BUDGET)?;
        let generation = match &frame {
            WebSurfaceFrame::Native(NativeFrame::DmaBufImage(image)) => image.generation,
            other => return Err(format!("stress expected DMABUF, got {:?}", other.mode()).into()),
        };
        frames = frames.saturating_add(1);
        if previous_generation.is_some_and(|previous| previous != generation) {
            changed_generations = changed_generations.saturating_add(1);
        }
        previous_generation = Some(generation);
        drop(frame);
        while producer.poll_web_message().is_some() {
            messages = messages.saturating_add(1);
        }

        let now = Instant::now();
        let started = *started_at.get_or_insert(now);
        if now.duration_since(heartbeat_at) >= Duration::from_secs(5) {
            if frames <= previous_frames || messages <= previous_messages || changed_generations == 0 {
                failures = failures.saturating_add(1);
            }
            println!("SCRY_STRESS frames={frames}");
            previous_frames = frames;
            previous_messages = messages;
            changed_generations = 0;
            heartbeat_at = now;
        }
        if now.duration_since(started) >= Duration::from_secs(600) {
            if frames > 0 && messages > 0 && failures == 0 {
                println!("SCRY_STRESS_DONE frames={frames} elapsed_ms={}", now.duration_since(started).as_millis());
                return Ok(());
            }
            return Err(format!("SCRY_STRESS_FAIL frames={frames} messages={messages} failures={failures}").into());
        }
    }
}

fn acquire_with_pump(
    producer: &mut WpeProducer,
    budget: Duration,
) -> Result<WebSurfaceFrame, String> {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + budget;
    loop {
        match producer.acquire_frame() {
            Ok(f) => return Ok(f),
            Err(_) if Instant::now() < deadline => {
                ctx.iteration(false);
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            Err(e) => return Err(format!("acquire_frame timed out: {e}")),
        }
    }
}
