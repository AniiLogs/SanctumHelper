//! A short silent clip of the game, as an MP4: the app's shared picture read by a reader of its own (its own slot, so
//! the meter's looks don't wait for it), at the screen's own size (a 4K screen's averaged down to 1920 on the graphics
//! card), FPS pictures a second, encoded by Windows itself (Media Foundation's H.264, on the graphics card's own encoder
//! where there is one) as it goes. Nothing is held in memory but the picture being encoded.

use crate::shared::SharedCapture;
use alogs_pil::Image;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Pictures a second: 20, so a hit's numbers show in more than a picture or two (the owner, 5 Dec: 960x540 at 10 a
/// second, 1.5 Mbit/s, was too blurred to see what goes on).
pub const FPS: u32 = 20;
/// Bits a second for a clip of `w` x `h`: about 0.15 bits a pixel, 6.2 Mbit/s at 1080p (10 s about 7.9 MB), at most
/// 7 Mbit/s, at least 3. The encoder goes over what it is asked for: a real fight came out 11% over (7 Dec, the
/// graphics card's encoder), and at 8 Mbit/s a 2560x1440 clip of made-up pictures at 10.46 MB, a hair under what the
/// site takes (SITE_MAX_BYTES), so a busy 1440p clip was turned down and its run had no clip. At 7 a fight's 10 s are
/// about 9.7 MB (tests/clip.rs, cost_of_ten_seconds; a clip that still comes out too big is not kept: record).
pub fn bitrate(w: usize, h: usize) -> u32 {
    ((w * h) as f64 * f64::from(FPS) * 0.15).clamp(3_000_000.0, 7_000_000.0) as u32
}
/// The most the site takes for one clip (its CLIP.bytes): a bigger one is turned down, and its run has no clip.
pub const SITE_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// The shared capture's reader tag of the clips (0 the meter, 2 its hit watch, 3 its overlay).
const TAG: u32 = 4;

/// A finished clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub frames: u32,
    /// From its first picture to its last.
    pub seconds: f64,
    /// Its file's size.
    pub bytes: u64,
}

/// A clip being recorded: `stop` ends it early (what there is by then is kept), `done` gives its result once.
pub struct Recording {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Result<Clip, String>>>,
}

impl Recording {
    /// Starts recording the game window `hwnd` to `path`, for `seconds`.
    pub fn start(hwnd: usize, path: PathBuf, seconds: f64) -> Recording {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let (l, t, r, b) = crate::win::client_rect(hwnd);
        let shrink = shrink_for((r - l).max(0) as usize, (b - t).max(0) as usize);
        let mut cap = SharedCapture::new(TAG);
        let thread = std::thread::spawn(move || record(&path, seconds, &s, || cap.read_area(hwnd, (0.0, 0.0, 1.0, 1.0), shrink).map(|im| (cap.picture_time, im))));
        Recording { stop, thread: Some(thread) }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Is it written (or failed)?
    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    /// The result, waiting for it.
    pub fn take(&mut self) -> Result<Clip, String> {
        self.thread.take().map_or(Err("already taken".into()), |t| t.join().unwrap_or(Err("the recorder stopped".into())))
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop();
    }
}

/// How much the card averages the picture down (1 or 2): the screen's own size up to 2560 wide (1080p 1920x1080,
/// 1440p 2560x1440), halved above (4K 1920x1080, 3440x1440 1720x720).
pub fn shrink_for(w: usize, _h: usize) -> u8 {
    if w >= 2800 { 2 } else { 1 }
}

/// The encoder clips are recorded with: the graphics card's. Measured on 7 Dec on the same 9 s of a real fight at
/// 1920x1080 (tests/clip.rs, real_footage_both_encoders and cost_of_ten_seconds):
/// - the card's: 7.8 MB, 1.6 s of processor time, 3-6% of the card's video encoder (a part of its own: none of the
///   part the game draws with), and a picture close to the footage;
/// - the processor's (Windows' own): 7.6 MB, 4.9 s of processor time, and a blocky, smeared picture; on its best
///   setting 13 s of processor time (one and a half cores while a clip records) and still clearly worse.
///
/// The owner, 7 Dec: the processor's only if its video is one "i can properlly see numbers" in, "not a compressed
/// mess". It isn't, at the size the site takes.
pub const ENCODER: Encoder = Encoder::Card;

/// What turns the pictures into H.264.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoder {
    /// Windows' own, on the processor.
    Cpu,
    /// The graphics card's (NVENC, AMF, Quick Sync) where Windows has one, else Windows' own.
    Card,
}

