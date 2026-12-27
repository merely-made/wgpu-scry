#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use scrying::webkitgtk_producer::{WebKitGtkProducer, WebKitGtkProducerConfig};
use scrying::{
    Cookie, CursorShape, DragEventKind, DragInput, FocusReason, FrameTransfer, KeyEventKind,
    KeyModifierFlags, KeyboardInput, MouseEventKind, MouseInput, MouseVirtualKeys, NavigationEvent,
    UrlSchemeHandlerFn, UrlSchemeResponse, WebSurfaceCapabilities, WebSurfaceError,
    WebSurfaceFrame, WebSurfaceProducer,
};

const DEFAULT_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>scrying linux smoke</title></head>
<body style="margin:0;display:flex;align-items:center;justify-content:center;
height:100vh;background:linear-gradient(135deg,#1e293b,#0f172a);color:#facc15;
font:bold 64px system-ui,sans-serif">scrying · linux</body></html>"#;

const SCRIPTED_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>scrying scripted</title></head>
<body><script>
window.chrome.webview.addEventListener('message', function(e) {
    window.chrome.webview.postMessage('echo:' + e.data);
});
window.chrome.webview.postMessage('hello from page');
</script></body></html>"#;

const INPUT_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>scrying input</title></head>
<body>
<button id="btn" style="position:absolute;left:100px;top:100px;width:200px;height:60px">click target</button>
<script>
var btn = document.getElementById('btn');
btn.addEventListener('mousedown', function(e) {
    window.chrome.webview.postMessage('mousedown@' + e.clientX + ',' + e.clientY + ' trusted=' + e.isTrusted);
});
btn.addEventListener('mouseup', function(e) {
    window.chrome.webview.postMessage('mouseup@' + e.clientX + ',' + e.clientY + ' trusted=' + e.isTrusted);
});
document.addEventListener('keydown', function(e) {
    window.chrome.webview.postMessage('keydown:' + e.key + ' trusted=' + e.isTrusted);
});
</script></body></html>"#;

const STRESS_HTML: &str = r#"<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;width:100%;height:100%;display:grid;place-items:center;color:white;
font:32px system-ui;background:hsl(200 65% 30%)}
</style></head><body>WebKitGTK 4.1 stress <span id="tick">0</span><script>
let n=0;setInterval(()=>{n++;document.body.style.background=`hsl(${n*31%360} 65% 30%)`;
document.querySelector('#tick').textContent=n},250);
setInterval(()=>window.chrome.webview.postMessage('stress:'+n),1000);
</script></body></html>"#;

fn main() -> ExitCode {
    unsafe {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
    }

    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("demo-linux: {err}");
            ExitCode::FAILURE
        },
    }
}

struct Args {
    output_path: PathBuf,
    url: Option<String>,
    snapshot_test: bool,
    transfer_test: bool,
    probe_only: bool,
    scripted: bool,
    input_test: bool,
    cookie_test: bool,
    profile_test: bool,
    scheme_test: bool,
    popup_test: bool,
    download_test: bool,
    cursor_test: bool,
    ime_test: bool,
    drag_test: bool,
    text_test: bool,
    stress_test: bool,
    width: u32,
    height: u32,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let mut args = std::env::args().skip(1);
        let mut out = Args {
            output_path: "scrying-linux-snapshot.png".into(),
            url: None,
            snapshot_test: false,
            transfer_test: false,
            probe_only: false,
            scripted: false,
            input_test: false,
            cookie_test: false,
            profile_test: false,
            scheme_test: false,
            popup_test: false,
            download_test: false,
            cursor_test: false,
            ime_test: false,
            drag_test: false,
            text_test: false,
            stress_test: false,
            width: 800,
            height: 600,
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--out" => {
                    out.output_path = args.next().ok_or("--out needs a path")?.into();
                },
                "--url" => {
                    out.url = Some(args.next().ok_or("--url needs a value")?);
                },
                "--width" => {
                    out.width = args
                        .next()
                        .ok_or("--width needs a value")?
                        .parse()
                        .map_err(|e| format!("invalid --width: {e}"))?;
                },
                "--height" => {
                    out.height = args
                        .next()
                        .ok_or("--height needs a value")?
                        .parse()
                        .map_err(|e| format!("invalid --height: {e}"))?;
                },
                "--snapshot-test" => out.snapshot_test = true,
                "--transfer-test" => out.transfer_test = true,
                "--probe-only" => out.probe_only = true,
                "--scripted" => out.scripted = true,
                "--input-test" => out.input_test = true,
                "--cookie-test" => out.cookie_test = true,
                "--profile-test" => out.profile_test = true,
                "--scheme-test" => out.scheme_test = true,
                "--popup-test" => out.popup_test = true,
                "--download-test" => out.download_test = true,
                "--cursor-test" => out.cursor_test = true,
                "--ime-test" => out.ime_test = true,
                "--drag-test" => out.drag_test = true,
                "--text-test" => out.text_test = true,
                "--stress-test" => out.stress_test = true,
                "--help" | "-h" => {
                    print_help();
                    std::process::exit(0);
                },
                _ => return Err(format!("unknown arg: {arg}")),
            }
        }
        Ok(out)
    }
}

