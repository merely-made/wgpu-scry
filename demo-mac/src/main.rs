#![cfg(target_os = "macos")]

mod render;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use render::WgpuRender;
use scrying::CaptureStatus;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use scrying::wkwebview_producer::{
    FindOptions, UrlSchemeHandlerFn, UrlSchemeResponse, WkWebViewProducer, WkWebViewProducerConfig,
};
use scrying::{
    AuthDisposition, Cookie, DownloadDecision, DownloadId, KeyEventKind, KeyModifierFlags,
    KeyboardInput, MouseEventKind, MouseInput, MouseVirtualKeys, NavigationEvent, PointerDevice,
    PointerEventKind, PointerInput, WebSurfaceProducer,
};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::Key;
use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
use winit::window::{Window, WindowAttributes};

const INITIAL_URL: &str = "https://example.com";

fn demo_data_root() -> std::io::Result<PathBuf> {
    let root = std::env::var_os("SCRY_DEMO_DATA_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    if root.is_absolute() {
        Ok(root)
    } else {
        Ok(std::env::current_dir()?.join(root))
    }
}

fn download_test_body() -> Vec<u8> {
    const SIZE: usize = 256 * 1024;
    (0..SIZE).map(|i| (i % 251) as u8).collect()
}

struct DownloadTestUrls {
    plain: String,
    auth_required: String,
    slow_resumable: String,
}

const DOWNLOAD_AUTH_USER: &str = "scrying-test";
const DOWNLOAD_AUTH_PASS: &str = "open-sesame";

fn start_download_test_server(body: Vec<u8>) -> std::io::Result<DownloadTestUrls> {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let urls = DownloadTestUrls {
        plain: format!("http://{}/download", addr),
        auth_required: format!("http://{}/download-auth", addr),
        slow_resumable: format!("http://{}/download-slow", addr),
    };
    let body = Arc::new(body);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let body = Arc::clone(&body);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = match stream.read(&mut buf) {
                    Ok(n) => n,
                    Err(_) => return,
                };
                let request = String::from_utf8_lossy(&buf[..n]);

                let path = request
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");

                let needs_auth = path.starts_with("/download-auth");
                let has_valid_auth = needs_auth
                    && request.lines().any(|h| {
                        let lower = h.to_ascii_lowercase();
                        lower.starts_with("authorization: basic ") && {
                            let token = &h[h.rfind(' ').map(|i| i + 1).unwrap_or(h.len())..];
                            base64_decode(token.trim())
                                .map(|decoded| {
                                    decoded
                                        == format!("{DOWNLOAD_AUTH_USER}:{DOWNLOAD_AUTH_PASS}")
                                            .as_bytes()
                                })
                                .unwrap_or(false)
                        }
                    });

                if needs_auth && !has_valid_auth {
                    let header = "HTTP/1.1 401 Unauthorized\r\n\
                                  WWW-Authenticate: Basic realm=\"scrying-test-realm\"\r\n\
                                  Content-Length: 0\r\n\
                                  Connection: close\r\n\
                                  \r\n";
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.flush();
                    return;
                }

                let is_slow = path.starts_with("/download-slow");
                let range_offset = if is_slow {
                    request
                        .lines()
                        .find_map(|l| {
                            let lower = l.to_ascii_lowercase();
                            lower.strip_prefix("range: bytes=").and_then(|rest| {
                                let end = rest.find('-').unwrap_or(rest.len());
                                rest[..end].trim().parse::<u64>().ok()
                            })
                        })
                        .unwrap_or(0) as usize
                } else {
                    0
                };

                let slice = &body[range_offset.min(body.len())..];
                let total_len = body.len();
                const ETAG: &str = "\"scrying-test-etag-deadbeef\"";
                const LAST_MODIFIED: &str = "Mon, 01 Jan 2024 00:00:00 GMT";
                let header = if is_slow && range_offset > 0 {
                    format!(
                        "HTTP/1.1 206 Partial Content\r\n\
                         Content-Type: application/octet-stream\r\n\
                         Content-Length: {len}\r\n\
                         Content-Range: bytes {start}-{last}/{total}\r\n\
                         Accept-Ranges: bytes\r\n\
                         ETag: {etag}\r\n\
                         Last-Modified: {last_modified}\r\n\
                         Content-Disposition: attachment; filename=\"scrying-download.bin\"\r\n\
                         Connection: close\r\n\
                         \r\n",
                        len = slice.len(),
                        start = range_offset,
                        last = total_len - 1,
                        total = total_len,
                        etag = ETAG,
                        last_modified = LAST_MODIFIED,
                    )
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\n\
                         Content-Type: application/octet-stream\r\n\
                         Content-Length: {}\r\n\
                         Accept-Ranges: bytes\r\n\
                         ETag: {etag}\r\n\
                         Last-Modified: {last_modified}\r\n\
                         Content-Disposition: attachment; filename=\"scrying-download.bin\"\r\n\
                         Connection: close\r\n\
                         \r\n",
                        slice.len(),
                        etag = ETAG,
                        last_modified = LAST_MODIFIED,
                    )
                };
                let _ = stream.write_all(header.as_bytes());
                if is_slow {
                    for chunk in slice.chunks(8 * 1024) {
                        if stream.write_all(chunk).is_err() {
                            return;
                        }
                        let _ = stream.flush();
                        std::thread::sleep(Duration::from_millis(200));
                    }
                } else {
                    let _ = stream.write_all(slice);
                    let _ = stream.flush();
                }
            });
        }
    });
    Ok(urls)
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for &b in bytes {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

const CAPTURE_ACTIVITY_SCRIPT: &str = r#"<script>
  let animationFrames = 0;
  let timerTicks = 0;
  function observeAnimationFrame() {
    animationFrames += 1;
    requestAnimationFrame(observeAnimationFrame);
  }
  requestAnimationFrame(observeAnimationFrame);
  function reportCaptureActivity(kind) {
    const report = {
      kind,
      elapsedMs: Math.round(performance.now()),
      visibility: document.visibilityState,
      focused: document.hasFocus(),
      viewport: [innerWidth, innerHeight, devicePixelRatio],
      animationFrames,
      timerTicks,
      background: getComputedStyle(document.body).backgroundColor,
      animations: document.body.getAnimations().map(animation => ({
        state: animation.playState,
        currentTime: animation.currentTime
      }))
    };
    if (window.chrome && window.chrome.webview) {
      window.chrome.webview.postMessage('capture-activity:' + JSON.stringify(report));
    }
  }
  document.addEventListener('visibilitychange', () => reportCaptureActivity('visibility'));
  window.addEventListener('resize', () => reportCaptureActivity('resize'));
  setInterval(() => {
    timerTicks += 1;
    reportCaptureActivity('timer');
  }, 1000);
  reportCaptureActivity('ready');
</script>"#;

fn browser_test_scheme_handler() -> UrlSchemeHandlerFn {
    Arc::new(|url: &str| -> UrlSchemeResponse {
        let body = if url.contains("/history-1") {
            r#"<!doctype html><body><h1 id="m">history-page-1</h1>
            <script>
              if (window.chrome && window.chrome.webview) {
                window.chrome.webview.postMessage('loaded:history-1');
              }
            </script></body>"#
        } else if url.contains("/history-2") {
            r#"<!doctype html><body><h1 id="m">history-page-2</h1>
            <script>
              if (window.chrome && window.chrome.webview) {
                window.chrome.webview.postMessage('loaded:history-2');
              }
            </script></body>"#
        } else if url.contains("/find-target") {
            r#"<!doctype html><body>
            <p>scrying-find-marker</p>
            <script>
              if (window.chrome && window.chrome.webview) {
                window.chrome.webview.postMessage('loaded:find-target');
              }
            </script>
            </body>"#
        } else if url.contains("/capture") {
            r#"<!doctype html>
            <html><head><style>
              html, body { margin: 0; width: 100vw; height: 100vh; }
              body { animation: scry-capture-pulse 240ms steps(1, end) infinite; }
              @keyframes scry-capture-pulse {
                0% { background: rgb(23, 97, 181); }
                50% { background: rgb(221, 79, 54); }
              }
            </style></head><body></body></html>"#
        } else if url.contains("/download") {
            return UrlSchemeResponse {
                mime_type: "application/octet-stream".into(),
                body: download_test_body(),
                headers: Vec::new(),
            }
            .with_header(
                "Content-Disposition",
                "attachment; filename=\"scrying-download.bin\"",
            );
        } else if url.contains("/pointer") {
            r#"<!doctype html>
            <html><head><style>html, body { margin: 0; height: 100vh; width: 100vw; }</style></head>
            <body>
            <script>
              function send(kind, e) {
                if (window.chrome && window.chrome.webview) {
                  var msg = 'ptr:' + kind
                    + ':' + Math.round(e.clientX) + ',' + Math.round(e.clientY)
                    + ':' + (e.pointerType || 'unknown');
                  window.chrome.webview.postMessage(msg);
                }
              }
              document.addEventListener('pointerdown', function(e) { send('down', e); });
              document.addEventListener('pointermove', function(e) { send('move', e); });
              document.addEventListener('pointerup',   function(e) { send('up',   e); });
              document.addEventListener('pointerleave',function(e) { send('leave', e); });
              if (window.chrome && window.chrome.webview) {
                window.chrome.webview.postMessage('ready');
              }
            </script>
            </body></html>"#
        } else {
            r#"<!doctype html><body>scrying-test fallback</body>"#
        };
        let body = if url.contains("/capture?activity=1") {
            body.replace("</body>", &format!("{CAPTURE_ACTIVITY_SCRIPT}</body>"))
        } else {
            body.to_owned()
        };
        UrlSchemeResponse {
            mime_type: "text/html".into(),
            body: body.into_bytes(),
            headers: Vec::new(),
        }
    })
}

const SCRIPTED_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>scrying-test</title></head>
<body style="margin:0;font-family:monospace;background:#1c1c1c;color:#f0f0f0;">
<h2 style="margin:8px;">scrying scripted-input test</h2>
<div style="margin:8px;">
  <input id="text" placeholder="type here"
         style="font-size:18px;width:60%;padding:6px;background:#2a2a2a;color:#f0f0f0;border:1px solid #555;"
         autofocus />
</div>
<div id="status" style="margin:8px;padding:8px;background:#333;">status: idle</div>
<div id="scroll-track" style="margin:8px;padding:8px;background:#444;">scroll-y: 0</div>
<div style="height:200vh;background:linear-gradient(#222,#888);
            display:flex;align-items:center;justify-content:center;color:#000;
            font-size:24px;">scrollable region</div>
<script>
(function() {
  var statusEl = document.getElementById('status');
  var scrollEl = document.getElementById('scroll-track');
  var textEl = document.getElementById('text');
  var post = function(msg) {
    if (window.chrome && window.chrome.webview) {
      window.chrome.webview.postMessage(msg);
    }
  };
  textEl.addEventListener('input', function() {
    statusEl.textContent = 'status: typed=' + textEl.value;
    post('typed:' + textEl.value);
  });
  window.addEventListener('scroll', function() {
    var y = Math.round(window.scrollY);
    scrollEl.textContent = 'scroll-y: ' + y;
    post('scrolled:' + y);
  });
  if (window.chrome && window.chrome.webview) {
    window.chrome.webview.addEventListener('message', function(e) {
      statusEl.textContent = 'status: host-said=' + e.data;
      post('echo:' + e.data);
    });
  }
  post('ready');
})();
</script>
</body></html>"#;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::from_args(std::env::args());
    let mut event_loop_builder = EventLoop::builder();
    if cli.is_headless() {
        event_loop_builder.with_activation_policy(ActivationPolicy::Prohibited);
    }
    let event_loop = event_loop_builder.build()?;
    if cli.probe_snapshot
        || cli.capture
        || cli.scripted
        || cli.profile_test
        || cli.two_tabs
        || cli.browser_test
        || cli.interaction_state_test
        || cli.pointer_input_test
        || cli.incognito_test
        || cli.download_test
    {
        event_loop.set_control_flow(ControlFlow::Poll);
    } else {
        event_loop.set_control_flow(ControlFlow::Wait);
    }
    let mut app = App { cli, state: None };
    Ok(event_loop.run_app(&mut app)?)
}

#[derive(Clone, Copy, Default)]
struct Cli {
    probe_snapshot: bool,
    capture: bool,
    scripted: bool,
    dump_every: u64,
    color_pipeline: scrying::ColorPipeline,
    resize_test: bool,
    profile_test: bool,
    two_tabs: bool,
    browser_test: bool,
    interaction_state_test: bool,
    pointer_input_test: bool,
    incognito_test: bool,
    download_test: bool,
    capture_test: bool,
    stress_test: bool,
    capture_activity: bool,
    visible: bool,
}

impl Cli {
    fn is_headless(self) -> bool {
        if self.visible {
            return false;
        }
        self.scripted
            || self.browser_test
            || self.interaction_state_test
            || self.pointer_input_test
            || self.incognito_test
            || self.download_test
    }
}

