//! Where Sanctum Helper's overlay windows are on screen (the map panel, the notification card), shared with the aLogs
//! app and meter so every reader of a picture of the screen covers them and they can stay in screenshots and
//! recordings. A spot just left is kept half a second; published on every change and once a second. Port of
//! `OwnOverlays.cs`.

use crate::shared_capture::{self, OWNER_SANCTUM, Rect};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
struct State {
    current: BTreeMap<String, Rect>,
    left: Vec<(Rect, Instant)>,
    published: Option<Instant>,
    /// each window's handle while it is in screen captures
    in_capture: BTreeMap<String, usize>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(State::default))
}

fn meets(a: Rect, b: Rect) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// Whether a window (by the same name as its spot) is in screen captures now.
pub fn in_capture(who: &str, hwnd: usize, shown: bool) {
    with(|s| {
        if shown {
            s.in_capture.insert(who.to_string(), hwnd);
        } else {
            s.in_capture.remove(who);
        }
    });
}

/// Our spots in screen captures now.
pub fn shown() -> Vec<Rect> {
    with(|s| s.current.iter().filter(|(k, _)| s.in_capture.contains_key(*k)).map(|(_, v)| *v).collect())
}

/// Our windows over that part of the screen and in screen captures.
pub fn over(screen: Rect) -> Vec<usize> {
    with(|s| s.current.iter().filter(|(k, v)| s.in_capture.contains_key(*k) && meets(**v, screen)).map(|(k, _)| s.in_capture[k]).collect())
}

/// The plug-in Pickup Feed holds this for as long as it runs. That it exists is all it says; Windows takes it away
/// when that program ends, however it ends.
const PICKUP_FEED: &str = "Local\\AniiLogs.PickupFeed.Running";

/// Whether a program holds the event of this name.
fn event_exists(name: &str) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::OpenEventW;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        unsafe {
            let event = OpenEventW(SYNCHRONIZE, 0, name.as_ptr());
            !event.is_null() && CloseHandle(event) != 0
        }
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        false
    }
}

/// Whether Pickup Feed runs (looked for twice a second).
pub fn pickup_feed_runs() -> bool {
    static LAST: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match *last {
        Some((at, runs)) if at.elapsed() < Duration::from_millis(500) => runs,
        _ => {
            let runs = event_exists(PICKUP_FEED);
            *last = Some((Instant::now(), runs));
            runs
        }
    }
}

/// Whether a window (screen px) lies over the lower left of the game's picture (`client`), where the game says what was
/// picked up and Pickup Feed reads it: 1334 of the interface's 4800 units across and from 1452 above the bottom of its
/// 2700 down, and a little more on each side.
pub fn over_pickups(window: Rect, client: Rect) -> bool {
    let ui = crate::vision::ui_scale(client.2.max(1) as usize, client.3.max(1) as usize);
    let (across, up) = ((560.0 * ui) as i32, (600.0 * ui) as i32);
    meets(window, (client.0, client.1 + client.3 - up, across, up))
}

pub fn set(who: &str, spot: Option<Rect>) {
    with(|s| {
        let now = Instant::now();
        let was = s.current.get(who).copied();
        match spot.filter(|r| r.2 > 0 && r.3 > 0) {
            Some(r) => {
                if was == Some(r) {
                    return;
                }
                if let Some(w) = was {
                    s.left.push((w, now + Duration::from_millis(500)));
                }
                s.current.insert(who.to_string(), r);
            }
            None => {
                let Some(w) = was else { return };
                s.left.push((w, now + Duration::from_millis(500)));
                s.current.remove(who);
            }
        }
        publish(s, now);
    });
}

/// Called often (each picture): publishes again once a second, and drops spots left long enough ago.
pub fn tick() {
    with(|s| {
        let now = Instant::now();
        if s.published.is_none_or(|p| now - p > Duration::from_secs(1)) || s.left.iter().any(|l| l.1 < now) {
            publish(s, now);
        }
    });
}

fn publish(s: &mut State, now: Instant) {
    s.left.retain(|l| l.1 >= now);
    s.published = Some(now);
    if !shared_capture::app_present() {
        return;
    }
    let all: Vec<Rect> = s.current.values().copied().chain(s.left.iter().map(|l| l.0)).collect();
    shared_capture::publish_overlays(OWNER_SANCTUM, &all);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pickup Feed is seen by its event, for as long as a program holds it.
    #[cfg(windows)]
    #[test]
    fn an_event_is_there_while_it_is_held() {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::CreateEventW;
        let name = format!("{PICKUP_FEED}.test{}", std::process::id());
        assert!(!event_exists(&name));
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let held = unsafe { CreateEventW(std::ptr::null(), 1, 0, wide.as_ptr()) };
        assert!(event_exists(&name) && event_exists(&name));
        unsafe { CloseHandle(held) };
        assert!(!event_exists(&name));
    }

    /// The map at its first place, and in the middle, leaves the pickups alone; dragged to the lower left it does not.
    #[test]
    fn a_map_over_the_pickups_is_known() {
        for (at, client) in [((0, 0), (1920, 1080)), ((-2560, 40), (2560, 1440)), ((0, 0), (3840, 2160)), ((0, 0), (3440, 1440))] {
            let c = (at.0, at.1, client.0, client.1);
            let k = f64::from(client.1) / 1080.0;
            let win = |x: f64, y: f64, w: f64, h: f64| (c.0 + (x * k) as i32, c.1 + (y * k) as i32, (w * k) as i32, (h * k) as i32);
            assert!(!over_pickups(win(f64::from(client.0) / k - 420.0, 20.0, 400.0, 400.0), c), "{client:?}: at the top right");
            assert!(!over_pickups(win(20.0, 20.0, 400.0, 400.0), c), "{client:?}: at the top left");
            assert!(over_pickups(win(20.0, 600.0, 400.0, 400.0), c), "{client:?}: over the rows");
            assert!(over_pickups(c, c), "{client:?}: over all of the game");
        }
    }
}