fn print_help() {
    println!("demo-linux — WebKitGTK runtime probe for scrying");
    println!();
    println!("USAGE: demo-linux [--url URL] [--out PATH] [--width N] [--height N]");
    println!("                  [--snapshot-test] [--scripted] [--input-test] [--cookie-test]");
    println!("                  [--transfer-test]");
    println!("                  [--scheme-test] [--popup-test] [--download-test]");
    println!("                  [--cursor-test] [--ime-test] [--drag-test] [--text-test]");
    println!("                  [--probe-only] [--profile-test] [--stress-test]");
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse().map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;

    let caps = WebSurfaceCapabilities::probe(None);
    println!("backend: {:?}", caps.backend);
    println!("preferred mode: {:?}", caps.preferred_mode);
    println!("CPU snapshot: {:?}", caps.cpu_snapshot);
    println!("features: {:#?}", caps.features);
    println!("reason: {}", caps.reason);
    if args.probe_only {
        return Ok(());
    }

    let data_dir = std::env::temp_dir().join("scrying-demo-linux-data");
    let config =
        WebKitGtkProducerConfig::new(PhysicalSize::new(args.width, args.height), &data_dir);
    let mut producer = if args.scheme_test || args.download_test {
        let mut schemes: HashMap<String, UrlSchemeHandlerFn> = HashMap::new();
        schemes.insert(
            "scry".to_string(),
            Arc::new(|uri: &str| {
                if uri.contains("/download/") {
                    UrlSchemeResponse {
                        mime_type: "application/octet-stream".to_string(),
                        body: b"scrying download payload\n".to_vec(),
                        headers: vec![(
                            "Content-Disposition".to_string(),
                            "attachment; filename=\"scry.bin\"".to_string(),
                        )],
                    }
                } else {
                    let body = format!(
                        "<!doctype html><html><body><script>\
                         window.chrome.webview.postMessage('scheme served: {uri}');\
                         </script></body></html>"
                    );
                    UrlSchemeResponse {
                        mime_type: "text/html".to_string(),
                        body: body.into_bytes(),
                        headers: vec![("X-Scry-Source".to_string(), "demo-linux".to_string())],
                    }
                }
            }),
        );
        WebKitGtkProducer::new_with_url_schemes(config, schemes)?
    } else {
        WebKitGtkProducer::new(config)?
    };

    let nav_timeout = Duration::from_secs(5);

    if args.scripted {
        return run_scripted(&mut producer, nav_timeout);
    }
    if args.input_test {
        return run_input_test(&mut producer, nav_timeout);
    }
    if args.cookie_test {
        return run_cookie_test(&producer);
    }
    if args.profile_test {
        return run_profile_test(PhysicalSize::new(args.width, args.height));
    }
    if args.scheme_test {
        return run_scheme_test(&mut producer, nav_timeout);
    }
    if args.popup_test {
        return run_popup_test(&mut producer, nav_timeout);
    }
    if args.download_test {
        return run_download_test(&producer);
    }
    if args.cursor_test {
        return run_cursor_test(&mut producer, nav_timeout);
    }
    if args.ime_test {
        return run_ime_test(&mut producer, nav_timeout);
    }
    if args.drag_test {
        return run_drag_test(&mut producer, nav_timeout);
    }
    if args.text_test {
        return run_text_test(&mut producer, nav_timeout);
    }
    if args.stress_test {
        producer.navigate_to_string(STRESS_HTML, nav_timeout)?;
        return run_stress_test(&mut producer);
    }

    match &args.url {
        Some(url) => {
            println!("navigating to {url}");
            producer.navigate_to_url(url, nav_timeout)?;
        },
        None => {
            println!("navigating to inline HTML");
            producer.navigate_to_string(DEFAULT_HTML, nav_timeout)?;
        },
    }
    println!("committed: {:?}", producer.committed_uri());

    let frame = if args.transfer_test {
        let cpu_frame = poll_cpu_snapshot(&mut producer)?;
        if !matches!(&cpu_frame, WebSurfaceFrame::CpuRgba { .. }) {
            return Err(format!("CpuOnly returned {:?}", cpu_frame.mode()).into());
        }
        match producer.try_acquire_frame_with_transfer(FrameTransfer::GpuOnly) {
            Err(WebSurfaceError::UnsupportedTransfer {
                requested: FrameTransfer::GpuOnly,
                ..
            }) => println!("PASS: GpuOnly refused CPU-only WebKitGTK frame"),
            Err(error) => return Err(format!("unexpected GpuOnly error: {error}").into()),
            Ok(Some(frame)) => {
                return Err(format!("GpuOnly unexpectedly returned {:?}", frame.mode()).into());
            },
            Ok(None) => return Err("GpuOnly unexpectedly remained pending".into()),
        }
        cpu_frame
    } else {
        producer.acquire_frame()?
    };
    match frame {
        WebSurfaceFrame::CpuRgba {
            size,
            pixels,
            generation,
        } => {
            println!(
                "CpuRgba snapshot: {}x{} gen={}",
                size.width, size.height, generation
            );
            if args.snapshot_test {
                if size.width == 0 || size.height == 0 {
                    return Err("FAIL: empty snapshot".into());
                }
                let nonzero = pixels.as_raw().iter().any(|b| *b != 0);
                if !nonzero {
                    return Err("FAIL: snapshot is all-zero (WebKit did not paint?)".into());
                }
                println!("PASS: snapshot has non-zero pixel data");
            }
            pixels.save(&args.output_path)?;
            println!("wrote {}", args.output_path.display());
        },
        other => {
            return Err(
                format!("FAIL: expected CpuRgba frame, got mode {:?}", other.mode()).into(),
            );
        },
    }
    Ok(())
}

