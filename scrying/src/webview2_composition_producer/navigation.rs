use super::*;

impl WebView2CompositionProducer {
    pub fn navigate_to_string(&self, html: &str, timeout: Duration) -> Result<(), WebSurfaceError> {
        let (tx, rx) = mpsc::channel::<()>();
        let mut navigation_token = 0;
        let handler = NavigationCompletedEventHandler::create(Box::new(move |_sender, _args| {
            let _ = tx.send(());
            Ok(())
        }));

        unsafe {
            self.webview
                .add_NavigationCompleted(&handler, &mut navigation_token)
                .map_err(platform("add_NavigationCompleted"))?;
            let html = CoTaskMemPWSTR::from(html);
            self.webview
                .NavigateToString(*html.as_ref().as_pcwstr())
                .map_err(platform("NavigateToString"))?;
        }

        let result = pump_until(timeout, &rx);

        unsafe {
            let _ = self
                .webview
                .remove_NavigationCompleted(navigation_token)
                .map_err(webview2_com::Error::WindowsError);
        }

        result.map_err(|()| {
            WebSurfaceError::Platform(format!(
                "WebView2 navigation did not complete within {timeout:?}"
            ))
        })
    }

    pub fn wait_for_render_tick(&self, timeout: Duration) -> Result<(), WebSurfaceError> {
        let result = self.call_devtools_protocol_method_blocking(
            "Runtime.evaluate",
            r#"{"expression":"new Promise(resolve => { requestAnimationFrame(() => requestAnimationFrame(() => resolve('scrying:render-tick:present'))); })","awaitPromise":true,"returnByValue":true}"#,
            timeout,
        )?;
        validate_render_tick_result(&result)
    }

    pub fn navigate_to_url(&self, url: &str, timeout: Duration) -> Result<(), WebSurfaceError> {
        let (tx, rx) = mpsc::channel::<()>();
        let mut navigation_token = 0;
        let handler = NavigationCompletedEventHandler::create(Box::new(move |_sender, _args| {
            let _ = tx.send(());
            Ok(())
        }));

        unsafe {
            self.webview
                .add_NavigationCompleted(&handler, &mut navigation_token)
                .map_err(platform("add_NavigationCompleted (navigate_to_url)"))?;
            let url = CoTaskMemPWSTR::from(url);
            self.webview
                .Navigate(*url.as_ref().as_pcwstr())
                .map_err(platform("Navigate"))?;
        }

        let result = pump_until(timeout, &rx);

        unsafe {
            let _ = self
                .webview
                .remove_NavigationCompleted(navigation_token)
                .map_err(webview2_com::Error::WindowsError);
        }

        result.map_err(|()| {
            WebSurfaceError::Platform(format!(
                "WebView2 navigation did not complete within {timeout:?}"
            ))
        })
    }

    pub fn poll_navigation_event(&self) -> Option<NavigationEvent> {
        self.callbacks.pop_navigation()
    }

    pub fn post_web_message(&self, message: &str) -> Result<(), WebSurfaceError> {
        let message = CoTaskMemPWSTR::from(message);
        unsafe {
            self.webview
                .PostWebMessageAsString(*message.as_ref().as_pcwstr())
                .map_err(platform("PostWebMessageAsString"))
        }
    }

    pub fn call_devtools_protocol_method(
        &self,
        method: &str,
        params_json: &str,
    ) -> Result<(), WebSurfaceError> {
        let method = CoTaskMemPWSTR::from(method);
        let params = CoTaskMemPWSTR::from(params_json);
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
        unsafe {
            self.webview
                .CallDevToolsProtocolMethod(
                    *method.as_ref().as_pcwstr(),
                    *params.as_ref().as_pcwstr(),
                    &handler,
                )
                .map_err(platform("CallDevToolsProtocolMethod"))
        }
    }

