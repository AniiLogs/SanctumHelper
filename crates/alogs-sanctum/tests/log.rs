//! The helper's log: dated, and kept as log.txt.1 when it starts over, so a problem report holds what came before.

use alogs_sanctum::log;

#[test]
fn the_log_says_the_day_and_keeps_the_one_before() {
    let dir = std::env::temp_dir().join(format!("alogs-sanctum-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    unsafe { std::env::set_var("SANCTUM_DIR", &dir) };
    log::write("first");
    log::write("second");
    let text = std::fs::read_to_string(log::path()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    assert_eq!(lines.len(), 3, "{text}");
    assert!(lines[0].ends_with(&format!("--- {day} ---")), "the day, once, before the first line: {}", lines[0]);
    assert!(lines[1].ends_with(" first") && lines[2].ends_with(" second"));
    // past 2 MB: this log becomes log.txt.1 (whatever was there goes) and a new one starts with the day again
    let older = dir.join("log.txt.1");
    std::fs::write(&older, "an older one").unwrap();
    let mut long = text.clone();
    long.push_str(&"x".repeat(2_000_001));
    std::fs::write(log::path(), &long).unwrap();
    log::write("third");
    assert_eq!(std::fs::read_to_string(&older).unwrap(), long);
    let text = std::fs::read_to_string(log::path()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() == 2 && lines[0].ends_with(&format!("--- {day} ---")) && lines[1].ends_with(" third"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}
