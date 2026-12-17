// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! Download lifecycle bridge: `NetworkSession::download-started` →
//! per-Download signal handlers → `NavigationEvent::DownloadStarted` /
//! `DownloadProgress` / `DownloadFinished` on the producer's nav-event
//! queue.
//!
//! Port of `webkitgtk_producer/downloads.rs`, with two WPE-specific
//! deviations forced by the WebKit 2022 GLib API the WPE 2.0 build
//! uses (`ENABLE_2022_GLIB_API=ON`):
//!
//! 1. **`download-started` lives on `WebKitNetworkSession`, not
//!    `WebKitWebContext`.** Under the 2022 API the signal was moved
//!    off the WebContext (see
//!    `Source/WebKit/UIProcess/API/glib/WebKitWebContext.cpp` —
//!    declaration is gated on `#if !ENABLE(2022_GLIB_API)`). It now
//!    lives on the per-WebView NetworkSession. The producer already
//!    owns an ephemeral NetworkSession (built in `headless.rs`); we
//!    connect the signal there.
//!
//! 2. **`webkit_download_set_destination` requires an absolute path,
//!    NOT a `file://` URI.** Under `ENABLE(2022_GLIB_API)` the impl
//!    is `g_return_if_fail(g_path_is_absolute(destination))`; the
//!    older `file://` URI form the GTK precedent uses would trip the
//!    fail-on-not-absolute check. We hand it a plain absolute path.
//!
//! Destination handling: each download lands under
//! `<config.data_dir>/downloads/<suggested_filename>`. The destination
//! is set synchronously inside `on_download_started` (before any bytes
//! flow), matching the GTK precedent — hosts that want a per-download
//! prompt can layer a `set_download_handler` API on top in a future
//! slice.
//!
//! Progress throttling: `received-data` fires at engine refresh rate.
//! `DownloadProgress` events are coalesced to ≤ ~10 Hz per download
//! so the nav-event queue doesn't drown.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use wpe_webkit::{Download, NetworkSession};

use crate::{DownloadId, NavigationEvent};

use super::navigation::NavState;

/// Wire the NetworkSession `download-started` signal to the shared
/// nav-event queue. Called from the producer constructor with the
/// configured downloads directory, the shared `NavState`, and the
/// shared monotonic-id counter.
///
pub(super) fn install(
    network_session: &NetworkSession,
    downloads_dir: PathBuf,
    state: Rc<RefCell<NavState>>,
    next_id: Rc<Cell<u64>>,
) {
    network_session.connect_download_started(move |_session, download| {
        on_download_started(download, &downloads_dir, &state, &next_id);
    });
}

