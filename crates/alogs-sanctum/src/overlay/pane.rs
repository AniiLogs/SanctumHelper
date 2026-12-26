//! What an overlay of ours is drawn in, kept out of copies of the screen (screenshots, recordings, aLogs' own pictures
//! of the game) when it is to be. aLogs' window for overlays (`Layered`) is the ordinary one. Windows 10 refuses to
//! keep that one out: there the picture changes over to one of the graphics card's (card.rs), and stays with it for as
//! long as the program runs, so that being kept out for a moment (the meter takes a proof) does not switch windows
//! again and again. aLogs' own way round that refusal (`Layered::hide_from_capture`) takes the window's picture away each
//! time, which would show as a blink in play: it is for where there is no such graphics card. Where that fails too the
//! overlay stays in copies, as it always was, and is said to be (own_overlays.rs), so that what lies under it is read
//! another way.

use super::canvas::Part;
use super::card::Card;
use crate::own_overlays;
use alogs_capture::layered::Layered;
use std::time::{Duration, Instant};

type Rect = (i32, i32, i32, i32);

/// After the graphics card's window could not be made, or was lost, it is tried again this much later.
const AGAIN: Duration = Duration::from_secs(60);

pub struct Pane {
    /// Its name among our overlays (own_overlays.rs).
    who: &'static str,
    pub layered: Layered,
    card: Option<Card>,
    /// The picture belongs in the graphics card's window.
    on_card: bool,
    /// It takes the mouse now: only aLogs' window can (and only where something is drawn).
    mouse: bool,
    /// To be kept out of copies; and whether each window is.
    asked: Option<bool>,
    layered_out: bool,
    card_out: bool,
    failed: Option<Instant>,
    /// It is on the screen, in the graphics card's window or in the other.
    up: Option<bool>,
    /// As on a PC whose graphics card has no window for it.
    #[cfg(test)]
    no_card: bool,
}

/// Asks Windows to keep a window out of copies, or to let it be in them, as it is: Windows 10 refuses it for aLogs'.
#[cfg(windows)]
fn plainly(hwnd: usize, out: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};
    unsafe { SetWindowDisplayAffinity(hwnd as _, if out { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) != 0 }
}

#[cfg(not(windows))]
fn plainly(_: usize, _: bool) -> bool {
    false
}

impl Pane {
    pub fn new(who: &'static str) -> Option<Pane> {
        let layered = Layered::new()?;
        layered.click_through(true);
        Some(Pane { who, layered, card: None, on_card: false, mouse: false, asked: None, layered_out: false, card_out: false, failed: None, up: None, #[cfg(test)] no_card: false })
    }

    /// Takes the mouse (true), or lets it through to the game.
    pub fn take_mouse(&mut self, on: bool) {
        self.layered.click_through(!on);
        self.mouse = on;
    }

    fn uses_card(&self) -> bool {
        self.on_card && !self.mouse && self.card.is_some()
    }

    /// Kept out of copies of the screen from now on, or back in them. True: the picture belongs in the other window
    /// now, or was lost, so it has to be shown again.
    pub fn keep_out(&mut self, on: bool) -> bool {
        let before = self.uses_card();
        let mut lost = false;
        let again = on && !self.layered_out && self.card.is_none() && self.failed.is_some_and(|t| t.elapsed() >= AGAIN);
        if self.asked != Some(on) || again {
            if self.asked != Some(on) && plainly(self.layered.hwnd, on) {
                self.layered_out = on;
            }
            self.asked = Some(on);
            if on && !self.layered_out && self.card.is_none() && self.failed.is_none_or(|t| t.elapsed() >= AGAIN) {
                self.make_card();
            }
            if let Some(c) = &self.card {
                self.card_out = c.hide_from_capture(on);
            }
            self.on_card |= on && !self.layered_out && self.card_out;
            if self.card.is_none() && self.layered_out != on {
                // (off the screen meanwhile: the window stops being see-through for that moment)
                lost = self.up.take().is_some();
                self.layered.park();
                self.layered_out = if self.layered.hide_from_capture(on) { on } else { !on };
            }
        }
        self.tell();
        lost || (self.up.is_some() && before != self.uses_card())
    }

    fn make_card(&mut self) {
        #[cfg(test)]
        if self.no_card {
            self.failed = Some(Instant::now());
            return;
        }
        match Card::new() {
            Ok(c) => {
                crate::log::write(&format!("{}: Windows doesn't keep its usual window out of screen copies: drawn by the graphics card from now on", self.who));
                (self.card, self.failed) = (Some(c), None);
            }
            Err(e) => {
                if self.failed.is_none() {
                    crate::log::write(&format!("{}: Windows doesn't keep its window out of screen copies, and the graphics card has none for it: {e}", self.who));
                }
                self.failed = Some(Instant::now());
            }
        }
    }

    /// Whether the window that shows it is kept out of copies, by what Windows answered.
    pub fn is_out(&self) -> bool {
        if self.up.unwrap_or_else(|| self.uses_card()) { self.card_out } else { self.layered_out }
    }

    /// Our own pictures of the screen have to know what is in them.
    fn tell(&self) {
        let hwnd = if self.up == Some(true) { self.card.as_ref().map_or(0, Card::hwnd) } else { self.layered.hwnd };
        own_overlays::in_capture(self.who, hwnd, self.up.is_some() && !self.is_out());
    }

    /// Shows a premultiplied RGBA picture at this place of the screen (x, y, w, h); `drawn`: the part of it outside
    /// which it is nothing.
    pub fn show(&mut self, rgba: &[u8], drawn: Option<Part>, at: Rect) {
        if self.uses_card()
            && let Some(c) = &self.card
        {
            match c.show(rgba, drawn, at) {
                Ok(()) => {
                    if self.up != Some(true) {
                        // (only now: the picture is on the screen all the while)
                        self.layered.park();
                        self.up = Some(true);
                        self.tell();
                    }
                    return;
                }
                Err(e) => {
                    crate::log::write(&format!("{}: the graphics card let go of its window: {e}", self.who));
                    (self.card, self.on_card, self.card_out, self.failed) = (None, false, false, Some(Instant::now()));
                }
            }
        }
        self.layered.show_premultiplied(rgba, at.2, at.3, at.0, at.1);
        if self.up != Some(false) {
            if let Some(c) = &self.card {
                c.park();
            }
            self.up = Some(false);
            self.tell();
        }
    }

    /// Off the screen.
    pub fn park(&mut self) {
        self.layered.park();
        if let Some(c) = &self.card {
            c.park();
        }
        self.up = None;
        self.tell();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn affinity(hwnd: usize) -> u32 {
        let mut now = 0;
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowDisplayAffinity(hwnd as _, &mut now) };
        now
    }

    fn visible(hwnd: usize) -> bool {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd as _) != 0 }
    }

