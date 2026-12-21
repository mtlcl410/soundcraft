//! What a test logs on its own thread, for tests that check a line is (or is not) logged.
//! One logger serves the whole test binary: `log` takes only one.

use std::cell::RefCell;

thread_local! {
    /// This thread's log lines with their level, while `warnings` or `logged` collects them.
    static LINES: RefCell<Option<Vec<(log::Level, String)>>> = const { RefCell::new(None) };
}

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        LINES.with(|l| {
            if let Some(lines) = l.borrow_mut().as_mut() {
                lines.push((record.level(), record.args().to_string()));
            }
        });
    }
    fn flush(&self) {}
}

/// The WARN and ERROR lines `f` logs on this thread; other tests' threads are not collected.
pub(crate) fn warnings(f: impl FnOnce()) -> Vec<String> {
    logged_at(log::Level::Warn, f)
}

/// Every line `f` logs on this thread at INFO or above.
pub(crate) fn logged(f: impl FnOnce()) -> Vec<String> {
    logged_at(log::Level::Info, f)
}

fn logged_at(level: log::Level, f: impl FnOnce()) -> Vec<String> {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        log::set_logger(&Capture).expect("the only logger in the test binary");
        log::set_max_level(log::LevelFilter::Info);
    });
    LINES.with(|l| *l.borrow_mut() = Some(Vec::new()));
    f();
    let lines = LINES.with(|l| l.borrow_mut().take().unwrap_or_default());
    lines.into_iter().filter(|(l, _)| *l <= level).map(|(_, line)| line).collect()
}
