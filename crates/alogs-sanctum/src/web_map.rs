//! The live map page: the Sanctum's whole map in any browser, on this PC (another monitor) or, with the network
//! switch on, another device on the same network. A small web server on its own thread, using std only:
//!
//! - `/` the page (web_map.html): zoom, pan, fit and follow, all in the browser.
//! - `/map.png` the map as the overlay draws it (art, rooms, the markers of the layers that are on), at its art's size
//!   (at most 4096 px on its long side), drawn again only when the layout, the floor or those settings change.
//! - `/state` where you are on that picture, your heading, the layout's name, about 10 times a second per open page.
//! - `/arrow.png` the player arrow from the assets.
//!
//! Nothing is drawn or read while no page is open: the server only waits. This PC (loopback) always may look; other
//! devices only while `WebMapNetwork` is on and with `?code=<WebMapCode>` in the address. A Host that is a name other
//! than localhost is refused (a web page can't rebind its own name to this PC to read it).

use crate::engine::OverlayFrame;
use crate::layout_db::LayoutDb;
use crate::overlay::canvas::Canvas;
use crate::overlay::view::{self, OverlayView, WEB_FILL};
use crate::settings::Settings;
use crate::{lang, log};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("web_map.html");
/// The picture's long side at most (px).
pub const MAX_SIDE: f64 = 4096.0;
/// Pages served at once at most (each open page asks one thing at a time).
const MAX_OPEN: usize = 24;
pub const DEFAULT_PORT: i64 = 47615;

/// The page's addresses, for aLogs' Sanctum Helper page (hosted status.json `webMap`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Urls {
    pub local: Option<String>,
    pub network: Option<String>,
}

static URLS: Mutex<Option<Urls>> = Mutex::new(None);

pub fn urls() -> Urls {
    URLS.lock().unwrap().clone().unwrap_or_default()
}

pub fn urls_json() -> Value {
    let u = urls();
    json!({"local": u.local, "network": u.network})
}

struct Picture {
    key: String,
    png: Arc<Vec<u8>>,
    size: (u32, u32),
    /// Image px to picture px: (scale, tx, ty).
    fit: (f64, f64, f64),
}

pub struct WebMap {
    db: Arc<LayoutDb>,
    settings: Arc<RwLock<Settings>>,
    frame: Mutex<OverlayFrame>,
    /// The last layout and floor seen: the page keeps showing it after the run.
    shown: Mutex<Option<(i64, usize)>>,
    picture: Mutex<Option<Picture>>,
    open: AtomicUsize,
}

impl WebMap {
    /// Starts the server's thread.
    pub fn start(db: Arc<LayoutDb>, settings: Arc<RwLock<Settings>>) -> Arc<WebMap> {
        let w = Arc::new(WebMap { db, settings, frame: Mutex::new(OverlayFrame::default()), shown: Mutex::new(None), picture: Mutex::new(None), open: AtomicUsize::new(0) });
        let me = w.clone();
        let _ = std::thread::Builder::new().name("web-map".into()).spawn(move || me.listen());
        w
    }

    /// The overlay's newest frame (main loop).
    pub fn frame(&self, f: &OverlayFrame) {
        *self.frame.lock().unwrap() = f.clone();
    }

    /// With the network switch on and no code yet, makes one and saves it (main loop).
    pub fn ensure_code(&self) {
        let needs = {
            let s = self.settings.read().unwrap();
            s.web_map_network && s.web_map_code.trim().is_empty()
        };
        if needs {
            let mut s = self.settings.write().unwrap();
            s.web_map_code = new_code();
            s.save();
            log::write("live map: made the code for other devices");
        }
    }

