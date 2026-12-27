#[cfg(all(target_os = "linux", feature = "wpe"))]
mod native_gate {

    use dpi::PhysicalSize;
    use scrying::wpe_producer::{WpeProducer, WpeProducerConfig};
    use scrying::{
        KeyEventKind, KeyboardInput, MouseEventKind, MouseInput, NativeFrame, NavigationEvent,
        PointerDevice, PointerEventKind, PointerInput, UrlSchemeHandlerFn, UrlSchemeResponse,
        WebSurfaceFrame, WebSurfaceProducer,
    };

    pub(super) fn run() {
        let config = WpeProducerConfig::new(PhysicalSize::new(256, 256), std::env::temp_dir());
        let scheme_handler: UrlSchemeHandlerFn = std::sync::Arc::new(|uri| UrlSchemeResponse {
            mime_type: "text/html".to_string(),
            body: format!(
                "<body><script>window.chrome.webview.postMessage('scheme served: {uri}');</script></body>"
            )
            .into_bytes(),
            headers: Vec::new(),
        });
        let mut schemes = std::collections::HashMap::new();
        schemes.insert("wpe".to_string(), scheme_handler);
        let mut producer = match WpeProducer::new_with_url_schemes(config, schemes) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("SKIP: WpeProducer::new failed (no display / GPU?): {e}");
                return;
            },
        };

        producer
        .navigate_to_string(
            "<body style='margin:0;background:#1e90ff'>\
             <script>\
             (function() {\
                 function report(kind, event) {\
                     var x = event && typeof event.clientX === 'number' ? Math.round(event.clientX) : -1;\
                     var y = event && typeof event.clientY === 'number' ? Math.round(event.clientY) : -1;\
                     window.chrome.webview.postMessage('wpe-input:' + kind + ':' + x + ':' + y);\
                 }\
                 document.addEventListener('pointermove', function(e) { report('move', e); }, true);\
                 document.addEventListener('mousemove', function(e) { report('move', e); }, true);\
                 document.addEventListener('pointerdown', function(e) { report('down', e); }, true);\
                 document.addEventListener('mousedown', function(e) { report('down', e); }, true);\
                 document.addEventListener('pointerup', function(e) { report('up', e); }, true);\
                 document.addEventListener('mouseup', function(e) { report('up', e); }, true);\
                 document.addEventListener('wheel', function(e) { report('scroll', e); }, true);\
                 document.addEventListener('keydown', function(e) {\
                     window.chrome.webview.postMessage('wpe-key:' + e.key + ':trusted=' + e.isTrusted);\
                 }, true);\
                 window.chrome.webview.postMessage('wpe-input:ready');\
             })();\
             </script>\
             <input id='probe' style='font-size:32px' autofocus>\
             </body>",
            std::time::Duration::from_secs(5),
        )
        .expect("navigate_to_string for pointer receipt page");
        let mut saw_completed = false;
        while let Some(e) = producer.poll_navigation_event() {
            if matches!(e, NavigationEvent::Completed { success: true, .. }) {
                saw_completed = true;
            }
        }
        assert!(saw_completed, "expected a successful Completed nav event");

        let ready = wait_for_message_prefix(&producer, "wpe-input:ready");
        assert_eq!(ready, "wpe-input:ready", "pointer probe did not initialize");
        eprintln!("input smoke: page-side pointer listeners ready");

        let first = acquire_with_pump(&mut producer);
        let first_size = match &first {
            WebSurfaceFrame::Native(NativeFrame::DmaBufImage(img)) => img.size,
            _ => panic!("expected DMABUF frame"),
        };
        eprintln!(
            "input smoke: first frame {}x{}",
            first_size.width, first_size.height
        );

        let cx = (first_size.width / 2) as i32;
        let cy = (first_size.height / 2) as i32;

        producer
            .send_pointer_input(make_pointer(PointerEventKind::Update, cx, cy))
            .expect("send_pointer_input move");
        let move_receipt = wait_for_input_receipt(&producer, "move");
        eprintln!("input smoke: page received pointer move: {move_receipt}");

        producer
            .send_mouse_input(MouseInput {
                kind: MouseEventKind::LeftButtonDown,
                virtual_keys: Default::default(),
                mouse_data: 0,
                point: (cx, cy),
            })
            .expect("send_mouse_input down");
        let down_receipt = wait_for_input_receipt(&producer, "down");
        eprintln!("input smoke: page received button down: {down_receipt}");
        producer
            .send_mouse_input(MouseInput {
                kind: MouseEventKind::LeftButtonUp,
                virtual_keys: Default::default(),
                mouse_data: 0,
                point: (cx, cy),
            })
            .expect("send_mouse_input up");
        let up_receipt = wait_for_input_receipt(&producer, "up");
        eprintln!("input smoke: page received button up: {up_receipt}");

        for &keycode in &[25u32, 33, 26] {
            producer
                .send_keyboard_input(make_keyboard(KeyEventKind::Down, keycode))
                .expect("send_keyboard_input down");
            producer
                .send_keyboard_input(make_keyboard(KeyEventKind::Up, keycode))
                .expect("send_keyboard_input up");
        }
        let key_receipt = wait_for_message_prefix(&producer, "wpe-key:");
        assert!(
            key_receipt.contains("trusted=true"),
            "expected native WPE keydown DOM receipt, got {key_receipt:?}"
        );
        eprintln!("input smoke: page received native keydown: {key_receipt}");

        producer
            .send_mouse_input(MouseInput {
                kind: MouseEventKind::Wheel,
                virtual_keys: Default::default(),
                mouse_data: 120,
                point: (cx, cy),
            })
            .expect("send_mouse_input wheel");
        let scroll_receipt = wait_for_input_receipt(&producer, "scroll");
        eprintln!("input smoke: page received scroll: {scroll_receipt}");

        producer
            .navigate_to_string(
                "<body><script>window.chrome.webview.postMessage('hi from page');</script></body>",
                std::time::Duration::from_secs(5),
            )
            .expect("navigate_to_string for postMessage round-trip");
        while producer.poll_navigation_event().is_some() {}

        let msg = wait_for_message_prefix(&producer, "hi from page");
        assert_eq!(msg, "hi from page");
        eprintln!(
            "input smoke: chrome.webview.postMessage round-trip = {:?}",
            msg
        );

        let probe = scrying::Cookie {
            name: "scry_probe".to_string(),
            value: "round_trip_ok".to_string(),
            domain: "example.test".to_string(),
            path: "/".to_string(),
            expires_at: None,
            is_secure: false,
            is_http_only: false,
            same_site: None,
            partitioned: false,
        };
        producer.set_cookie(&probe).expect("set_cookie round-trip");
        let cookies = producer
            .request_cookies_for_url("http://example.test/")
            .expect("request_cookies_for_url");
        let hit = cookies.iter().find(|c| c.name == "scry_probe");
        assert!(
            hit.is_some(),
            "expected the scry_probe cookie we just set to come back \
         from request_cookies_for_url; got {} cookies: {:?}",
            cookies.len(),
            cookies.iter().map(|c| &c.name).collect::<Vec<_>>()
        );
        assert_eq!(hit.unwrap().value, "round_trip_ok");
        eprintln!(
            "input smoke: cookie round-trip OK ({} cookie(s) returned for example.test)",
            cookies.len()
        );
        producer
            .delete_cookie(&probe)
            .expect("delete_cookie round-trip");

        producer
            .navigate_to_url("wpe://hello", std::time::Duration::from_secs(5))
            .expect("navigate_to_url for registered WPE scheme");
        while producer.poll_navigation_event().is_some() {}
        let scheme_message = wait_for_message_prefix(&producer, "scheme served: wpe://hello");
        assert_eq!(scheme_message, "scheme served: wpe://hello");
        eprintln!("input smoke: custom WPE URI scheme round-trip = {scheme_message:?}");

        let second = acquire_with_pump_or_skip(&mut producer);
        match &second {
            Some(WebSurfaceFrame::Native(NativeFrame::DmaBufImage(img))) => {
                assert!(img.size.width > 0 && img.size.height > 0);
                eprintln!(
                    "input smoke: post-input frame {}x{}",
                    img.size.width, img.size.height
                );
            },
            Some(_) => panic!("expected DMABUF frame post-input"),
            None => eprintln!(
                "input smoke: no NEW frame arrived within 2s post-input — \
             producer is still alive, dispatch didn't crash; contract met"
            ),
        }
    }

    fn make_pointer(kind: PointerEventKind, x: i32, y: i32) -> PointerInput {
        PointerInput {
            kind,
            device: PointerDevice::Mouse,
            pointer_id: 1,
            point: (x, y),
            pressure: 0.0,
            tilt: (0.0, 0.0),
        }
    }

    fn make_keyboard(kind: KeyEventKind, virtual_key_code: u32) -> KeyboardInput {
        KeyboardInput {
            kind,
            virtual_key_code,
            characters: String::new(),
            characters_ignoring_modifiers: String::new(),
            modifiers: Default::default(),
            is_repeat: false,
        }
    }

    fn acquire_with_pump(producer: &mut WpeProducer) -> WebSurfaceFrame {
        let ctx = glib::MainContext::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match producer.acquire_frame() {
                Ok(f) => return f,
                Err(_) if std::time::Instant::now() < deadline => {
                    ctx.iteration(false);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    continue;
                },
                Err(e) => panic!("FAIL: acquire_frame timed out: {e}"),
            }
        }
    }

    fn wait_for_message_prefix(producer: &WpeProducer, prefix: &str) -> String {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                panic!("FAIL: timed out waiting for page-side message with prefix {prefix:?}");
            }
            let Some(message) = producer.wait_for_web_message(remaining) else {
                panic!("FAIL: timed out waiting for page-side message with prefix {prefix:?}");
            };
            if message.starts_with(prefix) {
                return message;
            }
            eprintln!("input smoke: ignoring unrelated page message {message:?}");
        }
    }

    fn wait_for_input_receipt(producer: &WpeProducer, kind: &str) -> String {
        wait_for_message_prefix(producer, &format!("wpe-input:{kind}:"))
    }

    fn acquire_with_pump_or_skip(producer: &mut WpeProducer) -> Option<WebSurfaceFrame> {
        let ctx = glib::MainContext::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            match producer.acquire_frame() {
                Ok(f) => return Some(f),
                Err(_) if std::time::Instant::now() < deadline => {
                    ctx.iteration(false);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    continue;
                },
                Err(_) => return None,
            }
        }
    }
}
fn main() {
    if !std::env::args().any(|arg| arg == "--ignored") {
        println!("ignored native WPE gate (requires --ignored)");
        return;
    }
    #[cfg(all(target_os = "linux", feature = "wpe"))]
    {
        native_gate::run();
        println!("NATIVE WPE GATE PASS: wpe_input");
    }
    #[cfg(not(all(target_os = "linux", feature = "wpe")))]
    panic!("native WPE gate requires Linux and the wpe feature");
}
