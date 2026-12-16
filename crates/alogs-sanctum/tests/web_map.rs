//! The live map page answers a browser on this PC: the page, where you are, the map picture; refuses other names,
//! other methods. With a real layout (from the app's Assets, skipped without them).

use alogs_sanctum::engine::OverlayFrame;
use alogs_sanctum::layout_db::LayoutDb;
use alogs_sanctum::settings::Settings;
use alogs_sanctum::web_map::{self, WebMap};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

fn ask(port: u16, head: &str) -> (u16, Vec<u8>) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(head.as_bytes()).unwrap();
    let mut out = vec![];
    s.read_to_end(&mut out).unwrap();
    let end = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let status = String::from_utf8_lossy(&out[9..12]).parse().unwrap();
    (status, out[end + 4..].to_vec())
}

fn get(port: u16, path: &str) -> (u16, Vec<u8>) {
    ask(port, &format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"))
}

#[test]
fn the_page_shows_the_map_and_where_you_are() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: no Assets");
        return;
    }
    let dir = std::env::temp_dir().join(format!("sh-web-map-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    unsafe { std::env::set_var("SANCTUM_DIR", &dir) };
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let s = Settings { web_map_port: 47695, ..Default::default() };
    let web = WebMap::start(db.clone(), Arc::new(RwLock::new(s)));
    let t0 = Instant::now();
    let local = loop {
        if let Some(u) = web_map::urls().local {
            break u;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "no address");
        std::thread::sleep(Duration::from_millis(20));
    };
    let port: u16 = local.trim_start_matches("http://localhost:").trim_end_matches('/').parse().unwrap();
    assert!(web_map::urls().network.is_none(), "network off: this PC only");

    // before any Sanctum: waiting, no picture
    let (code, body) = get(port, "/state");
    assert_eq!(code, 200);
    let st: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(st["v"].is_null());
    assert_eq!(get(port, "/map.png").0, 404);

    let l = db.by_number(53).unwrap().clone();
    let me = l.orange().map(|o| (o.img[0], o.img[1])).unwrap();
    web.frame(&OverlayFrame { visible: true, layout: Some(53), player: Some(me), player_fresh: true, heading: Some(90.0), difficulty: Some("Hard".into()), ..Default::default() });
    let (code, body) = get(port, "/state");
    assert_eq!(code, 200);
    let st: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(st["live"], true);
    assert_eq!(st["heading"], 90.0);
    let (w, h) = (st["size"][0].as_f64().unwrap(), st["size"][1].as_f64().unwrap());
    assert!(w >= 64.0 && h >= 64.0 && w.max(h) <= 4096.0, "{w}x{h}");
    let (px, py) = (st["player"][0].as_f64().unwrap(), st["player"][1].as_f64().unwrap());
    assert!(px > 0.0 && px < w && py > 0.0 && py < h, "you are on the picture: {px},{py} in {w}x{h}");
    let (code, png) = get(port, &format!("/map.png?v={}", st["v"].as_str().unwrap()));
    assert_eq!(code, 200);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

    if let Some(secs) = std::env::var("WEB_MAP_HOLD").ok().and_then(|v| v.parse::<u64>().ok()) {
        // WEB_MAP_HOLD=<seconds>: keeps the page open at the address for a look, you walking in a circle
        eprintln!("open {local}");
        let t = Instant::now();
        while t.elapsed().as_secs() < secs {
            let a = t.elapsed().as_secs_f64();
            web.frame(&OverlayFrame { visible: true, layout: Some(53), player: Some((me.0 + 300.0 * a.cos() * 0.3, me.1 + 300.0 * a.sin() * 0.3)), player_fresh: true, heading: Some((a * 57.3 + 90.0) % 360.0), difficulty: Some("Hard".into()), ..Default::default() });
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    // the run ends: the last map stays, without you on it
    web.frame(&OverlayFrame { visible: true, status: "x".into(), ..Default::default() });
    let st: serde_json::Value = serde_json::from_slice(&get(port, "/state").1).unwrap();
    assert_eq!(st["live"], false);
    assert!(st["player"].is_null());
    assert!(!st["v"].is_null());

    let (code, page) = get(port, "/");
    assert_eq!(code, 200);
    let page = String::from_utf8(page).unwrap();
    assert!(page.contains("Follow me") && !page.contains("__WORDS__") && !page.contains("__LANG__"));
    assert_eq!(get(port, "/arrow.png").0, 200);

    // another name for this PC (a web page rebinding its own name) and other methods are refused
    assert_eq!(ask(port, &format!("GET /state HTTP/1.1\r\nHost: evil.example:{port}\r\n\r\n")).0, 403);
    assert_eq!(ask(port, &format!("POST /state HTTP/1.1\r\nHost: localhost:{port}\r\nContent-Length: 0\r\n\r\n")).0, 405);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hosts_codes_and_queries() {
    assert!(web_map::host_allowed(Some("localhost:47615")));
    assert!(web_map::host_allowed(Some("192.168.1.20:47615")));
    assert!(web_map::host_allowed(Some("[::1]:47615")));
    assert!(web_map::host_allowed(None));
    assert!(!web_map::host_allowed(Some("evil.example:47615")));
    assert!(!web_map::host_allowed(Some("localhost.evil.example")));
    assert_eq!(web_map::param("v=1&code=abc", "code").as_deref(), Some("abc"));
    assert_eq!(web_map::param("v=1", "code"), None);
    let (a, b) = (web_map::new_code(), web_map::new_code());
    assert_eq!(a.len(), 12);
    assert_ne!(a, b);
    assert!(a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
}
