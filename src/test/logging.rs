use log::{LevelFilter, Log, Metadata, Record};
use std::sync::Once;

struct DiscardLogger;

impl Log for DiscardLogger {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &Record<'_>) {
        let _ = self.enabled(record.metadata());
    }

    fn flush(&self) {}
}

pub(crate) fn enable_trace_logging() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let _ = log::set_logger(&DiscardLogger);
        log::set_max_level(LevelFilter::Trace);
        log::logger().flush();
    });
}