fn poll_cpu_snapshot(
    producer: &mut dyn WebSurfaceProducer,
) -> Result<WebSurfaceFrame, WebSurfaceError> {
    let context = glib::MainContext::default();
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
                let _ = context.iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            },
        }
        if Instant::now() >= deadline {
            return Err(WebSurfaceError::NotReady(
                "async WebKitGTK CPU snapshot did not complete within 10 seconds",
            ));
        }
    }
}

fn run_stress_test(producer: &mut WebKitGtkProducer) -> Result<(), Box<dyn std::error::Error>> {
    use std::hash::{Hash, Hasher};

    let context = glib::MainContext::default();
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
        context.iteration(false);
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

const DRAG_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"></head>
<body style="margin:0">
<div id="zone" style="position:absolute;left:50px;top:50px;width:300px;height:200px;background:#fef3c7;color:#92400e;display:flex;align-items:center;justify-content:center;font:bold 18px system-ui"
     ondragenter="window.chrome.webview.postMessage('dragenter@' + event.clientX + ',' + event.clientY)"
     ondragover="event.preventDefault()"
     ondrop="event.preventDefault(); window.chrome.webview.postMessage('drop@' + event.clientX + ',' + event.clientY)">
drop zone
</div>
</body></html>"#;

const TEXT_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"></head>
<body style="margin:0">
<input id="t" autofocus
       style="position:absolute;left:50px;top:50px;width:300px;height:40px;font:16px system-ui"
       oninput="window.chrome.webview.postMessage('value=' + this.value)">
</body></html>"#;

fn run_drag_test(
    producer: &mut WebKitGtkProducer,
    nav_timeout: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("loading drag-test page");
    producer.navigate_to_string(DRAG_HTML, nav_timeout)?;

    let target = (200, 150);
    let no_mods = MouseVirtualKeys::default();
    println!("sending DragInput::Enter @ {target:?}");
    producer.send_drag_input(DragInput {
        kind: DragEventKind::Enter,
        virtual_keys: no_mods,
        point: target,
        allowed_effects: 0,
    })?;
    match producer
        .wait_for_web_message(Duration::from_secs(3))
        .as_deref()
    {
        Some("dragenter@200,150") => println!("PASS: dragenter reached the drop zone"),
        other => return Err(format!("FAIL: dragenter — got {other:?}").into()),
    }

    producer.send_drag_input(DragInput {
        kind: DragEventKind::Over,
        virtual_keys: no_mods,
        point: target,
        allowed_effects: 0,
    })?;

    println!("sending DragInput::Drop @ {target:?}");
    producer.send_drag_input(DragInput {
        kind: DragEventKind::Drop,
        virtual_keys: no_mods,
        point: target,
        allowed_effects: 0,
    })?;
    match producer
        .wait_for_web_message(Duration::from_secs(3))
        .as_deref()
    {
        Some("drop@200,150") => {
            println!("PASS: drop reached the drop zone");
            Ok(())
        },
        other => Err(format!("FAIL: drop — got {other:?}").into()),
    }
}

fn run_text_test(
    producer: &mut WebKitGtkProducer,
    nav_timeout: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("loading text-test page");
    producer.navigate_to_string(TEXT_HTML, nav_timeout)?;

    while producer.poll_navigation_event().is_some() {}
    while producer.poll_web_message().is_some() {}

    println!("sending text \"hi\"");
    producer.send_text("hi")?;

    let mut last_value: Option<String> = None;
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        match producer.wait_for_web_message(Duration::from_millis(200)) {
            Some(msg) => {
                if let Some(rest) = msg.strip_prefix("value=") {
                    last_value = Some(rest.to_string());
                }
            },
            None => {
                if std::time::Instant::now() >= deadline {
                    break;
                }
            },
        }
        if last_value.as_deref() == Some("hi") {
            break;
        }
    }
    match last_value.as_deref() {
        Some("hi") => {
            println!("PASS: send_text round-tripped \"hi\" into the focused input");
            Ok(())
        },
        Some(other) => Err(format!("FAIL: input value ended as {other:?}, expected \"hi\"").into()),
        None => Err("FAIL: input element never observed any keystrokes".into()),
    }
}

