//! The clip recorder (clip.rs) on made-up pictures: Windows' own H.264, no game and no shared capture.
#![cfg(windows)]

use alogs_capture::clip::{self, FPS};
use alogs_pil::{Image, Mode};
use std::sync::atomic::AtomicBool;

/// A picture with a moving pattern, so the encoder has work.
fn picture(w: usize, h: usize, k: usize) -> Image {
    let data = (0..w * h * 3).map(|i| ((i / 3 % w * 3 + i / 3 / w * 5 + k * 17) ^ (i % 3 * 60)) as u8).collect();
    Image::from_raw(Mode::Rgb, w, h, data)
}

#[test]
fn a_clip_is_an_mp4_of_the_pictures_it_was_given() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("clip");
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("logs/screens/clip_1.mp4");
    let mut k = 0;
    let pictures: Vec<Image> = (0..8).map(|k| picture(961, 541, k)).collect();
    let t0 = std::time::Instant::now();
    let got = clip::record(&path, 1.6, &AtomicBool::new(false), || {
        k += 1;
        // no picture at first, then one a look, and one of another size
        (k > 2).then(|| (100.0 + k as f64 / f64::from(FPS), if k == 6 { picture(400, 300, k) } else { pictures[k % 8].clone() }))
    })
    .unwrap();
    eprintln!("{got:?}, {} KB, {:?}", std::fs::metadata(&path).unwrap().len() / 1024, t0.elapsed());
    // (a slow PC makes fewer of them in the same time)
    assert!((4..=(FPS * 17 / 10)).contains(&got.frames), "{got:?}");
    assert!((0.3..1.7).contains(&got.seconds));
    let mp4 = std::fs::read(&path).unwrap();
    assert_eq!(&mp4[4..8], b"ftyp");
    assert!(mp4.windows(4).any(|w| w == b"avc1"));
    assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "no half clip left behind");
}

#[test]
fn no_picture_no_clip_and_stop_ends_it() {
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("clip-none/clip.mp4");
    assert!(clip::record(&path, 0.3, &AtomicBool::new(false), || None).is_err());
    assert!(!path.exists());
    let t0 = std::time::Instant::now();
    assert!(clip::record(&path, 30.0, &AtomicBool::new(true), || None).is_err());
    assert!(t0.elapsed().as_secs() < 2);
}

#[test]
fn every_screen_comes_out_at_least_1080p_class_and_at_most_2560_wide() {
    assert_eq!([(1920, 1080), (2560, 1440), (3840, 2160), (1280, 720), (3440, 1440)].map(|(w, h)| w / clip::shrink_for(w, h) as usize), [1920, 2560, 1920, 1280, 1720]);
    // 10 s fit the site's 10 MB a clip, with room for what the encoder goes over (cost_of_ten_seconds measures it)
    assert_eq!(clip::bitrate(1920, 1080), 6_220_800);
    assert_eq!([clip::bitrate(2560, 1440), clip::bitrate(1280, 720)], [7_000_000, 3_000_000]);
    assert!(f64::from(clip::bitrate(2560, 1440)) / 8.0 * 10.0 * 1.15 < clip::SITE_MAX_BYTES as f64, "a real fight came out 11% over what was asked");
    // the graphics card's encoder: the processor's gives a blocky picture at this size (clip.rs, ENCODER)
    assert_eq!(clip::ENCODER, clip::Encoder::Card);
}

/// The picture that sizes the encoder is not in the clip: getting the encoder takes a second or two on some PCs, and
/// the clip would open on that picture standing still for as long.
#[test]
fn the_clip_starts_once_the_encoder_is_ready() {
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("clip-start/clip.mp4");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let mut k = 0;
    let got = clip::record(&path, 1.0, &AtomicBool::new(false), || {
        k += 1;
        // the first picture, then the next ones as if getting the encoder had taken 5 s
        Some((if k == 1 { 100.0 } else { 105.0 + k as f64 / f64::from(FPS) }, picture(640, 360, k)))
    })
    .unwrap();
    assert!(got.seconds < 1.2, "{got:?}: the 5 s are not in it");
    assert!(got.frames >= 4, "{got:?}");
    assert_eq!(got.bytes, std::fs::metadata(&path).unwrap().len());
}

/// A picture nothing compresses well: noise that changes with every picture (the encoder's worst case).
fn noise(w: usize, h: usize, k: usize) -> Image {
    let mut s = 0x9E37_79B9u32.wrapping_mul(k as u32 + 1);
    let data = (0..w * h * 3)
        .map(|_| {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 24) as u8
        })
        .collect();
    Image::from_raw(Mode::Rgb, w, h, data)
}