/// Records pictures (`look`: the picture's time and the picture, None when there is none yet) for `seconds`, or until
/// `stop`. Written beside `path` first: a reader never sees half a clip.
pub fn record(path: &Path, seconds: f64, stop: &AtomicBool, look: impl FnMut() -> Option<(f64, Image)>) -> Result<Clip, String> {
    record_with(ENCODER, path, seconds, stop, look)
}

/// `record`, with the encoder named (the cost test compares them).
pub fn record_with(encoder: Encoder, path: &Path, seconds: f64, stop: &AtomicBool, look: impl FnMut() -> Option<(f64, Image)>) -> Result<Clip, String> {
    let part = path.with_extension("part.mp4");
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    // whatever goes wrong, no half clip is left behind
    let done = record_to(encoder, &part, seconds, stop, look).and_then(|(frames, seconds)| {
        let bytes = std::fs::metadata(&part).map_err(|e| e.to_string())?.len();
        // (the site would turn it down after the whole upload: not worth sending)
        if bytes > SITE_MAX_BYTES {
            return Err(format!("it came out at {:.1} MB, more than the site takes", bytes as f64 / 1e6));
        }
        std::fs::rename(&part, path).map_err(|e| e.to_string())?;
        Ok(Clip { frames, seconds, bytes })
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// The recording itself, into `part`: (pictures, seconds from the first to the last).
fn record_to(encoder: Encoder, part: &Path, seconds: f64, stop: &AtomicBool, mut look: impl FnMut() -> Option<(f64, Image)>) -> Result<(u32, f64), String> {
    let step = Duration::from_secs(1) / FPS;
    let mut begun = Instant::now();
    let mut out: Option<enc::Writer> = None;
    let (mut first, mut last, mut frames) = (None::<f64>, f64::NEG_INFINITY, 0u32);
    let mut next = begun;
    while !stop.load(Ordering::Relaxed) && begun.elapsed().as_secs_f64() < seconds {
        if let Some((t, im)) = look()
            && t > last
        {
            if out.is_none() {
                // The first picture only says the clip's size. Getting the encoder takes a while (1.2-1.8 s with a
                // graphics card's on a player's PC, 7 Dec), and written as the clip's first it stood still for that
                // long before the clip's own seconds began. The clip and its time start with the next picture.
                out = Some(enc::Writer::new(encoder, part, im.width & !1, im.height & !1)?);
                begun = Instant::now();
                next = begun;
                last = t;
                continue;
            }
            let from = *first.get_or_insert(t);
            // (a picture of another size, the window resized: left out)
            if out.as_mut().unwrap().write(&im, t - from)? {
                last = t;
                frames += 1;
            }
        }
        next += step;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    let (Some(out), Some(first)) = (out, first) else { return Err("no picture of the game came".into()) };
    if frames == 0 {
        return Err("no picture of the game came".into());
    }
    out.finish()?;
    Ok((frames, last - first))
}

/// An RGB image's `w` x `h` (both even) as NV12 (BT.601, limited range).
pub fn nv12(im: &Image, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 3 / 2];
    let (ys, uvs) = out.split_at_mut(w * h);
    let stride = im.width * 3;
    for y in 0..h {
        let row = &im.data[y * stride..y * stride + w * 3];
        for (p, o) in row.chunks_exact(3).zip(&mut ys[y * w..(y + 1) * w]) {
            let (r, g, b) = (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]));
            *o = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
        }
    }
    for y in 0..h / 2 {
        let (a, b) = (&im.data[2 * y * stride..], &im.data[(2 * y + 1) * stride..]);
        for x in 0..w / 2 {
            let c = |k: usize| (i32::from(a[6 * x + k]) + i32::from(a[6 * x + 3 + k]) + i32::from(b[6 * x + k]) + i32::from(b[6 * x + 3 + k]) + 2) >> 2;
            let (r, g, bl) = (c(0), c(1), c(2));
            uvs[y * w + 2 * x] = (((-38 * r - 74 * g + 112 * bl + 128) >> 8) + 128) as u8;
            uvs[y * w + 2 * x + 1] = (((112 * r - 94 * g - 18 * bl + 128) >> 8) + 128) as u8;
        }
    }
    out
}

#[cfg(windows)]
mod enc {
    use super::{Encoder, FPS, bitrate, nv12};
    use alogs_pil::Image;
    use std::path::Path;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::core::HSTRING;

    /// The MP4 being written, on the thread that made it.
    pub struct Writer {
        sink: Option<IMFSinkWriter>,
        stream: u32,
        w: usize,
        h: usize,
    }

    fn says(what: &'static str) -> impl Fn(windows::core::Error) -> String {
        move |e| format!("{what}: {e}")
    }

    fn pair(a: u32, b: u32) -> u64 {
        u64::from(a) << 32 | u64::from(b)
    }

    impl Writer {
        pub fn new(encoder: Encoder, path: &Path, w: usize, h: usize) -> Result<Writer, String> {
            // Media Foundation is started once and stays for as long as the program runs. Started and shut down again
            // around every clip, each clip left about 25 handles open in the program (its two thread pools, their
            // timers and waits; 7 Dec, tests/clip.rs handles_left_by_clips): a clip a minute, never given back.
            static STARTED: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mut started = STARTED.lock().unwrap_or_else(|e| e.into_inner());
                if !*started {
                    if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                        CoUninitialize();
                        return Err(format!("Windows' media parts are missing: {e}"));
                    }
                    *started = true;
                }
            }
            // (dropped from here on, it lets go of this thread's COM again)
            let mut me = Writer { sink: None, stream: 0, w, h };
            unsafe {
                let mut attrs: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attrs, 1).map_err(says("the clip's settings"))?;
                let attrs = attrs.ok_or("the clip's settings")?;
                attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, u32::from(encoder == Encoder::Card)).map_err(says("the clip's settings"))?;
                let sink = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs).map_err(says("the clip's file"))?;
                let kind = |sub: &windows::core::GUID| -> windows::core::Result<IMFMediaType> {
                    let t = MFCreateMediaType()?;
                    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                    t.SetGUID(&MF_MT_SUBTYPE, sub)?;
                    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                    t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w as u32, h as u32))?;
                    t.SetUINT64(&MF_MT_FRAME_RATE, pair(FPS, 1))?;
                    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                    Ok(t)
                };
                let out = kind(&MFVideoFormat_H264).map_err(says("the clip's format"))?;
                out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate(w, h)).map_err(says("the clip's format"))?;
                // High profile: the same bits give a sharper picture than the default (Baseline)
                out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32).map_err(says("the clip's format"))?;
                me.stream = sink.AddStream(&out).map_err(says("the H.264 encoder"))?;
                let input = kind(&MFVideoFormat_NV12).map_err(says("the clip's format"))?;
                sink.SetInputMediaType(me.stream, &input, None).map_err(says("the H.264 encoder"))?;
                sink.BeginWriting().map_err(says("the H.264 encoder"))?;
                me.sink = Some(sink);
            }
            Ok(me)
        }

        /// One picture, `t` seconds into the clip; false when it isn't the clip's size.
        pub fn write(&mut self, im: &Image, t: f64) -> Result<bool, String> {
            if im.width & !1 != self.w || im.height & !1 != self.h {
                return Ok(false);
            }
            let data = nv12(im, self.w, self.h);
            unsafe {
                let go = || -> windows::core::Result<()> {
                    let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
                    let mut at = std::ptr::null_mut();
                    buffer.Lock(&mut at, None, None)?;
                    std::ptr::copy_nonoverlapping(data.as_ptr(), at, data.len());
                    buffer.Unlock()?;
                    buffer.SetCurrentLength(data.len() as u32)?;
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&buffer)?;
                    sample.SetSampleTime((t * 1e7) as i64)?;
                    sample.SetSampleDuration(10_000_000 / i64::from(FPS))?;
                    self.sink.as_ref().unwrap().WriteSample(self.stream, &sample)
                };
                go().map_err(says("a picture of the clip"))?;
            }
            Ok(true)
        }

        pub fn finish(mut self) -> Result<(), String> {
            unsafe { self.sink.take().unwrap().Finalize().map_err(says("the clip's end")) }
        }
    }

    impl Drop for Writer {
        fn drop(&mut self) {
            self.sink = None;
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(not(windows))]
mod enc {
    use alogs_pil::Image;
    pub struct Writer;
    impl Writer {
        pub fn new(_: super::Encoder, _: &std::path::Path, _: usize, _: usize) -> Result<Writer, String> {
            Err("only on Windows".into())
        }
        pub fn write(&mut self, _: &Image, _: f64) -> Result<bool, String> {
            Ok(false)
        }
        pub fn finish(self) -> Result<(), String> {
            Ok(())
        }
    }
}