    pub fn call_devtools_protocol_method_blocking(
        &self,
        method: &str,
        params_json: &str,
        timeout: Duration,
    ) -> Result<String, WebSurfaceError> {
        let method_name = method.to_string();
        let (tx, rx) = mpsc::channel::<Result<String, String>>();
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
            move |result: windows::core::Result<()>, json_result: String| {
                let payload = result
                    .map(|()| json_result)
                    .map_err(|error| error.message().to_string());
                let _ = tx.send(payload);
                Ok(())
            },
        ));

        let method = CoTaskMemPWSTR::from(method);
        let params = CoTaskMemPWSTR::from(params_json);
        unsafe {
            self.webview
                .CallDevToolsProtocolMethod(
                    *method.as_ref().as_pcwstr(),
                    *params.as_ref().as_pcwstr(),
                    &handler,
                )
                .map_err(platform("CallDevToolsProtocolMethod"))?;
        }

        let deadline = Instant::now() + timeout;
        loop {
            match rx.try_recv() {
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(error)) => return Err(WebSurfaceError::Platform(error)),
                Err(mpsc::TryRecvError::Empty) => {},
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err(WebSurfaceError::Platform(
                        "CallDevToolsProtocolMethod completion channel disconnected".into(),
                    ));
                },
            }
            if Instant::now() >= deadline {
                return Err(WebSurfaceError::Platform(format!(
                    "CallDevToolsProtocolMethod {method_name:?} did not complete within {timeout:?}"
                )));
            }
            pump_messages_for(Duration::from_millis(16));
        }
    }

    pub fn execute_script_with_result(
        &self,
        script: &str,
        timeout: Duration,
    ) -> Result<String, WebSurfaceError> {
        let (tx, rx) = mpsc::channel::<Result<String, String>>();
        let handler = ExecuteScriptCompletedHandler::create(Box::new(
            move |result: windows::core::Result<()>, json_result: String| {
                let payload = result
                    .map(|()| json_result)
                    .map_err(|error| error.message().to_string());
                let _ = tx.send(payload);
                Ok(())
            },
        ));

        let script = CoTaskMemPWSTR::from(script);
        unsafe {
            self.webview
                .ExecuteScript(*script.as_ref().as_pcwstr(), &handler)
                .map_err(platform("ExecuteScript"))?;
        }

        let deadline = Instant::now() + timeout;
        loop {
            match rx.try_recv() {
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(error)) => return Err(WebSurfaceError::Platform(error)),
                Err(mpsc::TryRecvError::Empty) => {},
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err(WebSurfaceError::Platform(
                        "ExecuteScript completion channel disconnected".into(),
                    ));
                },
            }
            if Instant::now() >= deadline {
                return Err(WebSurfaceError::Platform(format!(
                    "ExecuteScript did not complete within {timeout:?}"
                )));
            }
            pump_messages_for(Duration::from_millis(16));
        }
    }

    pub fn poll_web_message(&self) -> Option<String> {
        self.callbacks.pop_message()
    }

    pub fn poll_web_surface_event(&self) -> Option<WebSurfaceEvent> {
        self.callbacks.pop()
    }

    pub fn request_script_result(
        &self,
        id: WebRequestId,
        script: &str,
    ) -> Result<(), WebSurfaceError> {
        let event_queue = self.callbacks.clone();
        let settled = Arc::new(AtomicBool::new(false));
        let handler = ExecuteScriptCompletedHandler::create(Box::new({
            let settled = settled.clone();
            move |result: windows::core::Result<()>, json_result: String| {
                if settled.swap(true, Ordering::AcqRel) {
                    return Ok(());
                }
                let payload = result
                    .map(|()| json_result)
                    .map_err(|error| error.message().to_string());
                event_queue.push(WebSurfaceEvent::ScriptCompleted {
                    id,
                    result: payload,
                });
                Ok(())
            }
        }));
        let script = CoTaskMemPWSTR::from(script);
        unsafe {
            self.webview
                .ExecuteScript(*script.as_ref().as_pcwstr(), &handler)
                .map_err(platform("ExecuteScript"))
        }
    }

    pub fn reload(&self) -> Result<(), WebSurfaceError> {
        unsafe { self.webview.Reload() }.map_err(platform("Reload"))
    }

    pub fn stop(&self) -> Result<(), WebSurfaceError> {
        unsafe { self.webview.Stop() }.map_err(platform("Stop"))
    }

    pub fn go_back(&self) -> Result<bool, WebSurfaceError> {
        if !self.can_go_back() {
            return Ok(false);
        }
        unsafe { self.webview.GoBack() }.map_err(platform("GoBack"))?;
        Ok(true)
    }

    pub fn go_forward(&self) -> Result<bool, WebSurfaceError> {
        if !self.can_go_forward() {
            return Ok(false);
        }
        unsafe { self.webview.GoForward() }.map_err(platform("GoForward"))?;
        Ok(true)
    }

    pub fn can_go_back(&self) -> bool {
        let mut value = windows::core::BOOL::default();
        unsafe { self.webview.CanGoBack(&mut value) }
            .ok()
            .map(|()| value.as_bool())
            .unwrap_or(false)
    }

    pub fn can_go_forward(&self) -> bool {
        let mut value = windows::core::BOOL::default();
        unsafe { self.webview.CanGoForward(&mut value) }
            .ok()
            .map(|()| value.as_bool())
            .unwrap_or(false)
    }

    pub fn serialize_interaction_state(&self) -> Option<Vec<u8>> {
        None
    }

    pub fn restore_interaction_state(&mut self, _bytes: &[u8]) -> Result<(), WebSurfaceError> {
        Err(WebSurfaceError::Unsupported(
            "WebView2 exposes navigation history controls but no opaque tab interaction-state blob equivalent to WKWebView",
        ))
    }

    pub fn load_url(&self, url: &str) -> Result<(), WebSurfaceError> {
        let url = CoTaskMemPWSTR::from(url);
        unsafe { self.webview.Navigate(*url.as_ref().as_pcwstr()) }
            .map_err(platform("Navigate (load_url)"))
    }

    pub fn load_html(&self, html: &str) -> Result<(), WebSurfaceError> {
        let html = CoTaskMemPWSTR::from(html);
        unsafe { self.webview.NavigateToString(*html.as_ref().as_pcwstr()) }
            .map_err(platform("NavigateToString (load_html)"))
    }
}