/// This process's CPU time so far, in seconds.
fn cpu_s() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut c, mut e, mut k, mut u) = (z, z, z, z);
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) };
    let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime)) as f64 / 1e7;
    t(k) + t(u)
}

/// What recording costs and how big a clip gets, at the sizes players' screens give, on pictures that compress and on
/// noise (by hand: cargo test --release -p alogs-capture --test clip -- --ignored --nocapture).
#[test]
#[ignore]
fn cost_of_ten_seconds() {
    use clip::Encoder;
    for encoder in [Encoder::Cpu, Encoder::Card] {
        for (w, h) in [(1920, 1080), (2560, 1440)] {
            for (what, make) in [("pattern", picture as fn(usize, usize, usize) -> Image), ("noise", noise)] {
                let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("clip-cost/clip.mp4");
                let pictures: Vec<Image> = (0..8).map(|k| make(w, h, k)).collect();
                let (t0, c0) = (std::time::Instant::now(), cpu_s());
                let got = clip::record_with(encoder, &path, 10.0, &AtomicBool::new(false), || {
                    // the picture of this moment, as the shared capture gives it
                    let t = t0.elapsed().as_secs_f64();
                    Some((t, pictures[(t * f64::from(FPS)) as usize % 8].clone()))
                });
                let (all, cpu) = (t0.elapsed().as_secs_f64(), cpu_s() - c0);
                match got {
                    Ok(c) => eprintln!("{encoder:?} {w}x{h} {what}: {} pictures over {:.1} s, {:.2} MB (the site takes {:.2}), {:.1} s to get the encoder and finish, {cpu:.1} s of CPU", c.frames, c.seconds, c.bytes as f64 / 1e6, clip::SITE_MAX_BYTES as f64 / 1e6, all - 10.0),
                    Err(e) => eprintln!("{encoder:?} {w}x{h} {what}: {e}; {cpu:.1} s of CPU"),
                }
            }
        }
    }
}

/// The pictures of an MP4 (at most `most`), decoded by Windows.
fn frames_of(path: &std::path::Path, most: usize) -> Vec<Image> {
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::core::HSTRING;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).unwrap();
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1).unwrap();
        let attrs = attrs.unwrap();
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).unwrap();
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs).unwrap();
        let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let t = MFCreateMediaType().unwrap();
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).unwrap();
        reader.SetCurrentMediaType(video, None, &t).unwrap();
        let now = reader.GetCurrentMediaType(video).unwrap();
        let size = now.GetUINT64(&MF_MT_FRAME_SIZE).unwrap();
        let (w, h) = ((size >> 32) as usize, (size & 0xFFFF_FFFF) as usize);
        let up = now.GetUINT32(&MF_MT_DEFAULT_STRIDE).is_ok_and(|s| (s as i32) < 0);
        let mut out = vec![];
        while out.len() < most {
            let (mut flags, mut sample) = (0u32, None);
            reader.ReadSample(video, 0, None, Some(&mut flags), None, Some(&mut sample)).unwrap();
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
            let Some(sample) = sample else { continue };
            let buffer = sample.ConvertToContiguousBuffer().unwrap();
            let (mut at, mut len) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut at, None, Some(&mut len)).unwrap();
            let bytes = std::slice::from_raw_parts(at, len as usize);
            let mut rgb = Vec::with_capacity(w * h * 3);
            for y in 0..h {
                let row = if up { h - 1 - y } else { y };
                for px in bytes[row * w * 4..(row + 1) * w * 4].as_chunks::<4>().0 {
                    rgb.extend_from_slice(&[px[2], px[1], px[0]]);
                }
            }
            buffer.Unlock().unwrap();
            out.push(Image::from_raw(Mode::Rgb, w, h, rgb));
        }
        out
    }
}

