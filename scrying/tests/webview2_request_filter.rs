#![cfg(target_os = "windows")]

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use scrying::webview2_composition_producer::{
    CompositionRoot, WebView2CompositionConfig, WebView2CompositionProducer,
};
use scrying::{Dx12FenceSynchronizer, HostWgpuContext, wgpu};
use scrying::{PageRequest, RequestDecision, RequestFilterFn, RequestKind};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const SIZE: PhysicalSize<u32> = PhysicalSize::new(320, 240);
const PATIENCE: Duration = Duration::from_secs(20);

const PAGE: &str = r#"<!doctype html><meta charset=utf-8><title>Page</title>
<script>
const seen = [];
const note = what => seen.push(what);
const answers = (name, address) =>
  fetch(address).then(answer => note(name + ' ' + answer.status), () => note(name + ' failed'));
addEventListener('message', event => note(event.data));
</script>
<link rel=stylesheet href="/ads/style.css" onload="note('style')">
<script src="/ads/script.js"></script>
<img src="/ads/picture.png" onload="note('picture')">
<img src="/kept.png" onload="note('kept')">
<img src="/hop.png" onload="note('hop')">
<iframe src="http://localhost:PORT/frame"></iframe>
<iframe src="http://localhost:PORT/ads/frame"></iframe>
<script>
answers('data', '/ads/data');
answers('shared data', 'http://localhost:PORT/data?from=elsewhere');
new Worker('/worker.js').onmessage = event => note('worker ' + event.data);
new SharedWorker('/shared.js').port.onmessage = event => note('shared worker ' + event.data);
navigator.serviceWorker.addEventListener('message', event => note('service worker ' + event.data));
navigator.serviceWorker.register('/service.js');
navigator.sendBeacon('/ads/beacon', 'x');
new WebSocket('ws://127.0.0.1:PORT/ads/socket');
</script>"#;

const FRAME: &str = r#"<!doctype html><script>parent.postMessage('frame', '*')</script>
<img src="/ads/in-frame.png" onload="parent.postMessage('frame picture', '*')">"#;

const WORKER: &str = "fetch('/ads/from-worker').then(answer => postMessage(answer.status))";

const SHARED: &str = "onconnect = event => fetch('/ads/from-shared-worker')\
    .then(answer => event.ports[0].postMessage(answer.status))";

const SERVICE: &str = "oninstall = event => event.waitUntil(fetch('/ads/from-service-worker')\
    .then(async answer => { for (const page of await clients.matchAll({includeUncontrolled: true}))\
    page.postMessage(answer.status) }))";

const PICTURE: &[u8] = &[
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0x21,
    0xf9, 4, 1, 0, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3b,
];

struct Site {
    port: u16,
    served: Arc<Mutex<BTreeSet<String>>>,
}

impl Site {
    fn open() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = Arc::new(Mutex::new(BTreeSet::new()));
        let log = served.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let log = log.clone();
                std::thread::spawn(move || answer(stream, port, &log));
            }
        });
        Self { port, served }
    }

    fn page(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn serves(&self, wanted: &[&str]) {
        let deadline = Instant::now() + PATIENCE;
        let ads = || {
            let served = self.served.lock().unwrap();
            let ads = served.iter().filter(|path| path.contains("/ads/"));
            ads.cloned().collect::<Vec<_>>()
        };
        while ads().len() < wanted.len() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(ads(), wanted);
        self.served.lock().unwrap().clear();
    }
}

fn answer(mut stream: TcpStream, port: u16, log: &Mutex<BTreeSet<String>>) -> Option<()> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let path = head.split(' ').nth(1)?.to_owned();
    log.lock().unwrap().insert(path.clone());
    let place = |text: &str| text.replace("PORT", &port.to_string()).into_bytes();
    let script = "text/javascript";
    let (status, kind, body) = match path.split('?').next()? {
        "/hop.png" => (
            "302 Found\r\nLocation: /ads/hopped.png",
            "text/plain",
            vec![],
        ),
        "/moved" => ("302 Found\r\nLocation: /ads/page", "text/plain", vec![]),
        "/page" | "/ads/page" => ("200 OK", "text/html", place(PAGE)),
        "/frame" => ("200 OK", "text/html", place(FRAME)),
        "/ads/frame" => {
            let body = "<script>parent.postMessage('ad frame', '*')</script>";
            ("200 OK", "text/html", place(body))
        },
        "/worker.js" => ("200 OK", script, place(WORKER)),
        "/shared.js" => ("200 OK", script, place(SHARED)),
        "/service.js" => ("200 OK", script, place(SERVICE)),
        "/ads/script.js" => ("200 OK", script, place("note('script')")),
        "/ads/style.css" => ("200 OK", "text/css", vec![]),
        path if path.ends_with(".png") => ("200 OK", "image/gif", PICTURE.to_vec()),
        _ => ("200 OK", "text/plain", b"plain".to_vec()),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(&body).ok()
}

fn open_view(folder: &std::path::Path) -> WebView2CompositionProducer {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        flags: wgpu::InstanceFlags::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        backend_options: wgpu::BackendOptions::default(),
        display: None,
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let device = pollster::block_on(adapter.request_device(&Default::default()));
    let (device, queue) = device.unwrap();
    let host = HostWgpuContext::new(device, queue);
    let fence = Arc::new(Dx12FenceSynchronizer::new(&host).unwrap());
    let config = WebView2CompositionConfig::new(SIZE, folder).with_dx12_fence_synchronizer(fence);
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
    let root = CompositionRoot::new_offscreen(SIZE).unwrap();
    unsafe { WebView2CompositionProducer::new_attached(&root, config) }.unwrap()
}

