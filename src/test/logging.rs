use log::{LevelFilter, Log, Metadata, Record};
use std::sync::Once;

struct DiscardLogger;

impl Log for DiscardLogger {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn log(&self, _record: &Record<'_>) {}

    fn flush(&self) {}
}

pub(crate) fn enable_trace_logging() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        if log::set_logger(&DiscardLogger).is_ok() {
            log::set_max_level(LevelFilter::Trace);
        }
        log::logger().flush();
    });
}