const CURSOR_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"></head>
<body style="margin:0">
<a href="https://example.com" id="lnk"
   style="position:absolute;left:100px;top:100px;width:200px;height:50px;
   background:#e0f2fe;color:#075985;display:block;text-align:center;
   line-height:50px;text-decoration:none;font:bold 18px system-ui">hover me</a>
</body></html>"#;

const IME_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"></head>
<body style="margin:0">
<input id="email" type="email" inputmode="email" autocomplete="email"
       autofocus placeholder="email"
       style="position:absolute;left:50px;top:50px;width:300px;height:40px;
       font:16px system-ui">
</body></html>"#;

fn run_cursor_test(
    producer: &mut WebKitGtkProducer,
    nav_timeout: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("loading cursor-test page");
    producer.navigate_to_string(CURSOR_HTML, nav_timeout)?;

    let no_mods = MouseVirtualKeys::default();
    println!("moving mouse over plain background first to establish baseline");
    producer.send_mouse_input(MouseInput {
        kind: MouseEventKind::Move,
        virtual_keys: no_mods,
        mouse_data: 0,
        point: (500, 400),
    })?;

    println!("moving mouse over the link @ (200, 125)");
    producer.send_mouse_input(MouseInput {
        kind: MouseEventKind::Move,
        virtual_keys: no_mods,
        mouse_data: 0,
        point: (200, 125),
    })?;
    let shape = producer.wait_for_cursor_shape(Duration::from_secs(3), |s| {
        matches!(s, CursorShape::Pointer)
    });
    match shape {
        Some(CursorShape::Pointer) => {
            println!("PASS: hovering link surfaced CursorShape::Pointer");
            Ok(())
        },
        Some(other) => Err(format!("FAIL: got unexpected cursor shape {other:?}").into()),
        None => Err("FAIL: never observed Pointer cursor".into()),
    }
}

