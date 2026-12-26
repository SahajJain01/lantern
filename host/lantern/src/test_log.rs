//! Log capture for the library's unit tests: one global subscriber, installed once, whose
//! writer appends to the calling thread's capture buffer (and drops output on threads with
//! none). A scoped `with_default` subscriber is not enough: a callsite first hit on another test
//! thread while no subscriber existed caches `Interest::never`, and `rebuild_interest_cache`
//! doesn't reliably undo it, so capture tests flaked. With a global default every callsite is
//! always enabled. This is the only global subscriber in the lib test binary; integration test
//! binaries use `tests/common::capture`.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, Once};

thread_local! {
    static BUF: RefCell<Option<Arc<Mutex<Vec<u8>>>>> = const { RefCell::new(None) };
}

struct Writer;

impl std::io::Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        BUF.with(|b| {
            if let Some(buf) = &*b.borrow() {
                buf.lock().unwrap().extend_from_slice(bytes);
            }
        });
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Every level: privacy tests must also see the debug lines (e.g. a dropped `notif`).
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(|| Writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber)
            .expect("no other global subscriber in this test binary");
    });
}

/// Runs `f` with this thread's log output captured into `Log`.
pub(crate) fn logs<R>(f: impl FnOnce(&Log) -> R) -> R {
    install();
    let log = Log::default();
    BUF.with(|b| *b.borrow_mut() = Some(log.0.clone()));
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            BUF.with(|b| *b.borrow_mut() = None);
        }
    }
    let _reset = Reset;
    f(&log)
}

/// The captured output so far.
#[derive(Clone, Default)]
pub(crate) struct Log(Arc<Mutex<Vec<u8>>>);

impl Log {
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
    pub(crate) fn count(&self, level: &str, needle: &str) -> usize {
        self.text()
            .lines()
            .filter(|l| l.contains(level) && l.contains(needle))
            .count()
    }
}