pub(super) fn register_persistent_handlers(
    webview: &ICoreWebView2,
    callbacks: Callbacks,
    cookie_change_handler: Arc<Mutex<Option<WebView2CookieChangeHandlerFn>>>,
) -> Result<(i64, i64, i64, i64, i64, i64, i64), WebSurfaceError> {
    let queue = callbacks.clone();
    let nav_starting_handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut uri = PWSTR::null();
            if unsafe { args.Uri(&mut uri) }.is_ok() {
                let url = unsafe { consume_pwstr(uri) };
                queue.navigation_pair(
                    NavigationEvent::TextInputBlurred,
                    NavigationEvent::Starting { url },
                );
            }
        }
        Ok(())
    }));
    let mut nav_starting_token = 0i64;
    unsafe {
        webview
            .add_NavigationStarting(&nav_starting_handler, &mut nav_starting_token)
            .map_err(platform("add_NavigationStarting"))?;
    }

    let queue = callbacks.clone();
    let webview_for_handler = webview.clone();
    let nav_completed_handler =
        NavigationCompletedEventHandler::create(Box::new(move |_, args| {
            let success = args
                .as_ref()
                .and_then(|a| {
                    let mut b = windows::core::BOOL::default();
                    unsafe { a.IsSuccess(&mut b) }.ok().map(|()| b.as_bool())
                })
                .unwrap_or(false);
            let mut source = PWSTR::null();
            let url = if unsafe { webview_for_handler.Source(&mut source) }.is_ok() {
                unsafe { consume_pwstr(source) }
            } else {
                String::new()
            };
            queue.navigation(NavigationEvent::Completed { url, success });
            Ok(())
        }));
    let mut nav_completed_token = 0i64;
    unsafe {
        webview
            .add_NavigationCompleted(&nav_completed_handler, &mut nav_completed_token)
            .map_err(platform("add_NavigationCompleted (persistent)"))?;
    }

    let queue = callbacks.clone();
    let source_changed_handler = SourceChangedEventHandler::create(Box::new(move |sender, _| {
        let Some(webview) = sender else { return Ok(()) };
        let mut source = PWSTR::null();
        let url = if unsafe { webview.Source(&mut source) }.is_ok() {
            unsafe { consume_pwstr(source) }
        } else {
            String::new()
        };
        queue.navigation(NavigationEvent::AddressChanged { url });
        Ok(())
    }));
    let mut source_changed_token = 0i64;
    unsafe {
        webview
            .add_SourceChanged(&source_changed_handler, &mut source_changed_token)
            .map_err(platform("add_SourceChanged"))?;
    }

    let queue = callbacks.clone();
    let title_changed_handler =
        DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
            let Some(webview) = sender else { return Ok(()) };
            let mut title = PWSTR::null();
            let title = if unsafe { webview.DocumentTitle(&mut title) }.is_ok() {
                unsafe { consume_pwstr(title) }
            } else {
                String::new()
            };
            queue.navigation(NavigationEvent::TitleChanged { title });
            Ok(())
        }));
    let mut title_changed_token = 0i64;
    unsafe {
        webview
            .add_DocumentTitleChanged(&title_changed_handler, &mut title_changed_token)
            .map_err(platform("add_DocumentTitleChanged"))?;
    }

    let queue = callbacks.clone();
    let new_window_handler = NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut uri = PWSTR::null();
            if unsafe { args.Uri(&mut uri) }.is_ok() {
                let url = unsafe { consume_pwstr(uri) };
                queue.navigation(NavigationEvent::NewWindowRequested { url });
            }
            unsafe { args.SetHandled(true)? };
        }
        Ok(())
    }));
    let mut new_window_requested_token = 0i64;
    unsafe {
        webview
            .add_NewWindowRequested(&new_window_handler, &mut new_window_requested_token)
            .map_err(platform("add_NewWindowRequested"))?;
    }

    let queue = callbacks.clone();
    let process_failed_handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND(0);
            if unsafe { args.ProcessFailedKind(&mut kind) }.is_ok()
                && is_content_process_failure(kind)
            {
                queue.navigation_pair(
                    NavigationEvent::TextInputBlurred,
                    NavigationEvent::ContentProcessTerminated,
                );
            }
        }
        Ok(())
    }));
    let mut process_failed_token = 0i64;
    unsafe {
        webview
            .add_ProcessFailed(&process_failed_handler, &mut process_failed_token)
            .map_err(platform("add_ProcessFailed"))?;
    }

    let queue = callbacks;
    let cookie_handler = cookie_change_handler;
    let web_message_handler = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut message = PWSTR::null();
            if unsafe { args.TryGetWebMessageAsString(&mut message) }.is_ok() {
                let s = unsafe { consume_pwstr(message) };
                if s == COOKIE_CHANGE_BRIDGE_MESSAGE {
                    if let Ok(slot) = cookie_handler.lock()
                        && let Some(handler) = slot.as_ref()
                    {
                        handler();
                    }
                    return Ok(());
                }
                if let Some(event) = browser::parse_context_menu_bridge_message(&s) {
                    queue.navigation(event);
                    return Ok(());
                }
                if let Some(event) = browser::parse_drop_detected_bridge_message(&s) {
                    queue.navigation(event);
                    return Ok(());
                }
                if let Some(event) = browser::parse_media_capture_bridge_message(&s) {
                    queue.navigation(event);
                    return Ok(());
                }
                if let Some(event) = browser::parse_text_input_bridge_message(&s) {
                    queue.navigation(event);
                    return Ok(());
                }
                queue.push(WebSurfaceEvent::WebMessage(s));
            }
        }
        Ok(())
    }));
    let mut web_message_token = 0i64;
    unsafe {
        webview
            .add_WebMessageReceived(&web_message_handler, &mut web_message_token)
            .map_err(platform("add_WebMessageReceived"))?;
    }

    Ok((
        nav_starting_token,
        nav_completed_token,
        source_changed_token,
        title_changed_token,
        new_window_requested_token,
        process_failed_token,
        web_message_token,
    ))
}

