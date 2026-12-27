# Browser-class parity checklist

Companion to [`2026-05-07_platform_ceilings.md`](2026-05-07_platform_ceilings.md).
That doc covers per-platform capability ceilings, GPU sync upgrade
paths, and the macOS producer's slice-by-slice landing notes with
implementation specifics. **This** doc is the flat, scannable
checklist of everything an embeddable system-WebView library needs
to be a "real" browser-class building block — something a tabbed
browser shell (e.g. [`merely-made/mere`](https://github.com/merely-made/mere))
can be built on top of without going around it for any meaningful
capability.

The split exists because the platform doc was getting hard to
skim at a glance — every line of "what's left to ship" was
embedded in a paragraph of macOS impl notes. A reader who just
wants "are we done yet?" should be able to read this file in
under a minute.

Windows-specific target depth lives in
[`2026-05-11_windows_webview2_target.md`](2026-05-11_windows_webview2_target.md):
it audits the current WebView2 producer, states how good the integration can
be, and tracks the Windows implementation lane.

Status values, applied per row:

- ✅ shipped on macOS (0.4.x)
- ⏳ outstanding — public-API path exists, just hasn't been wired
- 🚫 blocked by platform SPI — would need `_WK*` private API or
  similar; punted unless a downstream consumer makes the case
- 📐 design-only — the capability's surface is a documentation
  question rather than a code question (e.g. "how does a host
  attach DevTools")
- n/a — capability doesn't apply at this layer (browser-shell
  consumers handle it themselves)

Cross-platform: each status is scoped to its named backend. "?" means the
operation has not received a matching native runtime check; capability
declarations alone do not close a row when the operation has a page-visible,
storage, or capture effect. Linux backend receipts are grouped in the detailed
[backend parity matrix](../docs/parity-matrix.md).

---

## Evidence scope (2026-12-05)

Revised 2026-12-08 against scrying 0.8.1 and the cue contract: added the
0.8.0 release to the evidence scope, corrected the Linux cell of the GPU sync
row, and repointed the Windows plan link to the archive. Scry 0.8.0
(published 2026-12-06, tag `scrying-v0.8.0`) carries the API the 2026-12-05
probes ran against as a source candidate. This repository records no
registry-only consumer receipt for 0.8.0.

The rows describe concrete producer capabilities. A downstream host or adapter
must expose the corresponding operation before reporting it available to users.
The retained registry-only release receipt covers Scry 0.7.1 on WebView2/DX12,
WKWebView/Metal (M4 and Intel), and WPE/Vulkan (RADV); see
`wgpu-graft/design_docs/archive_docs/2026-11-01/2026-09-03_wgpu_triplet_release_plan.md`.
Scry 0.7.2 (published 2026-10-07) adds registry consumer receipts for RTX 4060
WebView2/DX12 (Core 23/23, Capture 3/3, first-frame pixel control), the M4
trio and the RADV trio (both WPE gates); Intel capture fails 9/10 and 1/2 and
is under diagnosis (`Code/testing/wgpu-scry/receipts/scry_release_readiness_20261007/release072-publication-README.md`).
The 2026-12-05 source-candidate native Linux probe used GTK 4.1, GTK 6, and WPE
on T-PC; this is not a registry-release qualification. Tested results below
are specific to the named backend and operation. Remaining `?` cells stay open
until a matching runtime result arrives. The backend split lives in the
[parity matrix](../docs/parity-matrix.md).

## Navigation & lifecycle

| Capability | macOS | Windows | Linux | Notes |
| --- | --- | --- | --- | --- |
| History controls (reload / stop / back / forward) | ✅ | ✅ | ⚠ | GTK 4.1 back/forward/reload/stop passed with completion events awaited; GTK 6 and WPE return typed Unsupported for each call |
| New-window / popup intercept | ✅ | ✅ | ⚠ | GTK 4.1 `demo-linux --popup-test` observed `NewWindowRequested`; its capability response was corrected to Supported. GTK 6 and WPE report Unsupported |
| Process-failure recovery | ✅ | ✅ | ⚠ | GTK 4.1 child WebKitWebProcess was deliberately killed; Scry emitted `ContentProcessTerminated`, and a fresh `navigate_to_string` completed. GTK 6 and WPE capability responses report Unsupported |
| Tab-state serialize / restore | ✅ | 🚫 | 🚫 | No Linux producer exposes these operations. macOS round-trips WebKit's opaque `interactionState` bytes. Windows has same-named methods for cross-platform call sites, but WebView2 exposes no equivalent opaque blob: `serialize_interaction_state()` returns `None`, `restore_interaction_state(...)` returns `Unsupported`, and hosts should restore URL/history/form state explicitly |
| Page Visibility / occlusion sync | ✅ | ✅ | ⏳ | `set_visible(bool)` cascades through `NSView::setHidden:` on macOS and `ICoreWebView2Controller::SetIsVisible` on Windows. Windows page-observed state is covered by `demo-win --visibility-test`. Distinct from the SPI-only `_setSuspended:` / hard pause paths |
| Throttling control (hard pause) | ✅ | 🚫 | ⏳ | `WebSurfaceSettings::inactive_scheduling_policy` (`Suspend` / `Throttle` / `None`) → `WKPreferences.inactiveSchedulingPolicy` on macOS 14+ / iOS 17+. Windows WebView2 exposes `SetIsVisible` for Page Visibility but no public inactive-scheduling / hard-pause equivalent; `apply_settings` returns `Unsupported` for this field and `demo-win --browser-test` covers that ceiling. SPI alternative (`_suspendPage:` for older macOS) and the wider SPI evaluation live in [`2026-05-09_spi_evaluation.md`](2026-05-09_spi_evaluation.md) |

## Input forwarding

| Capability | macOS | Windows | Linux | Notes |
| --- | --- | --- | --- | --- |
| Mouse + scroll wheel (with modifiers) | ✅ | ✅ | ⚠ | GTK 4.1 native mouse passed `demo-linux --input-test`; WPE mouse and wheel receipts pass; GTK 6 input is JS-synthesized (`isTrusted=false`) |
| Pointer / touch / pen synthesis | ✅ | ✅ | ⚠ | WPE pointer and pen paths work, and touch is refused; GTK 4.1 exposes partial native/mouse-shaped pointer paths; GTK 6 uses untrusted JS synthesis. See [backend parity matrix](../docs/parity-matrix.md) |
| Keyboard + IME (composition) | ✅ | 🟡 | ⚠ | GTK 4.1 `--input-test` delivered trusted keys and `--ime-test` verified focus/caret observability. GTK 6 page autofocus was trusted, but producer keys were untrusted and no composition/input followed. WPE keys were trusted, with `key="Unidentified"`; its probe also saw no composition/input. Linux preedit remains partial |
| Cursor-change events (host mirrors WebKit cursor) | ✅ | ✅ | ⚠ | GTK 4.1 observed Pointer; GTK 6 mousemove reached the page but `poll_cursor_shape()` stayed None; WPE native pointer movement returned Pointer |
| Drag-and-drop *in* (file / URL → page) | ✅ | ✅ | ⚠ | macOS and Windows emit `NavigationEvent::DropDetected` via a document drop bridge; Windows also has OLE `IDataObject` helpers. GTK 6 returned Ok for synthetic drag input but emitted untrusted dragenter/drop with zero files; WPE returned typed Unsupported |
| Drag-and-drop *out* (page content → host) | 🚫 | ✅ 2026-12-05 native OLE page drag reached an external `IDropTarget`; the host owns the OLE target and Scry emits no `DragStarting`/`IDataObject` event | ⏳ | macOS path is `_WK*` SPI; WebView2 defaults provide page-originated OLE drag-out, but the portable Scry event surface does not expose its payload |
| Context-menu interception | ✅ | ✅ | 🚫 | GTK 4.1's default-menu setting is ignored; GTK 6 and WPE report Unsupported. Right-click down/up returned Ok but no `ContextMenuRequested` followed on all three, with navigation/title events as positive controls |

## Capture & rendering

| Capability | macOS | Windows | Linux | Notes |
| --- | --- | --- | --- | --- |
| Overlay vs imported-texture mode | ✅ | ✅ | ✅ | GTK 4.1/6 produce CPU frames; WPE produces DMABUF GPU frames. WPE Vulkan import passed native pixel sampling; GTK transfer modes passed `--transfer-test` |
| Source-rect crop to webview region | ✅ | ✅ | 🚫 | Linux producer frame APIs return the complete view buffer and expose no crop request. macOS uses a per-frame Metal blit; Apple ignores `sourceRect` for single-window filters |
| Chrome (title-bar) offset honored | ✅ | n/a | n/a | Window-frame top-left coords; macOS-specific because SCK captures full window |
| Resize correctness (dim-match guard) | ✅ | ✅ | 🚫 | GTK 4.1/6 accept 320×240 but fresh post-navigation frames remain 480×320; WPE returns typed Unsupported and fresh DMABUF remains 1024×768. macOS rejects stale pre-resize SCK samples; Windows drops mismatched WGC frames |
| DPI awareness across monitor moves | ✅ | ✅ | n/a | GTK producers are offscreen and WPE is headless; these producer shapes have no monitor-move scale observer. macOS backing-scale changes re-apply `config.size`; Windows covers scale changes with `--scale-test` |
| Capture cadence probe (`CaptureMetrics`) | ✅ | ✅ | ⏳ | macOS exposes `samples_received` / `samples_consumed`; Windows also reports `stale_frames_dropped` for resize/restart diagnostics |
| Final static paint after coalesced WGC arrivals | n/a | ⏳ | n/a | The bounded queue drain that repairs the one-dequeue/two-arrival mismatch shipped in `scrying` 0.7.2 (published 2026-10-07); five focused tests pass and the 0.7.2 registry consumer passes Core 23/23, Capture 3/3 and a first-frame pixel control, but no receipt yet observes the final static DOM state in imported pixels after coalesced arrivals, so native acceptance remains open in the [Windows plan](archive_docs/2026-12-08/2026-05-12_windows_decomposition_plan.md#capture-queue-maintenance-2026-10-05). Registry 0.7.1 retains the old path; DOM titles/import counts alone do not prove freshness |
| Cross-API GPU sync (explicit fences) | ✅ | ✅ | ⚠ | WPE frames carry `SyncMechanism::None` (WPEPlatform exposes no per-buffer fence; the external-semaphore import path is reserved), and the GTK producers deliver CPU frames with nothing to fence. macOS producer encodes `MTLCommandBuffer::encodeSignalEvent_value` and producer-side waits before handoff; Windows supports `D3D12_FENCE_FLAG_SHARED` when the host supplies a shared fence handle, with the older barrier path as fallback. Architectural follow-up on macOS: consumer-side `encodeWaitForEvent:value:` via the wgpu-hal Metal escape removes the CPU stall entirely (~1ms per acquire saved) |
| Color management — Display P3 SDR | ✅ | 🚫 | ⏳ | macOS exposes `ColorPipeline::DisplayP3`; Windows WebView2/WGC currently reports fixed `ColorPipeline::Srgb` + `Bgra8Unorm` because the public composition capture path exposes no P3 color-space control |
| Color management — HDR / 16-float | ✅ | 🚫 | ⏳ | macOS exposes `ColorPipeline::Hdr16f`; Windows WebView2/WGC currently has no public HDR / 16-float capture target for this path |
| Pre-composition extraction | 🚫 | 🚫 | ⏳ | macOS would need direct `CALayer.contents` access pre-WindowServer-composite; Windows would need Microsoft to expose pre-DComp WebView2 textures; WPE is the strategic path that can expose pre-composition buffers natively |
| Sub-iframe / sub-frame capture | 🚫 | 🚫 | ⏳ | `WKWebView` is a single composition root; per-frame access is `_WK*`. Long-term WPE-first story (WPE exposes per-view buffers natively) |

## Settings / environment

| Capability | macOS | Windows | Linux | Notes |
| --- | --- | --- | --- | --- |
| Settings application (zoom / UA / JS / inspectable) | ✅ | ✅ | ⚠ | GTK 4.1 returns Ok and applies zoom/UA/JS/devtools, while ignoring context-menu, accelerator, and inactive scheduling fields; GTK 6 and WPE return typed Unsupported |
| Custom URL schemes | ✅ | ✅ | ✅ | GTK 4.1 `--scheme-test` and GTK 6 `--scheme-test` each served a live page through the registered scheme; WPE has a native scheme handler |
| Per-profile data store | ✅ | ✅ | ⚠ | GTK 4.1/6 `--profile-test` verified cookie isolation across separate data directories and producer recreation. WPE is ephemeral and provides no persistent-profile isolation |
| Incognito / non-persistent profile | ✅ | ✅ | 🚫 | No Linux producer offers a selectable non-persistent mode. WPE is always ephemeral; GTK profiles use configured persistent data directories |
| Multi-instance verification (cross-talk isolation) | ✅ | 🟡 | ⚠ | GTK 4.1/6 separate producers navigated independently without changing the other's committed URI. WPE constructed two producers, navigated each to a distinct data page, observed separate navigation events, and received a DMABUF from each. Pixels were not compared; repeated lifecycle and >2 producer behavior remain unverified |
| Cookie store (read / write / delete) | ✅ | ✅ | ✅ | GTK 4.1/6 `--cookie-test` round-tripped and deleted a cookie; WPE's native input smoke independently passes cookie operations |
| Cookie / storage *change events* | ✅ | 🟡 | ⏳ | macOS uses `cookiesDidChangeInCookieStore:` for page writes, `Set-Cookie` headers, and host writes. Windows fires pulses for host `set_cookie` / `delete_cookie`, page-side `document.cookie` writes, and native `Set-Cookie` response headers via `WebResourceResponseReceived`; broader storage-change observation remains open |

## Browser-shape UX

| Capability | macOS | Windows | Linux | Notes |
| --- | --- | --- | --- | --- |
| Find-in-page (with options) | ✅ | ✅ | 🚫 | GTK 4.1, GTK 6, and WPE native capability responses report Unsupported; no Linux implementation is exposed |
| Page-to-PDF rendering | ✅ | ✅ | 🚫 | GTK 4.1, GTK 6, and WPE native capability responses report Unsupported; no Linux implementation is exposed |
| Print / `Cmd+P` (interactive) | ✅ | ✅ | ⏳ | macOS uses `NSPrintOperation`; Windows `print()` invokes WebView2's browser print UI via `ShowPrintUI`. Interactive cancellation is host/user driven and not smoke-tested |
| Auth challenges (events + host-driven disposition) | ✅ | ✅ | 🚫 | No Linux producer exposes an auth-challenge setter or disposition callback; no prompt was triggered |
| Auth during downloads (mid-stream / post-promotion) | ✅ | 🟡 | 🚫 | No Linux producer exposes a host auth-disposition callback for page or download challenges |
| Permission handlers (camera / mic / orientation) | ✅ | ✅ | 🚫 | No Linux producer exposes a permission-handler setter; no modal permission prompts were triggered |
| WebRTC capture lifecycle observability | ✅ | ✅ | ⏳ | JS user-script monkey-patches `navigator.mediaDevices.getUserMedia`, tracks `track.ended`; emits `NavigationEvent::MediaCaptureStateChanged { audio_active_tracks, video_active_tracks }`. Windows bridge/event path is covered by `demo-win --media-test` |
| Title-changed notifications | ✅ | ✅ | ⚠ | GTK 4.1/6 emitted `TitleChanged`; WPE emitted navigation events but no title event for the native fixture |
| Downloads pipeline (id-correlated, host destination, cancel, resume) | ✅ | ✅ | ⚠ | GTK 4.1/6 `--download-test` observed start/finish and verified payloads. WPE `download_url` returned Started → Progress(28 bytes) → Finished(error=None), and the file matched the loopback payload. Linux cancel/resume-data parity was not exercised |
| Context-menu requested event | ✅ | ✅ | 🚫 | Native right-click down/up returned Ok, but no Linux backend emitted `ContextMenuRequested` after ordinary navigation/title events were drained |
| Content blocking (`WKContentRuleList` / AdBlock-shape) | ✅ | 🟡 | ⏳ | macOS has `compile_and_apply_content_rule_list(id, json)` / `clear_all_content_rule_lists`. Windows has no compiled rule lists, but `set_request_filter` puts each request to the host's own matcher. Left out: web sockets, which WebView2 never asks about, and a shared worker's own requests (asking about those stopped the worker on every page after the first) |
| Spellcheck / autocorrect controls | ✅ | 🚫 | 🚫 | No Linux producer-level spellcheck/autocorrect setting is exposed. macOS uses a best-effort `spellcheck_override`; Windows has no producer-level setting |
| Autofill / Keychain integration | ✅ | ✅ | ⏳ | macOS is system-driven through Keychain/AppKit. Windows exposes `set_password_autosave_enabled` and `set_general_autofill_enabled` over WebView2 `ICoreWebView2Settings4`; `demo-win --browser-test` toggles both. Profile isolation follows the selected WebView2 user-data directory / InPrivate controller |
| DevTools / Web Inspector remote attach | 📐 | ✅ | ⚠ | GTK 4.1 advertises DevTools support; GTK 6 reports Unsupported. The Linux remote-attach UI path was not opened in this run |

---

## Notes on coverage

- **macOS** is the most complete column because it's the primary
  platform pushed in 0.4.x. The remaining ⏳ rows are public-API
  paths that just haven't been prioritized yet; the 🚫 rows are
  the genuine ceiling.
- **Windows** is a real WebView2 composition producer, but its
  remaining work is browser-shape API completion rather than frame
  production. `✅` rows were checked against
  [`webview2_composition_producer.rs`](../scrying/src/webview2_composition_producer.rs);
  `⏳` rows are public-WebView2-shaped follow-ups. Runtime assertions should land in
  [`demo-win`](../demo-win/) rather than the cross-platform selector
  smoke; it now has `--scripted`, `--browser-test`, and
  `--cookie-test` / `--profile-test` one-shot modes for the shipped
  WebView2 slices. The Windows profile smoke recreates the producer
  because only one `DesktopWindowTarget` can bind a given HWND at a time;
  multiple producers instead share its `CompositionRoot`. The focused target and lane live in
  [`2026-05-11_windows_webview2_target.md`](2026-05-11_windows_webview2_target.md).
- **Linux** has implemented WPE, WebKitGTK 4.1, and WebKitGTK 6.0
  producers. WPE/Vulkan has retained pixel, pointer, script, cookie, and
  post-input-frame release receipts at its fixed headless size. Headless
  runtime resize is unsupported, touch is refused, and multiple
  producers/process recovery need their own hosting solution. GTK producers
  deliver CPU frames; WebKitGTK 6.0 input is JS-synthesized and untrusted.
  Remaining ⏳ rows need backend-specific acceptance, not an inferred common
  Linux result. See [the parity matrix](../docs/parity-matrix.md) and
  [WPE deployment](../docs/wpe-deployment.md).

## Adding a row

When the team picks up a new ⏳ slice and lands it:

1. Flip the status in the relevant table here.
2. Move the macOS impl detail (the *paragraph* describing the
   API surface, edge cases, and any threading notes) to the
   matching section of
   [`2026-05-07_platform_ceilings.md`](2026-05-07_platform_ceilings.md) —
   either inside the "Browser-class consumer roadmap" Recently
   Shipped list (if it's a browser-shape capability) or under
   the per-platform ceilings section (if it touches the capture
   or rendering pipeline).
3. Cross-link both directions so a reader landing on either
   doc finds the other.

Don't duplicate impl detail across the two files. The platform
doc is the single source of truth for "how it works on this
platform"; this doc is the index.
