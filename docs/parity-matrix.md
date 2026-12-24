# Capability parity matrix

Cross-backend capability comparison for `scrying`'s `WebSurfaceProducer`
impls. Each column is a backend; each row is a capability the producer
trait (or producer-inherent API) can surface to the host.

Legend:

- ✔ — producer exposes the operation and reports it supported; runtime
  exercise is noted separately where a headed/platform gate exists.
- ⚠ — implemented but with a documented caveat (see footnotes).
- ✘ — the requested user-visible operation is unavailable or fails on this
  backend, including an operation that returns success but has no effect.
- `✘` — no supported host-facing operation; the producer reports it
  unsupported through `WebSurfaceFeatureCapabilities`.

Authoritative sources for this matrix:
[`scrying/src/webview2_composition_producer.rs`](../scrying/src/webview2_composition_producer.rs),
[`scrying/src/wkwebview_producer/mod.rs`](../scrying/src/wkwebview_producer/mod.rs),
[`scrying/src/webkitgtk_producer/mod.rs`](../scrying/src/webkitgtk_producer/mod.rs),
[`scrying/src/webkit6_producer/mod.rs`](../scrying/src/webkit6_producer/mod.rs),
[`scrying/src/wpe_producer/mod.rs`](../scrying/src/wpe_producer/mod.rs),
[`docs/wpe-deployment.md`](wpe-deployment.md), and the
[Phase 4 strategy doc](../design_docs/2026-05-15_phase4_strategy.md).
`WebSurfaceFeatureCapabilities` is the producer's host-facing support answer
for touch, IME, find, PDF, profile isolation, and process recovery. Backend
unit tests assert these answers; they do not claim an end-to-end runtime test
of every operation. The demo suites cover the individual runtime operations
listed in their mode descriptions.

| Capability | WebView2 (Windows) | WKWebView (macOS) | WebKitGTK 4.1 (`webkitgtk-fallback`) | WebKitGTK 6.0 (`webkit6`) | WPE (`wpe`) |
| --- | --- | --- | --- | --- | --- |
| Frame transport | Shared D3D11 texture via WGC (`ImportedTexture`) [^win-frame] | CPU snapshot + ScreenCaptureKit → `IOSurface`/`MTLTexture` (`ImportedTexture`) [^mac-frame] | CPU snapshot (`CpuRgba`) via `webkit_web_view_get_snapshot` | CPU snapshot (`CpuRgba`) via `GtkWidgetPaintable` → `GskRenderer::render_texture` → `GdkTextureDownloader`, with legacy `webkit_web_view_get_snapshot` fallback; GPU import ⚠ [^wk6-dmabuf] | DMABUF fds + optional `VkSemaphore` opaque fd (`DmaBufImage`) [^wpe-dcc] |
| Navigation (load HTML, load URL, wait_for_load) | ✔ | ✔ | ✔ | ✔ | ✔ |
| Resize at runtime | ✔ | ✔ | ✘ [^gtk-resize] | ✘ [^gtk-resize] | ✘ [^wpe-resize] |
| Keyboard input dispatch | ✔ [^win-native-input] | ✔ | ✔ [^gtk-input] | ⚠ [^wk6-input-js-only] | ⚠ [^wpe-key-input] |
| Mouse input dispatch | ✔ [^win-native-input] | ✔ | ✔ [^gtk-input] | ⚠ [^wk6-input-js-only] | ✔ |
| Pointer input dispatch (pen/stylus) | ✔ | ✔ | ✔ | ⚠ [^wk6-input-js-only] | ✔ |
| Touch input dispatch | ✘ [^win-touch] | ⚠ [^mac-touch] | ⚠ [^gtk-touch] | ⚠ [^wk6-touch] | ✘ [^wpe-touch] |
| Scroll input dispatch | ✔ | ✔ | ✔ | ⚠ [^wk6-input-js-only] | ✔ |
| Cookie get/set/delete | ✔ | ✔ | ✔ | ✔ | ✔ |
| Custom URL scheme handlers | ✔ | ✔ | ✔ | ✔ | ✔ [^wpe-scheme-coverage] |
| Cursor-shape reporting | ✔ | ✔ | ✔ | ✘ [^wk6-cursor-coverage] | ✔ [^wpe-cursor-coverage] |
| IME observability (focus/change/blur) | ⚠ [^win-ime] | ✔ | ⚠ | ⚠ [^wk6-ime-coverage] | ✔ [^wpe-ime-coverage] |
| Script-message bridge (host ↔ page postMessage) | ✔ | ✔ | ✔ | ✔ | ✔ |
| Download lifecycle observability | ✔ | ✔ | ✔ | ✔ | ✔ [^wpe-download] |
| Drag/drop | ✔ [^win-drag] | ✘ [^mac-drag] | ✔ [^gtk-drag] | ⚠ [^wk6-drag] | ✘ [^wpe-drag] |
| Find-in-page | ✔ | ✔ | ✘ [^gtk-find-pdf] | ✘ [^wk6-find] | ✘ |
| PDF rendering | ✔ | ✔ | ✘ [^gtk-find-pdf] | ✘ [^wk6-pdf] | ✘ |
| Request filter (host decides per request) | ⚠ [^win-requests] | ✘ [^mac-requests] | ✘ | ✘ | ✘ |
| Persistent profile isolation | ✔ | ✔ | ✔ [^gtk-profile] | ✔ [^wk6-profile] | ✘ [^wpe-profile] |
| Process-isolation/recovery | ✔ | ✔ | ✔ [^gtk-process] | ✘ [^wk6-process] | ✘ [^wpe-process] |