fn run_ime_test(
    producer: &mut WebKitGtkProducer,
    nav_timeout: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("loading ime-test page");
    producer.navigate_to_string(IME_HTML, nav_timeout)?;

    let evt = producer.wait_for_navigation_event(Duration::from_secs(3), |e| {
        matches!(e, NavigationEvent::TextInputFocused { .. })
    });
    let state = match evt {
        Some(NavigationEvent::TextInputFocused { state }) => state,
        Some(other) => return Err(format!("FAIL: unexpected event {other:?}").into()),
        None => return Err("FAIL: TextInputFocused never fired".into()),
    };
    println!(
        "TextInputFocused element_kind={} input_type={} input_mode={} autocomplete={}",
        state.element_kind, state.input_type, state.input_mode, state.autocomplete
    );
    if state.element_kind == "input"
        && state.input_type == "email"
        && state.input_mode == "email"
        && state.autocomplete == "email"
    {
        println!("PASS: IME focus state matches the page's <input type=\"email\">");
        Ok(())
    } else {
        Err(format!("FAIL: IME focus state mismatch — {state:?}").into())
    }
}

fn run_download_test(producer: &WebKitGtkProducer) -> Result<(), Box<dyn std::error::Error>> {
    let payload = b"scrying download payload\n";
    let source_path = std::env::temp_dir().join("scrying-download-source.bin");
    std::fs::write(&source_path, payload)?;
    let download_url = format!("file://{}", source_path.display());
    println!("kicking off download of {download_url}");
    producer.download_url(&download_url)?;

    let started = producer.wait_for_navigation_event(Duration::from_secs(3), |e| {
        matches!(e, NavigationEvent::DownloadStarted { .. })
    });
    let destination = match started {
        Some(NavigationEvent::DownloadStarted {
            id,
            url,
            destination_path,
            ..
        }) => {
            println!("DownloadStarted id={id:?} url={url} dest={destination_path:?}");
            destination_path
        },
        Some(other) => return Err(format!("FAIL: unexpected event {other:?}").into()),
        None => return Err("FAIL: DownloadStarted never fired".into()),
    };

    let finished = producer.wait_for_navigation_event(Duration::from_secs(5), |e| {
        matches!(e, NavigationEvent::DownloadFinished { .. })
    });
    match finished {
        Some(NavigationEvent::DownloadFinished {
            id, error: None, ..
        }) => {
            println!("DownloadFinished id={id:?} (no error)");
        },
        Some(NavigationEvent::DownloadFinished {
            id, error: Some(e), ..
        }) => {
            return Err(format!("FAIL: download id={id:?} reported error {e}").into());
        },
        Some(other) => return Err(format!("FAIL: unexpected event {other:?}").into()),
        None => return Err("FAIL: DownloadFinished never fired".into()),
    }

    let on_disk = std::fs::read(&destination)
        .map_err(|e| format!("FAIL: cannot read {destination:?}: {e}"))?;
    if on_disk == payload {
        println!(
            "PASS: downloaded file has expected payload ({} bytes)",
            on_disk.len()
        );
        Ok(())
    } else {
        Err(format!(
            "FAIL: payload mismatch — got {} bytes, expected {}",
            on_disk.len(),
            payload.len()
        )
        .into())
    }
}

const POPUP_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"></head>
<body>
<a id="lnk" href="https://example.com/popup-target" target="_blank"
   style="position:absolute;left:50px;top:50px;width:300px;height:60px;
   background:#fef3c7;display:block;text-align:center;line-height:60px;
   text-decoration:none;color:#92400e;font:bold 20px system-ui">popup link</a>
