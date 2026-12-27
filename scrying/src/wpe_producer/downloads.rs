use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use wpe_webkit::{Download, NetworkSession};

use crate::{DownloadId, NavigationEvent};

use super::navigation::NavState;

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
    let _ = std::fs::remove_file(&destination_path);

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

fn destination_uri_to_path(uri: &str) -> PathBuf {
    uri.strip_prefix("file://")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(uri))
}

use super::producer::WpeProducer;
use crate::WebSurfaceError;

impl WpeProducer {
    #[cfg(feature = "wpe")]
    pub fn download_url(&self, url: &str) -> Result<(), WebSurfaceError> {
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
        assert_eq!(
            destination_uri_to_path("https://example.com/x"),
            PathBuf::from("https://example.com/x")
        );
    }
}
