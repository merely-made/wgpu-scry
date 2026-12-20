#![cfg(target_os = "macos")]

mod api;
mod capture;
mod config;
mod cookie_observer;
mod cookies;
mod download_handler;
mod helpers;
mod input;
mod nav_delegate;
mod producer;
mod scheme_handler;
mod script_message;
mod snapshots;
mod title_observer;
mod trait_impl;
mod ui_delegate;

pub use crate::{UrlSchemeHandlerFn, UrlSchemeResponse};
pub use api::FindOptions;
pub use capture::{CaptureDiagnostics, CaptureMetrics, CaptureStatus};
pub use config::WkWebViewProducerConfig;
pub use cookie_observer::CookieChangeHandlerFn;
pub use download_handler::DownloadHandlerFn;
pub use nav_delegate::AuthHandlerFn;
pub use producer::{CursorHandlerFn, WkWebViewProducer};
pub use ui_delegate::PermissionHandlerFn;