/// Both encoders on real footage: a clip aLogs recorded, named in ALOGS_CLIP_SOURCE (a player's game: never in the
/// repository). Writes cpu.mp4 and card.mp4 with a still of each (and of the source) into the test's folder, to look at
/// (by hand: cargo test --release -p alogs-capture --test clip real_footage -- --ignored --nocapture).
#[test]
#[ignore]
fn real_footage_both_encoders() {
    use clip::Encoder;
    let Ok(source) = std::env::var("ALOGS_CLIP_SOURCE") else { return eprintln!("ALOGS_CLIP_SOURCE names no clip") };
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("clip-real");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pictures = frames_of(std::path::Path::new(&source), 200);
    eprintln!("{} pictures of {}x{}", pictures.len(), pictures[0].width, pictures[0].height);
    let mut made: Vec<Vec<Image>> = vec![];
    for (encoder, name) in [(Encoder::Cpu, "cpu"), (Encoder::Card, "card")] {
        let path = dir.join(format!("{name}.mp4"));
        let c0 = cpu_s();
        // the same pictures in the same order for both: one a look (the first only sizes the encoder)
        let mut k = 0;
        let got = clip::record_with(encoder, &path, pictures.len() as f64 / f64::from(FPS), &AtomicBool::new(false), || {
            k += 1;
            (k <= pictures.len()).then(|| (k as f64 / f64::from(FPS), pictures[k - 1].clone()))
        });
        let cpu = cpu_s() - c0;
        match got {
            Ok(c) => {
                eprintln!("{encoder:?}: {} pictures over {:.1} s, {:.2} MB, {cpu:.1} s of CPU", c.frames, c.seconds, c.bytes as f64 / 1e6);
                made.push(frames_of(&path, 200));
            }
            Err(e) => eprintln!("{encoder:?}: {e}; {cpu:.1} s of CPU"),
        }
    }
    // the same moment three times, one under the other: the footage, the processor's clip, the card's; whole, and the
    // middle of the picture at its own size
    if made.len() == 2 {
        let (w, h) = (pictures[0].width as i64, pictures[0].height as i64);
        for at in [pictures.len() / 4, pictures.len() / 2, pictures.len() * 3 / 4] {
            let rows = [&pictures[at], &made[0][(at - 1).min(made[0].len() - 1)], &made[1][(at - 1).min(made[1].len() - 1)]];
            let (cw, ch) = (w / 2, h * 3 / 8);
            let mut close = Image::new(Mode::Rgb, cw as usize, (ch * 3 + 16) as usize, &[255, 255, 255]);
            for (i, im) in rows.iter().enumerate() {
                close.paste(&im.crop_i(w / 4, h / 4, w / 4 + cw, h / 4 + ch), 0, i as i64 * (ch + 8));
            }
            close.save_png(&dir.join(format!("compare_{at}.png"))).unwrap();
            rows[1].save_png(&dir.join(format!("cpu_{at}.png"))).unwrap();
        }
    }
    eprintln!("written to {}", dir.display());
}

/// Many clips one after another in one program, each on a thread of its own as the meter records them: what is left
/// behind after each (watch the program's handles, threads, memory and graphics-card memory from outside while it
/// runs; by hand: cargo test --release -p alogs-capture --test clip many_clips -- --ignored --nocapture).
#[test]
#[ignore]
fn many_clips_one_after_another() {
    use clip::Encoder;
    let encoder = if std::env::var("ALOGS_CLIP_ENCODER").is_ok_and(|v| v == "cpu") { Encoder::Cpu } else { Encoder::Card };
    let n: usize = std::env::var("ALOGS_CLIP_COUNT").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
    let pictures: std::sync::Arc<Vec<Image>> = std::sync::Arc::new((0..8).map(|k| picture(1920, 1080, k)).collect());
    eprintln!("pid {} {encoder:?}: {n} clips", std::process::id());
    std::thread::sleep(std::time::Duration::from_secs(8)); // (the watcher finds the program)
    for i in 0..n {
        let pictures = pictures.clone();
        let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("clip-many/clip.mp4");
        let t = std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            clip::record_with(encoder, &path, 1.5, &AtomicBool::new(false), || {
                let t = t0.elapsed().as_secs_f64();
                Some((t, pictures[(t * f64::from(FPS)) as usize % 8].clone()))
            })
        });
        let got = t.join().unwrap();
        eprintln!("clip {i}: {}", got.map_or_else(|e| e, |c| format!("{} pictures, {:.2} MB", c.frames, c.bytes as f64 / 1e6)));
    }
    std::thread::sleep(std::time::Duration::from_secs(6));
}