    fn plain(w: i32, h: i32, c: [u8; 4]) -> Vec<u8> {
        c.repeat((w * h) as usize)
    }

    /// Kept out of copies, whichever window it takes; the mouse is only ever taken by aLogs' own; and what is said of
    /// it to our own readers is what Windows says. (Off the screen: nothing shows.)
    #[test]
    fn an_overlay_is_out_of_copies_when_windows_says_so() {
        let Some(mut p) = Pane::new("pane-test") else { return };
        let at = (-31000, -31000, 40, 30);
        let pic = plain(40, 30, [10, 20, 30, 40]);
        let ours = |r: Rect| own_overlays::over(r);
        own_overlays::set("pane-test", Some(at));
        assert!(!p.keep_out(false), "nothing shown yet: nothing to show again");
        p.show(&pic, Some((0, 0, 40, 30)), at);
        assert_eq!((p.is_out(), p.up), (false, Some(false)));
        assert_eq!(ours(at), [p.layered.hwnd]);
        let other = p.keep_out(true);
        if other {
            // (Windows 10) until it is shown again it is still where it was, and in copies
            assert_eq!(ours(at), [p.layered.hwnd]);
        }
        p.show(&pic, Some((0, 0, 40, 30)), at);
        let Some(card) = p.card.as_ref().map(Card::hwnd) else {
            eprintln!("aLogs' window {}", if p.layered_out { "is kept out by itself" } else { "stays in copies, and there is no graphics card for another" });
            assert_eq!(p.is_out(), p.layered_out);
            assert_eq!(ours(at).is_empty(), p.layered_out);
            own_overlays::set("pane-test", None);
            return;
        };
        assert!(other && p.is_out() && affinity(card) == 0x11 && visible(card));
        assert!(ours(at).is_empty());
        // back in copies: it stays with the graphics card's
        assert!(!p.keep_out(false));
        assert_eq!((p.is_out(), affinity(card)), (false, 0));
        assert_eq!(ours(at), [card]);
        assert!(!p.keep_out(true) && p.is_out());
        // moved by the player: aLogs' window, in copies, and said to be
        p.take_mouse(true);
        p.show(&pic, Some((0, 0, 40, 30)), at);
        assert!(!p.is_out() && !visible(card));
        assert_eq!(ours(at), [p.layered.hwnd]);
        p.take_mouse(false);
        p.show(&pic, None, (-31000, -31000, 40, 30));
        assert!(p.is_out() && visible(card) && ours(at).is_empty());
        p.park();
        assert!(!visible(card) && ours(at).is_empty());
        // another size after that, and nothing drawn in it
        p.show(&plain(64, 48, [0; 4]), None, (-31000, -31000, 64, 48));
        assert!(visible(card));
        // the graphics card's could not be made a moment ago: aLogs' window, and no new try at every look
        (p.card, p.on_card, p.failed) = (None, false, Some(Instant::now()));
        p.keep_out(true);
        p.show(&pic, None, at);
        assert!(p.card.is_none() && !p.is_out() && ours(at) == [p.layered.hwnd]);
        own_overlays::set("pane-test", None);
    }