fn settles_on(view: &mut WebView2CompositionProducer, script: &str, wanted: &str) {
    let deadline = Instant::now() + PATIENCE;
    let mut last = String::new();
    while Instant::now() < deadline {
        let answer = view.execute_script_with_result(script, PATIENCE);
        last = answer.unwrap_or_else(|error| error.to_string());
        if last.trim_matches('"') == wanted {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("{script}\nwanted {wanted}\nfound  {last}");
}

fn put_to_the_host(asked: &Mutex<Vec<PageRequest>>) -> Vec<PageRequest> {
    std::mem::take(&mut *asked.lock().unwrap())
}

const EVERYTHING: &str = "ad frame,data 200,frame,frame picture,hop,kept,picture,script,\
                          shared data 200,shared worker 200,style,worker 200";

#[test]
#[ignore = "opens a WebView2 without a visible window; run it on a Windows desktop"]
fn every_request_is_put_to_the_host() {
    let site = Site::open();
    let folder = std::env::temp_dir().join(format!("scrying-filter-{}", std::process::id()));
    let mut view = open_view(&folder);
    let asked: Arc<Mutex<Vec<PageRequest>>> = Default::default();
    let log = asked.clone();
    let stopping: RequestFilterFn = Arc::new(move |request| {
        log.lock().unwrap().push(request.clone());
        match request.url.split_once("?from=") {
            Some((clean, _)) => RequestDecision::Redirect(clean.to_owned()),
            None if request.url.contains("/ads/") => RequestDecision::Block,
            None => RequestDecision::Allow,
        }
    });
    let log = asked.clone();
    let watching: RequestFilterFn = Arc::new(move |request| {
        log.lock().unwrap().push(request.clone());
        RequestDecision::Allow
    });
    let place = "location.pathname + location.search";
    let notes = "seen.sort().join(',')";

    view.set_request_filter(Some(stopping)).unwrap();
    view.load_url(&site.page("/page?from=elsewhere")).unwrap();
    settles_on(&mut view, place, "/page");
    settles_on(
        &mut view,
        notes,
        "data 403,frame,kept,service worker 403,shared data 200,shared worker 200,worker 403",
    );
    let first = put_to_the_host(&asked);
    for (address, kind, page) in [
        ("/page?from=elsewhere", RequestKind::Page, None),
        ("/page", RequestKind::Page, None),
        ("/ads/style.css", RequestKind::Style, Some("/page")),
        ("/ads/script.js", RequestKind::Script, Some("/page")),
        ("/ads/picture.png", RequestKind::Image, Some("/page")),
        ("/ads/hopped.png", RequestKind::Image, Some("/page")),
        ("/ads/data", RequestKind::Data, Some("/page")),
        ("/data", RequestKind::Data, Some("/page")),
        ("/ads/beacon", RequestKind::Ping, Some("/page")),
        ("/ads/from-worker", RequestKind::Data, Some("/page")),
        ("/ads/from-service-worker", RequestKind::Data, Some("/page")),
        ("/frame", RequestKind::Frame, Some("/page")),
        ("/ads/frame", RequestKind::Frame, Some("/page")),
        ("/ads/in-frame.png", RequestKind::Image, Some("/page")),
    ] {
        let request = first.iter().find(|request| request.url.ends_with(address));
        let request = request.unwrap_or_else(|| panic!("{address} was not put to the host"));
        assert_eq!(
            (request.kind, &request.page),
            (kind, &page.map(|page| site.page(page)))
        );
    }
    let framed = first
        .iter()
        .find(|request| request.url.ends_with("in-frame.png"));
    let frame = format!("http://localhost:{}/frame", site.port);
    assert_eq!(framed.unwrap().asker.as_ref(), Some(&frame));
    site.serves(&["/ads/from-shared-worker", "/ads/socket"]);

    view.load_url(&site.page("/moved")).unwrap();
    let pages = || {
        let asked = asked.lock().unwrap();
        let pages = asked
            .iter()
            .filter(|request| request.kind == RequestKind::Page);
        pages.map(|request| request.url.clone()).collect::<Vec<_>>()
    };
    let deadline = Instant::now() + PATIENCE;
    while pages().len() < 2 && Instant::now() < deadline {
        let _ = view.execute_script_with_result("0", PATIENCE);
    }
    settles_on(&mut view, place, "/page");
    assert_eq!(pages(), [site.page("/moved"), site.page("/ads/page")]);
    put_to_the_host(&asked);
    site.serves(&[]);

    view.set_request_filter(Some(watching)).unwrap();
    view.load_url(&site.page("/page?again")).unwrap();
    settles_on(&mut view, place, "/page?again");
    settles_on(&mut view, notes, EVERYTHING);
    let again = put_to_the_host(&asked);
    let elsewhere = again
        .iter()
        .filter(|request| request.kind != RequestKind::Page);
    let elsewhere = elsewhere.filter(|request| request.page != Some(site.page("/page?again")));
    assert_eq!(elsewhere.count(), 0);
    let every_ad = [
        "/ads/beacon",
        "/ads/data",
        "/ads/frame",
        "/ads/from-shared-worker",
        "/ads/from-worker",
        "/ads/hopped.png",
        "/ads/in-frame.png",
        "/ads/picture.png",
        "/ads/script.js",
        "/ads/socket",
        "/ads/style.css",
    ];
    site.serves(&every_ad);

    view.set_request_filter(None).unwrap();
    view.load_url(&site.page("/ads/page")).unwrap();
    settles_on(&mut view, place, "/ads/page");
    settles_on(&mut view, notes, EVERYTHING);
    assert_eq!(put_to_the_host(&asked), []);
    drop(view);
    let _ = std::fs::remove_dir_all(folder);
}