    fn listen(self: Arc<Self>) {
        let mut bound: Option<(TcpListener, bool, i64, u16)> = None;
        let mut failed: Option<(bool, i64, Instant)> = None;
        let mut lan: (Option<IpAddr>, Instant) = (None, Instant::now() - Duration::from_secs(3600));
        loop {
            let (network, port, code) = {
                let s = self.settings.read().unwrap();
                (s.web_map_network, s.web_map_port, s.web_map_code.trim().to_string())
            };
            let port = if (1024..=65525).contains(&port) { port } else { DEFAULT_PORT };
            let want_new = bound.as_ref().is_none_or(|b| b.1 != network || b.2 != port);
            let retry = failed.is_none_or(|f| f.0 != network || f.1 != port || f.2.elapsed() > Duration::from_secs(30));
            if want_new && retry {
                bound = None;
                match bind(network, port) {
                    Some((l, at)) => {
                        log::write(&format!("live map: serving on port {at}{}", if network { " (this PC and the network)" } else { " (this PC only)" }));
                        bound = Some((l, network, port, at));
                        failed = None;
                        lan.1 = Instant::now() - Duration::from_secs(3600);
                    }
                    None => {
                        log::write(&format!("live map: no free port from {port} to {}", port + 9));
                        failed = Some((network, port, Instant::now()));
                        *URLS.lock().unwrap() = Some(Urls::default());
                    }
                }
            }
            if let Some((_, net, _, at)) = &bound {
                if lan.1.elapsed() > Duration::from_secs(30) {
                    lan = (if *net { lan_address() } else { None }, Instant::now());
                }
                let urls = Urls {
                    local: Some(format!("http://localhost:{at}/")),
                    network: if *net && !code.is_empty() { lan.0.map(|ip| format!("http://{ip}:{at}/?code={code}")) } else { None },
                };
                let mut u = URLS.lock().unwrap();
                if u.as_ref() != Some(&urls) {
                    *u = Some(urls);
                }
            }
            match bound.as_ref().map(|b| b.0.accept()) {
                Some(Ok((stream, peer))) => {
                    if self.open.load(Ordering::Relaxed) < MAX_OPEN {
                        self.open.fetch_add(1, Ordering::Relaxed);
                        let me = self.clone();
                        let spawned = std::thread::Builder::new().name("web-map-ask".into()).spawn(move || {
                            me.answer(stream, peer);
                            me.open.fetch_sub(1, Ordering::Relaxed);
                        });
                        if spawned.is_err() {
                            self.open.fetch_sub(1, Ordering::Relaxed);
                        }
                    }
                }
                _ => std::thread::sleep(Duration::from_millis(if bound.is_some() { 50 } else { 1000 })),
            }
        }
    }

