use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    MainThreadMarker, NSData, NSError, NSObject, NSObjectProtocol, NSString, NSURL,
    NSURLAuthenticationChallenge, NSURLCredential, NSURLCredentialPersistence, NSURLResponse,
    NSURLSessionAuthChallengeDisposition,
};
use objc2_web_kit::{WKDownload, WKDownloadDelegate};

use crate::{
    AuthChallenge, AuthDisposition, DownloadDecision, DownloadDestinationRequest, DownloadId,
    NavigationEvent,
};

use super::nav_delegate::{AuthHandlerFn, NavState, read_protection_space};

pub type DownloadHandlerFn =
    Box<dyn Fn(DownloadDestinationRequest) -> DownloadDecision + Send + Sync + 'static>;

const PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(100);
const PROGRESS_MIN_BYTES: u64 = 1_048_576;

pub(super) struct DownloadEntry {
    pub(super) id: DownloadId,
    pub(super) destination_path: PathBuf,
    pub(super) total_bytes_expected: Option<u64>,
    pub(super) wk_download: Retained<WKDownload>,
    pub(super) last_progress_emit: Instant,
    pub(super) last_progress_bytes: u64,
    pub(super) cancelled_by_host: bool,
}

#[derive(Default)]
pub(super) struct DownloadRegistry {
    pub(super) by_id: HashMap<DownloadId, DownloadEntry>,
    pub(super) by_pointer: HashMap<usize, DownloadId>,
}

unsafe impl Send for DownloadRegistry {}
unsafe impl Sync for DownloadRegistry {}

pub(super) struct DownloadIdAllocator(AtomicU64);

impl DownloadIdAllocator {
    pub(super) fn new() -> Self {
        Self(AtomicU64::new(1))
    }
    pub(super) fn next(&self) -> DownloadId {
        DownloadId(self.0.fetch_add(1, Ordering::Relaxed))
    }
}