[^win-frame]: WebView2 composition-controller → WinComp visual →
`Windows.Graphics.Capture::CreateFromVisual` → `Bgra8Unorm` D3D11
texture, bridged into the host as a shared NT handle for Graft import.

[^mac-frame]: WKWebView ships *two* frame transports: a CPU
`takeSnapshot:` path (one-shot, >50ms latency, `CpuSnapshot` tier) and
a ScreenCaptureKit → `IOSurfaceRef` → `MTLTexture` path for live
composited frames (`ImportedTexture` tier). The SCK path needs the
Screen Recording privacy permission. Headed hardware runs wrap the demo in
the stable `org.merely.scry.hardware-demo` app bundle and require a persistent
designated requirement so that permission survives rebuilds. The hardware
script uses a runner-safe ad-hoc signature by default; a provisioned Developer
ID/Apple Development identity can be selected with
`SCRY_MAC_CODESIGN_IDENTITY`. See
[`wkwebview_producer/mod.rs`](../scrying/src/wkwebview_producer/mod.rs).

[^wpe-dcc]: The wgpu 30 path is pixel-verified on AMD Renoir/RADV with
WPEWebKit 2.52.5 and an explicit DCC modifier. The hard integration test
sampled 4,096 center pixels through a host-owned render target; every pixel
was within ±8 of BGRA `[255, 144, 30, 255]`. Graft owns the foreign-queue
acquire and registers the established `RESOURCE` state at the wgpu HAL
boundary. See the full command and receipt in
[`docs/wpe-deployment.md#wgpu-vulkan-pixel-correctness-receipt`](wpe-deployment.md#wgpu-vulkan-pixel-correctness-receipt).

[^win-requests]: `set_request_filter` is asked about pages, frames, scripts,
styles, images, fetches, beacons and the fetches of dedicated and service
workers, and again at every redirect. Two gaps: WebView2 never asks about web
sockets, and with
`COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SHARED_WORKER` in the filter a
shared worker on the second and later pages starts but its own requests never
leave, so that source is left out. Run on O-PC on 2026-12-24 with
`cargo test -p scrying --test webview2_request_filter -- --ignored`. Not run:
fonts, media, and the older `AddWebResourceRequestedFilter` that a runtime
without `ICoreWebView2_22` takes.

[^mac-requests]: WKWebView takes compiled rule lists
(`compile_and_apply_content_rule_list`) and never asks about a single request.

[^gtk-resize]: On T-PC, each GTK backend accepted `resize(320×240)` with
`Ok(())`, then returned a fresh CpuRgba frame at the original 480×320 after a
new data-URI page had painted. The positive navigation/title controls passed.
This is a tested no for effective dimension-changing resize.

[^wpe-resize]: The WPE producer returned typed `Unsupported` for runtime
resize; after requesting 320×240, a fresh-page DMABUF remained 1024×768. This
is a tested no for Scry's public WPE producer. Upstream WPEWebKit 2.52.5 and
2.54.0 do implement `WPEToplevelHeadless::resize`; Scry currently holds a fixed
render-target size instead of invoking that vfunc.

[^wpe-download]: On T-PC, `download_url` against a loopback HTTP server emitted
DownloadStarted, DownloadProgress (28 bytes), and DownloadFinished with no
error; the written file matched the expected payload. Auth challenges and
cancel/resume behavior were not part of this check.

[^gtk-process]: The GTK 4.1 recovery gate killed only the probe-owned
`WebKitWebProcess`, observed `ContentProcessTerminated`, and then completed a
fresh `navigate_to_string` call. Reload returned Ok but did not emit the
expected completion event on its own. See
`Code/testing/wgpu-scry/linux-parity/gtk41-recovery-native.log`.

[^wpe-touch]: `send_pointer_input` returns `Unsupported` for touch, and the
producer's tested capability response reports touch unsupported. Dispatching a
touch event through `wpe_view_event` would block indefinitely on headless WPE,
because its gesture-controller/screen state is absent. Mouse and pen are
unaffected. See
[`docs/wpe-deployment.md#touch-input-is-refused`](wpe-deployment.md#touch-input-is-refused).

[^wpe-key-input]: The native T-PC `wpe_input` gate now observes a page-side
`keydown` with `isTrusted=true`; the current zero-keyval mapping arrives as
`event.key === "Unidentified"`, so this verifies native event delivery but
not useful character/key metadata.

[^wpe-scheme-coverage]: The native T-PC `wpe_input` gate now constructs WPE
with a registered `wpe` scheme, navigates to `wpe://hello`, and observes the
handler-served page's `chrome.webview.postMessage` receipt. The complete gate
also passes native input, script-message, cookie, and frame-liveness checks.
See [4c.5.c in the Phase 4 strategy doc](../design_docs/2026-05-15_phase4_strategy.md#L494-L517).

[^wpe-cursor-coverage]: On the native WPE input probe, a page-side pointer
move reached the target and `poll_cursor_shape()` returned `Pointer`.

[^wpe-ime-coverage]: The WPE input probe observed trusted native keydown/up
and `TextInputFocused` metadata, but no composition or input event. This
qualifies key delivery and focus observability, not IME preedit.

[^wpe-drag]: Marked structurally unsupported in the producer, matching
the macOS WKWebView precedent. The producer trait keeps
`send_drag_input` available for a future host that injects HTML5
drag/drop DOM events through the JS message bridge. See the producer
guardrail comment in
[`scrying/src/wpe_producer/producer.rs`](../scrying/src/wpe_producer/producer.rs)
and [4c.4.2 in the strategy doc](../design_docs/2026-05-15_phase4_strategy.md).

[^wpe-process]: There is no `web-process-terminated` recovery handler; the
capability response reports recovery unsupported. A native probe constructed
two producers, navigated to distinct data pages, observed separate navigation
events, and received one DMABUF from each. It did not compare pixels or test
repeated lifecycle behavior; see
[`docs/wpe-deployment.md#multi-producer-lifecycle-qualification`](wpe-deployment.md#multi-producer-lifecycle-qualification).

[^wpe-profile]: WPE constructs an ephemeral `WebKitNetworkSession` and does
not configure cookie persistence. `WpeProducerConfig::data_dir` currently
scopes downloads, not browser profile storage; its capability response marks
persistent profile isolation unsupported.

[^wk6-dmabuf]: Phase A.8 wired the paintable-render capture path
(`GtkWidgetPaintable` → `GskRenderer::render_texture` → `GdkTexture`)
and probes the resulting texture against `gdk4::DmabufTexture`.
Detection works (`GDK_IS_DMABUF_TEXTURE`-equivalent type probe), but
extraction is blocked by an upstream GTK 4 API gap: through current
stable GTK 4.22, there is no public C accessor for
`GdkDmabufTexture`'s plane fds / fourcc / modifier / offset / stride
(the inverse accessors live exclusively on `GdkDmabufTextureBuilder`,
which is the *producer* side). `libgtk-4.so`'s symbol table on Fedora
44 confirms this — only `gdk_dmabuf_texture_get_type` is exported.
The producer therefore downloads pixels via `GdkTextureDownloader`
into the `CpuRgba` tier; a future `WebSurfaceFrame::Native(...)` arm
needs either a GTK upstream PR adding accessors, or a private
`GstWebKit` / web-process tap before GTK wraps the buffer. See
[`scrying/src/webkit6_producer/capture.rs`](../scrying/src/webkit6_producer/capture.rs)
module doc and the [Phase A.8 strategy
row](../design_docs/2026-05-15_phase4_strategy.md).

[^wk6-input-js-only]: WebKitGTK 6.0 ships JS-event-synthesis input
forwarding only — the GTK 3 producer's native `GdkEvent`-dispatch
primary (which closes the `isTrusted` gap via `gtk_main_do_event`) has
no analog because GTK 4 removed `gtk_main_do_event` (and
`gdk_event_new` / `gdk_event_put` with it). Synthesized DOM events
arrive with `event.isTrusted === false`; page code that
discriminates on `isTrusted` (some click-fraud defences,
`requestFullscreen()`, autoplay-gating user gestures) will reject
these events. Same caveat the macOS WKWebView producer documents. A
future native upgrade would route through `gtk4::GestureClick`
controller synthesis or direct `GdkSurface` event-queue manipulation,
both materially harder than the GTK 3 `gtk_main_do_event` call. See
[`scrying/src/webkit6_producer/input.rs`](../scrying/src/webkit6_producer/input.rs)
module doc. Fedora 44's `demo-linux6 --input-test` passed the DOM-effect probe:
mousedown, mouseup, and keydown arrive with `isTrusted === false` as stated.

Touch, find/PDF, profile, and process rows are driven by the corresponding
`WebSurfaceFeatureCapabilities` fields. The native feature-probe unit tests
assert the reported result for each backend: `unknown_host_on_windows_does_not_promise_imported_texture`,
`wkwebview_matrix_reports_async_script_and_remaining_limits`,
`capability_matrix_names_gtk_degradations`,
`capability_matrix_names_gtk6_degradations`, and `live_wpe_claims_dmabuf_import`.
These tests establish producer support status, not end-to-end browser behavior.

[^wk6-touch]: WebKitGTK 6.0 reports touch as partial because its input path
creates untrusted JavaScript PointerEvents rather than native touch events.
This is distinct from mouse/pen support and is covered by the capability probe.

[^wk6-cursor-coverage]: In the headed candidate probe, mousemove reached the
page target as a positive control, but `poll_cursor_shape()` remained None.
This is a tested no for Scry's current GTK 6 cursor-reporting path.

[^wk6-ime-coverage]: The headed candidate probe observed trusted page autofocus
and `TextInputFocused` metadata. Producer keyboard events were untrusted, and
no composition or input event followed. This is partial focus observability,
not native keyboard or IME preedit support.

[^wk6-drag]: The headed candidate probe confirmed `send_drag_input` returns
Ok but emits untrusted synthetic dragenter/drop events with no files
(`dataTransfer.files.length == 0`).
GTK 3 has the same JS-synthesis path PLUS the
`gtk_main_do_event`-based native primary, which webkit6 lacks. No
`--drag-test` flag in demo-linux6 because the synthesis path's
fidelity is materially lower than GTK 3's native path; a future
`gtk4::GestureDrag`-based upgrade would close the gap.

[^wk6-find]: WebKitGTK 6.0 has no producer-facing find operation; the
underlying `WebViewExt::find_controller` is not surfaced. The producer reports
`find_in_page: Unsupported`.

[^wk6-pdf]: WebKitGTK 6.0 has no producer-facing PDF rendering operation and
reports `pdf_rendering: Unsupported`.

[^gtk-profile]: The producer configures WebKit's cookie manager to persist
SQLite cookies under each producer's data directory. `demo-linux
--profile-test` creates two producers, checks bidirectional cookie isolation,
drops and recreates both, and verifies persistence; passed on T-PC Fedora 44.

[^wk6-profile]: The producer configures its `NetworkSession` cookie manager to
persist SQLite cookies under each producer's host-supplied `data_dir`.
`demo-linux6 --profile-test` checks bidirectional isolation and producer-
recreation persistence; passed on T-PC Fedora 44.

[^wk6-process]: WebKitGTK 6.0 does not register a `web-process-terminated`
recovery handler and reports process recovery unsupported.

[^mac-touch]: WKWebView's pointer API accepts the Touch kind but maps it to
mouse events. Its capability response marks this partial; it does not claim
touch-specific DOM semantics.

[^gtk-touch]: GTK dispatch may produce native pointer events but falls back to
untrusted JavaScript PointerEvents when native dispatch is unavailable. Its
capability response marks this partial.

[^gtk-input]: Fedora 44's headed `demo-linux --input-test` checked the page's
DOM effects for mouse down/up and keyboard down; all arrived as trusted events
through the native GdkEvent path.

[^gtk-find-pdf]: WebKitGTK 4.1 does not expose host-facing find-in-page or PDF
rendering operations; both capability responses report unsupported.

[^win-ime]: WebView2 reports editable focus/change/blur with caret geometry.
`demo-win --ime-bridge-test` exercises the host-owned winit/CDP bridge,
password suppression, multiline geometry, offset/DPI mapping, and cancellation.
This is not full TSF text-store parity or acceptance for multi-pane/offscreen
input. Downstream adapters must preserve the editable-state payload to use that
bridge; Mere currently reduces these events to diagnostic text. See
[the Windows target](../design_docs/2026-05-11_windows_webview2_target.md).

[^win-touch]: On the headed Windows demo, `SendPointerInput` accepted the
touch activate/enter/down/up calls, but the page received no DOM `pointerdown`;
a `pointerup` arrived with pointer ID 2 rather than requested ID 42.
`--touch-test` preserves this as an executable negative probe; the public
capability reports Partial because the native API accepts input but does not
deliver a usable touch sequence in this runtime. This says nothing about
physical touchscreen delivery outside the injected composition path.

[^win-native-input]: The headed `demo-win --scripted` probe checks the actual
DOM effects of `SendMouseInput` (trusted move and wheel events) and the
producer keyboard path (text `abc` reaches the focused input). The keyboard
path uses WebView2 CDP `Input`; this is not a claim about native OS IME, which
remains host-driven.

[^win-drag]: WebView2 exposes the native `DragEnter` / `DragOver` /
`DragLeave` API on the composition controller; see
[`webview2_composition_producer/input.rs`](../scrying/src/webview2_composition_producer/input.rs).
This is the OS drag-drop path, not the synthetic HTML5 DOM-event
injection path that WebKitGTK uses.

[^mac-drag]: WKWebView in scrying's capture-mode is structurally
unable to forward host drag/drop without SPI (`NSDraggingInfo`
synthesis). Overlay-mode hosts get drag/drop for free via AppKit's
responder chain without producer involvement. See
[`wkwebview_producer/trait_impl.rs`](../scrying/src/wkwebview_producer/trait_impl.rs)
around `send_drag_input`.

[^gtk-drag]: WebKitGTK 4.1 implements `send_drag_input` by injecting
HTML5 drag/drop DOM events through the JS message bridge — covered by
the `--drag-test` flag in the demo-linux suite.