</body></html>"#;

fn run_popup_test(
    producer: &mut WebKitGtkProducer,
    nav_timeout: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("loading popup-test page");
    producer.navigate_to_string(POPUP_HTML, nav_timeout)?;

    while let Some(_) = producer.poll_navigation_event() {}

    let target = (200, 80);
    let no_mods = MouseVirtualKeys::default();
    println!("clicking popup anchor @ {target:?}");
    producer.send_mouse_input(MouseInput {
        kind: MouseEventKind::LeftButtonDown,
        virtual_keys: no_mods,
        mouse_data: 0,
        point: target,
    })?;
    producer.send_mouse_input(MouseInput {
        kind: MouseEventKind::LeftButtonUp,
        virtual_keys: no_mods,
        mouse_data: 0,
        point: target,
    })?;

    let evt = producer.wait_for_navigation_event(Duration::from_secs(3), |e| {
        matches!(e, NavigationEvent::NewWindowRequested { .. })
    });
    match evt {
        Some(NavigationEvent::NewWindowRequested { url })
            if url == "https://example.com/popup-target" =>
        {
            println!("PASS: NewWindowRequested fired with the popup URL");
            Ok(())
        },
        Some(NavigationEvent::NewWindowRequested { url }) => {
            Err(format!("FAIL: unexpected popup URL: {url:?}").into())
        },
        Some(other) => Err(format!("FAIL: unexpected event {other:?}").into()),
        None => Err("FAIL: NewWindowRequested never fired".into()),
    }
}

fn run_scheme_test(
    producer: &mut WebKitGtkProducer,
    nav_timeout: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("navigating to scry://hello");
    producer.navigate_to_url("scry://hello", nav_timeout)?;
    match producer
        .wait_for_web_message(Duration::from_secs(3))
        .as_deref()
    {
        Some("scheme served: scry://hello") => {
            println!("PASS: scry:// scheme handler served the page");
            Ok(())
        },
        Some(other) => Err(format!("FAIL: unexpected scheme message {other:?}").into()),
        None => Err("FAIL: scheme handler never delivered a page-side message".into()),
    }
}

fn run_cookie_test(producer: &WebKitGtkProducer) -> Result<(), Box<dyn std::error::Error>> {
    let url = "http://test.local/path";
    let cookie = Cookie {
        name: "scrying_test".to_string(),
        value: "phase2d".to_string(),
        domain: "test.local".to_string(),
        path: "/".to_string(),
        expires_at: None,
        is_secure: false,
        is_http_only: false,
        same_site: None,
        partitioned: false,
    };

    println!("setting cookie scrying_test=phase2d for {url}");
    producer.set_cookie(&cookie)?;

    let cookies = producer.request_cookies_for_url(url)?;
    println!("got {} cookie(s) for {url}", cookies.len());
    match cookies.iter().find(|c| c.name == "scrying_test") {
        Some(c) if c.value == "phase2d" => {
            println!("PASS: cookie round-tripped (name=scrying_test value=phase2d)")
        },
        Some(c) => {
            return Err(format!("FAIL: cookie value differs — got {:?}", c.value).into());
        },
        None => return Err("FAIL: cookie not present after set_cookie".into()),
    }

    println!("deleting cookie");
    producer.delete_cookie(&cookie)?;

    let after = producer.request_cookies_for_url(url)?;
    if after.iter().any(|c| c.name == "scrying_test") {
        return Err("FAIL: cookie still present after delete_cookie".into());
    }
    println!("PASS: cookie absent after delete_cookie");
    Ok(())
}

fn run_profile_test(size: PhysicalSize<u32>) -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!("scrying-profile-test-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root)?;
    }
    let dir_a = root.join("profile-a");
    let dir_b = root.join("profile-b");
    std::fs::create_dir_all(&dir_a)?;
    std::fs::create_dir_all(&dir_b)?;
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let a = WebKitGtkProducer::new(WebKitGtkProducerConfig::new(size, &dir_a))?;
        let b = WebKitGtkProducer::new(WebKitGtkProducerConfig::new(size, &dir_b))?;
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
        let a = WebKitGtkProducer::new(WebKitGtkProducerConfig::new(size, &dir_a))?;
        let a_persisted = a
            .request_cookies_for_url(url)?
            .iter()
            .any(|c| c.name == "scrying_profile_isolation" && c.value == "from-a");
        drop(b);
        let b = WebKitGtkProducer::new(WebKitGtkProducerConfig::new(size, &dir_b))?;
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