fn on_download_started(
    download: &Download,
    downloads_dir: &Path,
    state: &Rc<RefCell<NavState>>,
    next_id: &Rc<Cell<u64>>,
) {
    let id_value = next_id.get().saturating_add(1);
    next_id.set(id_value);
    let id = DownloadId(id_value);

    let request_uri = download
        .request()
        .and_then(|request| request.uri())
        .map(String::from)
        .unwrap_or_default();
    let response = download.response();
    let suggested_filename = response
        .as_ref()
        .and_then(|response| response.suggested_filename())
        .map(String::from)
        .unwrap_or_else(|| format!("download-{id_value}"));
    let total_bytes_expected = response
        .map(|response| response.content_length())
        .filter(|len| *len > 0);

    let _ = std::fs::create_dir_all(downloads_dir);
    let destination_path = downloads_dir.join(&suggested_filename);
    // WebKit refuses to overwrite an existing file ("File exists");
    // for host-default placement we own the slot — mirror the GTK
    // precedent and clear the stale entry.
    let _ = std::fs::remove_file(&destination_path);

    // WPE 2.52.3 / 2022 GLib API requires an absolute path here, not
    // a file:// URI — see module doc deviation #2.
    if let Some(path_str) = destination_path.to_str() {
        download.set_destination(path_str);
    }

    state
        .borrow_mut()
        .events
        .push_back(NavigationEvent::DownloadStarted {
            id,
            url: request_uri,
            suggested_filename,
            destination_path: destination_path.clone(),
            total_bytes_expected,
        });

    // Per-download progress throttle + cumulative-bytes counter.
    let last_progress = Cell::new(Instant::now() - Duration::from_secs(1));
    let bytes_received = Cell::new(0u64);
    let progress_state = state.clone();
    download.connect_received_data(move |_download, n| {
        bytes_received.set(bytes_received.get().saturating_add(n));
        let now = Instant::now();
        if now.duration_since(last_progress.get()) >= Duration::from_millis(100) {
            last_progress.set(now);
            progress_state
                .borrow_mut()
                .events
                .push_back(NavigationEvent::DownloadProgress {
                    id,
                    bytes_received: bytes_received.get(),
                    total_bytes_expected,
                });
        }
    });

    // The destination may have been altered by another handler; prefer
    // the download's own, falling back to what we set.
    let finished_state = state.clone();
    let finished_dest = destination_path.clone();
    download.connect_finished(move |download| {
        let destination_path = download
            .destination()
            .map(|dest| destination_uri_to_path(&dest))
            .unwrap_or_else(|| finished_dest.clone());
        finished_state
            .borrow_mut()
            .events
            .push_back(NavigationEvent::DownloadFinished {
                id,
                destination_path,
                error: None,
            });
    });

    let failed_state = state.clone();
    download.connect_failed(move |_download, error| {
        failed_state
            .borrow_mut()
            .events
            .push_back(NavigationEvent::DownloadFinished {
                id,
                destination_path: destination_path.clone(),
                error: Some(error.message().to_owned()),
            });
    });
}

/// Strip a `file://` prefix off `uri`, returning a [`PathBuf`].
///
/// WPE 2.52.3's `webkit_download_get_destination` under the 2022
/// GLib API returns a plain path (mirroring what we set), so this
/// helper is defensive against a future WPE version reverting to
/// returning a URI — and is what the unit tests exercise.
fn destination_uri_to_path(uri: &str) -> PathBuf {
    uri.strip_prefix("file://")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(uri))
}

use super::producer::WpeProducer;
use crate::WebSurfaceError;

impl WpeProducer {
    /// Kick off a programmatic download of `url`. Returns immediately
    /// once WebKit has accepted the download; the host watches
    /// `NavigationEvent::DownloadStarted` / `DownloadProgress` /
    /// `DownloadFinished` on the nav-event queue for lifecycle
    /// updates.
    ///
    /// Mirrors `WebKitGtkProducer::download_url` — direct port of the
    /// GTK precedent.
    #[cfg(feature = "wpe")]
    pub fn download_url(&self, url: &str) -> Result<(), WebSurfaceError> {
        // WebKit owns the returned Download; the `download-started`
        // handler has already wired its per-download signals.
        if wpe_webkit::WebViewExt::download_uri(&self.handles.webview, url).is_none() {
            return Err(WebSurfaceError::Platform(format!(
                "WPE refused to download {url}"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_strips_file_uri() {
        assert_eq!(
            destination_uri_to_path("file:///tmp/foo.bin"),
            PathBuf::from("/tmp/foo.bin")
        );
    }

    #[test]
    fn destination_passthrough_for_plain_path() {
        assert_eq!(
            destination_uri_to_path("/tmp/foo.bin"),
            PathBuf::from("/tmp/foo.bin")
        );
    }

    #[test]
    fn destination_passthrough_for_relative_path() {
        assert_eq!(
            destination_uri_to_path("downloads/foo.bin"),
            PathBuf::from("downloads/foo.bin")
        );
    }

    #[test]
    fn destination_handles_empty_string() {
        assert_eq!(destination_uri_to_path(""), PathBuf::from(""));
    }

    #[test]
    fn destination_does_not_strip_https() {
        // Only file:// is stripped; a stray https:// would be passed
        // through verbatim (caller's problem).
        assert_eq!(
            destination_uri_to_path("https://example.com/x"),
            PathBuf::from("https://example.com/x")
        );
    }
}