/// This program's open handles by kind (Event, Thread, Section, File ...), asked of Windows one by one.
fn handles_by_kind() -> std::collections::BTreeMap<String, usize> {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryObject(handle: *mut core::ffi::c_void, class: u32, info: *mut core::ffi::c_void, len: u32, ret: *mut u32) -> i32;
    }
    let mut out = std::collections::BTreeMap::new();
    let mut buf = vec![0u8; 4096];
    for h in (4..0x4_0000usize).step_by(4) {
        let mut ret = 0u32;
        // 2 = ObjectTypeInformation: a UNICODE_STRING first (length, capacity, pointer)
        if unsafe { NtQueryObject(h as _, 2, buf.as_mut_ptr() as _, buf.len() as u32, &mut ret) } < 0 {
            continue;
        }
        let len = u16::from_ne_bytes([buf[0], buf[1]]) as usize / 2;
        let at = usize::from_ne_bytes(buf[8..16].try_into().unwrap()) as *const u16;
        let name = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(at, len) });
        *out.entry(name).or_insert(0) += 1;
    }
    out
}

/// What each clip leaves open: the handles by kind after the first clips and after many more, and what the ones left
/// are called (by hand: ... handles_left_by_clips -- --exact --ignored --nocapture; ALOGS_CLIP_ENCODER=cpu for the
/// processor's). 7 Dec: with Media Foundation started and shut down around every clip, 33 a clip with the card's
/// encoder and 5 with the processor's; started once (clip.rs), 8 and 0. The 8 are the card's encoder's own: 2 named
/// mutexes, 2 named sections, 4 events.
#[test]
#[ignore]
fn handles_left_by_clips() {
    use clip::Encoder;
    let encoder = if std::env::var("ALOGS_CLIP_ENCODER").is_ok_and(|v| v == "cpu") { Encoder::Cpu } else { Encoder::Card };
    let pictures: std::sync::Arc<Vec<Image>> = std::sync::Arc::new((0..8).map(|k| picture(1920, 1080, k)).collect());
    let run = |n: usize| {
        for _ in 0..n {
            let pictures = pictures.clone();
            let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("clip-handles/clip.mp4");
            std::thread::spawn(move || {
                let t0 = std::time::Instant::now();
                clip::record_with(encoder, &path, 1.0, &AtomicBool::new(false), || {
                    let t = t0.elapsed().as_secs_f64();
                    Some((t, pictures[(t * f64::from(FPS)) as usize % 8].clone()))
                })
            })
            .join()
            .unwrap()
            .unwrap();
        }
    };
    run(3);
    let before = handles_by_kind();
    run(20);
    std::thread::sleep(std::time::Duration::from_secs(3));
    let after = handles_by_kind();
    eprintln!("{encoder:?}: handles after 3 clips {}, after 23 clips {}", before.values().sum::<usize>(), after.values().sum::<usize>());
    for (kind, n) in &after {
        let was = before.get(kind).copied().unwrap_or(0);
        if *n != was {
            eprintln!("  {kind}: {was} -> {n} ({:+.1} a clip)", (*n as f64 - was as f64) / 20.0);
        }
    }
    for kind in ["Mutant", "Section"] {
        for (name, n) in handle_names(kind).into_iter().filter(|(_, n)| *n >= 20) {
            eprintln!("  {n} {kind} handles named {}", if name.is_empty() { "(nothing)" } else { &name });
        }
    }
}

/// The names of this program's open handles of one kind (unnamed ones as ""), digits taken out so alike ones count
/// together.
fn handle_names(kind: &str) -> std::collections::BTreeMap<String, usize> {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryObject(handle: *mut core::ffi::c_void, class: u32, info: *mut core::ffi::c_void, len: u32, ret: *mut u32) -> i32;
    }
    let text = |buf: &[u8]| {
        let len = u16::from_ne_bytes([buf[0], buf[1]]) as usize / 2;
        let at = usize::from_ne_bytes(buf[8..16].try_into().unwrap()) as *const u16;
        if at.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(at, len) }) }
    };
    let mut out = std::collections::BTreeMap::new();
    let mut buf = vec![0u8; 8192];
    for h in (4..0x4_0000usize).step_by(4) {
        let mut ret = 0u32;
        if unsafe { NtQueryObject(h as _, 2, buf.as_mut_ptr() as _, buf.len() as u32, &mut ret) } < 0 || text(&buf) != kind {
            continue;
        }
        buf.fill(0);
        // 1 = ObjectNameInformation
        let name = if unsafe { NtQueryObject(h as _, 1, buf.as_mut_ptr() as _, buf.len() as u32, &mut ret) } < 0 { "?".to_string() } else { text(&buf) };
        let shape: String = name.chars().map(|c| if c.is_ascii_hexdigit() && !c.is_ascii_alphabetic() || c.is_ascii_digit() { '#' } else { c }).collect();
        *out.entry(shape).or_insert(0) += 1;
    }
    out
}