impl Cli {
    fn from_args(args: impl IntoIterator<Item = String>) -> Self {
        let mut cli = Cli::default();
        let mut iter = args.into_iter().skip(1);
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--probe-snapshot" => cli.probe_snapshot = true,
                "--capture" => cli.capture = true,
                "--capture-activity" => cli.capture_activity = true,
                "--scripted" => cli.scripted = true,
                "--dump-every" => {
                    let value = iter.next().unwrap_or_default();
                    cli.dump_every = value.parse().unwrap_or_else(|_| {
                        eprintln!("demo-mac: --dump-every needs a positive integer, got '{value}'");
                        0
                    });
                }
                "--color-pipeline" => {
                    let value = iter.next().unwrap_or_default();
                    cli.color_pipeline = match value.as_str() {
                        "srgb" => scrying::ColorPipeline::Srgb,
                        "p3" | "displayp3" | "display-p3" => scrying::ColorPipeline::DisplayP3,
                        "hdr" | "hdr16f" => scrying::ColorPipeline::Hdr16f,
                        other => {
                            eprintln!(
                                "demo-mac: --color-pipeline expects srgb|p3|hdr, got '{other}' — keeping default (srgb)"
                            );
                            scrying::ColorPipeline::Srgb
                        }
                    };
                }
                "--resize-test" => cli.resize_test = true,
                "--profile-test" => cli.profile_test = true,
                "--two-tabs" => cli.two_tabs = true,
                "--browser-test" => cli.browser_test = true,
                "--interaction-state-test" => cli.interaction_state_test = true,
                "--pointer-input-test" => cli.pointer_input_test = true,
                "--incognito-test" => cli.incognito_test = true,
                "--download-test" => cli.download_test = true,
                "--capture-test" => {
                    cli.capture_test = true;
                    cli.capture = true;
                    cli.visible = true;
                }
                "--stress-test" => {
                    cli.stress_test = true;
                    cli.capture_test = true;
                    cli.capture = true;
                    cli.visible = true;
                }
                "--visible" => cli.visible = true,
                _ => eprintln!("demo-mac: unknown arg: {arg}"),
            }
        }
        cli
    }
}

struct App {
    cli: Cli,
    state: Option<AppState>,
}

struct AppState {
    window: Arc<Window>,
    producer: WkWebViewProducer,
    render: Option<WgpuRender>,
    capture_kickoff_at: Option<Duration>,
    capture_started: bool,
    stress_messages: u64,
    resize_test_steps: Option<Vec<(u32, u32, Duration)>>,
    resize_test_idx: usize,
    cursor: Option<PhysicalPosition<f64>>,
    mouse_buttons: MouseVirtualKeys,
    modifiers: KeyModifierFlags,
    probe: Option<ProbeState>,
    scripted: Option<ScriptedState>,
    profile_test: Option<ProfileTestState>,
    second_producer: Option<WkWebViewProducer>,
    two_tabs_deadline: Option<Duration>,
    browser_test: Option<BrowserTestState>,
    interaction_state_test: Option<InteractionStateTestState>,
    pointer_input_test: Option<PointerInputTestState>,
    incognito_test: Option<IncognitoTestState>,
    download_test: Option<DownloadTestState>,
    capture_test: Option<CaptureTestState>,
    two_tabs_test: Option<TwoTabsTestState>,
    started_at: Instant,
}

