use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use webkit2gtk::{Download, DownloadExt, URIRequestExt, URIResponseExt, WebContext, WebContextExt};

use crate::{DownloadId, NavigationEvent};

use super::navigation::NavState;

pub(crate) fn install(
    context: &WebContext,
    downloads_dir: PathBuf,
    state: Rc<RefCell<NavState>>,
    next_id: Rc<Cell<u64>>,
) {
    context.connect_download_started(move |_ctx, download| {
        on_download_started(download, &downloads_dir, &state, &next_id);
    });
}

fn on_download_started(
    download: &Download,
    downloads_dir: &PathBuf,
    state: &Rc<RefCell<NavState>>,
    next_id: &Rc<Cell<u64>>,
) {
    let id_value = {
        let v = next_id.get().saturating_add(1);
        next_id.set(v);
        v
    };
    let id = DownloadId(id_value);

    let request_uri = download
        .request()
        .and_then(|r| r.uri())
        .map(|g| g.to_string())
        .unwrap_or_default();

    let response = download.response();
    let suggested_filename = response
        .as_ref()
        .and_then(|r| r.suggested_filename())
        .map(|g| g.to_string())
        .unwrap_or_else(|| format!("download-{id_value}"));
    let total_bytes_expected = response
        .as_ref()
        .map(|r| r.content_length())
        .filter(|n| *n > 0);

    let _ = std::fs::create_dir_all(downloads_dir);
    let destination_path = downloads_dir.join(&suggested_filename);
    let _ = std::fs::remove_file(&destination_path);
    download.set_destination(&format!("file://{}", destination_path.display()));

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

    let last_progress = Rc::new(Cell::new(Instant::now() - Duration::from_secs(1)));
    let bytes_received = Rc::new(Cell::new(0u64));

    let lp = last_progress.clone();
    let bw = bytes_received.clone();
    let progress_state = state.clone();
    download.connect_received_data(move |_dl, n| {
        bw.set(bw.get().saturating_add(n));
        let now = Instant::now();
        if now.duration_since(lp.get()) >= Duration::from_millis(100) {
            lp.set(now);
            progress_state
                .borrow_mut()
                .events
                .push_back(NavigationEvent::DownloadProgress {
                    id,
                    bytes_received: bw.get(),
                    total_bytes_expected,
                });
        }
    });

    let finished_state = state.clone();
    let finished_dest = destination_path.clone();
    download.connect_finished(move |dl| {
        let final_dest = dl
            .destination()
            .map(|g| destination_uri_to_path(&g))
            .unwrap_or_else(|| finished_dest.clone());
        finished_state
            .borrow_mut()
            .events
            .push_back(NavigationEvent::DownloadFinished {
                id,
                destination_path: final_dest,
                error: None,
            });
    });

    let failed_state = state.clone();
    let failed_dest = destination_path.clone();
    download.connect_failed(move |_dl, error| {
        failed_state
            .borrow_mut()
            .events
            .push_back(NavigationEvent::DownloadFinished {
                id,
                destination_path: failed_dest.clone(),
                error: Some(error.message().to_string()),
            });
    });
}

fn destination_uri_to_path(uri: &str) -> PathBuf {
    uri.strip_prefix("file://")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(uri))
}

use webkit2gtk::WebViewExt;

use crate::WebSurfaceError;

use super::producer::WebKitGtkProducer;

impl WebKitGtkProducer {
    pub fn download_url(&self, url: &str) -> Result<(), WebSurfaceError> {
        match self.webview.download_uri(url) {
            Some(_dl) => Ok(()),
            None => Err(WebSurfaceError::Platform(format!(
                "WebKitGTK refused to download {url}"
            ))),
        }
    }
}
