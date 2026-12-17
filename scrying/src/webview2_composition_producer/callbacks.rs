// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! Windows callback ordering is established once, at enqueue time. The
//! compatibility pollers project the old per-kind FIFOs out of that same
//! storage. A callback cannot be visible to just one reader by mistake.

use super::*;

#[derive(Clone, Default)]
pub(super) struct Callbacks(Arc<Mutex<VecDeque<WebSurfaceEvent>>>);

impl Callbacks {
    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<WebSurfaceEvent>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn push(&self, event: WebSurfaceEvent) {
        self.lock().push_back(event);
    }

    pub(super) fn navigation(&self, event: NavigationEvent) {
        self.push(WebSurfaceEvent::Navigation(event));
    }

    /// Keep related events from the same callback adjacent, e.g. a
    /// download's last progress report followed by its terminal result.
    pub(super) fn navigation_pair(&self, first: NavigationEvent, second: NavigationEvent) {
        let mut events = self.lock();
        events.push_back(WebSurfaceEvent::Navigation(first));
        events.push_back(WebSurfaceEvent::Navigation(second));
    }

    pub(super) fn pop(&self) -> Option<WebSurfaceEvent> {
        self.lock().pop_front()
    }

    pub(super) fn pop_navigation(&self) -> Option<NavigationEvent> {
        let mut events = self.lock();
        let index = events
            .iter()
            .position(|e| matches!(e, WebSurfaceEvent::Navigation(_)))?;
        match events.remove(index) {
            Some(WebSurfaceEvent::Navigation(event)) => Some(event),
            _ => unreachable!("matched navigation while holding the queue lock"),
        }
    }

