# wgpu-scry

Experimental system-webview frame adapter for `wgpu` hosts. The
[`scrying`](scrying/) library embeds the platform webview, produces GPU
textures (via [`wgpu-graft`](https://github.com/merely-made/wgpu-graft)) or CPU
snapshots under an explicit `FrameTransfer` policy, and forwards navigation,
input, cookies, and script messages.

## Platform backends

| Platform | Backend | Frame path and constraints |
| --- | --- | --- |
| Windows | WebView2 | Windows Graphics Capture into shared D3D11 texture, imported into `wgpu` DX12 via Graft (or CPU fallback) |
| macOS 14+ | WKWebView | Native interactive child overlay by default; live GPU capture via ScreenCaptureKit + IOSurface/Metal is opt-in and requires **Screen Recording** permission; one-shot CPU snapshots need zero special permissions |
| Linux | WebKitGTK 4.1 / 6.0 | Asynchronous CPU snapshots (`webkitgtk-fallback` or `webkit6` feature; GTK 6 input is currently JS-synthesized) |
| Linux | WPEWebKit (`wpe`) | Headless Wayland/GPU producer exporting DMABUF into Vulkan via Graft (or CPU fallback); target size is fixed at construction, `NetworkSession` is ephemeral, and touch dispatch is unsupported ([`docs/wpe-deployment.md`](docs/wpe-deployment.md)) |

Per-backend capability differences are tracked in
[`docs/parity-matrix.md`](docs/parity-matrix.md) and producer sync rules in
[`scrying/README.md`](scrying/README.md).

## Status

`scrying` 0.8.1 is published on crates.io (`grafting` 0.7; `wgpu` 30 by default
with `wgpu-29` and `wgpu-28` features). `FrameTransfer::{PreferGpu, GpuOnly, CpuOnly}`
controls fallback behavior and reports `TransferPath::{Gpu, Cpu}`. Open items
(Intel macOS capture cadence, native GTK4 input and zero-copy for `webkit6`,
and crash recovery on Linux) live in
[`design_docs/DOC_README.md`](design_docs/DOC_README.md).

## Build and use

```toml
[dependencies]
wgpu = "30"
scrying = { version = "0.8", default-features = false, features = ["wgpu-30"] }
```

On Linux, combine `wgpu-30` with `webkitgtk-fallback`, `webkit6`, or `wpe`
(Debian/Ubuntu WebKitGTK 4.1 needs `build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev`).

```sh
cargo run -p demo-scrying-winit   # cross-platform wgpu-30 type-identity smoke
cargo run -p demo-win             # Windows WebView2 demo
cargo run -p demo-mac             # macOS WKWebView overlay demo (scripts/test-mac.sh for capture)
cargo run -p demo-linux           # Linux WebKitGTK 4.1 snapshot probe
cargo run -p demo-linux6          # Linux WebKitGTK 6.0 probe
cargo run -p demo-wpe             # Linux headless WPE probe
```

Run local gates with `python3 scripts/ci.py` and `prek run --all-files`.

## Siblings and license

Sits alongside [`wgpu-graft`](https://github.com/merely-made/wgpu-graft) (Servo
and shared native GPU import) and
[`wgpu-weld`](https://github.com/merely-made/wgpu-weld) (CEF), beneath
[`wgpu-cue`](https://github.com/merely-made/wgpu-cue)'s `cue-scry` adapter.

Licensed under [MPL-2.0](LICENSE) (see [`NOTICE`](NOTICE) for Slint Servo
example provenance on `scrying::native_frame`).

---

*This readme is periodically refreshed with an automated workflow. I edit as needed but take it with a grain of salt!*