pub(super) struct DownloadHandlerIvars {
    pub(super) state: Arc<Mutex<NavState>>,
    pub(super) download_dir: PathBuf,
    pub(super) registry: Arc<Mutex<DownloadRegistry>>,
    pub(super) id_allocator: Arc<DownloadIdAllocator>,
    pub(super) host_handler: Arc<Mutex<Option<DownloadHandlerFn>>>,
    pub(super) auth_handler: Arc<Mutex<Option<AuthHandlerFn>>>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = DownloadHandlerIvars]
    pub(super) struct DownloadHandler;

    unsafe impl NSObjectProtocol for DownloadHandler {}

    unsafe impl WKDownloadDelegate for DownloadHandler {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn decide_destination(
            &self,
            download: &WKDownload,
            response: &NSURLResponse,
            suggested_filename: &NSString,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            let suggested = suggested_filename.to_string();
            let url = response
                .URL()
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string())
                .unwrap_or_default();
            let mime_type = response
                .MIMEType()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let expected_len = response.expectedContentLength();
            let total_bytes_expected = if expected_len < 0 {
                None
            } else {
                Some(expected_len as u64)
            };

            let ivars = self.ivars();
            let id = ivars.id_allocator.next();

            let request = DownloadDestinationRequest {
                id,
                url: url.clone(),
                suggested_filename: suggested.clone(),
                mime_type,
                total_bytes_expected,
            };
            let decision = ivars
                .host_handler
                .lock()
                .ok()
                .and_then(|guard| guard.as_ref().map(|f| f(request)));
            let (destination, cancelled_by_host) = match decision {
                Some(DownloadDecision::AcceptAt(path)) => (path, false),
                Some(DownloadDecision::Cancel) => {
                    (PathBuf::new(), true)
                }
                None => (unique_destination(&ivars.download_dir, &suggested), false),
            };

            if let Some(parent) = destination.parent() {
                let _ = std::fs::create_dir_all(parent);
            }

            let download_strong: Retained<WKDownload> =
                unsafe { Retained::retain(NonNull::from(download).as_ptr()) }
                    .expect("Retained::retain on WKDownload returned None");
            let pointer_key = Retained::as_ptr(&download_strong) as usize;

            if let Ok(mut registry) = ivars.registry.lock() {
                registry.by_pointer.insert(pointer_key, id);
                registry.by_id.insert(
                    id,
                    DownloadEntry {
                        id,
                        destination_path: destination.clone(),
                        total_bytes_expected,
                        wk_download: download_strong,
                        last_progress_emit: Instant::now(),
                        last_progress_bytes: 0,
                        cancelled_by_host,
                    },
                );
            }

            if !cancelled_by_host && let Ok(mut state) = ivars.state.lock() {
                state.push_navigation_event(NavigationEvent::DownloadStarted {
                    id,
                    url,
                    suggested_filename: suggested,
                    destination_path: destination,
                    total_bytes_expected,
                });
            }

            if cancelled_by_host {
                completion_handler.call((std::ptr::null_mut(),));
            } else {
                let path_ns = NSString::from_str(&destination_path_for_handoff(ivars, id));
                let file_url = NSURL::fileURLWithPath(&path_ns);
                completion_handler.call((Retained::as_ptr(&file_url) as *mut _,));
            }
        }

        #[unsafe(method(download:didWriteData:totalBytesWritten:totalBytesExpectedToWrite:))]
        fn did_write_data(
            &self,
            download: &WKDownload,
            _bytes_written_chunk: i64,
            total_bytes_written: i64,
            total_bytes_expected: i64,
        ) {
            let ivars = self.ivars();
            let pointer_key = download as *const WKDownload as usize;
            let bytes_received = total_bytes_written.max(0) as u64;
            let total_bytes_expected = if total_bytes_expected < 0 {
                None
            } else {
                Some(total_bytes_expected as u64)
            };

            let id = {
                let mut registry = match ivars.registry.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                let Some(&id) = registry.by_pointer.get(&pointer_key) else {
                    return;
                };
                let Some(entry) = registry.by_id.get_mut(&id) else {
                    return;
                };
                let now = Instant::now();
                let elapsed = now.duration_since(entry.last_progress_emit);
                let delta = bytes_received.saturating_sub(entry.last_progress_bytes);
                if elapsed < PROGRESS_MIN_INTERVAL && delta < PROGRESS_MIN_BYTES {
                    return;
                }
                entry.last_progress_emit = now;
                entry.last_progress_bytes = bytes_received;
                id
            };

            if let Ok(mut state) = ivars.state.lock() {
                state.push_navigation_event(NavigationEvent::DownloadProgress {
                    id,
                    bytes_received,
                    total_bytes_expected,
                });
            }
        }

        #[unsafe(method(downloadDidFinish:))]
        fn did_finish(&self, download: &WKDownload) {
            let ivars = self.ivars();
            let pointer_key = download as *const WKDownload as usize;
            let Some((id, destination_path, total_bytes)) =
                lookup_and_remove(&ivars.registry, pointer_key)
            else {
                return;
            };
            if let Ok(meta) = std::fs::metadata(&destination_path)
                && let Ok(mut state) = ivars.state.lock()
            {
                let bytes_received = meta.len();
                state.push_navigation_event(NavigationEvent::DownloadProgress {
                    id,
                    bytes_received,
                    total_bytes_expected: total_bytes,
                });
            }
            if let Ok(mut state) = ivars.state.lock() {
                state.push_navigation_event(NavigationEvent::DownloadFinished {
                    id,
                    destination_path,
                    error: None,
                });
            }
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn did_fail(&self, download: &WKDownload, error: &NSError, resume_data: Option<&NSData>) {
            let ivars = self.ivars();
            let pointer_key = download as *const WKDownload as usize;

            let entry = {
                let mut registry = match ivars.registry.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                let Some(&id) = registry.by_pointer.remove(&pointer_key).as_ref() else {
                    return;
                };
                registry.by_id.remove(&id)
            };
            let Some(entry) = entry else { return };

            let resume_bytes = resume_data.map(|d| d.to_vec()).filter(|v| !v.is_empty());

            if entry.cancelled_by_host {
                if let Ok(mut state) = ivars.state.lock() {
                    state.push_navigation_event(NavigationEvent::DownloadCancelled {
                        id: entry.id,
                        destination_path: entry.destination_path,
                        resume_data: resume_bytes,
                    });
                }
                return;
            }

            let msg = error.localizedDescription().to_string();
            if let Ok(mut state) = ivars.state.lock() {
                state.push_navigation_event(NavigationEvent::DownloadFinished {
                    id: entry.id,
                    destination_path: entry.destination_path,
                    error: Some(msg),
                });
            }
        }

        #[unsafe(method(download:didReceiveAuthenticationChallenge:completionHandler:))]
        fn download_did_receive_auth_challenge(
            &self,
            download: &WKDownload,
            challenge: &NSURLAuthenticationChallenge,
            completion_handler: &block2::DynBlock<
                dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential),
            >,
        ) {
            let ivars = self.ivars();
            let (host, auth_method, realm) = match read_protection_space(challenge) {
                Some(ps) => {
                    let host = ps.host().to_string();
                    let auth_method = ps.authenticationMethod().to_string();
                    let realm = ps.realm().map(|r| r.to_string()).unwrap_or_default();
                    (host, auth_method, realm)
                }
                None => (String::new(), String::new(), String::new()),
            };

            let url = unsafe {
                download
                    .originalRequest()
                    .and_then(|req| req.URL())
                    .and_then(|nsurl| nsurl.absoluteString())
                    .map(|s| s.to_string())
                    .unwrap_or_default()
            };

            if let Ok(mut state) = ivars.state.lock() {
                state.push_navigation_event(NavigationEvent::AuthChallenged {
                    url: url.clone(),
                    host: host.clone(),
                    auth_method: auth_method.clone(),
                    source: crate::AuthSource::Download,
                });
            }

            let disposition = if let Ok(guard) = ivars.auth_handler.lock() {
                guard.as_ref().map(|f| {
                    f(AuthChallenge {
                        url,
                        host,
                        auth_method,
                        realm,
                        source: crate::AuthSource::Download,
                    })
                })
            } else {
                None
            };

            match disposition {
                None | Some(AuthDisposition::PerformDefault) => {
                    completion_handler.call((
                        NSURLSessionAuthChallengeDisposition::PerformDefaultHandling,
                        std::ptr::null_mut(),
                    ));
                }
                Some(AuthDisposition::Cancel) => {
                    completion_handler.call((
                        NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge,
                        std::ptr::null_mut(),
                    ));
                }
                Some(AuthDisposition::RejectProtectionSpace) => {
                    completion_handler.call((
                        NSURLSessionAuthChallengeDisposition::RejectProtectionSpace,
                        std::ptr::null_mut(),
                    ));
                }
                Some(AuthDisposition::UseCredential { username, password }) => {
                    let user_ns = NSString::from_str(&username);
                    let pass_ns = NSString::from_str(&password);
                    let credential = NSURLCredential::initWithUser_password_persistence(
                        NSURLCredential::alloc(),
                        &user_ns,
                        &pass_ns,
                        NSURLCredentialPersistence::ForSession,
                    );
                    completion_handler.call((
                        NSURLSessionAuthChallengeDisposition::UseCredential,
                        Retained::as_ptr(&credential) as *mut _,
                    ));
                }
            }
        }
    }
);