    fn answer(&self, mut s: TcpStream, peer: SocketAddr) {
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
        let mut buf = Vec::with_capacity(1024);
        let mut chunk = [0u8; 1024];
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
            if buf.len() > 8192 {
                return;
            }
        }
        let head = String::from_utf8_lossy(&buf).to_string();
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or("").split(' ');
        let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or("/"));
        let host = lines.find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("host")).map(|(_, v)| v.trim().to_string()));
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let head_only = method == "HEAD";
        if method != "GET" && !head_only {
            return reply(&mut s, 405, "text/plain; charset=utf-8", "no-store", b"GET only", head_only);
        }
        if !host_allowed(host.as_deref()) {
            return reply(&mut s, 403, "text/plain; charset=utf-8", "no-store", b"Open it by its address (localhost or the PC's IP address).", head_only);
        }
        if !peer.ip().is_loopback() {
            let ok = {
                let st = self.settings.read().unwrap();
                let code = st.web_map_code.trim();
                st.web_map_network && !code.is_empty() && param(query, "code").as_deref() == Some(code)
            };
            if !ok {
                return reply(&mut s, 403, "text/plain; charset=utf-8", "no-store", b"This live map needs the address shown in aLogs (with its code).", head_only);
            }
        }
        match path {
            "/" | "/index.html" => {
                let page = page_text();
                reply(&mut s, 200, "text/html; charset=utf-8", "no-store", page.as_bytes(), head_only)
            }
            "/state" => {
                let body = self.state().to_string();
                reply(&mut s, 200, "application/json", "no-store", body.as_bytes(), head_only)
            }
            "/map.png" => {
                let png = self.picture.lock().unwrap().as_ref().map(|p| p.png.clone());
                match png {
                    Some(png) => reply(&mut s, 200, "image/png", "private, max-age=86400", &png, head_only),
                    None => reply(&mut s, 404, "text/plain; charset=utf-8", "no-store", b"no map yet", head_only),
                }
            }
            "/arrow.png" => match std::fs::read(self.db.root.join("icons").join("player_arrow.png")) {
                Ok(b) => reply(&mut s, 200, "image/png", "private, max-age=3600", &b, head_only),
                Err(_) => reply(&mut s, 404, "text/plain; charset=utf-8", "no-store", b"no arrow", head_only),
            },
            _ => reply(&mut s, 404, "text/plain; charset=utf-8", "no-store", b"not here", head_only),
        }
    }

    /// What the page shows now.
    fn state(&self) -> Value {
        let f = self.frame.lock().unwrap().clone();
        let now = f.pose.as_ref().map(|p| p.layout).or(f.layout).filter(|n| self.db.by_number(*n).is_some());
        let shown = {
            let mut sh = self.shown.lock().unwrap();
            if let Some(n) = now {
                *sh = Some((n, f.floor));
            }
            *sh
        };
        let Some((n, floor)) = shown else {
            return json!({"v": null, "live": false, "status": f.status});
        };
        let Some(l) = self.db.by_number(n).cloned() else {
            return json!({"v": null, "live": false, "status": f.status});
        };
        let (key, size, fit) = {
            let s = self.settings.read().unwrap().clone();
            // (the run's difficulty, where this map has a spot that is only one on some difficulties)
            let difficulty = l.marks_difficulty(f.difficulty.as_deref());
            let key = picture_key(n, floor, &s, difficulty);
            let mut pic = self.picture.lock().unwrap();
            if pic.as_ref().is_none_or(|p| p.key != key) {
                let t0 = Instant::now();
                *pic = draw(&self.db, &s, &l, floor, difficulty, key.clone());
                if let Some(p) = pic.as_ref() {
                    log::write(&format!("live map: drew Sanctum {n} floor {floor} at {}x{} in {} ms", p.size.0, p.size.1, t0.elapsed().as_millis()));
                }
            }
            match pic.as_ref() {
                Some(p) => (p.key.clone(), p.size, p.fit),
                None => return json!({"v": null, "live": false, "status": f.status}),
            }
        };
        let live = now == Some(n);
        let show_player = self.settings.read().unwrap().show_player;
        let player = if live && show_player { f.player.map(|p| [p.0 * fit.0 + fit.1, p.1 * fit.0 + fit.2]) } else { None };
        json!({
            "v": key,
            "size": [size.0, size.1],
            "live": live,
            "title": l.display_title(),
            "difficulty": f.difficulty.as_deref().filter(|_| live).map(|d| lang::difficulty(Some(d))),
            "status": f.status,
            "player": player,
            "heading": if live { f.heading } else { None },
            "fresh": f.player_fresh,
        })
    }
}