    pub(super) fn pop_message(&self) -> Option<String> {
        let mut events = self.lock();
        let index = events
            .iter()
            .position(|e| matches!(e, WebSurfaceEvent::WebMessage(_)))?;
        match events.remove(index) {
            Some(WebSurfaceEvent::WebMessage(message)) => Some(message),
            _ => unreachable!("matched message while holding the queue lock"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use NavigationEvent::*;

    const ID: DownloadId = DownloadId(37);

    // Use a fresh instance for each polling API. A producer has one
    // consumer, even though both views can read the same event kinds.
    fn dispatch() -> Callbacks {
        let events = Callbacks::default();
        let download = events.clone();
        let page = events.clone();
        let url = "https://example.test/file".to_owned();
        let path = PathBuf::from("downloads/file");
        download.navigation(DownloadStarted {
            id: ID,
            url: url.clone(),
            suggested_filename: "file".into(),
            destination_path: path.clone(),
            total_bytes_expected: Some(7),
        });
        page.push(WebSurfaceEvent::WebMessage("a".into()));
        page.navigation(ContextMenuRequested {
            page_url: "https://example.test".into(),
            x: 4.,
            y: 5.,
            link_url: Some(url.clone()),
            image_url: None,
        });
        download.navigation(DownloadProgress {
            id: ID,
            bytes_received: 4,
            total_bytes_expected: Some(7),
        });
        page.navigation(AuthChallenged {
            url,
            host: "example.test".into(),
            auth_method: "basic".into(),
            source: AuthSource::Download,
        });
        page.navigation(AcceleratorKeyPressed {
            event: AcceleratorKeyEvent {
                kind: KeyEventKind::Down,
                is_system_key: false,
                virtual_key_code: 0x79,
                key_event_lparam: 0,
                physical_key_status: Default::default(),
                browser_accelerator_key_enabled: Some(true),
            },
        });
        page.push(WebSurfaceEvent::WebMessage("b".into()));
        download.navigation_pair(
            DownloadProgress {
                id: ID,
                bytes_received: 7,
                total_bytes_expected: Some(7),
            },
            DownloadFinished {
                id: ID,
                destination_path: path.clone(),
                error: None,
            },
        );
        download.navigation(DownloadCancelled {
            id: DownloadId(38),
            destination_path: PathBuf::new(),
            resume_data: None,
        });
        download.navigation(DownloadFinished {
            id: DownloadId(39),
            destination_path: path,
            error: Some("interrupted".into()),
        });
        page.navigation(TitleChanged {
            title: "after download".into(),
        });
        events
    }

    fn classify(event: NavigationEvent) -> &'static str {
        match event {
            DownloadStarted { id: ID, .. } => "start",
            ContextMenuRequested {
                link_url: Some(link),
                ..
            } if link == "https://example.test/file" => "menu",
            DownloadProgress {
                id: ID,
                bytes_received: 4,
                ..
            } => "partial",
            AuthChallenged {
                source: AuthSource::Download,
                ..
            } => "auth",
            AcceleratorKeyPressed { event } if event.virtual_key_code == 0x79 => "key",
            DownloadProgress {
                id: ID,
                bytes_received: 7,
                ..
            } => "last",
            DownloadFinished {
                id: ID,
                error: None,
                ..
            } => "finish",
            DownloadCancelled {
                id: DownloadId(38), ..
            } => "cancel",
            DownloadFinished {
                id: DownloadId(39),
                error: Some(error),
                ..
            } if error == "interrupted" => "failure",
            TitleChanged { title } if title == "after download" => "title",
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn ordered_reader_sees_all_callback_kinds_once_in_callback_order() {
        let queue = dispatch();
        let events = std::iter::from_fn(|| queue.pop())
            .map(|event| match event {
                WebSurfaceEvent::Navigation(event) => classify(event).to_owned(),
                WebSurfaceEvent::WebMessage(message) => message,
                other => panic!("unexpected event: {other:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            events,
            [
                "start", "a", "menu", "partial", "auth", "key", "b", "last", "finish", "cancel",
                "failure", "title"
            ]
        );
        assert!(queue.lock().is_empty());
    }

    #[test]
    fn legacy_readers_preserve_each_kind_without_backlog_or_cross_removal() {
        for messages_first in [true, false] {
            let queue = dispatch();
            let messages = || {
                assert_eq!(queue.pop_message().as_deref(), Some("a"));
                assert_eq!(queue.pop_message().as_deref(), Some("b"));
                assert!(queue.pop_message().is_none());
            };
            if messages_first {
                messages();
            }
            let navigation = std::iter::from_fn(|| queue.pop_navigation())
                .map(classify)
                .collect::<Vec<_>>();
            assert_eq!(
                navigation,
                [
                    "start", "menu", "partial", "auth", "key", "last", "finish", "cancel",
                    "failure", "title"
                ]
            );
            if !messages_first {
                messages();
            }
            assert!(queue.lock().is_empty());
        }
    }

    #[test]
    fn ordered_completions_stay_between_their_surrounding_native_callbacks() {
        let queue = Callbacks::default();
        queue.push(WebSurfaceEvent::ScriptCompleted {
            id: WebRequestId::new(1),
            result: Ok("done".into()),
        });
        queue.navigation(TextInputBlurred);
        queue.push(WebSurfaceEvent::CookiesCompleted {
            id: WebRequestId::new(2),
            result: Ok(vec![]),
        });
        queue.push(WebSurfaceEvent::WebMessage("page".into()));
        assert!(
            matches!(queue.pop(), Some(WebSurfaceEvent::ScriptCompleted { id, .. }) if id.get() == 1)
        );
        assert!(matches!(
            queue.pop(),
            Some(WebSurfaceEvent::Navigation(TextInputBlurred))
        ));
        assert!(
            matches!(queue.pop(), Some(WebSurfaceEvent::CookiesCompleted { id, .. }) if id.get() == 2)
        );
        assert!(
            matches!(queue.pop(), Some(WebSurfaceEvent::WebMessage(message)) if message == "page")
        );
        assert!(queue.pop().is_none());
    }
}
