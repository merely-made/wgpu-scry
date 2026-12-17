// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! Consume only the ordered stream on this page. The legacy download and
//! context-menu smokes exercise the compatibility readers separately.

use crate::waits::pump_windows_messages_for;
use scrying::{
    MouseEventKind, MouseInput, MouseVirtualKeys, NavigationEvent as N,
    PlatformWebSurfaceProducer as Producer, UrlSchemeResponse, WebSurfaceEvent as E,
};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const URL: &str = "https://scry-ordered.local/ordered.txt";
const BODY: &[u8] = b"ordered download\n";
const PAGE: &str = r#"<!doctype html>
<body style="margin:0">
<a id="link" style="display:block;height:100vh" href="https://scry-ordered.local/ordered.txt">Save</a>
<script>
window.chrome.webview.addEventListener("message", e => {
  if (e.data === "download") document.getElementById("link").click();
  if (e.data === "check") window.chrome.webview.postMessage("source-alive");
});
window.chrome.webview.postMessage("source-ready:" + window.devicePixelRatio);
</script>"#;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn until(
    producer: &Producer,
    step: &str,
    mut observe: impl FnMut(E) -> Result<bool>,
) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        pump_windows_messages_for(Duration::from_millis(16));
        while let Some(event) = producer.poll_web_surface_event() {
            if observe(event)? {
                return Ok(());
            }
        }
    }
    Err(format!("ordered-events-test: timed out waiting for {step}").into())
}

pub(crate) fn validate(producer: &mut Producer, folder: &Path) -> Result<()> {
    producer.register_virtual_host_handler(
        "scry-ordered.local",
        Arc::new(|_url: &str| {
            UrlSchemeResponse {
                mime_type: "text/plain".into(),
                body: BODY.to_vec(),
                headers: Vec::new(),
            }
            .with_header(
                "Content-Disposition",
                "attachment; filename=\"ordered.txt\"",
            )
        }),
    )?;
    let ratio = load_source(producer)?;
    // Exercise both the initial menu policy and explicit suppression.
    check_context_menu(producer, 40, ratio)?;
    producer.apply_settings(&scrying::WebSurfaceSettings {
        default_context_menus_enabled: Some(false),
        ..Default::default()
    })?;
    let ratio = load_source(producer)?;
    check_context_menu(producer, 65, ratio)?;

    let path = folder.join("ordered.txt");
    let mut active = None;
    let mut bytes = None;
    producer.post_web_message("download")?;
    until(producer, "completion", |event| {
        match event {
            E::Navigation(N::DownloadStarted {
                id,
                ref destination_path,
                ..
            }) if destination_path == &path && active.is_none() => active = Some(id),
            E::Navigation(N::DownloadProgress {
                id, bytes_received, ..
            }) if Some(id) == active => bytes = Some(bytes_received),
            E::Navigation(N::DownloadFinished {
                id,
                ref destination_path,
                error: None,
            }) if Some(id) == active
                && destination_path == &path
                && bytes == Some(BODY.len() as u64) =>
            {
                return Ok(true);
            },
            _ => reject_duplicate(event)?,
        }
        Ok(false)
    })?;
    if std::fs::read(&path)? != BODY {
        return Err("ordered-events-test: wrong destination bytes".into());
    }
    producer.post_web_message("check")?;
    until(producer, "live source", |event| match event {
        E::WebMessage(s) if s == "source-alive" => Ok(true),
        event => reject_duplicate(event).map(|()| false),
    })?;
    println!(
        "demo-win: ordered-events-test: PASS - one link menu per right click, configured destination, last progress, completion and live source page"
    );
    Ok(())
}

fn reject_duplicate(event: E) -> Result<()> {
    match event {
        E::Navigation(
            N::ContextMenuRequested { .. }
            | N::DownloadStarted { .. }
            | N::DownloadProgress { .. }
            | N::DownloadCancelled { .. }
            | N::DownloadFinished { .. },
        ) => Err(format!("unexpected callback: {event:?}").into()),
        _ => Ok(()),
    }
}

fn check_context_menu(producer: &Producer, x: i32, ratio: f64) -> Result<()> {
    producer.wait_for_render_tick(Duration::from_secs(5))?;
    for kind in [
        MouseEventKind::Move,
        MouseEventKind::RightButtonDown,
        MouseEventKind::RightButtonUp,
    ] {
        producer.send_mouse_input(MouseInput {
            kind,
            point: (x, 40),
            virtual_keys: MouseVirtualKeys {
                right_button: kind == MouseEventKind::RightButtonDown,
                ..Default::default()
            },
            mouse_data: 0,
        })?;
    }
    until(
        producer,
        &format!("context menu at {x}"),
        |event| {
            match event {
        E::Navigation(N::ContextMenuRequested {
            link_url,
            x: actual,
            ..
        }) if link_url.as_deref() == Some(URL) && (actual - f64::from(x) / ratio).abs() <= 1.0 => {
            Ok(true)
        },
        E::Navigation(N::ContextMenuRequested {
            link_url,
            x: actual,
            ..
        }) => Err(format!(
            "unexpected menu link or position: {link_url:?} x={actual} physical={x} ratio={ratio}"
        )
        .into()),
        _ => Ok(false),
    }
        },
    )
}

fn load_source(producer: &Producer) -> Result<f64> {
    producer.navigate_to_string(PAGE, Duration::from_secs(5))?;
    let mut ratio = 0.0;
    until(producer, "ready", |event| {
        if let E::WebMessage(ref s) = event
            && let Some(value) = s.strip_prefix("source-ready:")
        {
            ratio = value.parse::<f64>()?;
            return Ok(ratio.is_finite() && ratio > 0.);
        }
        reject_duplicate(event)?;
        Ok(false)
    })?;

    Ok(ratio)
}