/// The page with its words in the app's language.
fn page_text() -> String {
    let words = json!({
        "title": lang::t("Sanctum Helper live map"),
        "zoomIn": lang::t("Zoom in"),
        "zoomOut": lang::t("Zoom out"),
        "fit": lang::t("Fit"),
        "follow": lang::t("Follow me"),
        "waiting": lang::t("Waiting for a Sanctum…"),
        "notLive": lang::t("Not in a Sanctum: this is the last map"),
        "offline": lang::t("Sanctum Helper isn't running"),
    });
    PAGE.replace("__LANG__", &lang::code().replace('_', "-")).replace("__TITLE__", &html_escape(&lang::t("Sanctum Helper live map"))).replace("__WORDS__", &words.to_string().replace('<', "\\u003c"))
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Changes whenever the picture would: the layout, floor, the settings and language it's drawn with, and the
/// difficulty where the layout's marks go by it.
fn picture_key(n: i64, floor: usize, s: &Settings, difficulty: Option<&str>) -> String {
    let basis = json!([s.layers, s.show_labels, s.marker_scale, s.show_map_image, lang::code(), difficulty]).to_string();
    let mut h: u64 = 0xcbf29ce484222325;
    for b in basis.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
    format!("{n}-{floor}-{h:016x}")
}

/// The picture: the map as the overlay's full map draws it, art size (at most MAX_SIDE), no legend, no player.
fn draw(db: &Arc<LayoutDb>, s: &Settings, l: &crate::layout_db::Layout, floor: usize, difficulty: Option<&str>, key: String) -> Option<Picture> {
    let occ = view::occupied(l)?;
    let (bw, bh) = (occ.2 - occ.0, occ.3 - occ.1);
    if bw <= 0.0 || bh <= 0.0 {
        return None;
    }
    let scale = (MAX_SIDE * WEB_FILL / bw.max(bh)).min(1.0);
    let (w, h) = ((bw * scale / WEB_FILL).ceil().max(64.0), (bh * scale / WEB_FILL).ceil().max(64.0));
    let mut v = OverlayView::new(db.clone());
    v.preview = true;
    v.web = true;
    // markers and labels as large against the map as on a big screen
    v.preview_ui = (w.max(h) / 1600.0).max(1.0);
    let f = OverlayFrame { client: (0, 0, w as i32, h as i32), visible: true, layout: Some(l.number), floor, difficulty: difficulty.map(str::to_string), ..Default::default() };
    let mut cv = Canvas::new(w as u32, h as u32)?;
    v.render(&mut cv, s, &f, None, None, None);
    let png = cv.finish().encode_png().ok()?;
    Some(Picture { key, png: Arc::new(png), size: (w as u32, h as u32), fit: view::fit_map(occ, w, h, WEB_FILL) })
}

/// Listens on the port (or the next free of the 10 from it): this PC only, or every network with `network`.
fn bind(network: bool, port: i64) -> Option<(TcpListener, u16)> {
    let ip = if network { IpAddr::V4(Ipv4Addr::UNSPECIFIED) } else { IpAddr::V4(Ipv4Addr::LOCALHOST) };
    (port..port + 10).find_map(|p| {
        let p = u16::try_from(p).ok()?;
        let l = TcpListener::bind((ip, p)).ok()?;
        l.set_nonblocking(true).ok()?;
        Some((l, p))
    })
}

/// This PC's address on its network: the one the system would send from (a UDP "connect" picks the route; nothing is
/// sent).
fn lan_address() -> Option<IpAddr> {
    let u = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    u.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = u.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

/// localhost, an IP address, or nothing (HTTP/1.0); never another name.
pub fn host_allowed(host: Option<&str>) -> bool {
    let Some(h) = host else { return true };
    let name = if let Some(rest) = h.strip_prefix('[') { rest.split(']').next().unwrap_or("") } else { h.rsplit_once(':').map_or(h, |(n, p)| if p.chars().all(|c| c.is_ascii_digit()) { n } else { h }) };
    name.eq_ignore_ascii_case("localhost") || name.parse::<IpAddr>().is_ok()
}

/// A query value (no percent-decoding: the code is letters and digits).
pub fn param(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == name).map(|(_, v)| v.to_string()))
}

/// A 12-character code (letters and digits, no look-alikes) from the system's random hash keys.
pub fn new_code() -> String {
    use std::hash::{BuildHasher, Hasher};
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut out = String::new();
    while out.len() < 12 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        let mut v = h.finish();
        for _ in 0..6 {
            out.push(ALPHABET[(v % ALPHABET.len() as u64) as usize] as char);
            v /= ALPHABET.len() as u64;
        }
    }
    out.truncate(12);
    out
}

fn reply(s: &mut TcpStream, code: u16, kind: &str, cache: &str, body: &[u8], head_only: bool) {
    let reason = match code {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Method Not Allowed",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: {cache}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(head.as_bytes());
    if !head_only {
        let _ = s.write_all(body);
    }
    let _ = s.flush();
}
