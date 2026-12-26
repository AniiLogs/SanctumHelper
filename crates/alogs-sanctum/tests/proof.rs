//! The pictures kept for a problem report (proof.rs), as the engine keeps them.

use alogs_sanctum::cv::Mat;
use alogs_sanctum::{log, proof};

#[test]
fn a_picture_is_kept_with_its_line_in_the_log_and_not_one_a_look() {
    let dir = std::env::temp_dir().join(format!("alogs-sanctum-proof-kept-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    unsafe { std::env::set_var("SANCTUM_DIR", &dir) };
    let mut minimap = Mat::new(210, 210, 3);
    minimap.data.iter_mut().enumerate().for_each(|(i, v)| *v = (i % 251) as u8);
    // neither the helper's own switch nor aLogs' Diagnostic mode: nothing is kept, and the log has no line of it
    proof::keep("layout", &minimap, Some(53), "kept with the switches off");
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!proof::dir().exists() && !std::fs::read_to_string(log::path()).unwrap_or_default().contains("switches off"));
    // the helper's own switch on (aLogs' is read from hosted\diagnostics.json: diagnostics.rs has its own test)
    alogs_sanctum::diagnostics::set_own(true);
    // three looks in a row with no place: one picture (the next is due five seconds on)
    for _ in 0..3 {
        proof::keep("lost", &minimap, Some(53), "no place in Layout 53 for 1 s: off 9.1 over 0.42");
    }
    // a layout taken is kept each time; a kind that is not one of ours, never
    proof::keep("layout", &minimap, Some(53), "Layout 53 taken by the minimap after 0.3 s");
    proof::keep("anything", &minimap, None, "never kept");
    proof::keep("lost", &Mat::new(0, 0, 3), None, "no picture: never kept");
    // (a picture is there under its name before it is written: only one with a PNG's end counts)
    let whole = |p: &std::path::Path| std::fs::read(p).is_ok_and(|b| b.ends_with(b"IEND\xaeB`\x82"));
    let pictures = || -> Vec<String> {
        let mut all: Vec<String> = std::fs::read_dir(proof::dir()).map(|d| d.flatten().filter(|e| whole(&e.path())).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        all.sort();
        all
    };
    // (written on a thread of its own, behind the others: on a busy PC it can wait for seconds)
    for _ in 0..600 {
        if pictures().len() >= 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let kept = pictures();
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert!(kept.iter().any(|n| n.ends_with("_lost_L53.png")) && kept.iter().any(|n| n.ends_with("_layout_L53.png")), "{kept:?}");
    let text = std::fs::read_to_string(log::path()).unwrap();
    for name in &kept {
        assert_eq!(text.matches(name.as_str()).count(), 1, "one line names {name}: {text}");
    }
    assert!(text.contains("off 9.1 over 0.42") && !text.contains("never kept"));
    // a picture is the minimap alone, small: well under the report's room for ten
    let size = std::fs::metadata(proof::dir().join(&kept[0])).unwrap().len();
    assert!(size < 200_000, "{size} bytes");
    // a 4K minimap (420 px) is kept at half its size, and the log says so
    let mut big = Mat::new(420, 420, 3);
    big.data.iter_mut().enumerate().for_each(|(i, v)| *v = (i % 249) as u8);
    proof::keep("dropped", &big, Some(53), "Layout 53 dropped");
    for _ in 0..600 {
        if pictures().len() >= 3 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let dropped = pictures().into_iter().find(|n| n.contains("_dropped_")).expect("the picture of the drop");
    let header = std::fs::read(proof::dir().join(&dropped)).unwrap();
    // (a PNG's width and height: bytes 16 to 24)
    assert_eq!((u32::from_be_bytes(header[16..20].try_into().unwrap()), u32::from_be_bytes(header[20..24].try_into().unwrap())), (210, 210));
    assert!(std::fs::read_to_string(log::path()).unwrap().contains(&format!("proof {dropped} (the minimap at 1/2 of its size): Layout 53 dropped")));
    let _ = std::fs::remove_dir_all(&dir);
}
