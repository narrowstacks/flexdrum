//! A panic reaches the log file. In a test binary of its own, because the logger and the panic hook
//! belong to the whole process.

use flexdrum_app::logging;

#[test]
fn a_panic_is_in_the_log_with_its_file_and_line() {
    let dir = std::env::temp_dir().join(format!("flexdrum-panic-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    logging::init(Some(dir.clone()));
    let at = line!() + 3;
    let caught = std::thread::Builder::new()
        .name("scan".into())
        .spawn(|| panic!("no rows after {}", 12))
        .unwrap()
        .join();
    assert!(caught.is_err());
    let text = std::fs::read_to_string(logging::current_file().unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains("ERROR panic: thread 'scan' panicked at "));
    assert!(text.contains(&format!("panic_log.rs:{at}:")), "{text}");
    assert!(text.ends_with(": no rows after 12\n"), "{text}");
    assert_eq!(logging::recent(1), [text.trim_end()]);
}