impl DownloadHandler {
    pub(super) fn new(
        mtm: MainThreadMarker,
        state: Arc<Mutex<NavState>>,
        download_dir: PathBuf,
        registry: Arc<Mutex<DownloadRegistry>>,
        id_allocator: Arc<DownloadIdAllocator>,
        host_handler: Arc<Mutex<Option<DownloadHandlerFn>>>,
        auth_handler: Arc<Mutex<Option<AuthHandlerFn>>>,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DownloadHandlerIvars {
            state,
            download_dir,
            registry,
            id_allocator,
            host_handler,
            auth_handler,
        });
        unsafe { msg_send![super(this), init] }
    }
}

fn destination_path_for_handoff(ivars: &DownloadHandlerIvars, id: DownloadId) -> String {
    ivars
        .registry
        .lock()
        .ok()
        .and_then(|registry| {
            registry
                .by_id
                .get(&id)
                .map(|entry| entry.destination_path.to_string_lossy().into_owned())
        })
        .unwrap_or_default()
}

fn lookup_and_remove(
    registry: &Arc<Mutex<DownloadRegistry>>,
    pointer_key: usize,
) -> Option<(DownloadId, PathBuf, Option<u64>)> {
    let mut registry = registry.lock().ok()?;
    let id = *registry.by_pointer.get(&pointer_key)?;
    registry.by_pointer.remove(&pointer_key);
    let entry = registry.by_id.remove(&id)?;
    Some((entry.id, entry.destination_path, entry.total_bytes_expected))
}

fn unique_destination(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let stem;
    let ext;
    if let Some(dot) = name.rfind('.') {
        stem = &name[..dot];
        ext = &name[dot..];
    } else {
        stem = name;
        ext = "";
    }
    for n in 1..u32::MAX {
        let candidate = dir.join(format!("{stem}-{n}{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(name)
}