fn run_input_test(
    producer: &mut WebKitGtkProducer,
    nav_timeout: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("loading input-test page");
    producer.navigate_to_string(INPUT_HTML, nav_timeout)?;

    producer.move_focus(FocusReason::Programmatic)?;

    let target = (200, 130);
    let no_mods = MouseVirtualKeys::default();

    println!("sending LeftButtonDown @ {target:?}");
    producer.send_mouse_input(MouseInput {
        kind: MouseEventKind::LeftButtonDown,
        virtual_keys: no_mods,
        mouse_data: 0,
        point: target,
    })?;
    match producer
        .wait_for_web_message(Duration::from_secs(2))
        .as_deref()
    {
        Some("mousedown@200,130 trusted=true") => {
            println!("PASS: mousedown — isTrusted=true (native GdkEvent path)")
        },
        Some("mousedown@200,130 trusted=false") => {
            println!("PASS (degraded): mousedown — isTrusted=false (JS fallback path)")
        },
        other => return Err(format!("FAIL: mousedown — got {other:?}").into()),
    }

    println!("sending LeftButtonUp @ {target:?}");
    producer.send_mouse_input(MouseInput {
        kind: MouseEventKind::LeftButtonUp,
        virtual_keys: no_mods,
        mouse_data: 0,
        point: target,
    })?;
    match producer
        .wait_for_web_message(Duration::from_secs(2))
        .as_deref()
    {
        Some("mouseup@200,130 trusted=true") => {
            println!("PASS: mouseup — isTrusted=true (native GdkEvent path)")
        },
        Some("mouseup@200,130 trusted=false") => {
            println!("PASS (degraded): mouseup — isTrusted=false (JS fallback path)")
        },
        other => return Err(format!("FAIL: mouseup — got {other:?}").into()),
    }

    println!("sending keydown 'a'");
    producer.send_keyboard_input(KeyboardInput {
        kind: KeyEventKind::Down,
        virtual_key_code: 0x41,
        characters: "a".to_string(),
        characters_ignoring_modifiers: "a".to_string(),
        modifiers: KeyModifierFlags::default(),
        is_repeat: false,
    })?;
    match producer
        .wait_for_web_message(Duration::from_secs(2))
        .as_deref()
    {
        Some("keydown:a trusted=true") => {
            println!("PASS: keydown — isTrusted=true (native GdkEvent path)")
        },
        Some("keydown:a trusted=false") => {
            println!("PASS (degraded): keydown — isTrusted=false (JS fallback path)")
        },
        other => return Err(format!("FAIL: keydown — got {other:?}").into()),
    }
    Ok(())
}

fn run_scripted(
    producer: &mut WebKitGtkProducer,
    nav_timeout: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("loading scripted page");
    producer.navigate_to_string(SCRIPTED_HTML, nav_timeout)?;

    let msg = producer.wait_for_web_message(Duration::from_secs(3));
    match msg.as_deref() {
        Some("hello from page") => println!("PASS: page → host initial message arrived"),
        Some(other) => {
            return Err(format!("FAIL: expected 'hello from page', got {other:?}").into());
        },
        None => return Err("FAIL: page → host initial message timed out".into()),
    }

    println!("posting 'ping' to page");
    producer.post_web_message("ping")?;

    let echo = producer.wait_for_web_message(Duration::from_secs(3));
    match echo.as_deref() {
        Some("echo:ping") => println!("PASS: host → page round-trip arrived"),
        Some(other) => {
            return Err(format!("FAIL: expected 'echo:ping', got {other:?}").into());
        },
        None => return Err("FAIL: host → page round-trip timed out".into()),
    }
    Ok(())
}