fn validate_render_tick_result(json: &str) -> Result<(), WebSurfaceError> {
    let reply: serde_json::Value = serde_json::from_str(json).map_err(|_| {
        WebSurfaceError::Platform("WebView2 render tick evaluation returned malformed JSON".into())
    })?;
    if reply.get("exceptionDetails").is_some() {
        return Err(WebSurfaceError::Platform(
            "WebView2 render tick evaluation reported exceptionDetails".into(),
        ));
    }
    let result = &reply["result"];
    if result["type"].as_str() == Some("string")
        && result["value"].as_str() == Some("scrying:render-tick:present")
    {
        Ok(())
    } else {
        Err(WebSurfaceError::Platform(
            "WebView2 render tick evaluation did not resolve the expected string sentinel".into(),
        ))
    }
}

fn is_content_process_failure(kind: COREWEBVIEW2_PROCESS_FAILED_KIND) -> bool {
    matches!(
        kind,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
            | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE
            | COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED
            | COREWEBVIEW2_PROCESS_FAILED_KIND_UNKNOWN_PROCESS_EXITED
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_tick_requires_resolved_string_sentinel() {
        assert!(validate_render_tick_result(
            "{\n  \"result\": {\"type\": \"string\", \"value\": \"scrying:render-tick:present\"}\n}"
        ).is_ok());
        assert!(validate_render_tick_result(
            r#"{"result":{"value":"scrying:render-tick:present","description":"resolved","type":"string"}}"#
        ).is_ok());
        for rejected in [
            r#"{"result":{"type":"object","subtype":"promise","objectId":"pending"}}"#,
            r#"{"result":{"type":"undefined"}}"#,
            r#"{"result":{"type":"string","value":"present"}}"#,
            r#"{"result":{"type":"string","value":"scrying:render-tick:pre sent"}}"#,
            r#"{"result":{"type":"string","value":"scrying:render-tick:present"},"exceptionDetails":{"text":"Uncaught"}}"#,
            r#"{"exceptionDetails":{"text":"Promise rejected"}}"#,
            r#"{"result":{"type":"string","value":"scrying:render-tick:present"},"exceptionDetails":null}"#,
            r#"{"result":{"type":"string","value":true}}"#,
            r#"{"result":{"value":"scrying:render-tick:present"}}"#,
            r#"{"result":{"type":"string","value":"scrying:render-tick:present"}"#,
            "null",
            "[]",
            "",
        ] {
            assert!(
                validate_render_tick_result(rejected).is_err(),
                "accepted {rejected}"
            );
        }
    }
}