    /// Windows 10 on a PC whose graphics card has no window for us: aLogs' own is kept out all the same, and asked for
    /// its picture again, as it lost it. (Off the screen.)
    #[test]
    fn without_a_graphics_card_the_usual_window_is_kept_out() {
        let Some(mut p) = Pane::new("pane-no-card") else { return };
        p.no_card = true;
        let at = (-30000, -30000, 40, 30);
        let pic = plain(40, 30, [10, 20, 30, 40]);
        own_overlays::set("pane-no-card", Some(at));
        p.keep_out(false);
        p.show(&pic, None, at);
        let refused = !plainly(p.layered.hwnd, true);
        plainly(p.layered.hwnd, false);
        for out in [true, false, true] {
            assert_eq!(p.keep_out(out), refused, "shown again where the picture was lost");
            assert!(!p.keep_out(out), "and only once");
            p.show(&pic, None, at);
            assert_eq!((p.is_out(), affinity(p.layered.hwnd), visible(p.layered.hwnd)), (out, if out { 0x11 } else { 0 }, true));
            assert_eq!(own_overlays::over(at).is_empty(), out);
        }
        p.park();
        assert!(!p.keep_out(false), "off the screen: nothing to show again");
        own_overlays::set("pane-no-card", None);
    }

    /// By hand (a few seconds, small squares at the top left of the screen): what is drawn is on the screen in its
    /// colours, in no copy when kept out, and not in our own picture taken without it (the magnifier); and what a
    /// showing costs this thread in either window.
    #[test]
    #[ignore]
    fn on_the_screen_by_hand() {
        use crate::capture::{grab_screen, magnifier};
        let wait = || std::thread::sleep(Duration::from_millis(250));
        let Some(mut p) = Pane::new("pane-by-hand") else { return };
        let at = (60, 60, 200, 160);
        let px = |m: &crate::cv::Mat| { let i = (80 * m.w + 100) * m.c; [m.data[i + 2], m.data[i + 1], m.data[i]] };
        let bare = px(&grab_screen(at));
        p.keep_out(false);
        for (who, c) in [("aLogs' window", [10u8, 200, 90, 255]), ("the graphics card's", [200, 40, 60, 255])] {
            if who != "aLogs' window" {
                p.keep_out(true);
            }
            p.show(&plain(200, 160, c), Some((0, 0, 200, 160)), at);
            wait();
            if p.up == Some(true) {
                assert_ne!(px(&grab_screen(at)), c[..3], "in no copy");
                p.keep_out(false);
                wait();
            }
            assert_eq!(px(&grab_screen(at)), c[..3], "{who}: seen, in its colours");
            let hwnd = if p.up == Some(true) { p.card.as_ref().unwrap().hwnd() } else { p.layered.hwnd };
            let without = magnifier::grab(at, &[hwnd]).expect("the magnifier");
            println!("{who}: the magnifier without it {:?}, the screen before {bare:?}", px(&without));
            assert_ne!(px(&without), c[..3], "{who}: read without it");
        }
        // a PC whose graphics card has no window for it: aLogs' own, out of copies and back in them
        p.park();
        let Some(mut q) = Pane::new("pane-by-hand-2") else { return };
        q.no_card = true;
        let c = [120u8, 60, 220, 255];
        for out in [false, true, false, true] {
            q.keep_out(out);
            q.show(&plain(200, 160, c), Some((0, 0, 200, 160)), at);
            wait();
            assert_eq!(px(&grab_screen(at)) == c[..3], !out, "aLogs' window, kept out: {out}");
        }
        println!("aLogs' window without a graphics card: out of copies and back");
        q.park();
        for (what, w, h) in [("the corner map at 4K", 740, 740), ("all of 4K", 3840, 2160)] {
            // (all but unseen)
            let pic = plain(w, h, [1, 1, 1, 1]);
            for (window, card) in [("aLogs' window", false), ("the graphics card's", true)] {
                // (not by `take_mouse`: whoever sits at the PC keeps their clicks)
                p.on_card = card && p.card.is_some();
                p.show(&pic, Some((0, 0, w as u32, h as u32)), (0, 0, w, h));
                let mut took: Vec<f64> = (0..60).map(|_| {
                    std::thread::sleep(Duration::from_millis(16));
                    let t = Instant::now();
                    p.show(&pic, Some((0, 0, w as u32, h as u32)), (0, 0, w, h));
                    t.elapsed().as_secs_f64() * 1e3
                }).collect();
                took.sort_by(f64::total_cmp);
                println!("{what}, {window}: a showing {:.2} ms in the middle, {:.2} at the longest", took[30], took[59]);
            }
        }
    }
}