#[derive(Default)]
struct BrowserTestState {
    step: BrowserTestStep,
    step_started_at: Option<Instant>,
    settings_ok: Option<bool>,
    find_result: Option<bool>,
    pdf_bytes: Option<usize>,
    pdf_error: Option<String>,
    last_loaded_page: String,
    last_completed_url: String,
    failures: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum BrowserTestStep {
    #[default]
    LoadFirst,
    AwaitFirst,
    LoadSecond,
    AwaitSecond,
    GoBack,
    AwaitBack,
    GoForward,
    AwaitForward,
    ApplySettings,
    NavigateForFind,
    AwaitFindPage,
    FindInPage,
    AwaitFindResult,
    RequestPdf,
    AwaitPdfResult,
    Done,
}

#[derive(Default)]
struct InteractionStateTestState {
    step: InteractionStateStep,
    step_started_at: Option<Instant>,
    serialized: Option<Vec<u8>>,
    last_completed_url: String,
    failures: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum InteractionStateStep {
    #[default]
    LoadA,
    AwaitA,
    LoadB,
    AwaitB,
    LoadC,
    AwaitC,
    Serialize,
    GoBackOne,
    AwaitBackOne,
    GoBackTwo,
    AwaitBackTwo,
    Restore,
    AwaitRestore,
    Verify,
    Done,
}

#[derive(Default)]
struct TwoTabsTestState {
    tab1_urls: Vec<String>,
    tab2_urls: Vec<String>,
}

fn nav_event_url(event: &NavigationEvent) -> Option<String> {
    match event {
        NavigationEvent::Starting { url }
        | NavigationEvent::AddressChanged { url }
        | NavigationEvent::Completed { url, .. }
        | NavigationEvent::NewWindowRequested { url }
        | NavigationEvent::AuthChallenged { url, .. } => Some(url.clone()),
        _ => None,
    }
}

struct CaptureTestState {
    frame_dims: Vec<(u32, u32)>,
    expected_dims: Vec<(u32, u32)>,
    frames_per_size: usize,
    capture_started_at: Option<Instant>,
    live_started_at: Option<Instant>,
    next_activity_report_at: Duration,
    failures: Vec<String>,
    stress_test: bool,
    stress_started_at: Option<Instant>,
    stress_last_heartbeat_at: Option<Instant>,
    stress_last_frames: usize,
    stress_last_messages: u64,
    stress_failures: u64,
}

#[derive(Default)]
struct DownloadTestState {
    step: DownloadStep,
    step_started_at: Option<Instant>,
    download_url: String,
    download_auth_url: String,
    download_slow_url: String,
    started: HashMap<DownloadId, StartedRecord>,
    progress_seen: HashSet<DownloadId>,
    finished: HashMap<DownloadId, Option<String>>,
    cancelled: HashMap<DownloadId, Option<Vec<u8>>>,
    phase_a_id: Option<DownloadId>,
    phase_b_id: Option<DownloadId>,
    phase_c_unknown_returned_false: bool,
    page_level_auth_seen: bool,
    download_level_auth_seen: bool,
    phase_e_id: Option<DownloadId>,
    phase_e_resume_id: Option<DownloadId>,
    failures: Vec<String>,
}

struct StartedRecord {
    destination_path: PathBuf,
    _total_bytes_expected: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum DownloadStep {
    #[default]
    PhaseALoad,
    PhaseAAwaitFinish,
    PhaseAVerifyFile,
    PhaseBInstallCancelHandler,
    PhaseBLoad,
    PhaseBAwaitCancel,
    PhaseCCancelUnknown,
    PhaseDInstallAuthHandler,
    PhaseDLoad,
    PhaseDAwaitFinish,
    PhaseELoad,
    PhaseEAwaitProgress,
    PhaseECancel,
    PhaseEAwaitCancel,
    PhaseEResume,
    PhaseEAwaitResume,
    PhaseEVerify,
    Done,
}

#[derive(Default)]
struct IncognitoTestState {
    step: IncognitoStep,
    step_started_at: Option<Instant>,
    cookie_name: String,
    incognito_cookies: Option<Vec<Cookie>>,
    persistent_cookies: Option<Vec<Cookie>>,
    failures: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum IncognitoStep {
    #[default]
    SetCookie,
    AwaitSet,
    QueryIncognito,
    AwaitQueryIncognito,
    QueryPersistent,
    AwaitQueryPersistent,
    Verify,
    Done,
}

#[derive(Default)]
struct PointerInputTestState {
    step: PointerInputStep,
    step_started_at: Option<Instant>,
    saw_ready: bool,
    saw_down: bool,
    saw_move: bool,
    saw_up: bool,
    saw_leave: bool,
    observed_pointer_type: Option<String>,
    failures: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PointerInputStep {
    #[default]
    LoadPage,
    AwaitReady,
    SendDown,
    SendMove,
    SendUp,
    SendLeave,
    Verify,
    Done,
}

#[derive(Default)]
struct ProfileTestState {
    step: ProfileStep,
    step_started_at: Option<Instant>,
    cookie_name: String,
    producer1_cookies: Option<Vec<Cookie>>,
    producer2_cookies: Option<Vec<Cookie>>,
    failures: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ProfileStep {
    #[default]
    SetCookie,
    AwaitSet,
    QueryProducer1,
    AwaitQuery1,
    QueryProducer2,
    AwaitQuery2,
    Verify,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScriptedStep {
    Initial,
    AwaitReady,
    PostMessage,
    AwaitEcho,
    Scroll,
    AwaitScroll,
    FocusForKeys,
    SendKeys,
    AwaitTyped,
    Done,
}

struct ScriptedState {
    step: ScriptedStep,
    step_started_at: Instant,
    saw_ready: bool,
    saw_echo: bool,
    saw_scroll: bool,
    saw_typed: String,
    typed_expected: String,
    cursor_handler_calls: Arc<std::sync::atomic::AtomicUsize>,
    failures: Vec<String>,
}

impl ScriptedState {
    fn new() -> Self {
        Self {
            step: ScriptedStep::Initial,
            step_started_at: Instant::now(),
            saw_ready: false,
            saw_echo: false,
            saw_scroll: false,
            saw_typed: String::new(),
            cursor_handler_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            typed_expected: String::new(),
            failures: Vec::new(),
        }
    }
    fn enter(&mut self, step: ScriptedStep) {
        self.step = step;
        self.step_started_at = Instant::now();
    }
}

#[derive(Clone, Copy)]
struct ProbeState {
    requested: bool,
    request_at: Duration,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match AppState::new(event_loop, self.cli) {
            Ok(state) => {
                if self.cli.stress_test {
                    println!("SCRY_STRESS_PID={}", std::process::id());
                }
                self.state = Some(state);
            }
            Err(error) => {
                eprintln!("demo-mac: initialization failed: {error}");
                event_loop.exit();
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        if state.scripted.is_some()
            || state.profile_test.is_some()
            || state.browser_test.is_some()
            || state.interaction_state_test.is_some()
            || state.pointer_input_test.is_some()
            || state.download_test.is_some()
            || state.two_tabs_test.is_some()
            || state.capture_test.is_some()
        {
            drain_events(state);
        }
        if state.scripted.is_some() {
            advance_scripted(state, event_loop);
            drain_events(state);
        }
        if state.profile_test.is_some() {
            advance_profile_test(state, event_loop);
        }
        if state.browser_test.is_some() {
            advance_browser_test(state, event_loop);
        }
        if state.interaction_state_test.is_some() {
            advance_interaction_state_test(state, event_loop);
        }
        if state.pointer_input_test.is_some() {
            advance_pointer_input_test(state, event_loop);
        }
        if state.incognito_test.is_some() {
            advance_incognito_test(state, event_loop);
        }
        if state.download_test.is_some() {
            advance_download_test(state, event_loop);
        }
        if let Some(second) = state.second_producer.as_mut() {
            while let Some(event) = second.poll_navigation_event() {
                println!("demo-mac: [tab2] nav event: {event:?}");
                if let Some(test) = state.two_tabs_test.as_mut() {
                    if let Some(url) = nav_event_url(&event) {
                        test.tab2_urls.push(url);
                    }
                }
            }
            while let Some(message) = second.poll_web_message() {
                println!("demo-mac: [tab2] js->host: {message}");
            }
        }
        if let Some(deadline) = state.two_tabs_deadline {
            if state.started_at.elapsed() >= deadline {
                if state.two_tabs_test.is_some() {
                    finalize_two_tabs_test(state, event_loop);
                } else {
                    println!("demo-mac: --two-tabs deadline reached, exiting");
                    event_loop.exit();
                }
            }
        }
        if let Some(kickoff) = state.capture_kickoff_at {
            if !state.capture_started
                && state.started_at.elapsed() >= kickoff
                && let Some(render) = state.render.as_ref()
            {
                if let Some(test) = state.capture_test.as_mut() {
                    test.capture_started_at.get_or_insert_with(Instant::now);
                }
                let host = render.host_context.clone();
                match state.producer.start_capture_async(host) {
                    Ok(()) => {
                        println!("demo-mac: start_capture_async kicked off");
                        state.capture_started = true;
                    }
                    Err(error) => {
                        eprintln!("demo-mac: start_capture_async failed: {error}");
                        state.capture_started = true;
                    }
                }
            }
            if let Some(steps) = state.resize_test_steps.as_ref() {
                let elapsed = state.capture_test.as_ref().map_or_else(
                    || Some(state.started_at.elapsed()),
                    |test| test.live_started_at.map(|started_at| started_at.elapsed()),
                );
                if let Some(elapsed) = elapsed
                    && state.resize_test_idx < steps.len()
                {
                    let (w, h, at) = steps[state.resize_test_idx];
                    if elapsed >= at {
                        let new_size = LogicalSize::new(w, h);
                        let _ = state.window.request_inner_size(new_size);
                        println!(
                            "demo-mac: resize-test step {} → request logical inner_size = {}x{}",
                            state.resize_test_idx, w, h
                        );
                        state.resize_test_idx += 1;
                    }
                }
            }
            if state.capture_started && state.render.is_some() {
                match state.producer.capture_status() {
                    CaptureStatus::Live => {
                        if state.capture_test.is_some() {
                            advance_capture_test(state, event_loop);
                            state.window.request_redraw();
                        } else {
                            state.window.request_redraw();
                        }
                    }
                    CaptureStatus::Failed(msg) => {
                        eprintln!("demo-mac: capture failed: {msg}");
                        if let Some(test) = state.capture_test.as_mut() {
                            test.failures.push(format!(
                                "capture_status reported Failed: {msg} (Screen Recording permission?)"
                            ));
                            finalize_capture_test(state, event_loop);
                            return;
                        }
                        event_loop.exit();
                        return;
                    }
                    CaptureStatus::Starting | CaptureStatus::Idle => {
                        if let Some(test) = state.capture_test.as_ref() {
                            if test.capture_started_at.is_some_and(|started_at| {
                                started_at.elapsed() > Duration::from_secs(15)
                            }) {
                                eprintln!(
                                    "demo-mac: capture-test: capture_status stuck in Starting/Idle for 15s — Screen Recording permission likely missing"
                                );
                                if let Some(test) = state.capture_test.as_mut() {
                                    test.failures.push(
                                        "capture never reached Live (Screen Recording permission?)"
                                            .into(),
                                    );
                                }
                                finalize_capture_test(state, event_loop);
                                return;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(probe) = state.probe.as_mut() {
            let elapsed = state.started_at.elapsed();
            if !probe.requested && elapsed >= probe.request_at {
                probe.requested = true;
                if let Err(error) = state.producer.request_snapshot() {
                    eprintln!("demo-mac: request_snapshot failed: {error}");
                    event_loop.exit();
                    return;
                }
                println!("demo-mac: probe-snapshot requested at {:?}", elapsed);
            }
            if probe.requested
                && let Some(result) = state.producer.poll_snapshot()
            {
                match result {
                    Ok(scrying::WebSurfaceFrame::CpuRgba { pixels, .. }) => {
                        if let Err(error) = pixels.save("demo-mac-snapshot.png") {
                            eprintln!("demo-mac: snapshot save failed: {error}");
                        } else {
                            println!("demo-mac: probe-snapshot saved to demo-mac-snapshot.png");
                        }
                    }
                    Ok(_) => {
                        eprintln!("demo-mac: poll_snapshot returned non-CpuRgba frame");
                    }
                    Err(error) => {
                        eprintln!("demo-mac: probe snapshot failed: {error}");
                    }
                }
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Occluded(occluded) if state.capture_test.is_some() => {
                println!("demo-mac: capture host occluded={occluded}");
            }
            WindowEvent::Resized(new_size) => {
                let two_tabs_layout = state.two_tabs_test.is_some();
                let main_size = if state.capture_kickoff_at.is_some() {
                    PhysicalSize::new(new_size.width / 2, new_size.height)
                } else if two_tabs_layout {
                    PhysicalSize::new(new_size.width, new_size.height / 2)
                } else {
                    PhysicalSize::new(new_size.width, new_size.height)
                };
                if let Err(error) = state.producer.resize(main_size) {
                    eprintln!("demo-mac: producer resize failed: {error}");
                }
                if two_tabs_layout {
                    let half_h = new_size.height / 2;
                    if let Err(error) = state.producer.set_offset(0.0, half_h as f32) {
                        eprintln!("demo-mac: producer set_offset failed: {error}");
                    }
                    if let Some(second) = state.second_producer.as_mut() {
                        if let Err(error) = second.resize(PhysicalSize::new(new_size.width, half_h))
                        {
                            eprintln!("demo-mac: second producer resize failed: {error}");
                        }
                    }
                }
                if let Some(render) = state.render.as_mut() {
                    render.resize(new_size.width, new_size.height);
                }
            }
            WindowEvent::RedrawRequested => {
                if let Some(render) = state.render.as_mut() {
                    let result = if state.capture_test.is_some() {
                        render.present_without_acquire()
                    } else {
                        render.render(&mut state.producer)
                    };
                    if let Err(error) = result {
                        eprintln!("demo-mac: render failed: {error}");
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                state.cursor = Some(position);
                if state.capture_kickoff_at.is_some() {
                    let event = MouseInput {
                        kind: MouseEventKind::Move,
                        virtual_keys: state.mouse_buttons,
                        mouse_data: 0,
                        point: (position.x as i32, position.y as i32),
                    };
                    let _ = state.producer.send_mouse_input(event);
                }
            }
            WindowEvent::MouseInput {
                state: btn_state,
                button,
                ..
            } => {
                let kind = match (button, btn_state) {
                    (MouseButton::Left, ElementState::Pressed) => MouseEventKind::LeftButtonDown,
                    (MouseButton::Left, ElementState::Released) => MouseEventKind::LeftButtonUp,
                    (MouseButton::Right, ElementState::Pressed) => MouseEventKind::RightButtonDown,
                    (MouseButton::Right, ElementState::Released) => MouseEventKind::RightButtonUp,
                    (MouseButton::Middle, ElementState::Pressed) => {
                        MouseEventKind::MiddleButtonDown
                    }
                    (MouseButton::Middle, ElementState::Released) => MouseEventKind::MiddleButtonUp,
                    _ => return,
                };
                match (button, btn_state) {
                    (MouseButton::Left, ElementState::Pressed) => {
                        state.mouse_buttons.left_button = true
                    }
                    (MouseButton::Left, ElementState::Released) => {
                        state.mouse_buttons.left_button = false
                    }
                    (MouseButton::Right, ElementState::Pressed) => {
                        state.mouse_buttons.right_button = true
                    }
                    (MouseButton::Right, ElementState::Released) => {
                        state.mouse_buttons.right_button = false
                    }
                    (MouseButton::Middle, ElementState::Pressed) => {
                        state.mouse_buttons.middle_button = true
                    }
                    (MouseButton::Middle, ElementState::Released) => {
                        state.mouse_buttons.middle_button = false
                    }
                    _ => {}
                }
                if state.capture_kickoff_at.is_some() {
                    let point = state
                        .cursor
                        .map(|p| (p.x as i32, p.y as i32))
                        .unwrap_or((0, 0));
                    let _ = state.producer.send_mouse_input(MouseInput {
                        kind,
                        virtual_keys: state.mouse_buttons,
                        mouse_data: 0,
                        point,
                    });
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if state.capture_kickoff_at.is_none() {
                    return;
                }
                let (dx, dy) = match delta {
                    winit::event::MouseScrollDelta::LineDelta(x, y) => {
                        ((x * 16.0) as i32, (y * 16.0) as i32)
                    }
                    winit::event::MouseScrollDelta::PixelDelta(p) => (p.x as i32, p.y as i32),
                };
                let point = state
                    .cursor
                    .map(|p| (p.x as i32, p.y as i32))
                    .unwrap_or((0, 0));
                if dy != 0 {
                    let _ = state.producer.send_mouse_input(MouseInput {
                        kind: MouseEventKind::Wheel,
                        virtual_keys: state.mouse_buttons,
                        mouse_data: dy,
                        point,
                    });
                }
                if dx != 0 {
                    let _ = state.producer.send_mouse_input(MouseInput {
                        kind: MouseEventKind::HorizontalWheel,
                        virtual_keys: state.mouse_buttons,
                        mouse_data: dx,
                        point,
                    });
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                state.modifiers.shift = modifiers.state().shift_key();
                state.modifiers.control = modifiers.state().control_key();
                state.modifiers.alt = modifiers.state().alt_key();
                state.modifiers.meta = modifiers.state().super_key();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                handle_key(state, event);
            }
            _ => {}
        }

        drain_events(state);
    }
}

fn handle_key(state: &mut AppState, event: KeyEvent) {
    let kind = match event.state {
        ElementState::Pressed => KeyEventKind::Down,
        ElementState::Released => KeyEventKind::Up,
    };

    if event.state == ElementState::Pressed
        && let Key::Character(s) = &event.logical_key
    {
        match s.as_str() {
            "s" | "S" => {
                if let Err(error) = state.producer.request_snapshot() {
                    eprintln!("demo-mac: request_snapshot failed: {error}");
                } else {
                    println!("demo-mac: snapshot requested — will save when ready");
                }
                return;
            }
            "m" | "M" => {
                if let Err(error) = state
                    .producer
                    .post_web_message("hello from demo-mac (key M)")
                {
                    eprintln!("demo-mac: post_web_message failed: {error}");
                } else {
                    println!("demo-mac: posted host->JS message");
                }
                return;
            }
            _ => {}
        }
    }

    if state.capture_kickoff_at.is_none() {
        return;
    }

    let characters = match &event.text {
        Some(s) => s.to_string(),
        None => String::new(),
    };
    let virtual_key_code = match event.physical_key {
        winit::keyboard::PhysicalKey::Code(code) => code as u32,
        winit::keyboard::PhysicalKey::Unidentified(_) => 0,
    };

    let input = KeyboardInput {
        kind,
        virtual_key_code,
        characters: characters.clone(),
        characters_ignoring_modifiers: characters,
        modifiers: state.modifiers,
        is_repeat: event.repeat,
    };
    let _ = state.producer.send_keyboard_input(input);
}

fn drain_events(state: &mut AppState) {
    while let Some(event) = state.producer.poll_navigation_event() {
        println!("demo-mac: nav event: {event:?}");
        if let Some(test) = state.browser_test.as_mut()
            && let NavigationEvent::Completed { url, success: true } = &event
        {
            test.last_completed_url = url.clone();
        }
        if let Some(test) = state.interaction_state_test.as_mut()
            && let NavigationEvent::Completed { url, .. } = &event
        {
            test.last_completed_url = url.clone();
        }
        if let Some(test) = state.two_tabs_test.as_mut()
            && let Some(url) = nav_event_url(&event)
        {
            test.tab1_urls.push(url);
        }
        if let Some(test) = state.download_test.as_mut() {
            match &event {
                NavigationEvent::DownloadStarted {
                    id,
                    destination_path,
                    total_bytes_expected,
                    ..
                } => {
                    test.started.insert(
                        *id,
                        StartedRecord {
                            destination_path: destination_path.clone(),
                            _total_bytes_expected: *total_bytes_expected,
                        },
                    );
                }
                NavigationEvent::DownloadProgress { id, .. } => {
                    test.progress_seen.insert(*id);
                }
                NavigationEvent::DownloadFinished { id, error, .. } => {
                    test.finished.insert(*id, error.clone());
                }
                NavigationEvent::DownloadCancelled {
                    id, resume_data, ..
                } => {
                    test.cancelled.insert(*id, resume_data.clone());
                }
                NavigationEvent::AuthChallenged { source, .. } => match source {
                    scrying::AuthSource::Download => {
                        test.download_level_auth_seen = true;
                    }
                    scrying::AuthSource::Page => {
                        test.page_level_auth_seen = true;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
    while let Some(message) = state.producer.poll_web_message() {
        if message.starts_with("capture-activity:{\"kind\":\"timer\"") {
            state.stress_messages = state.stress_messages.saturating_add(1);
        }
        println!("demo-mac: js->host: {message}");
        if let Some(test) = state.browser_test.as_mut()
            && let Some(page) = message.strip_prefix("loaded:")
        {
            test.last_loaded_page = page.to_string();
        }
        if let Some(scripted) = state.scripted.as_mut() {
            if message == "ready" {
                scripted.saw_ready = true;
            } else if let Some(rest) = message.strip_prefix("echo:") {
                if rest == "ping-from-host" {
                    scripted.saw_echo = true;
                }
            } else if let Some(rest) = message.strip_prefix("scrolled:") {
                if let Ok(y) = rest.parse::<i64>()
                    && y != 0
                {
                    scripted.saw_scroll = true;
                }
            } else if let Some(rest) = message.strip_prefix("typed:") {
                scripted.saw_typed = rest.to_string();
            }
        }
        if let Some(pointer) = state.pointer_input_test.as_mut() {
            if message == "ready" {
                pointer.saw_ready = true;
            } else if let Some(rest) = message.strip_prefix("ptr:") {
                let mut parts = rest.splitn(3, ':');
                let kind = parts.next().unwrap_or("");
                let _coords = parts.next().unwrap_or("");
                let ptype = parts.next().unwrap_or("");
                if pointer.observed_pointer_type.is_none() && !ptype.is_empty() {
                    pointer.observed_pointer_type = Some(ptype.to_string());
                }
                match kind {
                    "down" => pointer.saw_down = true,
                    "move" => pointer.saw_move = true,
                    "up" => pointer.saw_up = true,
                    "leave" => pointer.saw_leave = true,
                    _ => {}
                }
            }
        }
    }
    while let Some(shape) = state.producer.poll_cursor_shape() {
        println!("demo-mac: cursor change: {shape:?}");
    }
    if state.probe.is_none() {
        if let Some(result) = state.producer.poll_snapshot() {
            match result {
                Ok(scrying::WebSurfaceFrame::CpuRgba { pixels, .. }) => {
                    match pixels.save("demo-mac-snapshot.png") {
                        Ok(()) => println!("demo-mac: snapshot saved to demo-mac-snapshot.png"),
                        Err(error) => {
                            eprintln!("demo-mac: snapshot save failed: {error}")
                        }
                    }
                }
                Ok(_) => eprintln!("demo-mac: poll_snapshot returned non-CpuRgba"),
                Err(error) => eprintln!("demo-mac: snapshot failed: {error}"),
            }
        }
    }
}

fn advance_scripted(state: &mut AppState, event_loop: &ActiveEventLoop) {
    let Some(scripted) = state.scripted.as_mut() else {
        return;
    };
    let elapsed = scripted.step_started_at.elapsed();
    let step = scripted.step;
    match step {
        ScriptedStep::Initial => {
            if let Err(e) = state.producer.load_html(SCRIPTED_HTML) {
                eprintln!("demo-mac: load_html failed: {e}");
                scripted.failures.push(format!("load_html: {e}"));
                scripted.enter(ScriptedStep::Done);
                return;
            }
            scripted.enter(ScriptedStep::AwaitReady);
        }
        ScriptedStep::AwaitReady => {
            if scripted.saw_ready {
                println!("demo-mac: scripted: page ready");
                scripted.enter(ScriptedStep::PostMessage);
            } else if elapsed > Duration::from_secs(8) {
                scripted.failures.push("page never posted 'ready'".into());
                scripted.enter(ScriptedStep::Done);
            }
        }
        ScriptedStep::PostMessage => {
            if let Err(e) = state.producer.post_web_message("ping-from-host") {
                scripted.failures.push(format!("post_web_message: {e}"));
                scripted.enter(ScriptedStep::Done);
                return;
            }
            scripted.enter(ScriptedStep::AwaitEcho);
        }
        ScriptedStep::AwaitEcho => {
            if scripted.saw_echo {
                println!("demo-mac: scripted: JS echoed host message");
                scripted.enter(ScriptedStep::Scroll);
            } else if elapsed > Duration::from_secs(3) {
                scripted
                    .failures
                    .push("JS never echoed host message".into());
                scripted.enter(ScriptedStep::Scroll);
            }
        }
        ScriptedStep::Scroll => {
            let _ = state.producer.send_mouse_input(MouseInput {
                kind: MouseEventKind::Move,
                virtual_keys: MouseVirtualKeys::default(),
                mouse_data: 0,
                point: (40, 200),
            });
            let mut all_ok = true;
            for _ in 0..6 {
                if let Err(e) = state.producer.send_mouse_input(MouseInput {
                    kind: MouseEventKind::Wheel,
                    virtual_keys: MouseVirtualKeys::default(),
                    mouse_data: -120,
                    point: (40, 200),
                }) {
                    scripted
                        .failures
                        .push(format!("send_mouse_input(Wheel): {e}"));
                    all_ok = false;
                    break;
                }
            }
            if all_ok {
                println!("demo-mac: scripted: 6 ScrollWheel events dispatched without error");
            }
            scripted.enter(ScriptedStep::AwaitScroll);
        }
        ScriptedStep::AwaitScroll => {
            if scripted.saw_scroll {
                println!("demo-mac: scripted: page reported scroll (bonus end-to-end)");
                scripted.enter(ScriptedStep::FocusForKeys);
            } else if elapsed > Duration::from_secs(2) {
                scripted.enter(ScriptedStep::FocusForKeys);
            }
        }
        ScriptedStep::FocusForKeys => {
            let pt = (60, 90);
            let _ = state.producer.send_mouse_input(MouseInput {
                kind: MouseEventKind::LeftButtonDown,
                virtual_keys: MouseVirtualKeys::default(),
                mouse_data: 0,
                point: pt,
            });
            let _ = state.producer.send_mouse_input(MouseInput {
                kind: MouseEventKind::LeftButtonUp,
                virtual_keys: MouseVirtualKeys::default(),
                mouse_data: 0,
                point: pt,
            });
            if let Err(e) = state
                .producer
                .move_focus(scrying::FocusReason::Programmatic)
            {
                eprintln!("demo-mac: scripted: move_focus failed: {e}");
            }
            scripted.enter(ScriptedStep::SendKeys);
        }
        ScriptedStep::SendKeys => {
            if elapsed < Duration::from_millis(150) {
                return;
            }
            let mut all_ok = true;
            for ch in ['a', 'b', 'c'] {
                let s = ch.to_string();
                if let Err(e) = state.producer.send_keyboard_input(KeyboardInput {
                    kind: KeyEventKind::Down,
                    virtual_key_code: 0,
                    characters: s.clone(),
                    characters_ignoring_modifiers: s.clone(),
                    modifiers: KeyModifierFlags::default(),
                    is_repeat: false,
                }) {
                    scripted
                        .failures
                        .push(format!("send_keyboard_input(Down '{ch}'): {e}"));
                    all_ok = false;
                    break;
                }
                if let Err(e) = state.producer.send_keyboard_input(KeyboardInput {
                    kind: KeyEventKind::Up,
                    virtual_key_code: 0,
                    characters: s.clone(),
                    characters_ignoring_modifiers: s.clone(),
                    modifiers: KeyModifierFlags::default(),
                    is_repeat: false,
                }) {
                    scripted
                        .failures
                        .push(format!("send_keyboard_input(Up '{ch}'): {e}"));
                    all_ok = false;
                    break;
                }
                scripted.typed_expected.push(ch);
            }
            if all_ok {
                println!("demo-mac: scripted: 3 KeyDown/KeyUp pairs dispatched without error");
            }
            scripted.enter(ScriptedStep::AwaitTyped);
        }
        ScriptedStep::AwaitTyped => {
            if scripted.saw_typed == scripted.typed_expected && !scripted.typed_expected.is_empty()
            {
                println!(
                    "demo-mac: scripted: page reported typed='{}' (bonus end-to-end)",
                    scripted.saw_typed
                );
                scripted.enter(ScriptedStep::Done);
            } else if elapsed > Duration::from_secs(2) {
                scripted.enter(ScriptedStep::Done);
            }
        }
        ScriptedStep::Done => {
            let cursor_calls = scripted
                .cursor_handler_calls
                .load(std::sync::atomic::Ordering::Relaxed);
            if cursor_calls == 0 {
                scripted.failures.push(
                    "set_cursor_handler callback never fired (cursor handler API regression?)"
                        .into(),
                );
            }
            if scripted.failures.is_empty() {
                println!(
                    "demo-mac: scripted: PASS — slices E + G + I + cursor handler verified at runtime"
                );
                println!("  - cursor handler fired {cursor_calls} time(s) over the run");
                event_loop.exit();
            } else {
                eprintln!("demo-mac: scripted: FAIL");
                for f in &scripted.failures {
                    eprintln!("  - {f}");
                }
                std::process::exit(1);
            }
        }
    }
}

fn advance_profile_test(state: &mut AppState, event_loop: &ActiveEventLoop) {
    let Some(test) = state.profile_test.as_mut() else {
        return;
    };
    let now = Instant::now();
    if test.step_started_at.is_none() {
        test.step_started_at = Some(now);
    }
    let elapsed = now.duration_since(test.step_started_at.unwrap_or(now));
    let step = test.step;
    macro_rules! step_to {
        ($next:expr) => {{
            test.step = $next;
            test.step_started_at = Some(Instant::now());
        }};
    }
    macro_rules! await_ms {
        ($ms:expr) => {
            elapsed < Duration::from_millis($ms)
        };
    }
    match step {
        ProfileStep::SetCookie => {
            let cookie = Cookie {
                name: test.cookie_name.clone(),
                value: "shared-store".into(),
                domain: "example.com".into(),
                path: "/".into(),
                expires_at: None,
                is_secure: false,
                is_http_only: false,
                same_site: None,
                partitioned: false,
            };
            if let Err(e) = state.producer.set_cookie(&cookie) {
                test.failures
                    .push(format!("set_cookie on producer #1: {e}"));
                step_to!(ProfileStep::Done);
                return;
            }
            println!(
                "demo-mac: profile-test: set_cookie '{}' on producer #1",
                test.cookie_name
            );
            step_to!(ProfileStep::AwaitSet);
        }
        ProfileStep::AwaitSet => {
            if await_ms!(250) {
                return;
            }
            step_to!(ProfileStep::QueryProducer1);
        }
        ProfileStep::QueryProducer1 => {
            if let Err(e) = state.producer.request_all_cookies() {
                test.failures
                    .push(format!("request_all_cookies on producer #1: {e}"));
                step_to!(ProfileStep::Done);
                return;
            }
            step_to!(ProfileStep::AwaitQuery1);
        }
        ProfileStep::AwaitQuery1 => {
            if let Some(cookies) = state.producer.poll_cookies() {
                println!(
                    "demo-mac: profile-test: producer #1 store reports {} cookie(s)",
                    cookies.len()
                );
                test.producer1_cookies = Some(cookies);
                step_to!(ProfileStep::QueryProducer2);
            } else if elapsed > Duration::from_secs(3) {
                test.failures
                    .push("producer #1's poll_cookies never returned".into());
                step_to!(ProfileStep::Done);
            }
        }
        ProfileStep::QueryProducer2 => {
            let Some(second) = state.second_producer.as_mut() else {
                test.failures
                    .push("second_producer was None for profile-test".into());
                step_to!(ProfileStep::Done);
                return;
            };
            if let Err(e) = second.request_all_cookies() {
                test.failures
                    .push(format!("request_all_cookies on producer #2: {e}"));
                step_to!(ProfileStep::Done);
                return;
            }
            step_to!(ProfileStep::AwaitQuery2);
        }
        ProfileStep::AwaitQuery2 => {
            let Some(second) = state.second_producer.as_mut() else {
                test.failures
                    .push("second_producer was None mid-test".into());
                step_to!(ProfileStep::Done);
                return;
            };
            if let Some(cookies) = second.poll_cookies() {
                println!(
                    "demo-mac: profile-test: producer #2 store reports {} cookie(s)",
                    cookies.len()
                );
                test.producer2_cookies = Some(cookies);
                step_to!(ProfileStep::Verify);
            } else if elapsed > Duration::from_secs(3) {
                test.failures
                    .push("producer #2's poll_cookies never returned".into());
                step_to!(ProfileStep::Done);
            }
        }
        ProfileStep::Verify => {
            let in_p1 = test
                .producer1_cookies
                .as_ref()
                .map(|cs| cs.iter().any(|c| c.name == test.cookie_name))
                .unwrap_or(false);
            let in_p2 = test
                .producer2_cookies
                .as_ref()
                .map(|cs| cs.iter().any(|c| c.name == test.cookie_name))
                .unwrap_or(false);
            if !in_p1 {
                test.failures.push(format!(
                    "cookie '{}' missing from producer #1's own store after set_cookie",
                    test.cookie_name
                ));
            }
            if !in_p2 {
                test.failures.push(format!(
                    "cookie '{}' missing from producer #2's store — persistent stores at the same data_dir aren't sharing as expected",
                    test.cookie_name
                ));
            }
            step_to!(ProfileStep::Done);
        }
        ProfileStep::Done => {
            if test.failures.is_empty() {
                println!(
                    "demo-mac: profile-test: PASS — persistent stores at the same data_dir share cookies"
                );
                println!(
                    "  - set_cookie on producer #1 was visible to its own request_all_cookies"
                );
                println!(
                    "  - same cookie was visible to a separate persistent producer at the same data_dir"
                );
                event_loop.exit();
            } else {
                eprintln!("demo-mac: profile-test: FAIL");
                for f in &test.failures {
                    eprintln!("  - {f}");
                }
                std::process::exit(1);
            }
        }
    }
}

fn advance_browser_test(state: &mut AppState, event_loop: &ActiveEventLoop) {
    let Some(test) = state.browser_test.as_mut() else {
        return;
    };
    let now = Instant::now();
    if test.step_started_at.is_none() {
        test.step_started_at = Some(now);
    }
    let elapsed = now.duration_since(test.step_started_at.unwrap_or(now));
    let step = test.step;
    macro_rules! step_to {
        ($next:expr) => {{
            test.step = $next;
            test.step_started_at = Some(Instant::now());
        }};
    }
    macro_rules! await_ms {
        ($ms:expr) => {
            elapsed < Duration::from_millis($ms)
        };
    }
    match step {
        BrowserTestStep::LoadFirst => {
            if let Err(e) = state.producer.load_url("scrying-test://history-1") {
                test.failures.push(format!("load history-1: {e}"));
                step_to!(BrowserTestStep::Done);
                return;
            }
            step_to!(BrowserTestStep::AwaitFirst);
        }
        BrowserTestStep::AwaitFirst => {
            if test.last_loaded_page == "history-1" {
                println!("demo-mac: browser-test: history-1 loaded");
                step_to!(BrowserTestStep::LoadSecond);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push("history-1 never loaded".into());
                step_to!(BrowserTestStep::Done);
            }
        }
        BrowserTestStep::LoadSecond => {
            if let Err(e) = state.producer.load_url("scrying-test://history-2") {
                test.failures.push(format!("load history-2: {e}"));
                step_to!(BrowserTestStep::Done);
                return;
            }
            step_to!(BrowserTestStep::AwaitSecond);
        }
        BrowserTestStep::AwaitSecond => {
            if test.last_loaded_page == "history-2" {
                println!("demo-mac: browser-test: history-2 loaded");
                step_to!(BrowserTestStep::GoBack);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push("history-2 never loaded".into());
                step_to!(BrowserTestStep::Done);
            }
        }
        BrowserTestStep::GoBack => {
            if await_ms!(200) {
                return;
            }
            if !state.producer.can_go_back() {
                test.failures
                    .push("can_go_back returned false after two loads".into());
                step_to!(BrowserTestStep::ApplySettings);
                return;
            }
            match state.producer.go_back() {
                Ok(true) => step_to!(BrowserTestStep::AwaitBack),
                Ok(false) => {
                    test.failures.push("go_back returned Ok(false)".into());
                    step_to!(BrowserTestStep::ApplySettings);
                }
                Err(e) => {
                    test.failures.push(format!("go_back: {e}"));
                    step_to!(BrowserTestStep::ApplySettings);
                }
            }
        }
        BrowserTestStep::AwaitBack => {
            if test.last_completed_url.contains("history-1") {
                println!("demo-mac: browser-test: go_back navigated to history-1");
                step_to!(BrowserTestStep::GoForward);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push(format!(
                    "go_back didn't navigate to history-1 (saw '{}')",
                    test.last_completed_url
                ));
                step_to!(BrowserTestStep::ApplySettings);
            }
        }
        BrowserTestStep::GoForward => {
            if await_ms!(200) {
                return;
            }
            match state.producer.go_forward() {
                Ok(true) => step_to!(BrowserTestStep::AwaitForward),
                Ok(false) => {
                    test.failures.push("go_forward returned Ok(false)".into());
                    step_to!(BrowserTestStep::ApplySettings);
                }
                Err(e) => {
                    test.failures.push(format!("go_forward: {e}"));
                    step_to!(BrowserTestStep::ApplySettings);
                }
            }
        }
        BrowserTestStep::AwaitForward => {
            if test.last_completed_url.contains("history-2") {
                println!("demo-mac: browser-test: go_forward navigated to history-2");
                step_to!(BrowserTestStep::ApplySettings);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push(format!(
                    "go_forward didn't navigate to history-2 (saw '{}')",
                    test.last_completed_url
                ));
                step_to!(BrowserTestStep::ApplySettings);
            }
        }
        BrowserTestStep::ApplySettings => {
            let settings = scrying::WebSurfaceSettings {
                zoom_factor: Some(1.5),
                javascript_enabled: Some(true),
                devtools_enabled: Some(false),
                user_agent: Some("scrying-demo-test/0.1".into()),
                ..Default::default()
            };
            test.settings_ok = Some(state.producer.apply_settings(&settings).is_ok());
            if test.settings_ok == Some(true) {
                println!("demo-mac: browser-test: apply_settings ok");
            } else {
                test.failures.push("apply_settings returned Err".into());
            }
            step_to!(BrowserTestStep::NavigateForFind);
        }
        BrowserTestStep::NavigateForFind => {
            if let Err(e) = state.producer.load_url("scrying-test://find-target") {
                test.failures.push(format!("load find-target: {e}"));
                step_to!(BrowserTestStep::Done);
                return;
            }
            step_to!(BrowserTestStep::AwaitFindPage);
        }
        BrowserTestStep::AwaitFindPage => {
            if test.last_loaded_page == "find-target" {
                step_to!(BrowserTestStep::FindInPage);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push("find-target never loaded".into());
                step_to!(BrowserTestStep::RequestPdf);
            }
        }
        BrowserTestStep::FindInPage => {
            if await_ms!(150) {
                return;
            }
            let opts = FindOptions::default();
            if let Err(e) = state.producer.find_in_page("scrying-find-marker", opts) {
                test.failures.push(format!("find_in_page: {e}"));
                step_to!(BrowserTestStep::RequestPdf);
                return;
            }
            step_to!(BrowserTestStep::AwaitFindResult);
        }
        BrowserTestStep::AwaitFindResult => {
            if let Some(matched) = state.producer.poll_find_match() {
                test.find_result = Some(matched);
                if matched {
                    println!("demo-mac: browser-test: find_in_page matched");
                } else {
                    test.failures
                        .push("find_in_page returned no match for known marker".into());
                }
                step_to!(BrowserTestStep::RequestPdf);
            } else if elapsed > Duration::from_secs(3) {
                test.failures.push("find_in_page never completed".into());
                step_to!(BrowserTestStep::RequestPdf);
            }
        }
        BrowserTestStep::RequestPdf => {
            if let Err(e) = state.producer.request_pdf() {
                test.failures.push(format!("request_pdf: {e}"));
                step_to!(BrowserTestStep::Done);
                return;
            }
            step_to!(BrowserTestStep::AwaitPdfResult);
        }
        BrowserTestStep::AwaitPdfResult => {
            if let Some(result) = state.producer.poll_pdf() {
                match result {
                    Ok(bytes) => {
                        let len = bytes.len();
                        test.pdf_bytes = Some(len);
                        if len > 100 {
                            println!("demo-mac: browser-test: PDF rendered ({len} bytes)");
                        } else {
                            test.failures
                                .push(format!("PDF rendered but suspiciously small ({len} bytes)"));
                        }
                    }
                    Err(msg) => {
                        test.pdf_error = Some(msg.clone());
                        test.failures.push(format!("PDF render failed: {msg}"));
                    }
                }
                step_to!(BrowserTestStep::Done);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push("request_pdf never completed".into());
                step_to!(BrowserTestStep::Done);
            }
        }
        BrowserTestStep::Done => {
            if test.failures.is_empty() {
                println!("demo-mac: browser-test: PASS — items 1, 3, 4, 9 verified at runtime");
                println!(
                    "  - history controls (go_back/go_forward observed via AddressChanged events)"
                );
                println!("  - settings (apply_settings returned Ok)");
                println!(
                    "  - URL schemes (scrying-test:// served {} pages successfully)",
                    if test.last_loaded_page == "find-target" {
                        3
                    } else {
                        2
                    }
                );
                println!(
                    "  - find_in_page → {:?}, request_pdf → {} bytes",
                    test.find_result,
                    test.pdf_bytes.unwrap_or(0)
                );
                event_loop.exit();
            } else {
                eprintln!("demo-mac: browser-test: FAIL");
                for f in &test.failures {
                    eprintln!("  - {f}");
                }
                std::process::exit(1);
            }
        }
    }
}

fn advance_interaction_state_test(state: &mut AppState, event_loop: &ActiveEventLoop) {
    let Some(test) = state.interaction_state_test.as_mut() else {
        return;
    };
    let now = Instant::now();
    if test.step_started_at.is_none() {
        test.step_started_at = Some(now);
    }
    let elapsed = now.duration_since(test.step_started_at.unwrap_or(now));
    let step = test.step;
    macro_rules! step_to {
        ($next:expr) => {{
            test.step = $next;
            test.step_started_at = Some(Instant::now());
        }};
    }
    macro_rules! await_ms {
        ($ms:expr) => {
            elapsed < Duration::from_millis($ms)
        };
    }
    const A: &str = "scrying-test://history-1";
    const B: &str = "scrying-test://history-2";
    const C: &str = "scrying-test://find-target";
    match step {
        InteractionStateStep::LoadA => {
            if let Err(e) = state.producer.load_url(A) {
                test.failures.push(format!("load A: {e}"));
                step_to!(InteractionStateStep::Done);
                return;
            }
            step_to!(InteractionStateStep::AwaitA);
        }
        InteractionStateStep::AwaitA => {
            if test.last_completed_url == A {
                step_to!(InteractionStateStep::LoadB);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push("page A never loaded".into());
                step_to!(InteractionStateStep::Done);
            }
        }
        InteractionStateStep::LoadB => {
            if let Err(e) = state.producer.load_url(B) {
                test.failures.push(format!("load B: {e}"));
                step_to!(InteractionStateStep::Done);
                return;
            }
            step_to!(InteractionStateStep::AwaitB);
        }
        InteractionStateStep::AwaitB => {
            if test.last_completed_url == B {
                step_to!(InteractionStateStep::LoadC);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push("page B never loaded".into());
                step_to!(InteractionStateStep::Done);
            }
        }
        InteractionStateStep::LoadC => {
            if let Err(e) = state.producer.load_url(C) {
                test.failures.push(format!("load C: {e}"));
                step_to!(InteractionStateStep::Done);
                return;
            }
            step_to!(InteractionStateStep::AwaitC);
        }
        InteractionStateStep::AwaitC => {
            if test.last_completed_url == C {
                step_to!(InteractionStateStep::Serialize);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push("page C never loaded".into());
                step_to!(InteractionStateStep::Done);
            }
        }
        InteractionStateStep::Serialize => {
            if await_ms!(250) {
                return;
            }
            match state.producer.serialize_interaction_state() {
                Some(bytes) if !bytes.is_empty() => {
                    println!(
                        "demo-mac: interaction-state-test: serialized {} bytes at C",
                        bytes.len()
                    );
                    test.serialized = Some(bytes);
                    step_to!(InteractionStateStep::GoBackOne);
                }
                Some(_) => {
                    test.failures
                        .push("serialize_interaction_state returned empty blob".into());
                    step_to!(InteractionStateStep::Done);
                }
                None => {
                    test.failures
                        .push("serialize_interaction_state returned None".into());
                    step_to!(InteractionStateStep::Done);
                }
            }
        }
        InteractionStateStep::GoBackOne => {
            if await_ms!(150) {
                return;
            }
            match state.producer.go_back() {
                Ok(true) => step_to!(InteractionStateStep::AwaitBackOne),
                Ok(false) => {
                    test.failures.push("go_back #1 returned Ok(false)".into());
                    step_to!(InteractionStateStep::Done);
                }
                Err(e) => {
                    test.failures.push(format!("go_back #1: {e}"));
                    step_to!(InteractionStateStep::Done);
                }
            }
        }
        InteractionStateStep::AwaitBackOne => {
            if test.last_completed_url == B {
                step_to!(InteractionStateStep::GoBackTwo);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push(format!(
                    "go_back #1 didn't land on B (saw '{}')",
                    test.last_completed_url
                ));
                step_to!(InteractionStateStep::Done);
            }
        }
        InteractionStateStep::GoBackTwo => {
            if await_ms!(150) {
                return;
            }
            match state.producer.go_back() {
                Ok(true) => step_to!(InteractionStateStep::AwaitBackTwo),
                Ok(false) => {
                    test.failures.push("go_back #2 returned Ok(false)".into());
                    step_to!(InteractionStateStep::Done);
                }
                Err(e) => {
                    test.failures.push(format!("go_back #2: {e}"));
                    step_to!(InteractionStateStep::Done);
                }
            }
        }
        InteractionStateStep::AwaitBackTwo => {
            if test.last_completed_url == A {
                step_to!(InteractionStateStep::Restore);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push(format!(
                    "go_back #2 didn't land on A (saw '{}')",
                    test.last_completed_url
                ));
                step_to!(InteractionStateStep::Done);
            }
        }
        InteractionStateStep::Restore => {
            if await_ms!(150) {
                return;
            }
            let bytes = match test.serialized.as_ref() {
                Some(b) => b.clone(),
                None => {
                    test.failures.push("no serialized blob to restore".into());
                    step_to!(InteractionStateStep::Done);
                    return;
                }
            };
            test.last_completed_url.clear();
            match state.producer.restore_interaction_state(&bytes) {
                Ok(()) => {
                    println!("demo-mac: interaction-state-test: restore_interaction_state ok");
                    step_to!(InteractionStateStep::AwaitRestore);
                }
                Err(e) => {
                    test.failures
                        .push(format!("restore_interaction_state: {e}"));
                    step_to!(InteractionStateStep::Done);
                }
            }
        }
        InteractionStateStep::AwaitRestore => {
            if test.last_completed_url == C {
                println!("demo-mac: interaction-state-test: restored to C");
                step_to!(InteractionStateStep::Verify);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push(format!(
                    "restore didn't reload C (saw '{}')",
                    test.last_completed_url
                ));
                step_to!(InteractionStateStep::Done);
            }
        }
        InteractionStateStep::Verify => {
            if await_ms!(200) {
                return;
            }
            if !state.producer.can_go_back() {
                test.failures
                    .push("post-restore can_go_back was false (expected true)".into());
            }
            if state.producer.can_go_forward() {
                test.failures
                    .push("post-restore can_go_forward was true (expected false)".into());
            }
            step_to!(InteractionStateStep::Done);
        }
        InteractionStateStep::Done => {
            if test.failures.is_empty() {
                println!(
                    "demo-mac: interaction-state-test: PASS — serialize/restore round-trip verified"
                );
                println!(
                    "  - serialized at C ({} bytes), navigated back to A, restore landed on C",
                    test.serialized.as_ref().map(|b| b.len()).unwrap_or(0)
                );
                println!("  - post-restore can_go_back == true, can_go_forward == false");
                event_loop.exit();
            } else {
                eprintln!("demo-mac: interaction-state-test: FAIL");
                for f in &test.failures {
                    eprintln!("  - {f}");
                }
                std::process::exit(1);
            }
        }
    }
}

fn advance_pointer_input_test(state: &mut AppState, event_loop: &ActiveEventLoop) {
    let Some(test) = state.pointer_input_test.as_mut() else {
        return;
    };
    let now = Instant::now();
    if test.step_started_at.is_none() {
        test.step_started_at = Some(now);
    }
    let elapsed = now.duration_since(test.step_started_at.unwrap_or(now));
    let step = test.step;
    macro_rules! step_to {
        ($next:expr) => {{
            test.step = $next;
            test.step_started_at = Some(Instant::now());
        }};
    }
    macro_rules! await_ms {
        ($ms:expr) => {
            elapsed < Duration::from_millis($ms)
        };
    }
    match step {
        PointerInputStep::LoadPage => {
            if let Err(e) = state.producer.load_url("scrying-test://pointer") {
                test.failures.push(format!("load pointer page: {e}"));
                step_to!(PointerInputStep::Done);
                return;
            }
            step_to!(PointerInputStep::AwaitReady);
        }
        PointerInputStep::AwaitReady => {
            if test.saw_ready {
                println!("demo-mac: pointer-input-test: page ready");
                step_to!(PointerInputStep::SendDown);
            } else if elapsed > Duration::from_secs(5) {
                test.failures
                    .push("pointer page never posted 'ready'".into());
                step_to!(PointerInputStep::Done);
            }
        }
        PointerInputStep::SendDown => {
            if await_ms!(150) {
                return;
            }
            let event = PointerInput {
                kind: PointerEventKind::Down,
                device: PointerDevice::Touch,
                pointer_id: 1,
                point: (100, 100),
                pressure: 0.5,
                tilt: (0.0, 0.0),
            };
            if let Err(e) = state.producer.send_pointer_input(event) {
                test.failures.push(format!("send_pointer_input(Down): {e}"));
                step_to!(PointerInputStep::Done);
                return;
            }
            step_to!(PointerInputStep::SendMove);
        }
        PointerInputStep::SendMove => {
            if await_ms!(50) {
                return;
            }
            let event = PointerInput {
                kind: PointerEventKind::Update,
                device: PointerDevice::Touch,
                pointer_id: 1,
                point: (150, 150),
                pressure: 0.5,
                tilt: (0.0, 0.0),
            };
            if let Err(e) = state.producer.send_pointer_input(event) {
                test.failures
                    .push(format!("send_pointer_input(Update): {e}"));
                step_to!(PointerInputStep::Done);
                return;
            }
            step_to!(PointerInputStep::SendUp);
        }
        PointerInputStep::SendUp => {
            if await_ms!(50) {
                return;
            }
            let event = PointerInput {
                kind: PointerEventKind::Up,
                device: PointerDevice::Touch,
                pointer_id: 1,
                point: (150, 150),
                pressure: 0.0,
                tilt: (0.0, 0.0),
            };
            if let Err(e) = state.producer.send_pointer_input(event) {
                test.failures.push(format!("send_pointer_input(Up): {e}"));
                step_to!(PointerInputStep::Done);
                return;
            }
            step_to!(PointerInputStep::SendLeave);
        }
        PointerInputStep::SendLeave => {
            if await_ms!(50) {
                return;
            }
            let event = PointerInput {
                kind: PointerEventKind::Leave,
                device: PointerDevice::Touch,
                pointer_id: 1,
                point: (150, 150),
                pressure: 0.0,
                tilt: (0.0, 0.0),
            };
            if let Err(e) = state.producer.send_pointer_input(event) {
                test.failures
                    .push(format!("send_pointer_input(Leave): {e}"));
                step_to!(PointerInputStep::Done);
                return;
            }
            step_to!(PointerInputStep::Verify);
        }
        PointerInputStep::Verify => {
            if await_ms!(400) {
                return;
            }
            if !test.saw_down {
                test.failures
                    .push("JS never observed pointerdown after send_pointer_input(Down)".into());
            }
            if !test.saw_move {
                test.failures
                    .push("JS never observed pointermove after send_pointer_input(Update)".into());
            }
            if !test.saw_up {
                test.failures
                    .push("JS never observed pointerup after send_pointer_input(Up)".into());
            }
            step_to!(PointerInputStep::Done);
        }
        PointerInputStep::Done => {
            if test.failures.is_empty() {
                println!(
                    "demo-mac: pointer-input-test: PASS — Down/Update/Up reached JS pointer listeners"
                );
                println!(
                    "  - JS observed: down={} move={} up={} leave={}",
                    test.saw_down, test.saw_move, test.saw_up, test.saw_leave
                );
                println!(
                    "  - WebKit reported pointerType = {:?} (macOS collapses every device to mouse)",
                    test.observed_pointer_type
                );
                event_loop.exit();
            } else {
                eprintln!("demo-mac: pointer-input-test: FAIL");
                for f in &test.failures {
                    eprintln!("  - {f}");
                }
                std::process::exit(1);
            }
        }
    }
}

fn advance_incognito_test(state: &mut AppState, event_loop: &ActiveEventLoop) {
    let Some(test) = state.incognito_test.as_mut() else {
        return;
    };
    let now = Instant::now();
    if test.step_started_at.is_none() {
        test.step_started_at = Some(now);
    }
    let elapsed = now.duration_since(test.step_started_at.unwrap_or(now));
    let step = test.step;
    macro_rules! step_to {
        ($next:expr) => {{
            test.step = $next;
            test.step_started_at = Some(Instant::now());
        }};
    }
    macro_rules! await_ms {
        ($ms:expr) => {
            elapsed < Duration::from_millis($ms)
        };
    }
    match step {
        IncognitoStep::SetCookie => {
            let cookie = Cookie {
                name: test.cookie_name.clone(),
                value: "phase-a".into(),
                domain: "example.com".into(),
                path: "/".into(),
                expires_at: None,
                is_secure: false,
                is_http_only: true,
                same_site: None,
                partitioned: false,
            };
            if let Err(e) = state.producer.set_cookie(&cookie) {
                test.failures
                    .push(format!("set_cookie on incognito producer: {e}"));
                step_to!(IncognitoStep::Done);
                return;
            }
            println!(
                "demo-mac: incognito-test: set_cookie '{}' on incognito producer",
                test.cookie_name
            );
            step_to!(IncognitoStep::AwaitSet);
        }
        IncognitoStep::AwaitSet => {
            if await_ms!(250) {
                return;
            }
            step_to!(IncognitoStep::QueryIncognito);
        }
        IncognitoStep::QueryIncognito => {
            if let Err(e) = state.producer.request_all_cookies() {
                test.failures
                    .push(format!("request_all_cookies on incognito: {e}"));
                step_to!(IncognitoStep::Done);
                return;
            }
            step_to!(IncognitoStep::AwaitQueryIncognito);
        }
        IncognitoStep::AwaitQueryIncognito => {
            if let Some(cookies) = state.producer.poll_cookies() {
                println!(
                    "demo-mac: incognito-test: incognito store reports {} cookie(s)",
                    cookies.len()
                );
                test.incognito_cookies = Some(cookies);
                step_to!(IncognitoStep::QueryPersistent);
            } else if elapsed > Duration::from_secs(3) {
                test.failures
                    .push("incognito producer's poll_cookies never returned".into());
                step_to!(IncognitoStep::Done);
            }
        }
        IncognitoStep::QueryPersistent => {
            let Some(second) = state.second_producer.as_mut() else {
                test.failures
                    .push("second_producer was None for incognito-test".into());
                step_to!(IncognitoStep::Done);
                return;
            };
            if let Err(e) = second.request_all_cookies() {
                test.failures
                    .push(format!("request_all_cookies on persistent: {e}"));
                step_to!(IncognitoStep::Done);
                return;
            }
            step_to!(IncognitoStep::AwaitQueryPersistent);
        }
        IncognitoStep::AwaitQueryPersistent => {
            let Some(second) = state.second_producer.as_mut() else {
                test.failures
                    .push("second_producer was None mid-test".into());
                step_to!(IncognitoStep::Done);
                return;
            };
            if let Some(cookies) = second.poll_cookies() {
                println!(
                    "demo-mac: incognito-test: persistent store reports {} cookie(s)",
                    cookies.len()
                );
                test.persistent_cookies = Some(cookies);
                step_to!(IncognitoStep::Verify);
            } else if elapsed > Duration::from_secs(3) {
                test.failures
                    .push("persistent producer's poll_cookies never returned".into());
                step_to!(IncognitoStep::Done);
            }
        }
        IncognitoStep::Verify => {
            let observed = test
                .incognito_cookies
                .as_ref()
                .and_then(|cs| cs.iter().find(|c| c.name == test.cookie_name));
            let in_incognito = observed.is_some();
            let http_only_round_tripped = observed.map(|c| c.is_http_only).unwrap_or(false);
            let in_persistent = test
                .persistent_cookies
                .as_ref()
                .map(|cs| cs.iter().any(|c| c.name == test.cookie_name))
                .unwrap_or(false);
            if !in_incognito {
                test.failures.push(format!(
                    "cookie '{}' missing from incognito producer's own store (set_cookie didn't take effect)",
                    test.cookie_name
                ));
            }
            if in_incognito && !http_only_round_tripped {
                test.failures.push(format!(
                    "cookie '{}' was set with is_http_only=true but observed back as is_http_only=false — round-trip regression in cookies module",
                    test.cookie_name
                ));
            }
            if in_persistent {
                test.failures.push(format!(
                    "cookie '{}' leaked into the persistent comparison producer's store — incognito isolation is broken",
                    test.cookie_name
                ));
            }
            step_to!(IncognitoStep::Done);
        }
        IncognitoStep::Done => {
            if test.failures.is_empty() {
                println!(
                    "demo-mac: incognito-test: PASS — non_persistent stores stay isolated from persistent ones"
                );
                println!(
                    "  - set_cookie on incognito producer was visible to its own request_all_cookies"
                );
                println!("  - same cookie was absent from a separate persistent producer's store");
                event_loop.exit();
            } else {
                eprintln!("demo-mac: incognito-test: FAIL");
                for f in &test.failures {
                    eprintln!("  - {f}");
                }
                std::process::exit(1);
            }
        }
    }
}

fn finalize_two_tabs_test(state: &mut AppState, event_loop: &ActiveEventLoop) {
    let Some(test) = state.two_tabs_test.take() else {
        return;
    };
    let mut failures = Vec::<String>::new();
    let tab1_history1 = test.tab1_urls.iter().any(|u| u.contains("history-1"));
    let tab1_history2 = test.tab1_urls.iter().any(|u| u.contains("history-2"));
    let tab2_history2 = test.tab2_urls.iter().any(|u| u.contains("history-2"));
    let tab2_history1 = test.tab2_urls.iter().any(|u| u.contains("history-1"));

    if !tab1_history1 {
        failures.push("tab 1 never observed any nav event for scrying-test://history-1".into());
    }
    if !tab2_history2 {
        failures.push("tab 2 never observed any nav event for scrying-test://history-2".into());
    }
    if tab1_history2 {
        failures.push(
            "tab 1 saw a nav event for scrying-test://history-2 — cross-talk between independent producers".into(),
        );
    }
    if tab2_history1 {
        failures.push(
            "tab 2 saw a nav event for scrying-test://history-1 — cross-talk between independent producers".into(),
        );
    }

    if failures.is_empty() {
        println!(
            "demo-mac: two-tabs: PASS — multi-instance independence verified ({} tab-1 urls, {} tab-2 urls, no cross-talk)",
            test.tab1_urls.len(),
            test.tab2_urls.len(),
        );
        event_loop.exit();
    } else {
        eprintln!("demo-mac: two-tabs: FAIL");
        for f in &failures {
            eprintln!("  - {f}");
        }
        std::process::exit(1);
    }
}

fn advance_capture_test(state: &mut AppState, event_loop: &ActiveEventLoop) {
    let Some(test) = state.capture_test.as_mut() else {
        return;
    };
    let live_started_at = *test.live_started_at.get_or_insert_with(Instant::now);
    let elapsed = live_started_at.elapsed();
    if elapsed >= test.next_activity_report_at {
        let diagnostics = state.producer.capture_diagnostics();
        println!(
            "demo-mac: capture activity at {:.2}s: frames={}, complete={}, idle={}, visible={:?}, minimized={:?}, focused={}",
            elapsed.as_secs_f64(),
            test.frame_dims.len(),
            diagnostics.frame_status_complete,
            diagnostics.frame_status_idle,
            state.window.is_visible(),
            state.window.is_minimized(),
            state.window.has_focus(),
        );
        test.next_activity_report_at = elapsed + Duration::from_secs(1);
    }

    match state.producer.try_acquire_frame() {
        Ok(Some(scrying::WebSurfaceFrame::Native(scrying::NativeFrame::MetalTextureRef(
            frame,
        )))) => {
            let dims = (frame.size.width, frame.size.height);
            if let Some(test) = state.capture_test.as_mut() {
                test.frame_dims.push(dims);
            }
        }
        Ok(Some(_other)) => {
            if let Some(test) = state.capture_test.as_mut() {
                test.failures
                    .push("try_acquire_frame returned non-Metal frame variant".into());
            }
            finalize_capture_test(state, event_loop);
            return;
        }
        Ok(None) => {
        }
        Err(error) => {
            if state
                .capture_test
                .as_ref()
                .is_some_and(|test| test.stress_test)
            {
                eprintln!("SCRY_STRESS_FAIL frames=0 elapsed_ms=0 reason={error}");
            }
            if let Some(test) = state.capture_test.as_mut() {
                test.failures
                    .push(format!("try_acquire_frame error: {error}"));
            }
            finalize_capture_test(state, event_loop);
            return;
        }
    }

    if state
        .capture_test
        .as_ref()
        .is_some_and(|test| test.stress_test)
    {
        let now = Instant::now();
        let messages = state.stress_messages;
        let Some(test) = state.capture_test.as_mut() else {
            return;
        };
        if test.stress_started_at.is_none() && !test.frame_dims.is_empty() {
            test.stress_started_at = Some(now);
            test.stress_last_heartbeat_at = Some(now);
            test.stress_last_frames = test.frame_dims.len();
            test.stress_last_messages = messages;
        }
        let Some(started_at) = test.stress_started_at else {
            return;
        };
        let elapsed = started_at.elapsed();
        if test
            .stress_last_heartbeat_at
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(5))
        {
            if test.frame_dims.len() <= test.stress_last_frames
                || messages <= test.stress_last_messages
            {
                test.stress_failures = test.stress_failures.saturating_add(1);
            }
            println!("SCRY_STRESS frames={}", test.frame_dims.len());
            test.stress_last_frames = test.frame_dims.len();
            test.stress_last_messages = messages;
            test.stress_last_heartbeat_at = Some(now);
        }
        if elapsed >= Duration::from_secs(600) {
            if test.frame_dims.len() > 0 && messages > 0 && test.stress_failures == 0 {
                println!(
                    "SCRY_STRESS_DONE frames={} elapsed_ms={}",
                    test.frame_dims.len(),
                    elapsed.as_millis()
                );
                event_loop.exit();
            } else {
                eprintln!(
                    "SCRY_STRESS_FAIL frames={} messages={messages} failures={}",
                    test.frame_dims.len(),
                    test.stress_failures
                );
                std::process::exit(1);
            }
        }
        return;
    }

    let saw_enough = state
        .capture_test
        .as_ref()
        .map(|test| {
            test.expected_dims.iter().all(|expected| {
                test.frame_dims
                    .iter()
                    .filter(|actual| *actual == expected)
                    .count()
                    >= test.frames_per_size
            })
        })
        .unwrap_or(true);
    let timed_out = live_started_at.elapsed() > Duration::from_secs(30);
    if saw_enough || timed_out {
        if !saw_enough && let Some(test) = state.capture_test.as_mut() {
            test.failures.push(format!(
                "captured {} frame(s) within 30s without observing {} frame(s) at every expected size",
                test.frame_dims.len(),
                test.frames_per_size,
            ));
        }
        finalize_capture_test(state, event_loop);
    }
}

fn finalize_capture_test(state: &mut AppState, event_loop: &ActiveEventLoop) {
    let Some(test) = state.capture_test.take() else {
        return;
    };
    let mut failures = test.failures;
    let diagnostics = state.producer.capture_diagnostics();
    for expected in &test.expected_dims {
        let count = test
            .frame_dims
            .iter()
            .filter(|actual| *actual == expected)
            .count();
        if count < test.frames_per_size {
            failures.push(format!(
                "observed {count} frame(s) at {}x{}, expected at least {}",
                expected.0, expected.1, test.frames_per_size,
            ));
        }
    }
    for &(w, h) in &test.frame_dims {
        if !test.expected_dims.contains(&(w, h)) {
            failures.push(format!("unexpected capture dimensions {w}x{h}"));
        }
    }
    if failures.is_empty() {
        let sizes = test
            .expected_dims
            .iter()
            .map(|(w, h)| format!("{w}x{h}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "demo-mac: capture-test: PASS — SCK pipeline delivered {} frames across [{}]",
            test.frame_dims.len(),
            sizes,
        );
        event_loop.exit();
    } else {
        eprintln!("demo-mac: capture-test: FAIL");
        for f in &failures {
            eprintln!("  - {f}");
        }
        eprintln!(
            "  - pre-import frame diagnostics: no-latest-sample={}, no-image-payload={}, config-revision-pending={}, source-dimension-mismatch={}, empty-crop={}",
            diagnostics.no_latest_sample,
            diagnostics.sample_without_image_payload,
            diagnostics.configuration_revision_pending,
            diagnostics.source_dimension_mismatch,
            diagnostics.empty_crop,
        );
        eprintln!(
            "  - SCK frame statuses: missing={}, complete={}, idle={}, blank={}, suspended={}, started={}, stopped={}, unknown={}, last={:?}",
            diagnostics.frame_status_missing,
            diagnostics.frame_status_complete,
            diagnostics.frame_status_idle,
            diagnostics.frame_status_blank,
            diagnostics.frame_status_suspended,
            diagnostics.frame_status_started,
            diagnostics.frame_status_stopped,
            diagnostics.frame_status_unknown,
            diagnostics.last_frame_status,
        );
        eprintln!(
            "  - capture revisions: requested={}, applied={}; last source dimensions={:?}, expected host dimensions={:?}",
            diagnostics.requested_config_revision,
            diagnostics.applied_config_revision,
            diagnostics.last_source_size,
            diagnostics.last_expected_source_size,
        );
        std::process::exit(1);
    }
}

fn advance_download_test(state: &mut AppState, event_loop: &ActiveEventLoop) {
    let Some(test) = state.download_test.as_mut() else {
        return;
    };
    let now = Instant::now();
    if test.step_started_at.is_none() {
        test.step_started_at = Some(now);
    }
    let elapsed = now.duration_since(test.step_started_at.unwrap_or(now));
    let step = test.step;
    macro_rules! step_to {
        ($next:expr) => {{
            test.step = $next;
            test.step_started_at = Some(Instant::now());
        }};
    }
    macro_rules! await_ms {
        ($ms:expr) => {
            elapsed < Duration::from_millis($ms)
        };
    }
    match step {
        DownloadStep::PhaseALoad => {
            if let Err(e) = state.producer.load_url(&test.download_url) {
                test.failures.push(format!("phase A load: {e}"));
                step_to!(DownloadStep::Done);
                return;
            }
            step_to!(DownloadStep::PhaseAAwaitFinish);
        }
        DownloadStep::PhaseAAwaitFinish => {
            let candidate = test
                .started
                .iter()
                .max_by_key(|(id, _)| id.0)
                .map(|(id, _)| *id);
            let Some(id) = candidate else {
                if elapsed > Duration::from_secs(5) {
                    test.failures
                        .push("phase A: no DownloadStarted observed within 5s".into());
                    step_to!(DownloadStep::Done);
                }
                return;
            };
            if test.finished.contains_key(&id) {
                test.phase_a_id = Some(id);
                step_to!(DownloadStep::PhaseAVerifyFile);
            } else if elapsed > Duration::from_secs(5) {
                test.failures.push(format!(
                    "phase A: DownloadStarted({}) seen but no DownloadFinished within 5s",
                    id.0
                ));
                step_to!(DownloadStep::Done);
            }
        }
        DownloadStep::PhaseAVerifyFile => {
            let Some(id) = test.phase_a_id else {
                step_to!(DownloadStep::Done);
                return;
            };
            let started = test.started.get(&id).cloned_path();
            let path = match started {
                Some(p) => p,
                None => {
                    test.failures
                        .push("phase A: lost DownloadStarted record".into());
                    step_to!(DownloadStep::Done);
                    return;
                }
            };
            if path.as_os_str().is_empty() {
                test.failures.push(format!(
                    "phase A: DownloadStarted carried an empty destination_path for id {}",
                    id.0
                ));
                step_to!(DownloadStep::Done);
                return;
            }
            let finished_error = test.finished.get(&id).cloned().flatten();
            if let Some(err) = finished_error {
                test.failures
                    .push(format!("phase A: DownloadFinished error: {err}"));
                step_to!(DownloadStep::Done);
                return;
            }
            if !test.progress_seen.contains(&id) {
                test.failures.push(format!(
                    "phase A: no DownloadProgress observed for id {} (final-tick should always emit)",
                    id.0
                ));
            }
            match std::fs::read(&path) {
                Ok(actual) => {
                    let expected = download_test_body();
                    if actual != expected {
                        test.failures.push(format!(
                            "phase A: bytes on disk ({} bytes) don't match served payload ({} bytes)",
                            actual.len(),
                            expected.len()
                        ));
                    } else {
                        println!(
                            "demo-mac: download-test: phase A: {} bytes landed at {} (matches served payload)",
                            actual.len(),
                            path.display()
                        );
                    }
                }
                Err(e) => {
                    test.failures.push(format!(
                        "phase A: couldn't read destination file {}: {e}",
                        path.display()
                    ));
                }
            }
            step_to!(DownloadStep::PhaseBInstallCancelHandler);
        }
        DownloadStep::PhaseBInstallCancelHandler => {
            state
                .producer
                .set_download_handler(|_request| DownloadDecision::Cancel);
            step_to!(DownloadStep::PhaseBLoad);
        }
        DownloadStep::PhaseBLoad => {
            if await_ms!(150) {
                return;
            }
            if let Err(e) = state.producer.load_url(&test.download_url) {
                test.failures.push(format!("phase B load: {e}"));
                step_to!(DownloadStep::Done);
                return;
            }
            step_to!(DownloadStep::PhaseBAwaitCancel);
        }
        DownloadStep::PhaseBAwaitCancel => {
            let cancelled_max = test.cancelled.keys().map(|id| id.0).max();
            let known_phase_a = test.phase_a_id.map(|id| id.0).unwrap_or(0);
            let Some(cancelled_id) = cancelled_max.filter(|m| *m > known_phase_a).map(DownloadId)
            else {
                if elapsed > Duration::from_secs(5) {
                    test.failures
                        .push("phase B: no DownloadCancelled observed within 5s".into());
                    step_to!(DownloadStep::Done);
                }
                return;
            };
            test.phase_b_id = Some(cancelled_id);
            if test.started.contains_key(&cancelled_id) {
                test.failures.push(format!(
                    "phase B: host Cancel decision still emitted DownloadStarted for id {}",
                    cancelled_id.0
                ));
            }
            if test.finished.contains_key(&cancelled_id) {
                test.failures.push(format!(
                    "phase B: host Cancel decision still emitted DownloadFinished for id {}",
                    cancelled_id.0
                ));
            }
            println!(
                "demo-mac: download-test: phase B: DownloadCancelled fired for id {} after host Cancel decision",
                cancelled_id.0
            );
            state.producer.clear_download_handler();
            step_to!(DownloadStep::PhaseCCancelUnknown);
        }
        DownloadStep::PhaseCCancelUnknown => {
            match state.producer.cancel_download(DownloadId(99_999_999)) {
                Ok(false) => {
                    test.phase_c_unknown_returned_false = true;
                    println!(
                        "demo-mac: download-test: phase C: cancel_download(unknown) returned Ok(false) as expected"
                    );
                }
                Ok(true) => test
                    .failures
                    .push("phase C: cancel_download(unknown) returned Ok(true)".into()),
                Err(e) => test
                    .failures
                    .push(format!("phase C: cancel_download(unknown): {e}")),
            }
            step_to!(DownloadStep::PhaseDInstallAuthHandler);
        }
        DownloadStep::PhaseDInstallAuthHandler => {
            state.producer.set_auth_handler(|challenge| {
                eprintln!(
                    "demo-mac: download-test: auth challenge for host '{}' method '{}'",
                    challenge.host, challenge.auth_method
                );
                AuthDisposition::UseCredential {
                    username: DOWNLOAD_AUTH_USER.to_string(),
                    password: DOWNLOAD_AUTH_PASS.to_string(),
                }
            });
            step_to!(DownloadStep::PhaseDLoad);
        }
        DownloadStep::PhaseDLoad => {
            if await_ms!(150) {
                return;
            }
            if let Err(e) = state.producer.start_download(&test.download_auth_url) {
                test.failures.push(format!("phase D start_download: {e}"));
                step_to!(DownloadStep::Done);
                return;
            }
            step_to!(DownloadStep::PhaseDAwaitFinish);
        }
        DownloadStep::PhaseDAwaitFinish => {
            let phase_a = test.phase_a_id.map(|i| i.0).unwrap_or(0);
            let phase_b = test.phase_b_id.map(|i| i.0).unwrap_or(0);
            let baseline = phase_a.max(phase_b);
            let candidate = test
                .finished
                .keys()
                .copied()
                .filter(|id| id.0 > baseline)
                .max();
            let Some(id) = candidate else {
                if elapsed > Duration::from_secs(8) {
                    test.failures
                        .push("phase D: no DownloadFinished after auth challenge within 8s".into());
                    step_to!(DownloadStep::Done);
                }
                return;
            };
            if let Some(Some(error)) = test.finished.get(&id) {
                test.failures.push(format!(
                    "phase D: DownloadFinished error: {error} (auth handler didn't satisfy the challenge)"
                ));
                step_to!(DownloadStep::Done);
                return;
            }
            let started = test.started.get(&id);
            let path = match started {
                Some(s) => s.destination_path.clone(),
                None => {
                    test.failures
                        .push("phase D: DownloadFinished without matching DownloadStarted".into());
                    step_to!(DownloadStep::Done);
                    return;
                }
            };
            match std::fs::read(&path) {
                Ok(actual) => {
                    let expected = download_test_body();
                    if actual != expected {
                        test.failures.push(format!(
                            "phase D: bytes on disk ({} bytes) don't match served payload ({} bytes)",
                            actual.len(),
                            expected.len()
                        ));
                    } else {
                        println!(
                            "demo-mac: download-test: phase D: auth-protected download succeeded with {} bytes after credentials supplied",
                            actual.len()
                        );
                    }
                    if !test.download_level_auth_seen {
                        test.failures.push(
                            "phase D: expected download-level auth callback (AuthChallenged with AuthSource::Download) but never observed one"
                                .into(),
                        );
                    }
                }
                Err(e) => {
                    test.failures.push(format!(
                        "phase D: couldn't read auth-protected destination file {}: {e}",
                        path.display()
                    ));
                }
            }
            state.producer.clear_auth_handler();
            step_to!(DownloadStep::PhaseELoad);
        }
        DownloadStep::PhaseELoad => {
            if await_ms!(150) {
                return;
            }
            if let Err(e) = state.producer.load_url(&test.download_slow_url) {
                test.failures.push(format!("phase E load: {e}"));
                step_to!(DownloadStep::Done);
                return;
            }
            step_to!(DownloadStep::PhaseEAwaitProgress);
        }
        DownloadStep::PhaseEAwaitProgress => {
            let baseline = [
                test.phase_a_id.map(|i| i.0).unwrap_or(0),
                test.phase_b_id.map(|i| i.0).unwrap_or(0),
            ]
            .into_iter()
            .max()
            .unwrap_or(0);
            let candidate = test
                .started
                .keys()
                .copied()
                .filter(|id| {
                    id.0 > baseline
                        && !test.cancelled.contains_key(id)
                        && !test.finished.contains_key(id)
                })
                .max();
            let Some(id) = candidate else {
                if elapsed > Duration::from_secs(5) {
                    test.failures.push(
                        "phase E: no DownloadStarted for slow-resumable download within 5s".into(),
                    );
                    step_to!(DownloadStep::Done);
                }
                return;
            };
            test.phase_e_id = Some(id);
            step_to!(DownloadStep::PhaseECancel);
        }
        DownloadStep::PhaseECancel => {
            let Some(id) = test.phase_e_id else {
                step_to!(DownloadStep::Done);
                return;
            };
            if await_ms!(1500) {
                return;
            }
            match state.producer.cancel_download(id) {
                Ok(true) => {
                    println!(
                        "demo-mac: download-test: phase E: cancel_download({}) -> Ok(true), awaiting resume_data",
                        id.0
                    );
                    step_to!(DownloadStep::PhaseEAwaitCancel);
                }
                Ok(false) => {
                    test.failures.push(format!(
                        "phase E: cancel_download({}) returned Ok(false) — entry was pruned before cancel",
                        id.0
                    ));
                    step_to!(DownloadStep::Done);
                }
                Err(e) => {
                    test.failures.push(format!("phase E: cancel_download: {e}"));
                    step_to!(DownloadStep::Done);
                }
            }
        }
        DownloadStep::PhaseEAwaitCancel => {
            let Some(id) = test.phase_e_id else {
                step_to!(DownloadStep::Done);
                return;
            };
            match test.cancelled.get(&id) {
                Some(Some(resume_data)) => {
                    println!(
                        "demo-mac: download-test: phase E: DownloadCancelled with {} bytes of resume_data",
                        resume_data.len()
                    );
                    step_to!(DownloadStep::PhaseEResume);
                }
                Some(None) => {
                    println!(
                        "demo-mac: download-test: phase E: DownloadCancelled but resume_data was None (WebKit declined to capture); skipping resume sub-phase"
                    );
                    step_to!(DownloadStep::Done);
                }
                None => {
                    if elapsed > Duration::from_secs(10) {
                        test.failures.push(format!(
                            "phase E: no DownloadCancelled for id {} within 10s",
                            id.0
                        ));
                        step_to!(DownloadStep::Done);
                    }
                }
            }
        }
        DownloadStep::PhaseEResume => {
            let Some(id) = test.phase_e_id else {
                step_to!(DownloadStep::Done);
                return;
            };
            let bytes = match test.cancelled.get(&id).and_then(|d| d.as_ref()) {
                Some(b) => b.clone(),
                None => {
                    test.failures
                        .push("phase E: resume_data unavailable at PhaseEResume".into());
                    step_to!(DownloadStep::Done);
                    return;
                }
            };
            let destination_path = match test.started.get(&id) {
                Some(s) => s.destination_path.clone(),
                None => {
                    test.failures.push(format!(
                        "phase E: no Started record for id {} at resume time",
                        id.0
                    ));
                    step_to!(DownloadStep::Done);
                    return;
                }
            };
            match state.producer.resume_download(&bytes, destination_path) {
                Ok(resumed_id) => {
                    println!(
                        "demo-mac: download-test: phase E: resume_download issued, resumed id = {}",
                        resumed_id.0
                    );
                    test.phase_e_resume_id = Some(resumed_id);
                }
                Err(e) => {
                    test.failures.push(format!("phase E: resume_download: {e}"));
                    step_to!(DownloadStep::Done);
                    return;
                }
            }
            step_to!(DownloadStep::PhaseEAwaitResume);
        }
        DownloadStep::PhaseEAwaitResume => {
            let Some(id) = test.phase_e_resume_id else {
                step_to!(DownloadStep::Done);
                return;
            };
            if test.finished.contains_key(&id) {
                step_to!(DownloadStep::PhaseEVerify);
            } else if elapsed > Duration::from_secs(20) {
                test.failures.push(format!(
                    "phase E: resumed download id {} never finished within 20s",
                    id.0
                ));
                step_to!(DownloadStep::Done);
            }
        }
        DownloadStep::PhaseEVerify => {
            let Some(id) = test.phase_e_resume_id else {
                step_to!(DownloadStep::Done);
                return;
            };
            if let Some(Some(error)) = test.finished.get(&id) {
                test.failures.push(format!(
                    "phase E: resumed download finished with error: {error}"
                ));
                step_to!(DownloadStep::Done);
                return;
            }
            let path = match test.started.get(&id) {
                Some(s) => s.destination_path.clone(),
                None => {
                    test.failures.push(format!(
                        "phase E: resumed download id {} had no Started record",
                        id.0
                    ));
                    step_to!(DownloadStep::Done);
                    return;
                }
            };
            match std::fs::read(&path) {
                Ok(actual) => {
                    let expected = download_test_body();
                    if actual != expected {
                        test.failures.push(format!(
                            "phase E: resumed bytes ({} bytes) don't match expected ({} bytes)",
                            actual.len(),
                            expected.len()
                        ));
                    } else {
                        println!(
                            "demo-mac: download-test: phase E: resumed download produced {} bytes matching the expected payload",
                            actual.len()
                        );
                    }
                }
                Err(e) => {
                    test.failures.push(format!(
                        "phase E: couldn't read resumed file {}: {e}",
                        path.display()
                    ));
                }
            }
            step_to!(DownloadStep::Done);
        }
        DownloadStep::Done => {
            if test.failures.is_empty() {
                println!("demo-mac: download-test: PASS — item 8 download pipeline verified");
                println!(
                    "  - basic: DownloadStarted/Progress/Finished events landed with id {} and bytes match served payload",
                    test.phase_a_id.map(|i| i.0).unwrap_or(0)
                );
                println!(
                    "  - host Cancel decision: DownloadCancelled fired (no Started, no Finished) for id {}",
                    test.phase_b_id.map(|i| i.0).unwrap_or(0)
                );
                println!("  - cancel_download(unknown_id): returned Ok(false) as expected");
                println!(
                    "  - basic-auth download via start_download: shared auth handler supplied credentials, download succeeded (download-level auth callback fired = {})",
                    test.download_level_auth_seen
                );
                match (test.phase_e_id, test.phase_e_resume_id) {
                    (Some(cancel_id), Some(resume_id)) => println!(
                        "  - resume: cancelled mid-stream (id {}), resume_download produced complete bytes (resumed id {})",
                        cancel_id.0, resume_id.0
                    ),
                    (Some(cancel_id), None) => println!(
                        "  - resume: cancelled (id {}), but server / WebKit didn't capture resume_data — soft skip",
                        cancel_id.0
                    ),
                    _ => println!("  - resume: not exercised this run"),
                }
                event_loop.exit();
            } else {
                eprintln!("demo-mac: download-test: FAIL");
                for f in &test.failures {
                    eprintln!("  - {f}");
                }
                std::process::exit(1);
            }
        }
    }
}

trait StartedRecordExt {
    fn cloned_path(self) -> Option<PathBuf>;
}

impl StartedRecordExt for Option<&StartedRecord> {
    fn cloned_path(self) -> Option<PathBuf> {
        self.map(|r| r.destination_path.clone())
    }
}

impl AppState {
    fn new(event_loop: &ActiveEventLoop, cli: Cli) -> Result<Self, Box<dyn std::error::Error>> {
        let window = event_loop.create_window(
            WindowAttributes::default()
                .with_title("scrying demo-mac")
                .with_inner_size(winit::dpi::LogicalSize::new(1024.0, 768.0))
                .with_visible(!cli.is_headless()),
        )?;
        let window = Arc::new(window);

        let ns_view_ptr = match window.window_handle()?.as_raw() {
            RawWindowHandle::AppKit(handle) => handle.ns_view.as_ptr(),
            other => return Err(format!("unexpected RawWindowHandle on macOS: {other:?}").into()),
        };

        let inner = window.inner_size();
        let webview_size = if cli.capture {
            PhysicalSize::new(inner.width / 2, inner.height)
        } else {
            PhysicalSize::new(inner.width, inner.height)
        };

        let data_root = demo_data_root()?;
        let data_dir = if cli.profile_test {
            let pid = std::process::id();
            data_root.join(format!("demo-mac-profile-test-{pid}"))
        } else if cli.incognito_test {
            data_root.join("demo-mac-incognito")
        } else if cli.download_test {
            let pid = std::process::id();
            data_root.join(format!("demo-mac-download-test-{pid}"))
        } else {
            data_root.join("demo-mac-profile")
        };
        let mut producer_config = WkWebViewProducerConfig::new(webview_size, &data_dir);
        producer_config.color_pipeline = cli.color_pipeline;
        if cli.incognito_test {
            producer_config = producer_config.non_persistent();
        }
        if cli.download_test {
            producer_config.download_dir = data_dir.join("download-output");
            let _ = std::fs::remove_dir_all(&producer_config.download_dir);
        }

        let url_schemes: Vec<(String, UrlSchemeHandlerFn)> = if cli.browser_test
            || cli.interaction_state_test
            || cli.pointer_input_test
            || cli.download_test
            || cli.two_tabs
            || cli.capture_test
        {
            vec![("scrying-test".to_string(), browser_test_scheme_handler())]
        } else {
            Vec::new()
        };

        let mut producer = unsafe {
            WkWebViewProducer::new_with_url_schemes(ns_view_ptr, producer_config, url_schemes)?
        };

        if !cli.scripted
            && !cli.profile_test
            && !cli.two_tabs
            && !cli.browser_test
            && !cli.interaction_state_test
            && !cli.pointer_input_test
            && !cli.incognito_test
            && !cli.download_test
        {
            let initial_url = if cli.stress_test {
                "scrying-test://capture?activity=1"
            } else if cli.capture_test {
                if cli.capture_activity {
                    "scrying-test://capture?activity=1"
                } else {
                    "scrying-test://capture"
                }
            } else {
                INITIAL_URL
            };
            if let Err(error) = producer.load_url(initial_url) {
                eprintln!("demo-mac: initial load_url failed: {error}");
            } else {
                println!("demo-mac: started loading {initial_url}");
            }
        }

        let second_producer = if cli.incognito_test {
            let pid = std::process::id();
            let persistent_data_dir =
                data_root.join(format!("demo-mac-incognito-persistent-{pid}"));
            let second_config = WkWebViewProducerConfig::new(
                PhysicalSize::new(inner.width, inner.height),
                &persistent_data_dir,
            );
            let second = unsafe { WkWebViewProducer::new(ns_view_ptr, second_config)? };
            println!("demo-mac: --incognito-test: spun up persistent comparison producer");
            Some(second)
        } else if cli.profile_test {
            let second_config = WkWebViewProducerConfig::new(webview_size, &data_dir);
            let second = unsafe { WkWebViewProducer::new(ns_view_ptr, second_config)? };
            println!("demo-mac: --profile-test: spun up persistent counterpart at same data_dir");
            Some(second)
        } else if cli.two_tabs {
            let half_height = inner.height / 2;
            let _ = producer.resize(PhysicalSize::new(inner.width, half_height));
            let _ = producer.set_offset(0.0, half_height as f32);
            let _ = producer.load_url("scrying-test://history-1");

            let second_data_dir = data_root.join("demo-mac-multi-tab");
            let second_config = WkWebViewProducerConfig::new(
                PhysicalSize::new(inner.width, half_height),
                &second_data_dir,
            );
            let second_url_schemes: Vec<(String, UrlSchemeHandlerFn)> =
                vec![("scrying-test".to_string(), browser_test_scheme_handler())];
            let second = unsafe {
                WkWebViewProducer::new_with_url_schemes(
                    ns_view_ptr,
                    second_config,
                    second_url_schemes,
                )?
            };
            let _ = second.load_url("scrying-test://history-2");
            println!("demo-mac: --two-tabs: spun up second producer");
            Some(second)
        } else {
            None
        };

        let render = if cli.capture {
            let mut r = pollster::block_on(WgpuRender::new(window.clone()))?;
            if cli.dump_every > 0 {
                r.dump_every = Some(cli.dump_every);
                println!(
                    "demo-mac: dumping every {} imported frame(s) to demo-mac-frame-NNNN.png",
                    cli.dump_every
                );
            }
            Some(r)
        } else {
            None
        };

        let resize_test_steps = if cli.resize_test {
            Some(vec![
                (1280, 800, Duration::from_secs(6)),
                (768, 600, Duration::from_secs(10)),
                (1024, 700, Duration::from_secs(14)),
            ])
        } else {
            None
        };

        let capture_test = (cli.capture_test || cli.stress_test).then(|| {
            let mut expected_dims = vec![(webview_size.width, webview_size.height)];
            if let Some(steps) = resize_test_steps.as_ref() {
                let scale_factor = window.scale_factor();
                expected_dims.extend(steps.iter().map(|(width, height, _)| {
                    capture_webview_size_for_logical_window(*width, *height, scale_factor)
                }));
                expected_dims.sort_unstable();
                expected_dims.dedup();
            }
            CaptureTestState {
                frame_dims: Vec::new(),
                expected_dims,
                frames_per_size: if cli.resize_test { 3 } else { 5 },
                capture_started_at: None,
                live_started_at: None,
                next_activity_report_at: Duration::ZERO,
                failures: Vec::new(),
                stress_test: cli.stress_test,
                stress_started_at: None,
                stress_last_heartbeat_at: None,
                stress_last_frames: 0,
                stress_last_messages: 0,
                stress_failures: 0,
            }
        });

        let scripted_state = if cli.scripted {
            let state = ScriptedState::new();
            let counter = Arc::clone(&state.cursor_handler_calls);
            producer.set_cursor_handler(move |_shape| {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            });
            Some(state)
        } else {
            None
        };

        let download_test_state = if cli.download_test {
            let urls = start_download_test_server(download_test_body()).map_err(
                |e| -> Box<dyn std::error::Error> {
                    format!("download-test: failed to start loopback server: {e}").into()
                },
            )?;
            println!("demo-mac: download-test: serving payload at {}", urls.plain);
            println!(
                "demo-mac: download-test: auth-required payload at {}",
                urls.auth_required
            );
            Some(DownloadTestState {
                download_url: urls.plain,
                download_auth_url: urls.auth_required,
                download_slow_url: urls.slow_resumable,
                ..DownloadTestState::default()
            })
        } else {
            None
        };

        Ok(Self {
            window,
            producer,
            render,
            capture_kickoff_at: cli.capture.then_some(Duration::from_secs(3)),
            capture_started: false,
            stress_messages: 0,
            resize_test_steps,
            resize_test_idx: 0,
            cursor: None,
            mouse_buttons: MouseVirtualKeys::default(),
            modifiers: KeyModifierFlags::default(),
            probe: cli.probe_snapshot.then(|| ProbeState {
                requested: false,
                request_at: Duration::from_secs(3),
            }),
            scripted: scripted_state,
            profile_test: cli.profile_test.then(|| ProfileTestState {
                cookie_name: format!("scrying-profile-{}", std::process::id()),
                ..ProfileTestState::default()
            }),
            second_producer,
            two_tabs_deadline: (cli.two_tabs && !cli.visible).then_some(Duration::from_secs(8)),
            two_tabs_test: cli.two_tabs.then(TwoTabsTestState::default),
            browser_test: cli.browser_test.then(BrowserTestState::default),
            interaction_state_test: cli
                .interaction_state_test
                .then(InteractionStateTestState::default),
            pointer_input_test: cli.pointer_input_test.then(PointerInputTestState::default),
            incognito_test: cli.incognito_test.then(|| IncognitoTestState {
                cookie_name: format!("scrying-incognito-{}", std::process::id()),
                ..IncognitoTestState::default()
            }),
            download_test: download_test_state,
            capture_test,
            started_at: Instant::now(),
        })
    }
}

fn capture_webview_size_for_logical_window(
    width: u32,
    height: u32,
    scale_factor: f64,
) -> (u32, u32) {
    let physical = LogicalSize::new(width, height).to_physical::<u32>(scale_factor);
    (physical.width / 2, physical.height)
}

#[cfg(test)]
mod capture_size_tests {
    use super::capture_webview_size_for_logical_window;

    #[test]
    fn capture_resize_expectations_follow_display_scale() {
        assert_eq!(
            capture_webview_size_for_logical_window(1280, 800, 1.0),
            (640, 800)
        );
        assert_eq!(
            capture_webview_size_for_logical_window(1280, 800, 2.0),
            (1280, 1600)
        );
        assert_eq!(
            capture_webview_size_for_logical_window(768, 600, 2.0),
            (768, 1200)
        );
        assert_eq!(
            capture_webview_size_for_logical_window(1024, 700, 2.0),
            (1024, 1400)
        );
    }
}
