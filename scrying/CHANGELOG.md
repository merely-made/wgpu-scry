# Changelog

## [0.9.0](https://crates.io/crates/scrying/0.9.0) - 2026-12-27

Two names change to match `welding`. Both are breaking: enum variants with
fields, and fields themselves, cannot carry a deprecated alias.

- `NavigationEvent::SourceChanged` is now `NavigationEvent::AddressChanged`.
- `NavigationEvent::DownloadProgress.bytes_written` is now `bytes_received`.
- The WebKit and WPE binding requirements stop at the next major version.
- Ask `image` for PNG only, plus TIFF on macOS, so a host no longer builds
  every image codec through this crate. A host that decodes other formats
  names them on its own `image` dependency.
- `WebSurfaceProducer::set_request_filter` puts each request of a page to the
  host, which lets it pass, blocks it or sends it to another address. WebView2
  has it; its web sockets and a shared worker's own requests are not asked
  about. The new `WebSurfaceFeatureCapabilities::request_filter` says so. The
  WebKit producers answer `Unsupported`.
- WPE returns `Unsupported` for touch input. Sending a touch event used to
  block the calling thread for good.

## [0.8.1](https://crates.io/crates/scrying/0.8.1) - 2026-12-09

- crates.io keywords and categories. Metadata only; no API or behaviour
  change.

## [0.8.0](https://crates.io/crates/scrying/0.8.0) - 2026-12-06

The 0.7.3 API as a breaking release. 0.7.3 added a variant to
`WebSurfaceError` and five fields to `WebSurfaceFeatureCapabilities` (touch
input, find-in-page, PDF rendering, profile isolation, process recovery) in a
patch release; 0.7.4 on the `release/0.7.x` branch takes them back out for 0.7
users.

- `WebSurfaceError`, `WebSurfaceCapabilities`, `WebSurfaceFeatureCapabilities`,
  `CookieCapabilities` and `ScriptCapabilities` are `#[non_exhaustive]`, so
  later additions are not breaking. Code outside the crate can no longer build
  these with struct literals or match `WebSurfaceError` without a wildcard arm.
- Frame transfer policy (`FrameTransfer::{PreferGpu, GpuOnly, CpuOnly}`) on
  every producer and importer, with `WebSurfaceError::UnsupportedTransfer` for
  strict requests a backend cannot honor.

## 0.7.3 (2026-12-06)

Frame transfer policy on every producer and importer. Semver-incompatible
with 0.7.2; use 0.7.4 or 0.8.0.
