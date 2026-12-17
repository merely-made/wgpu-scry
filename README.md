# wgpu-scry

System-webview frame adapter for wgpu hosts. The [`scrying`](scrying/)
library embeds the platform webview (WebView2, WKWebView, WebKitGTK, WPE),
produces frames the host renderer can consume as GPU textures or CPU
snapshots, and forwards navigation, input, and browser-surface APIs back to
the page.

**macOS:** WKWebView is a native child overlay by default, so it is visible and
interactive without starting a capture pipeline. Live ScreenCaptureKit frames
are opt-in and require the app to have the macOS **Screen Recording** privacy
permission. A one-shot CPU snapshot does not require that permission.

**WPE:** the Linux WPE producer is headless and requires WPEWebKit development
libraries plus a working GPU/Wayland bootstrap session. Scry returns typed
`Unsupported` for runtime resize and a fresh page remains 1024×768 after a
320×240 request; upstream WPE has a resize vfunc, but Scry fixes the target at
construction. Touch dispatch blocks, persistent browser profiles are
unavailable (its NetworkSession is ephemeral). A native probe constructed two
producers in one process; a native probe navigated both independently and each
returned its own DMABUF frame, without pixel comparison. Repeated lifecycle
behavior and more than two concurrent producers remain unverified. Read the
[WPE deployment limits](docs/wpe-deployment.md#constraints-before-installing)
before setup.

Extracted from
[`wgpu-graft`](https://github.com/merely-made/wgpu-graft) on 2026-05-05.

## Status (revised 2026-12-08)

`scrying` 0.8.1 is the current published release (tag `scrying-v0.8.1`; see
the [changelog](scrying/CHANGELOG.md)). It adds crates.io metadata to 0.8.0
(2026-12-06, tag `scrying-v0.8.0`), which carries the frame transfer policy
below and marks the growing public types `#[non_exhaustive]`. 0.7.3 is
semver-incompatible with 0.7.2; 0.7 users take 0.7.4 (published, tag
`scrying-v0.7.4`). This repository records no registry-only consumer receipt
for 0.8. The receipts below are
for 0.7.2 and 0.7.1 and keep their recorded scope.

`scrying` 0.7.2 was published 2026-10-07 (tag
`scrying-v0.7.2`; [release notes](https://github.com/merely-made/wgpu-scry/blob/76e40c9c98b10d639c96bc9c3aa1287d1a3e2834/docs/receipts/scry_release_readiness_20261007/release072-current-release-notes.md)).
Its post-publication registry-only consumer receipts pass on WebView2/DX12
(RTX 4060), WKWebView/Metal (M4) and WPE/Vulkan (RADV); Intel macOS capture
fails its fresh published-package battery and remains under diagnosis (see
[the publication record](https://github.com/merely-made/wgpu-scry/blob/76e40c9c98b10d639c96bc9c3aa1287d1a3e2834/docs/receipts/scry_release_readiness_20261007/release072-publication-README.md)).
The earlier 0.7.1 callback-order release (2026-09-04) retains its registry-only
triplet receipt, `wgpu-graft/design_docs/archive_docs/2026-11-01/2026-09-03_wgpu_triplet_release_plan.md`.
Neither establishes identical browser capabilities across all five backends.
Native frame resources have move-only, RAII custody, and the primary WebView2, WKWebView,
and WPE producers expose correlated asynchronous script results through one
ordered event queue. It carries feature-selected wgpu 28/29/30, defaults to
wgpu 30, and requires at least wgpu 30.0.2 on that row.

- Frame transports are proven per platform: Windows WebView2 capture into a
  shared D3D11 texture imported by wgpu D3D12 (the reference
  implementation); macOS WKWebView via ScreenCaptureKit and IOSurface into
  Metal (macOS 14+); Linux WebKitGTK 4.1 and 6.0 via CPU snapshot; Linux WPE
  via DMABUF into Vulkan.
- Beyond frames, the `WebSurfaceProducer` trait covers navigation, history,
  input, ordered events, correlated script results, and cookies. Concrete
  producers additionally expose backend-specific custom schemes, downloads,
  profiles, popups, find, and PDF APIs. These are not all methods on the portable
  trait or reachable through downstream adapters. Per-backend caveats live in
  [`docs/parity-matrix.md`](docs/parity-matrix.md).
- DX12, Metal, and Vulkan/DMABUF imports delegate to published `grafting`
  (requirement `0.7.0`); Scry keeps
  webview and sync policy.
- Private Windows/macOS/Linux fleet CI runs `python3 scripts/ci.py` on trusted
  `main`; it is separate from headed platform qualification and does not use
  GitHub Actions.

The macOS capture-status diagnostics (September 11) and the bounded WebView2
capture-queue repair shipped in 0.7.2. The October 4 headed run on the
diagnostics source passed M4 and Windows; Intel failed the base capture cadence
assertion, and RADV failed its session preflight before WPE tests ran. The
repaired preflight has since passed natively (both WPE gates on RADV). Still
open: the Intel capture gate, the capture-status counter unit test, and native
Windows final-static-pixel acceptance. See the
[diagnostics record](design_docs/2026-05-07_platform_ceilings.md#macos-capture-status-diagnostics-2026-09-11)
and [next-release gates](design_docs/2026-06-28_improvement_backlog.md#next-release-and-consumer-gates).

Open items are a native GTK4 input path for webkit6 (current input is
JS-synthesized), crash recovery for webkit6/WPE, broader IME parity, and
webkit6 zero-copy import. WPE Vulkan DCC sampling is now a hard green gate on
AMD Renoir/RADV; the headed hardware command and receipt are documented in
[`docs/wpe-deployment.md`](docs/wpe-deployment.md#wgpu-vulkan-pixel-correctness-receipt).

## Use

### See a rendered page

On Windows, install the WebView2 Runtime (included with current Windows 11),
then run this from the repository root. It opens a native window with the
WebView2 page rendered through wgpu:

```sh
cargo run -p demo-win
```

On macOS 14 or later, the same command opens a WKWebView child overlay. This
default path is immediately visible and interactive and does not request
Screen Recording permission:

```sh
cargo run -p demo-mac
```

Live GPU-imported WKWebView frames are a separate opt-in. To exercise that
path, grant **Screen Recording** to the stable `org.merely.scry.hardware-demo`
app identity first, then follow the capture gate in `scripts/test-mac.sh`.

On Debian/Ubuntu, install GTK 3 and WebKitGTK 4.1 development libraries before
building the Linux snapshot probe:

```sh
sudo apt install -y build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev
cargo run -p demo-linux
```

That probe writes `scrying-linux-snapshot.png` in the current directory. Fedora 44 WPE
requires a Wayland session and Vulkan-capable GPU bootstrap; its headless,
fixed-size, no-touch and producer-lifecycle limits are described above.

### Embed in a wgpu host

For hosts that want a system webview rendered inside their own pipeline:

```toml
[dependencies]
wgpu = "30"
scrying = { version = "0.8", default-features = false, features = ["wgpu-30"] }
```

The wgpu 30 row is shared by all workspace members. On Linux, combine it
with one of `webkitgtk-fallback`, `webkit6`, or `wpe`. Omitting all three keeps
the WPE producer type available as a compile-only shell; `wpe` enables its
WPEPlatform FFI and live DMABUF production.

Each backend has a runnable demo probe with flagged assertion modes. The
cross-platform probe intentionally pins wgpu 30 and selects scrying's
`wgpu-30` feature, so it is a compiled host-side type-identity receipt rather
than merely another library check:

```sh
cargo run -p demo-scrying-winit   # cross-platform backend-selection smoke
cargo run -p demo-win             # Windows; ~18 --*-test assertion flags
cargo run -p demo-mac             # macOS; bash scripts/test-mac.sh runs the suite
cargo run -p demo-linux           # WebKitGTK 4.1; bash scripts/test-linux.sh
cargo run -p demo-linux6          # WebKitGTK 6.0
cargo run -p demo-wpe             # WPE (see docs/wpe-deployment.md)
```

Frame producers and importers accept `FrameTransfer::{PreferGpu, GpuOnly,
CpuOnly}`. `PreferGpu` tries the native texture path, then asks the producer
for CPU pixels and uploads them if native acquisition or import is unavailable.
`GpuOnly` and `CpuOnly` are strict and return a typed refusal instead of
silently switching paths. `WgpuTextureImporter::import_from_producer_with_path`
also reports the completed path as `TransferPath::{Gpu,Cpu}`. Event-loop hosts
can use `try_import_from_producer_with_path`, which returns `None` while a
capture or fallback is pending. macOS still starts
in its visible native overlay
mode; live GPU frames require explicit ScreenCaptureKit startup and Screen
Recording permission.

Deeper documentation: [`scrying/README.md`](scrying/README.md) (producer
contract and GPU sync), [`docs/parity-matrix.md`](docs/parity-matrix.md),
and [`docs/wpe-deployment.md`](docs/wpe-deployment.md).

## Siblings

The family splits engine embedding by target:
[`wgpu-graft`](https://github.com/merely-made/wgpu-graft) (Servo, plus the
shared `grafting` interop core), `wgpu-scry` (system webviews), and
[`wgpu-weld`](https://github.com/merely-made/wgpu-weld) (CEF/Chromium).
`wgpu-cue` sits above all three: its `cue-scry` adapter wraps a Scry producer
behind `webcue::Surface` and `wgpu_cue::Engine`, passes the host's
`FrameTransfer` choice to Scry's nonblocking tagged acquisition calls, and
requires `scrying` 0.8. Scry does not depend on Cue. The shared host contract
is `wgpu-cue/docs/contract.md`.

## License

[MPL-2.0](LICENSE). The `scrying::native_frame` module is structurally
derived from Slint's MIT-licensed Servo embedding example; see
[NOTICE](NOTICE).

## Local checks

Enable the commit checks with `prek install --allow-missing-config`; run
`prek run --all-files` alongside the existing local gates. Check definitions
live in `.pre-commit-config.yaml`, with source-size exclusions and exceptions
in `line-ceiling.toml`. Shared house style and rollout: `mere/design_docs/mere_docs/implementation_strategy/2026-10-30_house_style_plan.md`.
