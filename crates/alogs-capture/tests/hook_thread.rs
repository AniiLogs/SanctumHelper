//! A thread that answers a low-level hook goes first on the processor (input::hook_thread_first).

#[cfg(windows)]
#[test]
fn a_hook_thread_goes_first_and_no_other_thread_with_it() {
    use alogs_capture::input::{hook_thread_first, thread_priority};
    const TIME_CRITICAL: i32 = 15;
    let before = thread_priority();
    let hook = std::thread::spawn(|| {
        let was = thread_priority();
        (was, hook_thread_first(), thread_priority())
    });
    let (was, set, now) = hook.join().unwrap();
    assert_eq!(was, 0, "a new thread starts at normal");
    assert!(set, "Windows lets a thread raise itself");
    assert_eq!(now, TIME_CRITICAL);
    assert_eq!(thread_priority(), before, "only the thread that asked");
}
