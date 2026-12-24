# scrying

<!-- Revised 2026-12-08 against scrying 0.8.1: registry version 0.8, macOS shared-event sync note, accessibility wording. -->

Capability-driven system-webview adapter — scry into WebView2/WKWebView/WPE/WebKitGTK and surface frames the host renderer can consume.

**macOS:** `WkWebViewProducer` starts in a native child overlay. It is visible
and interactive without capture setup. Live ScreenCaptureKit frames require
the app's macOS **Screen Recording** permission and an explicit successful
`start_capture` call. One-shot CPU snapshots do not require that permission.

**Linux WPE:** the producer is headless and requires WPEWebKit development
libraries plus a Vulkan-capable GPU bootstrap in a Wayland session. Scry
returns `Unsupported` for runtime resize; a fresh page remains 1024×768 after
a request for 320×240. Upstream WPE implements the headless resize vfunc, so
this is the producer's fixed-render-target limit, not an absent upstream
vfunc. Set the intended dimensions at construction. Touch input is refused
with `Unsupported`, and persistent browser profiles are unavailable. Two
producers were constructed in one process and independently navigated; each
returned its own DMABUF frame, but pixels were not compared. Repeated
lifecycle behavior and more than two concurrent producers remain unverified.
WPE has no native child-overlay or web-process recovery path. See the [WPE
deployment
constraints](../docs/wpe-deployment.md#constraints-before-installing) before
setup.

The name comes from *scrying* — gazing into a reflective surface for visions. The webview is the surface; the captured frame is the vision; this crate is the lens.

This crate is the home for system-webview-backed frame production. It is deliberately separate from [`grafting`](https://github.com/merely-made/wgpu-graft) (sibling repo): Graft imports native GPU resources, while this adapter owns system-webview probing, fallback selection, synchronization policy, and platform-specific frame-source integration.

The crate defaults to wgpu 30 and also carries `wgpu-28` and `wgpu-29`
features. Pick the row matching the host, with default features disabled for
28 or 29. `scrying::wgpu` re-exports the selected version so public device and
texture types cannot silently come from a different major.

## Rust support and CI

The crate's MSRV is Rust 1.97.1. The private Windows/macOS/Linux fleet runs
`python3 scripts/ci.py` on trusted `main`; GitHub Actions are not used for this
repository. CI build/test results are separate from headed hardware
qualification, including ScreenCaptureKit permission and WPE/Vulkan pixel
gates. Linux engine families run independently because GTK 3/GLib 0.18 and
GTK 4/GLib 0.22 cannot be combined through `--all-features`.

## See a page

From the repository root, use the host for your platform:

```sh
cargo run -p demo-win      # Windows: visible WebView2 page in a wgpu window
cargo run -p demo-mac      # macOS 14+: visible WKWebView overlay
cargo run -p demo-linux   # Debian/Ubuntu: writes scrying-linux-snapshot.png
```

Linux WebKitGTK 4.1 build prerequisites on Debian/Ubuntu:

```sh
sudo apt install -y build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev
```

For wgpu 30 hosts, the registry dependency is `scrying = "0.8"`. The
workspace demos share wgpu 30. The crate retains explicit `wgpu-28` and
`wgpu-29` compatibility features for existing consumers; select those with
default features disabled. `scrying::wgpu` re-exports the selected types.

## Current slice

The shared contract:

- `WebSurfaceMode` — imported texture, native child overlay, CPU snapshot, or unsupported.
- `WebSurfaceCapabilities` — platform/backend capability reporting.
- `WebSurfaceFrame` — imported native frame, CPU RGBA frame, PNG snapshot, or overlay-only state.
- `WebSurfaceProducer` — producer trait that platform implementations satisfy.
- `PlatformWebSurfaceProducer` / `PlatformWebSurfaceConfig` — cfg-selected aliases for the current target platform's primary concrete producer and config. Linux selects the WPE producer type; the `wpe` feature enables its runtime FFI. Its shared-fd DCC DMABUF path is pixel-verified on AMD Renoir/RADV.
- `OverlayOnlyProducer` — conservative fallback when no capture backend is available.

## Frame transfer policy

Use the transfer-aware producer/importer entry point when a host needs to
select or constrain the path into its wgpu device:

```rust,ignore
let imported = importer.import_from_producer(&mut producer, FrameTransfer::PreferGpu)?;
```

`FrameTransfer::PreferGpu` requests a native frame first and performs CPU
acquisition plus host texture upload when the producer or native import path
is unavailable. A pending active native stream reports `NotReady` so the
caller can continue polling instead of receiving stale CPU pixels. `GpuOnly`
and `CpuOnly` are strict. A mismatch returns
`WebSurfaceError::UnsupportedTransfer` or `InteropError::UnsupportedTransfer`;
neither strict mode silently takes the other path. `TextureImporter::import_surface_frame`
accepts an already-acquired frame and cannot retry producer capture, so use
`WgpuTextureImporter::import_from_producer` when PreferGpu fallback is wanted.
Use `import_from_producer_with_path` when the host must know the completed
route: it returns `(ImportedTexture, TransferPath::{Gpu,Cpu})`, with `Cpu`
reported only after the actual fallback upload succeeds. The legacy
`import_from_producer` keeps its `ImportedTexture` return shape and delegates
to the tagged call.
Event-loop consumers can use `try_import_from_producer_with_path`; it returns
`None` while capture is pending and keeps PreferGpu fallback nonblocking.
Producers without a safe nonblocking transfer route return a typed unsupported
error from the new poll API. `try_acquire_frame` retains its existing behavior
for compatibility.
Legacy producer/importer entry points preserve their pre-policy behavior.

Producer choices map to the available paths:

- WebView2: GPU-only WGC texture, or CPU-only PNG snapshot decoded to RGBA.
- WKWebView: GPU-only after explicit ScreenCaptureKit startup; CPU-only uses
  `takeSnapshot:`. Startup remains native-overlay by default.
- WebKitGTK 4.1 and 6.0: CPU-only snapshot. GPU-only returns typed unsupported
  because these producers do not expose an importable native texture.
- WPE: GPU-only DMABUF, or CPU-only `wpe_buffer_import_to_pixels` for supported
  ARGB/XRGB DMABUF and ARGB SHM buffers. The active buffer/runtime may reject
  CPU import, which is surfaced as typed unsupported.

The legacy `ImportOptions` struct stays source-compatible. Its
`allow_copy_fallback: false` value maps to GpuOnly and `true` maps to PreferGpu
on `import_from_producer_with_options`; existing `import_frame(frame, &options)`
calls keep their prior behavior.

Platform selection is intentionally split:

- **scrying owns backend selection.** Platform modules, concrete producer aliases, and engine dependencies are `cfg(target_os = ...)` gated, so a Windows build selects WebView2, a macOS build selects WKWebView, and a Linux build selects the WPE type without compiling the other engine paths. Add `wpe` for the live WPEPlatform producer; without it the alias is a compile-only shell. WebKitGTK 4.1 and 6.0 remain opt-in Linux alternatives.
- **the host owns embedding.** The host still creates the window/event loop, supplies the native parent handle, chooses size/data-dir policy, and forwards native input/lifecycle events. Those responsibilities are application-specific and cannot be guessed reliably inside the library.
- **runtime capability probing stays layered on top.** `WebSurfaceCapabilities::probe` answers which surface modes are viable for the current GPU/OS/runtime after the target backend has been selected at compile time.

`WebSurfaceProducer` covers the full embeddable-webview surface, not just frame production:

- **Frame acquisition** — `acquire_frame`, plus producer-specific fast paths.
- **Layout** — `resize`, `set_offset`.
- **Navigation** — `navigate_to_string`, `navigate_to_url`. Both block until `NavigationCompleted`.
- **History** — `reload`, `stop`, `go_back`, `go_forward`, `can_go_back`, `can_go_forward`.
- **Input** — `send_mouse_input` (mouse + scroll + leave), `send_pointer_input` (touch / pen with pressure + tilt), `move_focus` (Programmatic / Next / Previous tab order). Drag-and-drop is implemented on the Windows producer's concrete type as `drag_enter` / `drag_over` / `drag_leave` / `drop_data` — the host supplies an `IDataObject` from its OLE drop-target callbacks. The trait-level `send_drag_input` stays platform-abstract; full cross-platform DnD waits for a unified data-carrier abstraction.
- **Ordered events** — `poll_web_surface_event` is the authoritative FIFO for navigation, page messages, and correlated command completions. `poll_navigation_event` and `poll_web_message` remain compatibility views; consumers choose one polling API, and draining either view consumes the same event. On Windows the compatibility readers remove the first matching event from a single FIFO.
- **Cursor reporting** — `poll_cursor_shape` returns the next [`CursorShape`] the engine wants the host to display (Pointer over a link, Text in an input, etc.).
- **JS and messaging** — `request_script_result(WebRequestId, script)` completes asynchronously as `WebSurfaceEvent::ScriptCompleted`; `post_web_message` and the page bridge cover host/page messages.
- **Cookies** — `request_cookies_for_url(WebRequestId, url)` completes asynchronously on WebView2 and WPE. WKWebView retains its direct all-cookie API and refuses URL-scoped reads because its translated cookie shape cannot preserve host-only matching.
- **DevTools** — `open_devtools_window` opens the engine's developer-tools UI.
- **Settings** — `apply_settings(&WebSurfaceSettings)` accepts a partial update of zoom factor, user-agent string, JS-enabled, devtools-enabled, default-context-menus, and built-in accelerator keys. `None` fields are left at the producer's current value.
- **Profiles** — platform configs take a persistent data directory. `non_persistent()` switches supported producers into incognito/private mode so browser-shaped hosts can create temporary tiles without touching the persistent profile.
- **Snapshots** — `capture_snapshot_png` returns encoded PNG bytes via the underlying engine's preview API.

Methods that aren't yet implemented on a given platform return [`WebSurfaceError::Unsupported`] rather than panicking, so consumers can probe the surface incrementally.

Per-platform producer modules:

| Platform | Module | Status | Capture path |
| --- | --- | --- | --- |
| Windows | [`webview2_composition_producer`] | **Implemented.** Reference implementation; runtime-driven by [`demo-scrying-winit`]. | WebView2 CompositionController → `Windows.UI.Composition.Visual` → `Windows.Graphics.Capture` → shared D3D11 NT-handle texture → `wgpu` D3D12 import. |
| macOS | [`wkwebview_producer`] | **Implemented.** Runtime-driven by [`demo-mac`]. Slices A–N + the `MetalTextureRef` import path all exercised end-to-end. See [`design_docs/2026-05-07_platform_ceilings.md`](../design_docs/2026-05-07_platform_ceilings.md). | `WKWebView` hosted in NSView → `ScreenCaptureKit` stream bound to the host window → `CMSampleBuffer` → `IOSurfaceRef` → `MTLTexture` (via `MTLDevice::newTextureWithDescriptor:iosurface:plane:`) → `wgpu` Metal import (via `wgpu::hal::metal::Device::texture_from_raw`). |
| Linux | [`wpe_producer`], [`webkitgtk_producer`], [`webkit6_producer`] | **Implemented behind backend features.** `wpe` enables the headless WPEPlatform producer; its wgpu 30 DMABUF path is pixel-verified on AMD Renoir/RADV. WebKitGTK 4.1 and 6.0 provide asynchronous CPU snapshot polling for `CpuOnly` / `PreferGpu`; strict `GpuOnly` is refused. | `WPEWebView` + `WPEViewBackendDMABuf` → `DmaBufImage` → Graft's host-side Vulkan import. |

## Capability matrix

`WebSurfaceCapabilities::features` is the host-facing contract for browser
operations. Every field is an explicit `Supported`, `Partial` (with a caveat),
or `Unsupported` status. Hosts should inspect it before selecting a fallback.
The matrix covers cookie read/write/delete/change events and attributes,
script execution/results/exceptions and timeout behavior, page capture,
developer tools, downloads, popups, drag/drop, pointer input, IME, and
accessibility. `degradation_reasons` carries stable explanations for backend
limits such as host API mismatches, reduced pointer metadata, and GTK's
blocking CPU snapshot path.

The current honest limits are important: the two optional WebKitGTK producers
do not expose correlated script results; WKWebView cannot perform an exact
URL-scoped cookie read, open
Safari Web Inspector or synthesize capture-mode drag payloads; WebView2's
portable drag method cannot carry its required `IDataObject`; and no
producer exports an accessibility tree. Cookie `SameSite` and
`Partitioned` fields are explicitly reported as unsupported on every current
backend, while secure, HttpOnly, and expiry attributes are reported
individually.

The Windows and macOS producers cover the producer/consumer split, lazy capture standup, lifecycle teardown, and platform-appropriate cross-API sync (D3D11 keyed-mutex on Windows; implicit IOSurface coherence + `MTLSharedEvent` scaffolding on macOS). The WPE producer exposes owned DMABUF frame metadata and duplicates its fds before releasing the WPE buffer back to the producer pool.

## Windows producer details

The Windows producer ([`webview2_composition_producer::WebView2CompositionProducer`]) owns the full WebView2 composition + WGC capture lifecycle:

- WebView2 environment + `ICoreWebView2CompositionController` + `ICoreWebView2Controller`
- `Windows.UI.Composition` compositor + desktop-window-target + root + WebView visuals
- `Windows.Graphics.Capture` item, frame pool, session
- A fresh NT-handle-shareable D3D11 destination texture for each delivered frame, ordered by the explicit producer fence. A texture still referenced by a host submission is not overwritten by later capture.
- Lazy `start_capture` + bounded first-frame block + post-resize tear-down/rebuild + stall-detection escape hatch (`force_restart_capture`)
- `navigate_to_string` and `navigate_to_url` wait for navigation completion. Call `wait_for_render_tick(timeout)` explicitly when two animation-frame callbacks are needed; hidden pages can pause those callbacks. The checked callback result does not guarantee a captured compositor paint.
- Optional `WebView2CompositionConfig::non_persistent()` InPrivate mode for producers whose cookie, local-storage, and IndexedDB state should die with the controller instead of persisting into `user_data_dir`
- `NewWindowRequested` event routing for `target="_blank"` / `window.open(...)`, with the default WebView2 popup suppressed so the host owns tab creation
- `ProcessFailed` routing to `NavigationEvent::ContentProcessTerminated`, plus DevTools-protocol diagnostic calls for bounded crash/recovery smokes
- `register_virtual_host_handler(host, handler)` for app-owned `https://{host}/...` content via WebView2 `WebResourceRequested`, using the same `UrlSchemeResponse` body/header shape as macOS custom schemes
- `set_request_filter(Some(filter))` puts each request to the host before it leaves, and again at every redirect. The filter gets the address, the method, the kind of request, the page shown and who asked, and answers `RequestDecision::{Allow, Block, Redirect(address)}`. It runs on the UI thread, and the request waits for it, so it must be quick. A blocked page leaves the one before it in place; anything else that is blocked gets an empty 403. Web sockets and a shared worker's own requests are not asked about.
- `DownloadStarting` routing to `NavigationEvent::DownloadStarted` / `DownloadProgress` / `DownloadFinished` / `DownloadCancelled`, with `set_download_handler`, `cancel_download`, `pause_download`, `resume_download`, and `can_resume_download` for host-owned destinations and live WebView2 operation control. WebView2 does not expose a portable offline resume-data blob through this path, so cancelled/interrupted events still carry `resume_data: None`.
- `BasicAuthenticationRequested` routing to `NavigationEvent::AuthChallenged` plus `set_auth_handler` for host-supplied HTTP Basic credentials. Challenges matching an active download URL are reported as `AuthSource::Download`; WebView2 otherwise surfaces Basic auth at the WebView level.
- `PermissionRequested` routing through `set_permission_handler` for camera, microphone, and sensor-like prompts
- Browser-convenience APIs: native `find_in_page` / `poll_find_match`, native `request_pdf` / `poll_pdf` using `PrintToPdfStream`, and `print()` via WebView2's print UI.
- `ContextMenuRequested` uses the native callback for trusted input and a document-start bridge for synthetic requests. `WebSurfaceSettings::default_context_menus_enabled` controls native menu display without disabling the callback.
- `DropDetected` routing through a document-start `DataTransfer` bridge; real page delivery still uses the concrete OLE `IDataObject` drag/drop helpers.
- `MediaCaptureStateChanged` routing through a document-start `getUserMedia` observer that tracks active audio/video tracks.
- Cookie-change callbacks for host cookie writes/deletes, page-side `document.cookie` writes, and native `Set-Cookie` response headers observed through `WebResourceResponseReceived`.

`WebView2 TextureStream` is not treated as the primary path because it is a page/media texture stream API, not a whole-webview compositor-output API.

The Windows native battery maintains a hidden-navigation control in its Core
suite and `--pixel-test` in its Capture suite. The pixel control checks the first
imported frame against a dedicated fixture with background corners and an
opaque contrasting center. The general form-control probe can cover those
corners at high DPI and is not the pixel fixture.

The lower-level building blocks live in [`windows_capture`]:

- `D3D11SharedTextureFactory::create_shared_texture_frame(...)` allocates an NT-handle-shareable D3D11 texture.
- `D3D11SharedTextureFactory::copy_capture_into_existing_target(...)` is the explicit-fence-only internal copy used by the composition producer. One-shot diagnostics use `copy_capture_into_shared_frame(...)`, which waits for the D3D11 copy before returning a fresh resource.
- `capture_graphics_item_frame_once(...)` and `capture_visual_frame_once(...)` are one-shot capture helpers used by the demo's startup probes.
- `DxgiSharedHandleBridge` wraps the `WebView2DxgiSharedHandleFrame` → `WebView2Dx12SharedFrame` → `WebSurfaceFrame::Native(NativeFrame::Dx12SharedTexture)` handoff.

## Fallbacks

`NativeChildOverlay` remains the normal native-overlay fallback on every platform. macOS supports `CpuSnapshot` end-to-end via `WKWebView.takeSnapshot` (synchronous via `capture_cpu_snapshot`, non-blocking via `request_snapshot` / `poll_snapshot`). WPE can also produce CPU pixels through `wpe_buffer_import_to_pixels` when the active buffer format is supported; unsupported formats return a typed error. WebKitGTK 4.1 and 6.0 provide snapshot tiers as well.

`CpuSnapshot` is useful for diagnostics, thumbnails, and low-frequency preview paths, but it is not the target for interactive composited web surfaces.

## macOS producer details

**Minimum macOS: 14.0 (Sonoma).** The producer hard-depends on `WKWebsiteDataStore::dataStoreForIdentifier:` (per-profile storage, macOS 14+) and `WKWebView::setInspectable:` (macOS 13.3+). It also uses `ScreenCaptureKit` (macOS 12.3+), `WKDownloadDelegate` (macOS 11.3+), and `WKWebView::interactionState` (macOS 12+). All of these are called unconditionally — there are no runtime-availability guards — so building or running against an older SDK / OS is unsupported. CI targets `macos-latest` (Apple Silicon, currently 14+) which matches.

The macOS producer ([`wkwebview_producer::WkWebViewProducer`]) was developed in slice-by-slice fashion. Slices A–N cover the core surface (lifecycle, SCK pipeline, navigation, mouse / scroll / keyboard, JS messaging, snapshots, KVO, cursor reporting, profile data store, MTLSharedEvent scaffolding, resize-applies-to-stream). Items 1–9 of the browser-class roadmap (history controls, new-window intercept, settings, custom URL schemes, process-failure recovery, auth pass-through, multi-instance, downloads, find + PDF) build on top to make scrying usable for browser-shape consumers. Both rosters are tracked in [`design_docs/2026-05-07_platform_ceilings.md`](../design_docs/2026-05-07_platform_ceilings.md) with API hooks and known limitations.

Browser-class additions on top of `WebSurfaceProducer`:

- **History.** `reload`, `stop`, `go_back`, `go_forward`, `can_go_back`, `can_go_forward` — straight `WKWebView` mappings.
- **New-window intercept.** `NavigationEvent::NewWindowRequested { url }` fires when a page tries to open a popup; the producer suppresses the engine-level popup so browser-shape consumers can route the URL into a new tab.
- **Settings.** `apply_settings(&WebSurfaceSettings)` applies zoom factor, custom user-agent, JS-enabled, and devtools (via `setInspectable`, macOS 13.3+).
- **Custom URL schemes.** `WkWebViewProducer::new_with_url_schemes(parent, config, schemes)` registers `WKURLSchemeHandler`s on the configuration. Each scheme handler is a closure `Fn(&str) -> UrlSchemeResponse + Send + Sync`.
- **Process-failure recovery.** `NavigationEvent::ContentProcessTerminated` fires when the WebKit content process crashes; the WKWebView is reusable via `producer.reload()` or another `load_url`.
- **Auth.** `NavigationEvent::AuthChallenged { url, host, auth_method }` fires when the engine receives an auth challenge. With no handler the producer responds with `PerformDefaultHandling` (system keychain / interactive prompts); register a `Fn(AuthChallenge) -> AuthDisposition` via `set_auth_handler` to drive the disposition yourself (HTTP basic via `AuthDisposition::UseCredential { username, password }`, server-trust override, etc.). The same handler also covers `WKDownloadDelegate::download:didReceiveAuthenticationChallenge:` for both promotion-driven and `start_download`-initiated transfers.
- **Permissions.** `set_permission_handler` registers a `Fn(PermissionRequest) -> PermissionDecision` for camera / microphone / device-orientation requests; default with no handler is `Prompt` (system UI).
- **Cookies.** `request_all_cookies` + `poll_cookies` (async fetch), `set_cookie(&Cookie)` / `delete_cookie(name, domain, path)` (fire-and-forget). Wraps the producer's `WKHTTPCookieStore`.
- **Incognito.** `WkWebViewProducerConfig::non_persistent` (or `.non_persistent()` builder) wires `WKWebsiteDataStore::nonPersistentDataStore` — cookies / local storage / IndexedDB live only for the producer's lifetime.
- **Tab restoration.** macOS `serialize_interaction_state() -> Option<Vec<u8>>` + `restore_interaction_state(&[u8])` round-trip WebKit's `interactionState` blob (back-forward list, scroll position, form data). Windows exposes same-named methods for cross-platform call sites, but WebView2 has no opaque blob equivalent: serialize returns `None`, restore returns `Unsupported`.
- **Downloads.** `NavigationEvent::DownloadStarted` / `DownloadProgress` / `DownloadFinished` / `DownloadCancelled` carry a `DownloadId` so concurrent downloads correlate cleanly. Progress is throttled (100ms / 1MiB per download); a final emit on completion always lands. `set_download_handler` lets the host pick destinations or cancel via `DownloadDecision`; `cancel_download(id)` cancels in-flight transfers. macOS surfaces WebKit `resume_data` on resumable cancellations and `resume_download(&[u8], PathBuf)` restarts from `resumeDownloadFromResumeData:`. Windows WebView2 exposes live `pause_download(id)` / `resume_download(id)` / `can_resume_download(id)` while the operation exists, but cancelled downloads report `resume_data: None` because WebView2 exposes no portable offline resume-data blob. Defaults: `<config.download_dir>/<suggested_filename>` with `-N` collision suffixing.
- **Find / PDF.** `find_in_page(query, FindOptions)` + `poll_find_match() -> Option<bool>` and `request_pdf()` + `poll_pdf() -> Option<Result<Vec<u8>, String>>` are async, mirroring the snapshot pattern.
- **DPI awareness.** An `NSWindowDidChangeBackingPropertiesNotification` observer re-applies `config.size` on the next `try_acquire_frame` / `resize` so points/pixels stay coherent across monitor moves. No host-side wiring needed.
- **Cursors.** `set_cursor_handler` registers a `Fn(CursorShape) + Send + Sync` callback invoked synchronously on every system-cursor change observed after a forwarded input event. Coexists with the pull-model `poll_cursor_shape` queue — both fire on the same change so hosts can mix push and pull.
- **Pointer input.** `WebSurfaceProducer::send_pointer_input` synthesizes touch / pen events through the same path as `send_mouse_input`; WebKit's pointer-events JS API observes them as `pointerType: "mouse"` because macOS has no public direct-touch synthesis API.

Key cross-API GPU-sync notes:

- The `MetalTextureRef` import path is the analog of the Windows D3D12 shared-handle path. Scry creates the producer texture and delegates the raw `MTLTexture *` → `wgpu::Texture` boundary to Graft.
- IOSurface coherence covers the ScreenCaptureKit source texture only. The producer blits each sample into its own destination texture, encodes an `MTLSharedEvent` signal after the blit, and waits for that command buffer before handing the frame out. Frames report `SyncMechanism::ExplicitMetalEvent` with a `signal_value`, and `WkWebViewProducer::metal_shared_event` exposes the event. The default importer's `MetalSharedEventSynchronizer` (parallel to `Dx12FenceSynchronizer`) accepts those frames but encodes no consumer-side wait, so the producer-side wait is what orders the default path. A consumer-side `encodeWaitForEvent:value:` would remove that CPU wait and is not built.

Critical caveat for event-loop hosts: blocking entry points (`navigate_to_url`, `navigate_to_string`, `start_capture`, `capture_cpu_snapshot`) pump the main `NSRunLoop` and **must not be called from inside a host event-loop callback** (winit's `resumed` / `window_event` etc.) — the pump re-enters the host's dispatch and panics. Each blocking method's docstring carries a `⚠️` warning and a pointer to the non-blocking equivalent (`load_url` / `load_html`, `start_capture_async` + `capture_status`, `request_snapshot` + `poll_snapshot`).

## Cross-API GPU sync (Windows)

The composition producer allocates a new `D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED` destination for every emitted frame. Its host must create a `Dx12FenceSynchronizer`, configure the producer with `with_dx12_fence_synchronizer`, and import using that same synchronizer.

1. The producer copies the WGC capture output and signals the host-created `D3D12_FENCE_FLAG_SHARED` fence with a monotonic value.
2. Before importing, the host synchronizer queues `ID3D12CommandQueue::Wait(fence, value)`.
3. The producer never writes that destination again, so an in-flight host render cannot race the next capture copy.

The keyed-mutex path remains only for one-shot diagnostics that complete their D3D11 copy before returning their fresh resource. It is not a live composition-texture fallback.
